use app::ai::providers::{self, ProviderTarget};
use app::ai::{Ai, AiError, AiRequest, AiTask, AiTaskName, AiTool, AiToolCall, DecisionRequest, RequestBudget};
use app::models::{AiCapabilities, AiCapability, AiProviderKind, User, encrypt_api_key, mask_api_key};
use app::statement_reading::STATEMENT_EXTRACTION;
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};
use typesafe_sdk::Question;

const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";
const TEXT_TASK: AiTask = AiTask {
    name: AiTaskName::WorkspaceAssistant,
    capability: AiCapability::Text,
};
const DECIDE_TASK: AiTask = AiTask {
    name: AiTaskName::BankImportClassification,
    capability: AiCapability::Decision,
};

async fn workspace_with_owner(app: &Application, slug: &str) -> laravel::Result<(Uuid, User)> {
    let pw = Password::from("AiSubQ!2026");
    let email = format!("{slug}@example.com");
    let owner: User = create!(User {
        name: "AI SubQ",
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
    Ok((resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap(), owner))
}

async fn workspace(app: &Application, slug: &str) -> laravel::Result<Uuid> {
    Ok(workspace_with_owner(app, slug).await?.0)
}

async fn connection(ws_id: Uuid, kind: &str, base_url: Option<&str>) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let kind = kind.to_string();
    let base_url = base_url.map(str::to_string);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({id}, {ws_id}, {kind}, {kind}, {base_url}, {encrypted}, {mask}, true)"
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

fn decision_request() -> DecisionRequest {
    DecisionRequest::new("Meralco electricity bill for November").question(
        "category",
        Question::choice(
            "Classify this business transaction",
            [
                ("utilities", None),
                ("transport", None),
                ("payroll", None),
                ("rent", None),
            ],
        ),
    )
}

fn decision_reply() -> Value {
    json!({
        "model": "subq-snap-1.3",
        "usage": { "input_tokens": 120, "output_tokens": 8 },
        "answers": {
            "category": {
                "type": "choice",
                "choice": "utilities",
                "confidence": 0.94,
                "probabilities": { "utilities": 0.94, "transport": 0.03, "payroll": 0.02, "rent": 0.01 }
            }
        }
    })
}

#[laravel::test]
async fn assistant_is_workspace_scoped_and_rejects_invalid_turns_before_inference(
    app: Application,
) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "assistant").await?;
    let (_, outsider) = workspace_with_owner(&app, "outside").await?;
    let (_, viewer) = workspace_with_owner(&app, "viewer-books").await?;
    let member = str::uuid();
    let uid = viewer.id as i64;
    db::query!("INSERT INTO workspace_members (id,workspace_id,user_id,role) VALUES ({member},{ws},{uid},'viewer')")
        .insert()
        .await?;
    let path = "/w/assistant/assistant/messages";
    let question = json!({"question":"What is a debit?"});
    app.post(path).json(question.clone()).await.assert_status(401);
    for user in [&outsider, &viewer] {
        app.post(path)
            .acting_as(user)
            .json(question.clone())
            .await
            .assert_status(403);
    }
    for body in [
        json!({"question":"  "}),
        json!({"question":"  /activity Cash in Bank", "context":[{"kind":"Field","label":"Memo","data":{"Value":"Private"}}]}),
        json!({"question":"/unknown"}),
        json!({"question":"Follow up", "history":[{"question":"/migration","context":[],"answer":"Preview"}]}),
        json!({"question":"x".repeat(4001)}),
        json!({"question":"Test","system":"override"}),
        json!({"question":"Test","images":["data:image/png;base64,SGVsbG8="]}),
        json!({"question":"Test","context":[{"kind":"Field","label":"Memo","data":{"nested":{"value":1}}}]}),
        json!({"question":"Test","context":[{"kind":"Field","label":"Memo","data":{"Value":"x".repeat(24576)}}]}),
        json!({"question":"Test","history":vec![json!({"question":"a","answer":"b","context":[]});5]}),
    ] {
        app.post(path).acting_as(&owner).json(body).await.assert_status(422);
    }
    let response = app.post(path).acting_as(&owner).json(question).await;
    response.assert_status(200);
    assert_eq!(response.json()["error"], "unconfigured");
    Ok(())
}

