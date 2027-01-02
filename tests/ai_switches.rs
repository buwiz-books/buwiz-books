//! What the switches of the AI settings turn off, and what keeps working without them.

use app::ai::{Ai, AiError, AiRequest, AiSwitch, AiTask, AiTaskName, DecisionRequest, ROUTABLE_TASKS, RequestBudget};
use app::ingestion::IngestionActor;
use app::ingestion::manual_csv::{ManualCsvStagingService, ManualCsvUploadInput};
use app::jobs::ExtractStatementJob;
use app::models::{AiCapability, User, WorkspaceRole};
use app::statement_reading::extraction::ExtractionStatus;
use app::statement_reading::{StatementReading, normalize_image};
use app::tenancy::{with_admin_context, with_workspace_context};
use base64::{Engine as _, engine::general_purpose};
use image::{ImageFormat, RgbImage};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client;
use laravel::model::create;
use laravel::queue;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};
use std::time::Duration;
use typesafe_sdk::Question;

const TEXT_MODEL: &str = "Main · writer";
const FALLBACK_MODEL: &str = "Main · second";
const VISION_MODEL: &str = "Main · reader";
const DECISION_MODEL: &str = "Snap · subq-snap-test";

async fn make_user(name: &str) -> laravel::Result<User> {
    let email = format!("{name}@example.com");
    let password = Password::from("AiSwitches!2026");
    create!(User {
        name,
        email: &email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
}

struct Books<'a> {
    app: &'a Application,
    owner: &'a User,
    slug: &'static str,
    ws_id: Uuid,
}

impl<'a> Books<'a> {
    async fn open(app: &'a Application, owner: &'a User, slug: &'static str) -> Self {
        let created = app
            .post("/workspaces")
            .acting_as(owner)
            .json(json!({
                "name": slug,
                "slug": slug,
                "functional_currency": "PHP",
                "timezone": "Asia/Manila",
                "coa_preset": "philippines_smb",
            }))
            .await;
        created.assert_status(201);
        let ws_id = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
        Self {
            app,
            owner,
            slug,
            ws_id,
        }
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let response = self
            .app
            .post(format!("/w/{}{path}", self.slug))
            .acting_as(self.owner)
            .json(body)
            .await;
        assert!(response.status().is_success(), "{path}: {}", response.text());
        response.json()
    }

    async fn put(&self, path: &str, body: Value) -> Value {
        let response = self
            .app
            .put(format!("/w/{}/ai{path}", self.slug))
            .acting_as(self.owner)
            .json(body)
            .await;
        response.assert_status(200);
        response.json()
    }

    async fn turn(&self, switch: &str, on: bool) -> Value {
        self.put(&format!("/switches/{switch}"), json!({ "on": on })).await
    }

    async fn settings(&self) -> Value {
        let response = self.app.get(format!("/w/{}/ai", self.slug)).acting_as(self.owner).await;
        response.assert_status(200);
        response.json()
    }

    async fn model(&self, connection_id: &Value, model_id: &str, capabilities: Value) -> Value {
        self.post(
            "/ai/models",
            json!({
                "connection_id": connection_id, "model_id": model_id, "capabilities": capabilities,
                "input_price_per_mtok": "0.50", "output_price_per_mtok": "2.00",
            }),
        )
        .await["model_id"]
            .take()
    }

    /// Gives every task a model: two for text, one for pictures and one for decisions.
    async fn add_models(&self) -> laravel::Result<()> {
        let connect = async |kind: &str, label: &str| {
            self.post(
                "/ai/connections",
                json!({ "kind": kind, "label": label, "api_key": "sk-test-0123456789" }),
            )
            .await["connection_id"]
                .take()
        };
        let main = connect("openai", "Main").await;
        let snap = connect("subq", "Snap").await;
        let writer = self.model(&main, "writer", json!(["text"])).await;
        let second = self.model(&main, "second", json!(["text"])).await;
        let reader = self.model(&main, "reader", json!(["vision"])).await;
        let decider = self.model(&snap, "subq-snap-test", json!(["decision"])).await;
        for (capability, models) in [
            ("text", json!([writer, second])),
            ("vision", json!([reader])),
            ("decision", json!([decider])),
        ] {
            self.put(&format!("/defaults/{capability}"), json!({ "model_ids": models }))
                .await;
        }
        Ok(())
    }

    fn ai(&self) -> Ai {
        Ai::for_workspace(self.ws_id, None)
    }

    async fn account(&self, number: &str) -> Uuid {
        let (ws_id, number) = (self.ws_id, number.to_string());
        with_admin_context(async move || {
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
                .scalar()
                .await
        })
        .await
        .unwrap()
        .expect("the account of the preset")
    }
}

fn openai_reply(content: &str) -> Value {
    json!({ "choices": [{ "message": { "role": "assistant", "content": content } }] })
}

/// Turns the switch off when an attempt or a page ends, so it lands between two calls of one run.
async fn turn_off_after_the_next_call() -> laravel::Result<()> {
    with_admin_context(async || {
        db::query!(
            "CREATE FUNCTION turn_off_a_switch() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 INSERT INTO ai_off_switches (id, workspace_id, switch)
                 VALUES (gen_random_uuid(), NEW.workspace_id, TG_ARGV[0]) ON CONFLICT DO NOTHING;
                 RETURN NEW;
             END $$"
        )
        .statement()
        .await?;
        db::query!(
            "CREATE TRIGGER turn_off_chat AFTER UPDATE ON ai_invocations
             FOR EACH ROW EXECUTE FUNCTION turn_off_a_switch('chat')"
        )
        .statement()
        .await?;
        db::query!(
            "CREATE TRIGGER turn_off_statements AFTER UPDATE OF status ON statement_extraction_pages
             FOR EACH ROW EXECUTE FUNCTION turn_off_a_switch('statements')"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await
}

fn png(height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    RgbImage::new(800, height)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

#[laravel::test]
async fn every_switch_is_on_until_an_owner_or_admin_turns_it_off(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-owner").await?;
    let books = Books::open(&app, &owner, "switch-roles").await;
    let states = |settings: &Value| -> Vec<(String, bool)> {
        settings["switches"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["name"].as_str().unwrap().to_string(),
                    item["on"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    let expected = |off: Option<&str>| -> Vec<(String, bool)> {
        ["chat", "statements", "bank_categories", "rule_notes"]
            .map(|name| (name.to_string(), Some(name) != off))
            .to_vec()
    };
    assert_eq!(states(&books.settings().await), expected(None));

    let path = "/w/switch-roles/ai/switches/chat";
    for (role, status) in [
        (WorkspaceRole::Admin, 200),
        (WorkspaceRole::Accountant, 403),
        (WorkspaceRole::Bookkeeper, 403),
        (WorkspaceRole::Viewer, 403),
    ] {
        let member = make_user(&format!("switch-{}", role.as_str())).await?;
        let (id, ws_id, user_id, role) = (str::uuid(), books.ws_id, member.id as i64, role.as_str());
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO workspace_members (id, workspace_id, user_id, role) VALUES ({id}, {ws_id}, {user_id}, {role})"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await?;
        let response = app.put(path).acting_as(&member).json(json!({ "on": false })).await;
        assert_eq!(response.status(), status, "{role}: {}", response.text());
        let off = (status == 200).then_some("chat");
        assert_eq!(states(&books.settings().await), expected(off), "{role}");
        books.turn("chat", true).await;
    }

    let stranger = make_user("switch-stranger").await?;
    let refused = app.put(path).acting_as(&stranger).json(json!({ "on": false })).await;
    assert!(refused.status().is_client_error());
    let unknown = app
        .put("/w/switch-roles/ai/switches/everything")
        .acting_as(&owner)
        .json(json!({ "on": false }))
        .await;
    unknown.assert_status(404);
    assert_eq!(states(&books.settings().await), expected(None));
    Ok(())
}

#[laravel::test]
async fn only_a_real_change_of_a_switch_is_in_the_activity_log(app: Application) -> laravel::Result<()> {
    #[derive(Debug, PartialEq, db::FromRow)]
    struct Entry {
        action: String,
        entity_type: String,
        actor_user_id: Option<i64>,
        metadata: Value,
    }
    let owner = make_user("switch-log").await?;
    let books = Books::open(&app, &owner, "switch-log").await;
    for on in [true, false, false, true, true] {
        books.turn("rule_notes", on).await;
    }
    let ws_id = books.ws_id;
    let entries: Vec<Entry> = db::query!(
        "SELECT action, entity_type, actor_user_id, metadata FROM activity_logs
         WHERE workspace_id = {ws_id} AND action LIKE 'ai_switch%'
         ORDER BY action"
    )
    .select_as()
    .await?;
    let entry = |action: &str| Entry {
        action: action.to_string(),
        entity_type: "ai_switch".to_string(),
        actor_user_id: Some(owner.id as i64),
        metadata: json!({ "switch": "rule_notes" }),
    };
    assert_eq!(entries, [entry("ai_switch.turned_off"), entry("ai_switch.turned_on")]);
    Ok(())
}

#[laravel::test]
async fn a_switch_stops_exactly_its_own_tasks_in_its_own_workspace(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-tasks").await?;
    let books = Books::open(&app, &owner, "switch-tasks").await;
    let others = Books::open(&app, &owner, "switch-tasks-other").await;
    books.add_models().await?;
    others.add_models().await?;

    let covered = [
        (
            "chat",
            vec![
                AiTaskName::AssistantPlan,
                AiTaskName::AssistantQueryPlan,
                AiTaskName::WorkspaceAssistant,
                AiTaskName::EveningWords,
            ],
        ),
        ("statements", vec![AiTaskName::StatementExtraction]),
        (
            "bank_categories",
            vec![
                AiTaskName::BankImportClassification,
                AiTaskName::BankImportClassificationStructured,
            ],
        ),
        ("rule_notes", vec![AiTaskName::RuleScan]),
    ];
    assert_eq!(covered.len(), AiSwitch::ALL.len());
    for (switch, tasks) in covered {
        books.turn(switch, false).await;
        for spec in ROUTABLE_TASKS {
            let task = AiTask {
                name: spec.name,
                capability: spec.capability,
            };
            let expected = if tasks.contains(&spec.name) {
                Err(AiError::TurnedOff)
            } else {
                Ok(())
            };
            assert_eq!(books.ai().ready(task).await?, expected, "{switch}: {:?}", spec.name);
            assert_eq!(others.ai().ready(task).await?, Ok(()), "{switch}: {:?}", spec.name);
        }
        books.turn(switch, true).await;
    }
    Ok(())
}

#[laravel::test]
async fn no_kind_of_call_goes_around_a_switch_that_is_off(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-calls").await?;
    let books = Books::open(&app, &owner, "switch-calls").await;
    books.add_models().await?;
    let settings = books.settings().await;
    let writer = &settings["defaults"]["text"][0];
    books
        .put("/tasks/workspace_assistant", json!({ "model_ids": [writer] }))
        .await;
    let http = client::fake().prevent_stray_requests();
    let chat = AiTask {
        name: AiTaskName::WorkspaceAssistant,
        capability: AiCapability::Text,
    };
    let decision = AiTask {
        name: AiTaskName::BankImportClassification,
        capability: AiCapability::Decision,
    };
    let request = AiRequest::new("Answer.").text("Hello");
    let structured = request.clone().schema("answer", json!({ "type": "object" }));
    let budget = RequestBudget::new(2, Duration::from_secs(5));
    let choice = DecisionRequest::new("A line").question("ok", Question::noul("Is it fine?"));

    books.turn("chat", false).await;
    books.turn("bank_categories", false).await;
    let ai = books.ai();
    let off = Some(AiError::TurnedOff);
    assert_eq!(ai.text(chat, &request).await?.err(), off);
    let picture = request.clone().image("image/png", png(20));
    assert_eq!(ai.text(chat, &picture).await?.err(), off);
    assert_eq!(ai.complete(chat, &request).await?.err(), off);
    assert_eq!(ai.json::<Value>(chat, &structured).await?.err(), off);
    let bounded = ai.json_strict_bounded::<Value>(chat, &structured, &budget).await?;
    assert_eq!(bounded.err(), off);
    assert_eq!(ai.decide(decision, &choice).await?.err(), off);
    http.assert_nothing_sent();

    let ws_id = books.ws_id;
    let recorded: Option<i64> = with_admin_context(async move || {
        db::query!("SELECT count(*) FROM ai_invocations WHERE workspace_id = {ws_id}")
            .scalar()
            .await
    })
    .await?;
    assert_eq!(recorded, Some(0));
    Ok(())
}

#[laravel::test]
async fn a_switch_turned_off_during_a_call_stops_the_fallback_model(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-fallback").await?;
    let books = Books::open(&app, &owner, "switch-fallback").await;
    books.add_models().await?;
    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", client::response().status(400))
        .prevent_stray_requests();
    let chat = AiTask {
        name: AiTaskName::WorkspaceAssistant,
        capability: AiCapability::Text,
    };
    let request = AiRequest::new("Answer.").text("Hello");

    assert_eq!(books.ai().text(chat, &request).await?.err(), Some(AiError::Unsupported));
    http.assert_sent_count(2);

    turn_off_after_the_next_call().await?;
    assert_eq!(books.ai().text(chat, &request).await?.err(), Some(AiError::TurnedOff));
    http.assert_sent_count(3);
    Ok(())
}

#[laravel::test]
async fn a_running_read_stops_before_its_next_page_and_opens_the_manual_way(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-pages").await?;
    let books = Books::open(&app, &owner, "switch-pages").await;
    books.add_models().await?;
    let queue = queue::fake();
    let page = json!({
        "document_type": "bank_statement", "is_statement": true, "statement_score": 0.97,
        "institution_name": "Sample Bank", "account_name": "Checking", "account_mask_last4": "4821",
        "currency_code": "PHP", "period_start": "2026-11-01", "period_end": "2026-11-30",
        "opening_balance": "100.00", "closing_balance": "150.00", "total_credits": "50.00", "total_debits": "0.00",
        "lines": [{
            "transaction_date": "2026-11-03", "description": "Client deposit", "reference": null, "amount": "50.00",
            "running_balance": "150.00", "confidence": 0.95, "bbox": [300, 40, 330, 960],
        }],
    });
    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", openai_reply(&page.to_string()))
        .prevent_stray_requests();
    let start = async |heights: [u32; 2]| {
        let pages = heights.map(|height| normalize_image(&png(height)).unwrap()).to_vec();
        StatementReading::start(books.ws_id, owner.id as i64, "november.png", "image/png", pages).await
    };

    let running = start([600, 601]).await?.expect("a read");
    let queued = start([602, 603]).await?.expect("a read");
    turn_off_after_the_next_call().await?;
    for (extraction_id, calls) in [(running, 1), (queued, 1)] {
        let job = ExtractStatementJob {
            workspace_id: books.ws_id,
            extraction_id,
        };
        job.handle().await?;
        http.assert_sent_count(calls);
        let (status, _) = StatementReading::find(books.ws_id, extraction_id).await?.unwrap();
        assert_eq!(status, ExtractionStatus::Failed);
        let shown = app
            .get(format!("/w/switch-pages/reconciliations/extractions/{extraction_id}"))
            .acting_as(&owner)
            .await;
        shown.assert_status(200);
        assert_eq!(shown.json()["error"], "turned_off");
    }

    queue.assert_pushed_times::<ExtractStatementJob>(2);
    let upload = books
        .post(
            "/reconciliations/smart-upload",
            json!({
                "filename": "december.png",
                "content_type": "image/png",
                "data_base64": general_purpose::STANDARD.encode(png(604)),
                "commit": false,
            }),
        )
        .await;
    assert_eq!(upload["extraction_id"], Value::Null);
    assert_eq!(upload["extraction_error"], "turned_off");
    queue.assert_pushed_times::<ExtractStatementJob>(2);
    http.assert_sent_count(1);

    books.turn("statements", true).await;
    assert!(start([600, 601]).await?.is_some_and(|id| id != running));
    Ok(())
}

#[laravel::test]
async fn chat_that_is_off_says_so_and_guided_chat_keeps_working(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-chat").await?;
    let books = Books::open(&app, &owner, "switch-chat").await;
    books.add_models().await?;
    books.turn("chat", false).await;
    let http = client::fake().prevent_stray_requests();

    let picture = format!("data:image/png;base64,{}", general_purpose::STANDARD.encode(png(20)));
    for images in [json!([]), json!([picture])] {
        let chat = books
            .post(
                "/assistant/messages",
                json!({ "question": "Explain this.", "images": images }),
            )
            .await;
        assert_eq!(chat, json!({ "error": "turned_off" }));
    }
    let ask = async |message: Value| {
        books
            .post(
                "/assistant/messages",
                json!({ "version": 2, "thread": str::uuid(), "turn": str::uuid(), "message": message }),
            )
            .await["result"]
            .take()
    };
    assert_eq!(
        ask(json!({ "kind": "question", "question": "How much moved through 10200?" })).await,
        json!({ "kind": "unavailable", "reason": "turned_off" })
    );
    let guided = ask(json!({
        "kind": "operation", "operation": "reports.profit_and_loss", "metric_version": 1,
        "fields": { "period": { "mode": "month", "year": 2026, "month": 12 } },
    }))
    .await;
    assert!(
        ["result", "empty"].contains(&guided["kind"].as_str().unwrap()),
        "{guided}"
    );
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn a_bank_import_works_without_suggestions_when_they_are_off(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-import").await?;
    let books = Books::open(&app, &owner, "switch-import").await;
    books.add_models().await?;
    books.turn("bank_categories", false).await;
    let http = client::fake().prevent_stray_requests();
    let mut import = json!({
        "bank_account_id": books.account("10200").await,
        "default_category_id": books.account("60100").await,
        "date_format": "YYYY-MM-DD",
        "positive_is_inflow": true,
        "rows": [{
            "row": 1, "date": "2026-12-01", "amount": "-54.20", "description": "Fuel", "reference": "REF-1",
        }],
    });
    let checked = books.post("/transactions/import/bank/validate", import.clone()).await;
    assert_eq!(checked["rows"][0]["valid"], true);
    assert_eq!(checked["rows"][0]["category_suggestion"]["reason"], "ai_turned_off");
    import["post"] = json!(false);
    let imported = books.post("/transactions/import/bank/commit", import).await;
    assert_eq!(imported["imported"], 1);
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn a_rule_scan_keeps_its_result_when_notes_are_off(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-rules").await?;
    let books = Books::open(&app, &owner, "switch-rules").await;
    books.add_models().await?;
    let (ws_id, actor_id) = (books.ws_id, owner.id as i64);
    let input = ManualCsvUploadInput {
        workspace_id: ws_id,
        filename: Some("rules.csv".into()),
        csv_bytes: b"date,description,amount,reference,payee,currency,external_line_id\n\
                     2026-12-01,HILLTOP FUEL,-54.20,REF-1,Hilltop,PHP,line-1\n"
            .to_vec(),
        ingestion_idempotency_key: "switch-rules".into(),
        financial_account_id: None,
        date_format: "YYYY-MM-DD".into(),
        positive_is_inflow: true,
    };
    with_workspace_context(ws_id, Some(actor_id), WorkspaceRole::Owner, async move |_ctx| {
        ManualCsvStagingService::stage_upload(input, IngestionActor::user(actor_id, str::uuid())).await
    })
    .await?;
    books.turn("rule_notes", false).await;
    let http = client::fake().prevent_stray_requests();

    let scan = books.post("/rules/scans", json!({})).await;
    let item_id = &scan["rows"][0]["ingestion_item_id"];
    let explained = books
        .post("/rules/scans", json!({ "item_id": item_id, "explain": true }))
        .await;
    assert_eq!(explained["ai"], json!({ "error": "turned_off" }));
    assert_eq!(explained["rows"], scan["rows"]);
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn a_statement_stays_with_its_own_model_when_that_model_has_no_price(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-own-model").await?;
    let books = Books::open(&app, &owner, "switch-own-model").await;
    books.add_models().await?;
    let connection_id = books.settings().await["connections"][0]["id"].clone();
    let own = books.model(&connection_id, "own-reader", json!(["vision"])).await;
    books
        .put("/tasks/statement_extraction", json!({ "model_ids": [own] }))
        .await;
    let queue = queue::fake();
    let http = client::fake().prevent_stray_requests();
    let pages = vec![normalize_image(&png(600))?];
    let queued = StatementReading::start(books.ws_id, owner.id as i64, "november.png", "image/png", pages)
        .await?
        .expect("a read");
    let ws_id = books.ws_id;
    with_admin_context(async move || {
        db::query!(
            "UPDATE ai_models SET input_price_per_mtok = NULL, output_price_per_mtok = NULL
             WHERE workspace_id = {ws_id} AND model_id = 'own-reader'"
        )
        .update()
        .await
    })
    .await?;

    let job = ExtractStatementJob {
        workspace_id: ws_id,
        extraction_id: queued,
    };
    job.handle().await?;
    let (status, _) = StatementReading::find(ws_id, queued).await?.unwrap();
    assert_eq!(status, ExtractionStatus::Failed);
    let shown = app
        .get(format!("/w/switch-own-model/reconciliations/extractions/{queued}"))
        .acting_as(&owner)
        .await;
    shown.assert_status(200);
    assert_eq!(shown.json()["error"], "no_price");

    let upload = books
        .post(
            "/reconciliations/smart-upload",
            json!({
                "filename": "december.png",
                "content_type": "image/png",
                "data_base64": general_purpose::STANDARD.encode(png(604)),
                "commit": false,
            }),
        )
        .await;
    assert_eq!(upload["extraction_id"], Value::Null);
    assert_eq!(upload["extraction_error"], "no_price");
    queue.assert_pushed_times::<ExtractStatementJob>(1);
    http.assert_nothing_sent();

    let settings = books.settings().await;
    let switches = settings["switches"].as_array().unwrap();
    let statements = switches.iter().find(|item| item["name"] == "statements").unwrap();
    assert_eq!(
        statements["models"],
        json!({ "first": [], "fallbacks": [], "no_price": true })
    );
    Ok(())
}

#[laravel::test]
async fn each_switch_names_the_models_that_its_data_goes_to_now(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-models").await?;
    let books = Books::open(&app, &owner, "switch-models").await;
    let models = |settings: &Value, switch: &str, key: &str| -> Value {
        let switches = settings["switches"].as_array().unwrap();
        switches.iter().find(|item| item["name"] == switch).unwrap()[key].clone()
    };
    let none = json!({ "first": [], "fallbacks": [], "no_price": false });
    let empty = books.settings().await;
    for switch in AiSwitch::ALL {
        assert_eq!(models(&empty, switch.as_str(), "models"), none);
    }
    assert_eq!(models(&empty, "chat", "picture_models"), none);

    books.add_models().await?;
    let settings = books.settings().await;
    let text = json!({ "first": [TEXT_MODEL], "fallbacks": [FALLBACK_MODEL], "no_price": false });
    let vision = json!({ "first": [VISION_MODEL], "fallbacks": [], "no_price": false });
    assert_eq!(models(&settings, "chat", "models"), text);
    assert_eq!(models(&settings, "chat", "picture_models"), vision);
    assert_eq!(models(&settings, "statements", "models"), vision);
    assert_eq!(
        models(&settings, "bank_categories", "models"),
        json!({ "first": [DECISION_MODEL], "fallbacks": [TEXT_MODEL, FALLBACK_MODEL], "no_price": false })
    );
    assert_eq!(models(&settings, "rule_notes", "models"), text);

    let second = &settings["defaults"]["text"][1];
    books
        .put("/tasks/assistant_plan", json!({ "model_ids": [second] }))
        .await;
    let routed = books.put("/tasks/rule_scan", json!({ "model_ids": [second] })).await;
    assert_eq!(
        models(&routed, "chat", "models"),
        json!({ "first": [FALLBACK_MODEL, TEXT_MODEL], "fallbacks": [], "no_price": false })
    );
    assert_eq!(
        models(&routed, "rule_notes", "models"),
        json!({ "first": [FALLBACK_MODEL], "fallbacks": [], "no_price": false })
    );
    Ok(())
}

#[laravel::test]
async fn a_switch_says_when_its_model_has_no_price(app: Application) -> laravel::Result<()> {
    let owner = make_user("switch-price").await?;
    let books = Books::open(&app, &owner, "switch-price").await;
    books.add_models().await?;
    let ws_id = books.ws_id;
    with_admin_context(async move || {
        db::query!(
            "UPDATE ai_models SET output_price_per_mtok = NULL WHERE workspace_id = {ws_id} AND model_id <> 'writer'"
        )
        .update()
        .await
    })
    .await?;
    let settings = books.settings().await;
    let switches = settings["switches"].as_array().unwrap();
    let models = |switch: &str, key: &str| &switches.iter().find(|item| item["name"] == switch).unwrap()[key];
    let no_price = json!({ "first": [], "fallbacks": [], "no_price": true });
    assert_eq!(*models("statements", "models"), no_price);
    assert_eq!(*models("chat", "picture_models"), no_price);
    let writer = json!({ "first": [TEXT_MODEL], "fallbacks": [], "no_price": false });
    assert_eq!(*models("chat", "models"), writer);
    assert_eq!(*models("bank_categories", "models"), writer);
    Ok(())
}
