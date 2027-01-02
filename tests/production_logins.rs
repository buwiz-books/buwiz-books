//! One business of the demo books under the README's production database logins: each main page shows the same as it does
//! to a superuser, who sees every row, and the main changes, queue jobs and scheduled tasks do their work.

use std::io::Cursor;

use app::assistant::threads::sweep_expired_threads_task;
use app::ingestion::IngestionActor;
use app::ingestion::uploads::{purge_refused_uploads, purge_unconfirmed_statements};
use app::jobs::{
    queue_waiting_deliveries_task, recover_completed_extraction_bridges, recover_stale_assistant_runs_task,
    sweep_stale_apply_proposals,
};
use app::knock::ask_for_the_day;
use app::knock::send::send_messages;
use app::mail::WorkspaceInvitationMailable;
use app::models::{EmailOtpCode, User, WorkspaceRole};
use app::proposals::{
    NewProposalInput, ProposalActionFamily, ProposalEffectInput, ProposalService, SubmitProposalInput,
};
use app::seeders::seed_demo_workspaces;
use app::statement_reading::StatementReading;
use app::tenancy::with_workspace_context;
use app::webhooks::WebhookService;
use base64::{Engine as _, engine::general_purpose};
use image::{ImageFormat, RgbImage};
use laravel::db;
use laravel::http::client;
use laravel::mail;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::Value;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::raw_postgres::{PgConnection, query_scalar};

const BOOKS: &str = "/w/manila-trading";

struct Books<'a> {
    app: &'a Application,
    owner: User,
    owner_id: i64,
    ws_id: Uuid,
    /// Sees every row, whatever the app's logins see.
    superuser: PgConnection,
}

impl Books<'_> {
    async fn get(&self, path: &str) -> Value {
        let shown = self.app.get(format!("{BOOKS}/{path}")).acting_as(&self.owner).await;
        assert_eq!(shown.status(), 200, "{path}: {}", shown.text());
        shown.json()
    }

    async fn post(&self, path: &str, body: Value) -> Value {
        let saved = self
            .app
            .post(format!("{BOOKS}/{path}"))
            .acting_as(&self.owner)
            .json(body)
            .await;
        assert!(
            saved.status().is_success(),
            "{path}: {} {}",
            saved.status(),
            saved.text()
        );
        saved.json()
    }

    async fn put(&self, path: &str, body: Value) {
        let saved = self
            .app
            .put(format!("{BOOKS}/{path}"))
            .acting_as(&self.owner)
            .json(body)
            .await;
        assert_eq!(saved.status(), 200, "{path}: {}", saved.text());
    }

    async fn account(&self, number: &str) -> String {
        let accounts = self.get("accounts").await;
        let account = accounts["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .find(|account| account["account_number"] == number);
        id(&account.expect("the account")["id"])
    }

    async fn count(&mut self, rows: &str) -> laravel::Result<i64> {
        Ok(query_scalar(format!("SELECT COUNT(*) FROM {rows}"))
            .fetch_one(&mut self.superuser)
            .await?)
    }

    /// Changes rows without the triggers that keep a normal change from doing so.
    async fn force(&mut self, sql: &str) -> laravel::Result<()> {
        self.superuser
            .batch(&format!(
                "SET session_replication_role = replica; {sql}; SET session_replication_role = DEFAULT"
            ))
            .await?;
        Ok(())
    }
}

fn id(value: &Value) -> String {
    value.as_str().expect("an ID").to_string()
}

fn entry(debit: &str, credit: &str, date: &str, amount: &str, post: bool) -> Value {
    json!({
        "entry_date": date,
        "transaction_type": "journal",
        "description": "Login check",
        "currency_code": "PHP",
        "post": post,
        "lines": [
            { "account_id": debit, "debit": amount, "credit": "0" },
            { "account_id": credit, "debit": "0", "credit": amount },
        ],
    })
}

