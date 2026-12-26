use app::http::outbound::validate_outbound_url;
use app::models::{AiConnection, User, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::json;

const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";

async fn make_user(name: &str, email: &str) -> laravel::Result<User> {
    let pw = Password::from("AiFoundation!2026");
    create!(User {
        name,
        email,
        email_verified_at: laravel::now(),
        password: &pw,
    })
    .await
}

async fn create_workspace(app: &Application, owner: &User, slug: &str) -> Uuid {
    let resp = app
        .post("/workspaces")
        .acting_as(owner)
        .json(json!({
            "name": format!("{slug} books"),
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila"
        }))
        .await;
    resp.assert_status(201);
    resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap()
}

async fn insert_connection(ws_id: Uuid, kind: &str, base_url: Option<&str>) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let kind = kind.to_string();
    let base_url = base_url.map(str::to_string);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask)
             VALUES ({id}, {ws_id}, {kind}, 'Test provider', {base_url}, {encrypted}, {mask})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn insert_model(ws_id: Uuid, connection_id: Uuid, capabilities: serde_json::Value) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let capabilities = capabilities.to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_models (id, workspace_id, connection_id, model_id, capabilities)
             VALUES ({id}, {ws_id}, {connection_id}, 'gpt-test', {capabilities}::jsonb)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

#[laravel::test]
async fn provider_keys_are_encrypted_masked_and_never_serialized(app: Application) -> laravel::Result<()> {
    let owner = make_user("AI Owner", "ai-owner@example.com").await?;
    let ws_id = create_workspace(&app, &owner, "ai-keys").await;
    let connection_id = insert_connection(ws_id, "openai", None).await?;

    let connection: AiConnection = with_admin_context(async move || {
        db::query!("SELECT * FROM ai_connections WHERE id = {connection_id}")
            .select_one_as::<AiConnection>()
            .await
    })
    .await?
    .expect("connection exists");

    assert_ne!(connection.api_key_encrypted, FAKE_KEY);
    assert!(!connection.api_key_encrypted.contains("0123456789"));
    assert_eq!(connection.api_key()?, FAKE_KEY);
    assert_eq!(connection.key_mask, "sk-…WXYZ");

    let serialized = serde_json::to_string(&connection).unwrap();
    assert!(!serialized.contains("api_key_encrypted"));
    assert!(!serialized.contains(&connection.api_key_encrypted));
    assert!(!serialized.contains(FAKE_KEY));

    assert_eq!(mask_api_key("short"), "••••");
    assert_eq!(mask_api_key("AIzaSyAbcdefghijklmnop1234"), "…1234");
    Ok(())
}

#[laravel::test]
async fn ai_tables_are_isolated_per_workspace(app: Application) -> laravel::Result<()> {
    let owner = make_user("AI Tenant", "ai-tenant@example.com").await?;
    let ws_a = create_workspace(&app, &owner, "ai-tenant-a").await;
    let ws_b = create_workspace(&app, &owner, "ai-tenant-b").await;
    let conn_a = insert_connection(ws_a, "anthropic", None).await?;
    let conn_b = insert_connection(ws_b, "openai_compatible", Some("https://openrouter.ai/api/v1")).await?;
    insert_model(ws_a, conn_a, json!(["text"])).await?;
    insert_model(ws_b, conn_b, json!(["vision"])).await?;
    let user_id = owner.id as i64;

    let visible: Vec<Uuid> = with_workspace_context(ws_a, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        db::query!("SELECT id FROM ai_connections")
            .select()
            .await?
            .into_iter()
            .map(|row| row.try_get("id"))
            .collect::<Result<Vec<_>, _>>()
    })
    .await?;
    assert_eq!(visible, vec![conn_a]);

    let models_visible: i64 = with_workspace_context(ws_a, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        Ok(db::query!("SELECT COUNT(*) FROM ai_models")
            .scalar::<i64>()
            .await?
            .unwrap_or(0))
    })
    .await?;
    assert_eq!(models_visible, 1);

    let smuggled = with_workspace_context(ws_a, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let id = str::uuid();
        db::query!(
            "INSERT INTO ai_connections (id, workspace_id, kind, label, api_key_encrypted, key_mask)
             VALUES ({id}, {ws_b}, 'openai', 'Smuggled', 'enc', '••••')"
        )
        .insert()
        .await
    })
    .await;
    assert!(smuggled.is_err(), "cross-workspace insert must fail under FORCE RLS");

    let cross_model = with_workspace_context(ws_a, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let id = str::uuid();
        db::query!(
            "INSERT INTO ai_models (id, workspace_id, connection_id, model_id)
             VALUES ({id}, {ws_a}, {conn_b}, 'borrowed-model')"
        )
        .insert()
        .await
    })
    .await;
    assert!(
        cross_model.is_err(),
        "a model cannot point at another workspace's connection"
    );
    Ok(())
}

#[laravel::test]
async fn compatible_and_classifier_connections_require_a_base_url(app: Application) -> laravel::Result<()> {
    let owner = make_user("AI Base", "ai-base@example.com").await?;
    let ws_id = create_workspace(&app, &owner, "ai-base").await;

    assert!(insert_connection(ws_id, "openai_compatible", None).await.is_err());
    assert!(insert_connection(ws_id, "classifier", None).await.is_err());
    assert!(
        insert_connection(ws_id, "gemini", Some("https://example.com"))
            .await
            .is_err()
    );
    assert!(insert_connection(ws_id, "mystery", None).await.is_err());
    assert!(insert_connection(ws_id, "gemini", None).await.is_ok());
    Ok(())
}

#[test]
fn outbound_urls_reject_private_and_metadata_targets() {
    for blocked in [
        "http://api.example.com/v1",
        "https://localhost:11434/v1",
        "https://127.0.0.1/v1",
        "https://10.0.0.5/v1",
        "https://192.168.1.10/v1",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/v1",
        "https://ollama.internal/v1",
        "https://user:pass@api.example.com/v1",
    ] {
        assert!(
            validate_outbound_url(blocked, false).is_err(),
            "{blocked} should be blocked"
        );
    }
    assert!(validate_outbound_url("https://openrouter.ai/api/v1", false).is_ok());
    assert!(validate_outbound_url("https://api.groq.com/openai/v1", false).is_ok());
}
