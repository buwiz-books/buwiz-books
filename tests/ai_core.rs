use std::time::{Duration, Instant};

use app::ai::providers::{self, ProviderTarget};
use app::ai::{Ai, AiError, AiRequest, AiTask, AiTaskName, DecisionRequest, RequestBudget, usage};
use app::models::{AiCapability, AiProviderKind, User, encrypt_api_key, mask_api_key};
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
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use typesafe_sdk::Question;

#[path = "../database/migrations/2027_02_01_000042_keep_an_unknown_ai_cost_empty.rs"]
mod keep_an_unknown_ai_cost_empty;
#[path = "../database/migrations/2027_02_01_000041_keep_the_model_and_the_tries_of_an_ai_call.rs"]
mod keep_the_model_and_the_tries;

const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";
const CATEGORIZE: AiTask = AiTask {
    name: AiTaskName::BankImportClassificationStructured,
    capability: AiCapability::Text,
};
const DECIDE: AiTask = AiTask {
    name: AiTaskName::BankImportClassification,
    capability: AiCapability::Decision,
};

const ESTIMATE: usage::TokenEstimate = usage::TokenEstimate {
    tokens_in: 1_000,
    tokens_out: 1_024,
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

async fn cleanup_external_fixtures<const N: usize>(
    app: &Application,
    fixtures: [(Uuid, i64); N],
) -> laravel::Result<()> {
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

async fn outcomes(ws_id: Uuid) -> laravel::Result<Vec<(String, Option<String>)>> {
    let mut outcomes: Vec<_> = invocations(ws_id)
        .await?
        .into_iter()
        .map(|row| (row.status, row.error_class))
        .collect();
    outcomes.sort();
    Ok(outcomes)
}

fn failed(class: &str) -> (String, Option<String>) {
    ("error".to_string(), Some(class.to_string()))
}

fn succeeded() -> (String, Option<String>) {
    ("ok".to_string(), None)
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
        body["model"] == "o4-mini" && body["max_completion_tokens"] == 2048 && body.get("temperature").is_none()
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
            ("error".to_string(), Some("truncated".to_string()), Some(1024)),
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
        ("ai-haiku35-shape", "claude-3-5-haiku-20241022", true, true),
        ("ai-sonnet46-shape", "claude-sonnet-4-6", true, true),
        ("ai-opus46-shape", "claude-opus-4-6", true, true),
        ("ai-opus47-shape", "claude-opus-4-7", false, true),
        ("ai-opus48-shape", "claude-opus-4-8", false, true),
        ("ai-opus6-shape", "claude-opus-6", false, true),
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
    assert_eq!(result.unwrap_err(), AiError::RequestCap);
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
    assert_eq!(result.unwrap_err(), AiError::RequestCap);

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

    // Hold the usage token of the first workspace so both of its reservation tasks are queued behind the same
    // serialization point before either can count usage. The second workspace must proceed freely.
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let lock_app = external_app.clone();
    let lock_holder = laravel::task::spawn(async move {
        lock_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    let key = format!("ai-usage:{first_ws}");
                    db::query!(tx, "SELECT pg_advisory_xact_lock(hashtextextended({key}, 0))")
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
    locked_rx.await.expect("lock acquired");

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
                            connection_id,
                            model_id,
                            prompt_fingerprint: None,
                            estimate: ESTIMATE,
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
                       AND query LIKE '%pg_advisory_xact_lock%'"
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
            .filter(|outcome| matches!(outcome, usage::ReservationOutcome::Reserved { .. }))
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
    lock_holder.await.expect("lock holder")?;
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
            .filter(|outcome| matches!(outcome, usage::ReservationOutcome::Reserved { .. }))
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
            connection_id: conn,
            model_id,
            prompt_fingerprint: None,
            estimate: ESTIMATE,
        })
    };
    let released_id = match reserve().await? {
        usage::ReservationOutcome::Reserved { invocation_id: id, .. } => id,
        _ => panic!("first reservation must succeed"),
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
        http_attempts: 0,
        billable_attempts: 0,
        tokens_in: None,
        tokens_out: None,
        latency_ms: 5,
    };
    usage::finalize(release).await?;
    usage::finalize(release).await?;

    let success_id = match reserve().await? {
        usage::ReservationOutcome::Reserved { invocation_id: id, .. } => id,
        _ => panic!("released reservation must free the monthly slot"),
    };
    let success = usage::Finalization {
        invocation_id: success_id,
        workspace_id: ws_id,
        error: None,
        http_attempts: 1,
        billable_attempts: 1,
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
        usage::ReservationOutcome::Reserved { invocation_id: id, .. } => id,
        _ => panic!("raised cap must admit one more reservation"),
    };
    usage::finalize(usage::Finalization {
        invocation_id: error_id,
        workspace_id: ws_id,
        error: Some(&AiError::Timeout),
        http_attempts: 1,
        billable_attempts: 1,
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

const MIB: usize = 1024 * 1024;
const OPEN_ENDED_REPLY: &str = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close\r\n\r\n";

fn local_provider(base_url: &str) -> ProviderTarget<'_> {
    ProviderTarget {
        kind: AiProviderKind::OpenAi,
        base_url,
        api_key: FAKE_KEY,
        model_id: "gpt-4.1-mini",
        supports_json_schema: true,
        max_http_attempts: 1,
        budget: None,
        attempts: Default::default(),
    }
}

/// Answers one request with `head`, then sends `chunk` after every `pause` until the client hangs
/// up or `limit` bytes are out. The task returns how much of the body was sent.
async fn streaming_provider(
    head: String,
    chunk: Vec<u8>,
    pause: Duration,
    limit: usize,
) -> (String, JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let served = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 8192];
        let _ = socket.read(&mut request).await;
        socket.write_all(head.as_bytes()).await.unwrap();
        let mut sent = 0;
        while sent < limit && socket.write_all(&chunk).await.is_ok() {
            sent += chunk.len();
            tokio::time::sleep(pause).await;
        }
        let _ = socket.shutdown().await;
        while socket.read(&mut request).await.is_ok_and(|read| read > 0) {}
        sent
    });
    (base_url, served)
}