#[laravel::test]
async fn assistant_uses_selected_snapshots_and_workspace_models_without_tools(app: Application) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "assistant-chat").await?;
    let conn = connection(ws, "subq", None).await?;
    for capability in ["text", "vision"] {
        let id = model(ws, conn, &format!("chat-{capability}"), json!([capability])).await?;
        set_default(ws, capability, &[id]).await?;
    }
    let http = client::fake()
        .with(
            "api.subq.ai/v1/chat/completions",
            json!({"choices":[{"message":{"role":"assistant","content":"Check the credit."}}]}),
        )
        .prevent_stray_requests();
    let snapshot = json!({"kind":"Draft line","label":"Line 2","data":{"Debit":"1.23456789","Credit":"","Party":null}});
    let mut body = json!({"question":"Explain this line", "context":[snapshot],
        "history":[{"question":"What is a debit?", "context":[snapshot], "answer":"A left-side entry."}]});
    for capability in ["text", "vision"] {
        if capability == "vision" {
            body["images"] = json!([
                "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
            ]);
        }
        let response = app
            .post("/w/assistant-chat/assistant/messages")
            .acting_as(&owner)
            .json(body.clone())
            .await;
        response.assert_status(200);
        let result = response.json();
        assert_eq!(result["answer"], "Check the credit.");
        assert!(result["invocation_id"].is_string());
        assert_eq!(result["model"], format!("subq · chat-{capability}"));
    }
    http.assert_sent(|request: &Request| {
        let body = request.data();
        let messages = &body["messages"];
        body.get("tools").is_none()
            && messages[0]["role"] == "system"
            && messages[0]["content"]
                .as_str()
                .is_some_and(|prompt| prompt.contains("```books") && prompt.contains("explicit in-app approval"))
            && messages[2]["role"] == "assistant"
            && messages[3]["content"].to_string().contains("1.23456789")
            && messages[3]["content"][1]["type"] == "image_url"
    });
    let rows: Vec<(String, String, String)> = db::query!(
        "SELECT task, capability, status FROM ai_invocations
         WHERE workspace_id = {ws} ORDER BY capability"
    )
    .select_as()
    .await?;
    assert_eq!(
        rows,
        vec![
            ("workspace_assistant".to_string(), "text".to_string(), "ok".to_string()),
            (
                "workspace_assistant".to_string(),
                "vision".to_string(),
                "ok".to_string()
            ),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_chat_reply_says_whether_the_model_finished_its_answer(app: Application) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "assistant-cut-off").await?;
    let conn = connection(ws, "openai", None).await?;
    let id = model(ws, conn, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws, "text", &[id]).await?;
    for (answer, finish_reason, expected) in [
        ("1. Rent", "length", json!({"answer":"1. Rent","truncated":true})),
        ("1. Rent", "stop", json!({"answer":"1. Rent","truncated":false})),
        ("", "length", json!({"error":"truncated"})),
    ] {
        let http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                json!({"choices":[{"message":{"role":"assistant","content":answer},"finish_reason":finish_reason}]}),
            )
            .prevent_stray_requests();
        let response = app
            .post("/w/assistant-cut-off/assistant/messages")
            .acting_as(&owner)
            .json(json!({"question":"List the entries"}))
            .await;
        response.assert_status(200);
        let mut reply: Value = response.json();
        for key in ["model", "invocation_id"] {
            reply.as_object_mut().unwrap().remove(key);
        }
        assert_eq!(reply, expected, "{finish_reason}");
        http.assert_sent(|request: &Request| request.data()["max_completion_tokens"] == 2048);
    }
    Ok(())
}

#[laravel::test]
async fn assistant_reserves_atomically_and_rejects_at_the_exact_monthly_cap_before_provider_call(
    app: Application,
) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "assistant-cap").await?;
    let conn = connection(ws, "subq", None).await?;
    let id = model(ws, conn, "chat-text", json!(["text"])).await?;
    set_default(ws, "text", &[id]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 1 WHERE id = {ws}")
            .update()
            .await?;
        Ok(())
    })
    .await?;
    let http = client::fake()
        .with(
            "api.subq.ai/v1/chat/completions",
            json!({"choices":[{"message":{"role":"assistant","content":"Within budget."}}]}),
        )
        .prevent_stray_requests();
    let body = json!({"question":"First question"});
    let first = app
        .post("/w/assistant-cap/assistant/messages")
        .acting_as(&owner)
        .json(body.clone())
        .await;
    first.assert_status(200);
    assert_eq!(first.json()["answer"], "Within budget.");
    let second = app
        .post("/w/assistant-cap/assistant/messages")
        .acting_as(&owner)
        .json(body)
        .await;
    second.assert_status(200);
    assert_eq!(second.json()["error"], "budget");

    http.assert_sent_count(1);
    let rows: Vec<(String, Option<String>)> = db::query!(
        "SELECT status, error_class FROM ai_invocations
         WHERE workspace_id = {ws} ORDER BY created_at, id"
    )
    .select_as()
    .await?;
    assert_eq!(
        rows,
        vec![
            ("ok".to_string(), None),
            ("rejected".to_string(), Some("budget".to_string())),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn subq_savant_uses_openai_compatible_files_tools_and_token_parameters(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-savant").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let savant = model(ws_id, conn, "subq-savant-1.4", json!(["text", "vision"])).await?;
    set_default(ws_id, "vision", &[savant]).await?;

    let http = client::fake()
        .with(
            "api.subq.ai/v1/chat/completions",
            json!({
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{
                            "id": "call_lookup",
                            "type": "function",
                            "function": { "name": "lookup_party", "arguments": "{\"query\":\"Meralco\"}" }
                        }]
                    }
                }],
                "usage": { "prompt_tokens": 321, "completion_tokens": 12 }
            }),
        )
        .prevent_stray_requests();

    let request = AiRequest::new("Use tools when needed.")
        .text("Read this bill PDF and lookup the party.")
        .file("meralco.pdf", Some("application/pdf".to_string()), b"%PDF".to_vec())
        .assistant(
            None,
            vec![AiToolCall {
                id: "call_prior".to_string(),
                name: "lookup_party".to_string(),
                arguments: "{\"query\":\"Meralco\"}".to_string(),
            }],
        )
        .tool_result("call_prior", "{\"party\":\"Meralco\"}")
        .tool(AiTool::new(
            "lookup_party",
            "Find a party by name",
            json!({
                "type": "object",
                "properties": { "query": { "type": "string" } },
                "required": ["query"],
                "additionalProperties": false
            }),
        ));
    let outcome = Ai::for_workspace(ws_id, None)
        .complete(TEXT_TASK, &request)
        .await?
        .expect("completion");
    assert_eq!(outcome.value.tool_calls.len(), 1);
    assert_eq!(outcome.value.tool_calls[0].name, "lookup_party");

    http.assert_sent(|request: &Request| {
        let body = request.data();
        let file = &body["messages"][1]["content"][1];
        request.has_header("authorization", &format!("Bearer {FAKE_KEY}"))
            && body["model"] == "subq-savant-1.4"
            && body["max_tokens"] == 2048
            && body.get("max_completion_tokens").is_none()
            && body.get("temperature").is_none()
            && file["type"] == "file"
            && file["filename"] == "meralco.pdf"
            && file["file_data"] == "JVBERg=="
            && file["mime_type"] == "application/pdf"
            && body["messages"][2]["tool_calls"][0]["id"] == "call_prior"
            && body["messages"][2]["tool_calls"][0]["function"]["name"] == "lookup_party"
            && body["messages"][3]["role"] == "tool"
            && body["messages"][3]["tool_call_id"] == "call_prior"
            && body["messages"][3]["content"] == "{\"party\":\"Meralco\"}"
            && body["tools"][0]["function"]["name"] == "lookup_party"
            && body["tools"][0]["function"]["strict"] == true
    });
    Ok(())
}

