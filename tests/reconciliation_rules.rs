use app::accounting::{
    AccountService, CreateFinancialAccountInput, CreateJournalInput, CreateReconciliationInput,
    FinancialAccountService, JournalLineInput, JournalService, ReconciliationService, StatementLineInput,
    TransactionKind, UpdateFinancialAccountInput,
};
use app::events::ReconciliationUpdated;
use app::ingestion::{
    EnvelopeIngestionState, IngestionActor, IngestionService, IngestionTargetKind, ItemDirection, NewEnvelope, NewItem,
    SourceChannel,
};
use app::models::{User, WorkspaceRole};
use app::statement_reading::extraction::{ExtractionStatus, PageInput, PageReading, assemble};
use app::tenancy::{with_admin_context, with_workspace_context};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use laravel::broadcast;
use laravel::db::{self, DatabaseError};
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::{MakesHttpRequests, TestResponse};
use laravel::time::civil::Date;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use tokio::sync::oneshot;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::finish_once_waited_for;
use external_database::raw_postgres::{PgConnection, query_scalar};

fn d(s: &str) -> Decimal {
    s.parse().expect("valid decimal")
}

fn dt(s: &str) -> Date {
    s.parse().expect("valid ISO date")
}

async fn create_user(email: &str) -> User {
    let password = Password::from("ReconRules!2026");
    create!(User {
        name: "Recon Rules",
        email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
    .expect("create user")
}

/// A PHP workspace with one bank account on ledger account 10200.
struct Books<'a> {
    app: &'a Application,
    owner: User,
    slug: String,
    ws_id: Uuid,
    bank_account_id: Uuid,
    offset_account_id: Uuid,
    fa_id: Uuid,
}

impl<'a> Books<'a> {
    async fn open(app: &'a Application, slug: &str) -> laravel::Result<Self> {
        let owner = create_user(&format!("{slug}@example.com")).await;
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": slug,
                "slug": slug,
                "functional_currency": "PHP",
                "timezone": "Asia/Manila",
            }))
            .await;
        created.assert_status(201);
        let ws_id: Uuid = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
        let owner_id = owner.id as i64;

        let (bank_account_id, offset_account_id, fa_id) =
            with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
                let bank_account_id = account_id(ws_id, "10200").await?;
                let offset_account_id = account_id(ws_id, "40100").await?;
                let fa = FinancialAccountService::create(
                    ws_id,
                    CreateFinancialAccountInput {
                        account_id: bank_account_id,
                        name: "Operating account".into(),
                        institution_name: None,
                        account_mask: None,
                        account_kind: "bank".into(),
                        currency_code: Some("PHP".into()),
                    },
                )
                .await?;
                Ok((bank_account_id, offset_account_id, fa.id))
            })
            .await?;

        Ok(Self {
            app,
            owner,
            slug: slug.into(),
            ws_id,
            bank_account_id,
            offset_account_id,
            fa_id,
        })
    }

    async fn run<T, Fut>(&self, f: impl FnOnce(Uuid, i64) -> Fut) -> laravel::Result<T>
    where
        Fut: Future<Output = laravel::Result<T>>,
    {
        let (ws_id, owner_id) = (self.ws_id, self.owner.id as i64);
        with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
            f(ws_id, owner_id).await
        })
        .await
    }

    /// Posts money into the bank account (or out of it, when `amount` is negative).
    async fn post_entry(&self, date: &str, amount: &str) -> laravel::Result<Entry> {
        self.post_entry_in("PHP", "PHP", None, date, amount).await
    }

    async fn post_entry_in(
        &self,
        books_currency: &'static str,
        currency: &str,
        rate: Option<&str>,
        date: &str,
        amount: &str,
    ) -> laravel::Result<Entry> {
        let (bank, offset, date, amount) = (self.bank_account_id, self.offset_account_id, dt(date), d(amount));
        let (currency, rate) = (currency.to_string(), rate.map(d));
        self.run(async move |ws_id, owner_id| {
            let zero = Decimal::from(0);
            let (debit, credit) = if amount > zero {
                (amount, zero)
            } else {
                (zero, amount.abs())
            };
            let line = |account_id, debit, credit| JournalLineInput {
                account_id,
                description: None,
                debit,
                credit,
                party_id: None,
                tax_code_id: None,
                dimension_id: None,
            };
            let posted = JournalService::create_journal(
                ws_id,
                books_currency,
                owner_id,
                CreateJournalInput {
                    entry_date: date,
                    transaction_type: TransactionKind::Journal,
                    description: "Bank movement".into(),
                    reference: None,
                    currency_code: currency,
                    exchange_rate: rate,
                    party_id: None,
                    idempotency_key: None,
                    lines: vec![line(bank, debit.clone(), credit.clone()), line(offset, credit, debit)],
                },
                true,
            )
            .await?;
            Ok(Entry {
                id: posted.header.id,
                bank_line_id: posted.lines[0].id,
            })
        })
        .await
    }

    async fn start(&self, start: &str, end: &str, opening: &str, ending: &str) -> laravel::Result<Uuid> {
        let input = CreateReconciliationInput {
            financial_account_id: self.fa_id,
            statement_start_date: dt(start),
            statement_end_date: dt(end),
            beginning_balance: Some(d(opening)),
            statement_ending_balance: d(ending),
        };
        self.run(async move |ws_id, _| Ok(ReconciliationService::create(ws_id, input).await?.id))
            .await
    }

    async fn add_lines(&self, reconciliation_id: Uuid, lines: &[(&str, &str)]) -> laravel::Result<Vec<Uuid>> {
        let lines = lines
            .iter()
            .map(|(date, amount)| StatementLineInput {
                transaction_date: dt(date),
                description: format!("Bank line {amount}"),
                reference: None,
                amount: d(amount),
                external_id: None,
                bbox: None,
                page: None,
            })
            .collect();
        self.run(async move |ws_id, _| {
            let added = ReconciliationService::add_statement_lines(ws_id, reconciliation_id, lines).await?;
            Ok(added.into_iter().map(|line| line.id).collect())
        })
        .await
    }

    fn url(&self, path: &str) -> String {
        format!("/w/{}/{path}", self.slug)
    }

    async fn get(&self, path: &str) -> TestResponse {
        self.app.get(self.url(path)).acting_as(&self.owner).await
    }

    async fn post(&self, path: &str, body: Value) -> TestResponse {
        self.app.post(self.url(path)).acting_as(&self.owner).json(body).await
    }

    async fn put(&self, path: &str, body: Value) -> TestResponse {
        self.app.put(self.url(path)).acting_as(&self.owner).json(body).await
    }

    async fn match_line(&self, reconciliation_id: Uuid, line_id: Uuid, entry: &Entry) -> TestResponse {
        self.post(
            &format!("reconciliations/{reconciliation_id}/statement-lines/{line_id}/match"),
            json!({ "journal_line_ids": [entry.bank_line_id] }),
        )
        .await
    }

    async fn unmatch_line(&self, reconciliation_id: Uuid, line_id: Uuid) -> TestResponse {
        self.app
            .delete(self.url(&format!(
                "reconciliations/{reconciliation_id}/statement-lines/{line_id}/match"
            )))
            .acting_as(&self.owner)
            .await
    }

    /// Moves the entries to another category (or to another bank, when `viewing` is their category).
    async fn change_account(&self, entries: &[&Entry], to: &str, viewing: Option<Uuid>) -> laravel::Result<Value> {
        let to = to.to_string();
        let account = self.run(async move |ws_id, _| account_id(ws_id, &to).await).await?;
        let ids: Vec<Uuid> = entries.iter().map(|entry| entry.id).collect();
        let changed = self
            .app
            .patch(self.url("transactions/batch"))
            .acting_as(&self.owner)
            .json(json!({ "ids": ids, "updates": { "account_id": account }, "line_account_id": viewing }))
            .await;
        assert_eq!(changed.status(), 200, "body: {}", changed.text());
        Ok(changed.json())
    }

    /// Amends a deposit into the bank account through the page of the entry.
    async fn amend(&self, entry: &Entry, date: &str, replacement: Option<Value>) -> TestResponse {
        self.post(
            &format!("transactions/{}/amend", entry.id),
            json!({ "amendment_date": date, "reason": "Corrected", "replacement": replacement }),
        )
        .await
    }

    fn deposit(&self, date: &str, currency: &str, rate: Option<&str>, amount: &str) -> Value {
        json!({
            "entry_date": date,
            "transaction_type": "journal",
            "description": "Corrected deposit",
            "currency_code": currency,
            "exchange_rate": rate,
            "lines": [
                { "account_id": self.bank_account_id, "debit": amount, "credit": "0" },
                { "account_id": self.offset_account_id, "debit": "0", "credit": amount },
            ],
        })
    }

    async fn reversal_and_replacement(&self, original: &Entry) -> laravel::Result<(Entry, Entry)> {
        let (original, bank) = (original.id, self.bank_account_id);
        self.run(async move |_, _| {
            #[derive(db::FromRow)]
            struct Row {
                id: Uuid,
                bank_line_id: Uuid,
            }
            let rows: Vec<Row> = db::query!(
                "SELECT h.id, l.id AS bank_line_id
                 FROM journal_headers h
                 JOIN journal_lines l ON l.journal_header_id = h.id AND l.account_id = {bank}
                 WHERE h.reverses_journal_id = {original} OR h.replaces_journal_id = {original}
                 ORDER BY h.reverses_journal_id NULLS LAST"
            )
            .select_as()
            .await?;
            let entries: Vec<Entry> = rows
                .into_iter()
                .map(|row| Entry {
                    id: row.id,
                    bank_line_id: row.bank_line_id,
                })
                .collect();
            let [reversal, replacement] = <[Entry; 2]>::try_from(entries)
                .ok()
                .expect("a reversal and a replacement");
            Ok((reversal, replacement))
        })
        .await
    }

    /// Amends the entry so that it has these debits and credits, and gives the lines of the new entry.
    async fn amend_to(&self, entry_id: Uuid, date: &str, lines: &[(Uuid, &str, &str)]) -> (Uuid, Vec<Uuid>) {
        let mut replacement = self.deposit(date, "PHP", None, "0");
        replacement["lines"] = lines
            .iter()
            .map(|(account_id, debit, credit)| json!({ "account_id": account_id, "debit": debit, "credit": credit }))
            .collect();
        let entry = Entry {
            id: entry_id,
            bank_line_id: entry_id,
        };
        let amended = self.amend(&entry, date, Some(replacement)).await;
        assert_eq!(amended.status(), 200, "body: {}", amended.text());
        let new_entry = &amended.json()["amendment"]["replacement"];
        let new_lines = new_entry["lines"].as_array().expect("lines");
        (
            id_of(&new_entry["header"]["id"]),
            new_lines.iter().map(|line| id_of(&line["id"])).collect(),
        )
    }

    async fn cancel(&self, reconciliation_id: Uuid) -> TestResponse {
        self.post(&format!("reconciliations/{reconciliation_id}/cancel"), json!({}))
            .await
    }

    async fn finalize(&self, reconciliation_id: Uuid) -> TestResponse {
        self.post(&format!("reconciliations/{reconciliation_id}/finalize"), json!({}))
            .await
    }

    /// Stores a statement that was already read, ready to be committed.
    async fn store_reading(&self, reading: Value) -> laravel::Result<Uuid> {
        self.store_reading_of_file(reading, &str::uuid().to_string()).await
    }

    async fn store_reading_of_file(&self, reading: Value, content: &str) -> laravel::Result<Uuid> {
        self.store_reading_of_pages(vec![reading], content).await
    }

    async fn store_reading_of_pages(&self, readings: Vec<Value>, content: &str) -> laravel::Result<Uuid> {
        let pages: Vec<PageInput> = (0..)
            .zip(readings)
            .map(|(index, reading)| PageInput {
                index,
                width: 100,
                height: 100,
                reading: Some(serde_json::from_value::<PageReading>(reading).expect("page reading")),
            })
            .collect();
        let result = assemble(&pages, &[], |_, _| None);
        assert_eq!(result.status, ExtractionStatus::Completed);
        let (result, page_count) = (db::Json(result), pages.len() as i32);
        let (ws_id, owner_id) = (self.ws_id, self.owner.id as i64);
        let (id, file) = (str::uuid(), content.as_bytes().to_vec());
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO statement_extractions
                     (id, workspace_id, uploaded_by, file_sha256, filename, content_type, page_count)
                 VALUES ({id}, {ws_id}, {owner_id}, encode(sha256({file}), 'hex'), 'statement.png', 'image/png', {page_count})"
            )
            .insert()
            .await?;
            db::query!("UPDATE statement_extractions SET status = 'completed', result = {result} WHERE id = {id}")
                .update()
                .await?;
            Ok(())
        })
        .await?;
        self.store_file_of_reading(id, content).await?;
        Ok(id)
    }

    /// Stores the file and the pages of a read, as an upload does.
    async fn store_file_of_reading(&self, extraction_id: Uuid, content: &str) -> laravel::Result<()> {
        let file = content.as_bytes().to_vec();
        with_admin_context(async move || {
            db::query!("UPDATE statement_extractions SET file_data = {file} WHERE id = {extraction_id}")
                .update()
                .await?;
            db::query!(
                "INSERT INTO statement_extraction_pages
                     (id, workspace_id, extraction_id, page_index, png, width, height, status)
                 SELECT gen_random_uuid(), workspace_id, id, page_index, {file}, 100, 100, 'completed'
                 FROM statement_extractions, generate_series(0, page_count - 1) page_index
                 WHERE id = {extraction_id}"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await
    }

    async fn commit_reading(&self, extraction_id: Uuid, financial_account_id: Uuid, period: [&str; 2]) -> TestResponse {
        self.post(
            "reconciliations/smart-upload",
            json!({
                "extraction_id": extraction_id,
                "commit": true,
                "auto_match": false,
                "financial_account_id": financial_account_id,
                "statement_start_date": period[0],
                "statement_end_date": period[1],
            }),
        )
        .await
    }

    async fn remove_document(&self, reconciliation_id: Uuid, clear_lines: bool) -> TestResponse {
        self.app
            .delete(self.url(&format!(
                "reconciliations/{reconciliation_id}/statement-document?clear_lines={clear_lines}"
            )))
            .acting_as(&self.owner)
            .await
    }

    async fn add_bank_account(
        &self,
        ledger_account: &str,
        name: &'static str,
        kind: &'static str,
    ) -> laravel::Result<Uuid> {
        let ledger_account = ledger_account.to_string();
        self.run(async move |ws_id, _| {
            let input = CreateFinancialAccountInput {
                account_id: account_id(ws_id, &ledger_account).await?,
                name: name.into(),
                institution_name: None,
                account_mask: None,
                account_kind: kind.into(),
                currency_code: Some("PHP".into()),
            };
            Ok(FinancialAccountService::create(ws_id, input).await?.id)
        })
        .await
    }

    async fn reconciliations(&self) -> Vec<Value> {
        self.get("reconciliations").await.json()["reconciliations"]
            .as_array()
            .expect("reconciliations")
            .clone()
    }

    /// Matches one new entry, so that the reconciliation moves from `opening` to `ending`.
    async fn balanced(&self, [start, end]: [&str; 2], opening: &str, ending: &str) -> laravel::Result<Uuid> {
        let change = (d(ending) - d(opening)).to_string();
        let change = change.as_str();
        let entry = self.post_entry(start, change).await?;
        let rec = self.start(start, end, opening, ending).await?;
        let lines = self.add_lines(rec, &[(start, change)]).await?;
        self.match_line(rec, lines[0], &entry).await.assert_status(200);
        Ok(rec)
    }

    async fn add_member(&self, email: &str, role: WorkspaceRole) -> laravel::Result<User> {
        let user = create_user(email).await;
        let (id, ws_id, user_id, role) = (str::uuid(), self.ws_id, user.id as i64, role.as_str().to_string());
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO workspace_members (id, workspace_id, user_id, role)
                 VALUES ({id}, {ws_id}, {user_id}, {role})"
            )
            .insert()
            .await
        })
        .await?;
        Ok(user)
    }

    async fn upload_statement(&self, [start, end]: [&str; 2], ending: &str) -> TestResponse {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg">
            <text>Bank statement of account</text>
            <text>ENDING BALANCE: PHP 1,500.00</text>
        </svg>"#;
        self.post(
            "reconciliations/smart-upload",
            json!({
                "filename": "statement.svg",
                "content_type": "image/svg+xml",
                "data_base64": STANDARD.encode(svg),
                "commit": true,
                "financial_account_id": self.fa_id,
                "statement_start_date": start,
                "statement_end_date": end,
                "statement_ending_balance": ending,
            }),
        )
        .await
    }

    async fn logged_actions(&self, reconciliation_id: Uuid) -> laravel::Result<BTreeMap<String, (i64, Value)>> {
        #[derive(db::FromRow)]
        struct LogRow {
            action: String,
            actor_user_id: i64,
            metadata: Value,
        }
        let rows: Vec<LogRow> = self
            .run(async move |ws_id, _| {
                db::query!(
                    "SELECT action, actor_user_id, metadata FROM activity_logs
                     WHERE workspace_id = {ws_id} AND entity_id = {reconciliation_id}"
                )
                .select_as()
                .await
            })
            .await?;
        let count = rows.len();
        let by_action: BTreeMap<_, _> = rows
            .into_iter()
            .map(|row| (row.action, (row.actor_user_id, row.metadata)))
            .collect();
        assert_eq!(by_action.len(), count, "one row for each action");
        Ok(by_action)
    }
}

