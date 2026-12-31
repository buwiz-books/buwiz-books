use app::accounting::{
    AccountService, AmendJournalInput, CoaPreset, CreateAccountInput, CreateJournalInput, JournalLineInput,
    JournalService, LedgerTransferService, ReportService, TaxExportService, TransactionKind, UpdateAccountInput,
    apply_coa_preset, apply_coa_preset_with_options, preview_coa_preset, seed_ph_bir_tax_codes,
};
use app::models::{User, WorkspaceRole};
use app::tenancy::{with_admin_context, with_workspace_context};
use app::webhooks::{ApiTokenLifetime, WorkspaceApiTokenService};
use door_entry::post_door_entry;
use laravel::db;
use laravel::hash;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use reversal_chain::store_reversal;
use serde_json::{Value, json};

#[path = "support/door_entry.rs"]
mod door_entry;
#[path = "support/reversal_chain.rs"]
mod reversal_chain;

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
async fn post(ws_id: Uuid, user_id: i64, lines: &[(&str, Option<&str>, &str, &str)]) -> laravel::Result<Uuid> {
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
    let journal = JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
    Ok(journal.header.id)
}

async fn reverse(ws_id: Uuid, user_id: i64, journal_id: Uuid, date: &str) -> laravel::Result<Uuid> {
    let amendment = AmendJournalInput {
        amendment_date: dt(date),
        reason: "Correction".into(),
        replacement: None,
    };
    let result = JournalService::amend_journal(ws_id, "PHP", user_id, journal_id, amendment).await?;
    Ok(result.reversal.header.id)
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
        let handmade = AccountService::create(ws_id, handmade).await?;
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

async fn uncoded_tax(ws_id: Uuid, from: &str, to: &str) -> laravel::Result<Vec<(String, Decimal)>> {
    let report = TaxExportService::tax_summary(ws_id, dt(from), dt(to)).await?;
    let accounts = report.uncoded_tax_accounts.into_iter();
    Ok(accounts.map(|a| (a.account_number, a.amount)).collect())
}

/// Tax on a line without a code is in no total, so the report names the account and the amount. The two together are
/// all the tax that the ledger has on the account. Paying the tax changes neither.
#[laravel::test]
async fn tax_without_a_tax_code_is_listed_next_to_the_totals(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let (from, to) = (dt("2026-06-01"), dt("2026-06-30"));
        let coded = [
            ("10200", None, "560", "0"),
            ("40100", Some("VAT-12"), "0", "500"),
            ("21100", Some("VAT-12"), "0", "60"),
        ];
        post(ws_id, user_id, &coded).await?;
        assert_eq!(uncoded_tax(ws_id, "2026-06-01", "2026-06-30").await?, []);

        let uncoded = [
            ("10200", None, "1120", "0"),
            ("40100", None, "0", "1000"),
            ("21100", None, "0", "120"),
        ];
        let payment = [("21100", None, "120", "0"), ("10200", None, "0", "120")];
        for entry in [&uncoded[..], &payment[..]] {
            post(ws_id, user_id, entry).await?;
            let report = TaxExportService::tax_summary(ws_id, from, to).await?;
            assert_eq!(report.output_vat_total, d("60"));
            assert_eq!(report.net_vat_payable, d("60"));
            let [listed] = report.uncoded_tax_accounts.as_slice() else {
                panic!("one account: {:?}", report.uncoded_tax_accounts);
            };
            assert_eq!(listed.account_name, "Output VAT Payable");
            assert_eq!(listed.amount, d("120"));

            let ledger = ReportService::general_ledger(ws_id, Some(listed.account_id), from, to).await?;
            let lines = ledger.accounts[0].lines.iter();
            let credited = lines.fold(d("0"), |sum, line| sum + line.credit.clone());
            assert_eq!(report.output_vat_total + listed.amount.clone(), credited);
        }

        // Rows of the journal import have no tax code.
        let rows = json!([
            { "row": 2, "category_number": "10200", "debit": "1120" },
            { "row": 3, "category_number": "40100", "credit": "1000" },
            { "row": 4, "category_number": "21100", "credit": "120" },
        ]);
        let mut request = json!({ "post": true, "rows": rows });
        for row in request["rows"].as_array_mut().expect("rows") {
            row["reference_number"] = json!("OR-1");
            row["date"] = json!("2026-08-15");
        }
        let request = serde_json::from_value(request).expect("import request");
        let import =
            LedgerTransferService::commit_journal_import(ws_id, "PHP", user_id, WorkspaceRole::Owner, &request).await?;
        assert_eq!(import.imported, 1, "{import:?}");
        let august = TaxExportService::tax_summary(ws_id, dt("2026-08-01"), dt("2026-08-31")).await?;
        assert_eq!(august.output_vat_total, d("0"));
        assert_eq!(
            uncoded_tax(ws_id, "2026-08-01", "2026-08-31").await?,
            [("21100".into(), d("120"))]
        );
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_reversal_takes_back_tax_without_a_tax_code(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let june = async || uncoded_tax(ws_id, "2026-06-01", "2026-06-30").await;
        let july = async || uncoded_tax(ws_id, "2026-07-01", "2026-07-31").await;

        let sale_and_purchase = [
            ("10200", None, "784", "0"),
            ("60100", None, "300", "0"),
            ("12000", None, "36", "0"),
            ("40100", None, "0", "994"),
            ("21100", None, "0", "120"),
            ("21200", None, "0", "6"),
        ];
        let entry = post(ws_id, user_id, &sale_and_purchase).await?;
        let settlement = [
            ("21100", None, "120", "0"),
            ("21200", None, "6", "0"),
            ("12000", None, "0", "36"),
            ("10200", None, "0", "90"),
        ];
        let settlement = post(ws_id, user_id, &settlement).await?;
        let all = |sign: &str| -> Vec<(String, Decimal)> {
            [("12000", "36"), ("21100", "120"), ("21200", "6")]
                .map(|(number, amount)| (number.into(), d(&format!("{sign}{amount}"))))
                .into()
        };
        assert_eq!(june().await?, all(""));

        reverse(ws_id, user_id, settlement, "2026-07-01").await?;
        assert_eq!(july().await?, []);

        let reversal = reverse(ws_id, user_id, entry, "2026-07-02").await?;
        assert_eq!(june().await?, all(""));
        assert_eq!(july().await?, all("-"));
        let entry_again = store_reversal(ws_id, user_id, reversal, "2026-07-03").await?;
        assert_eq!(july().await?, []);
        store_reversal(ws_id, user_id, entry_again, "2026-07-04").await?;
        assert_eq!(july().await?, all("-"));
        Ok(())
    })
    .await
}