#[laravel::test]
async fn a_provider_reply_is_read_only_up_to_its_size_limit(_app: Application) -> laravel::Result<()> {
    let request = AiRequest::new("Say hello.").text("Hi").timeout(Duration::from_secs(5));
    let spaces = vec![b' '; 64 * 1024];

    let (base_url, served) =
        streaming_provider(OPEN_ENDED_REPLY.into(), spaces.clone(), Duration::ZERO, 32 * MIB).await;
    let listed = providers::list_models(&local_provider(&base_url)).await;
    assert_eq!(listed.unwrap_err(), AiError::SchemaInvalid);
    assert!(served.await.unwrap() < 8 * MIB);

    let (base_url, served) = streaming_provider(OPEN_ENDED_REPLY.into(), spaces, Duration::ZERO, 32 * MIB).await;
    let reply = providers::complete(&local_provider(&base_url), &request).await;
    assert_eq!(reply.unwrap_err(), AiError::SchemaInvalid);
    assert!(served.await.unwrap() < 8 * MIB);

    // An announced length above the limit is refused before the body is read.
    let announced = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
        MIB + 1
    );
    let (base_url, _served) = streaming_provider(announced, vec![b' '], Duration::from_millis(50), MIB).await;
    let reply = providers::complete(&local_provider(&base_url), &request).await;
    assert_eq!(reply.unwrap_err(), AiError::SchemaInvalid);

    let body = openai_reply("Hello").to_string();
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
        body.len()
    );
    let (base_url, _served) = streaming_provider(head, body.clone().into_bytes(), Duration::ZERO, body.len()).await;
    let reply = providers::complete(&local_provider(&base_url), &request).await?;
    assert_eq!(reply.text, "Hello");
    assert_eq!(reply.tokens_in, Some(1200));
    Ok(())
}

#[laravel::test]
async fn a_reply_with_too_many_values_is_refused(_app: Application) -> laravel::Result<()> {
    let request = AiRequest::new("Say hello.").text("Hi");
    let target = local_provider("https://api.openai.com/v1");
    for (lists, fits) in [(40_000, true), (60_000, false)] {
        let extra = vec![json!([0]); lists];
        let mut reply = openai_reply("Hello");
        reply["extra"] = json!(extra);
        let _http = client::fake()
            .with("api.openai.com/v1/chat/completions", reply)
            .with(
                "api.openai.com/v1/models",
                json!({ "data": [{ "id": "gpt-4.1-mini" }], "extra": extra }),
            )
            .prevent_stray_requests();

        let replied = providers::complete(&target, &request).await.map(|reply| reply.text);
        let listed = providers::list_models(&target).await.map(|models| models.len());
        if fits {
            assert_eq!((replied, listed), (Ok("Hello".to_string()), Ok(1)));
        } else {
            assert_eq!(
                (replied, listed),
                (Err(AiError::SchemaInvalid), Err(AiError::SchemaInvalid))
            );
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_reply_that_arrives_slowly_ends_at_the_total_time_limit(_app: Application) -> laravel::Result<()> {
    let request = AiRequest::new("Say hello.")
        .text("Hi")
        .timeout(Duration::from_millis(300));
    for budget in [None, Some(RequestBudget::new(2, Duration::from_secs(5)))] {
        let (base_url, _served) =
            streaming_provider(OPEN_ENDED_REPLY.into(), vec![b' '], Duration::from_millis(50), MIB).await;
        let target = ProviderTarget {
            budget: budget.as_ref(),
            ..local_provider(&base_url)
        };
        let started = Instant::now();
        let reply = providers::complete(&target, &request).await;
        assert_eq!(reply.unwrap_err(), AiError::Timeout);
        assert!(started.elapsed() < Duration::from_secs(5));
    }
    Ok(())
}

/// What a server does after it has sent its part of a reply.
#[derive(Clone, Copy)]
enum Then {
    HangsUp,
    Stalls,
}

/// Answers each connection in turn with the next of `replies`.
async fn scripted_provider(replies: Vec<(String, Then)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move {
        for (reply, then) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0u8; 8192];
            let _ = socket.read(&mut request).await;
            let _ = socket.write_all(reply.as_bytes()).await;
            if matches!(then, Then::HangsUp) {
                let _ = socket.shutdown().await;
            }
            while socket.read(&mut request).await.is_ok_and(|read| read > 0) {}
        }
    });
    base_url
}

#[laravel::test]
async fn a_reply_that_breaks_off_is_asked_for_again(_app: Application) -> laravel::Result<()> {
    let body = openai_reply("Hello").to_string();
    let whole = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let half = whole[..whole.len() - body.len() / 2].to_string();
    let whole = (whole, Then::HangsUp);
    let broken = (half.clone(), Then::HangsUp);
    let stalled = (half, Then::Stalls);
    let unanswered = (String::new(), Then::HangsUp);

    let request = AiRequest::new("Say hello.").text("Hi").timeout(Duration::from_secs(2));
    let budget = RequestBudget::new(2, Duration::from_secs(5));
    for (case, replies, budget, answer) in [
        ("broken", vec![&broken, &whole], None, Ok("Hello")),
        ("stalled", vec![&stalled, &whole], None, Ok("Hello")),
        ("third attempt", vec![&broken, &unanswered, &whole], None, Ok("Hello")),
        (
            "out of attempts",
            vec![&broken, &unanswered, &broken, &whole],
            None,
            Err(AiError::Unreachable),
        ),
        (
            "budgeted",
            vec![&broken, &whole],
            Some(&budget),
            Err(AiError::Unreachable),
        ),
    ] {
        let base_url = scripted_provider(replies.into_iter().cloned().collect()).await;
        let target = ProviderTarget {
            max_http_attempts: 3,
            budget,
            ..local_provider(&base_url)
        };
        let reply = providers::complete(&target, &request).await;
        assert_eq!(reply.map(|reply| reply.text), answer.map(str::to_string), "{case}");
    }
    assert_eq!(budget.http_attempts_used(), 1);
    Ok(())
}

#[laravel::test]
async fn every_try_that_broke_off_counts_with_its_estimate(app: Application) -> laravel::Result<()> {
    let body = openai_reply("Hello").to_string();
    let whole = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let broken = (whole[..whole.len() - body.len() / 2].to_string(), Then::HangsUp);
    let unanswered = (String::new(), Then::HangsUp);
    let busy = (
        "HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_string(),
        Then::HangsUp,
    );
    let whole = (whole, Then::HangsUp);
    // 1,000 tokens in and 1,024 out are estimated at 0.002548. The answer costs 0.0012.
    let request = AiRequest::new("a".repeat(1_000))
        .text("b".repeat(2_000))
        .timeout(Duration::from_secs(5));
    let task = AiTask {
        name: AiTaskName::WorkspaceAssistant,
        capability: AiCapability::Text,
    };
    // Only a local server can break off a reply, and the address of OpenAI is fixed.
    with_admin_context(async || {
        db::query!("ALTER TABLE ai_connections DROP CONSTRAINT ai_connections_base_url_matches_kind")
            .statement()
            .await
    })
    .await?;
    for (slug, replies, answered, cost, used) in [
        (
            "ai-third-try",
            vec![&broken, &unanswered, &whole],
            true,
            Some("0.001200"),
            "0.006296",
        ),
        (
            "ai-busy-first",
            vec![&busy, &broken, &whole],
            true,
            Some("0.001200"),
            "0.003748",
        ),
        ("ai-nobody-there", vec![], false, Some("0.000000"), "0"),
        (
            "ai-no-answer",
            vec![&broken, &unanswered, &busy],
            false,
            None,
            "0.005096",
        ),
    ] {
        let ws_id = workspace(&app, slug).await?;
        let base_url = scripted_provider(replies.into_iter().cloned().collect()).await;
        let conn = connection(ws_id, "openai", Some(&base_url), true).await?;
        let text = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
        set_default(ws_id, "text", &[text]).await?;

        let answer = Ai::for_workspace(ws_id, None).text(task, &request).await?;
        assert_eq!(answer.is_ok(), answered, "{slug}");
        assert_eq!(invocations(ws_id).await?[0].cost.as_deref(), cost, "{slug}");
        let today = with_admin_context(async move || usage::used_today(ws_id).await).await?;
        assert_eq!(today, used, "{slug}");
    }
    Ok(())
}

