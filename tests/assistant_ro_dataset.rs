use app::accounting::journal::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_assistant_readonly_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    numeric::Decimal,
    str::{self, Uuid},
    time::civil::Date,
};

async fn demo_workspaces() -> laravel::Result<(User, Workspace, Workspace)> {
    seed_demo_workspaces().await?;
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        let mut manila: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_as()
            .await?;
        let mut other: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug <> 'manila-trading' LIMIT 1")
            .select_as()
            .await?;
        Ok((users.remove(0), manila.remove(0), other.remove(0)))
    })
    .await
}

#[laravel::test]
async fn assistant_ro_posted_ledger_lines_returns_workspace_posted_rows_for_permitted_roles(
    _app: Application,
) -> laravel::Result<()> {
    let (user, manila, other) = demo_workspaces().await?;
    let uid = i64::try_from(user.id).unwrap();

    // Baseline count of posted lines in manila-trading via app_runtime
    let expected_posted_lines: i64 =
        with_workspace_context(manila.id, Some(uid), WorkspaceRole::Owner, async move |_| {
            let count: Option<i64> = db::query!(
                "SELECT COUNT(*)::bigint
             FROM journal_lines jl
             INNER JOIN journal_headers jh ON jh.id = jl.journal_header_id
             WHERE jh.status = 'posted'"
            )
            .scalar()
            .await?;
            Ok(count.unwrap_or(0))
        })
        .await?;
    assert!(
        expected_posted_lines > 0,
        "demo workspace must have posted ledger lines so nonempty read is verified"
    );

    // Owner sees exact posted line count
    let owner_count: i64 =
        with_assistant_readonly_context(manila.id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            let c: Option<i64> = db::query!("SELECT COUNT(*)::bigint FROM posted_ledger_lines")
                .scalar()
                .await?;
            Ok(c.unwrap_or(0))
        })
        .await?;
    assert_eq!(owner_count, expected_posted_lines);

    // Non-owner permitted roles (Admin, Accountant, Bookkeeper) see exact posted line count via real membership rows
    let member_uid: i64 = with_admin_context(async move || {
        let ws = manila.id;
        let email = format!("ro-member-{}@books.local", laravel::str::uuid());
        let new_uid: i64 = db::query!(
            "INSERT INTO users (name, email, password, created_at, updated_at)
             VALUES ('RO Member', {email}, 'unused', NOW(), NOW())
             RETURNING id"
        )
        .scalar()
        .await?
        .expect("inserted user id");
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role, created_at, updated_at)
             VALUES (gen_random_uuid(), {ws}, {new_uid}, 'admin', NOW(), NOW())"
        )
        .insert()
        .await?;
        Ok(new_uid)
    })
    .await?;

    for role in [
        WorkspaceRole::Admin,
        WorkspaceRole::Accountant,
        WorkspaceRole::Bookkeeper,
    ] {
        let role_str = role.as_str().to_string();
        with_admin_context(async move || {
            let ws = manila.id;
            db::query!(
                "UPDATE workspace_members SET role = {role_str} WHERE workspace_id = {ws} AND user_id = {member_uid}"
            )
            .statement()
            .await?;
            Ok(())
        })
        .await?;
        let count: i64 = with_assistant_readonly_context(manila.id, member_uid, role, 3_000, async move |_| {
            let c: Option<i64> = db::query!("SELECT COUNT(*)::bigint FROM posted_ledger_lines")
                .scalar()
                .await?;
            Ok(c.unwrap_or(0))
        })
        .await?;
        assert_eq!(
            count, expected_posted_lines,
            "role {role:?} should see exact posted line count"
        );
    }

    // Viewer is denied under current assistant policy
    let viewer_err = with_assistant_readonly_context(manila.id, uid, WorkspaceRole::Viewer, 3_000, async move |_| {
        let c: Option<i64> = db::query!("SELECT COUNT(*)::bigint FROM posted_ledger_lines")
            .scalar()
            .await?;
        Ok(c.unwrap_or(0))
    })
    .await;
    assert!(viewer_err.is_err(), "Viewer must be denied assistant readonly context");

    // Tenant isolation: manila-trading cannot see any journal_header_id belonging to other workspace
    let other_header_ids: Vec<Uuid> =
        with_workspace_context(other.id, Some(uid), WorkspaceRole::Owner, async move |_| {
            #[derive(db::FromRow)]
            struct Row {
                id: Uuid,
            }
            let rows: Vec<Row> = db::query!("SELECT id FROM journal_headers WHERE status = 'posted'")
                .select_as()
                .await?;
            Ok(rows.into_iter().map(|r| r.id).collect())
        })
        .await?;
    assert!(
        !other_header_ids.is_empty(),
        "second demo workspace must have posted rows"
    );

    let visible_header_ids: Vec<Uuid> =
        with_assistant_readonly_context(manila.id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            #[derive(db::FromRow)]
            struct Row {
                journal_header_id: Uuid,
            }
            let rows: Vec<Row> = db::query!("SELECT DISTINCT journal_header_id FROM posted_ledger_lines")
                .select_as()
                .await?;
            Ok(rows.into_iter().map(|r| r.journal_header_id).collect())
        })
        .await?;
    assert!(
        !visible_header_ids.iter().any(|id| other_header_ids.contains(id)),
        "foreign workspace rows must never be visible"
    );

    Ok(())
}

