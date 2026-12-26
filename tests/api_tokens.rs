//! How long an API token works, what it opens and how often.

use app::models::User;
use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

#[path = "../database/migrations/2027_02_01_000052_end_api_tokens_and_check_their_scopes.rs"]
mod end_api_tokens;

async fn shop(app: &Application) -> laravel::Result<User> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Shop", "slug": "shop" }))
        .await
        .assert_status(201);
    db::query!("UPDATE workspaces SET tax_id = '123-456-789-00000' WHERE slug = 'shop'")
        .update()
        .await?;
    Ok(owner)
}

async fn create_token(app: &Application, owner: &User, body: serde_json::Value) -> String {
    let created = app.post("/w/shop/api-tokens").acting_as(owner).json(body).await;
    created.assert_status(201);
    created.json()["plaintext_token"].as_str().expect("a token").to_string()
}

async fn read(app: &Application, token: &str) -> TestResponse {
    app.get("/api/v1/workspaces/shop/tax-summary?from=2026-10-01&to=2026-12-31")
        .token(token)
        .await
}

#[laravel::test]
async fn a_token_ends_after_a_year_unless_another_time_is_chosen(app: Application) -> laravel::Result<()> {
    let owner = shop(&app).await?;
    create_token(&app, &owner, json!({ "name": "default" })).await;
    for (name, expires_in) in [("days", "90_days"), ("year", "1_year"), ("no end", "never")] {
        create_token(&app, &owner, json!({ "name": name, "expires_in": expires_in })).await;
    }
    app.post("/w/shop/api-tokens")
        .acting_as(&owner)
        .json(json!({ "name": "odd", "expires_in": "10_years" }))
        .await
        .assert_status(422);

    let lifetimes: Vec<String> = db::query!(
        "SELECT name || ': ' || CASE expires_at
             WHEN created_at + interval '1 year' THEN 'a year'
             WHEN created_at + interval '90 days' THEN '90 days'
             ELSE COALESCE(expires_at::text, 'no end') END
         FROM workspace_api_tokens ORDER BY name"
    )
    .select_as()
    .await?;
    assert_eq!(
        lifetimes,
        ["days: 90 days", "default: a year", "no end: no end", "year: a year"]
    );

    let settings = app
        .get("/w/shop/settings")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .await
        .json();
    let shown = settings["props"]["apiTokens"].as_array().expect("tokens");
    for token in shown {
        assert_eq!(token["expires_at"].is_null(), token["name"] == "no end", "{token}");
    }
    Ok(())
}

#[laravel::test]
async fn an_ended_token_is_refused_with_the_reason(app: Application) -> laravel::Result<()> {
    let owner = shop(&app).await?;
    let token = create_token(&app, &owner, json!({ "name": "forms" })).await;
    read(&app, &token).await.assert_ok();

    db::query!("UPDATE workspace_api_tokens SET expires_at = now() - interval '1 second'")
        .update()
        .await?;
    let refused = read(&app, &token).await;
    refused.assert_status(401);
    assert!(
        refused
            .text()
            .contains("This API token has ended. Create a new one in Settings.")
    );
    Ok(())
}

#[laravel::test]
async fn a_token_reads_sixty_times_a_minute(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let owner = shop(&app).await?;
    let token = create_token(&app, &owner, json!({ "name": "forms" })).await;
    let other = create_token(&app, &owner, json!({ "name": "other" })).await;
    for _ in 1..=60 {
        read(&app, &token).await.assert_ok();
    }
    read(&app, &token).await.assert_status(429);
    read(&app, &other).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn refused_tokens_of_one_network_are_limited(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let owner = shop(&app).await?;
    let token = create_token(&app, &owner, json!({ "name": "forms" })).await;
    for n in 1..=20 {
        read(&app, &format!("unknown-{n}")).await.assert_status(401);
    }
    read(&app, "unknown-21").await.assert_status(429);
    read(&app, &token).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn the_migration_gives_tokens_an_end_and_only_known_scopes(app: Application) -> laravel::Result<()> {
    shop(&app).await?;
    let rows: Vec<String> = db::transaction(async |tx| {
        db::query!(
            tx,
            "ALTER TABLE workspace_api_tokens DROP CONSTRAINT workspace_api_tokens_scopes_check"
        )
        .statement()
        .await?;
        db::query!(tx, "ALTER TABLE workspace_api_tokens DROP COLUMN expires_at")
            .statement()
            .await?;
        db::query!(
            tx,
            "INSERT INTO workspace_api_tokens (id, workspace_id, name, token_hash, token_last4, scopes, revoked_at)
             SELECT gen_random_uuid(), w.id, old.name, old.name, 'last', old.scopes, old.revoked_at
             FROM workspaces w, (VALUES
                 ('a every', ARRAY['*'], NULL::timestamptz),
                 ('b known', ARRAY['tax:read'], NULL),
                 ('c mixed', ARRAY['tax:read', 'other'], NULL),
                 ('d unknown', ARRAY['other'], NULL),
                 ('e revoked', ARRAY['*'], now())
             ) AS old (name, scopes, revoked_at)"
        )
        .insert()
        .await?;
        end_api_tokens::migrate(tx).await?;
        db::query!(
            tx,
            "SELECT concat_ws(' ', name, scopes::text, CASE expires_at WHEN now() + interval '1 year' THEN 'a year' END)
             FROM workspace_api_tokens ORDER BY name"
        )
        .select_as()
        .await
    })
    .await?;
    assert_eq!(
        rows,
        [
            "a every {tax:read} a year",
            "b known {tax:read} a year",
            "c mixed {tax:read} a year",
            "d unknown {} a year",
            "e revoked {tax:read}",
        ]
    );

    let unknown = db::transaction(async |tx| {
        db::query!(tx, "UPDATE workspace_api_tokens SET scopes = ARRAY['*']")
            .update()
            .await
    })
    .await;
    assert!(unknown.is_err());
    Ok(())
}