#[laravel::test]
async fn a_long_model_list_is_cut_to_a_fixed_number(_app: Application) -> laravel::Result<()> {
    let models: Vec<Value> = (0..2500).map(|n| json!({ "id": format!("model-{n}") })).collect();
    let _http = client::fake()
        .with("api.openai.com/v1/models", json!({ "data": models }))
        .prevent_stray_requests();

    let listed = providers::list_models(&local_provider("https://api.openai.com/v1")).await?;
    assert_eq!(listed.len(), 2000);
    assert_eq!(listed[1999].id, "model-1999");
    Ok(())
}

#[laravel::test]
async fn a_cut_off_structured_reply_is_asked_again_with_twice_the_limit(app: Application) -> laravel::Result<()> {
    for strict in [false, true] {
        let ws_id = workspace(&app, if strict { "ai-cut-strict" } else { "ai-cut-off" }).await?;
        let conn = connection(ws_id, "anthropic", None, true).await?;
        let text = model(ws_id, conn, "claude-haiku-4-5", json!(["text"])).await?;
        set_default(ws_id, "text", &[text]).await?;
        let reply = |category: &str, stop_reason: &str| {
            json!({
                "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": category } }],
                "stop_reason": stop_reason,
                "usage": { "input_tokens": 90, "output_tokens": 12 },
            })
        };
        let http = client::fake()
            .with(
                "api.anthropic.com/v1/messages",
                client::sequence()
                    .push(reply("Util", "max_tokens"))
                    .push(reply("Utilities", "tool_use")),
            )
            .prevent_stray_requests();

        let ai = Ai::for_workspace(ws_id, None);
        let suggestion = if strict {
            let budget = RequestBudget::new(2, Duration::from_secs(10));
            ai.json_strict_bounded::<Suggestion>(CATEGORIZE, &suggestion_request(), &budget)
                .await?
                .expect("suggestion")
                .value
        } else {
            ai.json::<Suggestion>(CATEGORIZE, &suggestion_request())
                .await?
                .expect("suggestion")
                .value
        };
        assert_eq!(suggestion.category, "Utilities");
        http.assert_sent_count(2);
        http.assert_sent(|request: &Request| request.data()["max_tokens"] == 1024);
        http.assert_sent(|request: &Request| {
            let body = request.data();
            body["max_tokens"] == 2048 && body["messages"].as_array().is_some_and(|messages| messages.len() == 1)
        });
        assert_eq!(outcomes(ws_id).await?, vec![failed("truncated"), succeeded()]);
    }
    Ok(())
}

#[laravel::test]
async fn a_model_whose_reply_is_cut_off_twice_gives_way_to_the_next(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-cut-twice").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let first = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let second = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[first, second]).await?;

    let mut cut_off = openai_reply(r#"{"category":"Transp"#);
    cut_off["choices"][0]["finish_reason"] = json!("length");
    let http = client::fake()
        .with("api.openai.com/*", cut_off)
        .with(
            "api.anthropic.com/*",
            json!({ "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Fees" } }] }),
        )
        .prevent_stray_requests();

    let ai = Ai::for_workspace(ws_id, None);
    let outcome = ai
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("suggestion");
    assert_eq!(outcome.value.category, "Fees");
    http.assert_sent_count(3);
    http.assert_sent(|request: &Request| request.data()["max_completion_tokens"] == 2048);
    http.assert_not_sent(|request: &Request| request.data().to_string().contains("JSON Schema"));
    assert_eq!(
        outcomes(ws_id).await?,
        vec![failed("truncated"), failed("truncated"), succeeded()]
    );

    set_default(ws_id, "text", &[first]).await?;
    let result = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
    assert_eq!(result.unwrap_err().class(), "truncated");
    Ok(())
}

