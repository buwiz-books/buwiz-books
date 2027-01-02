use std::net::TcpListener;
use std::time::{Duration, Instant};

use app::ai::Ai;
use app::assistant::plan::ASSISTANT_PLAN;
use app::models::{User, WorkspaceRole};
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::{Method, client};
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";
const VISION_ANSWER: &str = r#"{"code":"K7P3Q","rows":[{"description":"Office rent","amount":"18,500.00"},{"description":"Internet bill","amount":"2,199.00"},{"description":"Client payment","amount":"45,000.00"}]}"#;

async fn make_user(name: &str, email: &str) -> laravel::Result<User> {
    let pw = Password::from("AiSettings!2026");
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

async fn add_member(ws_id: Uuid, user: &User, role: WorkspaceRole) -> laravel::Result<()> {
    let id = str::uuid();
    let user_id = user.id as i64;
    let role = role.as_str();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({id}, {ws_id}, {user_id}, {role})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

async fn add_openai(app: &Application, owner: &User, slug: &str) -> String {
    let resp = app
        .post(format!("/w/{slug}/ai/connections"))
        .acting_as(owner)
        .json(json!({ "kind": "openai", "label": "OpenAI", "api_key": FAKE_KEY }))
        .await;
    resp.assert_status(201);
    resp.json()["connection_id"].as_str().unwrap().to_string()
}

async fn add_model(app: &Application, owner: &User, slug: &str, connection_id: &str, capabilities: Value) -> String {
    let resp = app
        .post(format!("/w/{slug}/ai/models"))
        .acting_as(owner)
        .json(json!({
            "connection_id": connection_id,
            "model_id": "gpt-4.1-mini",
            "capabilities": capabilities,
            "input_price_per_mtok": "0.40",
            "output_price_per_mtok": "1.60",
        }))
        .await;
    resp.assert_status(201);
    resp.json()["model_id"].as_str().unwrap().to_string()
}

fn openai_reply(content: &str) -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": content } }],
        "usage": { "prompt_tokens": 900, "completion_tokens": 40 },
    })
}