/// Counts the lines of a journal that the assistant can read.
async fn visible_lines(ws_id: Uuid, uid: i64, journal_id: Uuid) -> laravel::Result<Option<i64>> {
    with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
        db::query!("SELECT COUNT(*)::bigint FROM posted_ledger_lines WHERE journal_header_id = {journal_id}")
            .scalar()
            .await
    })
    .await
}

#[laravel::test]
async fn assistant_ro_excludes_draft_and_void_journals(_app: Application) -> laravel::Result<()> {
    let (user, manila, _) = demo_workspaces().await?;
    let uid = i64::try_from(user.id).unwrap();
    let ws_id = manila.id;
    let draft_header_id = str::uuid();
    let draft_line_id = str::uuid();

    // Insert a draft journal inside manila-trading
    with_workspace_context(ws_id, Some(uid), WorkspaceRole::Owner, async move |_| {
        let account_id: Uuid = db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} LIMIT 1")
            .scalar::<Uuid>()
            .await?
            .expect("workspace has an account");

        db::query!(
            "INSERT INTO journal_headers (
                 id, workspace_id, entry_number, entry_date, transaction_type, status,
                 description, currency_code, created_by, source
             )
             VALUES (
                 {draft_header_id}, {ws_id}, 'DRAFT-RO-TEST-001', DATE '2026-12-10', 'journal', 'draft',
                 'Sensitive draft memo', 'PHP', {uid}, 'manual'
             )"
        )
        .statement()
        .await?;

        db::query!(
            "INSERT INTO journal_lines (
                 id, workspace_id, journal_header_id, line_number, account_id,
                 description, debit, credit, currency_code, exchange_rate, foreign_debit, foreign_credit
             )
             VALUES (
                 {draft_line_id}, {ws_id}, {draft_header_id}, 1, {account_id},
                 'Draft line secret', 100.00, 0.00, 'PHP', 1.0, 100.00, 0.00
             )"
        )
        .statement()
        .await?;

        Ok(())
    })
    .await?;

    assert_eq!(
        visible_lines(ws_id, uid, draft_header_id).await?,
        Some(0),
        "draft journals must not appear in posted_ledger_lines"
    );

    let journal_id = with_workspace_context(ws_id, Some(uid), WorkspaceRole::Owner, async move |_| {
        let account_id: Uuid = db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND is_active LIMIT 1")
            .scalar()
            .await?
            .expect("workspace has an account");
        let line = |debit: i64, credit: i64| JournalLineInput {
            account_id,
            description: None,
            debit: Decimal::from(debit),
            credit: Decimal::from(credit),
            party_id: None,
            tax_code_id: None,
            dimension_id: None,
        };
        let input = CreateJournalInput {
            entry_date: Date::constant(2026, 12, 10),
            transaction_type: TransactionKind::Journal,
            description: "Entry to void".to_string(),
            reference: None,
            currency_code: "PHP".to_string(),
            exchange_rate: None,
            party_id: None,
            idempotency_key: None,
            lines: vec![line(75, 0), line(0, 75)],
        };
        Ok(JournalService::create_journal(ws_id, "PHP", uid, input, true)
            .await?
            .header
            .id)
    })
    .await?;
    assert_eq!(visible_lines(ws_id, uid, journal_id).await?, Some(2));

    with_workspace_context(ws_id, Some(uid), WorkspaceRole::Owner, async move |_| {
        JournalService::void_journal(ws_id, uid, journal_id).await
    })
    .await?;
    assert_eq!(
        visible_lines(ws_id, uid, journal_id).await?,
        Some(0),
        "voided journals must not appear in posted_ledger_lines"
    );

    Ok(())
}

