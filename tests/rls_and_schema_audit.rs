use laravel::testing::prelude::*;

use app::accounting::{CoaPreset, apply_coa_preset};
use app::models::WorkspaceRole;
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::hash;
use laravel::str::{self, Uuid};

const GLOBAL_NON_TENANT_TABLES: &[&str] = &[
    "migrations",
    "users",
    "password_reset_tokens",
    "sessions",
    "cache",
    "cache_locks",
    "jobs",
    "failed_jobs",
    "job_batches",
    "job_batch_jobs",
    "email_otp_codes",
    "refreshed_database",
];

#[derive(db::FromRow)]
struct TableRlsAuditRow {
    table_name: String,
    rls_enabled: bool,
    rls_forced: bool,
    policy_count: i64,
    null_bypass_policies: i64,
}

#[laravel::test]
async fn every_tenant_table_enforces_strict_force_rls_without_null_bypass(_app: Application) -> laravel::Result<()> {
    let rows: Vec<TableRlsAuditRow> = db::query!(
        "SELECT
             c.relname AS table_name,
             c.relrowsecurity AS rls_enabled,
             c.relforcerowsecurity AS rls_forced,
             (SELECT COUNT(*) FROM pg_policies p
              WHERE p.schemaname = 'public' AND p.tablename = c.relname) AS policy_count,
             (SELECT COUNT(*) FROM pg_policies p
              WHERE p.schemaname = 'public'
                AND p.tablename = c.relname
                AND (
                    COALESCE(p.qual, '') ILIKE '%IS NULL%'
                    OR COALESCE(p.with_check, '') ILIKE '%IS NULL%'
                )) AS null_bypass_policies
         FROM pg_class c
         INNER JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = 'public'
           AND c.relkind = 'r'
         ORDER BY c.relname"
    )
    .select_as()
    .await?;

    let mut tenant_tables_checked = 0usize;
    for row in rows {
        if GLOBAL_NON_TENANT_TABLES.contains(&row.table_name.as_str()) {
            continue;
        }
        tenant_tables_checked += 1;
        assert!(
            row.rls_enabled,
            "Tenant table '{}' must have ENABLE ROW LEVEL SECURITY",
            row.table_name
        );
        assert!(
            row.rls_forced,
            "Tenant table '{}' must have FORCE ROW LEVEL SECURITY",
            row.table_name
        );
        assert!(
            row.policy_count > 0,
            "Tenant table '{}' has zero RLS policies",
            row.table_name
        );
        assert_eq!(
            row.null_bypass_policies, 0,
            "Tenant table '{}' has an illegal IS NULL RLS bypass policy",
            row.table_name
        );
    }

    assert!(
        tenant_tables_checked >= 21,
        "Expected at least 21 tenant tables audited, got {tenant_tables_checked}"
    );

    Ok(())
}