#[laravel::test]
async fn subq_snap_decision_uses_typed_systemone_wire_and_records_usage(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-snap").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[snap]).await?;

    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_reply())
        .prevent_stray_requests();

    let outcome = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &decision_request())
        .await?
        .expect("decision");
    assert_eq!(outcome.value.choice("category").unwrap().choice, "utilities");
    assert_eq!(
        outcome.value.choice("category").unwrap().probabilities["utilities"],
        0.94
    );

    http.assert_sent(|request: &Request| {
        let body = request.data();
        request.has_header("authorization", &format!("Bearer {FAKE_KEY}"))
            && body["state"] == "Meralco electricity bill for November"
            && body["model"] == "subq-snap-1.3"
            && body["questions"]["category"]["type"] == "choice"
            && body["questions"]["category"]["criteria"]["utilities"] == Value::Null
            && body.get("images").is_none()
    });

    #[derive(db::FromRow)]
    struct Row {
        status: String,
        tokens_in: Option<i32>,
        tokens_out: Option<i32>,
        cost: Option<String>,
    }
    let rows: Vec<Row> = with_admin_context(async move || {
        db::query!(
            "SELECT status, tokens_in, tokens_out, cost_usd::text AS cost
             FROM ai_invocations WHERE workspace_id = {ws_id}"
        )
        .select_as()
        .await
    })
    .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "ok");
    assert_eq!((rows[0].tokens_in, rows[0].tokens_out), (Some(120), Some(8)));
    assert_eq!(rows[0].cost.as_deref(), Some("0.000076"));
    Ok(())
}

#[laravel::test]
async fn subq_snap_images_use_the_documented_inline_json_extension(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-image").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision", "vision"])).await?;
    set_default(ws_id, "decision", &[snap]).await?;

    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_reply())
        .prevent_stray_requests();

    let request = DecisionRequest::new("Inspect the attached image and classify the bill.")
        .question(
            "category",
            Question::choice(
                "Classify the attached bill image",
                [
                    ("utilities", None),
                    ("transport", None),
                    ("payroll", None),
                    ("rent", None),
                ],
            ),
        )
        .referenced_image("<photo>", "image/png", vec![0x89, b'P', b'N', b'G']);
    let outcome = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &request)
        .await?
        .expect("decision");
    assert_eq!(outcome.value.choice("category").unwrap().choice, "utilities");

    http.assert_sent(|request: &Request| {
        let body = request.data();
        request.header("content-type") == Some("application/json")
            && body["images"][0]["mediaType"] == "image/png"
            && body["images"][0]["base64"] == "iVBORw=="
            && body.get("assets").is_none()
    });
    Ok(())
}

