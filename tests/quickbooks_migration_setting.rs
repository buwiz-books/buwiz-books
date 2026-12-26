use app::migration::snapshot_import::{MigrationSnapshotImportInput, MigrationSnapshotImportService};
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::civil::date;
use serde_json::{Value, json};

const NOT_AVAILABLE: &str = "The move from QuickBooks is not available yet.";

async fn empty_workspace(slug: &str) -> laravel::Result<(Uuid, User)> {
    let password = Password::from("HiddenMove!2026");
    let owner = create!(User {
        name: "Migration Owner",
        email: format!("{slug}@example.com"),
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await?;
    let (ws_id, member_id, user_id) = (str::uuid(), str::uuid(), owner.id as i64);
    db::query!(
        "INSERT INTO workspaces (id, name, slug, functional_currency, country_code, timezone, created_by)
         VALUES ({ws_id}, {slug}, {slug}, 'PHP', 'PH', 'Asia/Manila', {user_id})"
    )
    .insert()
    .await?;
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {ws_id}, {user_id}, 'owner')"
    )
    .insert()
    .await?;
    Ok((ws_id, owner))
}

async fn start_trial(workspace_id: Uuid, owner: &User) -> laravel::Result<()> {
    let actor_user_id = owner.id as i64;
    with_workspace_context(
        workspace_id,
        Some(actor_user_id),
        WorkspaceRole::Owner,
        async move |_ctx| {
            MigrationSnapshotImportService::import(MigrationSnapshotImportInput {
                workspace_id,
                actor_user_id,
                filename: "Bank.csv".into(),
                content_type: Some("text/csv".into()),
                bytes: b"Description,Date,Amount\nCoffee,2026-11-01,10.00\n".to_vec(),
                idempotency_key: "first-export".into(),
                migration_mode: "full_history".into(),
                cutoff_date: date(2026, 11, 30),
                source_product_region: None,
            })
            .await
        },
    )
    .await?;
    Ok(())
}

fn new_import() -> Value {
    json!({
        "filename": "Bank.csv",
        "content_type": "text/csv",
        "content_base64": "RGVzY3JpcHRpb24sRGF0ZSxBbW91bnQKVGVhLDIwMjYtMTEtMDIsNS4wMAo=",
        "idempotency_key": "second-export",
        "migration_mode": "full_history",
        "cutoff_date": "2026-11-30",
    })
}

#[laravel::test]
async fn the_move_from_quickbooks_is_hidden_by_default(app: Application) -> laravel::Result<()> {
    let (_, owner) = empty_workspace("no-move").await?;

    let home = app
        .get("/w/no-move/transactions")
        .acting_as(&owner)
        .header("Accept", "text/html")
        .await;
    home.assert_inertia().equals("can_open_migration", false);
    let create = app.get("/workspaces/create").acting_as(&owner).await;
    create.assert_inertia().equals("offersMigration", false);

    for path in ["/w/no-move/migration", "/w/no-move/migration/batches"] {
        let refused = app
            .get(path)
            .acting_as(&owner)
            .header("Accept", "application/json")
            .await;
        refused.assert_status(404);
        assert_eq!(refused.json()["message"], NOT_AVAILABLE);
    }
    let import = app
        .post("/w/no-move/migration/imports")
        .acting_as(&owner)
        .json(new_import())
        .await;
    import.assert_status(404);
    assert_eq!(import.json()["message"], NOT_AVAILABLE);

    let blank = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Blank", "slug": "blank", "blank_for_migration": true }))
        .await;
    blank.assert_status(422);
    assert_eq!(blank.json()["errors"]["blank_for_migration"][0], NOT_AVAILABLE);

    let listed = app
        .get("/w/no-move/assistant/operations")
        .acting_as(&owner)
        .await
        .json();
    assert!(!listed.to_string().contains("migration"));
    Ok(())
}

#[laravel::test]
async fn a_workspace_in_a_trial_can_still_open_the_page_and_end_the_trial(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = empty_workspace("in-trial").await?;
    start_trial(ws_id, &owner).await?;

    app.get("/w/in-trial/migration")
        .acting_as(&owner)
        .await
        .assert_status(200)
        .assert_inertia()
        .component("Migration/Index")
        .equals("can_open_migration", true)
        .equals("offers_migration", false)
        .equals("can_manage_migration", false);
    let batches = app
        .get("/w/in-trial/migration/batches")
        .acting_as(&owner)
        .await
        .assert_status(200)
        .json();
    let batch_id = batches["batches"][0]["id"].as_str().unwrap();
    for (path, body) in [
        ("migration/imports".to_string(), new_import()),
        (format!("migration/batches/{batch_id}/mapping-proposals"), json!({})),
    ] {
        let refused = app
            .post(format!("/w/in-trial/{path}"))
            .acting_as(&owner)
            .json(body)
            .await;
        refused.assert_status(404);
        assert_eq!(refused.json()["message"], NOT_AVAILABLE);
    }

    let version: Option<i64> =
        db::query!("SELECT version FROM workspace_migration_states WHERE workspace_id = {ws_id}")
            .scalar()
            .await?;
    let ended = app
        .post("/w/in-trial/migration/trial/abandon")
        .acting_as(&owner)
        .json(json!({ "expected_version": version }))
        .await;
    ended.assert_status(200);
    assert_eq!(ended.json()["trial"]["next_interaction_mode"], "normal");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_setting_offers_the_move_to_every_workspace(app: Application) -> laravel::Result<()> {
    let (_, owner) = empty_workspace("offered").await?;

    app.get("/w/offered/migration")
        .acting_as(&owner)
        .await
        .assert_status(200)
        .assert_inertia()
        .equals("can_open_migration", true)
        .equals("offers_migration", true)
        .equals("can_manage_migration", true);
    app.post("/w/offered/migration/imports")
        .acting_as(&owner)
        .json(new_import())
        .await
        .assert_status(201);
    Ok(())
}