#[laravel::test]
async fn a_cut_off_reply_stays_the_reason_when_the_larger_request_fails(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-cut-then-failed").await?;
    let conn = connection(ws_id, "anthropic", None, true).await?;
    let text = model(ws_id, conn, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;

    let ai = Ai::for_workspace(ws_id, None);
    for status in [400, 504] {
        for strict in [false, true] {
            let _http = client::fake()
                .with(
                    "api.anthropic.com/v1/messages",
                    client::sequence()
                        .push(json!({ "content": [], "stop_reason": "max_tokens" }))
                        .when_empty(client::response().status(status)),
                )
                .prevent_stray_requests();
            let error = if strict {
                let budget = RequestBudget::new(2, Duration::from_secs(10));
                ai.json_strict_bounded::<Suggestion>(CATEGORIZE, &suggestion_request(), &budget)
                    .await?
                    .unwrap_err()
            } else {
                ai.json::<Suggestion>(CATEGORIZE, &suggestion_request())
                    .await?
                    .unwrap_err()
            };
            assert_eq!(error.class(), "truncated", "{status}, strict: {strict}");
        }
    }

    let mut expected = vec![failed("truncated"); 4];
    expected.extend([
        failed("timeout"),
        failed("timeout"),
        failed("unsupported"),
        failed("unsupported"),
    ]);
    expected.sort();
    assert_eq!(outcomes(ws_id).await?, expected);
    Ok(())
}

#[laravel::test]
async fn an_empty_chat_reply_moves_on_to_the_next_model(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-empty-chat").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let first = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let second = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[first, second]).await?;

    let http = client::fake()
        .with("api.openai.com/*", openai_reply(""))
        .with(
            "api.anthropic.com/*",
            json!({ "content": [{ "type": "text", "text": "Hello" }], "stop_reason": "end_turn" }),
        )
        .prevent_stray_requests();

    let outcome = Ai::for_workspace(ws_id, None)
        .text(CATEGORIZE, &AiRequest::new("Answer briefly.").text("Hi"))
        .await?
        .expect("answer");
    assert_eq!(outcome.value, "Hello");
    http.assert_sent_count(2);
    http.assert_not_sent(|request: &Request| request.data().to_string().contains("JSON Schema"));
    assert_eq!(outcomes(ws_id).await?, vec![failed("schema_invalid"), succeeded()]);
    Ok(())
}

#[laravel::test]
async fn a_text_answer_says_whether_it_was_cut_off(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-answer-cut").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let gemini = connection(ws_id, "gemini", None, true).await?;
    let openai = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let anthropic = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    let gemini = model(ws_id, gemini, "gemini-2.0-flash", json!(["text"])).await?;

    for (model_id, stop, truncated) in [
        (openai, "length", true),
        (openai, "stop", false),
        (anthropic, "max_tokens", true),
        (anthropic, "end_turn", false),
        (gemini, "MAX_TOKENS", true),
        (gemini, "STOP", false),
    ] {
        set_default(ws_id, "text", &[model_id]).await?;
        let http = client::fake()
            .with(
                "api.openai.com/*",
                json!({ "choices": [{ "message": { "content": "1. Rent" }, "finish_reason": stop }] }),
            )
            .with(
                "api.anthropic.com/*",
                json!({ "content": [{ "type": "text", "text": "1. Rent" }], "stop_reason": stop }),
            )
            .with(
                "generativelanguage.googleapis.com/*",
                json!({ "candidates": [{ "content": { "parts": [{ "text": "1. Rent" }] }, "finishReason": stop }] }),
            )
            .prevent_stray_requests();
        let outcome = Ai::for_workspace(ws_id, None)
            .text(CATEGORIZE, &AiRequest::new("List the entries.").text("Go"))
            .await?
            .expect("answer");
        assert_eq!(
            (outcome.value.as_str(), outcome.truncated),
            ("1. Rent", truncated),
            "{stop}"
        );
        http.assert_sent_count(1);
    }
    Ok(())
}

#[laravel::test]
async fn a_time_limit_covers_the_wait_for_another_reservation(_app: Application) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let (ws_id, _, text_model, user_id) = external_workspace_with_model(&external_app, "ai-row-wait").await?;
    external_app
        .scope(async move || {
            set_default(ws_id, "text", &[text_model]).await?;
            let subq = connection(ws_id, "subq", None, true).await?;
            let snap = model(ws_id, subq, "subq-snap-1.3", json!(["decision"])).await?;
            set_default(ws_id, "decision", &[snap]).await
        })
        .await?;

    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let lock_app = external_app.clone();
    let lock_holder = laravel::task::spawn(async move {
        lock_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    let key = format!("ai-usage:{ws_id}");
                    db::query!(tx, "SELECT pg_advisory_xact_lock(hashtextextended({key}, 0))")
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
    locked_rx.await.expect("lock acquired");

    let limit = Duration::from_millis(300);
    let runs = external_app.scope(async move || {
        let http = client::fake().prevent_stray_requests();
        let ai = Ai::for_workspace(ws_id, None).until(Instant::now() + limit);
        let suggested = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;

        let question = DecisionRequest::new("Electric bill").question(
            "category",
            Question::choice("Classify this transaction", [("utilities", None), ("rent", None)]),
        );
        let ai = Ai::for_workspace(ws_id, None).until(Instant::now() + limit);
        let decided = ai.decide(DECIDE, &question).await?;

        let planned = Ai::for_workspace(ws_id, None)
            .json_strict_bounded::<Suggestion>(CATEGORIZE, &suggestion_request(), &RequestBudget::new(2, limit))
            .await?;
        http.assert_nothing_sent();
        Ok::<_, laravel::Error>([suggested.err(), decided.err(), planned.err()])
    });
    let errors = tokio::time::timeout(Duration::from_secs(20), runs).await;

    let _ = release_tx.send(());
    lock_holder.await.expect("lock holder")?;
    let rows = external_app.scope(async move || invocations(ws_id).await).await?;
    cleanup_external_fixtures(&external_app, [(ws_id, user_id)]).await?;

    let errors = errors.expect("every run ends while the token is held")?;
    assert_eq!(errors, [const { Some(AiError::Timeout) }; 3]);
    assert!(rows.is_empty(), "{rows:?}");
    Ok(())
}

#[laravel::test]
async fn a_refused_reply_is_not_repeated_and_the_next_model_answers(app: Application) -> laravel::Result<()> {
    for (slug, kind, model_id, reply, class, tokens_in) in [
        (
            "ai-refused-anthropic",
            "anthropic",
            "claude-haiku-4-5",
            json!({ "content": [], "stop_reason": "refusal", "usage": { "input_tokens": 90, "output_tokens": 3 } }),
            "refused",
            Some(90),
        ),
        (
            "ai-refused-openai",
            "openai",
            "gpt-4.1-mini",
            json!({
                "choices": [{ "message": { "content": null, "refusal": "I can't help with that." }, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 90, "completion_tokens": 3 },
            }),
            "refused",
            Some(90),
        ),
        (
            "ai-filtered-openai",
            "openai",
            "gpt-4.1-mini",
            json!({
                "choices": [{ "message": { "content": "{\"category\":" }, "finish_reason": "content_filter" }],
                "usage": { "prompt_tokens": 90, "completion_tokens": 3 },
            }),
            "refused",
            Some(90),
        ),
        (
            "ai-blocked-gemini",
            "gemini",
            "gemini-2.0-flash",
            json!({ "promptFeedback": { "blockReason": "SAFETY" }, "usageMetadata": { "promptTokenCount": 90 } }),
            "refused",
            Some(90),
        ),
        (
            "ai-stopped-gemini",
            "gemini",
            "gemini-2.0-flash",
            json!({ "candidates": [{ "finishReason": "SAFETY" }], "usageMetadata": { "promptTokenCount": 90 } }),
            "refused",
            Some(90),
        ),
        (
            "ai-error-openai",
            "openai",
            "gpt-4.1-mini",
            json!({ "error": { "code": 502, "message": "The upstream model failed" } }),
            "provider",
            None,
        ),
        (
            "ai-limited-openai",
            "openai",
            "gpt-4.1-mini",
            json!({ "error": { "code": 429, "message": "Too many requests" } }),
            "rate_limited",
            None,
        ),
        (
            "ai-uncoded-openai",
            "openai",
            "gpt-4.1-mini",
            json!({ "error": { "code": "overloaded", "message": "Try again later" } }),
            "provider",
            None,
        ),
    ] {
        let ws_id = workspace(&app, slug).await?;
        let first = connection(ws_id, kind, None, true).await?;
        let backup = connection(ws_id, "openai_compatible", Some("https://backup.example.test/v1"), true).await?;
        let first = model(ws_id, first, model_id, json!(["text"])).await?;
        let backup = model(ws_id, backup, "backup-model", json!(["text"])).await?;
        set_default(ws_id, "text", &[first, backup]).await?;

        let http = client::fake()
            .with("api.anthropic.com/*", reply.clone())
            .with("api.openai.com/*", reply.clone())
            .with("generativelanguage.googleapis.com/*", reply)
            .with("backup.example.test/*", openai_reply(r#"{"category":"Fees"}"#))
            .prevent_stray_requests();
        let outcome = Ai::for_workspace(ws_id, None)
            .json::<Suggestion>(CATEGORIZE, &suggestion_request())
            .await?
            .expect("suggestion");
        assert_eq!(outcome.model_label, "openai_compatible · backup-model", "{slug}");
        http.assert_sent_count(2);

        let rows = invocations(ws_id).await?;
        assert_eq!(rows.len(), 2, "{slug}");
        let refused = rows.iter().find(|row| row.status == "error").expect("first attempt");
        assert_eq!(refused.error_class.as_deref(), Some(class), "{slug}");
        assert_eq!(refused.tokens_in, tokens_in, "{slug}");
    }
    Ok(())
}

#[laravel::test]
async fn a_key_that_cannot_be_decrypted_is_passed_over_without_using_the_cap(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-unreadable-key").await?;
    let unreadable = connection(ws_id, "subq", None, true).await?;
    let good = connection(ws_id, "openai", None, true).await?;
    let savant = model(ws_id, unreadable, "subq-savant-1.4", json!(["text"])).await?;
    let snap = model(ws_id, unreadable, "subq-snap-1.3", json!(["decision"])).await?;
    let backup = model(ws_id, good, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[savant]).await?;
    set_default(ws_id, "decision", &[snap]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_connections SET api_key_encrypted = 'not-a-sealed-value' WHERE id = {unreadable}")
            .update()
            .await?;
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 1 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;

    let http = client::fake()
        .with("api.openai.com/*", openai_reply(r#"{"category":"Fees"}"#))
        .prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);
    let question = DecisionRequest::new("Electric bill").question(
        "category",
        Question::choice("Classify this transaction", [("utilities", None), ("rent", None)]),
    );
    let budget = RequestBudget::new(2, Duration::from_secs(10));
    for error in [
        ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?.err(),
        ai.json_strict_bounded::<Suggestion>(CATEGORIZE, &suggestion_request(), &budget)
            .await?
            .err(),
        ai.decide(DECIDE, &question).await?.err(),
    ] {
        assert_eq!(error.expect("no usable key").class(), "key_unreadable");
    }
    http.assert_nothing_sent();

    set_default(ws_id, "text", &[savant, backup]).await?;
    let outcome = ai
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("suggestion");
    assert_eq!(outcome.model_label, "openai · gpt-4.1-mini");
    http.assert_sent_count(1);
    assert_eq!(outcomes(ws_id).await?, vec![succeeded()]);

    // The planner has no other model to turn to here, so it asks the busy one again.
    set_default(ws_id, "text", &[backup, savant]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 3 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let http = client::fake()
        .with(
            "api.openai.com/*",
            client::sequence()
                .push(client::response().status(503))
                .push(openai_reply(r#"{"category":"Fees"}"#)),
        )
        .prevent_stray_requests();
    let budget = RequestBudget::new(2, Duration::from_secs(10));
    ai.json_strict_bounded::<Suggestion>(CATEGORIZE, &suggestion_request(), &budget)
        .await?
        .expect("suggestion");
    http.assert_sent_count(2);

    let status: Option<String> = with_admin_context(async move || {
        db::query!("SELECT status FROM ai_connections WHERE id = {unreadable}")
            .scalar()
            .await
    })
    .await?;
    assert_eq!(status.as_deref(), Some("untested"));
    Ok(())
}

#[laravel::test]
async fn the_error_of_a_model_that_was_asked_comes_before_an_unreadable_key(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-busy-then-unreadable").await?;
    let good = connection(ws_id, "subq", None, true).await?;
    let unreadable = connection(ws_id, "subq", None, true).await?;
    for (capability, model_id) in [("text", "subq-savant-1.4"), ("decision", "subq-snap-1.3")] {
        let asked = model(ws_id, good, model_id, json!([capability])).await?;
        let passed_over = model(ws_id, unreadable, model_id, json!([capability])).await?;
        set_default(ws_id, capability, &[asked, passed_over]).await?;
    }
    with_admin_context(async move || {
        db::query!("UPDATE ai_connections SET api_key_encrypted = 'not-a-sealed-value' WHERE id = {unreadable}")
            .update()
            .await
    })
    .await?;

    let _http = client::fake().with("api.subq.ai/*", 503).prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);
    let question = DecisionRequest::new("Electric bill").question(
        "category",
        Question::choice("Classify this transaction", [("utilities", None), ("rent", None)]),
    );
    let budget = RequestBudget::new(2, Duration::from_secs(10));
    for error in [
        ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?.err(),
        ai.json_strict_bounded::<Suggestion>(CATEGORIZE, &suggestion_request(), &budget)
            .await?
            .err(),
        ai.decide(DECIDE, &question).await?.err(),
    ] {
        assert_eq!(error, Some(AiError::Provider(503)));
    }
    Ok(())
}

#[laravel::test]
async fn chat_raises_the_token_limit_only_for_models_that_think_first(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-thinking-chat").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    for (model_id, limit) in [("gpt-5", 2048), ("gpt-4.1-mini", 1024)] {
        let text = model(ws_id, openai, model_id, json!(["text"])).await?;
        set_default(ws_id, "text", &[text]).await?;
        let http = client::fake()
            .with("api.openai.com/*", openai_reply("Hello"))
            .prevent_stray_requests();
        Ai::for_workspace(ws_id, None)
            .text(CATEGORIZE, &AiRequest::new("Answer briefly.").text("Hi"))
            .await?
            .expect("answer");
        http.assert_sent(|request: &Request| {
            let body = request.data();
            body["model"] == model_id
                && body["max_completion_tokens"] == limit
                && body.get("reasoning_effort").is_none()
        });
    }
    Ok(())
}

#[test]
fn models_that_think_by_default_are_recognised_by_provider_and_id() {
    for (kind, model_id, thinks) in [
        (AiProviderKind::Anthropic, "claude-haiku-5-5", true),
        (AiProviderKind::Anthropic, "claude-sonnet-5-5", true),
        (AiProviderKind::Anthropic, "claude-opus-6", true),
        (AiProviderKind::Anthropic, "claude-haiku-4-5", false),
        (AiProviderKind::Anthropic, "claude-opus-4-8", false),
        (AiProviderKind::Gemini, "gemini-2.5-flash", true),
        (AiProviderKind::Gemini, "models/gemini-3-pro-preview", true),
        (AiProviderKind::Gemini, "gemini-2.0-flash", false),
        (AiProviderKind::OpenAiCompatible, "openai/gpt-5-mini", true),
        (AiProviderKind::OpenAiCompatible, "openai/gpt-4.1-mini", false),
        (AiProviderKind::OpenAi, "gpt-5-mini", true),
        (AiProviderKind::OpenAi, "gpt-6.2-astra", true),
        (AiProviderKind::OpenAi, "gpt-5-chat-latest", false),
        (AiProviderKind::SubQ, "subq-savant-1.4", true),
        (AiProviderKind::SubQ, "subq-snap-1.3", false),
    ] {
        assert_eq!(providers::thinks_by_default(kind, model_id), thinks, "{model_id}");
    }

    // Thinking first does not put a model in the slower families that the planner gives more time.
    for (kind, model_id) in [
        (AiProviderKind::Anthropic, "claude-haiku-5-5"),
        (AiProviderKind::Gemini, "gemini-2.5-flash"),
        (AiProviderKind::OpenAiCompatible, "openai/gpt-5-mini"),
    ] {
        assert!(!providers::is_reasoning_model(kind, model_id), "{model_id}");
    }
}

#[laravel::test]
async fn a_redirect_from_a_provider_is_not_followed(_app: Application) -> laravel::Result<()> {
    let elsewhere = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let head = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://{}/v1/messages\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        elsewhere.local_addr().unwrap()
    );
    let (base_url, _served) = streaming_provider(head, Vec::new(), Duration::ZERO, 0).await;
    let target = ProviderTarget {
        kind: AiProviderKind::Anthropic,
        model_id: "claude-haiku-4-5",
        ..local_provider(&base_url)
    };

    let request = AiRequest::new("Say hello.").text("Hi").timeout(Duration::from_secs(2));
    let reply = providers::complete(&target, &request).await;
    assert_eq!(reply.unwrap_err(), AiError::Provider(307));
    let visitor = tokio::time::timeout(Duration::from_millis(200), elsewhere.accept()).await;
    assert!(visitor.is_err());
    Ok(())
}

async fn set_limits(ws_id: Uuid, budget_usd: Option<&str>, request_cap: Option<i32>) -> laravel::Result<()> {
    let budget_usd = budget_usd.map(str::to_string);
    with_admin_context(async move || {
        db::query!(
            "UPDATE workspaces SET ai_monthly_budget_usd = {budget_usd}::numeric, ai_monthly_request_cap = {request_cap}
             WHERE id = {ws_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

/// Status, error class and number of HTTP requests of each call, in order.
async fn tries(ws_id: Uuid) -> laravel::Result<Vec<String>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT concat_ws(' ', status, error_class, http_attempts) FROM ai_invocations
             WHERE workspace_id = {ws_id} ORDER BY created_at, id"
        )
        .select_as()
        .await
    })
    .await
}

#[laravel::test]
async fn a_call_has_one_row_with_all_its_tries_and_stops_at_the_request_cap(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-tries").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;
    let ai = Ai::for_workspace(ws_id, None);
    let ask = async || ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await;
    let good = openai_reply(r#"{"category":"Meals"}"#);

    let http = client::fake()
        .with(
            "api.openai.com/*",
            client::sequence().push(503).push(503).push(good.clone()),
        )
        .prevent_stray_requests();
    ask().await?.expect("third try");
    http.assert_sent_count(3);

    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(400).push(good))
        .prevent_stray_requests();
    ask().await?.expect("answer without the native schema");
    http.assert_sent_count(2);
    assert_eq!(tries(ws_id).await?, ["ok 3", "ok 2"]);

    // Five are used, so this call may be sent twice.
    set_limits(ws_id, None, Some(7)).await?;
    let http = client::fake().with("api.openai.com/*", 503).prevent_stray_requests();
    assert_eq!(ask().await?.unwrap_err(), AiError::Provider(503));
    http.assert_sent_count(2);
    assert_eq!(ask().await?.unwrap_err(), AiError::RequestCap);
    http.assert_sent_count(2);

    set_limits(ws_id, None, Some(8)).await?;
    let http = client::fake().with("api.openai.com/*", 400).prevent_stray_requests();
    assert_eq!(ask().await?.unwrap_err(), AiError::RequestCap);
    http.assert_sent_count(1);
    assert_eq!(
        tries(ws_id).await?[2..],
        ["error provider 2", "rejected budget 0", "error budget 1"]
    );
    Ok(())
}

#[laravel::test]
async fn a_call_that_was_never_sent_does_not_count(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-unsent").await?;
    let blocked = connection(ws_id, "openai_compatible", Some("https://169.254.169.254/v1"), false).await?;
    let blocked = model(ws_id, blocked, "any", json!(["text"])).await?;
    let openai = connection(ws_id, "openai", None, false).await?;
    let openai = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[blocked, openai]).await?;
    set_limits(ws_id, None, Some(1)).await?;

    let _http = client::fake().with("api.openai.com/*", 422).prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);
    let refused = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
    assert_eq!(refused.unwrap_err(), AiError::Unsupported);
    assert_eq!(tries(ws_id).await?, ["rejected blocked_url 0", "error unsupported 1"]);
    Ok(())
}

#[laravel::test]
async fn a_reply_without_token_counts_has_an_unknown_cost(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-unknown-cost").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;

    let mut uncounted = openai_reply(r#"{"category":"Meals"}"#);
    uncounted["usage"] = Value::Null;
    let _http = client::fake()
        .with(
            "api.openai.com/*",
            client::sequence()
                .push(uncounted)
                .push(openai_reply(r#"{"category":"Meals"}"#)),
        )
        .prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);
    for _ in 0..2 {
        ai.json::<Suggestion>(CATEGORIZE, &suggestion_request())
            .await?
            .expect("answer");
    }
    let mut costs: Vec<_> = invocations(ws_id).await?.into_iter().map(|row| row.cost).collect();
    costs.sort();
    assert_eq!(costs, [None, Some("0.001200".to_string())]);

    let month = with_admin_context(async move || usage::this_month(ws_id).await).await?;
    assert_eq!(
        (month.requests, month.known_cost_usd.as_str(), month.calls_without_cost),
        (2, "0.001200", 1)
    );
    Ok(())
}

#[laravel::test]
async fn a_model_without_prices_is_passed_over(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-no-price").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let unpriced = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let priced = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET output_price_per_mtok = NULL WHERE id = {unpriced}")
            .update()
            .await
    })
    .await?;
    set_default(ws_id, "text", &[unpriced, priced]).await?;

    let http = client::fake()
        .with("api.openai.com/*", openai_reply(r#"{"category":"Meals"}"#))
        .with(
            "api.anthropic.com/*",
            json!({ "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Fees" } }] }),
        )
        .prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);
    let outcome = ai
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("answer");
    assert_eq!(outcome.value.category, "Fees");
    http.assert_sent_count(1);

    set_default(ws_id, "text", &[unpriced]).await?;
    let error = ai
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .unwrap_err();
    assert_eq!(error, AiError::NoPrice);
    assert!(error.to_string().contains("Add them in the AI settings"));
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn a_task_with_its_own_models_leaves_them_only_when_none_is_usable_for_another_reason_than_the_price(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-own-price").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let unpriced = model(ws_id, openai, "gpt-unpriced", json!(["text"])).await?;
    let off = model(ws_id, openai, "gpt-off", json!(["text"])).await?;
    let deleted = str::uuid();
    let priced = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let default = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[default]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = NULL WHERE id IN ({unpriced}, {off})")
            .update()
            .await?;
        db::query!("UPDATE ai_models SET enabled = false WHERE id = {off}")
            .update()
            .await
    })
    .await?;
    let ai = Ai::for_workspace(ws_id, None);

    for (own, answer) in [
        (vec![unpriced], Err(AiError::NoPrice)),
        (vec![deleted, off, unpriced], Err(AiError::NoPrice)),
        (vec![unpriced, priced], Ok("Own".to_string())),
        (vec![off], Ok("Default".to_string())),
        (vec![deleted], Ok("Default".to_string())),
    ] {
        let model_ids = serde_json::to_string(&own).unwrap();
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO ai_task_overrides (id, workspace_id, task, model_ids)
                 VALUES (gen_random_uuid(), {ws_id}, 'bank_import_classification_structured', {model_ids}::jsonb)
                 ON CONFLICT (workspace_id, task) DO UPDATE SET model_ids = EXCLUDED.model_ids"
            )
            .insert()
            .await
        })
        .await?;
        let http = client::fake()
            .with("api.openai.com/*", openai_reply(r#"{"category":"Own"}"#))
            .with(
                "api.anthropic.com/*",
                json!({ "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Default" } }] }),
            )
            .prevent_stray_requests();
        let result = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
        http.assert_sent_count(usize::from(answer.is_ok()));
        assert_eq!(result.map(|outcome| outcome.value.category), answer);
    }
    Ok(())
}

