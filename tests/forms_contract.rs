use app::accounting::{
    CoaPreset, CreateJournalInput, JournalLineInput, JournalService, TransactionKind, apply_coa_preset,
};
use app::models::{User, WorkspaceRole};
use app::tenancy::{with_admin_context, with_workspace_context};
use app::webhooks::WorkspaceApiTokenService;
use laravel::db;
use laravel::hash;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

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
        WorkspaceApiTokenService::create(ws_id, user_id, "buwiz-forms", vec!["tax:read".into()]).await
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
    let amount: Decimal = amount.parse().expect("valid decimal literal");
    let zero = Decimal::from(0);
    let mut lines = Vec::new();
    for (number, debit, credit) in [
        (debit, amount.clone(), zero.clone()),
        (credit, zero.clone(), amount.clone()),
    ] {
        let account_id: Option<Uuid> =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
                .scalar()
                .await?;
        lines.push(JournalLineInput {
            account_id: account_id.expect("preset account"),
            description: None,
            debit,
            credit,
            party_id: None,
            tax_code_id: None,
            dimension_id: None,
        });
    }
    let input = CreateJournalInput {
        entry_date: "2026-05-15".parse().expect("valid ISO date"),
        transaction_type: TransactionKind::Journal,
        description: "May entry".into(),
        reference: None,
        currency_code: "PHP".into(),
        exchange_rate: None,
        party_id: None,
        idempotency_key: None,
        lines,
    };
    JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
    Ok(())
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
