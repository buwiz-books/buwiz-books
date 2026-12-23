use app::ai::{Ai, AiError, AiRequest, AiTask, usage};
use app::models::{AiCapability, User, encrypt_api_key, mask_api_key};
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde::Deserialize;
use serde_json::{Value, json};

const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";
const CATEGORIZE: AiTask = AiTask {
    name: "transaction_category",
    capability: AiCapability::Text,
};

#[derive(Debug, Deserialize, PartialEq)]
struct Suggestion {
    category: String,
}

fn suggestion_request() -> AiRequest {
    AiRequest::new("Suggest a category.").text("GRAB*RIDE 245.00").schema(
        "category_suggestion",
        json!({
            "type": "object",
            "properties": { "category": { "type": "string" } },
            "required": ["category"],
            "additionalProperties": false,
        }),
    )
}

fn openai_reply(content: &str) -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": content } }],
        "usage": { "prompt_tokens": 1200, "completion_tokens": 300 },
    })
}

async fn workspace(app: &Application, slug: &str) -> laravel::Result<Uuid> {
    let pw = Password::from("AiCore!2026");
    let email = format!("{slug}@example.com");
    let owner: User = create!(User {
        name: "AI Core",
        email: &email,
        email_verified_at: laravel::now(),
        password: &pw,
    })
    .await?;
    let resp = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": format!("{slug} books"),
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila"
        }))
        .await;
    resp.assert_status(201);
    Ok(resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap())
}

async fn external_test_app() -> laravel::Result<Application> {
    let outside = db::default_connection()?.outside_transaction();
    let database: String = db::query!(outside, "SELECT current_database()")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("current test database missing"))?;
    let base_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://postgres:password@127.0.0.1:5432/laravel".into());
    let (prefix, _) = base_url
        .rsplit_once('/')
        .ok_or_else(|| laravel::Error::msg("DATABASE_URL does not name a database"))?;
    let url = format!("{prefix}/{database}");
    Ok(app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DATABASE_URL", url.clone()), ("ADMIN_DATABASE_URL", url)])
        .create())
}

async fn external_workspace_with_model(app: &Application, slug: &str) -> laravel::Result<(Uuid, Uuid, Uuid, i64)> {
    let fixture_app = app.clone();
    let slug = format!("{slug}-{}", str::uuid().simple());
    app.scope(async move || {
        let ws_id = workspace(&fixture_app, &slug).await?;
        let connection_id = connection(ws_id, "openai", None, true).await?;
        let model_id = model(ws_id, connection_id, "gpt-4.1-mini", json!(["text"])).await?;
        let email = format!("{slug}@example.com");
        let user_id: Option<i64> = db::query!("SELECT id FROM users WHERE email = {email}")
            .scalar()
            .await?;
        Ok((ws_id, connection_id, model_id, user_id.expect("external fixture user")))
    })
    .await
}

async fn cleanup_external_fixtures(app: &Application, fixtures: [(Uuid, i64); 2]) -> laravel::Result<()> {
    app.scope(async move || {
        for (workspace_id, user_id) in fixtures {
            db::query!("DELETE FROM workspaces WHERE id = {workspace_id}")
                .statement()
                .await?;
            db::query!("DELETE FROM users WHERE id = {user_id}").statement().await?;
        }
        Ok(())
    })
    .await
}

async fn connection(
    ws_id: Uuid,
    kind: &str,
    base_url: Option<&str>,
    supports_json_schema: bool,
) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let kind = kind.to_string();
    let base_url = base_url.map(str::to_string);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({id}, {ws_id}, {kind}, {kind}, {base_url}, {encrypted}, {mask}, {supports_json_schema})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn model(ws_id: Uuid, connection_id: Uuid, model_id: &str, capabilities: Value) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let model_id = model_id.to_string();
    let capabilities = capabilities.to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({id}, {ws_id}, {connection_id}, {model_id}, {capabilities}::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn set_default(ws_id: Uuid, capability: &str, model_ids: &[Uuid]) -> laravel::Result<()> {
    let id = str::uuid();
    let capability = capability.to_string();
    let model_ids = serde_json::to_string(model_ids).unwrap();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_capability_defaults (id, workspace_id, capability, model_ids)
             VALUES ({id}, {ws_id}, {capability}, {model_ids}::jsonb)
             ON CONFLICT (workspace_id, capability) DO UPDATE SET model_ids = EXCLUDED.model_ids"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

#[derive(db::FromRow, Debug)]
struct InvocationRow {
    status: String,
    error_class: Option<String>,
    tokens_in: Option<i32>,
    tokens_out: Option<i32>,
    cost: Option<String>,
}

async fn invocations(ws_id: Uuid) -> laravel::Result<Vec<InvocationRow>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT status, error_class, tokens_in, tokens_out, cost_usd::text AS cost
             FROM ai_invocations WHERE workspace_id = {ws_id}"
        )
        .select_as()
        .await
    })
    .await
}