async fn change_the_ledger(books: &mut Books<'_>) -> laravel::Result<()> {
    let (bank, sales, rent) = (
        books.account("10200").await,
        books.account("40100").await,
        books.account("60200").await,
    );
    let draft = books
        .post("transactions", entry(&bank, &sales, "2026-12-03", "120.00", false))
        .await;
    let draft = id(&draft["transaction"]["header"]["id"]);
    books.post(&format!("transactions/{draft}/post"), json!({})).await;
    books
        .post(
            &format!("transactions/{draft}/void"),
            json!({ "reason": "Entered twice" }),
        )
        .await;
    assert_eq!(
        books
            .count(&format!("journal_headers WHERE id = '{draft}' AND status = 'void'"))
            .await?,
        1
    );

    let imported = books
        .post(
            "transactions/import/bank/commit",
            json!({
                "bank_account_id": bank,
                "default_category_id": rent,
                "date_format": "YYYY-MM-DD",
                "positive_is_inflow": true,
                "post": true,
                "rows": [{ "row": 2, "date": "2026-12-04", "amount": "-75.00", "description": "Parking" }],
            }),
        )
        .await;
    assert_eq!(imported["created"], 1, "{imported}");

    let account = books
        .post(
            "accounts",
            json!({ "account_number": "10290", "name": "Second Bank", "account_type": "asset",
                    "subtype": "checking", "currency_code": "PHP" }),
        )
        .await;
    let second = id(&account["account"]["id"]);
    let linked = books
        .post(
            "financial-accounts",
            json!({ "account_id": second, "name": "Second Bank", "account_kind": "bank" }),
        )
        .await;
    let deposit = books
        .post("transactions", entry(&second, &sales, "2026-12-05", "500.00", true))
        .await;
    let started = books
        .post(
            "reconciliations",
            json!({
                "financial_account_id": linked["financial_account"]["id"],
                "statement_start_date": "2026-12-01",
                "statement_end_date": "2026-12-31",
                "statement_ending_balance": "500.00",
            }),
        )
        .await;
    let reconciliation = format!("reconciliations/{}", id(&started["reconciliation"]["id"]));
    books
        .post(
            &format!("{reconciliation}/statement-lines"),
            json!({ "lines": [{ "transaction_date": "2026-12-05", "description": "Deposit", "amount": "500.00" }] }),
        )
        .await;
    let line = query_scalar::<Uuid>("SELECT id FROM statement_lines ORDER BY created_at DESC LIMIT 1")
        .fetch_one(&mut books.superuser)
        .await?;
    books
        .post(
            &format!("{reconciliation}/statement-lines/{line}/match"),
            json!({ "journal_line_ids": [deposit["transaction"]["lines"][0]["id"]] }),
        )
        .await;
    books.post(&format!("{reconciliation}/finalize"), json!({})).await;

    books
        .post(
            "periods/reopen",
            json!({ "reason": "Late bill", "new_closed_through": "2026-09-30" }),
        )
        .await;
    books
        .post("periods/close", json!({ "closed_through": "2026-10-31" }))
        .await;
    Ok(())
}

/// Invites a person who then joins, sets up AI, and makes an API token that reads the tax figures.
async fn change_the_settings(books: &mut Books<'_>) -> laravel::Result<()> {
    let mail = mail::fake();
    let person = User::factory().create().await?;
    books
        .post("invitations", json!({ "email": person.email, "role": "accountant" }))
        .await;
    let sent = mail.sent::<WorkspaceInvitationMailable>();
    let token = &sent.last().expect("an invitation").mailable().token;
    books
        .app
        .post(format!("/invitations/{token}/accept"))
        .acting_as(&person)
        .await
        .assert_ok();
    let shown = books.app.get(format!("{BOOKS}/transactions")).acting_as(&person).await;
    assert_eq!(shown.status(), 200, "the new member opens the books");

    let connection = books
        .post(
            "ai/connections",
            json!({ "kind": "openai", "label": "OpenAI", "api_key": "sk-test-0123456789abcdefWXYZ" }),
        )
        .await;
    let model = books
        .post(
            "ai/models",
            json!({
                "connection_id": connection["connection_id"],
                "model_id": "gpt-4.1-mini",
                "capabilities": ["text", "vision"],
                "input_price_per_mtok": "0.40",
                "output_price_per_mtok": "1.60",
            }),
        )
        .await;
    books
        .put("ai/defaults/vision", json!({ "model_ids": [model["model_id"]] }))
        .await;
    books.put("ai/switches/chat", json!({ "on": false })).await;
    books.put("ai/switches/chat", json!({ "on": true })).await;

    let created = books.post("api-tokens", json!({ "name": "Forms" })).await;
    let figures = books
        .app
        .get("/api/v1/workspaces/manila-trading/tax-summary?from=2026-10-01&to=2026-12-31")
        .token(created["plaintext_token"].as_str().expect("a token"))
        .await;
    // The token is good: only the TIN is missing in the demo business.
    assert_eq!(figures.status(), 422, "{}", figures.text());
    assert!(figures.text().contains("Add the TIN of the business"));
    Ok(())
}