/// Income tax that customers withheld is used on the income tax to pay. A returned sale lowers it.
#[laravel::test]
async fn income_tax_withheld_is_the_same_after_it_is_used(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let income_tax = account_input("21400", "Income Tax Payable", "liability", Some("tax_liability"));
        let income_tax_id = AccountService::create(ws_id, income_tax).await?.id;
        let withheld = async || -> laravel::Result<Decimal> {
            let june = TaxExportService::tax_summary(ws_id, dt("2026-06-01"), dt("2026-06-30")).await?;
            Ok(june.creditable_withholdings)
        };

        let sale = [
            ("10200", None, "1100", "0"),
            ("12100", None, "20", "0"),
            ("40100", None, "0", "1000"),
            ("21100", Some("VAT-12"), "0", "120"),
        ];
        post(ws_id, user_id, &sale).await?;
        let income_tax_return = [
            ("21400", None, "50", "0"),
            ("12100", None, "0", "20"),
            ("10200", None, "0", "30"),
        ];
        post(ws_id, user_id, &income_tax_return).await?;
        assert_eq!(withheld().await?, d("20"));

        let returned = [
            ("40100", None, "100", "0"),
            ("21100", Some("VAT-12"), "12", "0"),
            ("12100", None, "0", "2"),
            ("10200", None, "0", "110"),
        ];
        post(ws_id, user_id, &returned).await?;
        assert_eq!(withheld().await?, d("18"));

        // An account that is mapped as a tax account is a tax payable account without the subtype.
        let mapping_id = str::uuid();
        db::query!(
            "INSERT INTO category_mappings (id, workspace_id, mapping_type, source_key, account_id)
             VALUES ({mapping_id}, {ws_id}, 'tax', 'percentage_tax_payable', {income_tax_id})"
        )
        .insert()
        .await?;
        db::query!("UPDATE accounts SET subtype = NULL WHERE id = {income_tax_id}")
            .update()
            .await?;
        assert_eq!(withheld().await?, d("18"));
        Ok(())
    })
    .await
}