#[laravel::test]
async fn a_call_still_names_its_model_and_prompt_after_the_connection_is_deleted(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-provenance").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;
    let _http = client::fake()
        .with("api.openai.com/*", openai_reply(r#"{"category":"Meals"}"#))
        .prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);
    let mut other_prompt = suggestion_request();
    other_prompt.system.push_str(" Be brief.");
    for request in [
        suggestion_request(),
        suggestion_request().text("Another line of the bank"),
        other_prompt,
    ] {
        ai.json::<Suggestion>(CATEGORIZE, &request).await?.expect("answer");
    }

    type Call = (Option<Uuid>, Option<String>, Option<String>, String);
    let rows: Vec<Call> = with_admin_context(async move || {
        db::query!("DELETE FROM ai_connections WHERE id = {conn}")
            .delete()
            .await?;
        db::query!(
            "SELECT model_id, provider_kind, model_name, prompt_fingerprint FROM ai_invocations
             WHERE workspace_id = {ws_id} ORDER BY created_at, id"
        )
        .select_as()
        .await
    })
    .await?;
    for (model_id, kind, name, fingerprint) in &rows {
        assert_eq!(*model_id, None);
        assert_eq!(
            (kind.as_deref(), name.as_deref()),
            (Some("openai"), Some("gpt-4.1-mini"))
        );
        assert_eq!(fingerprint.len(), 16);
    }
    assert_eq!(rows[0].3, rows[1].3);
    assert_ne!(rows[0].3, rows[2].3);
    Ok(())
}

#[laravel::test]
async fn a_connection_with_a_refused_key_is_asked_last(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-refused-last").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let first = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let second = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[first, second]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_connections SET status = 'invalid' WHERE id = {openai}")
            .update()
            .await
    })
    .await?;

    let http = client::fake()
        .with("api.openai.com/*", 401)
        .with(
            "api.anthropic.com/*",
            json!({ "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Fees" } }] }),
        )
        .prevent_stray_requests();
    let ai = Ai::for_workspace(ws_id, None);
    let outcome = ai
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("answer");
    assert_eq!(outcome.value.category, "Fees");
    http.assert_sent_count(1);

    set_default(ws_id, "text", &[first]).await?;
    let alone = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
    assert_eq!(alone.unwrap_err(), AiError::Auth);
    Ok(())
}