struct Entry {
    id: Uuid,
    bank_line_id: Uuid,
}

const MATCHED_ENTRY: &str = "This entry is matched in an open reconciliation. Unmatch it first.";

fn offered_lines(page: &Value) -> Vec<String> {
    let lines = page["ledger_lines"].as_array().expect("ledger lines");
    lines
        .iter()
        .map(|line| line["journal_line_id"].as_str().unwrap().to_string())
        .collect()
}

fn id_of(value: &Value) -> Uuid {
    value.as_str().expect("an ID").parse().expect("a UUID")
}

/// Runs `scenario` with books in a database of its own, where every request has its own connection. The
/// other connection belongs to a colleague.
async fn in_own_database(
    slug: &str,
    scenario: impl AsyncFnOnce(Books<'_>, PgConnection) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("reconciliation_rules").await?;
    let colleague = PgConnection::connect(&external_database::database_url(&database)?).await?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || scenario(Books::open(&app, slug).await?, colleague).await)
        .await;
    external_database::drop_database(database).await?;
    outcome
}

async fn wait_for_a_lock_waiter(colleague: &mut PgConnection) -> laravel::Result<()> {
    wait_for_lock_waiters(colleague, 1).await
}

async fn wait_for_lock_waiters(colleague: &mut PgConnection, count: i64) -> laravel::Result<()> {
    for _ in 0..500 {
        // A transaction keeps seeing the connections of its first look, unless it clears them.
        colleague.batch("SELECT pg_stat_clear_snapshot()").await?;
        let waiting: i64 = query_scalar(
            "SELECT COUNT(*) FROM pg_stat_activity
             WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(colleague)
        .await?;
        if waiting == count {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err(laravel::Error::msg("nothing waited for the open transaction"))
}

async fn account_id(ws_id: Uuid, number: &str) -> laravel::Result<Uuid> {
    let number = number.to_string();
    db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("account not found"))
}

fn page_reading(document_type: &str, opening: &str, closing: &str, lines: &[(&str, &str, &str)]) -> Value {
    let lines: Vec<Value> = lines
        .iter()
        .map(|(date, description, amount)| {
            json!({
                "transaction_date": date,
                "description": description,
                "reference": null,
                "amount": amount,
                "running_balance": null,
                "confidence": 0.95,
                "bbox": [300, 40, 330, 960],
            })
        })
        .collect();
    json!({
        "document_type": document_type,
        "is_statement": true,
        "statement_score": 0.97,
        "institution_name": "Bank of the Philippine Islands",
        "account_name": null,
        "account_mask_last4": null,
        "currency_code": "PHP",
        "period_start": "2026-11-01",
        "period_end": "2026-11-30",
        "opening_balance": opening,
        "closing_balance": closing,
        "total_credits": null,
        "total_debits": null,
        "lines": lines,
    })
}

fn november_reading() -> Value {
    page_reading(
        "bank_statement",
        "1000.00",
        "1300.00",
        &[
            ("2026-11-03", "Client deposit", "500.00"),
            ("2026-11-12", "Power bill", "-200.00"),
        ],
    )
}

#[laravel::test]
async fn a_match_with_a_voided_entry_is_shown_and_can_be_replaced(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "voided-match").await?;
    let wrong = books.post_entry("2026-11-05", "300").await?;
    let other = books.post_entry("2026-11-06", "200").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1500").await?;
    let lines = books
        .add_lines(rec, &[("2026-11-05", "300"), ("2026-11-06", "200")])
        .await?;
    books.match_line(rec, lines[0], &wrong).await.assert_status(200);
    let show = format!("reconciliations/{rec}");
    let before = books.get(&show).await.json();
    assert_eq!(before["matches"][0]["entry_status"], "posted");

    books
        .post(&format!("transactions/{}/void", wrong.id), json!({}))
        .await
        .assert_status(200);

    let page = books.get(&show).await;
    assert_eq!(page.status(), 200, "body: {}", page.text());
    let page = page.json();
    assert_eq!(page["matches"][0]["statement_line_id"], lines[0].to_string());
    assert_eq!(page["matches"][0]["entry_status"], "void");
    assert_eq!(d(page["cleared_balance"].as_str().unwrap()), d("1000"));
    let inertia_page = app
        .get(books.url(&show))
        .acting_as(&books.owner)
        .header("x-inertia", "true")
        .await;
    let matched = &inertia_page.json()["props"]["reconciliation"]["matches"][0];
    assert_eq!(matched["entry_status"], "void");
    let list = books.get("reconciliations").await.json();
    assert_eq!(d(list["reconciliations"][0]["difference"].as_str().unwrap()), d("500"));

    let preview = books
        .post(
            "assistant/reconciliation-match-preview",
            json!({
                "reconciliation_id": rec,
                "statement_line_id": lines[1],
                "journal_line_ids": [other.bank_line_id],
            }),
        )
        .await;
    assert_eq!(preview.status(), 200, "body: {}", preview.text());

    books.match_line(rec, lines[1], &other).await.assert_status(200);
    let refused = books.finalize(rec).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert!(refused.text().contains("non-posted journal line"));

    books.unmatch_line(rec, lines[0]).await.assert_status(200);
    let right = books.post_entry("2026-11-05", "300").await?;
    books.match_line(rec, lines[0], &right).await.assert_status(200);
    books.finalize(rec).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_match_moves_to_the_entry_that_replaces_its_entry(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "moved-match").await?;
    let payment = books.post_entry("2026-11-05", "-500").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "500").await?;
    let line = books.add_lines(rec, &[("2026-11-05", "-500")]).await?[0];
    books.match_line(rec, line, &payment).await.assert_status(200);

    let changed = books.change_account(&[&payment], "60100", None).await?;
    assert_eq!(changed["updated_count"], 1, "body: {changed}");
    let (_, replacement) = books.reversal_and_replacement(&payment).await?;

    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(page["matches"].as_array().unwrap().len(), 1);
    assert_eq!(page["matches"][0]["statement_line_id"], line.to_string());
    assert_eq!(
        page["matches"][0]["journal_line_id"],
        replacement.bank_line_id.to_string()
    );
    assert_eq!(offered_lines(&page), [replacement.bank_line_id.to_string()]);
    assert_eq!(d(page["uncleared_total"].as_str().unwrap()), d("0"));
    let (actor, moved) = &books.logged_actions(rec).await?["reconciliation.match_moved"];
    assert_eq!(*actor, books.owner.id as i64);
    assert_eq!(
        *moved,
        json!({
            "statement_line_id": line,
            "from_journal_line_id": payment.bank_line_id,
            "to_journal_line_id": replacement.bank_line_id,
        })
    );

    books.finalize(rec).await.assert_status(200);
    let void = books
        .post(&format!("transactions/{}/void", replacement.id), json!({}))
        .await;
    for refused in [void, books.amend(&replacement, "2026-11-05", None).await] {
        assert_eq!(refused.status(), 422, "body: {}", refused.text());
        assert!(refused.text().contains("reopen the reconciliation first"));
    }
    Ok(())
}

#[laravel::test]
async fn a_match_stays_on_its_own_line_among_equal_ones(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "equal-lines").await?;
    let (day, bank, offset) = ("2026-11-05", books.bank_account_id, books.offset_account_id);
    let draft = books.post_entry(day, "200").await?;
    let equal_lines = [(bank, "100", "0"), (bank, "100", "0"), (offset, "0", "200")];
    let (entry, bank_lines) = books.amend_to(draft.id, day, &equal_lines).await;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "200").await?;
    let cheques = books.add_lines(rec, &[(day, "100"), (day, "100")]).await?;
    let match_cheque = async |cheque: usize, bank_line_id: Uuid| {
        let entry = Entry {
            id: entry,
            bank_line_id,
        };
        books.match_line(rec, cheques[cheque], &entry).await.assert_status(200);
    };
    let matched_lines = async || -> BTreeMap<Uuid, Uuid> {
        let page = books.get(&format!("reconciliations/{rec}")).await.json();
        let matches = page["matches"].as_array().unwrap().iter();
        matches
            .map(|m| (id_of(&m["statement_line_id"]), id_of(&m["journal_line_id"])))
            .collect()
    };

    match_cheque(1, bank_lines[1]).await;
    let (entry, bank_lines) = books.amend_to(entry, day, &equal_lines).await;
    assert_eq!(matched_lines().await, BTreeMap::from([(cheques[1], bank_lines[1])]));

    match_cheque(0, bank_lines[0]).await;
    let shifted = [equal_lines[2], equal_lines[0], equal_lines[1]];
    let (_, new_lines) = books.amend_to(entry, day, &shifted).await;
    assert_eq!(
        matched_lines().await,
        BTreeMap::from([(cheques[0], new_lines[1]), (cheques[1], new_lines[2])])
    );
    Ok(())
}

#[laravel::test]
async fn a_matched_entry_is_not_replaced_by_one_that_does_not_fit_its_match(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "unfit-replacement").await?;
    let day = "2026-11-05";
    let matched = books.post_entry(day, "500").await?;
    let free = books.post_entry(day, "70").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
    let line = books.add_lines(rec, &[(day, "500")]).await?[0];
    books.match_line(rec, line, &matched).await.assert_status(200);

    for (date, amount) in [(day, "400"), (day, "500.001"), ("2026-12-01", "500")] {
        let replacement = books.deposit(date, "PHP", None, amount);
        let refused = books.amend(&matched, day, Some(replacement)).await;
        assert_eq!(refused.status(), 422, "body: {}", refused.text());
        assert_eq!(refused.json()["message"], MATCHED_ENTRY);
    }

    let changed = books
        .change_account(&[&matched, &free], "10100", Some(books.offset_account_id))
        .await?;
    assert_eq!(changed["updated_count"], 1, "body: {changed}");
    assert_eq!(changed["skipped_ids"], json!([matched.id]));
    assert_eq!(changed["errors"][0]["message"], MATCHED_ENTRY);

    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(page["matches"][0]["journal_line_id"], matched.bank_line_id.to_string());
    books.unmatch_line(rec, line).await.assert_status(200);
    let replacement = books.deposit(day, "PHP", None, "400");
    books.amend(&matched, day, Some(replacement)).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_match_in_another_currency_moves_when_only_the_rate_changes(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "moved-rate").await?;
    app.put(books.url(&format!("financial-accounts/{}", books.fa_id)))
        .acting_as(&books.owner)
        .json(json!({ "name": "Dollar account", "currency_code": "USD" }))
        .await
        .assert_status(200);
    let day = "2026-11-05";
    let deposit = books.post_entry_in("PHP", "USD", Some("56"), day, "100").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "100").await?;
    let line = books.add_lines(rec, &[(day, "100")]).await?[0];
    books.match_line(rec, line, &deposit).await.assert_status(200);

    let refused = books
        .amend(&deposit, day, Some(books.deposit(day, "PHP", None, "5600")))
        .await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert_eq!(refused.json()["message"], MATCHED_ENTRY);

    let amended = books
        .amend(&deposit, day, Some(books.deposit(day, "USD", Some("57"), "100")))
        .await;
    assert_eq!(amended.status(), 200, "body: {}", amended.text());
    let (_, replacement) = books.reversal_and_replacement(&deposit).await?;
    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(
        page["matches"][0]["journal_line_id"],
        replacement.bank_line_id.to_string()
    );
    assert_eq!(offered_lines(&page), [replacement.bank_line_id.to_string()]);
    assert_eq!(d(page["uncleared_total"].as_str().unwrap()), d("0"));
    books.finalize(rec).await.assert_status(200);
    Ok(())
}

