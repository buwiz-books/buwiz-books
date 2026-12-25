use app::models::{User, Workspace, encrypt_api_key, mask_api_key};
use app::seeders::seed_demo_workspaces;
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::http::client;
use laravel::str;
use laravel::testing::MakesHttpRequests;
use laravel::time::ToSpan;
use serde_json::{Map, Value, json};

const OPERATIONS: &str = "/w/manila-trading/assistant/operations";
const MESSAGES: &str = "/w/manila-trading/assistant/messages";
const OPENAI_URL: &str = "api.openai.com/v1/chat/completions";
// resources/js/components/assistant/contract.test.ts reads the same file.
const CONTRACT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/resources/js/components/assistant/contract.json"
);

async fn send(app: &Application, user: &User, thread: &Value, message: Value) -> Value {
    let response = app
        .post(MESSAGES)
        .acting_as(user)
        .json(json!({"version":2,"thread":thread,"turn":str::uuid(),"message":message}))
        .await;
    response.assert_status(200);
    response.json()["result"].clone()
}

fn read(operation: &str, fields: Value) -> Value {
    json!({"kind":"operation","operation":operation,"metric_version":1,"fields":fields})
}

async fn owner_with_planner() -> laravel::Result<User> {
    seed_demo_workspaces().await?;
    let (connection, model, task) = (str::uuid(), str::uuid(), str::uuid());
    let key = "sk-test-contract-0123456789abcdef";
    let (encrypted, mask) = (encrypt_api_key(key)?, mask_api_key(key));
    let (capabilities, models) = (json!(["text"]).to_string(), json!([model]).to_string());
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        let mut workspaces: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_as()
            .await?;
        let ws = workspaces.remove(0).id;
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({connection}, {ws}, 'openai', 'openai', NULL, {encrypted}, {mask}, true)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({model}, {ws}, {connection}, 'gpt-4o-mini', {capabilities}::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_task_overrides (id, workspace_id, task, model_ids)
             VALUES ({task}, {ws}, 'assistant_plan', {models}::jsonb)
             ON CONFLICT (workspace_id, task) DO UPDATE SET model_ids = EXCLUDED.model_ids"
        )
        .insert()
        .await?;
        Ok(users.remove(0))
    })
    .await
}

/// Every key with the type of its value. A list counts by its first entry.
fn shape(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields.iter().map(|(k, v)| (k.clone(), shape(v))).collect(),
        Value::Array(items) => items.iter().take(1).map(shape).collect(),
        Value::Null => json!("null"),
        Value::Bool(_) => json!("boolean"),
        Value::Number(_) => json!("number"),
        Value::String(_) => json!("string"),
    }
}

fn without_draft(choices: &Value) -> Value {
    let mut choices = choices.clone();
    for choice in choices.as_object_mut().unwrap().values_mut() {
        choice.as_object_mut().unwrap().remove("draft");
    }
    choices
}

#[laravel::test]
async fn the_page_and_the_server_agree_on_every_list_and_reply(app: Application) -> laravel::Result<()> {
    let user = owner_with_planner().await?;
    let user = &user;
    let mut listed: Value = app.get(OPERATIONS).acting_as(user).await.json();
    listed["calendar"] = json!({"today":"2026-12-14","fiscal_start":1});
    let released: Value = app.get(format!("{OPERATIONS}?version=2")).acting_as(user).await.json();

    let thread = json!(str::uuid());
    let (mut choices, mut results) = (Map::new(), Map::new());
    let clarify = json!({"kind":"clarify","operation":null,"hints":[],"unused":[]});
    let http = client::fake()
        .with(
            OPENAI_URL,
            json!({
                "choices": [{ "message": { "role": "assistant", "content": clarify.to_string() } }],
                "usage": { "prompt_tokens": 140, "completion_tokens": 35 },
            }),
        )
        .prevent_stray_requests();
    let vague = json!({"kind":"question","question":"How are we doing lately with money things?"});
    choices.insert(
        "a question that needs a choice".into(),
        send(&app, user, &thread, vague).await,
    );
    http.assert_sent_count(1);

    let ranges = |from, to| json!({"mode":"ranges","ranges":[{"from":from,"to":to}]});
    let plan = json!({
        "dataset": "posted_ledger_lines", "measure": "net_activity", "group_by": ["account_type"],
        "filters": { "exclude_reversals": false }, "currency_mode": "functional", "order_by": "measure_desc",
        "limit": 50,
    });
    for (operation, fields, to) in [
        ("ledger.account_activity", json!({"account":"10200"}), "2026-12-02"),
        ("accounts.category_activity", json!({"category":"60400"}), "2026-12-14"),
        ("reports.profit_and_loss", json!({}), "2026-12-02"),
        ("ledger.largest_expense", json!({}), "2026-12-14"),
        ("ledger.largest_journal", json!({}), "2026-12-14"),
        ("codemode.query", json!({"plan":plan}), "2026-12-02"),
    ] {
        // Stay below the limit for messages in one minute.
        app.travel(2.minutes());
        choices.insert(
            operation.into(),
            send(&app, user, &thread, read(operation, json!({}))).await,
        );
        for (kind, period) in [
            ("result", ranges("2026-12-01", to)),
            ("empty", ranges("1999-12-01", "1999-12-02")),
        ] {
            let mut fields = fields.clone();
            fields["period"] = period;
            let reply = send(&app, user, &thread, read(operation, fields)).await;
            assert_eq!(reply["kind"], kind, "{operation}");
            let scope = json!({"scope":reply["scope"]});
            results.insert(format!("{operation} {kind}"), reply);
            if matches!(
                operation,
                "ledger.account_activity" | "accounts.category_activity" | "reports.profit_and_loss"
            ) {
                for next in ["analysis.compare", "analysis.breakdown"] {
                    let reply = send(&app, user, &thread, read(next, scope.clone())).await;
                    assert_eq!(reply["kind"], kind, "{next} of {operation}");
                    results.insert(format!("{next} of {operation} {kind}"), reply);
                }
            }
        }
    }
    for (operation, fields) in [
        ("analysis.compare", json!({})),
        ("analysis.breakdown", json!({})),
        ("codemode.query", json!({"period":ranges("2026-12-01", "2026-12-02")})),
    ] {
        let key = if operation == "codemode.query" {
            "codemode.query without a plan"
        } else {
            operation
        };
        choices.insert(key.into(), send(&app, user, &thread, read(operation, fields)).await);
    }

    let live = json!({"listed":listed,"released":released,"choices":choices,"results":results});
    // Run with WRITE_CONTRACT=1 after a wanted change, then run the front-end tests.
    if std::env::var_os("WRITE_CONTRACT").is_some() {
        std::fs::write(CONTRACT, serde_json::to_string_pretty(&live)?)?;
    }
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(CONTRACT)?)?;
    assert_eq!(saved["listed"], live["listed"]);
    assert_eq!(saved["released"], live["released"]);
    assert_eq!(without_draft(&saved["choices"]), without_draft(&live["choices"]));
    for (name, reply) in live["results"].as_object().unwrap() {
        assert_eq!(shape(&saved["results"][name]), shape(reply), "{name}");
    }
    Ok(())
}