#[laravel::test]
async fn openai_sends_strict_json_schema_and_images_and_records_usage(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-openai").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["text", "vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;

    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(r#"{"category":"Transportation"}"#),
        )
        .prevent_stray_requests();

    let request = suggestion_request()
        .image("image/png", vec![0x89, b'P', b'N', b'G'])
        .file("receipt.pdf", Some("application/pdf".to_string()), b"%PDF".to_vec());
    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &request)
        .await?
        .expect("suggestion");
    assert_eq!(outcome.value.category, "Transportation");
    assert_eq!(outcome.model_label, "openai · gpt-4.1-mini");

    http.assert_sent(|request: &Request| {
        let body = request.data();
        request.method() == Method::POST
            && request.has_header("authorization", &format!("Bearer {FAKE_KEY}"))
            && body["model"] == "gpt-4.1-mini"
            && body["response_format"]["type"] == "json_schema"
            && body["response_format"]["json_schema"]["strict"] == true
            && body["messages"][1]["content"][1]["image_url"]["url"] == "data:image/png;base64,iVBORw=="
            && body["messages"][1]["content"][2]["file"]["filename"] == "receipt.pdf"
            && body["messages"][1]["content"][2]["file"]["file_data"] == "data:application/pdf;base64,JVBERg=="
            && body["messages"][1]["content"][2].get("file_data").is_none()
            && body["max_completion_tokens"] == 1024
            && body.get("max_tokens").is_none()
            && body["temperature"] == 0.0
    });

    let rows = invocations(ws_id).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "ok");
    assert_eq!((rows[0].tokens_in, rows[0].tokens_out), (Some(1200), Some(300)));
    assert_eq!(rows[0].cost.as_deref(), Some("0.001200"));

    // Reasoning models only accept the default temperature.
    let reasoning = model(ws_id, conn, "o4-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[reasoning]).await?;
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(r#"{"category":"Transportation"}"#),
        )
        .prevent_stray_requests();
    Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("suggestion");
    http.assert_sent(|request: &Request| {
        let body = request.data();
        body["model"] == "o4-mini" && body["max_completion_tokens"] == 1024 && body.get("temperature").is_none()
    });
    Ok(())
}