#[laravel::test]
async fn systemone_images_use_multipart_assets_on_the_guarded_transport(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-systemone-image").await?;
    let conn = connection(ws_id, "systemone_compatible", Some("https://systemone.example.test")).await?;
    let snap = model(ws_id, conn, "snap-compatible", json!(["decision", "vision"])).await?;
    set_default(ws_id, "decision", &[snap]).await?;

    let http = client::fake()
        .with("systemone.example.test/v1/systemone", decision_reply())
        .prevent_stray_requests();

    let image = [0x89, b'P', b'N', b'G', 1, 2, 3];
    let request = DecisionRequest::new("Inspect <photo> and classify the bill.")
        .question(
            "category",
            Question::choice(
                "Classify the bill in <photo>",
                [
                    ("utilities", None),
                    ("transport", None),
                    ("payroll", None),
                    ("rent", None),
                ],
            ),
        )
        .referenced_image("<photo>", "image/png", image.to_vec());
    let outcome = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &request)
        .await?
        .expect("decision");
    assert_eq!(outcome.value.choice("category").unwrap().choice, "utilities");

    http.assert_sent(|request: &Request| {
        let content_type = request.header("content-type").unwrap_or_default();
        let boundary = content_type
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap_or_default();
        let body = String::from_utf8_lossy(request.body());
        boundary.len() == 32
            && boundary
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
            && body.contains("Content-Disposition: form-data; name=\"request\"")
            && body.contains("Content-Type: application/json")
            && body.contains("\"<photo>\"")
            && body.contains("\"part\":\"asset-0\"")
            && body.contains("\"type\":\"image\"")
            && body.contains("Content-Disposition: form-data; name=\"asset-0\"; filename=\"asset-0\"")
            && body.contains("Content-Type: image/png")
            && request.body().windows(image.len()).any(|window| window == image)
            && !body.contains("base64")
    });
    Ok(())
}

#[laravel::test]
async fn native_snap_decision_verification_uses_typed_questions_and_marks_the_model(
    app: Application,
) -> laravel::Result<()> {
    let slug = "ai-subq-verify";
    let (ws_id, owner) = workspace_with_owner(&app, slug).await?;
    let conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision"])).await?;

    let answer = |choice: &str| {
        json!({
            "type": "choice",
            "choice": choice,
            "confidence": 0.9,
            "probabilities": { "utilities": 0.9, "transport": 0.05, "payroll": 0.03, "rent": 0.02 }
        })
    };
    let http = client::fake()
        .with(
            "api.subq.ai/v1/systemone",
            json!({
                "model": "subq-snap-1.3",
                "usage": { "input_tokens": 200, "output_tokens": 15 },
                "answers": {
                    "transaction_1": answer("utilities"),
                    "transaction_2": answer("transport"),
                    "transaction_3": answer("payroll")
                }
            }),
        )
        .prevent_stray_requests();

    let resp = app
        .post(format!("/w/{slug}/ai/models/{snap}/verifications"))
        .acting_as(&owner)
        .json(json!({ "capability": "decision" }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["verification"]["passed"], true);
    assert_eq!(resp.json()["models"][0]["verified_capabilities"], json!(["decision"]));

    http.assert_sent(|request: &Request| {
        let body = request.data();
        body["model"] == "subq-snap-1.3"
            && body["state"].as_array().is_some_and(|items| items.len() == 3)
            && body["questions"]["transaction_1"]["type"] == "choice"
            && body["questions"]["transaction_1"]["instructions"]
                .as_str()
                .is_some_and(|text| text.contains("Meralco electricity bill"))
    });

    #[derive(db::FromRow)]
    struct Row {
        task: String,
        capability: String,
        tokens_in: Option<i32>,
    }
    let rows: Vec<Row> = with_admin_context(async move || {
        db::query!("SELECT task, capability, tokens_in FROM ai_invocations WHERE workspace_id = {ws_id}")
            .select_as()
            .await
    })
    .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task, "verify_decision");
    assert_eq!(rows[0].capability, "decision");
    assert_eq!(rows[0].tokens_in, Some(200));
    Ok(())
}

#[laravel::test]
async fn native_decision_verification_needs_a_probability_for_every_label(app: Application) -> laravel::Result<()> {
    let slug = "ai-subq-verify-labels";
    let (ws_id, owner) = workspace_with_owner(&app, slug).await?;
    let conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision"])).await?;

    let answer = |choice: &str| json!({ "type": "choice", "choice": choice, "confidence": 0.9, "probabilities": { choice: 0.9 } });
    let _http = client::fake()
        .with(
            "api.subq.ai/v1/systemone",
            json!({
                "model": "subq-snap-1.3",
                "usage": { "input_tokens": 200, "output_tokens": 15 },
                "answers": {
                    "transaction_1": answer("utilities"),
                    "transaction_2": answer("transport"),
                    "transaction_3": answer("payroll")
                }
            }),
        )
        .prevent_stray_requests();

    let resp = app
        .post(format!("/w/{slug}/ai/models/{snap}/verifications"))
        .acting_as(&owner)
        .json(json!({ "capability": "decision" }))
        .await;
    resp.assert_status(200);
    assert_eq!(resp.json()["verification"]["passed"], false);
    assert_eq!(resp.json()["verification"]["error"], "schema_invalid");
    assert_eq!(resp.json()["models"][0]["verified_capabilities"], json!([]));

    let recorded: Vec<String> = with_admin_context(async move || {
        db::query!(
            "SELECT concat_ws(' ', status, error_class, tokens_in, tokens_out) FROM ai_invocations
             WHERE workspace_id = {ws_id}"
        )
        .select_as()
        .await
    })
    .await?;
    assert_eq!(recorded, ["error schema_invalid 200 15"]);
    Ok(())
}

