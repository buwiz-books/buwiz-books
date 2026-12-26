use app::accounting::{
    AmendJournalInput, CoaPreset, CreateJournalInput, JournalLineInput, JournalService, ReportService, TransactionKind,
    apply_coa_preset,
};
use app::models::{User, WorkspaceRole};
use app::tenancy::{with_admin_context, with_workspace_context};
use app::webhooks::{ApiTokenLifetime, WorkspaceApiTokenService};
use laravel::db;
use laravel::hash;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[path = "support/reversal_chain.rs"]
mod reversal_chain;

const SLUG: &str = "forms-co";
const SAMPLE: &str = include_str!("fixtures/universal_tax_payload.json");
const REQUEST: &str = "period_start=2026-04-01&period_end=2026-06-30&tin=123456789000&target_form=2551Q";

struct Books {
    user: User,
    user_id: i64,
    ws_id: Uuid,
    token: String,
}

/// A business that is not registered for VAT, with one quarter of income and a creditable tax certificate.
async fn books() -> laravel::Result<Books> {
    let password = hash::make("password123").await?;
    let (ws_id, member_id) = (str::uuid(), str::uuid());
    let user_id: i64 = with_admin_context(async move || {
        let user_id: i64 = db::query!(
            "INSERT INTO users (name, email, password, email_verified_at, created_at, updated_at)
             VALUES ('Forms Owner', 'forms@example.com', {password}, now(), now(), now())
             RETURNING id"
        )
        .scalar()
        .await?
        .expect("user id");
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
             VALUES ({ws_id}, 'Forms Co', {SLUG}, 'PHP', 'Asia/Manila', {user_id})"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {user_id}, 'owner')"
        )
        .insert()
        .await?;
        Ok(user_id)
    })
    .await?;
    let token = with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        apply_coa_preset(ws_id, "PHP", CoaPreset::PhilippinesSmbNonVat).await?;
        db::query!(
            "UPDATE accounts SET default_atc_code = ' pt010'
             WHERE workspace_id = {ws_id} AND account_number = '40100'"
        )
        .update()
        .await?;
        post(ws_id, user_id, "10200", "40100", "1000.50").await?;
        post(ws_id, user_id, "10200", "40200", "300.25").await?;
        post(ws_id, user_id, "12100", "10200", "20").await?;
        WorkspaceApiTokenService::create(
            ws_id,
            user_id,
            "buwiz-forms",
            vec!["tax:read".into()],
            ApiTokenLifetime::default(),
        )
        .await
    })
    .await?
    .plaintext_token;
    let user = User::find_or_fail(u64::try_from(user_id).expect("user id")).await?;
    Ok(Books {
        user,
        user_id,
        ws_id,
        token,
    })
}

async fn post(ws_id: Uuid, user_id: i64, debit: &str, credit: &str, amount: &str) -> laravel::Result<()> {
    let lines = [(debit, amount, "0"), (credit, "0", amount)];
    let input = entry(ws_id, "2026-05-15", &lines).await?;
    JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
    Ok(())
}

/// Each line is (account number, debit, credit).
async fn entry(ws_id: Uuid, date: &str, amounts: &[(&str, &str, &str)]) -> laravel::Result<CreateJournalInput> {
    let mut lines = Vec::new();
    for &(number, debit, credit) in amounts {
        let account_id: Option<Uuid> =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
                .scalar()
                .await?;
        lines.push(JournalLineInput {
            account_id: account_id.expect("preset account"),
            description: None,
            debit: debit.parse().expect("valid decimal literal"),
            credit: credit.parse().expect("valid decimal literal"),
            party_id: None,
            tax_code_id: None,
            dimension_id: None,
        });
    }
    Ok(CreateJournalInput {
        entry_date: date.parse().expect("valid ISO date"),
        transaction_type: TransactionKind::Journal,
        description: "Entry".into(),
        reference: None,
        currency_code: "PHP".into(),
        exchange_rate: None,
        party_id: None,
        idempotency_key: None,
        lines,
    })
}

async fn export(app: &Application, books: &Books, query: &str) -> (u16, Value) {
    let response = app
        .get(format!("/api/v1/workspaces/{SLUG}/tax-summary?{query}"))
        .header("authorization", format!("Bearer {}", books.token))
        .await;
    (response.status().as_u16(), response.json())
}

async fn save_tin(app: &Application, books: &Books, tin: &str) -> u16 {
    app.patch(format!("/w/{SLUG}/settings"))
        .acting_as(&books.user)
        .json(json!({ "tax_id": tin }))
        .await
        .status()
        .as_u16()
}

fn codes(body: &Value) -> Vec<&str> {
    let problems = body["problems"].as_array().expect("problems");
    problems.iter().filter_map(|p| p["code"].as_str()).collect()
}