#[laravel::test]
async fn app_runtime_enforces_strict_tenant_isolation_and_zero_null_bypass(_app: Application) -> laravel::Result<()> {
    let pw = hash::make("password123").await?;
    let user_id: i64 = db::query!(
        "INSERT INTO users (name, email, password, created_at, updated_at)
         VALUES ('Tenant Tester', 'rls@example.com', {pw}, now(), now())
         RETURNING id"
    )
    .insert_returning_id()
    .await?
    .expect("inserted user id");

    let ws_a = str::uuid();
    let ws_b = str::uuid();
    for (ws_id, name, slug) in [
        (ws_a, "Workspace Alpha", "alpha-rls"),
        (ws_b, "Workspace Beta", "beta-rls"),
    ] {
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
             VALUES ({ws_id}, {name}, {slug}, 'PHP', 'Asia/Manila', {user_id})"
        )
        .insert()
        .await?;

        let member_id = str::uuid();
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {user_id}, 'owner')"
        )
        .insert()
        .await?;

        let secret_id = str::uuid();
        db::query!(
            "INSERT INTO workspace_secrets (id, workspace_id, name, secret_type, encrypted_value)
             VALUES ({secret_id}, {ws_id}, 'api_key', 'api_token', 'enc:secret')"
        )
        .insert()
        .await?;

        let invite_id = str::uuid();
        let token_hash = format!("hash-{ws_id}");
        db::query!(
            "INSERT INTO workspace_invitations (
                 id, workspace_id, email, role, token_hash, invited_by, expires_at
             )
             VALUES ({invite_id}, {ws_id}, 'invitee@example.com', 'viewer', {token_hash}, {user_id}, now() + INTERVAL '1 day')"
        )
        .insert()
        .await?;

        apply_coa_preset(ws_id, "PHP", CoaPreset::PhilippinesSmb).await?;
    }

    // 1. Without workspace context under app_runtime, ZERO rows are visible (no IS NULL bypass)
    //    and writes are rejected.
    db::transaction(async move |tx| {
        db::query!(tx, "SET LOCAL ROLE app_runtime").statement().await?;

        let accounts_count: i64 = db::query!(tx, "SELECT COUNT(*) FROM accounts")
            .scalar::<i64>()
            .await?
            .unwrap_or(-1);
        let secrets_count: i64 = db::query!(tx, "SELECT COUNT(*) FROM workspace_secrets")
            .scalar::<i64>()
            .await?
            .unwrap_or(-1);
        let members_count: i64 = db::query!(tx, "SELECT COUNT(*) FROM workspace_members")
            .scalar::<i64>()
            .await?
            .unwrap_or(-1);
        let invites_count: i64 = db::query!(tx, "SELECT COUNT(*) FROM workspace_invitations")
            .scalar::<i64>()
            .await?
            .unwrap_or(-1);

        assert_eq!(accounts_count, 0);
        assert_eq!(secrets_count, 0);
        assert_eq!(members_count, 0);
        assert_eq!(invites_count, 0);

        db::query!(tx, "RESET ROLE").statement().await?;
        Ok(())
    })
    .await?;

    // 2. Inside Workspace A context, only Workspace A rows are visible, and inserting
    //    into Workspace B fails under FORCE RLS.
    let (a_secrets, a_ws_ids): (i64, Vec<Uuid>) =
        with_workspace_context(ws_a, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
            let secrets: i64 = db::query!("SELECT COUNT(*) FROM workspace_secrets")
                .scalar::<i64>()
                .await?
                .unwrap_or(0);
            let distinct_ws: Vec<Uuid> = db::query!("SELECT DISTINCT workspace_id FROM accounts")
                .select()
                .await?
                .into_iter()
                .map(|row| row.try_get("workspace_id"))
                .collect::<Result<Vec<_>, _>>()?;

            Ok((secrets, distinct_ws))
        })
        .await?;

    assert_eq!(a_secrets, 1);
    assert_eq!(a_ws_ids, vec![ws_a]);

    let cross_tenant_write = with_workspace_context(ws_a, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let secret_id = str::uuid();
        db::query!(
            "INSERT INTO workspace_secrets (id, workspace_id, name, secret_type, encrypted_value)
                 VALUES ({secret_id}, {ws_b}, 'smuggled', 'api_token', 'enc:bad')"
        )
        .insert()
        .await
    })
    .await;

    assert!(
        cross_tenant_write.is_err(),
        "Cross-tenant write under app_runtime must be rejected by RLS WITH CHECK"
    );

    Ok(())
}

#[laravel::test]
async fn a_workspace_context_refuses_to_open_inside_another_one(_app: Application) -> laravel::Result<()> {
    let user_id: i64 = db::query!(
        "INSERT INTO users (name, email, password, created_at, updated_at)
         VALUES ('Nested Tester', 'nested@example.com', 'unused', now(), now())
         RETURNING id"
    )
    .insert_returning_id()
    .await?
    .expect("inserted user id");
    let ws_id = str::uuid();
    db::query!(
        "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
         VALUES ({ws_id}, 'Nested Workspace', 'nested-context', 'PHP', 'Asia/Manila', {user_id})"
    )
    .insert()
    .await?;

    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let nested = with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async |_ctx| Ok(())).await;
        assert_eq!(
            nested.unwrap_err().to_string(),
            "A workspace context is already open. Call the _in_context variant."
        );

        let role: Option<String> = db::query!("SELECT current_user::text").scalar().await?;
        assert_eq!(role.as_deref(), Some("app_runtime"));
        let account_id = str::uuid();
        db::query!(
            "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance)
             VALUES ({account_id}, {ws_id}, 'NESTED-1', 'Petty cash', 'asset', 'debit')"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    Ok(())
}

/// Checked by `the_table_with_an_open_policy_is_closed_to_the_app` instead.
const TABLE_CLOSED_TO_THE_APP: &str = "ingestion_statement_line_external_id_rows";

/// The app adds rows to these tables and never changes or removes one.
const TABLES_THAT_KEEP_THEIR_ROWS: &[&str] = &["activity_logs"];

const OF_THE_WORKSPACE: &str = "(workspace_id=current_workspace_id())";
const OF_THE_WORKSPACE_AND_PERSON: &str = "((workspace_id=current_workspace_id())AND(actor_id=(NULLIF(current_setting('app.current_user_id'::text,true),''::text))::bigint))";
/// A phone belongs to a person, whatever business they look at.
const OF_THE_PERSON: &str = "(user_id=(NULLIF(current_setting('app.current_user_id'::text,true),''::text))::bigint)";
const POSTED_IN_THE_WORKSPACE: &str = "((workspace_id=current_workspace_id())AND(status='posted'::text))";
const THE_WORKSPACE_ITSELF: &str = "(id=current_workspace_id())";

#[derive(db::FromRow)]
struct PolicyRow {
    table_name: String,
    policy_name: String,
    #[db(json)]
    roles: Vec<String>,
    command: String,
    using_expression: Option<String>,
    check_expression: Option<String>,
}

