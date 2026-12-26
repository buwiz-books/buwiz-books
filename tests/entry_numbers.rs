use app::accounting::JournalService;
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

const SLUG: &str = "numbers-co";

struct Books {
    app: Application,
    owner: User,
    ws_id: Uuid,
}

impl Books {
    async fn open(app: Application) -> laravel::Result<Self> {
        let password = Password::from("Numbers!2026");
        let owner = create!(User {
            name: "Ana Reyes",
            email: "numbers@example.com",
            email_verified_at: laravel::now(),
            password: &password,
        })
        .await?;
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": "Numbers Co",
                "slug": SLUG,
                "functional_currency": "PHP",
                "coa_preset": "philippines_smb",
            }))
            .await;
        created.assert_status(201);
        let ws_id = id_of(&created.json()["workspace"]["id"]);
        Ok(Self { app, owner, ws_id })
    }

    async fn send(&self, path: &str, body: Value) -> Value {
        let response = self
            .app
            .post(format!("/w/{SLUG}/transactions{path}"))
            .acting_as(&self.owner)
            .json(body)
            .await;
        assert!(response.status().is_success(), "{path}: {}", response.text());
        response.json()
    }

    async fn account(&self, number: &str) -> laravel::Result<Uuid> {
        let ws_id = self.ws_id;
        let id = db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
            .scalar()
            .await?;
        Ok(id.expect("an account of the preset"))
    }

    async fn rent(&self, post: bool) -> laravel::Result<Value> {
        Ok(json!({
            "entry_date": "2026-12-01",
            "transaction_type": "journal",
            "description": "Rent",
            "post": post,
            "lines": [
                { "account_id": self.account("60200").await?, "debit": "100", "credit": "0" },
                { "account_id": self.account("10200").await?, "debit": "0", "credit": "100" },
            ],
        }))
    }

    async fn save_rent(&self, post: bool) -> laravel::Result<Value> {
        let saved = self.send("", self.rent(post).await?).await;
        Ok(saved["transaction"]["header"].clone())
    }

    async fn post(&self, draft: &Value) -> Value {
        let id = draft["id"].as_str().expect("an ID");
        self.send(&format!("/{id}/post"), json!({})).await["transaction"]["header"].clone()
    }
}

fn id_of(value: &Value) -> Uuid {
    value.as_str().expect("an ID").parse().expect("a UUID")
}

#[laravel::test]
async fn a_deleted_draft_leaves_no_hole_in_the_numbers(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let (deleted, kept) = (books.save_rent(false).await?, books.save_rent(false).await?);
    assert_eq!([&deleted["entry_number"], &kept["entry_number"]], [&Value::Null; 2]);

    let id = deleted["id"].as_str().expect("an ID");
    let gone = books
        .app
        .delete(format!("/w/{SLUG}/transactions/{id}"))
        .acting_as(&books.owner)
        .json(json!({}))
        .await;
    assert!(gone.status().is_success(), "{}", gone.text());

    assert_eq!(books.save_rent(true).await?["entry_number"], "JE-000001");
    assert_eq!(books.post(&kept).await["entry_number"], "JE-000002");
    Ok(())
}

#[laravel::test]
async fn a_post_that_fails_gives_its_number_back(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let draft = books.save_rent(false).await?;
    let (ws_id, owner_id, draft_id) = (books.ws_id, books.owner.id as i64, id_of(&draft["id"]));

    let failed = with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
        let posted = JournalService::post_draft(ws_id, owner_id, draft_id).await?;
        assert_eq!(posted.header.entry_number.as_deref(), Some("JE-000001"));
        Err::<(), _>(laravel::Error::msg("the request fails after the entry was posted"))
    })
    .await;
    assert!(failed.is_err());
    let still_a_draft: Option<bool> =
        db::query!("SELECT status = 'draft' AND entry_number IS NULL FROM journal_headers WHERE id = {draft_id}")
            .scalar()
            .await?;
    assert_eq!(still_a_draft, Some(true));

    assert_eq!(books.save_rent(true).await?["entry_number"], "JE-000001");
    assert_eq!(books.post(&draft).await["entry_number"], "JE-000002");
    Ok(())
}

