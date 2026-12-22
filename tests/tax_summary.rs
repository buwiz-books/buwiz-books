use app::accounting::{
    AccountService, CoaPreset, CreateAccountInput, CreateJournalInput, JournalLineInput, JournalService,
    TaxExportService, TransactionKind, UpdateAccountInput, apply_coa_preset, apply_coa_preset_with_options,
    preview_coa_preset, seed_ph_bir_tax_codes,
};
use app::models::{User, WorkspaceRole};
use app::tenancy::{with_admin_context, with_workspace_context};
use app::webhooks::WorkspaceApiTokenService;
use laravel::db;
use laravel::hash;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const SLUG: &str = "tax-co";

fn d(s: &str) -> Decimal {
    s.parse().expect("valid decimal literal")
}

fn dt(s: &str) -> Date {
    s.parse().expect("valid ISO date")
}

async fn blank_workspace() -> laravel::Result<(User, i64, Uuid)> {
    let password = hash::make("password123").await?;
    let ws_id = str::uuid();
    let member_id = str::uuid();
    let user: User = with_admin_context(async move || {
        db::query!(
            "INSERT INTO users (name, email, password, email_verified_at, created_at, updated_at)
             VALUES ('Tax Owner', 'tax@example.com', {password}, now(), now(), now())"
        )
        .insert()
        .await?;
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email = 'tax@example.com'")
            .select_as()
            .await?;
        let user = users.remove(0);
        let user_id = i64::try_from(user.id).expect("user id fits i64");
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, tax_id, created_by)
             VALUES ({ws_id}, 'Tax Co', {SLUG}, 'PHP', 'Asia/Manila', '123-456-789-000', {user_id})"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {user_id}, 'owner')"
        )
        .insert()
        .await?;
        Ok(user)
    })
    .await?;
    let user_id = i64::try_from(user.id).expect("user id fits i64");
    Ok((user, user_id, ws_id))
}

async fn owner_and_workspace() -> laravel::Result<(User, i64, Uuid)> {
    let (user, user_id, ws_id) = blank_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        apply_coa_preset(ws_id, "PHP", CoaPreset::PhilippinesSmb).await?;
        seed_ph_bir_tax_codes(ws_id).await?;
        Ok(())
    })
    .await?;
    Ok((user, user_id, ws_id))
}

/// Posts one entry in June 2026. Each line is (account number, tax code, debit, credit).
async fn post(ws_id: Uuid, user_id: i64, lines: &[(&str, Option<&str>, &str, &str)]) -> laravel::Result<()> {
    let mut input_lines = Vec::new();
    for &(number, code, debit, credit) in lines {
        let account_id: Option<Uuid> =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
                .scalar()
                .await?;
        let tax_code_id: Option<Uuid> = match code {
            Some(code) => {
                db::query!("SELECT id FROM tax_codes WHERE workspace_id = {ws_id} AND code = {code}")
                    .scalar()
                    .await?
            }
            None => None,
        };
        input_lines.push(JournalLineInput {
            account_id: account_id.expect("preset account"),
            description: None,
            debit: d(debit),
            credit: d(credit),
            party_id: None,
            tax_code_id,
            dimension_id: None,
        });
    }
    let input = CreateJournalInput {
        entry_date: dt("2026-06-15"),
        transaction_type: TransactionKind::Journal,
        description: "June entry".into(),
        reference: None,
        currency_code: "PHP".into(),
        exchange_rate: None,
        party_id: None,
        idempotency_key: None,
        lines: input_lines,
    };
    JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
    Ok(())
}

fn account_input(number: &str, name: &str, account_type: &str, subtype: Option<&str>) -> CreateAccountInput {
    CreateAccountInput {
        parent_id: None,
        account_number: number.into(),
        name: name.into(),
        account_type: account_type.into(),
        subtype: subtype.map(Into::into),
        currency_code: Some("PHP".into()),
        description: None,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    }
}

async fn label(
    ws_id: Uuid,
    number: &str,
    category: Option<&str>,
    vat: Option<&str>,
    is_vat_exempt: bool,
) -> laravel::Result<()> {
    let accounts = AccountService::list(ws_id).await?;
    let account = accounts
        .iter()
        .find(|a| a.account_number == number)
        .expect("preset account");
    AccountService::update(
        ws_id,
        account.id,
        UpdateAccountInput {
            parent_id: account.parent_id,
            name: account.name.clone(),
            subtype: account.subtype.clone(),
            description: account.description.clone(),
            bir_income_category: category.map(Into::into),
            vat_classification: vat.map(Into::into),
            is_vat_exempt,
            default_atc_code: None,
        },
    )
    .await?;
    Ok(())
}