impl PolicyRow {
    fn is_allowed(&self) -> bool {
        let shape = |expression: &str| expression.replace("public.", "").split_whitespace().collect::<String>();
        let reads = shape(self.using_expression.as_deref().unwrap_or_default());
        // PostgreSQL checks new rows with the USING expression when a policy has no other...
        let writes = self.check_expression.as_deref().map_or_else(|| reads.clone(), shape);
        let roles: Vec<&str> = self.roles.iter().map(String::as_str).collect();
        let table = self.table_name.as_str();

        match (roles.as_slice(), self.command.as_str()) {
            (["app_runtime"], "ALL") => {
                let expected = if table == "workspaces" {
                    THE_WORKSPACE_ITSELF
                } else if table == "phones" {
                    OF_THE_PERSON
                } else if table.starts_with("assistant_") {
                    OF_THE_WORKSPACE_AND_PERSON
                } else {
                    OF_THE_WORKSPACE
                };
                reads == expected && writes == expected
            }
            (["app_assistant_view_owner"], "SELECT") => match table {
                "accounts" | "dimensions" | "journal_lines" => reads == OF_THE_WORKSPACE,
                "journal_headers" => reads == POSTED_IN_THE_WORKSPACE,
                _ => false,
            },
            _ => false,
        }
    }
}

/// The policies that let somebody reach more than the rows of the current workspace, or of the current person there.
async fn policies_that_are_too_open() -> laravel::Result<Vec<String>> {
    let policies: Vec<PolicyRow> = db::query!(
        "SELECT tablename::text AS table_name, policyname::text AS policy_name, to_json(roles) AS roles,
                cmd AS command, qual AS using_expression, with_check AS check_expression
         FROM pg_policies
         WHERE schemaname = 'public' AND tablename <> {TABLE_CLOSED_TO_THE_APP}
         ORDER BY tablename, policyname"
    )
    .select_as()
    .await?;
    assert!(policies.len() >= 100, "only {} policies found", policies.len());
    Ok(policies
        .iter()
        .filter(|policy| !policy.is_allowed())
        .map(|policy| policy.policy_name.clone())
        .collect())
}

async fn app_may(table: &str, privilege: &str) -> laravel::Result<bool> {
    Ok(
        db::query!("SELECT has_table_privilege('app_runtime', {table}, {privilege})")
            .scalar()
            .await?
            .expect("privilege"),
    )
}

#[laravel::test]
async fn every_policy_limits_rows_to_the_workspace_or_the_person(_app: Application) -> laravel::Result<()> {
    assert_eq!(policies_that_are_too_open().await?, Vec::<String>::new());
    Ok(())
}

#[laravel::test]
async fn the_policy_check_names_each_policy_that_is_too_open(_app: Application) -> laravel::Result<()> {
    for statement in [
        "CREATE TABLE audit_probes (workspace_id UUID, actor_id BIGINT)",
        "CREATE TABLE assistant_audit_probes (workspace_id UUID, actor_id BIGINT)",
        "CREATE POLICY probe_1_everything ON audit_probes FOR ALL TO app_runtime USING (true)",
        "CREATE POLICY probe_2_any_write ON audit_probes FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id()) WITH CHECK (true)",
        "CREATE POLICY probe_3_or ON audit_probes FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id() OR current_setting('app.probe', true) = 'on')",
        "CREATE POLICY probe_4_everybody ON audit_probes FOR ALL TO PUBLIC USING (workspace_id = current_workspace_id())",
        "CREATE POLICY probe_5_other_reader ON audit_probes FOR SELECT TO app_assistant_view_owner
         USING (workspace_id = current_workspace_id())",
        "CREATE POLICY probe_6_other_people ON assistant_audit_probes FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())",
        "CREATE POLICY probe_7_allowed ON audit_probes FOR ALL TO app_runtime
         USING (workspace_id = public.current_workspace_id())",
    ] {
        db::default_connection()?
            .query(db::AssertSqlSafe(statement.to_string()))
            .statement()
            .await?;
    }

    let mut named = policies_that_are_too_open().await?;
    named.sort();
    assert_eq!(
        named,
        [
            "probe_1_everything",
            "probe_2_any_write",
            "probe_3_or",
            "probe_4_everybody",
            "probe_5_other_reader",
            "probe_6_other_people",
        ]
    );
    Ok(())
}

#[laravel::test]
async fn the_table_with_an_open_policy_is_closed_to_the_app(_app: Application) -> laravel::Result<()> {
    for privilege in ["SELECT", "INSERT", "UPDATE", "DELETE", "TRUNCATE"] {
        assert!(!app_may(TABLE_CLOSED_TO_THE_APP, privilege).await?, "{privilege}");
    }
    Ok(())
}

#[laravel::test]
async fn tables_that_keep_their_rows_refuse_changes_by_the_app(_app: Application) -> laravel::Result<()> {
    for table in TABLES_THAT_KEEP_THEIR_ROWS {
        assert!(app_may(table, "INSERT").await?, "{table}");
        for privilege in ["UPDATE", "DELETE", "TRUNCATE"] {
            assert!(!app_may(table, privilege).await?, "{table} {privilege}");
        }
    }
    Ok(())
}