#[laravel::test(app = app_with_assistant_writes)]
async fn only_the_live_entry_of_a_corrected_payment_can_be_matched(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "live-entry").await?;
    let days = ["2026-11-05", "2026-11-06", "2026-11-07", "2026-11-08"];
    let mut originals = Vec::new();
    let mut live = Vec::new();
    for day in days {
        let payment = books.post_entry(day, "-500").await?;
        let changed = books.change_account(&[&payment], "60100", None).await?;
        assert_eq!(changed["updated_count"], 1, "body: {changed}");
        let (reversal, replacement) = books.reversal_and_replacement(&payment).await?;
        live.push(replacement.bank_line_id.to_string());
        originals.extend([("-500", payment), ("500", reversal)]);
    }
    live.sort();
    let rec = books.start("2026-11-01", "2026-11-30", "2000", "0").await?;
    let show = format!("reconciliations/{rec}");
    let page = books.get(&show).await.json();
    let mut offered = offered_lines(&page);
    offered.sort();
    assert_eq!(offered, live);
    assert_eq!(d(page["uncleared_total"].as_str().unwrap()), d("-2000"));

    for (amount, entry) in &originals[..2] {
        let line = books.add_lines(rec, &[(days[0], amount)]).await?[0];
        let preview = json!({
            "reconciliation_id": rec,
            "statement_line_id": line,
            "journal_line_ids": [entry.bank_line_id],
        });
        for refused in [
            books.match_line(rec, line, entry).await,
            books.post("assistant/reconciliation-match-preview", preview).await,
        ] {
            assert_eq!(refused.status(), 422, "body: {}", refused.text());
            assert_eq!(
                refused.json()["message"],
                "This entry was corrected. Match the entry that replaced it."
            );
        }
        let ignored = json!({ "ignored": true });
        books
            .post(&format!("reconciliations/{rec}/statement-lines/{line}/ignore"), ignored)
            .await
            .assert_status(200);
    }

    books.add_lines(rec, &days.map(|day| (day, "-500"))).await?;
    let matched = books
        .post(&format!("reconciliations/{rec}/auto-match"), json!({}))
        .await;
    assert_eq!(matched.status(), 200, "body: {}", matched.text());
    let page = books.get(&show).await.json();
    let matches = page["matches"].as_array().unwrap();
    let mut taken: Vec<_> = matches.iter().map(|m| m["journal_line_id"].as_str().unwrap()).collect();
    taken.sort();
    assert_eq!(taken, live);
    books.finalize(rec).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_reversal_without_a_replacement_can_be_matched(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "returned-cheque").await?;
    let cheque = books.post_entry("2026-11-05", "500").await?;
    let reversed = books.amend(&cheque, "2026-11-07", None).await;
    assert_eq!(reversed.status(), 200, "body: {}", reversed.text());
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1000").await?;
    books
        .add_lines(rec, &[("2026-11-05", "500"), ("2026-11-07", "-500")])
        .await?;
    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(offered_lines(&page).len(), 2);
    let matched = books
        .post(&format!("reconciliations/{rec}/auto-match"), json!({}))
        .await;
    assert_eq!(matched.json()["matched_count"], 2, "body: {}", matched.text());
    books.finalize(rec).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_reversal_on_the_same_day_is_left_out_with_its_entry(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "same-day-reversal").await?;
    let day = "2026-11-05";
    let cheque = books.post_entry(day, "500").await?;
    books.amend(&cheque, day, None).await.assert_status(200);
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1000").await?;
    let line = books.add_lines(rec, &[(day, "500")]).await?[0];

    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(offered_lines(&page), Vec::<String>::new());
    assert_eq!(d(page["uncleared_total"].as_str().unwrap()), d("0"));
    let refused = books.match_line(rec, line, &cheque).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    Ok(())
}

#[laravel::test]
async fn an_entry_that_keeps_its_date_stands_in_for_the_one_that_is_reversed_later(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "stands-in").await?;
    let (day, later) = ("2026-11-05", "2026-12-03");
    let matched = books.post_entry(day, "500").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "1000").await?;
    let lines = books.add_lines(rec, &[(day, "500"), (day, "500")]).await?;
    books.match_line(rec, lines[0], &matched).await.assert_status(200);
    books
        .amend(&matched, later, Some(books.deposit(day, "PHP", None, "500")))
        .await
        .assert_status(200);

    let (reversal, replacement) = books.reversal_and_replacement(&matched).await?;
    let show = format!("reconciliations/{rec}");
    let page = books.get(&show).await.json();
    let new_line = replacement.bank_line_id.to_string();
    assert_eq!(page["matches"][0]["journal_line_id"], new_line);
    assert_eq!(offered_lines(&page), std::slice::from_ref(&new_line));
    assert_eq!(d(page["uncleared_total"].as_str().unwrap()), d("0"));
    let refused = books.match_line(rec, lines[1], &matched).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert!(refused.text().contains("This entry was corrected"));

    // Without a match the new entry is the only one that is open.
    books.unmatch_line(rec, lines[0]).await.assert_status(200);
    let page = books.get(&show).await.json();
    assert_eq!(offered_lines(&page), [new_line]);
    assert_eq!(d(page["uncleared_total"].as_str().unwrap()), d("500"));

    let december = books.start("2026-12-01", "2026-12-31", "500", "500").await?;
    let page = books.get(&format!("reconciliations/{december}")).await.json();
    assert!(!offered_lines(&page).contains(&reversal.bank_line_id.to_string()));
    Ok(())
}

#[laravel::test]
async fn equal_lines_of_a_corrected_entry_stand_in_one_by_one(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "equal-stand-in").await?;
    let (day, bank, offset) = ("2026-11-05", books.bank_account_id, books.offset_account_id);
    let draft = books.post_entry(day, "200").await?;
    let equal_lines = [(bank, "100", "0"), (bank, "100", "0"), (offset, "0", "200")];
    let (entry, _) = books.amend_to(draft.id, day, &equal_lines).await;
    let one_left = [(bank, "100", "0"), (bank, "40", "0"), (offset, "0", "140")];
    let (_, new_lines) = books.amend_to(entry, day, &one_left).await;

    let rec = books.start("2026-11-01", "2026-11-30", "0", "140").await?;
    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    let mut offered = offered_lines(&page);
    offered.sort();
    let mut open: Vec<String> = new_lines[..2].iter().map(Uuid::to_string).collect();
    open.sort();
    assert_eq!(offered, open);
    assert_eq!(d(page["uncleared_total"].as_str().unwrap()), d("140"));
    Ok(())
}

#[laravel::test]
async fn an_entry_that_is_corrected_on_a_later_day_can_be_matched_on_its_own(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "later-correction").await?;
    let later = "2026-12-03";
    let deposit = books.post_entry("2026-11-05", "500").await?;
    let same_amount = books.deposit(later, "PHP", None, "500");
    books.amend(&deposit, later, Some(same_amount)).await.assert_status(200);

    let november = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
    let line = books.add_lines(november, &[("2026-11-05", "500")]).await?[0];
    let page = books.get(&format!("reconciliations/{november}")).await.json();
    assert_eq!(offered_lines(&page), [deposit.bank_line_id.to_string()]);
    books.match_line(november, line, &deposit).await.assert_status(200);
    books.finalize(november).await.assert_status(200);

    let december = books.start("2026-12-01", "2026-12-31", "500", "500").await?;
    let page = books.get(&format!("reconciliations/{december}")).await.json();
    assert_eq!(offered_lines(&page), Vec::<String>::new());
    Ok(())
}

#[laravel::test]
async fn an_entry_voided_after_a_reopen_keeps_the_reconciliation_open_for_repair(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "reopened-void").await?;
    let wrong = books.post_entry("2026-11-05", "500").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1500").await?;
    let lines = books.add_lines(rec, &[("2026-11-05", "500")]).await?;
    books.match_line(rec, lines[0], &wrong).await.assert_status(200);
    books.finalize(rec).await.assert_status(200);
    books
        .post(
            &format!("reconciliations/{rec}/reopen"),
            json!({ "reason": "Wrong entry" }),
        )
        .await
        .assert_status(200);
    books
        .post(&format!("transactions/{}/void", wrong.id), json!({}))
        .await
        .assert_status(200);

    let page = books.get(&format!("reconciliations/{rec}")).await;
    assert_eq!(page.status(), 200, "body: {}", page.text());
    assert_eq!(page.json()["matches"][0]["entry_status"], "void");

    books.unmatch_line(rec, lines[0]).await.assert_status(200);
    let right = books.post_entry("2026-11-05", "500").await?;
    books.match_line(rec, lines[0], &right).await.assert_status(200);
    books.finalize(rec).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_statement_can_be_committed_again_after_its_document_and_lines_are_removed(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "commit-again").await?;
    let savings = books.add_bank_account("10100", "Savings", "bank").await?;
    let november = ["2026-11-01", "2026-11-30"];
    let extraction = books.store_reading_of_file(november_reading(), "november").await?;
    let first = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(first.status(), 200, "body: {}", first.text());
    let first_id = first.json()["reconciliation_id"].as_str().unwrap().to_string();

    let removed = app
        .delete(books.url(&format!(
            "reconciliations/{first_id}/statement-document?clear_lines=true"
        )))
        .acting_as(&books.owner)
        .await;
    assert_eq!(removed.status(), 200, "body: {}", removed.text());
    assert_eq!(removed.json()["cleared_lines"], 2);

    let without_file = books.commit_reading(extraction, savings, november).await;
    assert_eq!(without_file.status(), 422, "body: {}", without_file.text());
    assert_eq!(
        without_file.json()["message"],
        "The file of this statement is no longer stored. Upload it again."
    );

    books.store_file_of_reading(extraction, "november").await?;
    let second = books.commit_reading(extraction, savings, november).await;
    assert_eq!(second.status(), 200, "body: {}", second.text());
    let second = second.json();
    assert_eq!(second["created"], true);
    assert_ne!(second["reconciliation_id"], first_id);
    let second_id = second["reconciliation_id"].as_str().unwrap();
    let page = books.get(&format!("reconciliations/{second_id}")).await.json();
    assert_eq!(page["reconciliation"]["financial_account_id"], savings.to_string());
    assert_eq!(page["statement_lines"].as_array().unwrap().len(), 2);
    assert_eq!(page["statement_page_count"], 1);
    Ok(())
}

#[laravel::test]
async fn a_committed_statement_stays_with_its_account_and_period(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "commit-elsewhere").await?;
    let savings = books.add_bank_account("10100", "Savings", "bank").await?;
    let november = ["2026-11-01", "2026-11-30"];
    let extraction = books.store_reading(november_reading()).await?;
    let first = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(first.status(), 200, "body: {}", first.text());
    let id = first.json()["reconciliation_id"].clone();

    for refused in [
        books.commit_reading(extraction, savings, november).await,
        books
            .commit_reading(extraction, books.fa_id, ["2026-12-01", "2026-12-31"])
            .await,
    ] {
        assert_eq!(refused.status(), 409, "body: {}", refused.text());
        let refused = refused.json();
        assert_eq!(refused["reconciliation_id"], id);
        assert_eq!(
            refused["redirect_url"],
            books.url(&format!("reconciliations/{}", id.as_str().unwrap()))
        );
        assert_eq!(
            refused["message"],
            "This statement was already imported into Operating account, 2026-11-01 to 2026-11-30"
        );
    }
    let all = books.reconciliations().await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["statement_line_count"], 2);

    let same = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(same.status(), 200, "body: {}", same.text());
    let replay = books
        .post(
            "reconciliations/smart-upload",
            json!({ "extraction_id": extraction, "commit": true, "auto_match": false }),
        )
        .await;
    assert_eq!(replay.status(), 200, "body: {}", replay.text());
    for repeated in [same.json(), replay.json()] {
        assert_eq!(repeated["reconciliation_id"], id);
        assert_eq!(repeated["created"], false);
    }
    Ok(())
}

#[laravel::test]
async fn another_read_of_a_file_is_not_imported_into_a_second_reconciliation(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "another-read").await?;
    let november = ["2026-11-01", "2026-11-12"];
    let december = ["2026-11-12", "2026-12-31"];
    let first = books.store_reading_of_file(november_reading(), "one-file").await?;
    let second = books
        .store_reading_of_file(late_reading("Power bill", "-200.00"), "one-file")
        .await?;
    let imported = books.commit_reading(first, books.fa_id, november).await;
    assert_eq!(imported.status(), 200, "body: {}", imported.text());
    let rec = id_of(&imported.json()["reconciliation_id"]);

    let into = "This statement was already imported into Operating account, 2026-11-01 to 2026-11-12, \
                from another read of the same file. Open that reconciliation, ";
    let remove = "remove the statement with its lines, then import this one again.";
    let assert_refused = async |next_step: String| {
        let refused = books.commit_reading(second, books.fa_id, december).await;
        assert_eq!(refused.status(), 409, "body: {}", refused.text());
        let refused = refused.json();
        assert_eq!(refused["message"], format!("{into}{next_step}"));
        assert_eq!(refused["reconciliation_id"], rec.to_string());
        assert_eq!(refused["redirect_url"], books.url(&format!("reconciliations/{rec}")));
    };
    assert_refused(format!("unmatch its lines, {remove}")).await;
    let all = books.reconciliations().await;
    assert_eq!(all.len(), 1);
    assert_eq!(all[0]["statement_line_count"], 2);

    let same = books.commit_reading(second, books.fa_id, november).await;
    assert_eq!(same.status(), 422, "body: {}", same.text());
    assert!(
        same.text()
            .contains("This reconciliation already has statement lines; remove them")
    );
    let repeated = books.commit_reading(first, books.fa_id, november).await;
    assert_eq!(repeated.status(), 200, "body: {}", repeated.text());

    set_reconciliation_status(rec, "completed").await?;
    assert_refused(format!("reopen it, unmatch its lines, {remove}")).await;
    set_reconciliation_status(rec, "in_progress").await?;

    let show = format!("reconciliations/{rec}");
    let bill = id_of(&books.get(&show).await.json()["statement_lines"][1]["id"]);
    let ignore = async |ignored: bool| {
        let line = format!("{show}/statement-lines/{bill}/ignore");
        books
            .post(&line, json!({ "ignored": ignored }))
            .await
            .assert_status(200);
    };
    ignore(true).await;
    assert_refused(format!("restore its ignored lines, unmatch its lines, {remove}")).await;
    books.remove_document(rec, true).await.assert_status(200);
    let remove = "remove its unmatched lines, then import this one again.";
    assert_refused(format!("restore its ignored lines, unmatch its lines, {remove}")).await;
    ignore(false).await;
    assert_refused(format!("unmatch its lines, {remove}")).await;
    books.remove_document(rec, true).await.assert_status(200);

    let moved = books.commit_reading(second, books.fa_id, december).await;
    assert_eq!(moved.status(), 200, "body: {}", moved.text());
    assert_eq!(moved.json()["created"], true);
    assert_eq!(moved.json()["lines_added"], 2);
    Ok(())
}