#[laravel::test]
async fn a_draft_has_no_number_however_it_was_made(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let (bank, cash) = (books.account("10200").await?, books.account("10100").await?);
    let journal = books.rent(false).await?;
    let mut transfer = journal.clone();
    transfer["transaction_type"] = json!("transfer");
    transfer["lines"][0]["account_id"] = json!(cash);
    books.send("", journal.clone()).await;
    books.send("/batch", json!({ "entries": [journal, transfer] })).await;
    let imported = books
        .send(
            "/import/bank/commit",
            json!({
                "bank_account_id": bank,
                "default_category_id": books.account("60200").await?,
                "date_format": "YYYY-MM-DD",
                "post": false,
                "rows": [{ "row": 1, "date": "2026-12-03", "amount": "-75.00", "description": "Water" }],
            }),
        )
        .await;
    assert_eq!(imported["results"][0]["journal_status"], "draft", "{imported}");
    assert_eq!(imported["results"][0]["entry_number"], Value::Null, "{imported}");
    let line = |row: i32, number: &str, debit: &str, credit: &str| {
        json!({
            "row": row, "reference_number": "OLD-77", "date": "2026-12-04", "category_number": number,
            "debit": debit, "credit": credit, "description": "Power",
        })
    };
    let rows = json!([line(2, "60200", "50.00", ""), line(3, "10200", "", "50.00")]);
    let journals = json!({ "date_format": "YYYY-MM-DD", "post": false, "rows": rows });
    let imported = books.send("/import/journals/commit", journals).await;
    assert_eq!(imported["results"][0]["journal_status"], "draft", "{imported}");

    let (drafts, numbered): (i64, i64) =
        db::query!("SELECT COUNT(*) FILTER (WHERE status = 'draft'), COUNT(entry_number) FROM journal_headers")
            .select_one_as()
            .await?
            .expect("counts");
    assert_eq!((drafts, numbered), (5, 0));
    let taken: Option<i64> = db::query!("SELECT COUNT(*) FROM number_sequences").scalar().await?;
    assert_eq!(taken, Some(0));

    // The number of the other system stays with the entry as its reference.
    let posted = books.post(&json!({ "id": imported["results"][0]["journal_id"] })).await;
    assert_eq!(
        (&posted["entry_number"], &posted["reference"]),
        (&json!("JE-000001"), &json!("OLD-77"))
    );
    Ok(())
}

#[laravel::test]
async fn an_entry_keeps_the_number_it_got_when_it_was_posted(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let (posted, draft) = (books.save_rent(true).await?, books.save_rent(false).await?);
    let (posted_id, draft_id) = (id_of(&posted["id"]), id_of(&draft["id"]));

    let renumbered = db::query!("UPDATE journal_headers SET entry_number = 'JE-000009' WHERE id = {posted_id}")
        .update()
        .await;
    assert!(renumbered.unwrap_err().to_string().contains("immutable"));
    let cleared = db::query!("UPDATE journal_headers SET entry_number = NULL WHERE id = {posted_id}")
        .update()
        .await;
    assert!(cleared.unwrap_err().to_string().contains("immutable"));
    let numbered_draft = db::query!("UPDATE journal_headers SET entry_number = 'JE-000009' WHERE id = {draft_id}")
        .update()
        .await;
    assert!(db::is_check_violation(&numbered_draft.unwrap_err()));
    let owner_id = books.owner.id as i64;
    let without_a_number = db::query!(
        "UPDATE journal_headers SET status = 'posted', posted_at = now(), posted_by = {owner_id} WHERE id = {draft_id}"
    )
    .update()
    .await;
    assert!(db::is_check_violation(&without_a_number.unwrap_err()));

    let id = posted["id"].as_str().expect("an ID");
    let voided = books.send(&format!("/{id}/void"), json!({})).await;
    assert_eq!(voided["transaction"]["header"]["entry_number"], posted["entry_number"]);
    Ok(())
}

#[laravel::test]
async fn a_repeated_request_takes_no_second_number(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let mut rent = books.rent(true).await?;
    rent["idempotency_key"] = json!("rent-december");
    let first = books.send("", rent.clone()).await;
    let again = books.send("", rent).await;
    assert_eq!(first["transaction"]["header"]["entry_number"], "JE-000001");
    assert_eq!(again["transaction"]["header"], first["transaction"]["header"]);
    assert_eq!(books.save_rent(true).await?["entry_number"], "JE-000002");
    Ok(())
}
