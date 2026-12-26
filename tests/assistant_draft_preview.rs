use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    str::{self, Uuid},
    testing::MakesHttpRequests,
};
use serde_json::json;

const PREVIEW_PATH: &str = "/w/manila-trading/assistant/draft-journal-preview";

#[derive(db::FromRow)]
struct IdRow {
    id: Uuid,
}

async fn demo() -> laravel::Result<(User, Workspace)> {
    seed_demo_workspaces().await?;
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        let mut workspaces: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_as()
            .await?;
        Ok((users.remove(0), workspaces.remove(0)))
    })
    .await
}

async fn two_active_accounts(workspace_id: Uuid, user_id: i64) -> laravel::Result<(Uuid, Uuid)> {
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let rows: Vec<IdRow> = db::query!(
            "SELECT id FROM accounts WHERE workspace_id = {workspace_id} AND is_active = true ORDER BY account_number LIMIT 2"
        )
        .select_as()
        .await?;
        Ok((rows[0].id, rows[1].id))
    })
    .await
}

async fn journal_header_count(workspace_id: Uuid, user_id: i64) -> laravel::Result<i64> {
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let count: i64 = db::query!("SELECT COUNT(*)::bigint FROM journal_headers WHERE workspace_id = {workspace_id}")
            .scalar()
            .await?
            .unwrap_or(0);
        Ok(count)
    })
    .await
}

#[laravel::test]
async fn draft_journal_preview_validates_balanced_entry_with_zero_writes(app: Application) -> laravel::Result<()> {
    let (user, manila) = demo().await?;
    let (acct_a, acct_b) = two_active_accounts(manila.id, user.id as i64).await?;
    let before_count = journal_header_count(manila.id, user.id as i64).await?;

    let payload = json!({
        "entry_date": "2026-12-20",
        "description": "Accrue December office utilities",
        "lines": [
            { "account_id": acct_a, "debit": "1250.50", "credit": "0.00", "memo": "Utility expense" },
            { "account_id": acct_b, "debit": "0.00", "credit": "1250.50" }
        ]
    });

    let res = app.post(PREVIEW_PATH).acting_as(&user).json(payload.clone()).await;
    assert_eq!(res.status().as_u16(), 200, "body: {}", res.text());
    let body = res.json();
    assert_eq!(body["kind"], "draft_journal_preview");
    assert_eq!(body["operation"], "journals.create_draft");
    assert_eq!(body["mode"], "preview_only");
    assert_eq!(body["writes_enabled"], false);
    assert_eq!(body["execution_status"], "disabled_pending_write_authorization");
    assert_eq!(body["posted_impact"], "0.00");
    assert_eq!(body["balanced"], true);
    assert_eq!(body["total_debit"], "1250.50");
    assert_eq!(body["total_credit"], "1250.50");
    assert_eq!(body["reversibility"]["kind"], "discard_unchanged_draft");
    assert_eq!(body["reversibility"]["requires_fresh_approval"], true);
    assert_eq!(body["lines"].as_array().unwrap().len(), 2);
    assert!(
        body["lines"][0]["href"]
            .as_str()
            .unwrap()
            .starts_with("/w/manila-trading/transactions?account_id=")
    );
    let hash_1 = body["binding_hash"].as_str().unwrap().to_string();
    assert_eq!(hash_1.len(), 64);

    // Deterministic binding_hash on identical request.
    let res2 = app.post(PREVIEW_PATH).acting_as(&user).json(payload).await;
    assert_eq!(res2.status().as_u16(), 200);
    assert_eq!(res2.json()["binding_hash"], hash_1);

    // 240 multibyte Unicode characters (>240 UTF-8 bytes) are accepted.
    let unicode_240 = "₱".repeat(240);
    let unicode_res = app
        .post(PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": unicode_240,
            "lines": [
                { "account_id": acct_a, "debit": "10.00", "credit": "0.00", "memo": unicode_240 },
                { "account_id": acct_b, "debit": "0.00", "credit": "10.00" }
            ]
        }))
        .await;
    assert_eq!(unicode_res.status().as_u16(), 200, "body: {}", unicode_res.text());

    // Zero writes performed.
    let after_count = journal_header_count(manila.id, user.id as i64).await?;
    assert_eq!(before_count, after_count, "preview must never insert journal rows");
    Ok(())
}