/// A reading of the last lines of the file that `november_reading` begins.
fn late_reading(first_line: &str, amount: &str) -> Value {
    page_reading(
        "bank_statement",
        "1500.00",
        "1350.00",
        &[("2026-11-12", first_line, amount), ("2026-12-02", "Refund", "50.00")],
    )
}

#[laravel::test]
async fn another_read_without_a_repeated_line_is_imported_into_a_second_reconciliation(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "another-read-new-lines").await?;
    let first = books.store_reading_of_file(november_reading(), "one-file").await?;
    let second = books
        .store_reading_of_file(late_reading("Water bill", "-150.00"), "one-file")
        .await?;
    for (read, period) in [
        (first, ["2026-11-01", "2026-11-12"]),
        (second, ["2026-11-12", "2026-12-31"]),
    ] {
        let imported = books.commit_reading(read, books.fa_id, period).await;
        assert_eq!(imported.status(), 200, "body: {}", imported.text());
        assert_eq!(imported.json()["created"], true);
        assert_eq!(imported.json()["lines_added"], 2);
    }
    Ok(())
}

#[laravel::test]
async fn another_read_that_spells_a_line_differently_is_not_imported_into_a_second_reconciliation(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "another-read-spelling").await?;
    let first = books.store_reading_of_file(november_reading(), "one-file").await?;
    let imported = books
        .commit_reading(first, books.fa_id, ["2026-11-01", "2026-11-12"])
        .await;
    assert_eq!(imported.status(), 200, "body: {}", imported.text());
    for spelling in ["POWER BILL", "Water bill"] {
        let reading = late_reading(spelling, "-200.00");
        let second = books.store_reading_of_file(reading, "one-file").await?;
        let refused = books
            .commit_reading(second, books.fa_id, ["2026-11-12", "2026-12-31"])
            .await;
        assert_eq!(refused.status(), 409, "body: {}", refused.text());
        assert_eq!(
            refused.json()["reconciliation_id"],
            imported.json()["reconciliation_id"]
        );
    }
    assert_eq!(books.reconciliations().await.len(), 1);
    Ok(())
}

#[laravel::test]
async fn another_read_corrects_an_import_into_the_wrong_account(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "another-read-account").await?;
    let savings = books.add_bank_account("10100", "Savings", "bank").await?;
    for account in [savings, books.fa_id] {
        let read = books.store_reading_of_file(november_reading(), "one-file").await?;
        let imported = books.commit_reading(read, account, ["2026-11-01", "2026-11-30"]).await;
        assert_eq!(imported.status(), 200, "body: {}", imported.text());
        assert_eq!(imported.json()["lines_added"], 2);
    }
    let all = books.reconciliations().await;
    let lines: Vec<&Value> = all.iter().map(|rec| &rec["statement_line_count"]).collect();
    assert_eq!(lines, [2, 2]);
    Ok(())
}

async fn set_reconciliation_status(rec: Uuid, status: &'static str) -> laravel::Result<()> {
    with_admin_context(async move || {
        db::query!("UPDATE reconciliations SET status = {status} WHERE id = {rec}")
            .update()
            .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_statement_sent_again_with_the_dates_of_the_first_time_is_a_repeat(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "commit-repeat").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1300").await?;
    let extraction = books.store_reading(november_reading()).await?;
    for _ in 0..2 {
        let sent = books
            .commit_reading(extraction, books.fa_id, ["2026-11-01", "2026-11-29"])
            .await;
        assert_eq!(sent.status(), 200, "body: {}", sent.text());
        assert_eq!(sent.json()["reconciliation_id"], rec.to_string());
    }
    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(page["statement_lines"].as_array().unwrap().len(), 2);
    Ok(())
}

#[laravel::test]
async fn a_statement_uploaded_again_gets_its_document_and_missing_lines_back(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "attach-again").await?;
    let deposit = books.post_entry("2026-11-03", "500").await?;
    let november = ["2026-11-01", "2026-11-30"];
    let extraction = books.store_reading_of_file(november_reading(), "november").await?;
    let first = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(first.status(), 200, "body: {}", first.text());
    let rec = id_of(&first.json()["reconciliation_id"]);
    let show = format!("reconciliations/{rec}");
    let line = id_of(&books.get(&show).await.json()["statement_lines"][0]["id"]);
    books.match_line(rec, line, &deposit).await.assert_status(200);

    for clear_lines in [false, true] {
        let removed = books.remove_document(rec, clear_lines).await;
        assert_eq!(removed.status(), 200, "body: {}", removed.text());
        let page = books.get(&show).await.json();
        assert_eq!(page["statement_page_count"], 0);
        assert_eq!(
            page["statement_lines"].as_array().unwrap().len(),
            if clear_lines { 1 } else { 2 }
        );
        books.store_file_of_reading(extraction, "november").await?;

        for _ in 0..2 {
            let again = books.commit_reading(extraction, books.fa_id, november).await;
            assert_eq!(again.status(), 200, "body: {}", again.text());
            let again = again.json();
            assert_eq!(again["reconciliation_id"], rec.to_string());
            assert_eq!(again["created"], false);

            let page = books.get(&show).await.json();
            assert_eq!(page["statement_page_count"], 1);
            assert!(page["statement_document_url"].is_string());
            let lines = page["statement_lines"].as_array().unwrap();
            let amounts: Vec<Decimal> = lines.iter().map(|line| d(line["amount"].as_str().unwrap())).collect();
            assert_eq!(amounts, [d("500"), d("-200")]);
            let matches = page["matches"].as_array().unwrap();
            assert_eq!(matches.len(), 1);
            assert_eq!(matches[0]["statement_line_id"], line.to_string());
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_page_of_a_removed_statement_stays_as_proof_while_a_line_on_it_is_matched(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "statement-proof").await?;
    let bill = books.post_entry("2026-11-12", "-200").await?;
    let page_of = |line: (&'static str, &'static str, &'static str)| {
        page_reading("bank_statement", "1000.00", "1300.00", &[line])
    };
    let readings = vec![
        page_of(("2026-11-03", "Client deposit", "500.00")),
        page_of(("2026-11-12", "Power bill", "-200.00")),
    ];
    let extraction = books.store_reading_of_pages(readings, "two pages").await?;
    let sent = books
        .commit_reading(extraction, books.fa_id, ["2026-11-01", "2026-11-30"])
        .await;
    assert_eq!(sent.status(), 200, "body: {}", sent.text());
    let rec = id_of(&sent.json()["reconciliation_id"]);
    let show = format!("reconciliations/{rec}");
    let page = books.get(&show).await.json();
    assert_eq!(page["statement_page_count"], 2);
    assert_eq!(page["statement_proof_pages"], json!([]));
    let bill_line = id_of(&page["statement_lines"][1]["id"]);
    books.match_line(rec, bill_line, &bill).await.assert_status(200);

    books.remove_document(rec, true).await.assert_status(200);
    let page = books.get(&show).await.json();
    assert_eq!(page["statement_page_count"], 0);
    assert!(page["statement_document_url"].is_null());
    let proof = page["statement_proof_pages"].as_array().unwrap();
    assert_eq!(proof.len(), 1);
    assert_eq!(proof[0]["page_number"], 2);
    let picture = app.get(proof[0]["url"].as_str().unwrap()).acting_as(&books.owner).await;
    picture.assert_status(200);
    assert_eq!(picture.text(), "two pages");
    let stranger = create_user("proof-stranger@example.com").await;
    let refused = app.get(proof[0]["url"].as_str().unwrap()).acting_as(&stranger).await;
    refused.assert_status(403);

    // The next statement has a page with the same number.
    let pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let attach = async |filename: &str, content: Vec<u8>| {
        let file =
            json!({ "filename": filename, "content_type": "image/png", "data_base64": STANDARD.encode(content) });
        let sent = books.post(&format!("{show}/statement-document"), file).await;
        assert_eq!(sent.status(), 200, "body: {}", sent.text());
        books.get(&show).await.json()
    };
    let first_scan = STANDARD.decode(pixel).unwrap();
    let page = attach("scan.png", first_scan.clone()).await;
    assert_eq!(page["statement_page_count"], 1);
    assert_eq!(page["statement_proof_pages"].as_array().unwrap().len(), 1);

    books.unmatch_line(rec, bill_line).await.assert_status(200);
    let second_scan = [first_scan, b"another scan".to_vec()].concat();
    let page = attach("scan-2.png", second_scan).await;
    assert_eq!(page["statement_page_count"], 1);
    assert_eq!(page["statement_proof_pages"], json!([]));
    Ok(())
}

#[laravel::test]
async fn a_page_of_a_removed_statement_stays_as_proof_of_an_entry_from_the_review_list(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "entry-proof").await?;
    let page = || {
        page_reading(
            "bank_statement",
            "1000.00",
            "1300.00",
            &[("2026-11-03", "Client deposit", "150.00")],
        )
    };
    let extraction = books.store_reading_of_pages(vec![page(), page()], "two pages").await?;
    let sent = books
        .commit_reading(extraction, books.fa_id, ["2026-11-01", "2026-11-30"])
        .await;
    assert_eq!(sent.status(), 200, "body: {}", sent.text());
    let rec = id_of(&sent.json()["reconciliation_id"]);
    let entry = books.post_entry("2026-11-03", "150").await?;

    let actor = || IngestionActor::system(str::uuid());
    let (fa_id, entry_id) = (books.fa_id, entry.id);
    let item = books
        .run(async move |ws_id, owner_id| {
            let envelope = NewEnvelope {
                financial_account_id: Some(fa_id),
                source_extraction_id: Some(extraction),
                ..NewEnvelope::manual(
                    ws_id,
                    SourceChannel::PdfStatement,
                    IngestionTargetKind::LedgerTransactionCandidate,
                    "statement://two-pages".into(),
                    "two-pages".into(),
                    format!("{:064x}", 7),
                    Some(owner_id),
                )
            };
            let envelope = IngestionService::create_envelope(envelope, actor()).await?;
            IngestionService::transition_envelope_ingestion_state(
                ws_id,
                envelope.id,
                EnvelopeIngestionState::Normalizing,
                actor(),
                None,
            )
            .await?;
            let item = NewItem {
                workspace_id: ws_id,
                envelope_id: envelope.id,
                row_index: 0,
                external_line_id: None,
                transaction_date: dt("2026-11-03"),
                description: "Client deposit".into(),
                description_normalized: "client deposit".into(),
                reference: None,
                reference_normalized: None,
                strong_reference: None,
                amount: d("150"),
                currency_code: "PHP".into(),
                direction: ItemDirection::Inflow,
                payee_name: None,
                payee_normalized: None,
                confidence: None,
                extraction_id: Some(extraction),
                page: Some(1),
                bbox: None,
                duplicate_metadata: json!({}),
                raw_payload: None,
            };
            Ok(IngestionService::create_item(item, actor()).await?.id)
        })
        .await?;
    with_admin_context(async move || {
        db::query!("ALTER TABLE ingestion_items DISABLE TRIGGER USER")
            .statement()
            .await?;
        db::query!(
            "UPDATE ingestion_items item
             SET commit_state = 'journal_post_committed', committed_journal_id = entry.id,
                 committed_journal_status = entry.status, committed_entry_number = entry.entry_number
             FROM journal_headers entry
             WHERE item.id = {item} AND entry.id = {entry_id}"
        )
        .update()
        .await?;
        db::query!("ALTER TABLE ingestion_items ENABLE TRIGGER USER")
            .statement()
            .await?;
        Ok(())
    })
    .await?;

    books.remove_document(rec, true).await.assert_status(200);
    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(page["statement_page_count"], 0);
    let proof = page["statement_proof_pages"].as_array().unwrap();
    assert_eq!(proof.len(), 1);
    assert_eq!(proof[0]["page_number"], 2);
    Ok(())
}

#[laravel::test]
async fn a_statement_is_not_attached_again_to_a_finalized_or_refilled_reconciliation(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "attach-refused").await?;
    let deposit = books.post_entry("2026-11-03", "500").await?;
    let bill = books.post_entry("2026-11-12", "-200").await?;
    let november = ["2026-11-01", "2026-11-30"];
    let extraction = books.store_reading_of_file(november_reading(), "november").await?;
    let first = books.commit_reading(extraction, books.fa_id, november).await.json();
    let rec = id_of(&first["reconciliation_id"]);
    let show = format!("reconciliations/{rec}");
    let page = books.get(&show).await.json();
    let deposit_line = id_of(&page["statement_lines"][0]["id"]);
    books.match_line(rec, deposit_line, &deposit).await.assert_status(200);

    books.remove_document(rec, true).await.assert_status(200);
    books.store_file_of_reading(extraction, "november").await?;
    let typed = books.add_lines(rec, &[("2026-11-12", "-200")]).await?[0];
    let refilled = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(refilled.status(), 422, "body: {}", refilled.text());
    assert!(refilled.text().contains("already has statement lines"));
    assert_eq!(books.get(&show).await.json()["statement_page_count"], 0);

    books.match_line(rec, typed, &bill).await.assert_status(200);
    books.finalize(rec).await.assert_status(200);
    let finalized = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(finalized.status(), 409, "body: {}", finalized.text());
    assert_eq!(
        finalized.json()["message"],
        "This statement was already imported into Operating account, 2026-11-01 to 2026-11-30, which is \
         finalized. Reopen it to attach the statement again."
    );
    assert_eq!(finalized.json()["reconciliation_id"], rec.to_string());
    Ok(())
}

#[laravel::test]
async fn card_statement_lines_are_stored_as_the_amount_owed(app: Application) -> laravel::Result<()> {
    let mut books = Books::open(&app, "card-signs").await?;
    books.fa_id = books.add_bank_account("20100", "Company card", "credit_card").await?;
    books.bank_account_id = books.run(async |ws_id, _| account_id(ws_id, "20100").await).await?;
    let purchase = books.post_entry("2026-11-03", "-1500").await?;
    let payment = books.post_entry("2026-11-20", "5000").await?;
    let extraction = books
        .store_reading(page_reading(
            "credit_card_statement",
            "20000.00",
            "16500.00",
            &[
                ("2026-11-03", "Fuel", "-1500.00"),
                ("2026-11-20", "Payment, thank you", "5000.00"),
            ],
        ))
        .await?;

    let committed = books
        .commit_reading(extraction, books.fa_id, ["2026-11-01", "2026-11-30"])
        .await;
    assert_eq!(committed.status(), 200, "body: {}", committed.text());
    let rec: Uuid = committed.json()["reconciliation_id"].as_str().unwrap().parse().unwrap();
    let show = format!("reconciliations/{rec}");
    let page = books.get(&show).await.json();
    let lines = page["statement_lines"].as_array().unwrap();
    let amounts: Vec<Decimal> = lines.iter().map(|line| d(line["amount"].as_str().unwrap())).collect();
    assert_eq!(amounts, [d("1500"), d("-5000")]);
    assert_eq!(committed.json()["extraction"]["lines"][0]["amount"], "-1500.00");

    for (line, entry) in lines.iter().zip([&purchase, &payment]) {
        let line_id = line["id"].as_str().unwrap().parse().unwrap();
        books.match_line(rec, line_id, entry).await.assert_status(200);
    }
    let page = books.get(&show).await.json();
    assert_eq!(d(page["difference"].as_str().unwrap()), d("0"));
    Ok(())
}

#[laravel::test]
async fn bank_lines_match_converted_entries_to_the_cent(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "to-the-cent").await?;
    let mut entries = Vec::new();
    let days = ["2026-11-05", "2026-11-06", "2026-11-07"];
    for day in days {
        // 123.45 x 56.785 is 7010.10825 in the ledger.
        let entry = books.post_entry_in("PHP", "USD", Some("56.785"), day, "123.45").await?;
        entries.push(entry);
    }
    let rec = books.start("2026-11-01", "2026-11-30", "0", "21030.33").await?;
    let mut statement = days.map(|day| (day, "7010.11")).to_vec();
    statement.push((days[0], "7010.12"));
    let lines = books.add_lines(rec, &statement).await?;

    let refused = books.match_line(rec, lines[3], &entries[0]).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    books
        .post(
            &format!("reconciliations/{rec}/statement-lines/{}/ignore", lines[3]),
            json!({ "ignored": true }),
        )
        .await
        .assert_status(200);

    let matched = books.match_line(rec, lines[0], &entries[0]).await;
    assert_eq!(matched.status(), 200, "body: {}", matched.text());
    let auto = books
        .post(&format!("reconciliations/{rec}/auto-match"), json!({}))
        .await
        .json();
    assert_eq!(auto["matched_count"], 2);
    // Each line counts as 7010.11, so the total is 21030.33 and not 21030.32.
    let finalized = books.finalize(rec).await;
    assert_eq!(finalized.status(), 200, "body: {}", finalized.text());
    Ok(())
}