#[laravel::test]
async fn subq_and_systemone_database_constraints_are_migration_tested(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-constraints").await?;
    connection(ws_id, "subq", None).await?;
    connection(ws_id, "systemone_compatible", Some("https://systemone.example.test")).await?;

    let missing_base = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let result = with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections (id, workspace_id, kind, label, api_key_encrypted, key_mask)
             VALUES ({missing_base}, {ws_id}, 'systemone_compatible', 'Missing base', {encrypted}, '••••')"
        )
        .insert()
        .await
    })
    .await;
    assert!(result.is_err(), "systemone_compatible requires a base URL");

    let surprising_base = str::uuid();
    let base_url = Some("https://api.subq.ai/v1".to_string());
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let result = with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask)
             VALUES ({surprising_base}, {ws_id}, 'subq', 'Overridden base', {base_url}, {encrypted}, '••••')"
        )
        .insert()
        .await
    })
    .await;
    assert!(
        result.is_err(),
        "first-party SubQ must use its pinned official base URL"
    );
    Ok(())
}

#[laravel::test]
async fn invalid_decision_questions_fail_before_any_network_call(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-invalid-question").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[snap]).await?;

    let criteria: Vec<(&str, Option<typesafe_sdk::JsonContent>)> = Vec::new();
    let request = DecisionRequest::new("Meralco electricity bill")
        .question("category", Question::choice("Classify the transaction", criteria));
    let http = client::fake().prevent_stray_requests();
    let result = Ai::for_workspace(ws_id, None).decide(DECIDE_TASK, &request).await?;
    assert_eq!(result.unwrap_err(), AiError::Unsupported);
    http.assert_sent_count(0);
    Ok(())
}

#[laravel::test]
async fn subq_snap_box_questions_are_unsupported_before_transport(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-box-question").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision", "vision"])).await?;
    set_default(ws_id, "decision", &[snap]).await?;

    let request = DecisionRequest::new("Locate the total in the bill image.")
        .question("region", Question::box_("the total amount"))
        .image("image/png", vec![0x89, b'P', b'N', b'G']);
    let http = client::fake().prevent_stray_requests();
    let result = Ai::for_workspace(ws_id, None).decide(DECIDE_TASK, &request).await?;
    assert_eq!(
        result.unwrap_err(),
        AiError::Unsupported,
        "live SubQ accepts typed image decisions but rejects box questions"
    );
    http.assert_sent_count(0);
    Ok(())
}

#[laravel::test]
async fn decision_replies_missing_typed_answers_are_schema_invalid(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-missing-answer").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[snap]).await?;

    let http = client::fake()
        .with(
            "api.subq.ai/v1/systemone",
            json!({
                "model": "subq-snap-1.3",
                "usage": { "input_tokens": 120, "output_tokens": 0 },
                "answers": {}
            }),
        )
        .prevent_stray_requests();
    let result = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &decision_request())
        .await?;
    assert_eq!(result.unwrap_err(), AiError::SchemaInvalid);
    http.assert_sent_count(1);

    #[derive(db::FromRow)]
    struct Row {
        status: String,
        error_class: Option<String>,
        tokens_in: Option<i32>,
        tokens_out: Option<i32>,
    }
    let rows: Vec<Row> = with_admin_context(async move || {
        db::query!("SELECT status, error_class, tokens_in, tokens_out FROM ai_invocations WHERE workspace_id = {ws_id}")
            .select_as()
            .await
    })
    .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "error");
    assert_eq!(rows[0].error_class.as_deref(), Some("schema_invalid"));
    assert_eq!((rows[0].tokens_in, rows[0].tokens_out), (Some(120), Some(0)));
    Ok(())
}

#[laravel::test]
async fn only_native_decision_models_are_asked_to_decide(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-fallback").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let savant = model(ws_id, conn, "subq-savant-1.4", json!(["decision"])).await?;
    let snap = model(ws_id, conn, "subq-snap-1.3", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[savant, snap]).await?;

    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_reply())
        .prevent_stray_requests();
    let outcome = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &decision_request())
        .await?
        .expect("decision");
    assert_eq!(outcome.value.choice("category").unwrap().choice, "utilities");
    assert_eq!(outcome.model_label, "subq · subq-snap-1.3");
    http.assert_sent_count(1);

    #[derive(db::FromRow)]
    struct Row {
        status: String,
        error_class: Option<String>,
    }
    let rows: Vec<Row> = with_admin_context(async move || {
        db::query!("SELECT status, error_class FROM ai_invocations WHERE workspace_id = {ws_id}")
            .select_as()
            .await
    })
    .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].status.as_str(), rows[0].error_class.as_deref()), ("ok", None));
    Ok(())
}