/// Approves a category for more rows than one request may change, which a queue job then does.
async fn approve_a_large_proposal(books: &Books<'_>) -> laravel::Result<Uuid> {
    let rows: String = (1..=101)
        .map(|n| format!("2026-12-02,FUEL {n},-{n}.20,REF-{n},Hilltop,PHP,line-{n}\n"))
        .collect();
    let upload = books
        .post(
            "ingestion/uploads",
            json!({
                "ingestion_idempotency_key": "logins-upload",
                "filename": "fuel.csv",
                "csv_content": format!("date,description,amount,reference,payee,currency,external_line_id\n{rows}"),
                "date_format": "YYYY-MM-DD",
            }),
        )
        .await;
    let envelope: Uuid = id(&upload["upload"]["envelope_id"]).parse().expect("an ID");
    let category: Uuid = books.account("60200").await.parse().expect("an ID");
    let (ws_id, owner_id) = (books.ws_id, books.owner_id);
    let submitted = with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
        let items: Vec<Uuid> =
            db::query!("SELECT id FROM ingestion_items WHERE workspace_id = {ws_id} AND envelope_id = {envelope}")
                .select_as()
                .await?;
        assert_eq!(items.len(), 101);
        let effects = items
            .into_iter()
            .map(|ingestion_item_id| ProposalEffectInput {
                ingestion_item_id,
                action_family: ProposalActionFamily::AssignCategory,
                target_account_id: Some(category),
                target_party_id: None,
                tags: Vec::new(),
                review_route: None,
            })
            .collect();
        let draft = NewProposalInput {
            workspace_id: ws_id,
            proposal_type: "staged_row_effects".into(),
            idempotency_key: "logins-create".into(),
            effects,
            agent_provenance: None,
            rule_version_id: None,
            simulation_id: None,
        };
        let created = ProposalService::create_draft(draft, IngestionActor::user(owner_id, str::uuid())).await?;
        let submit = SubmitProposalInput {
            workspace_id: ws_id,
            proposal_id: created.proposal_id,
            expected_payload_sha256: created.payload_sha256,
            expected_base_state_sha256: created.base_state_sha256,
            idempotency_key: "logins-submit".into(),
        };
        ProposalService::submit(submit, IngestionActor::user(owner_id, str::uuid())).await
    })
    .await?;

    let path = format!("proposals/{}", submitted.proposal_id);
    let detail = books.get(&path).await;
    let selected: Vec<&Value> = detail["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| &item["proposal_item_id"])
        .collect();
    let approved = books
        .post(
            &format!("{path}/approve"),
            json!({
                "payload_version_id": submitted.payload_version_id,
                "payload_sha256": submitted.payload_sha256,
                "base_state_sha256": submitted.base_state_sha256,
                "nonce": submitted.nonce,
                "selected_proposal_item_ids": selected,
                "idempotency_key": "logins-approve",
            }),
        )
        .await;
    assert_eq!(approved["outcome"]["status"], "applying", "{approved}");
    Ok(submitted.proposal_id)
}

fn statement_page() -> Value {
    json!({
        "document_type": "bank_statement",
        "is_statement": true,
        "statement_score": 0.97,
        "institution_name": "Bank of the Philippine Islands",
        "account_name": "BPI Corporate Checking",
        "account_mask_last4": "4821",
        "currency_code": "PHP",
        "period_start": "2026-12-01",
        "period_end": "2026-12-31",
        "opening_balance": "100,000.00",
        "closing_balance": "105,000.00",
        "total_credits": "5,000.00",
        "total_debits": "0.00",
        "lines": [{
            "transaction_date": "2026-12-03",
            "description": "Client deposit",
            "reference": null,
            "amount": "5000.00",
            "running_balance": "105000.00",
            "confidence": 0.95,
            "bbox": [300, 40, 330, 960],
        }],
    })
}