fn app_with_assistant_writes() -> Application {
    app::testing::configure()
        .with_envs([("BOOKS_ASSISTANT_DRAFT_WRITES", "true")])
        .create()
}

#[laravel::test(app = app_with_assistant_writes)]
async fn the_preview_of_the_assistant_counts_a_match_to_the_cent(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "preview-to-the-cent").await?;
    let day = "2026-11-05";
    let mut entries = Vec::new();
    for _ in 0..2 {
        // 123.45 x 56.785 is 7010.10825 in the ledger.
        entries.push(books.post_entry_in("PHP", "USD", Some("56.785"), day, "123.45").await?);
    }
    let rec = books.start("2026-11-01", "2026-11-30", "0", "14020.22").await?;
    let lines = books.add_lines(rec, &[(day, "7010.11"), (day, "7010.11")]).await?;
    let preview = async |line_id: Uuid, entry: &Entry| {
        let body = json!({
            "reconciliation_id": rec,
            "statement_line_id": line_id,
            "journal_line_ids": [entry.bank_line_id],
        });
        books.post("assistant/reconciliation-match-preview", body).await
    };

    for (index, [before, after]) in [["14020.22", "7010.11"], ["7010.11", "0.00"]].into_iter().enumerate() {
        let shown = preview(lines[index], &entries[index]).await;
        assert_eq!(shown.status(), 200, "body: {}", shown.text());
        let shown = shown.json();
        assert_eq!(shown["matched_total"], "7010.11");
        assert_eq!(shown["journal_lines"][0]["signed_impact"], "7010.11");
        assert_eq!(shown["difference_before"], before);
        assert_eq!(shown["difference_after"], after);

        let review = &shown["review"];
        let review_id = review["review_id"].as_str().expect("review");
        let approved = books
            .post(
                &format!("assistant/reconciliation-match-preview/{review_id}/approve"),
                json!({ "nonce": review["nonce"] }),
            )
            .await;
        assert_eq!(approved.status(), 200, "body: {}", approved.text());
        assert_eq!(approved.json()["difference_after"], after);

        let receipt_id = approved.json()["receipt_id"].as_str().expect("receipt").to_string();
        let unmatch = books
            .post(
                &format!("assistant/reconciliation-match-receipts/{receipt_id}/unmatch-preview"),
                json!({}),
            )
            .await;
        assert_eq!(unmatch.status(), 200, "body: {}", unmatch.text());
        assert_eq!(unmatch.json()["difference_before"], after);
        assert_eq!(unmatch.json()["difference_after"], before);
    }

    books.unmatch_line(rec, lines[1]).await.assert_status(200);
    let taken = [
        preview(lines[1], &entries[0]).await,
        books.match_line(rec, lines[1], &entries[0]).await,
    ];
    for (refused, status) in taken.iter().zip([409, 422]) {
        assert_eq!(refused.status(), status, "body: {}", refused.text());
        assert_eq!(
            refused.json()["message"],
            "This entry is already matched to another statement line"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_bank_line_with_more_decimals_than_its_currency_is_suggested_and_matched(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "extra-decimals").await?;
    let day = "2026-11-05";
    let entry = books.post_entry_in("PHP", "USD", Some("56.785"), day, "123.45").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "7010.11").await?;
    books.add_lines(rec, &[(day, "7010.10825")]).await?;

    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(
        page["match_suggestions"][0]["journal_line_id"],
        entry.bank_line_id.to_string()
    );
    assert_eq!(page["exceptions"], json!([]));
    let auto = books
        .post(&format!("reconciliations/{rec}/auto-match"), json!({}))
        .await
        .json();
    assert_eq!(auto["matched_count"], 1);
    books.finalize(rec).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_refused_match_says_why_in_plain_words(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "match-refusals").await?;
    let day = "2026-11-05";
    let entry = books.post_entry(day, "7000").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "14000").await?;
    let lines = books
        .add_lines(rec, &[(day, "7010.10825"), (day, "7000"), (day, "7000")])
        .await?;

    let other_amount = books.match_line(rec, lines[0], &entry).await;
    assert_eq!(other_amount.status(), 422, "body: {}", other_amount.text());
    assert!(
        other_amount.text().contains("statement line amount (7010.11)"),
        "body: {}",
        other_amount.text()
    );

    books.match_line(rec, lines[1], &entry).await.assert_status(200);
    let taken = books.match_line(rec, lines[2], &entry).await;
    assert_eq!(taken.status(), 422, "body: {}", taken.text());
    assert_eq!(
        taken.json()["message"],
        "This entry is already matched to another statement line"
    );
    Ok(())
}

#[laravel::test]
async fn an_opening_balance_that_differs_from_the_previous_closing_needs_a_reason(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "opening-chain").await?;
    let march = books.balanced(["2026-03-01", "2026-03-31"], "1000", "1500").await?;
    let first = books.finalize(march).await;
    assert_eq!(first.status(), 200, "body: {}", first.text());

    let april = books.balanced(["2026-04-01", "2026-04-30"], "1400", "1600").await?;
    let page = books.get(&format!("reconciliations/{april}")).await.json();
    assert_eq!(d(page["previous_closing_balance"].as_str().unwrap()), d("1500"));
    let refused = books.finalize(april).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert!(refused.text().contains("1500.00"), "body: {}", refused.text());
    let finalize = format!("reconciliations/{april}/finalize");
    books
        .post(&finalize, json!({ "reason": "  " }))
        .await
        .assert_status(422);
    let reason = json!({ "reason": "The bank corrected March" });
    books.post(&finalize, reason).await.assert_status(200);
    let logged: Option<Value> = books
        .run(async move |ws_id, _| {
            db::query!(
                "SELECT metadata FROM activity_logs
                 WHERE workspace_id = {ws_id} AND entity_id = {april} AND action = 'reconciliation.finalized'"
            )
            .scalar()
            .await
        })
        .await?;
    let logged = logged.expect("activity row");
    assert_eq!(logged["opening_balance_reason"], "The bank corrected March");
    assert_eq!(d(logged["previous_closing_balance"].as_str().unwrap()), d("1500"));

    let may = books.balanced(["2026-05-01", "2026-05-31"], "1600", "1700").await?;
    books.finalize(may).await.assert_status(200);

    let reopen = async |id: Uuid| {
        let reopened = books
            .post(
                &format!("reconciliations/{id}/reopen"),
                json!({ "reason": "Correct it" }),
            )
            .await;
        reopened.assert_status(200);
        reopened.json()["warning"].clone()
    };
    let warning = reopen(march).await;
    assert!(
        warning
            .as_str()
            .is_some_and(|text| text.contains("2026-04-01 to 2026-04-30")),
        "warning: {warning}"
    );
    assert_eq!(reopen(may).await, Value::Null);
    Ok(())
}

#[laravel::test]
async fn every_statement_line_is_matched_or_ignored_before_finalizing(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "open-lines").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1000").await?;
    let lines = books
        .add_lines(rec, &[("2026-11-05", "500"), ("2026-11-06", "-500")])
        .await?;

    let refused = books.finalize(rec).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert!(refused.text().contains("2 statement lines"), "body: {}", refused.text());

    for line in lines {
        books
            .post(
                &format!("reconciliations/{rec}/statement-lines/{line}/ignore"),
                json!({ "ignored": true }),
            )
            .await
            .assert_status(200);
    }
    books.finalize(rec).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_bookkeeper_matches_and_an_accountant_finalizes_and_reopens(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "finalize-roles").await?;
    let bookkeeper = books
        .add_member("finalize-bookkeeper@example.com", WorkspaceRole::Bookkeeper)
        .await?;
    let accountant = books
        .add_member("finalize-accountant@example.com", WorkspaceRole::Accountant)
        .await?;
    let entry = books.post_entry("2026-11-05", "500").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1500").await?;
    let line = books.add_lines(rec, &[("2026-11-05", "500")]).await?[0];
    let send = async |user: &User, action: &str, body: Value| {
        app.post(books.url(&format!("reconciliations/{rec}/{action}")))
            .acting_as(user)
            .json(body)
            .await
            .status()
            .as_u16()
    };
    let reason = json!({ "reason": "Late entry" });

    let matched = json!({ "journal_line_ids": [entry.bank_line_id] });
    assert_eq!(
        send(&bookkeeper, &format!("statement-lines/{line}/match"), matched).await,
        200
    );
    assert_eq!(send(&bookkeeper, "finalize", json!({})).await, 403);
    assert_eq!(send(&accountant, "finalize", json!({})).await, 200);
    assert_eq!(send(&bookkeeper, "reopen", reason.clone()).await, 403);
    assert_eq!(send(&accountant, "reopen", reason).await, 200);
    Ok(())
}

#[laravel::test]
async fn a_shared_boundary_day_does_not_join_two_statement_periods(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "boundary-day").await?;
    let january = books.balanced(["2026-01-01", "2026-01-31"], "1000", "1500").await?;
    books.finalize(january).await.assert_status(200);

    let overlapping = books.upload_statement(["2026-01-15", "2026-02-15"], "1500").await;
    assert_eq!(overlapping.status(), 422, "body: {}", overlapping.text());
    assert!(
        overlapping
            .text()
            .contains("finalized reconciliation already exists for this account")
    );

    let february = books.upload_statement(["2026-01-31", "2026-02-28"], "1700").await;
    assert_eq!(february.status(), 200, "body: {}", february.text());
    assert_eq!(february.json()["created"], true);
    let february = february.json()["reconciliation_id"].as_str().unwrap().to_string();
    let show = format!("reconciliations/{february}");
    let opening = async || {
        let page = books.get(&show).await.json();
        d(page["reconciliation"]["beginning_balance"].as_str().unwrap())
    };
    assert_eq!(opening().await, d("1500"));
    for beginning in [json!("1"), Value::Null] {
        app.patch(books.url(&show))
            .acting_as(&books.owner)
            .json(json!({ "beginning_balance": beginning }))
            .await
            .assert_status(200);
    }
    assert_eq!(opening().await, d("1500"));

    // Both periods overlap the upload. The one with the same dates is the statement's own.
    let march = books.start("2026-03-01", "2026-03-31", "0", "0").await?;
    books.start("2026-03-15", "2026-04-15", "0", "0").await?;
    let uploaded = books
        .upload_statement(["2026-03-01", "2026-03-31"], "1500")
        .await
        .json();
    assert_eq!(uploaded["reconciliation_id"], march.to_string());
    assert_eq!(uploaded["created"], false);
    Ok(())
}

