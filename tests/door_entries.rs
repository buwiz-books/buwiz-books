//! An entry that a card saved is changed only by a card.

use app::accounting::{CreateFinancialAccountInput, FinancialAccountService};
use app::models::{User, WorkspaceRole};
use app::tenancy::with_workspace_context;
use door_entry::post_door_entry;
use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::Uuid;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

#[path = "support/door_entry.rs"]
mod door_entry;

const TAKE_IT_BACK_THERE: &str = "This entry was saved with a card. Take it back there.";
const ICE: [door_entry::Line<'static>; 2] = [("60100", None, "90", "0"), ("10100", None, "0", "90")];

fn day(text: &str) -> Date {
    text.parse().expect("a day")
}

struct Books {
    app: Application,
    owner: User,
    id: Uuid,
    /// Ice for 90, saved with a card.
    ice: Uuid,
}

impl Books {
    async fn open(app: Application) -> laravel::Result<Self> {
        let owner = User::factory().create().await?;
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": "Carinderia",
                "slug": "carinderia",
                "functional_currency": "PHP",
                "coa_preset": "philippines_smb",
            }))
            .await;
        created.assert_status(201);
        let id: Uuid = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
        let owner_id = owner.id as i64;
        let ice = with_workspace_context(id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            post_door_entry(id, owner_id, day("2027-01-18"), None, None, &ICE).await
        })
        .await?;
        Ok(Self { app, owner, id, ice })
    }

    async fn post(&self, path: &str, body: Value) -> TestResponse {
        self.app
            .post(format!("/w/carinderia/{path}"))
            .acting_as(&self.owner)
            .json(body)
            .await
    }

    async fn account(&self, number: &str) -> laravel::Result<Uuid> {
        let id = self.id;
        let account = db::query!("SELECT id FROM accounts WHERE workspace_id = {id} AND account_number = {number}")
            .scalar()
            .await?;
        Ok(account.expect("an account of the preset"))
    }

    /// Ice for 90, typed on the page of entries.
    async fn typed_ice(&self) -> laravel::Result<Uuid> {
        let saved = self
            .post(
                "transactions",
                json!({
                    "entry_date": "2027-01-18",
                    "transaction_type": "journal",
                    "description": "Ice",
                    "post": true,
                    "lines": [
                        { "account_id": self.account("60100").await?, "debit": "90", "credit": "0" },
                        { "account_id": self.account("10100").await?, "debit": "0", "credit": "90" },
                    ],
                }),
            )
            .await;
        saved.assert_status(201);
        Ok(saved.json()["transaction"]["header"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap())
    }

    async fn balance(&self, number: &str) -> laravel::Result<Decimal> {
        let id = self.id;
        let balance = db::query!(
            "SELECT COALESCE(SUM(l.debit - l.credit), 0)
             FROM journal_lines l
             JOIN journal_headers h ON h.id = l.journal_header_id
             JOIN accounts a ON a.id = l.account_id
             WHERE l.workspace_id = {id} AND h.status = 'posted' AND a.account_number = {number}"
        )
        .scalar()
        .await?;
        Ok(balance.expect("a sum"))
    }

    /// Runs one statement with the app login.
    async fn run(&self, statement: String) -> laravel::Result<()> {
        with_workspace_context(
            self.id,
            Some(self.owner.id as i64),
            WorkspaceRole::Owner,
            async move |_| {
                db::default_connection()?
                    .query(db::AssertSqlSafe(statement))
                    .statement()
                    .await?;
                Ok(())
            },
        )
        .await
    }
}

#[laravel::test]
async fn void_amend_and_edit_are_refused(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let entry = format!("transactions/{}", books.ice);
    let voided = books.post(&format!("{entry}/void"), json!({})).await;
    let amended = books
        .post(
            &format!("{entry}/amend"),
            json!({ "amendment_date": "2027-01-18", "reason": "Wrong amount" }),
        )
        .await;
    let edited = books
        .app
        .put(format!("/w/carinderia/{entry}"))
        .acting_as(&books.owner)
        .json(json!({ "reference": "OR-1" }))
        .await;
    for refused in [voided, amended, edited] {
        refused.assert_status(422);
        assert!(refused.text().contains(TAKE_IT_BACK_THERE), "{}", refused.text());
    }
    assert_eq!(books.balance("60100").await?, Decimal::from(90));
    Ok(())
}

#[laravel::test]
async fn a_batch_change_leaves_the_door_entry_and_changes_the_others(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let typed = books.typed_ice().await?;
    let changed = books
        .app
        .patch("/w/carinderia/transactions/batch")
        .acting_as(&books.owner)
        .json(json!({ "ids": [books.ice, typed], "updates": { "account_id": books.account("60400").await? } }))
        .await;
    changed.assert_status(200);
    let result = changed.json();
    assert_eq!(result["updated_count"], 1, "{result}");
    assert_eq!(
        result["errors"],
        json!([{ "id": books.ice, "message": TAKE_IT_BACK_THERE }])
    );
    assert_eq!(books.balance("60100").await?, Decimal::from(90));
    assert_eq!(books.balance("60400").await?, Decimal::from(90));
    Ok(())
}