#[laravel::test]
async fn owner_sets_up_connections_models_defaults_and_budget_without_seeing_keys(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-settings.test").await?;
    create_workspace(&app, &owner, "ai-settings").await;

    let resp = app
        .post("/w/ai-settings/ai/connections")
        .acting_as(&owner)
        .json(json!({ "kind": "openai", "label": "OpenAI", "api_key": FAKE_KEY }))
        .await;
    resp.assert_status(201);
    let body = resp.json();
    assert!(!body.to_string().contains(FAKE_KEY));
    assert!(!body.to_string().contains("api_key_encrypted"));
    assert_eq!(body["connections"][0]["key_mask"], "sk-…WXYZ");
    assert_eq!(body["connections"][0]["status"], "untested");
    let connection_id = body["connection_id"].as_str().unwrap().to_string();

    for base_url in [
        None,
        Some("http://169.254.169.254/v1"),
        Some("https://openrouter.example.test/api/v1?key=1"),
        Some("https://openrouter.example.test/api/v1#fragment"),
    ] {
        app.post("/w/ai-settings/ai/connections")
            .acting_as(&owner)
            .json(json!({ "kind": "openai_compatible", "label": "Free", "base_url": base_url, "api_key": FAKE_KEY }))
            .await
            .assert_status(422);
    }

    let resp = app
        .post("/w/ai-settings/ai/models")
        .acting_as(&owner)
        .json(json!({ "connection_id": connection_id, "model_id": "gpt-4.1-mini", "capabilities": ["text", "telepathy"] }))
        .await;
    resp.assert_status(422);

    let model_id = add_model(&app, &owner, "ai-settings", &connection_id, json!(["text", "vision"])).await;

    app.put("/w/ai-settings/ai/defaults/decision")
        .acting_as(&owner)
        .json(json!({ "model_ids": [model_id] }))
        .await
        .assert_status(422);

    let resp = app
        .put("/w/ai-settings/ai/defaults/vision")
        .acting_as(&owner)
        .json(json!({ "model_ids": [model_id, model_id] }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["defaults"]["vision"], json!([model_id]));

    let resp = app
        .patch(format!("/w/ai-settings/ai/models/{model_id}"))
        .acting_as(&owner)
        .json(json!({ "capabilities": ["text"], "enabled": true, "input_price_per_mtok": "0.40" }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["defaults"]["vision"], json!([]));

    let resp = app
        .patch("/w/ai-settings/ai")
        .acting_as(&owner)
        .json(json!({ "monthly_budget_usd": "25", "monthly_request_cap": 500 }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["budget"]["monthly_budget_usd"], "25.00");
    assert_eq!(resp.json()["budget"]["monthly_request_cap"], 500);

    let resp = app
        .delete(format!("/w/ai-settings/ai/connections/{connection_id}"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["connections"], json!([]));
    assert_eq!(resp.json()["models"], json!([]));
    Ok(())
}

#[laravel::test]
async fn subq_and_systemone_connection_endpoints_validate_and_normalize_base_urls(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-providers.test").await?;
    create_workspace(&app, &owner, "ai-providers").await;

    let resp = app
        .post("/w/ai-providers/ai/connections")
        .acting_as(&owner)
        .json(json!({
            "kind": "subq",
            "label": "SubQ",
            "base_url": "https://attacker.example.test/v1",
            "api_key": FAKE_KEY,
        }))
        .await;
    resp.assert_status(201);
    let body = resp.json();
    assert!(!body.to_string().contains(FAKE_KEY));
    assert_eq!(body["connections"][0]["kind"], "subq");
    assert_eq!(body["connections"][0]["base_url"], Value::Null);

    for base_url in [
        None,
        Some(""),
        Some("http://systemone.example.test"),
        Some("https://system one.example.test"),
        Some("https://systemone.example.test/v1/v1"),
        Some("https://systemone.example.test/v1?next=/systemone"),
        Some("https://systemone.example.test/v1#fragment"),
        Some("https://169.254.169.254"),
    ] {
        app.post("/w/ai-providers/ai/connections")
            .acting_as(&owner)
            .json(json!({
                "kind": "systemone_compatible",
                "label": "System One",
                "base_url": base_url,
                "api_key": FAKE_KEY,
            }))
            .await
            .assert_status(422);
    }

    let resp = app
        .post("/w/ai-providers/ai/connections")
        .acting_as(&owner)
        .json(json!({
            "kind": "systemone_compatible",
            "label": "System One",
            "base_url": "https://systemone.example.test/",
            "api_key": FAKE_KEY,
        }))
        .await;
    resp.assert_status(201);
    let body = resp.json();
    assert!(!body.to_string().contains(FAKE_KEY));
    let connection_id = body["connection_id"].as_str().unwrap().to_string();
    let systemone = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == connection_id)
        .unwrap();
    assert_eq!(systemone["base_url"], "https://systemone.example.test");

    let resp = app
        .patch(format!("/w/ai-providers/ai/connections/{connection_id}"))
        .acting_as(&owner)
        .json(json!({ "base_url": "https://systemone.example.test/v1/" }))
        .await;
    resp.assert_status(200);
    let body = resp.json();
    let connection = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == connection_id)
        .unwrap();
    assert_eq!(connection["base_url"], "https://systemone.example.test");

    app.patch(format!("/w/ai-providers/ai/connections/{connection_id}"))
        .acting_as(&owner)
        .json(json!({ "base_url": "http://systemone.example.test" }))
        .await
        .assert_status(422);
    Ok(())
}

#[laravel::test]
async fn anthropic_connection_test_lists_conservative_text_and_vision_hints(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@anthropic-discovery.test").await?;
    create_workspace(&app, &owner, "anthropic-discovery").await;

    let resp = app
        .post("/w/anthropic-discovery/ai/connections")
        .acting_as(&owner)
        .json(json!({ "kind": "anthropic", "label": "Anthropic", "api_key": FAKE_KEY }))
        .await;
    resp.assert_status(201);
    let connection_id = resp.json()["connection_id"].as_str().unwrap().to_string();
    let _http = client::fake()
        .with(
            "api.anthropic.com/v1/models*",
            json!({ "data": [
                { "id": "claude-fable-5-2", "display_name": "Claude Fable 5.2" },
                { "id": "claude-mythos-5", "display_name": "Claude Mythos 5" },
                { "id": "claude-mythos-5-2", "display_name": "Claude Mythos 5.2" },
                { "id": "claude-opus-5-5", "display_name": "Claude Opus 5.5" },
                { "id": "claude-sonnet-5-5", "display_name": "Claude Sonnet 5.5" },
                { "id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5" },
                { "id": "claude-sonnet-4-5", "display_name": "Claude Sonnet 4.5" },
                { "id": "claude-opus-4-1", "display_name": "Claude Opus 4.1" },
                { "id": "claude-haiku-4-5", "display_name": "Claude Haiku 4.5" },
                { "id": "claude-3-7-sonnet-20250224", "display_name": "Claude Sonnet 3.7" },
                { "id": "claude-3-5-haiku-20241022", "display_name": "Claude Haiku 3.5" },
                { "id": "claude-3-opus-20240229", "display_name": "Claude Opus 3" },
                { "id": "claude-2.1", "display_name": "Claude 2.1" },
                { "id": "claude-instant-1.2", "display_name": "Claude Instant 1.2" },
                { "id": "unknown-future-model", "display_name": "Unknown Future" }
            ] }),
        )
        .prevent_stray_requests();

    let resp = app
        .post(format!("/w/anthropic-discovery/ai/connections/{connection_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    let body = resp.json();
    assert_eq!(body["ok"], true, "{body}");
    let models = body["models"].as_array().unwrap();
    assert_eq!(models.len(), 15);
    let vision = json!(["text", "vision"]);
    for model in models.iter().take(12) {
        assert_eq!(model["capability_hints"], vision, "model {}", model["id"]);
    }
    for model in models.iter().skip(12) {
        assert_eq!(model["capability_hints"], json!(["text"]), "model {}", model["id"]);
    }
    Ok(())
}

#[laravel::test]
async fn listed_models_come_with_what_they_can_do(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-hints.test").await?;
    create_workspace(&app, &owner, "ai-hints").await;
    let architecture =
        |inputs: Value, outputs: Value| json!({ "input_modalities": inputs, "output_modalities": outputs });
    let _http = client::fake()
        .with(
            "generativelanguage.googleapis.com/v1beta/models*",
            json!({ "models": [
                { "name": "models/gemini-2.5-flash", "supportedGenerationMethods": ["generateContent"] },
                { "name": "models/nano-banana-pro-preview", "supportedGenerationMethods": ["generateContent"] },
                { "name": "models/gemini-2.5-flash-preview-tts", "supportedGenerationMethods": ["generateContent"] },
                { "name": "models/gemini-decision-2" }
            ] }),
        )
        .with(
            "api.openai.com/v1/models",
            json!({ "data": [{ "id": "gpt-4.1-mini" }, { "id": "gpt-6-luna" }, { "id": "gpt-image-2" }] }),
        )
        .with(
            "router.example.test/v1/models",
            json!({ "data": [
                { "id": "a/sees", "architecture": architecture(json!(["text", "image"]), json!(["text"])) },
                { "id": "a/reads", "architecture": architecture(json!(["text"]), json!(["text"])) },
                { "id": "a/draws", "architecture": architecture(json!(["text", "image"]), json!(["image", "text"])) },
                { "id": "a/speaks", "architecture": architecture(json!(["text"]), json!(["text", "audio"])) },
                { "id": "a/plain-chat" },
                { "id": "openrouter/auto", "architecture": {
                    "input_modalities": ["text", "image"], "output_modalities": ["text", "image"], "tokenizer": "Router"
                } }
            ] }),
        )
        .prevent_stray_requests();

    for (connection, expected) in [
        (
            json!({ "kind": "gemini", "label": "Google", "api_key": FAKE_KEY }),
            json!([["text", "vision"], ["image_generation"], [], ["decision"]]),
        ),
        (
            json!({ "kind": "openai", "label": "OpenAI", "api_key": FAKE_KEY }),
            json!([["text", "vision"], ["text", "vision", "decision"], ["image_generation"]]),
        ),
        (
            json!({ "kind": "openai_compatible", "label": "Router", "base_url": "https://router.example.test/v1", "api_key": FAKE_KEY }),
            json!([
                ["text", "vision"],
                ["text"],
                ["image_generation"],
                [],
                ["text"],
                ["text", "vision"]
            ]),
        ),
    ] {
        let resp = app
            .post("/w/ai-hints/ai/connections")
            .acting_as(&owner)
            .json(connection)
            .await;
        resp.assert_status(201);
        let connection_id = resp.json()["connection_id"].as_str().unwrap().to_string();
        let resp = app
            .post(format!("/w/ai-hints/ai/connections/{connection_id}/test"))
            .acting_as(&owner)
            .await;
        resp.assert_status(200);
        let hints: Vec<Value> = resp.json()["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|model| model["capability_hints"].clone())
            .collect();
        assert_eq!(json!(hints), expected);
    }
    Ok(())
}

#[laravel::test]
async fn subq_and_systemone_connection_tests_list_models_with_capability_hints(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-discovery.test").await?;
    create_workspace(&app, &owner, "ai-discovery").await;

    let resp = app
        .post("/w/ai-discovery/ai/connections")
        .acting_as(&owner)
        .json(json!({ "kind": "subq", "label": "SubQ", "api_key": FAKE_KEY }))
        .await;
    resp.assert_status(201);
    let subq_id = resp.json()["connection_id"].as_str().unwrap().to_string();
    let _http = client::fake()
        .with(
            "api.subq.ai/v1/models",
            json!({ "data": [
                { "id": "subq-savant-1.4", "name": "Savant" },
                { "id": "subq-snap-1.3", "name": "Snap" },
                { "id": "other-model", "name": "Other" }
            ] }),
        )
        .prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-discovery/ai/connections/{subq_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    let body = resp.json();
    let models = body["models"].as_array().unwrap();
    assert_eq!(models[0]["capability_hints"], json!(["text", "vision"]));
    assert_eq!(models[1]["capability_hints"], json!(["decision"]));
    assert_eq!(models[2]["capability_hints"], json!([]));

    let _http = client::fake()
        .with(
            "api.subq.ai/v1/models",
            client::response().status(401).json(json!({ "error": FAKE_KEY })),
        )
        .prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-discovery/ai/connections/{subq_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert!(!resp.json().to_string().contains(FAKE_KEY));
    assert_eq!(resp.json()["ok"], false);
    assert_eq!(resp.json()["error"], "auth");
    assert_eq!(resp.json()["status"], "invalid");

    let resp = app
        .post("/w/ai-discovery/ai/connections")
        .acting_as(&owner)
        .json(json!({
            "kind": "systemone_compatible",
            "label": "System One",
            "base_url": "https://systemone.example.test",
            "api_key": FAKE_KEY,
        }))
        .await;
    resp.assert_status(201);
    let systemone_id = resp.json()["connection_id"].as_str().unwrap().to_string();
    let _http = client::fake()
        .with(
            "systemone.example.test/v1/models",
            json!({ "models": [{ "name": "snap-compatible", "description": "Decision model" }] }),
        )
        .prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-discovery/ai/connections/{systemone_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["ok"], true);
    assert_eq!(resp.json()["models"][0]["id"], "snap-compatible");
    assert_eq!(resp.json()["models"][0]["capability_hints"], json!(["decision"]));

    let _http = client::fake()
        .with(
            "systemone.example.test/v1/models",
            client::response().status(401).json(json!({ "error": FAKE_KEY })),
        )
        .prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-discovery/ai/connections/{systemone_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert!(!resp.json().to_string().contains(FAKE_KEY));
    assert_eq!(resp.json()["ok"], false);
    assert_eq!(resp.json()["error"], "auth");
    assert_eq!(resp.json()["status"], "invalid");
    Ok(())
}

#[laravel::test]
async fn testing_a_connection_lists_models_and_flags_bad_keys(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-test.test").await?;
    create_workspace(&app, &owner, "ai-test").await;
    let connection_id = add_openai(&app, &owner, "ai-test").await;

    let _http = client::fake()
        .with(
            "api.openai.com/v1/models",
            json!({ "data": [{ "id": "gpt-4.1-mini" }, { "id": "gpt-4.1" }] }),
        )
        .prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-test/ai/connections/{connection_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["ok"], true);
    assert_eq!(resp.json()["models"][0]["id"], "gpt-4.1-mini");

    let _http = client::fake()
        .with(
            "api.openai.com/*",
            client::response().status(401).json(json!({ "error": FAKE_KEY })),
        )
        .prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-test/ai/connections/{connection_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert!(!resp.json().to_string().contains(FAKE_KEY));
    assert_eq!(resp.json()["ok"], false);
    assert_eq!(resp.json()["error"], "auth");
    assert_eq!(resp.json()["status"], "invalid");
    Ok(())
}

#[laravel::test]
async fn verifying_vision_adds_and_removes_the_badge(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-verify.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-verify").await;
    let connection_id = add_openai(&app, &owner, "ai-verify").await;
    let model_id = add_model(&app, &owner, "ai-verify", &connection_id, json!(["text", "vision"])).await;
    let url = format!("/w/ai-verify/ai/models/{model_id}/verifications");

    let correct = r#"{"code":"K7P3Q","rows":[{"description":"Office rent","amount":"18,500.00"},{"description":"Internet bill","amount":"2,199.00"},{"description":"Client payment","amount":"45,000.00"}]}"#;
    let _http = client::fake()
        .with("api.openai.com/v1/chat/completions", openai_reply(correct))
        .prevent_stray_requests();
    let resp = app
        .post(&url)
        .acting_as(&owner)
        .json(json!({ "capability": "vision" }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["verification"]["passed"], true);
    assert_eq!(resp.json()["models"][0]["verified_capabilities"], json!(["vision"]));

    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(r#"{"code":"K7P3Q","rows":[]}"#),
        )
        .prevent_stray_requests();
    let resp = app
        .post(&url)
        .acting_as(&owner)
        .json(json!({ "capability": "vision" }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["verification"]["passed"], false);
    assert_eq!(resp.json()["verification"]["error"], "wrong_answer");
    assert_eq!(resp.json()["models"][0]["verified_capabilities"], json!([]));

    app.post(&url)
        .acting_as(&owner)
        .json(json!({ "capability": "decision" }))
        .await
        .assert_status(422);

    let recorded: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM ai_invocations WHERE workspace_id = {ws_id} AND task = 'verify_vision'"
        )
        .select_one_as()
        .await
        .map(Option::unwrap_or_default)
    })
    .await?;
    assert_eq!(recorded, 2);
    Ok(())
}

#[laravel::test]
async fn a_check_cut_off_by_the_token_limit_keeps_the_badge(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-cut-off.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-cut-off").await;
    let connection_id = add_openai(&app, &owner, "ai-cut-off").await;
    let model_id = add_model(&app, &owner, "ai-cut-off", &connection_id, json!(["vision"])).await;
    let verify = async || {
        let resp = app
            .post(format!("/w/ai-cut-off/ai/models/{model_id}/verifications"))
            .acting_as(&owner)
            .json(json!({ "capability": "vision" }))
            .await;
        resp.assert_status(200);
        resp.json()
    };

    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", openai_reply(VISION_ANSWER))
        .prevent_stray_requests();
    assert_eq!(verify().await["verification"]["passed"], true);
    http.assert_sent(|request| request.data()["max_completion_tokens"] == 2048);

    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            json!({
                "choices": [{ "message": { "role": "assistant", "content": "" }, "finish_reason": "length" }],
                "usage": { "prompt_tokens": 900, "completion_tokens": 2048 },
            }),
        )
        .prevent_stray_requests();
    let cut_off = verify().await;
    assert_eq!(cut_off["verification"]["passed"], false);
    assert_eq!(cut_off["verification"]["error"], "truncated");
    assert_eq!(cut_off["models"][0]["verified_capabilities"], json!(["vision"]));
    let recorded: Vec<String> = with_admin_context(async move || {
        db::query!("SELECT error_class FROM ai_invocations WHERE workspace_id = {ws_id} AND error_class IS NOT NULL")
            .select_as()
            .await
    })
    .await?;
    assert_eq!(recorded, ["truncated"]);
    Ok(())
}

#[laravel::test]
async fn a_connection_test_reports_an_unreadable_key_and_keeps_the_status(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-test-key.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-test-key").await;
    let connection_id = add_openai(&app, &owner, "ai-test-key").await;
    with_admin_context(async move || {
        db::query!(
            "UPDATE ai_connections SET api_key_encrypted = 'not-a-sealed-value', status = 'ok'
             WHERE workspace_id = {ws_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;

    let http = client::fake().prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-test-key/ai/connections/{connection_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert_eq!(
        resp.json(),
        json!({ "ok": false, "status": "ok", "error": "key_unreadable", "models": [] })
    );
    http.assert_nothing_sent();
    let resp = app.get("/w/ai-test-key/ai").acting_as(&owner).await;
    assert_eq!(resp.json()["connections"][0]["status"], "ok");
    assert_eq!(resp.json()["connections"][0]["last_tested_at"], Value::Null);
    Ok(())
}

#[laravel::test]
async fn a_check_is_refused_for_work_the_provider_cannot_do(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-check-served.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-check-served").await;
    let connection_id = add_openai(&app, &owner, "ai-check-served").await;
    let model_id = add_model(&app, &owner, "ai-check-served", &connection_id, json!(["decision"])).await;

    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(r#"{"labels":["utilities","transport","payroll"]}"#),
        )
        .prevent_stray_requests();
    let resp = app
        .post(format!("/w/ai-check-served/ai/models/{model_id}/verifications"))
        .acting_as(&owner)
        .json(json!({ "capability": "decision" }))
        .await;
    resp.assert_status(422);
    http.assert_nothing_sent();

    let resp = app.get("/w/ai-check-served/ai").acting_as(&owner).await;
    assert_eq!(resp.json()["models"][0]["verified_capabilities"], json!([]));
    let recorded: i64 = with_admin_context(async move || {
        db::query!("SELECT COUNT(*)::bigint FROM ai_invocations WHERE workspace_id = {ws_id}")
            .select_one_as()
            .await
            .map(Option::unwrap_or_default)
    })
    .await?;
    assert_eq!(recorded, 0);
    Ok(())
}

#[laravel::test]
async fn a_check_reports_a_declined_reply_and_an_unreadable_key_and_keeps_the_badge(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-check-errors.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-check-errors").await;
    let connection_id = add_openai(&app, &owner, "ai-check-errors").await;
    let model_id = add_model(&app, &owner, "ai-check-errors", &connection_id, json!(["vision"])).await;
    let model_id: Uuid = model_id.parse().unwrap();
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET verified_capabilities = '[\"vision\"]'::jsonb WHERE id = {model_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let verify = async || {
        let resp = app
            .post(format!("/w/ai-check-errors/ai/models/{model_id}/verifications"))
            .acting_as(&owner)
            .json(json!({ "capability": "vision" }))
            .await;
        resp.assert_status(200);
        let body: Value = resp.json();
        assert_eq!(body["verification"]["passed"], false);
        assert_eq!(body["models"][0]["verified_capabilities"], json!(["vision"]));
        body["verification"]["error"].clone()
    };

    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            json!({ "choices": [{ "message": { "role": "assistant", "content": null, "refusal": "I can't help." } }] }),
        )
        .prevent_stray_requests();
    assert_eq!(verify().await, "refused");
    http.assert_sent_count(1);

    with_admin_context(async move || {
        db::query!("UPDATE ai_connections SET api_key_encrypted = 'not-a-sealed-value' WHERE workspace_id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let http = client::fake().prevent_stray_requests();
    assert_eq!(verify().await, "key_unreadable");
    http.assert_nothing_sent();

    let recorded: Vec<String> = with_admin_context(async move || {
        db::query!(
            "SELECT task || ' ' || status || ' ' || COALESCE(error_class, '') FROM ai_invocations
             WHERE workspace_id = {ws_id}"
        )
        .select_as()
        .await
    })
    .await?;
    assert_eq!(recorded, ["verify_vision error refused"]);
    Ok(())
}

/// Sends requests for `host` to a local port that takes connections and never answers. Connecting
/// has no limit of its own here, so the wait ends only where the app ends it.
fn provider_that_never_answers(app: &Application, host: &'static str) -> TcpListener {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    app.swap(
        client::Client::new()
            .connect_timeout(Duration::ZERO)
            .configure_transport(move |transport| transport.no_proxy().resolve(host, address)),
    );
    listener
}

#[laravel::test]
async fn a_provider_that_never_answers_makes_the_connection_unreachable(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-silent-test.test").await?;
    create_workspace(&app, &owner, "ai-silent-test").await;
    let connection_id = add_openai(&app, &owner, "ai-silent-test").await;
    let _provider = provider_that_never_answers(&app, "api.openai.com");

    let started = Instant::now();
    let resp = app
        .post(format!("/w/ai-silent-test/ai/connections/{connection_id}/test"))
        .acting_as(&owner)
        .await;
    resp.assert_status(200);
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "all tries together share one limit"
    );
    assert_eq!(resp.json()["ok"], false);
    assert_eq!(resp.json()["error"], "timeout");
    let settings = app.get("/w/ai-silent-test/ai").acting_as(&owner).await.json();
    assert_eq!(settings["connections"][0]["status"], "unreachable");
    Ok(())
}

/// Checks a model that already has its badge while the provider at `host` stays silent.
async fn assert_a_silent_check_is_recorded_as_timed_out(
    app: &Application,
    slug: &str,
    (kind, host): (&str, &'static str),
    model: &str,
    capability: &str,
) -> laravel::Result<()> {
    let owner = make_user("Owner", &format!("owner@{slug}.test")).await?;
    let ws_id = create_workspace(app, &owner, slug).await;
    let resp = app
        .post(format!("/w/{slug}/ai/connections"))
        .acting_as(&owner)
        .json(json!({ "kind": kind, "label": kind, "api_key": FAKE_KEY }))
        .await;
    resp.assert_status(201);
    let connection_id = resp.json()["connection_id"].clone();
    let resp = app
        .post(format!("/w/{slug}/ai/models"))
        .acting_as(&owner)
        .json(
            json!({ "connection_id": connection_id, "model_id": model, "capabilities": [capability],
            "input_price_per_mtok": "0.40", "output_price_per_mtok": "1.60" }),
        )
        .await;
    resp.assert_status(201);
    let model_id: Uuid = resp.json()["model_id"].as_str().unwrap().parse().unwrap();
    let badges = json!([capability]).to_string();
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET verified_capabilities = {badges}::jsonb WHERE id = {model_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let _provider = provider_that_never_answers(app, host);

    let started = Instant::now();
    let resp = app
        .post(format!("/w/{slug}/ai/models/{model_id}/verifications"))
        .acting_as(&owner)
        .json(json!({ "capability": capability }))
        .await;
    resp.assert_status(200);
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the check stops waiting for the provider"
    );
    assert_eq!(resp.json()["verification"]["passed"], false);
    assert_eq!(resp.json()["verification"]["error"], "timeout");
    assert_eq!(resp.json()["models"][0]["verified_capabilities"], json!([capability]));

    let recorded: Vec<String> = with_admin_context(async move || {
        db::query!(
            "SELECT task || ' ' || status || ' ' || COALESCE(error_class, '') FROM ai_invocations
             WHERE workspace_id = {ws_id}"
        )
        .select_as()
        .await
    })
    .await?;
    assert_eq!(recorded, [format!("verify_{capability} error timeout")]);
    Ok(())
}

#[laravel::test]
async fn a_check_the_provider_never_answers_is_recorded_as_timed_out(app: Application) -> laravel::Result<()> {
    let openai = ("openai", "api.openai.com");
    assert_a_silent_check_is_recorded_as_timed_out(&app, "ai-silent-check", openai, "gpt-4.1-mini", "text").await
}

#[laravel::test]
async fn a_native_decision_check_the_provider_never_answers_is_recorded_as_timed_out(
    app: Application,
) -> laravel::Result<()> {
    let subq = ("subq", "api.subq.ai");
    assert_a_silent_check_is_recorded_as_timed_out(&app, "ai-silent-native", subq, "subq-snap-1.3", "decision").await
}

#[laravel::test]
async fn budget_refusal_keeps_badges_and_disabled_models_leave_chains(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-chain.test").await?;
    create_workspace(&app, &owner, "ai-chain").await;
    let connection_id = add_openai(&app, &owner, "ai-chain").await;
    let primary = add_model(&app, &owner, "ai-chain", &connection_id, json!(["text", "vision"])).await;
    let resp = app
        .post("/w/ai-chain/ai/models")
        .acting_as(&owner)
        .json(json!({ "connection_id": connection_id, "model_id": "gpt-4.1", "capabilities": ["vision"] }))
        .await;
    resp.assert_status(201);
    let fallback = resp.json()["model_id"].as_str().unwrap().to_string();

    let correct = r#"{"code":"K7P3Q","rows":[{"description":"Office rent","amount":"18,500.00"},{"description":"Internet bill","amount":"2,199.00"},{"description":"Client payment","amount":"45,000.00"}]}"#;
    let _http = client::fake()
        .with("api.openai.com/v1/chat/completions", openai_reply(correct))
        .prevent_stray_requests();
    let verify = format!("/w/ai-chain/ai/models/{primary}/verifications");
    app.post(&verify)
        .acting_as(&owner)
        .json(json!({ "capability": "vision" }))
        .await
        .assert_status(200);
    let _http = client::fake()
        .with("api.openai.com/v1/chat/completions", client::failed_connection())
        .prevent_stray_requests();
    let resp = app
        .post(&verify)
        .acting_as(&owner)
        .json(json!({ "capability": "vision" }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["verification"]["error"], "unreachable");
    let models = resp.json()["models"].as_array().unwrap().clone();
    let badges = models.iter().find(|m| m["id"] == primary.as_str()).unwrap();
    assert_eq!(badges["verified_capabilities"], json!(["vision"]));

    app.patch("/w/ai-chain/ai")
        .acting_as(&owner)
        .json(json!({ "monthly_request_cap": 2 }))
        .await
        .assert_status(200);
    let resp = app
        .post(&verify)
        .acting_as(&owner)
        .json(json!({ "capability": "vision" }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["verification"]["error"], "budget");
    let models = resp.json()["models"].as_array().unwrap().clone();
    let badges = models.iter().find(|m| m["id"] == primary.as_str()).unwrap();
    assert_eq!(badges["verified_capabilities"], json!(["vision"]));
    let rejected: i64 = with_admin_context(async move || {
        db::query!("SELECT COUNT(*)::bigint FROM ai_invocations WHERE status = 'rejected' AND task = 'verify_vision'")
            .select_one_as()
            .await
            .map(Option::unwrap_or_default)
    })
    .await?;
    assert_eq!(rejected, 1);

    app.put("/w/ai-chain/ai/defaults/vision")
        .acting_as(&owner)
        .json(json!({ "model_ids": [primary, fallback] }))
        .await
        .assert_status(200);
    let resp = app
        .patch(format!("/w/ai-chain/ai/models/{primary}"))
        .acting_as(&owner)
        .json(json!({ "capabilities": ["text", "vision"], "enabled": false }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["defaults"]["vision"], json!([fallback]));
    app.put("/w/ai-chain/ai/defaults/vision")
        .acting_as(&owner)
        .json(json!({ "model_ids": [fallback] }))
        .await
        .assert_status(200);
    Ok(())
}

#[laravel::test]
async fn updating_a_systemone_base_url_resets_status_and_model_verification(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-systemone-update.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-systemone-update").await;
    let resp = app
        .post("/w/ai-systemone-update/ai/connections")
        .acting_as(&owner)
        .json(json!({
            "kind": "systemone_compatible",
            "label": "System One",
            "base_url": "https://systemone.example.test/gateway",
            "api_key": FAKE_KEY,
        }))
        .await;
    resp.assert_status(201);
    let body = resp.json();
    let connection_id = body["connection_id"].as_str().unwrap().to_string();
    let connection_uuid: Uuid = connection_id.parse().unwrap();
    assert_eq!(
        body["connections"][0]["base_url"],
        "https://systemone.example.test/gateway"
    );

    let resp = app
        .post("/w/ai-systemone-update/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": connection_id,
            "model_id": "snap-compatible",
            "capabilities": ["decision"],
        }))
        .await;
    resp.assert_status(201);
    let model_id = resp.json()["model_id"].as_str().unwrap().to_string();
    let model_uuid: Uuid = model_id.parse().unwrap();
    with_admin_context(async move || {
        db::query!("UPDATE ai_connections SET status = 'ok' WHERE workspace_id = {ws_id} AND id = {connection_uuid}")
            .update()
            .await?;
        db::query!(
            "UPDATE ai_models SET verified_capabilities = '[\"decision\"]'::jsonb
             WHERE workspace_id = {ws_id} AND id = {model_uuid}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;

    let resp = app
        .patch(format!("/w/ai-systemone-update/ai/connections/{connection_id}"))
        .acting_as(&owner)
        .json(json!({ "base_url": "https://systemone.example.test/other/v1/" }))
        .await;
    resp.assert_status(200);
    let body = resp.json();
    let connection = body["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connection| connection["id"] == connection_id)
        .unwrap();
    assert_eq!(connection["base_url"], "https://systemone.example.test/other");
    assert_eq!(connection["status"], "untested");
    let model = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["id"] == model_id)
        .unwrap();
    assert_eq!(model["verified_capabilities"], json!([]));
    Ok(())
}

#[laravel::test]
async fn a_model_update_changes_only_the_fields_it_names(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-model-update.test").await?;
    create_workspace(&app, &owner, "ai-model-update").await;
    let connection_id = add_openai(&app, &owner, "ai-model-update").await;
    let resp = app
        .post("/w/ai-model-update/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": connection_id,
            "model_id": "gpt-4.1-mini",
            "display_name": "Mini",
            "capabilities": ["text", "vision"],
            "input_price_per_mtok": "0.40",
            "output_price_per_mtok": "1.60",
            "image_price": "0.002",
        }))
        .await;
    resp.assert_status(201);
    let model_id: Uuid = resp.json()["model_id"].as_str().unwrap().parse().unwrap();
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET verified_capabilities = '[\"vision\"]'::jsonb WHERE id = {model_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    app.put("/w/ai-model-update/ai/defaults/vision")
        .acting_as(&owner)
        .json(json!({ "model_ids": [model_id] }))
        .await
        .assert_status(200);

    let update = async |body: Value| {
        let resp = app
            .patch(format!("/w/ai-model-update/ai/models/{model_id}"))
            .acting_as(&owner)
            .json(body)
            .await;
        resp.assert_status(200);
        let payload = resp.json();
        let mut model = payload["models"][0].clone();
        model["updated_at"] = Value::Null;
        (model, payload["defaults"]["vision"].clone())
    };
    let settings = app.get("/w/ai-model-update/ai").acting_as(&owner).await.json();
    let mut expected = settings["models"][0].clone();
    expected["updated_at"] = Value::Null;
    assert_eq!(expected["verified_capabilities"], json!(["vision"]));

    let (model, vision_default) = update(json!({ "enabled": true })).await;
    assert_eq!(model, expected);
    assert_eq!(vision_default, json!([model_id]));

    let (model, vision_default) = update(json!({ "input_price_per_mtok": "0.50" })).await;
    expected["input_price_per_mtok"] = json!("0.500000");
    assert_eq!(model, expected);
    assert_eq!(vision_default, json!([model_id]));

    let (model, vision_default) = update(json!({ "enabled": false })).await;
    expected["enabled"] = json!(false);
    assert_eq!(model, expected);
    assert_eq!(vision_default, json!([]));

    let (model, _) = update(json!({ "display_name": "", "image_price": "" })).await;
    expected["display_name"] = Value::Null;
    expected["image_price"] = Value::Null;
    assert_eq!(model, expected, "a model that is off stays off");
    Ok(())
}

#[laravel::test]
async fn an_address_on_another_host_needs_the_api_key_again(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-new-host.test").await?;
    create_workspace(&app, &owner, "ai-new-host").await;
    let resp = app
        .post("/w/ai-new-host/ai/connections")
        .acting_as(&owner)
        .json(json!({
            "kind": "openai_compatible",
            "label": "Router",
            "base_url": "https://router.example.test/api/v1",
            "api_key": FAKE_KEY,
        }))
        .await;
    resp.assert_status(201);
    let connection_id: Uuid = resp.json()["connection_id"].as_str().unwrap().parse().unwrap();
    let url = format!("/w/ai-new-host/ai/connections/{connection_id}");
    let saved = async || {
        with_admin_context(async move || {
            db::query!("SELECT base_url || ' ' || api_key_encrypted FROM ai_connections WHERE id = {connection_id}")
                .scalar::<String>()
                .await
        })
        .await
    };
    let first = saved().await?.unwrap();

    for base_url in [
        "https://elsewhere.example.test/api/v1",
        "https://router.example.test:8443/api/v1",
        "https://router.example.test.elsewhere.test/api/v1",
    ] {
        for api_key in [None, Some(" ")] {
            let resp = app
                .patch(&url)
                .acting_as(&owner)
                .json(json!({ "label": "Renamed", "base_url": base_url, "api_key": api_key }))
                .await;
            resp.assert_status(422);
            assert_eq!(resp.json()["message"], "Enter the API key again for the new address.");
        }
    }
    assert_eq!(saved().await?.unwrap(), first);

    app.patch(&url)
        .acting_as(&owner)
        .json(json!({ "base_url": "https://Router.example.test:443/api/v2" }))
        .await
        .assert_status(200);
    assert_eq!(
        saved().await?.unwrap().split_once(' ').unwrap().1,
        first.split_once(' ').unwrap().1,
        "another path on the same host keeps the key"
    );

    let resp = app
        .patch(&url)
        .acting_as(&owner)
        .json(json!({ "base_url": "https://elsewhere.example.test/api/v1", "api_key": "another-key-9876" }))
        .await;
    resp.assert_status(200);
    assert_eq!(
        resp.json()["connections"][0]["base_url"],
        "https://elsewhere.example.test/api/v1"
    );
    assert_eq!(resp.json()["connections"][0]["key_mask"], "anot…9876");
    Ok(())
}

#[laravel::test]
async fn connection_tests_are_throttled_per_user(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-throttle.test").await?;
    create_workspace(&app, &owner, "ai-throttle").await;
    let connection_id = add_openai(&app, &owner, "ai-throttle").await;
    let _http = client::fake()
        .with(
            "api.openai.com/v1/models",
            json!({ "data": [{ "id": "gpt-4.1-mini" }] }),
        )
        .prevent_stray_requests();
    let url = format!("/w/ai-throttle/ai/connections/{connection_id}/test");
    for _ in 0..10 {
        app.post(&url).acting_as(&owner).await.assert_status(200);
    }
    app.post(&url).acting_as(&owner).await.assert_status(429);
    Ok(())
}

/// Every AI settings route of `slug`, with a body the owner could send.
fn ai_settings_routes(slug: &str, connection_id: &str, model_id: &str) -> [(Method, String, Value); 12] {
    let ai = format!("/w/{slug}/ai");
    [
        (Method::GET, ai.clone(), json!({})),
        (Method::PATCH, ai.clone(), json!({ "monthly_request_cap": 1 })),
        (
            Method::POST,
            format!("{ai}/connections"),
            json!({ "kind": "openai", "label": "Mine", "api_key": FAKE_KEY }),
        ),
        (
            Method::PATCH,
            format!("{ai}/connections/{connection_id}"),
            json!({ "label": "Mine" }),
        ),
        (Method::DELETE, format!("{ai}/connections/{connection_id}"), json!({})),
        (
            Method::POST,
            format!("{ai}/connections/{connection_id}/test"),
            json!({}),
        ),
        (
            Method::POST,
            format!("{ai}/models"),
            json!({ "connection_id": connection_id, "model_id": "gpt-4.1", "capabilities": ["text"] }),
        ),
        (
            Method::PATCH,
            format!("{ai}/models/{model_id}"),
            json!({ "enabled": false }),
        ),
        (Method::DELETE, format!("{ai}/models/{model_id}"), json!({})),
        (
            Method::POST,
            format!("{ai}/models/{model_id}/verifications"),
            json!({ "capability": "text" }),
        ),
        (
            Method::PUT,
            format!("{ai}/defaults/text"),
            json!({ "model_ids": [model_id] }),
        ),
        (
            Method::PUT,
            format!("{ai}/tasks/assistant_plan"),
            json!({ "model_ids": [model_id] }),
        ),
    ]
}

#[laravel::test]
async fn only_owners_and_admins_can_manage_ai_settings(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-rbac.test").await?;
    let admin = make_user("Admin", "admin@ai-rbac.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-rbac").await;
    add_member(ws_id, &admin, WorkspaceRole::Admin).await?;
    let connection_id = add_openai(&app, &owner, "ai-rbac").await;
    let model_id = add_model(&app, &owner, "ai-rbac", &connection_id, json!(["text"])).await;
    let http = client::fake().prevent_stray_requests();
    let before = app.get("/w/ai-rbac/ai").acting_as(&admin).await;
    before.assert_status(200);

    for role in [
        WorkspaceRole::Accountant,
        WorkspaceRole::Bookkeeper,
        WorkspaceRole::Viewer,
    ] {
        let role_name = role.as_str();
        let member = make_user(role_name, &format!("{role_name}@ai-rbac.test")).await?;
        add_member(ws_id, &member, role).await?;
        for (method, path, body) in ai_settings_routes("ai-rbac", &connection_id, &model_id) {
            let resp = app.request(method.clone(), &path).acting_as(&member).json(body).await;
            assert_eq!(resp.status(), 403, "{role_name}: {method} {path}");
        }
    }

    let after = app.get("/w/ai-rbac/ai").acting_as(&admin).await;
    assert_eq!(after.json(), before.json());
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn ai_settings_take_no_ids_of_another_business(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-two-shops.test").await?;
    create_workspace(&app, &owner, "ai-shop-a").await;
    create_workspace(&app, &owner, "ai-shop-b").await;
    let connection_id = add_openai(&app, &owner, "ai-shop-b").await;
    let model_id = add_model(&app, &owner, "ai-shop-b", &connection_id, json!(["text"])).await;
    let http = client::fake().prevent_stray_requests();
    let settings = async |slug: &str| app.get(format!("/w/{slug}/ai")).acting_as(&owner).await.json();
    let before = [settings("ai-shop-a").await, settings("ai-shop-b").await];

    for (method, path, body) in ai_settings_routes("ai-shop-a", &connection_id, &model_id) {
        let request = format!("{path} {body}");
        if !request.contains(&connection_id) && !request.contains(&model_id) {
            continue;
        }
        let expected = if method == Method::PUT { 422 } else { 404 };
        let resp = app.request(method.clone(), &path).acting_as(&owner).json(body).await;
        assert_eq!(resp.status(), expected, "{method} {path}");
    }

    assert_eq!([settings("ai-shop-a").await, settings("ai-shop-b").await], before);
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn task_overrides_validate_capabilities_precede_defaults_and_clear_cleanly(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-tasks.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-tasks").await;
    let connection_id = add_openai(&app, &owner, "ai-tasks").await;

    // Fast non-reasoning text model + reasoning text model.
    let fast_resp = app
        .post("/w/ai-tasks/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": connection_id,
            "model_id": "gpt-4.1-mini",
            "display_name": "Fast Mini",
            "capabilities": ["text"],
            "input_price_per_mtok": "0.40",
            "output_price_per_mtok": "1.60",
        }))
        .await;
    fast_resp.assert_status(201);
    let fast_id = fast_resp.json()["model_id"].as_str().unwrap().to_string();

    let reasoning_resp = app
        .post("/w/ai-tasks/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": connection_id,
            "model_id": "o3-mini",
            "display_name": "Reasoning O3",
            "capabilities": ["text"],
            "input_price_per_mtok": "1.10",
            "output_price_per_mtok": "4.40",
        }))
        .await;
    reasoning_resp.assert_status(201);
    let reasoning_id = reasoning_resp.json()["model_id"].as_str().unwrap().to_string();

    // GET /ai includes routable tasks and empty task_overrides.
    let initial: Value = app.get("/w/ai-tasks/ai").acting_as(&owner).await.json();
    let task_names: Vec<&str> = initial["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(task_names.contains(&"assistant_plan"));
    assert!(task_names.contains(&"assistant_query_plan"));
    assert!(task_names.contains(&"evening_words"));
    assert_eq!(initial["task_overrides"]["assistant_plan"], json!([]));

    // Unknown task -> 404; wrong capability (text-only model on vision task) -> 422.
    app.put("/w/ai-tasks/ai/tasks/does_not_exist")
        .acting_as(&owner)
        .json(json!({ "model_ids": [fast_id] }))
        .await
        .assert_status(404);
    app.put("/w/ai-tasks/ai/tasks/statement_extraction")
        .acting_as(&owner)
        .json(json!({ "model_ids": [fast_id] }))
        .await
        .assert_status(422);

    // Set text capability default to reasoning model, then override assistant_plan to fast model.
    app.put("/w/ai-tasks/ai/defaults/text")
        .acting_as(&owner)
        .json(json!({ "model_ids": [reasoning_id] }))
        .await
        .assert_status(200);
    assert!(
        Ai::for_workspace(ws_id, None)
            .has_reasoning_candidate(ASSISTANT_PLAN)
            .await?
    );

    let updated = app
        .put("/w/ai-tasks/ai/tasks/assistant_plan")
        .acting_as(&owner)
        .json(json!({ "model_ids": [fast_id, fast_id] }))
        .await;
    updated.assert_status(200);
    let updated_json: Value = updated.json();
    assert_eq!(updated_json["task_overrides"]["assistant_plan"], json!([fast_id]));
    assert!(
        !Ai::for_workspace(ws_id, None)
            .has_reasoning_candidate(ASSISTANT_PLAN)
            .await?,
        "assistant_plan override must take precedence over text capability default"
    );

    // Clearing the override restores fallback to the text capability default.
    let cleared = app
        .put("/w/ai-tasks/ai/tasks/assistant_plan")
        .acting_as(&owner)
        .json(json!({ "model_ids": [] }))
        .await;
    cleared.assert_status(200);
    assert_eq!(cleared.json()["task_overrides"]["assistant_plan"], json!([]));
    assert!(
        Ai::for_workspace(ws_id, None)
            .has_reasoning_candidate(ASSISTANT_PLAN)
            .await?,
        "clearing task override must fall back to capability default"
    );

    // Stale override (e.g. override model disabled) falls back to capability default instead of blocking routing.
    app.put("/w/ai-tasks/ai/tasks/assistant_plan")
        .acting_as(&owner)
        .json(json!({ "model_ids": [fast_id] }))
        .await
        .assert_status(200);
    app.patch(format!("/w/ai-tasks/ai/models/{fast_id}"))
        .acting_as(&owner)
        .json(json!({ "capabilities": ["text"], "enabled": false }))
        .await
        .assert_status(200);
    assert!(
        Ai::for_workspace(ws_id, None)
            .has_reasoning_candidate(ASSISTANT_PLAN)
            .await?,
        "disabled override model must fall back to capability default"
    );
    app.patch(format!("/w/ai-tasks/ai/models/{fast_id}"))
        .acting_as(&owner)
        .json(json!({ "capabilities": ["text"], "enabled": true }))
        .await
        .assert_status(200);

    // Statement extraction override enables OCR without a workspace-wide Vision default,
    // and a text-only workspace_assistant override still falls back to Vision defaults for image prompts.
    let vision_resp = app
        .post("/w/ai-tasks/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": connection_id,
            "model_id": "gpt-4o",
            "display_name": "Vision Model",
            "capabilities": ["vision"],
            "input_price_per_mtok": "2.50",
            "output_price_per_mtok": "10.00",
            "enabled": true
        }))
        .await;
    vision_resp.assert_status(201);
    let vision_id = vision_resp.json()["model_id"].as_str().unwrap().to_string();

    assert!(
        !Ai::for_workspace(ws_id, None)
            .has_candidate(app::statement_reading::STATEMENT_EXTRACTION)
            .await?
    );
    app.put("/w/ai-tasks/ai/tasks/statement_extraction")
        .acting_as(&owner)
        .json(json!({ "model_ids": [vision_id] }))
        .await
        .assert_status(200);
    assert!(
        Ai::for_workspace(ws_id, None)
            .has_candidate(app::statement_reading::STATEMENT_EXTRACTION)
            .await?,
        "statement_extraction override must enable OCR even without a Vision default"
    );

    app.put("/w/ai-tasks/ai/defaults/vision")
        .acting_as(&owner)
        .json(json!({ "model_ids": [vision_id] }))
        .await
        .assert_status(200);
    app.put("/w/ai-tasks/ai/tasks/workspace_assistant")
        .acting_as(&owner)
        .json(json!({ "model_ids": [fast_id] }))
        .await
        .assert_status(200);
    let assistant_vision = app::ai::AiTask {
        name: app::ai::AiTaskName::WorkspaceAssistant,
        capability: app::models::AiCapability::Vision,
    };
    assert!(
        Ai::for_workspace(ws_id, None).has_candidate(assistant_vision).await?,
        "text-only workspace_assistant override must fall back to Vision default for image prompts"
    );

    Ok(())
}

#[laravel::test]
async fn deleting_connection_prunes_cascaded_models_from_defaults_and_task_overrides(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-conn-prune.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-conn-prune").await;
    let conn_a = add_openai(&app, &owner, "ai-conn-prune").await;

    let conn_b_resp = app
        .post("/w/ai-conn-prune/ai/connections")
        .acting_as(&owner)
        .json(json!({
            "kind": "anthropic",
            "label": "Anthropic Backup",
            "api_key": "sk-ant-test-key-backup-9999",
        }))
        .await;
    conn_b_resp.assert_status(201);
    let conn_b = conn_b_resp.json()["connection_id"].as_str().unwrap().to_string();

    let model_a_resp = app
        .post("/w/ai-conn-prune/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": conn_a,
            "model_id": "gpt-4.1-mini",
            "capabilities": ["text", "vision"],
        }))
        .await;
    model_a_resp.assert_status(201);
    let model_a = model_a_resp.json()["model_id"].as_str().unwrap().to_string();

    let vision_a_resp = app
        .post("/w/ai-conn-prune/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": conn_a,
            "model_id": "gpt-4.1",
            "capabilities": ["vision"],
        }))
        .await;
    vision_a_resp.assert_status(201);
    let vision_a = vision_a_resp.json()["model_id"].as_str().unwrap().to_string();

    let model_b_resp = app
        .post("/w/ai-conn-prune/ai/models")
        .acting_as(&owner)
        .json(json!({
            "connection_id": conn_b,
            "model_id": "claude-sonnet-4-6",
            "capabilities": ["text"],
        }))
        .await;
    model_b_resp.assert_status(201);
    let model_b = model_b_resp.json()["model_id"].as_str().unwrap().to_string();

    app.put("/w/ai-conn-prune/ai/defaults/text")
        .acting_as(&owner)
        .json(json!({ "model_ids": [model_a, model_b] }))
        .await
        .assert_status(200);
    app.put("/w/ai-conn-prune/ai/defaults/vision")
        .acting_as(&owner)
        .json(json!({ "model_ids": [model_a, vision_a] }))
        .await
        .assert_status(200);
    app.put("/w/ai-conn-prune/ai/tasks/workspace_assistant")
        .acting_as(&owner)
        .json(json!({ "model_ids": [model_a, model_b] }))
        .await
        .assert_status(200);
    app.put("/w/ai-conn-prune/ai/tasks/statement_extraction")
        .acting_as(&owner)
        .json(json!({ "model_ids": [model_a] }))
        .await
        .assert_status(200);

    let del_resp = app
        .delete(format!("/w/ai-conn-prune/ai/connections/{conn_a}"))
        .acting_as(&owner)
        .await;
    del_resp.assert_status(200);
    let body = del_resp.json();

    assert_eq!(body["defaults"]["text"], json!([model_b]));
    assert_eq!(body["defaults"]["vision"], json!([]));
    assert_eq!(body["task_overrides"]["workspace_assistant"], json!([model_b]));
    assert_eq!(body["task_overrides"]["statement_extraction"], json!([]));

    // The payload hides models that no longer exist, so only the stored chains show the pruning.
    let stored: Vec<String> = with_admin_context(async move || {
        db::query!(
            "SELECT 'default ' || capability || ' ' || model_ids::text FROM ai_capability_defaults
             WHERE workspace_id = {ws_id}
             UNION ALL
             SELECT 'task ' || task || ' ' || model_ids::text FROM ai_task_overrides
             WHERE workspace_id = {ws_id}
             ORDER BY 1"
        )
        .select_as()
        .await
    })
    .await?;
    assert_eq!(
        stored,
        [
            format!("default text [\"{model_b}\"]"),
            format!("task workspace_assistant [\"{model_b}\"]"),
        ]
    );

    Ok(())
}

#[laravel::test]
async fn the_activity_log_names_who_changed_a_connection_and_never_the_key(app: Application) -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct Entry {
        action: String,
        actor_user_id: i64,
        entity_type: String,
        entity_id: Uuid,
        metadata: Value,
    }
    let owner = make_user("Owner", "owner@ai-log.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-log").await;
    let connection_id = add_openai(&app, &owner, "ai-log").await;
    let path = format!("/w/ai-log/ai/connections/{connection_id}");
    for change in [json!({ "label": "Main" }), json!({ "api_key": "another-fake-key" })] {
        app.patch(&path).acting_as(&owner).json(change).await.assert_status(200);
    }
    app.patch(&path)
        .acting_as(&owner)
        .json(json!({ "label": "x".repeat(81) }))
        .await
        .assert_status(422);
    app.delete(&path).acting_as(&owner).await.assert_status(200);

    let entries: Vec<Entry> = with_admin_context(async move || {
        db::query!(
            "SELECT action, actor_user_id, entity_type, entity_id, metadata FROM activity_logs
             WHERE workspace_id = {ws_id} AND entity_type = 'ai_connection'"
        )
        .select_as()
        .await
    })
    .await?;
    let mut logged: Vec<(&str, Value)> = Vec::new();
    for entry in &entries {
        assert_eq!(entry.actor_user_id, owner.id as i64);
        assert_eq!(entry.entity_type, "ai_connection");
        assert_eq!(entry.entity_id.to_string(), connection_id);
        logged.push((&entry.action, entry.metadata.clone()));
    }
    logged.sort_by_key(|(action, metadata)| (*action, metadata.to_string()));
    let details = |label: &str| json!({ "kind": "openai", "label": label, "base_url": null });
    let changed = |new_key: bool| {
        let mut details = details("Main");
        details["key_replaced"] = json!(new_key);
        details
    };
    assert_eq!(
        logged,
        [
            ("ai_connection.created", details("OpenAI")),
            ("ai_connection.deleted", details("Main")),
            ("ai_connection.updated", changed(false)),
            ("ai_connection.updated", changed(true)),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_model_has_both_token_prices_or_none(app: Application) -> laravel::Result<()> {
    let slug = "ai-both-prices";
    let owner = make_user("Owner", "owner@ai-both-prices.test").await?;
    let ws_id = create_workspace(&app, &owner, slug).await;
    let connection_id = add_openai(&app, &owner, slug).await;
    let message = "Enter both token prices, or leave both empty. Use 0 for a side that is free.";
    for one_price in [
        json!({ "input_price_per_mtok": "0.40" }),
        json!({ "input_price_per_mtok": "", "output_price_per_mtok": "1.60" }),
    ] {
        let mut body = json!({ "connection_id": connection_id, "model_id": "one-price", "capabilities": ["text"] });
        body.as_object_mut()
            .unwrap()
            .extend(one_price.as_object().unwrap().clone());
        let refused = app
            .post(format!("/w/{slug}/ai/models"))
            .acting_as(&owner)
            .json(body)
            .await;
        refused.assert_status(422);
        assert_eq!(refused.json()["message"], message);
    }

    let model_id = add_model(&app, &owner, slug, &connection_id, json!(["text"])).await;
    let update = async |body: Value| {
        app.patch(format!("/w/{slug}/ai/models/{model_id}"))
            .acting_as(&owner)
            .json(body)
            .await
    };
    let refused = update(json!({ "output_price_per_mtok": null })).await;
    refused.assert_status(422);
    assert_eq!(refused.json()["message"], message);
    update(json!({ "input_price_per_mtok": null, "output_price_per_mtok": null }))
        .await
        .assert_status(200);
    update(json!({ "input_price_per_mtok": "0.40", "output_price_per_mtok": "0" }))
        .await
        .assert_status(200);

    // A model that was saved with one price can still be turned off.
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET output_price_per_mtok = NULL WHERE workspace_id = {ws_id}")
            .update()
            .await
    })
    .await?;
    update(json!({ "enabled": false })).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_limit_that_is_left_out_keeps_its_value_and_null_removes_it(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-limits.test").await?;
    create_workspace(&app, &owner, "ai-limits").await;
    for (body, budget, cap) in [
        (
            json!({ "monthly_budget_usd": "25", "monthly_request_cap": 500 }),
            json!("25.00"),
            json!(500),
        ),
        (json!({ "monthly_request_cap": 600 }), json!("25.00"), json!(600)),
        (json!({ "monthly_budget_usd": "30" }), json!("30.00"), json!(600)),
        (json!({ "monthly_budget_usd": null }), json!(null), json!(600)),
        (json!({ "monthly_request_cap": null }), json!(null), json!(null)),
    ] {
        let saved = app.patch("/w/ai-limits/ai").acting_as(&owner).json(body).await;
        saved.assert_status(200);
        assert_eq!(
            saved.json()["budget"],
            json!({ "daily_budget_usd": "1.00", "daily_limit_usd": "1.00", "server_limits_day": false, "monthly_budget_usd": budget, "monthly_request_cap": cap })
        );
    }
    Ok(())
}

#[laravel::test]
async fn the_budget_for_a_month_is_rounded_before_its_range_is_checked(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-month.test").await?;
    create_workspace(&app, &owner, "ai-month").await;
    for (amount, status) in [("9999999999.994", 200), ("9999999999.995", 422)] {
        let saved = app
            .patch("/w/ai-month/ai")
            .acting_as(&owner)
            .json(json!({ "monthly_budget_usd": amount }))
            .await;
        saved.assert_status(status);
        if status == 200 {
            assert_eq!(saved.json()["budget"]["monthly_budget_usd"], "9999999999.99");
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_new_key_clears_the_badges_of_its_models(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-new-key.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-new-key").await;
    let connection_id = add_openai(&app, &owner, "ai-new-key").await;
    add_model(&app, &owner, "ai-new-key", &connection_id, json!(["text"])).await;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET verified_capabilities = '[\"text\"]' WHERE workspace_id = {ws_id}")
            .update()
            .await
    })
    .await?;
    for (body, badges) in [
        (json!({ "label": "Main" }), json!(["text"])),
        (json!({ "api_key": "the-second-provider-key" }), json!([])),
    ] {
        let saved = app
            .patch(format!("/w/ai-new-key/ai/connections/{connection_id}"))
            .acting_as(&owner)
            .json(body)
            .await;
        saved.assert_status(200);
        assert_eq!(saved.json()["models"][0]["verified_capabilities"], badges);
    }
    Ok(())
}

#[laravel::test]
async fn a_workspace_has_at_most_20_connections_and_100_models(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-most.test").await?;
    let ws_id = create_workspace(&app, &owner, "ai-most").await;
    let first = add_openai(&app, &owner, "ai-most").await;
    let connection_id: Uuid = first.parse().unwrap();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections (id, workspace_id, kind, label, api_key_encrypted, key_mask)
             SELECT gen_random_uuid(), {ws_id}, 'openai', 'Copy', 'sealed', 'mask' FROM generate_series(1, 18)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models (id, workspace_id, connection_id, model_id)
             SELECT gen_random_uuid(), {ws_id}, {connection_id}, 'copy-' || n FROM generate_series(1, 99) n"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    for (path, name, body) in [
        (
            "connections",
            "20 AI connections",
            json!({ "kind": "openai", "label": "One more", "api_key": FAKE_KEY }),
        ),
        (
            "models",
            "100 AI models",
            json!({ "connection_id": first, "model_id": "one-more", "capabilities": ["text"] }),
        ),
    ] {
        let add = async |body: Value| {
            app.post(format!("/w/ai-most/ai/{path}"))
                .acting_as(&owner)
                .json(body)
                .await
        };
        add(body.clone()).await.assert_status(201);
        let mut another = body;
        another["model_id"] = json!("too-many");
        let refused = add(another).await;
        refused.assert_status(422);
        assert_eq!(
            refused.json()["message"],
            format!("This workspace has {name}, which is the most it can have. Remove one first.")
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_check_needs_prices_and_the_page_shows_the_month(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner", "owner@ai-month.test").await?;
    create_workspace(&app, &owner, "ai-month").await;
    let connection_id = add_openai(&app, &owner, "ai-month").await;
    let model_id = add_model(&app, &owner, "ai-month", &connection_id, json!(["text"])).await;
    let patch = async |path: String, body: Value| {
        app.patch(format!("/w/ai-month/ai{path}"))
            .acting_as(&owner)
            .json(body)
            .await
            .assert_status(200);
    };
    let verify = async || {
        let checked = app
            .post(format!("/w/ai-month/ai/models/{model_id}/verifications"))
            .acting_as(&owner)
            .json(json!({ "capability": "text" }))
            .await;
        checked.assert_status(200);
        checked.json()
    };
    let http = client::fake()
        .with("api.openai.com/*", openai_reply(r#"{"code":"wrong"}"#))
        .prevent_stray_requests();
    let checked = verify().await;
    assert_eq!(checked["verification"]["error"], "wrong_answer");
    assert_eq!(
        checked["usage"],
        json!({ "requests": 1, "known_cost_usd": "0.000424", "calls_without_cost": 0 })
    );

    let no_prices = json!({ "input_price_per_mtok": null, "output_price_per_mtok": null });
    patch(format!("/models/{model_id}"), no_prices).await;
    let checked = verify().await;
    assert_eq!(checked["verification"]["error"], "no_price");
    assert_eq!(checked["usage"]["requests"], 1);
    http.assert_sent_count(1);
    Ok(())
}