#[laravel::test]
async fn each_reconciliation_change_is_in_the_activity_log_with_its_actor(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "recon-activity").await?;
    let accountant = books
        .add_member("activity-accountant@example.com", WorkspaceRole::Accountant)
        .await?;
    let first = books.post_entry("2026-11-05", "100").await?;
    books.post_entry("2026-11-06", "200").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "300").await?;
    let lines = books
        .add_lines(
            rec,
            &[("2026-11-05", "100"), ("2026-11-06", "200"), ("2026-11-07", "50")],
        )
        .await?;
    let line_url =
        |line: Uuid, action: &str| books.url(&format!("reconciliations/{rec}/statement-lines/{line}/{action}"));
    let post = async |url: String, body: Value| {
        let sent = app.post(url).acting_as(&accountant).json(body).await;
        assert!(sent.status().is_success(), "body: {}", sent.text());
    };

    let matched = json!({ "journal_line_ids": [first.bank_line_id] });
    post(line_url(lines[0], "match"), matched).await;
    app.delete(line_url(lines[0], "match"))
        .acting_as(&accountant)
        .await
        .assert_status(200);
    post(line_url(lines[2], "ignore"), json!({ "ignored": true })).await;
    post(line_url(lines[2], "ignore"), json!({ "ignored": false })).await;
    post(books.url(&format!("reconciliations/{rec}/auto-match")), json!({})).await;
    let document = books.url(&format!("reconciliations/{rec}/statement-document"));
    let pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    for filename in ["november.png", "november-2.png"] {
        let file = json!({ "filename": filename, "content_type": "image/png", "data_base64": pixel });
        post(document.clone(), file).await;
    }
    app.delete(format!("{document}?clear_lines=true"))
        .acting_as(&accountant)
        .await
        .assert_status(200);

    let logged = books.logged_actions(rec).await?;
    let actions: Vec<&str> = logged.keys().map(String::as_str).collect();
    assert_eq!(
        actions,
        [
            "reconciliation.auto_matched",
            "reconciliation.document_removed",
            "reconciliation.document_replaced",
            "reconciliation.document_uploaded",
            "reconciliation.ignored",
            "reconciliation.matched",
            "reconciliation.unignored",
            "reconciliation.unmatched",
        ]
    );
    for (actor, _) in logged.values() {
        assert_eq!(*actor, accountant.id as i64);
    }
    let metadata = |action: &str| logged[&format!("reconciliation.{action}")].1.clone();
    assert_eq!(metadata("matched")["statement_line_id"], lines[0].to_string());
    assert_eq!(metadata("unmatched")["removed_matches"], 1);
    assert_eq!(metadata("ignored")["statement_line_id"], lines[2].to_string());
    assert_eq!(metadata("auto_matched")["matched_count"], 2);
    assert_eq!(metadata("document_replaced")["filename"], "november-2.png");
    assert_eq!(metadata("document_removed")["cleared_lines"], 1);
    Ok(())
}

#[laravel::test]
async fn a_new_match_logs_the_entry_that_it_replaces(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "replaced-match").await?;
    let first = books.post_entry("2026-11-05", "100").await?;
    let second = books.post_entry("2026-11-05", "100").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "100").await?;
    let line = books.add_lines(rec, &[("2026-11-05", "100")]).await?[0];
    for entry in [&first, &second] {
        books.match_line(rec, line, entry).await.assert_status(200);
    }

    let logged: Vec<Value> = books
        .run(async move |ws_id, _| {
            db::query!(
                "SELECT metadata FROM activity_logs
                 WHERE workspace_id = {ws_id} AND entity_id = {rec} AND action = 'reconciliation.matched'"
            )
            .select_as()
            .await
        })
        .await?;
    let replaced_by = |entry: &Entry| {
        let entry_line = json!([entry.bank_line_id]);
        let row = logged.iter().find(|row| row["journal_line_ids"] == entry_line);
        row.expect("activity row")["replaced_journal_line_ids"].clone()
    };
    assert_eq!(replaced_by(&first), json!([]));
    assert_eq!(replaced_by(&second), json!([first.bank_line_id]));
    Ok(())
}

#[laravel::test]
async fn open_pages_hear_about_details_documents_and_comments(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "recon-live").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "1000", "1500").await?;
    let broadcasts = broadcast::fake();
    let url = books.url(&format!("reconciliations/{rec}"));

    let patched = app
        .patch(url.as_str())
        .acting_as(&books.owner)
        .json(json!({ "statement_ending_balance": "1600" }))
        .await;
    assert_eq!(patched.status(), 200, "body: {}", patched.text());
    let patched = patched.json()["reconciliation"].clone();
    assert_eq!(patched["statement_start_date"], "2026-11-01");
    assert_eq!(patched["statement_end_date"], "2026-11-30");
    assert_eq!(d(patched["beginning_balance"].as_str().unwrap()), d("1000"));
    assert_eq!(d(patched["statement_ending_balance"].as_str().unwrap()), d("1600"));

    let pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let file = json!({ "filename": "november.png", "content_type": "image/png", "data_base64": pixel });
    books
        .post(&format!("reconciliations/{rec}/statement-document"), file)
        .await
        .assert_status(200);
    app.delete(format!("{url}/statement-document"))
        .acting_as(&books.owner)
        .await
        .assert_status(200);
    let comment = books
        .post(
            &format!("reconciliations/{rec}/comments"),
            json!({ "body": "Ask the bank" }),
        )
        .await;
    comment.assert_status(201);
    let comment = comment.json();
    let comment_id = comment["comment"]["id"].as_str().unwrap();
    let deleted = app
        .delete(format!("{url}/comments/{comment_id}"))
        .acting_as(&books.owner)
        .await;
    assert!(deleted.status().is_success(), "body: {}", deleted.text());

    let actions: Vec<Value> = broadcasts
        .broadcasted::<ReconciliationUpdated>()
        .into_iter()
        .inspect(|event| assert_eq!(event.payload["reconciliation_id"], rec.to_string()))
        .map(|event| event.payload["action"].clone())
        .collect();
    assert_eq!(
        actions,
        [
            "reconfigured",
            "document_uploaded",
            "document_removed",
            "comment_added",
            "comment_deleted",
        ]
    );
    Ok(())
}

#[laravel::test]
async fn an_import_reports_each_line_with_an_empty_field(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "import-gaps").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "300").await?;
    let line = |date: &str, description: &str, amount: &str| json!({ "transaction_date": date, "description": description, "amount": amount });
    let day = "2026-11-05";
    let imported = books
        .post(
            &format!("reconciliations/{rec}/statement-lines"),
            json!({ "lines": [
                line(day, "Deposit", "300"), line(day, "", "-15"), line("", "Interest", "2"), line(day, "Fee", "-10")
            ] }),
        )
        .await;
    assert_eq!(imported.status(), 201, "body: {}", imported.text());
    let imported = imported.json();
    assert_eq!(imported["statement_lines"].as_array().unwrap().len(), 2);
    assert_eq!(
        imported["errors"],
        json!([
            { "index": 1, "message": "Statement line description cannot be empty" },
            { "index": 2, "message": "'' is not a valid date in the form YYYY-MM-DD" },
        ])
    );
    Ok(())
}

#[laravel::test]
async fn a_bank_account_can_change_currency_until_it_has_a_reconciliation(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "bank-currency").await?;
    app.patch(books.url("settings"))
        .acting_as(&books.owner)
        .json(json!({ "functional_currency": "USD" }))
        .await
        .assert_status(200);
    let set_currency = async |currency: &str| {
        app.put(books.url(&format!("financial-accounts/{}", books.fa_id)))
            .acting_as(&books.owner)
            .json(json!({ "name": "Operating account", "currency_code": currency }))
            .await
    };
    assert_eq!(set_currency("XXX").await.status(), 422);
    let changed = set_currency("usd").await;
    assert_eq!(changed.status(), 200, "body: {}", changed.text());
    assert_eq!(changed.json()["financial_account"]["currency_code"], "USD");

    let entry = books.post_entry_in("USD", "USD", None, "2026-11-05", "500").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
    let line = books.add_lines(rec, &[("2026-11-05", "500")]).await?[0];
    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    assert_eq!(
        page["ledger_lines"][0]["journal_line_id"],
        entry.bank_line_id.to_string()
    );
    books.match_line(rec, line, &entry).await.assert_status(200);

    let refused = set_currency("PHP").await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert!(refused.text().contains("currency"), "body: {}", refused.text());
    assert_eq!(set_currency("USD").await.status(), 200);
    Ok(())
}

#[laravel::test]
async fn a_bank_account_keeps_its_currency_while_imported_lines_are_linked_to_it(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "staged-currency").await?;
    let fa_id = books.fa_id;
    books
        .run(async move |ws_id, owner_id| {
            let actor = || IngestionActor::user(owner_id, str::uuid());
            let envelope = NewEnvelope {
                financial_account_id: Some(fa_id),
                ..NewEnvelope::manual(
                    ws_id,
                    SourceChannel::ManualCsv,
                    IngestionTargetKind::LedgerTransactionCandidate,
                    "manual://november".into(),
                    "november".into(),
                    format!("{:064x}", 7),
                    Some(owner_id),
                )
            };
            let envelope = IngestionService::create_envelope(envelope, actor()).await?;
            let item = NewItem {
                workspace_id: ws_id,
                envelope_id: envelope.id,
                row_index: 0,
                external_line_id: None,
                transaction_date: dt("2026-11-03"),
                description: "Client deposit".into(),
                description_normalized: "client deposit".into(),
                reference: None,
                reference_normalized: None,
                strong_reference: None,
                amount: d("500"),
                currency_code: "PHP".into(),
                direction: ItemDirection::Inflow,
                payee_name: None,
                payee_normalized: None,
                confidence: None,
                extraction_id: None,
                page: None,
                bbox: None,
                duplicate_metadata: json!({}),
                raw_payload: None,
            };
            IngestionService::create_item(item, actor()).await
        })
        .await?;

    let account = format!("financial-accounts/{fa_id}");
    let refused = books
        .put(&account, json!({ "name": "Operating account", "currency_code": "USD" }))
        .await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert_eq!(
        refused.json()["message"],
        "Cannot change the currency while imported lines in PHP are linked to this account"
    );
    books
        .put(&account, json!({ "name": "Main account", "currency_code": "PHP" }))
        .await
        .assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_bank_account_can_change_currency_after_its_upload_is_removed(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "removed-currency").await?;
    let upload = json!({
        "ingestion_idempotency_key": "november",
        "filename": "november.csv",
        "csv_content": "date,description,amount\n2026-11-03,Client deposit,500.00\n",
        "date_format": "YYYY-MM-DD",
        "financial_account_id": books.fa_id,
    });
    books.post("ingestion/uploads", upload).await.assert_status(201);
    let account = format!("financial-accounts/{}", books.fa_id);
    let in_dollars = json!({ "name": "Operating account", "currency_code": "USD" });
    books.put(&account, in_dollars.clone()).await.assert_status(422);

    let uploads = books.get("ingestion/envelopes").await.json();
    let upload = uploads["envelopes"][0]["id"].as_str().expect("the upload");
    app.delete(books.url(&format!("ingestion/envelopes/{upload}")))
        .acting_as(&books.owner)
        .await
        .assert_status(200);
    let changed = books.put(&account, in_dollars).await;
    assert_eq!(changed.status(), 200, "body: {}", changed.text());
    assert_eq!(changed.json()["financial_account"]["currency_code"], "USD");
    Ok(())
}

impl Books<'_> {
    /// An inactive bank account on an active ledger account of its own.
    async fn add_inactive_savings(&self) -> laravel::Result<(Uuid, Uuid)> {
        let ledger = self
            .post(
                "accounts",
                json!({ "account_number": "10950", "name": "Old savings", "account_type": "asset" }),
            )
            .await;
        ledger.assert_status(201);
        let savings = self.add_bank_account("10950", "Savings", "bank").await?;
        self.set_active(savings, false).await.assert_status(200);
        Ok((id_of(&ledger.json()["account"]["id"]), savings))
    }

    async fn set_active(&self, financial_account_id: Uuid, is_active: bool) -> TestResponse {
        self.put(
            &format!("financial-accounts/{financial_account_id}"),
            json!({ "name": "Savings", "is_active": is_active }),
        )
        .await
    }

    async fn deactivate_ledger_account(&self, account_id: Uuid) -> laravel::Result<()> {
        self.run(async move |ws_id, _| {
            AccountService::deactivate(ws_id, account_id).await?;
            Ok(())
        })
        .await
    }
}

const INACTIVE_LEDGER_ACCOUNT: &str =
    "The ledger account '10950 Old savings' is not active. Activate it first, or choose another one.";

#[laravel::test]
async fn a_bank_account_is_not_opened_or_activated_on_an_inactive_ledger_account(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "inactive-ledger").await?;
    let (ledger, savings) = books.add_inactive_savings().await?;
    books.set_active(savings, true).await.assert_status(200);
    books.set_active(savings, false).await.assert_status(200);
    books.deactivate_ledger_account(ledger).await?;

    let refused = books.set_active(savings, true).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert_eq!(refused.json()["message"], INACTIVE_LEDGER_ACCOUNT);
    books.set_active(savings, false).await.assert_status(200);

    let opened = books
        .post(
            "financial-accounts",
            json!({ "account_id": ledger, "name": "New savings", "account_kind": "bank" }),
        )
        .await;
    assert_eq!(opened.status(), 422, "body: {}", opened.text());
    assert_eq!(opened.json()["message"], INACTIVE_LEDGER_ACCOUNT);
    Ok(())
}