#[laravel::test]
async fn only_lines_on_tax_accounts_count_as_tax(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let june = async || TaxExportService::tax_summary(ws_id, dt("2026-06-01"), dt("2026-06-30")).await;

        let fee = [
            ("60100", Some("EWT-WI010"), "10000", "0"),
            ("10200", None, "0", "10000"),
        ];
        post(ws_id, user_id, &fee).await?;
        let base_only = june().await?;
        assert_eq!(base_only.ewt_payable_total, d("0"));
        assert!(base_only.tax_code_aggregates.is_empty());

        let withheld = [("10200", None, "500", "0"), ("21200", Some("EWT-WI010"), "0", "500")];
        post(ws_id, user_id, &withheld).await?;
        assert_eq!(june().await?.ewt_payable_total, d("500"));

        // The VAT code sits on both the base and the VAT line, and both accounts are assets.
        let purchase = [
            ("11000", Some("VAT-12"), "1000", "0"),
            ("12000", Some("VAT-12"), "120", "0"),
            ("10200", None, "0", "1120"),
        ];
        post(ws_id, user_id, &purchase).await?;
        assert_eq!(june().await?.input_vat_total, d("120"));

        let certificate = [("12100", None, "200", "0"), ("10200", None, "0", "200")];
        post(ws_id, user_id, &certificate).await?;
        let report = june().await?;
        assert_eq!(report.creditable_withholdings, d("200"));
        assert_eq!(report.ewt_payable_total, d("500"));

        // Tax kept on an account with an ordinary subtype is pointed out, and counts once the subtype says so.
        let handmade = account_input("21900", "VAT owed", "liability", Some("other_current_liabilities"));
        let handmade = AccountService::create(ws_id, "PHP", handmade).await?;
        post(
            ws_id,
            user_id,
            &[("10200", None, "12", "0"), ("21900", Some("VAT-12"), "0", "12")],
        )
        .await?;
        let report = june().await?;
        assert_eq!(report.output_vat_total, d("0"));
        let pointed_out: Vec<&str> = report
            .tagged_other_accounts
            .iter()
            .map(|a| a.account_number.as_str())
            .collect();
        assert_eq!(pointed_out, ["11000", "21900"]);
        db::query!("UPDATE accounts SET subtype = 'tax_liability' WHERE id = {handmade.id}")
            .update()
            .await?;
        let report = june().await?;
        assert_eq!(report.output_vat_total, d("12"));
        assert_eq!(report.tagged_other_accounts.len(), 1);
        Ok(())
    })
    .await
}

async fn preset_leaves_prepaid_rent_alone(subtype: Option<&'static str>) -> laravel::Result<()> {
    let (_, user_id, ws_id) = blank_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let prepaid = account_input("12100", "Prepaid rent", "asset", subtype);
        AccountService::create(ws_id, "PHP", prepaid).await?;
        let preview = preview_coa_preset(ws_id, CoaPreset::PhilippinesSmb, "renumber").await?;
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains("tax:cwt_receivable") && w.contains("Prepaid rent"))
        );

        apply_coa_preset_with_options(ws_id, "PHP", CoaPreset::PhilippinesSmb, None, "renumber").await?;
        post(
            ws_id,
            user_id,
            &[("12100", None, "900", "0"), ("10200", None, "0", "900")],
        )
        .await?;
        let june = TaxExportService::tax_summary(ws_id, dt("2026-06-01"), dt("2026-06-30")).await?;
        assert_eq!(june.creditable_withholdings, d("0"));
        let kept: Option<String> = db::query!(
            "SELECT COALESCE(subtype, '') FROM accounts WHERE workspace_id = {ws_id} AND account_number = '12100'"
        )
        .scalar()
        .await?;
        assert_eq!(kept.as_deref(), Some(subtype.unwrap_or_default()));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn preset_does_not_use_an_unrelated_account_for_withheld_tax(_app: Application) -> laravel::Result<()> {
    preset_leaves_prepaid_rent_alone(Some("prepaid_expenses")).await
}

#[laravel::test]
async fn preset_does_not_use_an_unrelated_account_without_a_subtype(_app: Application) -> laravel::Result<()> {
    preset_leaves_prepaid_rent_alone(None).await
}

#[laravel::test]
async fn income_without_tax_labels_is_listed_and_stops_the_export(app: Application) -> laravel::Result<()> {
    let (user, user_id, ws_id) = owner_and_workspace().await?;
    let token = with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        label(ws_id, "40200", None, None, false).await?;
        label(ws_id, "40300", Some("exempt_income"), None, true).await?;
        for (number, amount) in [("40100", "1000"), ("40200", "300"), ("40300", "50")] {
            post(
                ws_id,
                user_id,
                &[("10200", None, amount, "0"), (number, None, "0", amount)],
            )
            .await?;
        }
        WorkspaceApiTokenService::create(ws_id, user_id, "buwiz-forms", vec!["tax:read".into()]).await
    })
    .await?;

    let period = "from=2026-06-01&to=2026-06-30";
    let page = app
        .get(format!("/w/{SLUG}/reports/tax-summary?{period}"))
        .acting_as(&user)
        .await;
    page.assert_status(200);
    let report = page.json();
    let listed = report["unlabelled_income"].as_array().expect("unlabelled income");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["account_number"], "40200");
    assert_eq!(listed[0]["gross_amount"], "300.00000000");
    assert_eq!(listed[0]["missing"], json!(["income_category", "vat_classification"]));
    let sources = report["income_sources"].as_array().expect("income sources");
    let labels: Vec<(&Value, &Value)> = sources
        .iter()
        .map(|s| (&s["vat_classification"], &s["gross_amount"]))
        .collect();
    assert_eq!(labels.len(), 2);
    assert!(labels.contains(&(&json!("vatable"), &json!("1000.00000000"))));
    assert!(labels.contains(&(&json!("vat_exempt"), &json!("50.00000000"))));

    let export = async || {
        app.get(format!("/api/v1/workspaces/{SLUG}/tax-summary?{period}"))
            .header("authorization", format!("Bearer {}", token.plaintext_token))
            .await
    };
    let refused = export().await;
    refused.assert_status(422);
    assert_eq!(refused.json()["unlabelled_income"], report["unlabelled_income"]);
    assert!(
        refused.json()["message"]
            .as_str()
            .is_some_and(|m| m.contains("tax labels"))
    );

    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        label(ws_id, "40200", Some("gross_receipts_services"), Some("vatable"), false).await
    })
    .await?;
    let accepted = export().await;
    accepted.assert_status(200);
    assert_eq!(accepted.json()["income_sources"].as_array().expect("sources").len(), 3);
    Ok(())
}