#[laravel::test]
async fn draft_journal_preview_rejects_unbalanced_closed_period_and_foreign_account(
    app: Application,
) -> laravel::Result<()> {
    let (user, manila) = demo().await?;
    let (acct_a, acct_b) = two_active_accounts(manila.id, user.id as i64).await?;

    // Unbalanced lines -> 422.
    let unbalanced = app
        .post(PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": "Unbalanced test",
            "lines": [
                { "account_id": acct_a, "debit": "100.00", "credit": "0.00" },
                { "account_id": acct_b, "debit": "0.00", "credit": "99.00" }
            ]
        }))
        .await;
    assert_eq!(unbalanced.status().as_u16(), 422);

    // Sub-scale precision (>8 decimal places, would round to 0 on store) -> 422.
    let sub_scale = app
        .post(PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": "Sub-scale precision test",
            "lines": [
                { "account_id": acct_a, "debit": "0.000000001", "credit": "0.00" },
                { "account_id": acct_b, "debit": "0.00", "credit": "0.000000001" }
            ]
        }))
        .await;
    assert_eq!(sub_scale.status().as_u16(), 422);

    // The card shows an amount in the decimals of the currency, so it takes no more than those.
    for (currency, amount, status) in [
        ("PHP", "1250.505", 422),
        ("PHP", "0.004", 422),
        ("PHP", "1250.5000", 200),
        ("JPY", "100.5", 422),
        ("JPY", "100", 200),
        ("KWD", "1.505", 200),
    ] {
        let ws = manila.id;
        with_admin_context(async move || {
            db::query!("UPDATE workspaces SET functional_currency = {currency} WHERE id = {ws}")
                .update()
                .await
        })
        .await?;
        let previewed = app
            .post(PREVIEW_PATH)
            .acting_as(&user)
            .json(json!({
                "entry_date": "2026-12-20",
                "description": "Decimals of the currency",
                "lines": [
                    { "account_id": acct_a, "debit": amount, "credit": "0.00" },
                    { "account_id": acct_b, "debit": "0.00", "credit": amount }
                ]
            }))
            .await;
        assert_eq!(previewed.status(), status, "{currency} {amount}: {}", previewed.text());
        if amount == "1250.505" {
            assert_eq!(
                previewed.json()["message"],
                "1250.505 has more decimals than PHP allows."
            );
        }
    }
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET functional_currency = 'PHP' WHERE id = {manila.id}")
            .update()
            .await
    })
    .await?;

    // Overflow beyond NUMERIC(20,8) range -> 422.
    let overflow = app
        .post(PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": "Overflow amount test",
            "lines": [
                { "account_id": acct_a, "debit": "1000000000000.00", "credit": "0.00" },
                { "account_id": acct_b, "debit": "0.00", "credit": "1000000000000.00" }
            ]
        }))
        .await;
    assert_eq!(overflow.status().as_u16(), 422);

    // Closed accounting period -> 422 (Manila Trading is closed through 2026-10-31).
    let closed = app
        .post(PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "entry_date": "2026-06-15",
            "description": "Closed period test",
            "lines": [
                { "account_id": acct_a, "debit": "100.00", "credit": "0.00" },
                { "account_id": acct_b, "debit": "0.00", "credit": "100.00" }
            ]
        }))
        .await;
    assert_eq!(closed.status().as_u16(), 422);

    // Foreign workspace account -> 422.
    let foreign_acct: Uuid = with_admin_context(async move || {
        let ws = manila.id;
        let id: Uuid = db::query!("SELECT id FROM accounts WHERE workspace_id <> {ws} LIMIT 1")
            .scalar()
            .await?
            .expect("foreign workspace account");
        Ok(id)
    })
    .await?;

    let foreign = app
        .post(PREVIEW_PATH)
        .acting_as(&user)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": "Foreign account test",
            "lines": [
                { "account_id": acct_a, "debit": "50.00", "credit": "0.00" },
                { "account_id": foreign_acct, "debit": "0.00", "credit": "50.00" }
            ]
        }))
        .await;
    assert_eq!(foreign.status().as_u16(), 422);

    // Unauthenticated -> 401.
    let unauth = app
        .post(PREVIEW_PATH)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": "Unauth",
            "lines": [
                { "account_id": acct_a, "debit": "10.00", "credit": "0.00" },
                { "account_id": acct_b, "debit": "0.00", "credit": "10.00" }
            ]
        }))
        .await;
    assert_eq!(unauth.status().as_u16(), 401);

    // Viewer role -> 403.
    let viewer: User = with_admin_context(async move || {
        let ws = manila.id;
        let email = format!("viewer-preview-{}@books.local", str::uuid());
        let uid: i64 = db::query!(
            "INSERT INTO users (name, email, password, created_at, updated_at)
             VALUES ('Preview Viewer', {email}, 'unused', NOW(), NOW())
             RETURNING id"
        )
        .scalar()
        .await?
        .expect("viewer id");
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role, created_at, updated_at)
             VALUES (gen_random_uuid(), {ws}, {uid}, 'viewer', NOW(), NOW())"
        )
        .insert()
        .await?;
        let mut rows: Vec<User> = db::query!("SELECT * FROM users WHERE id = {uid}").select_as().await?;
        Ok(rows.remove(0))
    })
    .await?;

    let viewer_res = app
        .post(PREVIEW_PATH)
        .acting_as(&viewer)
        .json(json!({
            "entry_date": "2026-12-20",
            "description": "Viewer attempt",
            "lines": [
                { "account_id": acct_a, "debit": "10.00", "credit": "0.00" },
                { "account_id": acct_b, "debit": "0.00", "credit": "10.00" }
            ]
        }))
        .await;
    assert_eq!(viewer_res.status().as_u16(), 403);

    Ok(())
}