/// Runs the database function `a_call_ends` each time a call is finalized.
async fn watch_the_end_of_calls() -> laravel::Result<()> {
    db::query!(
        "CREATE TRIGGER a_call_ends AFTER UPDATE OF status ON ai_invocations
         FOR EACH ROW EXECUTE FUNCTION a_call_ends()"
    )
    .statement()
    .await?;
    Ok(())
}

#[laravel::test]
async fn an_answer_is_returned_when_its_outcome_cannot_be_saved(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-unsaved-outcome").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;
    with_admin_context(async || {
        db::query!(
            "CREATE FUNCTION a_call_ends() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 RAISE EXCEPTION 'the disk is full';
                 RETURN NEW;
             END $$"
        )
        .statement()
        .await?;
        watch_the_end_of_calls().await
    })
    .await?;
    let _http = client::fake()
        .with("api.openai.com/*", openai_reply(r#"{"category":"Meals"}"#))
        .prevent_stray_requests();

    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("answer");
    assert_eq!(outcome.value.category, "Meals");
    assert_eq!(tries(ws_id).await?, ["reserved 1"]);
    Ok(())
}

#[laravel::test]
async fn a_model_that_is_deleted_during_a_call_is_passed_over(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-model-gone").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let anthropic = connection(ws_id, "anthropic", None, true).await?;
    let first = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let deleted = model(ws_id, openai, "gpt-deleted", json!(["text"])).await?;
    let third = model(ws_id, anthropic, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[first, deleted, third]).await?;
    with_admin_context(async || {
        db::query!(
            "CREATE FUNCTION a_call_ends() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 DELETE FROM ai_models WHERE model_id = 'gpt-deleted';
                 RETURN NEW;
             END $$"
        )
        .statement()
        .await?;
        watch_the_end_of_calls().await
    })
    .await?;

    let http = client::fake()
        .with("api.openai.com/*", 401)
        .with(
            "api.anthropic.com/*",
            json!({ "content": [{ "type": "tool_use", "name": "emit_result", "input": { "category": "Fees" } }] }),
        )
        .prevent_stray_requests();
    let outcome = Ai::for_workspace(ws_id, None)
        .json::<Suggestion>(CATEGORIZE, &suggestion_request())
        .await?
        .expect("answer");
    assert_eq!(outcome.value.category, "Fees");
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_model_that_loses_its_price_during_a_call_is_passed_over(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-model-unpriced").await?;
    let openai = connection(ws_id, "openai", None, true).await?;
    let first = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    let unpriced = model(ws_id, openai, "gpt-unpriced", json!(["text"])).await?;
    let third = model(ws_id, openai, "gpt-4.1", json!(["text"])).await?;
    with_admin_context(async || {
        db::query!(
            "CREATE FUNCTION a_call_ends() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 UPDATE ai_models SET input_price_per_mtok = NULL WHERE model_id = 'gpt-unpriced';
                 RETURN NEW;
             END $$"
        )
        .statement()
        .await?;
        watch_the_end_of_calls().await
    })
    .await?;
    let ai = Ai::for_workspace(ws_id, None);

    for bounded in [false, true] {
        for (chain, sent, answer) in [
            (vec![first, unpriced, third], 2, Ok("Fees".to_string())),
            (vec![first, unpriced], 1, Err(AiError::Refused)),
        ] {
            set_default(ws_id, "text", &chain).await?;
            with_admin_context(async move || {
                db::query!("UPDATE ai_models SET input_price_per_mtok = 1 WHERE id = {unpriced}")
                    .update()
                    .await
            })
            .await?;
            let mut declined = openai_reply("");
            declined["choices"][0]["message"]["refusal"] = json!("No");
            let http = client::fake()
                .with(
                    "api.openai.com/*",
                    client::sequence()
                        .push(declined)
                        .push(openai_reply("{\"category\": \"Fees\"}")),
                )
                .prevent_stray_requests();
            let request = suggestion_request();
            let result = if bounded {
                let budget = RequestBudget::new(3, Duration::from_secs(10));
                ai.json_strict_bounded::<Suggestion>(CATEGORIZE, &request, &budget)
                    .await?
                    .map(|outcome| outcome.value.category)
            } else {
                ai.json::<Suggestion>(CATEGORIZE, &request)
                    .await?
                    .map(|outcome| outcome.value.category)
            };
            assert_eq!(result, answer, "bounded: {bounded}");
            http.assert_sent_count(sent);
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_reservation_left_open_for_an_hour_is_closed_and_still_counts(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-abandoned").await?;
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_invocations (id, workspace_id, task, capability, status, created_at)
             VALUES (gen_random_uuid(), {ws_id}, 'old', 'text', 'reserved', now() - INTERVAL '61 minutes'),
                    (gen_random_uuid(), {ws_id}, 'new', 'text', 'reserved', now() - INTERVAL '59 minutes')"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    usage::close_abandoned().await?;
    assert_eq!(tries(ws_id).await?, ["error abandoned 1", "reserved 1"]);
    Ok(())
}

#[laravel::test]
async fn no_provider_is_called_while_a_transaction_is_open(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-in-transaction").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[text]).await?;
    let http = client::fake().prevent_stray_requests();

    let refused = with_admin_context(async move || {
        Ai::for_workspace(ws_id, None)
            .json::<Suggestion>(CATEGORIZE, &suggestion_request())
            .await
    })
    .await?;
    assert_eq!(refused.unwrap_err(), AiError::InTransaction);
    http.assert_nothing_sent();
    assert_eq!(tries(ws_id).await?, ["rejected in_transaction 0"]);
    Ok(())
}

#[laravel::test]
async fn a_waiting_reservation_ends_at_the_deadline_or_after_three_seconds(_app: Application) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let (ws_id, _, model_id, user_id) = external_workspace_with_model(&external_app, "ai-locked").await?;
    let waits = external_app
        .scope(async move || {
            set_default(ws_id, "text", &[model_id]).await?;
            let http = client::fake().prevent_stray_requests();
            let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
            let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
            let holder = laravel::task::spawn(async move {
                with_admin_context(async move || {
                    let key = format!("ai-usage:{ws_id}");
                    db::query!("SELECT pg_advisory_xact_lock(hashtextextended({key}, 0))")
                        .statement()
                        .await?;
                    let _ = locked_tx.send(());
                    let _ = release_rx.await;
                    Ok(())
                })
                .await
            });
            locked_rx.await.expect("lock acquired");

            let mut waits = Vec::new();
            for deadline in [Some(Duration::from_secs(1)), None] {
                let started = Instant::now();
                let mut ai = Ai::for_workspace(ws_id, None);
                if let Some(deadline) = deadline {
                    ai = ai.until(started + deadline);
                }
                let result = ai.json::<Suggestion>(CATEGORIZE, &suggestion_request()).await?;
                waits.push((result.unwrap_err(), started.elapsed()));
            }
            let _ = release_tx.send(());
            holder.await.expect("lock holder")?;
            http.assert_nothing_sent();
            Ok::<_, laravel::Error>(waits)
        })
        .await;
    cleanup_external_fixtures(&external_app, [(ws_id, user_id)]).await?;
    let waits = waits?;
    assert!(waits.iter().all(|(error, _)| *error == AiError::Timeout));
    assert!(waits[0].1 < Duration::from_millis(2500), "{waits:?}");
    assert!((3..10).contains(&waits[1].1.as_secs()), "{waits:?}");
    Ok(())
}

#[laravel::test]
async fn an_import_that_holds_the_workspace_does_not_hold_up_a_reservation(_app: Application) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let (ws_id, connection_id, model_id, user_id) = external_workspace_with_model(&external_app, "ai-import").await?;
    let outcome = external_app
        .scope(async move || {
            let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
            let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
            let import = laravel::task::spawn(async move {
                with_admin_context(async move || {
                    db::query!("SELECT id FROM workspaces WHERE id = {ws_id} FOR SHARE")
                        .statement()
                        .await?;
                    let _ = locked_tx.send(());
                    let _ = release_rx.await;
                    Ok(())
                })
                .await
            });
            locked_rx.await.expect("lock acquired");

            let outcome = usage::reserve(usage::Reservation {
                workspace_id: ws_id,
                user_id: None,
                task: "during_an_import",
                capability: "text",
                connection_id,
                model_id,
                prompt_fingerprint: None,
                estimate: ESTIMATE,
            })
            .await;
            let _ = release_tx.send(());
            import.await.expect("import task")?;
            outcome
        })
        .await;
    cleanup_external_fixtures(&external_app, [(ws_id, user_id)]).await?;
    assert!(matches!(outcome?, usage::ReservationOutcome::Reserved { .. }));
    Ok(())
}

#[laravel::test]
async fn the_migrations_name_old_calls_and_empty_the_unknown_costs(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-old-calls").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let text = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    let calls: Vec<String> = db::transaction(async |tx| {
        db::query!(
            tx,
            "ALTER TABLE ai_invocations DROP COLUMN provider_kind, DROP COLUMN model_name,
                 DROP COLUMN prompt_fingerprint, DROP COLUMN http_attempts"
        )
        .statement()
        .await?;
        db::query!(
            tx,
            "INSERT INTO ai_invocations
                 (id, workspace_id, task, capability, connection_id, model_id, status, tokens_in, tokens_out, cost_usd)
             VALUES
                 (gen_random_uuid(), {ws_id}, 'a priced', 'text', {conn}, {text}, 'ok', 10, 5, 0.5),
                 (gen_random_uuid(), {ws_id}, 'b free', 'text', {conn}, {text}, 'ok', 10, 5, 0),
                 (gen_random_uuid(), {ws_id}, 'c uncounted', 'text', NULL, NULL, 'ok', NULL, NULL, 0),
                 (gen_random_uuid(), {ws_id}, 'd refused', 'text', NULL, NULL, 'rejected', NULL, NULL, NULL)"
        )
        .insert()
        .await?;
        keep_the_model_and_the_tries::migrate(tx).await?;
        keep_an_unknown_ai_cost_empty::migrate(tx).await?;
        db::query!(
            tx,
            "SELECT concat_ws(' | ', task, coalesce(provider_kind, '-'), coalesce(model_name, '-'), http_attempts,
                              coalesce(trim_scale(cost_usd)::text, '-'))
             FROM ai_invocations WHERE workspace_id = {ws_id} ORDER BY task"
        )
        .select_as()
        .await
    })
    .await?;
    assert_eq!(
        calls,
        [
            "a priced | openai | gpt-4.1-mini | 1 | 0.5",
            "b free | openai | gpt-4.1-mini | 1 | 0",
            "c uncounted | - | - | 1 | -",
            "d refused | - | - | 0 | -",
        ]
    );
    Ok(())
}