#[laravel::test]
async fn the_export_is_the_sample_that_buwiz_forms_reads(app: Application) -> laravel::Result<()> {
    let books = books().await?;

    let (status, body) = export(&app, &books, REQUEST).await;
    assert_eq!(status, 422);
    assert_eq!(codes(&body), ["tin"]);

    assert_eq!(save_tin(&app, &books, "123-456-789").await, 422);
    assert_eq!(save_tin(&app, &books, "123-456-789-000").await, 200);

    let sample: Value = serde_json::from_str(SAMPLE).expect("sample is JSON");
    let (status, body) = export(&app, &books, REQUEST).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, sample);

    let page = app
        .get(format!("/w/{SLUG}/reports/tax-summary?from=2026-04-01&to=2026-06-30"))
        .acting_as(&books.user)
        .await;
    page.assert_status(200);
    let mut downloaded = page.json()["forms_payload"].clone();
    assert_eq!(downloaded["target_form"], Value::Null);
    downloaded["target_form"] = json!("2551Q");
    assert_eq!(downloaded, sample);
    Ok(())
}

#[laravel::test]
async fn a_branch_code_of_three_to_five_digits_is_the_same_branch(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    assert_eq!(save_tin(&app, &books, "123-456-789-000012").await, 422);

    for saved in ["123-456-789-012", "123-456-789-0012", "123-456-789-00012"] {
        assert_eq!(save_tin(&app, &books, saved).await, 200, "{saved}");
        let settings = app.get(format!("/w/{SLUG}/settings")).acting_as(&books.user).await;
        assert_eq!(settings.json()["taxId"], saved);

        for asked in ["123456789012", "1234567890012", "12345678900012"] {
            let request = REQUEST.replace("tin=123456789000", &format!("tin={asked}"));
            let (status, body) = export(&app, &books, &request).await;
            assert_eq!(status, 200, "{saved}, asked for {asked}: {body}");
            assert_eq!(body["tin"], "12345678900012");
        }
        let another_branch = REQUEST.replace("tin=123456789000", "tin=12345678900013");
        let (status, body) = export(&app, &books, &another_branch).await;
        assert_eq!((status, codes(&body)), (422, vec!["tin_mismatch"]), "{saved}");
    }
    Ok(())
}

fn app_without_debug() -> Application {
    app::testing::configure().with_envs([("APP_DEBUG", "false")]).create()
}

/// Buwiz Forms may ask again after a 500. A 422 says that the request or the books must change first.
#[laravel::test(app = app_without_debug)]
async fn a_report_that_fails_is_a_server_error(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    assert_eq!(save_tin(&app, &books, "123-456-789-000").await, 200);
    let ask = async |from: &str, to: &str| {
        let period = format!("from={from}&to={to}");
        let mut answers = vec![("api", export(&app, &books, &period).await)];
        for report in ["profit-and-loss", "general-ledger", "cash-flow", "tax-summary"] {
            let response = app
                .get(format!("/w/{SLUG}/reports/{report}?{period}"))
                .header("accept", "application/json")
                .acting_as(&books.user)
                .await;
            answers.push((report, (response.status().as_u16(), response.json())));
        }
        answers
    };

    for (report, (status, _)) in ask("2026-04-01", "2026-06-30").await {
        assert_eq!(status, 200, "{report}");
    }
    for (report, (status, body)) in ask("2026-06-30", "2026-04-01").await {
        assert_eq!(status, 422, "{report}");
        assert_eq!(
            body["message"], "Report end date must be on or after start date",
            "{report}"
        );
    }

    db::query!("REVOKE SELECT ON journal_lines FROM app_runtime")
        .statement()
        .await?;
    for (report, (status, body)) in ask("2026-04-01", "2026-06-30").await {
        assert_eq!(status, 500, "{report}");
        assert_eq!(body["message"], "Server Error", "{report}");
    }
    Ok(())
}