async fn read_a_statement(books: &Books<'_>) -> String {
    let mut picture = Vec::new();
    RgbImage::new(800, 1000)
        .write_to(&mut Cursor::new(&mut picture), ImageFormat::Png)
        .expect("a picture");
    let upload = books
        .post(
            "reconciliations/smart-upload",
            json!({
                "filename": "statement.png",
                "content_type": "image/png",
                "data_base64": general_purpose::STANDARD.encode(picture),
                "commit": false,
            }),
        )
        .await;
    id(&upload["extraction_id"])
}

async fn run_the_queues(books: &mut Books<'_>) -> laravel::Result<()> {
    books
        .app
        .command("queue:work --queue webhooks,proposals,default,ingestion,ai --stop-when-empty")
        .await
        .assert_successful();
    for left in ["jobs", "failed_jobs"] {
        assert_eq!(books.count(left).await?, 0, "{left}");
    }
    Ok(())
}

async fn finish_the_jobs(books: &mut Books<'_>) -> laravel::Result<()> {
    let proposal = approve_a_large_proposal(books).await?;
    let read = read_a_statement(books).await;
    books
        .post(
            "assistant/runs",
            json!({ "kind": "month_end_check", "year": 2026, "month": 12 }),
        )
        .await;
    WebhookService::accept_inbound("shop", "sale-1", "sale.created", Some(books.ws_id), json!({})).await?;

    // The worker of the approved proposal and of the assistant stopped halfway...
    books
        .force(
            "UPDATE proposals SET apply_lease_expires_at = now() - interval '1 second' WHERE status = 'applying';
             UPDATE assistant_runs SET updated_at = now() - interval '1 hour'",
        )
        .await?;
    assert_eq!(sweep_stale_apply_proposals().await?, 1);
    recover_stale_assistant_runs_task().await?;
    assert_eq!(
        books
            .count("jobs WHERE payload::text LIKE '%ExecuteAssistantRunJob%'")
            .await?,
        2
    );

    run_the_queues(books).await?;
    for (rows, expected) in [
        (format!("proposals WHERE id = '{proposal}' AND status = 'applied'"), 1),
        (
            format!("statement_extractions WHERE id = '{read}' AND status = 'completed'"),
            1,
        ),
        (format!("ingestion_envelopes WHERE source_extraction_id = '{read}'"), 1),
        ("assistant_runs WHERE status = 'completed'".into(), 1),
        ("inbound_webhook_events WHERE status = 'processed'".into(), 1),
        ("activity_logs WHERE action = 'webhook.inbound_processed'".into(), 1),
        ("webhook_deliveries WHERE status <> 'delivered'".into(), 0),
    ] {
        assert_eq!(books.count(&rows).await?, expected, "{rows}");
    }
    for event in [
        "journal.posted",
        "journal.voided",
        "reconciliation.finalized",
        "period.closed",
        "period.reopened",
        "account.updated",
        "member.updated",
    ] {
        let sent = books
            .count(&format!("webhook_deliveries WHERE event_name = '{event}'"))
            .await?;
        assert!(sent > 0, "{event}");
    }
    Ok(())
}

/// The path of a page, and a text that it shows only when it has its rows.
const PAGES: &[(&str, &str)] = &[
    ("", "Manila Trading"),
    ("settings", "demo@books.local|203.0.113.10|Forms|60200"),
    ("members", "demo@books.local"),
    ("ai", "gpt-4.1-mini"),
    ("webhooks", "203.0.113.10"),
    ("api-tokens", "Forms"),
    ("transactions", "Second Bank"),
    ("transactions/create", "Second Bank"),
    (
        "transactions/export.csv?date_from=2026-10-01&date_to=2026-12-31",
        "Parking",
    ),
    ("accounts", "Second Bank"),
    ("category-mappings", "account_id"),
    ("reference", "Ayala"),
    ("parties", "Ayala"),
    ("dimensions", "Manila HQ"),
    ("exchange-rates", "rate"),
    ("financial-accounts", "Second Bank"),
    ("reconciliations", "Second Bank"),
    ("financials", "Second Bank"),
    ("reports/trial-balance?from=2026-10-01&to=2026-12-31", "Second Bank"),
    ("reports/profit-and-loss?from=2026-10-01&to=2026-12-31", "60200"),
    ("reports/balance-sheet?as_of=2026-12-31&to=2026-12-31", "Second Bank"),
    ("reports/general-ledger?from=2026-10-01&to=2026-12-31", "Parking"),
    ("reports/cash-flow?from=2026-10-01&to=2026-12-31", "ending_cash"),
    ("reports/tax-summary?from=2026-10-01&to=2026-12-31", "VAT"),
    ("review", "can_approve"),
    ("review/transactions", "can_upload"),
    ("proposals", "staged_row_effects"),
    ("ingestion/envelopes", "fuel.csv"),
    ("ingestion/items", "FUEL"),
    ("assistant/runs", "month_end_check"),
    ("assistant/threads", "thread"),
    ("rules", "rules"),
];