#[laravel::test]
async fn savant_is_not_used_as_a_snap_decision_model(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-subq-wrong-family").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let savant = model(ws_id, conn, "subq-savant-1.4", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[savant]).await?;
    let http = client::fake().prevent_stray_requests();

    let result = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &decision_request())
        .await?;
    assert_eq!(result.unwrap_err(), AiError::Unconfigured("decision"));
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn systemone_service_prefixes_build_versioned_decision_and_model_endpoints(
    _app: Application,
) -> laravel::Result<()> {
    for (base_url, versioned) in [
        ("https://systemone.example.test", "https://systemone.example.test/v1"),
        (
            "https://systemone.example.test/gateway",
            "https://systemone.example.test/gateway/v1",
        ),
    ] {
        let target = ProviderTarget {
            kind: AiProviderKind::SystemOneCompatible,
            base_url,
            api_key: FAKE_KEY,
            model_id: "snap-compatible",
            supports_json_schema: true,
            max_http_attempts: 3,
            budget: None,
        };
        let pattern_prefix = base_url.trim_start_matches("https://");
        let decision_pattern = format!("{pattern_prefix}/v1/systemone");
        let models_pattern = format!("{pattern_prefix}/v1/models");
        let http = client::fake()
            .with(&decision_pattern, decision_reply())
            .with(
                &models_pattern,
                json!({ "models": [{ "name": "snap-compatible", "description": "Decision model" }] }),
            )
            .prevent_stray_requests();

        let decision = providers::decide(&target, &decision_request()).await?;
        assert_eq!(decision.response.answers.len(), 1);
        let models = providers::list_models(&target).await?;
        assert_eq!(models[0].id, "snap-compatible");
        assert_eq!(models[0].capability_hints, vec![AiCapability::Decision]);
        http.assert_sent(|request: &Request| request.url() == format!("{versioned}/systemone"));
        http.assert_sent(|request: &Request| request.url() == format!("{versioned}/models"));
        http.assert_sent_count(2);
    }
    Ok(())
}

#[laravel::test]
async fn systemone_auth_failure_falls_back_to_subq_snap_with_images(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-mixed-provider-fallback").await?;
    let systemone_conn = connection(ws_id, "systemone_compatible", Some("https://systemone.example.test")).await?;
    let systemone = model(ws_id, systemone_conn, "snap-compatible", json!(["decision", "vision"])).await?;
    let subq_conn = connection(ws_id, "subq", None).await?;
    let snap = model(ws_id, subq_conn, "subq-snap-1.3", json!(["decision", "vision"])).await?;
    set_default(ws_id, "decision", &[systemone, snap]).await?;

    let http = client::fake()
        .with(
            "systemone.example.test/v1/systemone",
            client::response().status(401).json(json!({ "error": FAKE_KEY })),
        )
        .with("api.subq.ai/v1/systemone", decision_reply())
        .prevent_stray_requests();
    let request = DecisionRequest::new("Inspect <photo>, a synthetic bank statement row image.")
        .question(
            "category",
            Question::choice(
                "Classify this business transaction",
                [
                    ("utilities", None),
                    ("transport", None),
                    ("payroll", None),
                    ("rent", None),
                ],
            ),
        )
        .referenced_image("<photo>", "image/png", vec![0x89, b'P', b'N', b'G']);
    let outcome = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &request)
        .await?
        .expect("mixed-provider decision");
    assert_eq!(outcome.value.choice("category").unwrap().choice, "utilities");
    assert_eq!(outcome.model_label, "subq · subq-snap-1.3");
    http.assert_sent(|request: &Request| {
        request.url() == "https://systemone.example.test/v1/systemone"
            && request
                .header("content-type")
                .unwrap_or_default()
                .starts_with("multipart/form-data")
    });
    http.assert_sent(|request: &Request| {
        request.url() == "https://api.subq.ai/v1/systemone" && request.data()["images"][0]["mediaType"] == "image/png"
    });
    http.assert_sent_count(2);

    #[derive(db::FromRow)]
    struct Row {
        status: String,
        error_class: Option<String>,
        connection_id: Option<Uuid>,
    }
    let rows: Vec<Row> = with_admin_context(async move || {
        db::query!("SELECT status, error_class, connection_id FROM ai_invocations WHERE workspace_id = {ws_id}")
            .select_as()
            .await
    })
    .await?;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|row| row.status == "error"
        && row.error_class.as_deref() == Some("auth")
        && row.connection_id == Some(systemone_conn)));
    assert!(
        rows.iter()
            .any(|row| row.status == "ok" && row.connection_id == Some(subq_conn))
    );
    Ok(())
}

#[laravel::test]
async fn subq_non_decision_model_falls_back_to_systemone_path_prefix(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-mixed-path-prefix").await?;
    let subq_conn = connection(ws_id, "subq", None).await?;
    let savant = model(ws_id, subq_conn, "subq-savant-1.4", json!(["decision"])).await?;
    let systemone_conn = connection(
        ws_id,
        "systemone_compatible",
        Some("https://systemone.example.test/gateway"),
    )
    .await?;
    let systemone = model(ws_id, systemone_conn, "snap-compatible", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[savant, systemone]).await?;

    let http = client::fake()
        .with("systemone.example.test/gateway/v1/systemone", decision_reply())
        .prevent_stray_requests();
    let outcome = Ai::for_workspace(ws_id, None)
        .decide(DECIDE_TASK, &decision_request())
        .await?
        .expect("path-prefixed decision");
    assert_eq!(outcome.value.choice("category").unwrap().choice, "utilities");
    assert_eq!(outcome.model_label, "systemone_compatible · snap-compatible");
    http.assert_sent(|request: &Request| request.url() == "https://systemone.example.test/gateway/v1/systemone");
    http.assert_sent_count(1);

    #[derive(db::FromRow)]
    struct Row {
        status: String,
        error_class: Option<String>,
    }
    let rows: Vec<Row> = with_admin_context(async move || {
        db::query!("SELECT status, error_class FROM ai_invocations WHERE workspace_id = {ws_id}")
            .select_as()
            .await
    })
    .await?;
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].status.as_str(), rows[0].error_class.as_deref()), ("ok", None));
    Ok(())
}