#[laravel::test]
async fn compatible_server_without_json_schema_gets_the_schema_in_the_prompt(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-compatible").await?;
    let conn = connection(ws_id, "openai_compatible", Some("https://llm.example.test/v1/"), true).await?;
    let text = model(ws_id, conn, "llama-3.3-70b", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;

    let http = client::fake()
        .with(
            "llm.example.test/v1/chat/completions",
            client::sequence()
                .push(
                    client::response()
                        .status(400)
                        .json(json!({ "error": "response_format not supported" })),
                )
                .push(openai_reply("```json\n{\"category\":\"Meals\"}\n```")),
        )
        .prevent_stray_requests();

    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("suggestion");
    assert_eq!(outcome.value.category, "Meals");

    http.assert_sent_count(2);
    http.assert_sent(|request: &Request| {
        let body = request.data();
        body["response_format"]["type"] == "json_object"
            && body["max_tokens"] == 1024
            && body["messages"][0]["content"]
                .as_str()
                .is_some_and(|s| s.contains("JSON Schema"))
    });
    Ok(())
}

#[laravel::test]
async fn anthropic_forces_a_tool_call_with_the_schema(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-anthropic").await?;
    let conn = connection(ws_id, "anthropic", None, true).await?;
    let text = model(ws_id, conn, "claude-haiku-4-5", json!(["text", "vision"])).await?;
    set_default(ws_id, "text", &[text]).await?;

    let http = client::fake()
        .with(
            "api.anthropic.com/v1/messages",
            client::sequence()
                .push(json!({
                    "content": [{ "type": "text", "text": "Let me think about" }],
                    "stop_reason": "max_tokens",
                    "usage": { "input_tokens": 90, "output_tokens": 1024 },
                }))
                .push(json!({
                    "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Utilities" } }],
                    "usage": { "input_tokens": 90, "output_tokens": 12 },
                })),
        )
        .prevent_stray_requests();

    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("suggestion");
    assert_eq!(outcome.value.category, "Utilities");

    http.assert_sent(|request: &Request| {
        let body = request.data();
        request.has_header("x-api-key", FAKE_KEY)
            && request.header("authorization").is_none()
            && request.header("anthropic-version").is_some()
            && body["tool_choice"]["name"] == "emit_result"
            && body["temperature"] == 0.0
            && body["tools"][0]["input_schema"]["required"][0] == "category"
    });
    http.assert_sent_count(2);
    let mut usage: Vec<_> = invocations(ws_id)
        .await?
        .into_iter()
        .map(|row| (row.status, row.error_class, row.tokens_out))
        .collect();
    usage.sort();
    assert_eq!(
        usage,
        vec![
            ("error".to_string(), Some("schema_invalid".to_string()), Some(1024)),
            ("ok".to_string(), None, Some(12)),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn anthropic_fable_and_mythos_request_shapes_match_their_model_generation(
    app: Application,
) -> laravel::Result<()> {
    for (slug, model_id, expect_temperature, expect_forced_tool) in [
        ("ai-fable50", "claude-fable-5", false, true),
        ("ai-fable51", "claude-fable-5-1", false, false),
        ("ai-fable52", "claude-fable-5-2", false, false),
        ("ai-fable53", "claude-fable-5-3", false, false),
        ("ai-mythos50", "claude-mythos-5", false, true),
        ("ai-mythos51", "claude-mythos-5-1", false, false),
        ("ai-mythos52", "claude-mythos-5-2", false, false),
        ("ai-haiku55", "claude-haiku-5-5", false, true),
        ("ai-haiku45-shape", "claude-haiku-4-5", true, true),
    ] {
        let ws_id = workspace(&app, slug).await?;
        let conn = connection(ws_id, "anthropic", None, true).await?;
        let text = model(ws_id, conn, model_id, json!(["text"])).await?;
        set_default(ws_id, "text", &[text]).await?;

        let http = client::fake()
            .with(
                "api.anthropic.com/v1/messages",
                json!({
                    "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Utilities" } }],
                    "usage": { "input_tokens": 90, "output_tokens": 12 },
                }),
            )
            .prevent_stray_requests();

        let outcome = Ai::for_workspace(ws_id, None)
            .json::<Suggestion>(CATEGORIZE, &suggestion_request())
            .await?
            .expect("suggestion");
        assert_eq!(outcome.value.category, "Utilities");

        http.assert_sent(|request: &Request| {
            let body = request.data();
            (body["temperature"].is_null() != expect_temperature)
                && if expect_forced_tool {
                    body["tool_choice"]["type"] == "tool" && body["tool_choice"]["name"] == "emit_result"
                } else {
                    body["tool_choice"].is_null()
                        && body["system"]
                            .as_str()
                            .is_some_and(|system| system.contains("Return the result by calling the emit_result tool."))
                }
        });
        http.assert_sent_count(1);
    }
    Ok(())
}