/// The export has what customers withheld in each quarter, also when the books use that credit on a tax to pay.
#[laravel::test]
async fn using_the_withheld_tax_does_not_change_what_customers_withheld(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    assert_eq!(save_tin(&app, &books, "123-456-789-000").await, 200);
    let (ws_id, user_id) = (books.ws_id, books.user_id);
    let as_owner = async |date: &str, lines: &[(&str, &str, &str)]| {
        with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            let input = entry(ws_id, date, lines).await?;
            let journal = JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
            Ok(journal.header.id)
        })
        .await
    };
    let amend = async |journal_id: Uuid, date: &str, replacement: &[(&str, &str, &str)]| {
        with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            let replacement = match replacement {
                [] => None,
                lines => Some(entry(ws_id, date, lines).await?),
            };
            let amendment = AmendJournalInput {
                amendment_date: date.parse().expect("valid ISO date"),
                reason: "Correction".into(),
                replacement,
            };
            JournalService::amend_journal(ws_id, "PHP", user_id, journal_id, amendment).await
        })
        .await
    };
    let reverse = async |journal_id: Uuid, date: &str| {
        with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            reversal_chain::store_reversal(ws_id, user_id, journal_id, date).await
        })
        .await
    };
    let withheld = async |from: &str, to: &str| {
        let (status, body) = export(&app, &books, &format!("from={from}&to={to}")).await;
        assert_eq!(status, 200, "{body}");
        body["creditable_withholdings"].clone()
    };
    let two_quarters = async || {
        json!([
            withheld("2026-04-01", "2026-06-30").await,
            withheld("2026-07-01", "2026-09-30").await
        ])
    };

    // One entry has the sale, the tax that the customer withheld and the 3% tax that is due.
    let sale = |received, withheld, sold, due| {
        [
            ("10200", received, "0"),
            ("12200", withheld, "0"),
            ("60100", due, "0"),
            ("40100", "0", sold),
            ("21300", "0", due),
        ]
    };
    as_owner("2026-06-20", &sale("995000", "5000", "1000000", "30000")).await?;
    let third_quarter_sale = as_owner("2026-07-10", &sale("194000", "6000", "200000", "6000")).await?;
    let clearing = [("21300", "30000", "0"), ("12200", "0", "5000"), ("10200", "0", "25000")];
    let paid = as_owner("2026-07-25", &clearing).await?;
    assert_eq!(two_quarters().await, json!([5000.0, 6000.0]));

    let reversal = amend(paid, "2026-07-26", &[]).await?.reversal.header.id;
    assert_eq!(two_quarters().await, json!([5000.0, 6000.0]));
    let used_again = reverse(reversal, "2026-07-27").await?;
    assert_eq!(two_quarters().await, json!([5000.0, 6000.0]));
    reverse(used_again, "2026-07-28").await?;
    assert_eq!(two_quarters().await, json!([5000.0, 6000.0]));
    as_owner("2026-07-29", &clearing).await?;
    let last_day = as_owner("2026-06-30", &[("21300", "1000", "0"), ("12200", "0", "1000")]).await?;
    assert_eq!(two_quarters().await, json!([5000.0, 6000.0]));
    amend(last_day, "2026-06-30", &[]).await?;

    // A corrected sale is not a use of the credit, although its reversal has the same accounts on the same sides.
    let corrected = sale("195500", "4500", "200000", "6000");
    amend(third_quarter_sale, "2026-08-05", &corrected).await?;
    assert_eq!(two_quarters().await, json!([5000.0, 4500.0]));

    // In a chain of reversals, each one takes back the entry before it.
    let mut last = as_owner("2026-08-10", &sale("97000", "3000", "100000", "3000")).await?;
    assert_eq!(two_quarters().await, json!([5000.0, 7500.0]));
    for third_quarter in [4500.0, 7500.0, 4500.0] {
        last = reverse(last, "2026-08-11").await?;
        assert_eq!(two_quarters().await, json!([5000.0, third_quarter]));
    }

    // The ledger has what was withheld, less the 5,000 that was used.
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let trial = ReportService::trial_balance(ws_id, None, "2026-09-30".parse().expect("valid ISO date")).await?;
        let account = trial.rows.iter().find(|r| r.account_number == "12200").expect("row");
        assert_eq!(account.net_debit, Decimal::from(5000 + 4500 - 5000));
        Ok(())
    })
    .await
}

/// A refund debits the sale, so it lowers the figure, although it also takes back the 3% tax that was due.
#[laravel::test]
async fn a_refund_lowers_the_tax_that_customers_withheld(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    assert_eq!(save_tin(&app, &books, "123-456-789-000").await, 200);
    let (ws_id, user_id) = (books.ws_id, books.user_id);
    let withheld = async || {
        let (status, body) = export(&app, &books, "from=2026-04-01&to=2026-06-30").await;
        assert_eq!(status, 200, "{body}");
        body["creditable_withholdings"].clone()
    };
    let sale = [
        ("10200", "97000", "0"),
        ("12200", "3000", "0"),
        ("60100", "3000", "0"),
        ("40100", "0", "100000"),
        ("21300", "0", "3000"),
    ];
    let refund = [
        ("40100", "10000", "0"),
        ("21300", "300", "0"),
        ("12200", "0", "300"),
        ("60100", "0", "300"),
        ("10200", "0", "9700"),
    ];
    let mut last = None;
    for (lines, expected) in [(&sale, 3000.0), (&refund, 2700.0)] {
        last = with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            let input = entry(ws_id, "2026-05-20", lines).await?;
            let journal = JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
            Ok(Some(journal.header.id))
        })
        .await?;
        assert_eq!(withheld().await, json!(expected));
    }
    let refund_id = last.expect("refund");
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        reversal_chain::store_reversal(ws_id, user_id, refund_id, "2026-05-21").await
    })
    .await?;
    assert_eq!(withheld().await, json!(3000.0));
    Ok(())
}