fn typed_reply(question: &str, answer: Value) -> Value {
    json!({
        "model": "subq-snap-1.3",
        "usage": { "input_tokens": 120, "output_tokens": 8 },
        "answers": { question: answer }
    })
}

#[laravel::test]
async fn typed_decision_answers_enforce_semantic_contracts(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "ai-systemone-answer-contract").await?;
    let conn = connection(ws_id, "systemone_compatible", Some("https://systemone.example.test")).await?;
    let snap = model(ws_id, conn, "snap-compatible", json!(["decision", "vision"])).await?;
    set_default(ws_id, "decision", &[snap]).await?;

    let invalid_choice_label = typed_reply(
        "category",
        json!({
            "type": "choice",
            "choice": "unknown",
            "confidence": 0.94,
            "probabilities": { "utilities": 0.94, "transport": 0.03, "payroll": 0.02, "rent": 0.01 }
        }),
    );
    let invalid_choice_keys = typed_reply(
        "category",
        json!({
            "type": "choice",
            "choice": "utilities",
            "confidence": 0.94,
            "probabilities": { "utilities": 0.94, "transport": 0.03, "payroll": 0.02, "unknown": 0.01 }
        }),
    );
    let invalid_noul = typed_reply("is_bill", json!({ "type": "noul", "noul": 1.01 }));
    let invalid_score = typed_reply(
        "quality",
        json!({
            "type": "score",
            "score": 3.01,
            "confidence": 0.8,
            "legend": { "0": "bad", "1": "ok", "2": "great" },
            "probabilities": { "0": 0.1, "1": 0.1, "2": 0.8 }
        }),
    );
    let invalid_box = typed_reply(
        "region",
        json!({
            "type": "box",
            "box": { "top": 0.8, "bottom": 0.2, "left": 0.1, "right": 0.4 },
            "confidence": 0.8
        }),
    );
    let valid_score = typed_reply(
        "quality",
        json!({
            "type": "score",
            "score": 1.7,
            "confidence": 0.8,
            "legend": { "0": "bad", "1": "ok", "2": "great" },
            "probabilities": { "0": 0.1, "1": 0.1, "2": 0.8 }
        }),
    );
    let valid_box = typed_reply(
        "region",
        json!({
            "type": "box",
            "box": { "top": 0.1, "bottom": 0.4, "left": 0.2, "right": 0.8 },
            "confidence": 0.7
        }),
    );
    let responses = client::sequence()
        .push(invalid_choice_label)
        .push(invalid_choice_keys)
        .push(invalid_noul)
        .push(invalid_score)
        .push(invalid_box)
        .push(valid_score)
        .push(valid_box);
    let http = client::fake()
        .with("systemone.example.test/v1/systemone", responses)
        .prevent_stray_requests();

    let ai = || Ai::for_workspace(ws_id, None);
    assert_eq!(
        ai().decide(DECIDE_TASK, &decision_request()).await?.unwrap_err(),
        AiError::SchemaInvalid,
        "a choice outside the question criteria must be rejected"
    );
    assert_eq!(
        ai().decide(DECIDE_TASK, &decision_request()).await?.unwrap_err(),
        AiError::SchemaInvalid,
        "choice probabilities must use exactly the question criteria keys"
    );
    let noul_request =
        DecisionRequest::new("Meralco electricity bill").question("is_bill", Question::noul("Is this a utility bill?"));
    assert_eq!(
        ai().decide(DECIDE_TASK, &noul_request).await?.unwrap_err(),
        AiError::SchemaInvalid,
        "noul probabilities outside [0, 1] must be rejected"
    );
    let score_request = DecisionRequest::new("Meralco electricity bill").question(
        "quality",
        Question::score("Rate extraction confidence", ["bad", "ok", "great"]),
    );
    assert_eq!(
        ai().decide(DECIDE_TASK, &score_request).await?.unwrap_err(),
        AiError::SchemaInvalid,
        "scores outside the rubric index bounds must be rejected"
    );
    let box_request = DecisionRequest::new("Locate the total in the bill image <photo>.")
        .question("region", Question::box_("the total amount"))
        .referenced_image("<photo>", "image/png", vec![0x89, b'P', b'N', b'G']);
    assert_eq!(
        ai().decide(DECIDE_TASK, &box_request).await?.unwrap_err(),
        AiError::SchemaInvalid,
        "inverted box coordinates must be rejected"
    );

    let score = ai()
        .decide(DECIDE_TASK, &score_request)
        .await?
        .expect("valid score decision");
    assert_eq!(score.value.score("quality").unwrap().score, 1.7);
    let located = ai()
        .decide(DECIDE_TASK, &box_request)
        .await?
        .expect("valid box decision");
    assert_eq!(located.value.box_("region").unwrap().confidence, Some(0.7));
    http.assert_sent_count(7);

    #[derive(db::FromRow)]
    struct Row {
        status: String,
        error_class: Option<String>,
        tokens_in: Option<i32>,
    }
    let rows: Vec<Row> = with_admin_context(async move || {
        db::query!("SELECT status, error_class, tokens_in FROM ai_invocations WHERE workspace_id = {ws_id}")
            .select_as()
            .await
    })
    .await?;
    assert_eq!(rows.len(), 7);
    assert_eq!(rows.iter().filter(|row| row.status == "error").count(), 5);
    assert!(
        rows.iter()
            .filter(|row| row.status == "error")
            .all(|row| row.error_class.as_deref() == Some("schema_invalid") && row.tokens_in == Some(120))
    );
    assert_eq!(rows.iter().filter(|row| row.status == "ok").count(), 2);
    Ok(())
}