#[laravel::test]
async fn assistant_ro_blocks_base_tables_secrets_writes_and_cleans_up_after_errors(
    _app: Application,
) -> laravel::Result<()> {
    let (user, manila, _) = demo_workspaces().await?;
    let uid = i64::try_from(user.id).unwrap();
    let ws_id = manila.id;

    // Direct SELECT on base/secret tables must be rejected by PostgreSQL
    let users_res: laravel::Result<Option<i64>> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            db::query!("SELECT COUNT(*)::bigint FROM public.users").scalar().await
        })
        .await;
    assert!(users_res.is_err(), "app_assistant_readonly must not read public.users");

    let ai_res: laravel::Result<Option<i64>> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            db::query!("SELECT COUNT(*)::bigint FROM public.ai_connections")
                .scalar()
                .await
        })
        .await;
    assert!(
        ai_res.is_err(),
        "app_assistant_readonly must not read public.ai_connections"
    );

    let secrets_res: laravel::Result<Option<i64>> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            db::query!("SELECT COUNT(*)::bigint FROM public.workspace_secrets")
                .scalar()
                .await
        })
        .await;
    assert!(
        secrets_res.is_err(),
        "app_assistant_readonly must not read public.workspace_secrets"
    );

    let jh_res: laravel::Result<Option<i64>> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            db::query!("SELECT COUNT(*)::bigint FROM public.journal_headers")
                .scalar()
                .await
        })
        .await;
    assert!(
        jh_res.is_err(),
        "app_assistant_readonly must not read public.journal_headers directly"
    );

    let jl_res: laravel::Result<Option<i64>> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            db::query!("SELECT COUNT(*)::bigint FROM public.journal_lines")
                .scalar()
                .await
        })
        .await;
    assert!(
        jl_res.is_err(),
        "app_assistant_readonly must not read public.journal_lines directly"
    );

    let acc_res: laravel::Result<Option<i64>> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            db::query!("SELECT COUNT(*)::bigint FROM public.accounts")
                .scalar()
                .await
        })
        .await;
    assert!(
        acc_res.is_err(),
        "app_assistant_readonly must not read public.accounts directly"
    );

    // PostgreSQL refuses writes twice: the transaction is read-only, and the role has no write grant
    let read_only: Option<String> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 3_000, async move |_| {
            db::query!("SHOW transaction_read_only").scalar().await
        })
        .await?;
    assert_eq!(read_only.as_deref(), Some("on"));

    let write_grants: Option<String> = db::query!(
        "SELECT COALESCE(string_agg(privilege || ' on ' || relname, ', ' ORDER BY relname, privilege), '')
         FROM pg_class
         CROSS JOIN unnest(ARRAY['INSERT', 'UPDATE', 'DELETE', 'TRUNCATE']) AS privilege
         WHERE relnamespace = 'public'::regnamespace
           AND relkind IN ('r', 'p')
           AND has_table_privilege('app_assistant_readonly', pg_class.oid, privilege)"
    )
    .scalar()
    .await?;
    assert_eq!(
        write_grants.as_deref(),
        Some(""),
        "app_assistant_readonly must not write to any table"
    );

    // Statement timeout triggers and rolls back cleanly without poisoning subsequent queries
    let timeout_res: laravel::Result<Option<i32>> =
        with_assistant_readonly_context(ws_id, uid, WorkspaceRole::Owner, 50, async move |_| {
            db::query!("SELECT 1 FROM pg_catalog.pg_sleep(0.25)").scalar().await
        })
        .await;
    assert!(timeout_res.is_err(), "statement_timeout must cancel slow queries");

    // Verify outer transaction/connection is completely clean after success + errors + timeout:
    // transaction_read_only is off, tenant GUC is cleared, and normal workspace writes still work.
    let ro_after: Option<String> = db::query!("SHOW transaction_read_only").scalar().await?;
    assert_eq!(ro_after.as_deref(), Some("off"));

    let ws_guc_after: Option<String> = db::query!("SELECT current_setting('app.current_workspace_id', true)")
        .scalar()
        .await?;
    assert!(
        ws_guc_after.as_deref().unwrap_or("").is_empty(),
        "workspace GUC must not leak after readonly context exits"
    );

    let after_write = with_workspace_context(ws_id, Some(uid), WorkspaceRole::Owner, async move |_| {
        let id = str::uuid();
        db::query!(
            "INSERT INTO activity_logs (id, workspace_id, actor_user_id, action, entity_type, entity_id, metadata)
             VALUES ({id}, {ws_id}, {uid}, 'test.ro_cleanup', 'workspace', {ws_id}, '{{}}'::jsonb)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await;
    assert!(
        after_write.is_ok(),
        "subsequent write transaction must succeed on reused connection: {after_write:?}"
    );

    Ok(())
}