#[laravel::test]
async fn figures_that_buwiz_forms_cannot_use_are_refused_with_the_reason(app: Application) -> laravel::Result<()> {
    let books = books().await?;
    assert_eq!(save_tin(&app, &books, "123-456-789-000").await, 200);

    let (status, body) = export(&app, &books, &REQUEST.replace("tin=123456789000", "tin=999999999000")).await;
    assert_eq!((status, codes(&body)), (422, vec!["tin_mismatch"]));

    for (from, to, expected) in [
        ("2025-06-15", "2026-06-14", 200),
        ("2025-06-15", "2026-06-15", 422),
        ("2025-06-01", "2026-06-30", 422),
    ] {
        let (status, body) = export(&app, &books, &format!("from={from}&to={to}")).await;
        assert_eq!(status, expected, "{from} to {to}: {body}");
        if status == 422 {
            assert_eq!(codes(&body), ["period"]);
        }
    }

    let (status, _) = export(&app, &books, "period_start=2026-04-01").await;
    assert_eq!(status, 422);

    for (country, expected) in [("US", 422), ("PH", 200)] {
        app.patch(format!("/w/{SLUG}/settings"))
            .acting_as(&books.user)
            .json(json!({ "country_code": country }))
            .await
            .assert_ok();
        let (status, body) = export(&app, &books, REQUEST).await;
        assert_eq!(status, expected, "{country}: {body}");
        if status == 422 {
            assert_eq!(codes(&body), ["country"]);
        }
    }

    let (ws_id, user_id) = (books.ws_id, books.user_id);
    let exempt = async move |on: bool| {
        with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            db::query!(
                "UPDATE accounts SET is_vat_exempt = {on} WHERE workspace_id = {ws_id} AND account_number = '40100'"
            )
            .update()
            .await?;
            Ok(())
        })
        .await
    };
    exempt(true).await?;
    let (status, body) = export(&app, &books, REQUEST).await;
    assert_eq!((status, codes(&body)), (422, vec!["percentage_tax_code"]));
    exempt(false).await?;

    let withheld = async move |debit: &str, credit: &str, amount: &str| {
        with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            post(ws_id, user_id, debit, credit, amount).await
        })
        .await
    };
    withheld("12200", "10200", "5.25").await?;
    let (_, body) = export(&app, &books, REQUEST).await;
    assert_eq!(body["creditable_withholdings"], json!(5.25));
    assert_eq!(body["metadata"]["creditable_income_tax_withheld"], json!("20.00"));
    withheld("10200", "12200", "6").await?;
    let (status, body) = export(&app, &books, REQUEST).await;
    assert_eq!((status, codes(&body)), (422, vec!["negative_withholding"]));
    withheld("12200", "10200", "0.75").await?;

    let category = async move |name: &str| {
        with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            db::query!(
                "UPDATE accounts SET bir_income_category = {name} WHERE workspace_id = {ws_id} AND account_number = '40100'"
            )
            .update()
            .await?;
            Ok(())
        })
        .await
    };
    category("rental_income").await?;
    let (_, body) = export(&app, &books, REQUEST).await;
    let kinds: Vec<_> = body["income_sources"]
        .as_array()
        .expect("sources")
        .iter()
        .map(|s| &s["category"])
        .collect();
    assert!(kinds.contains(&&json!("BusinessNonVat")), "{body}");
    for refused in ["income_under_final_tax", "capital_gains", "exempt_sales"] {
        category(refused).await?;
        let (status, body) = export(&app, &books, REQUEST).await;
        assert_eq!((status, codes(&body)), (422, vec!["percentage_tax_code"]), "{refused}");
    }
    category("sales_of_goods_and_services").await?;

    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        // 300.25 of income less 300.254 is below zero, but it is 0.00 in centavos.
        post(ws_id, user_id, "40200", "10200", "300.254").await
    })
    .await?;
    let (status, body) = export(&app, &books, REQUEST).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["income_sources"][0]["gross_amount"], json!(0.0));

    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        db::query!(
            "UPDATE accounts SET vat_classification = 'vatable' WHERE workspace_id = {ws_id} AND account_number = '40100'"
        )
        .update()
        .await?;
        post(ws_id, user_id, "40200", "10200", "500").await
    })
    .await?;
    let (status, body) = export(&app, &books, REQUEST).await;
    assert_eq!(
        (status, codes(&body)),
        (422, vec!["negative_income", "percentage_tax_code"])
    );

    assert_eq!(save_tin(&app, &books, "").await, 200);
    let (_, body) = export(&app, &books, REQUEST).await;
    assert_eq!(codes(&body)[0], "tin");
    Ok(())
}