/// Where two answers differ first, or `None` when they are the same.
fn first_difference(path: &str, one: &Value, other: &Value) -> Option<String> {
    match (one, other) {
        (Value::Object(a), Value::Object(b)) if a.keys().eq(b.keys()) => a
            .iter()
            .find_map(|(key, value)| first_difference(&format!("{path}.{key}"), value, &b[key])),
        // IDs without an order of their own.
        (Value::Array(a), Value::Array(b)) if a.iter().chain(b).all(Value::is_string) => {
            let sorted = |ids: &[Value]| {
                let mut ids: Vec<String> = ids.iter().map(Value::to_string).collect();
                ids.sort();
                ids
            };
            (sorted(a) != sorted(b)).then(|| format!("{path}: {one:.200} is not {other:.200}"))
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .find_map(|(n, (a, b))| first_difference(&format!("{path}[{n}]"), a, b)),
        _ if one == other => None,
        _ => Some(format!("{path}: {one:.200} is not {other:.200}")),
    }
}

/// What is wrong with the pages, compared with those of an app that connects as a superuser.
async fn page_failures(books: &Books<'_>, superuser_app: &Application) -> Vec<String> {
    let open = async |app: &Application, path: &str| {
        let page = app
            .get(format!("{BOOKS}/{path}"))
            .acting_as(&books.owner)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .await;
        let body = serde_json::from_str(&page.text()).unwrap_or_else(|_| Value::String(page.text()));
        (page.status().as_u16(), body)
    };
    let mut failures = Vec::new();
    for (path, texts) in PAGES {
        let (status, page) = open(books.app, path).await;
        let (_, expected) = superuser_app.scope(async || open(superuser_app, path).await).await;
        let text = page.to_string();
        if status != 200 {
            failures.push(format!("{path}: {status} {text:.300}"));
        } else if let Some(difference) = first_difference("", &page, &expected) {
            failures.push(format!("{path}: {difference}"));
        } else if let Some(missing) = texts.split('|').find(|part| !text.contains(part)) {
            failures.push(format!("{path} does not show {missing}: {text:.300}"));
        }
    }
    failures
}

async fn run_the_scheduled_tasks(books: &mut Books<'_>) -> laravel::Result<()> {
    let ws_id = books.ws_id;
    let refused = books
        .app
        .post(format!("{BOOKS}/ingestion/uploads"))
        .acting_as(&books.owner)
        .json(json!({
            "ingestion_idempotency_key": "logins-refused",
            "filename": "broken.csv",
            "csv_content": "date,description,amount\nnot a date,Broken,lots\n",
            "date_format": "YYYY-MM-DD",
        }))
        .await;
    let refused_file = "ingestion_artifacts a JOIN ingestion_envelopes e ON e.id = a.envelope_id
                        WHERE e.ingestion_state = 'quarantined' AND a.data IS NOT NULL";
    assert_eq!(refused.json()["upload"]["ingestion_state"], "quarantined");
    assert!(books.count(refused_file).await? > 0);
    books
        .force(&format!(
            "INSERT INTO email_otp_codes (id, email, code_hash, expires_at)
                 VALUES (gen_random_uuid(), 'old@books.test', 'hash', now() - interval '3 days');
             UPDATE assistant_threads SET expires_at = now() - interval '1 day';
             UPDATE statement_extractions SET expires_at = now() - interval '1 day';
             UPDATE webhook_deliveries SET status = 'pending', queue_again_at = now() - interval '1 minute'
                 WHERE id = (SELECT id FROM webhook_deliveries LIMIT 1);
             INSERT INTO statement_extractions
                 (id, workspace_id, file_sha256, filename, content_type, file_data, page_count, status, result)
                 VALUES (gen_random_uuid(), '{ws_id}', repeat('a', 64), 'waiting.pdf', 'application/pdf',
                         'content', 1, 'completed', '{{}}')"
        ))
        .await?;

    let pages = "statement_extraction_pages";
    assert!(books.count(pages).await? > 0);
    StatementReading::purge_expired().await?;
    assert_eq!(books.count(pages).await?, 0);

    let codes = "email_otp_codes WHERE email = 'old@books.test'";
    EmailOtpCode::purge_expired().await?;
    assert_eq!(books.count(codes).await?, 0);

    assert!(books.count("assistant_threads").await? > 0);
    sweep_expired_threads_task().await?;
    assert_eq!(books.count("assistant_threads").await?, 0);

    ask_for_the_day().await?;
    send_messages().await?;
    queue_waiting_deliveries_task().await?;
    assert_eq!(books.count("jobs WHERE queue = 'webhooks'").await?, 1);
    assert_eq!(recover_completed_extraction_bridges().await?, 1);
    assert_eq!(books.count("jobs WHERE queue = 'ingestion'").await?, 1);

    let unread = "statement_extractions WHERE file_data IS NOT NULL";
    assert!(books.count(unread).await? > 0);
    books.app.travel(40.days());
    purge_refused_uploads().await?;
    assert_eq!(books.count(refused_file).await?, 0);
    purge_unconfirmed_statements().await?;
    assert_eq!(books.count(unread).await?, 0);
    books.app.travel_back();
    Ok(())
}

async fn use_the_books(app: &Application, superuser_app: &Application, superuser_url: &str) -> laravel::Result<()> {
    superuser_app.scope(async || seed_demo_workspaces().await).await?;
    let mut superuser = PgConnection::connect(superuser_url).await?;
    let ws_id = query_scalar("SELECT id FROM workspaces WHERE slug = 'manila-trading'")
        .fetch_one(&mut superuser)
        .await?;
    app.scope(async || {
        let owner_id: i64 = query_scalar("SELECT id FROM users WHERE email = 'demo@books.local'")
            .fetch_one(&mut superuser)
            .await?;
        let mut books = Books {
            app,
            owner: User::find_or_fail(owner_id as u64).await?,
            owner_id,
            ws_id,
            superuser,
        };
        let reply = json!({
            "choices": [{ "message": { "role": "assistant", "content": statement_page().to_string() } }],
            "usage": { "prompt_tokens": 1200, "completion_tokens": 300 },
        });
        let _http = client::fake()
            .with("api.openai.com/v1/chat/completions", reply)
            .with("203.0.113.10/*", 200)
            .prevent_stray_requests();

        books
            .post(
                "webhooks",
                json!({ "url": "https://203.0.113.10/books", "events": ["*"] }),
            )
            .await;
        change_the_ledger(&mut books).await?;
        change_the_settings(&mut books).await?;
        books
            .post("assistant/threads", json!({ "title": "December check" }))
            .await;
        finish_the_jobs(&mut books).await?;
        let failures = page_failures(&books, superuser_app).await;
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        run_the_scheduled_tasks(&mut books).await
    })
    .await
}

#[laravel::test]
async fn the_books_work_with_the_production_logins(_app: Application) -> laravel::Result<()> {
    let (superuser_app, database) = external_database::migrated_app("production_logins").await?;
    let suffix = str::uuid().simple().to_string();
    let superuser_url = external_database::database_url(&database)?;
    let (login_url, admin_url) = external_database::create_documented_logins(&suffix, &superuser_url).await?;
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", login_url.as_str()),
            ("ADMIN_DATABASE_URL", &admin_url),
            ("BOOKS_QUICKBOOKS_MIGRATION", "true"),
            ("CACHE_STORE", "database"),
            ("QUEUE_CONNECTION", "database"),
            ("SESSION_DRIVER", "database"),
        ])
        .create();
    let outcome = use_the_books(&app, &superuser_app, &superuser_url).await;

    external_database::drop_database(database).await?;
    external_database::drop_documented_logins(&suffix).await?;
    outcome
}