#[laravel::test]
async fn a_bank_account_is_not_activated_while_a_colleague_deactivates_its_ledger_account(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database("ledger-first", async |books, mut colleague| {
        let (ledger, savings) = books.add_inactive_savings().await?;
        let deactivate = format!("BEGIN; UPDATE accounts SET is_active = FALSE WHERE id = '{ledger}'");
        colleague.batch(&deactivate).await?;

        let (activated, committed) = tokio::join!(books.set_active(savings, true), async {
            wait_for_a_lock_waiter(&mut colleague).await?;
            Ok::<_, laravel::Error>(colleague.batch("COMMIT").await?)
        });
        committed?;
        assert_eq!(activated.status(), 422, "body: {}", activated.text());
        assert_eq!(activated.json()["message"], INACTIVE_LEDGER_ACCOUNT);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_ledger_account_is_not_deactivated_until_the_activation_of_its_bank_account_is_saved(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database("bank-first", async |books, mut colleague| {
        let (ledger, savings) = books.add_inactive_savings().await?;
        let (activated_tx, activated) = oneshot::channel::<()>();
        let (save, saved) = oneshot::channel::<()>();
        let activation = books.run(async move |ws_id, _| {
            let input = UpdateFinancialAccountInput {
                account_id: None,
                name: "Savings".into(),
                institution_name: None,
                account_mask: None,
                currency_code: None,
                is_active: Some(true),
            };
            FinancialAccountService::update(ws_id, savings, input).await?;
            let _ = activated_tx.send(());
            let _ = saved.await;
            Ok(())
        });
        let deactivation = async {
            let _ = activated.await;
            books.deactivate_ledger_account(ledger).await
        };
        let (activation, deactivation, waited) = tokio::join!(activation, deactivation, async move {
            wait_for_a_lock_waiter(&mut colleague).await?;
            let _ = save.send(());
            Ok::<_, laravel::Error>(())
        });
        waited?;
        activation?;
        let refusal = deactivation.expect_err("the bank account is active now").to_string();
        assert!(refusal.contains("'Savings' uses this account"), "{refusal}");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn finalizing_locks_the_matched_entries_in_the_order_of_their_ids(_app: Application) -> laravel::Result<()> {
    in_own_database("finalize-order", async |books, mut colleague| {
        let mut entries = [
            books.post_entry("2026-11-05", "100").await?,
            books.post_entry("2026-11-06", "200").await?,
        ];
        entries.sort_by_key(|entry| entry.id);
        let [first, last] = &entries;
        let rec = books.start("2026-11-01", "2026-11-30", "0", "300").await?;
        let page = books.get(&format!("reconciliations/{rec}")).await.json();
        for entry in [last, first] {
            let ledger_lines = page["ledger_lines"].as_array().unwrap();
            let ledger_line = ledger_lines
                .iter()
                .find(|line| line["journal_line_id"] == entry.bank_line_id.to_string());
            let ledger_line = ledger_line.expect("the entry's line");
            let (date, amount) = (&ledger_line["entry_date"], &ledger_line["signed_amount"]);
            let line = books
                .add_lines(rec, &[(date.as_str().unwrap(), amount.as_str().unwrap())])
                .await?[0];
            books.match_line(rec, line, entry).await.assert_status(200);
        }

        let hold_first = format!(
            "BEGIN; SELECT id FROM journal_headers WHERE id = '{}' FOR UPDATE",
            first.id
        );
        colleague.batch(&hold_first).await?;
        let (finalized, committed) = tokio::join!(books.finalize(rec), async {
            wait_for_a_lock_waiter(&mut colleague).await?;
            let last_is_free = format!(
                "SELECT id FROM journal_headers WHERE id = '{}' FOR UPDATE NOWAIT",
                last.id
            );
            colleague.batch(&last_is_free).await?;
            Ok::<_, laravel::Error>(colleague.batch("COMMIT").await?)
        });
        committed?;
        assert_eq!(finalized.status(), 200, "body: {}", finalized.text());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_document_is_not_removed_while_a_colleague_imports_a_statement(_app: Application) -> laravel::Result<()> {
    in_own_database("remove-import", async |books, mut colleague| {
        let rec = books.start("2026-11-01", "2026-11-30", "1000", "1300").await?;
        let extraction = books.store_reading(november_reading()).await?;
        let import = format!(
            "BEGIN;
             SELECT id FROM reconciliations WHERE id = '{rec}' FOR UPDATE;
             UPDATE statement_extractions SET reconciliation_id = '{rec}' WHERE id = '{extraction}'"
        );
        colleague.batch(&import).await?;

        let (removed, committed) = tokio::join!(books.remove_document(rec, true), async {
            wait_for_a_lock_waiter(&mut colleague).await?;
            Ok::<_, laravel::Error>(colleague.batch("COMMIT").await?)
        });
        committed?;
        assert_eq!(removed.status(), 422, "body: {}", removed.text());
        assert_eq!(
            removed.json()["message"],
            "Someone else imported a statement here at the same moment. Try again."
        );

        books.remove_document(rec, true).await.assert_status(200);
        let linked: i64 =
            query_scalar("SELECT COUNT(*) FROM statement_extractions WHERE reconciliation_id IS NOT NULL")
                .fetch_one(&mut colleague)
                .await?;
        assert_eq!(linked, 0);
        Ok(())
    })
    .await
}

fn app_without_debug() -> Application {
    app::testing::configure().with_envs([("APP_DEBUG", "false")]).create()
}

#[laravel::test(app = app_without_debug)]
async fn a_database_failure_goes_to_the_log_and_a_refusal_to_the_person(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "database-failure").await?;
    let start = async |start: &str, ending: &str| {
        let body = json!({
            "financial_account_id": books.fa_id,
            "statement_start_date": start,
            "statement_end_date": "2026-11-30",
            "statement_ending_balance": ending,
        });
        books.post("reconciliations", body).await
    };

    let failed = start("2026-11-01", "1000000000000").await;
    assert_eq!(failed.status(), 500, "body: {}", failed.text());
    failed.assert_reported::<DatabaseError>();
    assert_eq!(failed.json()["message"], "Server Error");

    let refused = start("2026-12-01", "1000").await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    refused.assert_nothing_reported();
    assert!(refused.text().contains("start"), "body: {}", refused.text());
    Ok(())
}

#[laravel::test]
async fn a_bank_account_opened_during_a_change_of_the_functional_currency_follows_it(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database("follows-currency", async |books, mut colleague| {
        let ws_id = books.ws_id;
        let account_id = books.run(async |ws_id, _| account_id(ws_id, "10100").await).await?;
        // As when the functional currency changes: the business is locked, and then its accounts.
        let lock_business = format!("BEGIN; SELECT id FROM workspaces WHERE id = '{ws_id}' FOR UPDATE");
        colleague.batch(&lock_business).await?;
        let change_currency = format!(
            "UPDATE accounts SET currency_code = 'USD' WHERE workspace_id = '{ws_id}';
             UPDATE workspaces SET functional_currency = 'USD' WHERE id = '{ws_id}'"
        );
        let bank = json!({ "account_id": account_id, "name": "Savings", "account_kind": "bank" });
        let (opened, changed) = tokio::join!(
            books.post("financial-accounts", bank),
            finish_once_waited_for(&mut colleague, 1, &change_currency),
        );
        changed?;
        assert_eq!(opened.status(), 201, "body: {}", opened.text());
        assert_eq!(opened.json()["financial_account"]["currency_code"], "USD");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_match_waits_for_a_colleague_who_is_voiding_its_entry(_app: Application) -> laravel::Result<()> {
    in_own_database("void-first", async |books, mut colleague| {
        let entry = books.post_entry("2026-11-05", "500").await?;
        let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
        let line = books.add_lines(rec, &[("2026-11-05", "500")]).await?[0];
        let void = format!(
            "BEGIN; UPDATE journal_headers SET status = 'void', voided_at = now(), voided_by = {} WHERE id = '{}'",
            books.owner.id, entry.id
        );
        colleague.batch(&void).await?;

        let (matched, committed) = tokio::join!(
            books.match_line(rec, line, &entry),
            finish_once_waited_for(&mut colleague, 1, "SELECT 1")
        );
        committed?;
        assert_eq!(matched.status(), 422, "body: {}", matched.text());
        assert_eq!(matched.json()["message"], "Only posted journal lines can be reconciled");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_entry_is_voided_after_the_match_that_a_colleague_is_saving(_app: Application) -> laravel::Result<()> {
    in_own_database("match-first", async |books, mut colleague| {
        let entry = books.post_entry("2026-11-05", "500").await?;
        let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
        let line = books.add_lines(rec, &[("2026-11-05", "500")]).await?[0];
        // The new match refers to this line, so it is held back just before it is saved.
        let hold_line = format!(
            "BEGIN; SELECT id FROM journal_lines WHERE id = '{}' FOR UPDATE",
            entry.bank_line_id
        );
        colleague.batch(&hold_line).await?;

        let (matched, voided) = tokio::join!(books.match_line(rec, line, &entry), async {
            wait_for_a_lock_waiter(&mut colleague).await?;
            let void = format!("transactions/{}/void", entry.id);
            let (voided, committed) = tokio::join!(
                books.post(&void, json!({})),
                finish_once_waited_for(&mut colleague, 2, "SELECT 1")
            );
            committed?;
            Ok::<_, laravel::Error>(voided)
        });
        assert_eq!(matched.status(), 200, "body: {}", matched.text());
        let voided = voided?;
        assert_eq!(voided.status(), 200, "body: {}", voided.text());
        let page = books.get(&format!("reconciliations/{rec}")).await;
        assert_eq!(page.status(), 200, "body: {}", page.text());
        assert_eq!(page.json()["matches"][0]["entry_status"], "void");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn matching_locks_the_entries_in_the_order_of_their_ids(_app: Application) -> laravel::Result<()> {
    in_own_database("match-order", async |books, mut colleague| {
        let day = "2026-11-05";
        let mut entries = [books.post_entry(day, "100").await?, books.post_entry(day, "100").await?];
        entries.sort_by_key(|entry| entry.id);
        let [first, last] = &entries;
        let rec = books.start("2026-11-01", "2026-11-30", "0", "200").await?;
        let lines = books
            .add_lines(rec, &[(day, "200"), (day, "100"), (day, "100")])
            .await?;
        let split = (
            format!("reconciliations/{rec}/statement-lines/{}/match", lines[0]),
            json!({ "journal_line_ids": [last.bank_line_id, first.bank_line_id] }),
        );
        let pair =
            |line: Uuid, entry: &Entry| json!({ "statement_line_id": line, "journal_line_id": entry.bank_line_id });
        let pairs = (
            format!("reconciliations/{rec}/auto-match"),
            json!({ "pairs": [pair(lines[1], last), pair(lines[2], first)] }),
        );
        for (path, body) in [split, pairs] {
            let hold_first = format!(
                "BEGIN; SELECT id FROM journal_headers WHERE id = '{}' FOR UPDATE",
                first.id
            );
            colleague.batch(&hold_first).await?;
            let last_is_free = format!(
                "SELECT id FROM journal_headers WHERE id = '{}' FOR UPDATE NOWAIT",
                last.id
            );
            let (matched, committed) = tokio::join!(
                books.post(&path, body),
                finish_once_waited_for(&mut colleague, 1, &last_is_free)
            );
            committed?;
            assert_eq!(matched.status(), 200, "body: {}", matched.text());
            books.unmatch_line(rec, lines[0]).await.assert_status(200);
        }
        Ok(())
    })
    .await
}

/// Locks an entry, as someone does who corrects it.
fn hold_entry(entry: &Entry) -> String {
    format!(
        "BEGIN; SELECT id FROM journal_headers WHERE id = '{}' FOR UPDATE",
        entry.id
    )
}

/// Moves the match of an entry to the one that replaces it.
fn move_match(from: &Entry, to: &Entry) -> String {
    format!(
        "UPDATE reconciliation_matches SET journal_line_id = '{}' WHERE journal_line_id = '{}'",
        to.bank_line_id, from.bank_line_id
    )
}

/// Runs `last_words` in the open transaction of this colleague and commits it, once a request waits for that colleague.
async fn finish_once_in_the_way(colleague: &mut PgConnection, last_words: &str) -> laravel::Result<()> {
    for _ in 0..500 {
        colleague.batch("SELECT pg_stat_clear_snapshot()").await?;
        let waiting: i64 = query_scalar(
            "SELECT COUNT(*) FROM pg_stat_activity
             WHERE datname = current_database() AND pg_backend_pid() = ANY(pg_blocking_pids(pid))",
        )
        .fetch_one(colleague)
        .await?;
        if waiting > 0 {
            colleague.batch(last_words).await?;
            return Ok(colleague.batch("COMMIT").await?);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    colleague.batch("ROLLBACK").await?;
    Err(laravel::Error::msg("no request waited for this colleague"))
}

async fn another_colleague(colleague: &mut PgConnection) -> laravel::Result<PgConnection> {
    let database: String = query_scalar("SELECT current_database()::text")
        .fetch_one(colleague)
        .await?;
    Ok(PgConnection::connect(&external_database::database_url(&database)?).await?)
}

#[laravel::test]
async fn finalizing_waits_for_the_entry_that_a_match_moves_to(_app: Application) -> laravel::Result<()> {
    in_own_database("finalize-moved", async |books, mut correcting| {
        let mut voiding = another_colleague(&mut correcting).await?;
        let day = "2026-11-05";
        let (original, corrected) = (books.post_entry(day, "500").await?, books.post_entry(day, "500").await?);
        let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
        let line = books.add_lines(rec, &[(day, "500")]).await?[0];
        books.match_line(rec, line, &original).await.assert_status(200);
        correcting.batch(&hold_entry(&original)).await?;
        voiding.batch(&hold_entry(&corrected)).await?;
        let void = format!(
            "UPDATE journal_headers SET status = 'void', voided_at = now(), voided_by = {} WHERE id = '{}'",
            books.owner.id, corrected.id
        );

        let (finalized, voided) = tokio::join!(books.finalize(rec), async {
            finish_once_in_the_way(&mut correcting, &move_match(&original, &corrected)).await?;
            finish_once_in_the_way(&mut voiding, &void).await
        });
        assert_eq!(finalized.status(), 422, "body: {}", finalized.text());
        assert!(finalized.text().contains("non-posted journal line"));
        voided?;
        let page = books.get(&format!("reconciliations/{rec}")).await.json();
        assert_eq!(page["reconciliation"]["status"], "in_progress");
        Ok(())
    })
    .await
}

#[laravel::test]
async fn finalizing_is_refused_while_a_match_keeps_moving(_app: Application) -> laravel::Result<()> {
    in_own_database("finalize-moving", async |books, mut first| {
        let mut colleagues = [
            another_colleague(&mut first).await?,
            another_colleague(&mut first).await?,
        ];
        let day = "2026-11-05";
        let mut entries = Vec::new();
        for _ in 0..4 {
            entries.push(books.post_entry(day, "500").await?);
        }
        let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
        let line = books.add_lines(rec, &[(day, "500")]).await?[0];
        books.match_line(rec, line, &entries[0]).await.assert_status(200);
        first.batch(&hold_entry(&entries[0])).await?;
        for (colleague, entry) in colleagues.iter_mut().zip(&entries[1..]) {
            colleague.batch(&hold_entry(entry)).await?;
        }

        let (finalized, moved) = tokio::join!(books.finalize(rec), async {
            finish_once_in_the_way(&mut first, &move_match(&entries[0], &entries[1])).await?;
            for (colleague, pair) in colleagues.iter_mut().zip(entries[1..].windows(2)) {
                finish_once_in_the_way(colleague, &move_match(&pair[0], &pair[1])).await?;
            }
            Ok::<_, laravel::Error>(())
        });
        assert_eq!(finalized.status(), 409, "body: {}", finalized.text());
        assert_eq!(
            finalized.json()["message"],
            "Someone else is correcting a matched entry at the same moment. Try again."
        );
        moved?;
        books.finalize(rec).await.assert_status(200);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_entry_after_the_end_of_the_statement_keeps_the_reconciliation_open(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "late-entry").await?;
    let day = "2026-11-28";
    let late = books.post_entry(day, "500").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
    let line = books.add_lines(rec, &[(day, "500")]).await?[0];
    books.match_line(rec, line, &late).await.assert_status(200);
    let late_id = late.id;
    let number: String = with_admin_context(async move || {
        db::query!("UPDATE reconciliations SET statement_end_date = '2026-11-20' WHERE id = {rec}")
            .update()
            .await?;
        db::query!("SELECT entry_number FROM journal_headers WHERE id = {late_id}")
            .scalar()
            .await
    })
    .await?
    .expect("entry number");

    let refused = books.finalize(rec).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert_eq!(
        refused.json()["message"],
        format!("Entry {number} is dated 2026-11-28, after the end of the statement (2026-11-20). Unmatch it first.")
    );
    Ok(())
}

#[laravel::test]
async fn a_new_end_date_waits_for_the_correction_of_a_matched_entry(_app: Application) -> laravel::Result<()> {
    in_own_database("earlier-end", async |books, mut colleague| {
        let day = "2026-11-05";
        let original = books.post_entry(day, "500").await?;
        let corrected = books.post_entry("2026-11-28", "500").await?;
        let rec = books.start("2026-11-01", "2026-11-30", "0", "500").await?;
        let line = books.add_lines(rec, &[(day, "500")]).await?[0];
        books.match_line(rec, line, &original).await.assert_status(200);
        colleague.batch(&hold_entry(&original)).await?;

        let path = books.url(&format!("reconciliations/{rec}"));
        let reconfigure = async || {
            let body = json!({ "statement_end_date": "2026-11-20" });
            books.app.patch(&path).acting_as(&books.owner).json(body).await
        };
        let move_match = move_match(&original, &corrected);
        let (reconfigured, moved) = tokio::join!(reconfigure(), finish_once_in_the_way(&mut colleague, &move_match),);
        assert_eq!(reconfigured.status(), 422, "body: {}", reconfigured.text());
        assert!(reconfigured.text().contains("unmatch later entries first"));
        moved?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn releasing_a_match_locks_its_entries_in_the_order_of_their_ids(_app: Application) -> laravel::Result<()> {
    in_own_database("release-order", async |books, mut colleague| {
        let day = "2026-11-05";
        let mut entries = [books.post_entry(day, "100").await?, books.post_entry(day, "100").await?];
        entries.sort_by_key(|entry| entry.id);
        let [first, last] = &entries;
        let other = books.post_entry(day, "200").await?;
        let rec = books.start("2026-11-01", "2026-11-30", "0", "200").await?;
        let line = books.add_lines(rec, &[(day, "200")]).await?[0];
        let line_path = format!("reconciliations/{rec}/statement-lines/{line}");
        let split = json!({ "journal_line_ids": [last.bank_line_id, first.bank_line_id] });
        let nothing_else_is_locked = format!(
            "SELECT id FROM journal_headers WHERE id = '{}' FOR UPDATE NOWAIT;
             SELECT id FROM reconciliation_matches WHERE statement_line_id = '{line}' FOR UPDATE NOWAIT",
            last.id
        );
        for release in ["unmatch", "ignore", "match another entry"] {
            books
                .post(&format!("{line_path}/match"), split.clone())
                .await
                .assert_status(200);
            colleague.batch(&hold_entry(first)).await?;
            let (released, committed) = tokio::join!(
                async {
                    match release {
                        "unmatch" => books.unmatch_line(rec, line).await,
                        "ignore" => {
                            books
                                .post(&format!("{line_path}/ignore"), json!({ "ignored": true }))
                                .await
                        }
                        _ => books.match_line(rec, line, &other).await,
                    }
                },
                finish_once_in_the_way(&mut colleague, &nothing_else_is_locked)
            );
            assert_eq!(released.status(), 200, "{release}: {}", released.text());
            committed.map_err(|error| laravel::Error::msg(format!("{release}: {error}")))?;
            books
                .post(&format!("{line_path}/ignore"), json!({ "ignored": false }))
                .await
                .assert_status(200);
        }
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_cancelled_reconciliation_frees_its_lines_and_the_month_can_be_started_again(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "cancel-restart").await?;
    let deposit = books.post_entry("2026-11-03", "500").await?;
    let bill = books.post_entry("2026-11-12", "-200").await?;
    let november = ["2026-11-01", "2026-11-30"];
    let extraction = books.store_reading_of_file(november_reading(), "november").await?;
    let first = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(first.status(), 200, "body: {}", first.text());
    let rec = id_of(&first.json()["reconciliation_id"]);
    let show = format!("reconciliations/{rec}");
    let line = id_of(&books.get(&show).await.json()["statement_lines"][0]["id"]);
    let entry_page = format!("transactions/{}", deposit.id);
    let entry_before = books.get(&entry_page).await.json();
    books.match_line(rec, line, &deposit).await.assert_status(200);

    let cancelled = books.cancel(rec).await;
    assert_eq!(cancelled.status(), 200, "body: {}", cancelled.text());
    let cancelled = &cancelled.json()["reconciliation"];
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["cancelled_by"], books.owner.id);
    assert!(cancelled["cancelled_at"].is_string());

    let page = books.get(&show).await.json();
    assert_eq!(page["cancelled_by_name"], books.owner.name);
    assert_eq!(page["statement_lines"].as_array().unwrap().len(), 2);
    for empty in [
        "matches",
        "ledger_lines",
        "match_suggestions",
        "exceptions",
        "statement_proof_pages",
    ] {
        assert_eq!(page[empty], json!([]), "{empty}");
    }
    assert_eq!(page["statement_page_count"], 0);
    assert!(page["statement_document_url"].is_null());
    assert_eq!(books.reconciliations().await[0]["status"], "cancelled");
    let logged = books.logged_actions(rec).await?;
    let (actor, metadata) = &logged["reconciliation.cancelled"];
    assert_eq!(*actor, books.owner.id as i64);
    assert_eq!(metadata["removed_matches"], 1);
    assert_eq!(books.get(&entry_page).await.json(), entry_before);

    books.store_file_of_reading(extraction, "november").await?;
    let second = books.commit_reading(extraction, books.fa_id, november).await;
    assert_eq!(second.status(), 200, "body: {}", second.text());
    let second = second.json();
    assert_eq!(second["created"], true);
    let again = id_of(&second["reconciliation_id"]);
    assert_ne!(again, rec);
    let page = books.get(&format!("reconciliations/{again}")).await.json();
    assert_eq!(page["statement_page_count"], 1);
    assert_eq!(offered_lines(&page).len(), 2);
    for (line, entry) in [(0, &deposit), (1, &bill)] {
        let line = id_of(&page["statement_lines"][line]["id"]);
        books.match_line(again, line, entry).await.assert_status(200);
    }
    books.finalize(again).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_cancelled_reconciliation_can_only_be_read(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "cancel-read").await?;
    let entry = books.post_entry("2026-11-05", "100").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "100").await?;
    let line = books.add_lines(rec, &[("2026-11-05", "100")]).await?[0];
    let url = format!("reconciliations/{rec}");
    let note = json!({ "body": "Started by mistake" });
    let kept = books.post(&format!("{url}/comments"), note.clone()).await;
    assert_eq!(kept.status(), 201, "body: {}", kept.text());
    let kept = id_of(&books.get(&url).await.json()["comments"][0]["id"]);
    books.cancel(rec).await.assert_status(200);

    let pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let picture = json!({ "filename": "november.png", "content_type": "image/png", "data_base64": pixel });
    let lines = json!({ "lines": [{ "transaction_date": "2026-11-06", "description": "Fee", "amount": "-5" }] });
    let refusals = [
        books.cancel(rec).await,
        books.finalize(rec).await,
        books.post(&format!("{url}/reopen"), json!({ "reason": "Again" })).await,
        books.match_line(rec, line, &entry).await,
        books.unmatch_line(rec, line).await,
        books
            .post(
                &format!("{url}/statement-lines/{line}/ignore"),
                json!({ "ignored": true }),
            )
            .await,
        books.post(&format!("{url}/statement-lines"), lines).await,
        books.post(&format!("{url}/auto-match"), json!({})).await,
        books.post(&format!("{url}/statement-document"), picture).await,
        books.remove_document(rec, true).await,
        books.post(&format!("{url}/comments"), note).await,
        app.delete(books.url(&format!("{url}/comments/{kept}")))
            .acting_as(&books.owner)
            .await,
        app.patch(books.url(&url))
            .acting_as(&books.owner)
            .json(json!({ "statement_ending_balance": "50" }))
            .await,
    ];
    for (index, refused) in refusals.iter().enumerate() {
        assert_eq!(refused.status(), 422, "request {index}: {}", refused.text());
    }
    let page = books.get(&url).await.json();
    assert_eq!(page["statement_lines"].as_array().unwrap().len(), 1);
    assert_eq!(page["comments"].as_array().unwrap().len(), 1);
    Ok(())
}

#[laravel::test]
async fn only_an_open_reconciliation_is_cancelled_by_somebody_who_may_finalize_it(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "cancel-roles").await?;
    let finalized = books.balanced(["2026-10-01", "2026-10-31"], "0", "100").await?;
    books.finalize(finalized).await.assert_status(200);
    let refused = books.cancel(finalized).await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert_eq!(
        refused.json()["message"],
        "Only in-progress reconciliations can be cancelled"
    );

    let rec = books.start("2026-11-01", "2026-11-30", "100", "100").await?;
    let url = books.url(&format!("reconciliations/{rec}/cancel"));
    for (role, status) in [
        (WorkspaceRole::Viewer, 403),
        (WorkspaceRole::Bookkeeper, 403),
        (WorkspaceRole::Accountant, 200),
    ] {
        let member = books
            .add_member(&format!("cancel-{}@example.com", role.as_str()), role)
            .await?;
        let sent = app.post(url.clone()).acting_as(&member).json(json!({})).await;
        assert_eq!(sent.status(), status, "{}: {}", role.as_str(), sent.text());
    }

    // The next opening balance still follows the finalized month.
    let next = books.start("2026-11-01", "2026-11-30", "100", "100").await?;
    let page = books.get(&format!("reconciliations/{next}")).await.json();
    assert_eq!(d(page["previous_closing_balance"].as_str().unwrap()), d("100"));
    Ok(())
}

#[laravel::test]
async fn a_bank_account_can_change_currency_when_its_only_reconciliation_is_cancelled(
    app: Application,
) -> laravel::Result<()> {
    let books = Books::open(&app, "cancel-currency").await?;
    let rec = books.start("2026-11-01", "2026-11-30", "0", "0").await?;
    let account = format!("financial-accounts/{}", books.fa_id);
    let in_dollars = json!({ "name": "Operating account", "currency_code": "USD" });
    books.put(&account, in_dollars.clone()).await.assert_status(422);
    books.cancel(rec).await.assert_status(200);
    books.put(&account, in_dollars).await.assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_cancellation_and_another_decision_at_the_same_moment_end_in_one_result(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database("cancel-race", async |books, mut colleague| {
        for (start, end, decision) in [
            ("2026-10-01", "2026-10-31", "cancel"),
            ("2026-11-01", "2026-11-30", "finalize"),
        ] {
            let entry = books.post_entry(start, "100").await?;
            let rec = books.start(start, end, "0", "100").await?;
            let line = books.add_lines(rec, &[(start, "100")]).await?[0];
            books.match_line(rec, line, &entry).await.assert_status(200);

            let hold = format!("BEGIN; SELECT id FROM reconciliations WHERE id = '{rec}' FOR UPDATE");
            colleague.batch(&hold).await?;
            let decided = format!("reconciliations/{rec}/{decision}");
            let (cancelled, other, released) =
                tokio::join!(books.cancel(rec), books.post(&decided, json!({})), async {
                    wait_for_lock_waiters(&mut colleague, 2).await?;
                    Ok::<_, laravel::Error>(colleague.batch("COMMIT").await?)
                });
            released?;
            let mut statuses = [cancelled.status().as_u16(), other.status().as_u16()];
            statuses.sort_unstable();
            assert_eq!(statuses, [200, 422], "{} {}", cancelled.text(), other.text());

            let page = books.get(&format!("reconciliations/{rec}")).await.json();
            let was_finalized = decision == "finalize" && other.status() == 200;
            let expected = if was_finalized { "completed" } else { "cancelled" };
            assert_eq!(page["reconciliation"]["status"], expected);
            assert_eq!(page["matches"].as_array().unwrap().len(), usize::from(was_finalized));
            let logged = books.logged_actions(rec).await?;
            assert_ne!(
                logged.contains_key("reconciliation.cancelled"),
                logged.contains_key("reconciliation.finalized")
            );
        }
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_payee_with_an_accent_matches_the_plain_name_on_the_statement(app: Application) -> laravel::Result<()> {
    let books = Books::open(&app, "plain-names").await?;
    let party = books
        .post("parties", json!({ "name": "Peña", "party_type": "customer" }))
        .await;
    party.assert_status(201);
    let party_id = id_of(&party.json()["party"]["id"]);
    let (bank, offset) = (books.bank_account_id, books.offset_account_id);
    let sent = books
        .post(
            "transactions",
            json!({
                "entry_date": "2026-11-05",
                "transaction_type": "journal",
                "description": "Deposit",
                "party_id": party_id,
                "post": true,
                "lines": [
                    { "account_id": bank, "debit": "900", "credit": "0" },
                    { "account_id": offset, "debit": "0", "credit": "900" },
                ],
            }),
        )
        .await;
    assert_eq!(sent.status(), 201, "body: {}", sent.text());

    let rec = books.start("2026-11-01", "2026-11-30", "0", "900").await?;
    books
        .run(async move |ws_id, _| {
            let line = StatementLineInput {
                transaction_date: dt("2026-11-07"),
                description: "INSTAPAY PENA".into(),
                reference: None,
                amount: d("900"),
                external_id: None,
                bbox: None,
                page: None,
            };
            ReconciliationService::add_statement_lines(ws_id, rec, vec![line]).await
        })
        .await?;
    let page = books.get(&format!("reconciliations/{rec}")).await.json();
    let suggestion = &page["match_suggestions"][0];
    let reasons = suggestion["reasons"].as_array().expect("reasons");
    assert!(
        reasons.iter().any(|reason| reason["label"] == "Payee matches Peña"),
        "{suggestion}"
    );
    assert_eq!(suggestion["exact_match"], true);
    Ok(())
}