async fn preset_leaves_prepaid_rent_alone(subtype: Option<&'static str>, warning: &'static str) -> laravel::Result<()> {
    let (_, user_id, ws_id) = blank_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let prepaid = account_input("12100", "Prepaid rent", "asset", subtype);
        AccountService::create(ws_id, prepaid).await?;
        let preview = preview_coa_preset(ws_id, CoaPreset::PhilippinesSmb, "renumber").await?;
        assert!(
            preview
                .warnings
                .iter()
                .any(|w| w.contains(warning) && w.contains("Prepaid rent"))
        );

        apply_coa_preset_with_options(ws_id, CoaPreset::PhilippinesSmb, None, "renumber").await?;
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
    preset_leaves_prepaid_rent_alone(
        Some("prepaid_expenses"),
        "gets the number 12101: 12100 is used by Prepaid rent",
    )
    .await
}

#[laravel::test]
async fn preset_does_not_use_an_unrelated_account_without_a_subtype(_app: Application) -> laravel::Result<()> {
    preset_leaves_prepaid_rent_alone(None, "tax:cwt_receivable").await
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
        WorkspaceApiTokenService::create(
            ws_id,
            user_id,
            "buwiz-forms",
            vec!["tax:read".into()],
            ApiTokenLifetime::default(),
        )
        .await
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

#[laravel::test]
async fn a_control_account_moves_only_by_the_posted_entries_of_the_period(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let sale = [
            ("10200", None, "1120", "0"),
            ("40100", None, "0", "1000"),
            ("21100", Some("VAT12"), "0", "120"),
        ];
        let first = post(ws_id, user_id, &sale).await?;
        post(ws_id, user_id, &sale).await?;
        reverse(ws_id, user_id, first, "2026-07-05").await?;

        let mut accounts = None;
        for (from, to, output_vat) in [
            ("2026-05-01", "2026-05-31", "0"),
            ("2026-06-01", "2026-06-30", "240"),
            ("2026-07-01", "2026-07-31", "-120"),
            ("2026-06-15", "2026-07-05", "120"),
        ] {
            let deltas = TaxExportService::tax_summary(ws_id, dt(from), dt(to))
                .await?
                .control_account_deltas;
            for delta in &deltas {
                let expected = if delta.source_key == "output_vat" {
                    output_vat
                } else {
                    "0"
                };
                assert_eq!(delta.period_delta, d(expected), "{} from {from}", delta.source_key);
            }
            // Every mapped account is listed, also without a line in the period.
            let listed: Vec<_> = deltas.into_iter().map(|delta| delta.source_key).collect();
            assert!(listed.iter().any(|key| key == "output_vat"));
            assert_eq!(*accounts.get_or_insert_with(|| listed.clone()), listed);
        }
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_entry_counts_in_the_quarter_of_its_tax_day(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let last_quarter = async || TaxExportService::tax_summary(ws_id, dt("2026-10-01"), dt("2026-12-31")).await;
        let this_quarter = async || TaxExportService::tax_summary(ws_id, dt("2027-01-01"), dt("2027-03-31")).await;
        let (december, january) = (dt("2026-12-05"), dt("2027-01-18"));

        let rent = [
            ("60200", None, "15000", "0"),
            ("10200", None, "0", "14250"),
            ("21200", Some("EWT-WC100"), "0", "750"),
        ];
        let rent_back = rent.map(|(number, code, debit, credit)| (number, code, credit, debit));
        let entry = post_door_entry(ws_id, user_id, december, None, None, &rent).await?;
        assert_eq!(last_quarter().await?.ewt_payable_total, d("750"));
        post_door_entry(ws_id, user_id, january, Some(december), Some(entry), &rent_back).await?;
        assert_eq!(last_quarter().await?.ewt_payable_total, d("0"));
        assert_eq!(this_quarter().await?.ewt_payable_total, d("0"));

        // The other figures of the summary follow the tax day too.
        let sale = [
            ("10200", None, "1100", "0"),
            ("12100", None, "20", "0"),
            ("40100", None, "0", "1000"),
            ("21100", None, "0", "120"),
        ];
        let sale_back = sale.map(|(number, code, debit, credit)| (number, code, credit, debit));
        let output_vat = |report: &app::accounting::TaxSummaryReport| {
            let deltas = &report.control_account_deltas;
            deltas
                .iter()
                .find(|delta| delta.source_key == "output_vat")
                .map(|delta| delta.period_delta.clone())
        };
        let entry = post_door_entry(ws_id, user_id, december, None, None, &sale).await?;
        let before = last_quarter().await?;
        assert_eq!(before.income_sources[0].gross_amount, d("1000"));
        assert_eq!(before.creditable_withholdings, d("20"));
        assert_eq!(before.uncoded_tax_accounts[0].amount, d("120"));
        assert_eq!(output_vat(&before), Some(d("120")));
        post_door_entry(ws_id, user_id, january, Some(december), Some(entry), &sale_back).await?;
        for report in [last_quarter().await?, this_quarter().await?] {
            assert!(report.income_sources.is_empty());
            assert_eq!(report.creditable_withholdings, d("0"));
            assert!(report.uncoded_tax_accounts.is_empty());
            assert_eq!(output_vat(&report), Some(d("0")));
        }
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_entry_without_a_tax_day_counts_on_its_entry_date(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let sales = [("10200", None, "397100", "0"), ("40100", None, "0", "397100")];
        post_door_entry(ws_id, user_id, dt("2026-12-20"), None, None, &sales).await?;

        let last_quarter = TaxExportService::tax_summary(ws_id, dt("2026-10-01"), dt("2026-12-31")).await?;
        assert_eq!(last_quarter.income_sources.len(), 1);
        assert_eq!(last_quarter.income_sources[0].gross_amount, d("397100"));
        let this_quarter = TaxExportService::tax_summary(ws_id, dt("2027-01-01"), dt("2027-03-31")).await?;
        assert!(this_quarter.income_sources.is_empty());
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_posted_tax_day_never_changes(_app: Application) -> laravel::Result<()> {
    let (_, user_id, ws_id) = owner_and_workspace().await?;
    let sale = [("10200", None, "750", "0"), ("40100", None, "0", "750")];
    let (typed, saved_with_a_card) =
        with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            let day = dt("2026-12-05");
            let typed = post(ws_id, user_id, &sale).await?;
            Ok((
                typed,
                post_door_entry(ws_id, user_id, day, Some(day), None, &sale).await?,
            ))
        })
        .await?;

    for id in [typed, saved_with_a_card] {
        let refused = with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
            db::query!("UPDATE journal_headers SET tax_day = '2027-01-18', reference = 'moved' WHERE id = {id}")
                .update()
                .await?;
            Ok(())
        })
        .await
        .expect_err("a posted entry keeps its tax day");
        assert!(db::is_check_violation(&refused), "{refused:?}");
    }
    Ok(())
}