#[laravel::test]
async fn a_gemini_key_refused_as_a_bad_request_counts_as_a_bad_key(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = workspace_with_owner(&app, "ai-gemini-key").await?;
    let conn = connection(ws_id, "gemini", None).await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE ai_connections SET status = 'ok', last_tested_at = now() - interval '1 day' WHERE id = {conn}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;

    for (reason, error, status, tested_now) in [
        ("FIELD_INVALID", "unsupported", "ok", false),
        ("API_KEY_INVALID", "auth", "invalid", true),
    ] {
        let _http = client::fake()
            .with(
                "generativelanguage.googleapis.com/*",
                client::response().status(400).json(json!({
                    "error": {
                        "code": 400,
                        "status": "INVALID_ARGUMENT",
                        "details": [{ "@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": reason }],
                    }
                })),
            )
            .prevent_stray_requests();
        let resp = app
            .post(format!("/w/ai-gemini-key/ai/connections/{conn}/test"))
            .acting_as(&owner)
            .await;
        resp.assert_status(200);
        assert_eq!(resp.json()["error"], error);
        assert_eq!(resp.json()["status"], status);
        let tested: Option<bool> = with_admin_context(async move || {
            db::query!("SELECT last_tested_at > now() - interval '1 hour' FROM ai_connections WHERE id = {conn}")
                .scalar()
                .await
        })
        .await?;
        assert_eq!(tested, Some(tested_now), "{reason}");

        // A planner call shares a budget and is sent once; it reads the same reason.
        let budget = RequestBudget::new(1, std::time::Duration::from_secs(5));
        let target = ProviderTarget {
            kind: AiProviderKind::Gemini,
            base_url: "https://generativelanguage.googleapis.com/v1beta",
            api_key: FAKE_KEY,
            model_id: "gemini-2.5-flash",
            supports_json_schema: true,
            max_http_attempts: 1,
            budget: Some(&budget),
        };
        let reply = providers::complete(&target, &AiRequest::new("Plan.").text("Hi")).await;
        assert_eq!(reply.unwrap_err().class(), error);
    }
    Ok(())
}

#[laravel::test]
async fn a_model_is_only_chosen_for_work_its_provider_can_do(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = workspace_with_owner(&app, "ai-serves").await?;
    let conn = connection(ws_id, "subq", None).await?;
    let everything = json!(["text", "vision", "decision"]);
    let snap = model(ws_id, conn, "subq-snap-1.3", everything.clone()).await?;
    let savant = model(ws_id, conn, "subq-savant-1.4", everything).await?;
    for (path, model_ids, refused) in [
        ("defaults/vision", vec![savant, snap], Some(("subq-snap-1.3", "vision"))),
        ("defaults/text", vec![snap], Some(("subq-snap-1.3", "text"))),
        (
            "defaults/decision",
            vec![snap, savant],
            Some(("subq-savant-1.4", "decision")),
        ),
        (
            "tasks/statement_extraction",
            vec![snap],
            Some(("subq-snap-1.3", "vision")),
        ),
        ("defaults/vision", vec![savant], None),
        ("defaults/decision", vec![snap], None),
    ] {
        let resp = app
            .put(format!("/w/ai-serves/ai/{path}"))
            .acting_as(&owner)
            .json(json!({ "model_ids": model_ids }))
            .await;
        let Some((name, capability)) = refused else {
            assert_eq!(resp.status(), 200, "{path}");
            continue;
        };
        assert_eq!(resp.status(), 422, "{path}");
        assert_eq!(
            resp.json()["message"],
            format!(
                "{name} cannot be chosen for {capability}: the model must be enabled and declare {capability}, \
                 and its provider must be able to do that work."
            )
        );
    }

    let settings = app.get("/w/ai-serves/ai").acting_as(&owner).await.json();
    for (id, servable) in [
        (snap, json!(["image_generation", "decision", "embeddings"])),
        (savant, json!(["text", "vision", "image_generation", "embeddings"])),
    ] {
        let models = settings["models"].as_array().unwrap();
        let model = models.iter().find(|model| model["id"] == json!(id)).unwrap();
        assert_eq!(model["servable_capabilities"], servable);
    }

    let ai = Ai::for_workspace(ws_id, None);
    assert!(ai.has_candidate(STATEMENT_EXTRACTION).await?);
    assert!(AiCapabilities::for_workspace(ws_id).await?.vision);
    set_default(ws_id, "vision", &[snap]).await?;
    assert!(!ai.has_candidate(STATEMENT_EXTRACTION).await?);
    assert!(!AiCapabilities::for_workspace(ws_id).await?.vision);
    set_default(ws_id, "vision", &[snap, savant]).await?;
    assert!(AiCapabilities::for_workspace(ws_id).await?.vision);
    Ok(())
}