#[laravel::test]
async fn gemini_sends_inline_images_and_a_response_schema(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-gemini").await?;
    let conn = connection(ws_id, "gemini", None, true).await?;
    let vision = model(ws_id, conn, "gemini-2.5-flash", json!(["text", "vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;

    let http = client::fake()
        .with(
            "generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent",
            json!({
                "candidates": [{ "content": { "parts": [{ "text": "{\"category\":\"Rent\"}" }] } }],
                "usageMetadata": {
                    "promptTokenCount": 258,
                    "candidatesTokenCount": 9,
                    "thoughtsTokenCount": 40,
                },
            }),
        )
        .prevent_stray_requests();

    let request = suggestion_request().image("image/jpeg", vec![0xff, 0xd8, 0xff]);
    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &request)
        .await?
        .expect("suggestion");
    assert_eq!(outcome.value.category, "Rent");

    http.assert_sent(|request: &Request| {
        let body = request.data();
        request.has_header("x-goog-api-key", FAKE_KEY)
            && !request.url().contains(FAKE_KEY)
            && body["generationConfig"]["responseMimeType"] == "application/json"
            && body["generationConfig"]["responseJsonSchema"]["type"] == "object"
            && body["contents"][0]["parts"][1]["inline_data"]["mime_type"] == "image/jpeg"
    });
    let rows = invocations(ws_id).await?;
    assert_eq!((rows[0].tokens_in, rows[0].tokens_out), (Some(258), Some(49)));
    Ok(())
}

#[laravel::test]
async fn failures_fall_back_through_the_chain_and_flag_bad_keys(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-fallback").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let compatible = connection(ws_id, "openai_compatible", Some("https://free.example.test/v1"), false).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let primary = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let limited = model(ws_id, compatible, "free-model", json!(["text"])).await?;
    let last = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[primary, limited, last]).await?;

    let http = client::fake()
        .with(
            "api.openai.com/*",
            client::response().status(401).json(json!({ "error": FAKE_KEY })),
        )
        .with("free.example.test/*", 429)
        .with(
            "api.anthropic.com/*",
            json!({ "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Fees" } }] }),
        )
        .prevent_stray_requests();

    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("suggestion");
    assert_eq!(outcome.value.category, "Fees");
    assert_eq!(outcome.model_label, "anthropic · claude-haiku-4-5");
    // 401 is not retried; 429 gets three attempts before moving on.
    http.assert_sent_count(1 + 3 + 1);

    let mut classes: Vec<_> = invocations(ws_id)
        .await?
        .into_iter()
        .map(|row| (row.status, row.error_class))
        .collect();
    classes.sort();
    assert_eq!(
        classes,
        vec![
            ("error".to_string(), Some("auth".to_string())),
            ("error".to_string(), Some("rate_limited".to_string())),
            ("ok".to_string(), None),
        ]
    );

    let status: Option<String> = with_admin_context(async move || {
        db::query!("SELECT status FROM ai_connections WHERE id = {openai}")
            .scalar()
            .await
    })
    .await?;
    assert_eq!(status.as_deref(), Some("invalid"));
    Ok(())
}