#[laravel::test]
async fn the_database_refuses_too(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let (ice, typed) = (books.ice, books.typed_ice().await?);
    let refuse = async |statement: String| {
        let refused = books.run(statement.clone()).await.expect_err(&statement);
        assert!(db::is_check_violation(&refused), "{statement}: {refused:?}");
    };
    for change in [
        "status = 'void', voided_at = now()",
        "reference = 'OR-1'",
        "amendment_reason = 'Wrong amount'",
        "description = 'Water'",
        "entry_date = '2027-01-17'",
        "tax_day = '2027-01-17'",
        "created_by = NULL",
        "updated_at = now()",
    ] {
        refuse(format!("UPDATE journal_headers SET {change} WHERE id = '{ice}'")).await;
    }
    refuse(format!(
        "UPDATE journal_headers SET reversed_by_journal_id = '{typed}', reference = 'OR-1' WHERE id = '{ice}'"
    ))
    .await;
    for change in ["description = 'Water'", "debit = debit + 1", "updated_at = now()"] {
        refuse(format!(
            "UPDATE journal_lines SET {change} WHERE journal_header_id = '{ice}'"
        ))
        .await;
    }
    refuse(format!("DELETE FROM journal_lines WHERE journal_header_id = '{ice}'")).await;
    refuse(format!("DELETE FROM journal_headers WHERE id = '{ice}'")).await;

    // The entry that takes it back is named once.
    let link = |by: &str| format!("UPDATE journal_headers SET reversed_by_journal_id = {by} WHERE id = '{ice}'");
    books.run(link(&format!("'{typed}'"))).await?;
    refuse(link("NULL")).await;
    refuse(link(&format!("'{typed}'"))).await;

    // An entry that a person typed still takes a new reference and a new text on its lines.
    books
        .run(format!(
            "UPDATE journal_headers SET reference = 'OR-1' WHERE id = '{typed}'"
        ))
        .await?;
    books
        .run(format!(
            "UPDATE journal_lines SET description = 'Ice' WHERE journal_header_id = '{typed}'"
        ))
        .await?;
    Ok(())
}

#[laravel::test]
async fn a_bank_match_is_still_allowed(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let (id, owner_id, bank) = (books.id, books.owner.id as i64, books.account("10200").await?);
    let (entry, place) = with_workspace_context(id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
        let light = [("60400", None, "4000", "0"), ("10200", None, "0", "4000")];
        let entry = post_door_entry(id, owner_id, day("2027-01-05"), None, None, &light).await?;
        let place = CreateFinancialAccountInput {
            account_id: bank,
            name: "Bank".into(),
            institution_name: None,
            account_mask: None,
            account_kind: "bank".into(),
            currency_code: Some("PHP".into()),
        };
        Ok((entry, FinancialAccountService::create(id, place).await?.id))
    })
    .await?;
    let check = books
        .post(
            "reconciliations",
            json!({
                "financial_account_id": place,
                "statement_start_date": "2027-01-01",
                "statement_end_date": "2027-01-31",
                "beginning_balance": "0",
                "statement_ending_balance": "-4000",
            }),
        )
        .await;
    check.assert_status(201);
    let check = check.json()["reconciliation"]["id"].as_str().unwrap().to_string();
    let added = books
        .post(
            &format!("reconciliations/{check}/statement-lines"),
            json!({ "lines": [{ "transaction_date": "2027-01-05", "description": "Light", "amount": "-4000" }] }),
        )
        .await;
    assert!(added.status().is_success(), "{}", added.text());

    let line: Option<Uuid> = db::query!("SELECT id FROM statement_lines WHERE workspace_id = {id}")
        .scalar()
        .await?;
    let bank_line: Option<Uuid> =
        db::query!("SELECT id FROM journal_lines WHERE journal_header_id = {entry} AND account_id = {bank}")
            .scalar()
            .await?;
    books
        .post(
            &format!(
                "reconciliations/{check}/statement-lines/{}/match",
                line.expect("a bank line")
            ),
            json!({ "journal_line_ids": [bank_line] }),
        )
        .await
        .assert_status(200);
    let matches: Option<i64> =
        db::query!("SELECT COUNT(*) FROM reconciliation_matches WHERE journal_line_id = {bank_line}")
            .scalar()
            .await?;
    assert_eq!(matches, Some(1));
    Ok(())
}

#[laravel::test]
async fn the_entry_page_says_how_to_change_it(app: Application) -> laravel::Result<()> {
    let books = Books::open(app).await?;
    let typed = books.typed_ice().await?;
    for (entry, saved_by_card) in [(books.ice, true), (typed, false)] {
        books
            .app
            .get(format!("/w/carinderia/transactions/{entry}"))
            .acting_as(&books.owner)
            .header("X-Inertia", "true")
            .await
            .assert_inertia()
            .component("Transactions/Show")
            .equals("savedByCard", saved_by_card);
    }
    Ok(())
}