#[laravel::test]
async fn an_invalid_reply_is_repaired_once_before_falling_back(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-repair").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;

    let http = client::fake()
        .with(
            "api.openai.com/*",
            client::sequence()
                .push(openai_reply("I think it is transport"))
                .push(openai_reply(r#"{"category":"Transportation"}"#)),
        )
        .prevent_stray_requests();

    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("suggestion");
    assert_eq!(outcome.value.category, "Transportation");
    http.assert_sent(|request: &Request| {
        request.data()["messages"][2]["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("I think it is transport"))
    });

    let failing = client::fake()
        .with("api.openai.com/*", openai_reply("still not json"))
        .prevent_stray_requests();
    let result = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?;
    assert_eq!(result.unwrap_err(), AiError::SchemaInvalid);
    failing.assert_sent_count(2);

    // Four calls so far; the cap leaves room for the first attempt but not its repair.
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 5 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let capped = client::fake()
        .with("api.openai.com/*", openai_reply("still not json"))
        .prevent_stray_requests();
    let result = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?;
    assert_eq!(result.unwrap_err(), AiError::Budget);
    capped.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn nothing_is_sent_without_a_model_budget_or_a_safe_url(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-guards").await?;
    let http = client::fake().prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);

    let result = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
    assert_eq!(result.unwrap_err(), AiError::Unconfigured("text"));

    // A text-only model is never used for a request carrying images.
    let openai = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;
    set_default(ws_id, "vision", &[text]).await?;
    let with_image = suggestion_request().image("image/png", vec![1, 2, 3]);
    let result = ai.json::<Suggestion>(CATEGORIZE, &with_image).await?;
    assert_eq!(result.unwrap_err(), AiError::Unconfigured("vision"));

    let internal = connection(ws_id, "openai_compatible", Some("https://169.254.169.254/v1"), false).await?;
    let metadata = model(ws_id, internal, "any", json!(["text"])).await?;
    set_default(ws_id, "text", &[metadata]).await?;
    let result = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
    assert!(matches!(result.unwrap_err(), AiError::BlockedUrl(_)));

    set_default(ws_id, "text", &[text]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 1 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let result = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
    assert_eq!(result.unwrap_err(), AiError::Budget);

    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn concurrent_reservations_fail_closed_at_the_exact_monthly_cap_without_cross_workspace_interference(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let (first_ws, first_connection, first_model, first_user) =
        external_workspace_with_model(&external_app, "ai-cap-first").await?;
    let (second_ws, second_connection, second_model, second_user) =
        external_workspace_with_model(&external_app, "ai-cap-second").await?;
    external_app
        .scope(async move || {
            db::query!("UPDATE workspaces SET ai_monthly_request_cap = 1 WHERE id IN ({first_ws}, {second_ws})")
                .update()
                .await?;
            Ok::<(), laravel::Error>(())
        })
        .await?;

    // Hold the first workspace row so both of its reservation tasks are queued behind the same
    // serialization point before either can count usage. The second workspace must proceed freely.
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let lock_app = external_app.clone();
    let lock_holder = laravel::task::spawn(async move {
        lock_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(tx, "SELECT id FROM workspaces WHERE id = {first_ws} FOR UPDATE")
                        .statement()
                        .await?;
                    let _ = locked_tx.send(());
                    let _ = release_rx.await;
                    Ok(())
                })
                .await
            })
            .await
    });
    locked_rx.await.expect("workspace lock acquired");

    let (first_handles, second_handles) = external_app
        .scope(async move || {
            let mut first_handles = Vec::new();
            let mut second_handles = Vec::new();
            for _ in 0..2 {
                for (ws_id, connection_id, model_id, first) in [
                    (first_ws, first_connection, first_model, true),
                    (second_ws, second_connection, second_model, false),
                ] {
                    let handle = laravel::task::spawn(async move {
                        usage::reserve(usage::Reservation {
                            workspace_id: ws_id,
                            user_id: None,
                            task: "concurrency_boundary",
                            capability: "text",
                            connection_id: Some(connection_id),
                            model_id: Some(model_id),
                        })
                        .await
                    });
                    if first {
                        first_handles.push(handle);
                    } else {
                        second_handles.push(handle);
                    }
                }
            }
            (first_handles, second_handles)
        })
        .await;

    external_app
        .scope(async move || {
            for _ in 0..1000 {
                let waiting: Option<i64> = db::query!(
                    "SELECT COUNT(*)::bigint
                     FROM pg_stat_activity
                     WHERE datname = current_database()
                       AND wait_event_type = 'Lock'
                       AND query LIKE '%FOR UPDATE%'"
                )
                .scalar()
                .await?;
                if waiting.unwrap_or(0) > 0 {
                    return Ok(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            Err(laravel::Error::msg("timed out waiting for serialized AI reservation"))
        })
        .await?;
    assert!(first_handles.iter().all(|handle| !handle.is_finished()));

    let mut second_outcomes = Vec::new();
    for handle in second_handles {
        second_outcomes.push(handle.await.expect("second-workspace reservation task")?);
    }
    assert_eq!(
        second_outcomes
            .iter()
            .filter(|outcome| matches!(outcome, usage::ReservationOutcome::Reserved(_)))
            .count(),
        1
    );
    assert_eq!(
        second_outcomes
            .iter()
            .filter(|outcome| matches!(outcome, usage::ReservationOutcome::Rejected(_)))
            .count(),
        1
    );

    let release_marker: String = external_app
        .scope(async move || {
            db::query!("SELECT clock_timestamp()::text")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("database clock missing"))
        })
        .await?;
    let _ = release_tx.send(());
    let mut first_outcomes = Vec::new();
    for handle in first_handles {
        first_outcomes.push(handle.await.expect("first-workspace reservation task")?);
    }
    lock_holder.await.expect("workspace lock holder")?;
    let reserved_after_release: Option<bool> = external_app
        .scope(async move || {
            db::query!(
                "SELECT EXISTS(
                     SELECT 1 FROM ai_invocations
                     WHERE workspace_id = {first_ws}
                       AND status = 'reserved'
                       AND created_at >= {release_marker}::timestamptz
                 )"
            )
            .scalar()
            .await
        })
        .await?;
    assert_eq!(reserved_after_release, Some(true));
    cleanup_external_fixtures(&external_app, [(first_ws, first_user), (second_ws, second_user)]).await?;
    assert_eq!(
        first_outcomes
            .iter()
            .filter(|outcome| matches!(outcome, usage::ReservationOutcome::Reserved(_)))
            .count(),
        1
    );
    assert_eq!(
        first_outcomes
            .iter()
            .filter(|outcome| matches!(outcome, usage::ReservationOutcome::Rejected(_)))
            .count(),
        1
    );
    Ok(())
}

#[laravel::test]
async fn reservation_finalization_replay_and_interruption_lifecycle_are_counted_truthfully(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-reservation-lifecycle").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let model_id = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 1 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;

    let reserve = || {
        usage::reserve(usage::Reservation {
            workspace_id: ws_id,
            user_id: None,
            task: "lifecycle",
            capability: "text",
            connection_id: Some(conn),
            model_id: Some(model_id),
        })
    };
    let released_id = match reserve().await? {
        usage::ReservationOutcome::Reserved(id) => id,
        usage::ReservationOutcome::Rejected(_) => panic!("first reservation must succeed"),
    };

    // An interrupted or crashed attempt remains conservatively counted: recovery cannot prove
    // whether the provider was called, and existing usage semantics count failed provider attempts.
    assert!(matches!(reserve().await?, usage::ReservationOutcome::Rejected(_)));

    // A preflight error that cannot represent a provider attempt preserves the existing
    // non-billable `rejected` telemetry semantics and releases the reserved monthly slot.
    let unconfigured = AiError::Unconfigured("text");
    let release = usage::Finalization {
        invocation_id: released_id,
        workspace_id: ws_id,
        error: Some(&unconfigured),
        tokens_in: None,
        tokens_out: None,
        latency_ms: 5,
    };
    usage::finalize(release).await?;
    usage::finalize(release).await?;

    let success_id = match reserve().await? {
        usage::ReservationOutcome::Reserved(id) => id,
        usage::ReservationOutcome::Rejected(_) => panic!("released reservation must free the monthly slot"),
    };
    let success = usage::Finalization {
        invocation_id: success_id,
        workspace_id: ws_id,
        error: None,
        tokens_in: Some(10),
        tokens_out: Some(20),
        latency_ms: 40,
    };
    usage::finalize(success).await?;
    usage::finalize(success).await?;

    let mut different = success;
    different.latency_ms = 41;
    assert!(
        usage::finalize(different)
            .await
            .expect_err("conflicting finalization replay must fail")
            .to_string()
            .contains("different outcome")
    );

    let row_count: Option<i64> = with_admin_context(async move || {
        db::query!("SELECT COUNT(*)::bigint FROM ai_invocations WHERE id = {success_id}")
            .scalar()
            .await
    })
    .await?;
    assert_eq!(row_count, Some(1));

    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 2 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let error_id = match reserve().await? {
        usage::ReservationOutcome::Reserved(id) => id,
        usage::ReservationOutcome::Rejected(_) => panic!("raised cap must admit one more reservation"),
    };
    usage::finalize(usage::Finalization {
        invocation_id: error_id,
        workspace_id: ws_id,
        error: Some(&AiError::Timeout),
        tokens_in: None,
        tokens_out: None,
        latency_ms: 30,
    })
    .await?;

    // Existing billing semantics count provider errors as usage, so a failed attempt is finalized
    // as `error` rather than released.
    assert!(matches!(reserve().await?, usage::ReservationOutcome::Rejected(_)));

    let rows = invocations(ws_id).await?;
    assert_eq!(rows.len(), 5);
    let mut statuses: Vec<_> = rows.into_iter().map(|row| row.status).collect();
    statuses.sort();
    assert_eq!(
        statuses,
        vec![
            "error".to_string(),
            "ok".to_string(),
            "rejected".to_string(),
            "rejected".to_string(),
            "rejected".to_string(),
        ]
    );
    Ok(())
}
