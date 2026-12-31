use app::accounting::{
    AccountService, AmendJournalInput, CashFlowSection, CategoryActivityService, CoaPreset, CreateAccountInput,
    CreateFinancialAccountInput, CreateJournalInput, FinancialAccountService, JournalLineInput, JournalService,
    LedgerReadService, ReportService, TransactionKind, apply_coa_preset, classify_cash_flow_section,
};
use app::models::{User, WorkspaceRole};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db;
use laravel::hash;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::time::civil::Date;
use serde_json::{Value, json};

const SLUG: &str = "tie-co";

fn d(s: &str) -> Decimal {
    s.parse().expect("valid decimal literal")
}

fn dt(s: &str) -> Date {
    s.parse().expect("valid ISO date")
}

async fn owner_and_workspace() -> laravel::Result<(User, Uuid)> {
    let password = hash::make("password123").await?;
    let ws_id = str::uuid();
    let member_id = str::uuid();
    let user: User = with_admin_context(async move || {
        db::query!(
            "INSERT INTO users (name, email, password, email_verified_at, created_at, updated_at)
             VALUES ('Tie Owner', 'tie@example.com', {password}, now(), now(), now())"
        )
        .insert()
        .await?;
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email = 'tie@example.com'")
            .select_as()
            .await?;
        let user = users.remove(0);
        let user_id = i64::try_from(user.id).expect("user id fits i64");
        db::query!(
            "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
             VALUES ({ws_id}, 'Tie Co', {SLUG}, 'PHP', 'Asia/Manila', {user_id})"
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
    Ok((user, ws_id))
}

fn entry(date: &str, description: &str, debit: Uuid, credit: Uuid, amount: &str) -> CreateJournalInput {
    let line = |account_id, debit, credit| JournalLineInput {
        account_id,
        description: None,
        debit,
        credit,
        party_id: None,
        tax_code_id: None,
        dimension_id: None,
    };
    CreateJournalInput {
        entry_date: dt(date),
        transaction_type: TransactionKind::Journal,
        description: description.into(),
        reference: None,
        currency_code: "PHP".into(),
        exchange_rate: None,
        party_id: None,
        idempotency_key: None,
        lines: vec![line(debit, d(amount), d("0")), line(credit, d("0"), d(amount))],
    }
}

/// Every subtype that the account form offers for a balance-sheet account, by its part of the Cash Flow.
#[test]
fn every_subtype_of_the_account_form_has_its_part_of_the_cash_flow() {
    let form = include_str!("../resources/js/lib/coa.ts");
    let mut parts = [
        (CashFlowSection::Cash, Vec::new()),
        (CashFlowSection::Investing, Vec::new()),
        (CashFlowSection::Financing, Vec::new()),
    ];
    for account_type in ["asset", "liability", "equity"] {
        let (_, list) = form
            .split_once(&format!("    {account_type}: ["))
            .expect("subtype list");
        let (list, _) = list.split_once(']').expect("end of the list");
        let subtypes: Vec<&str> = list.split('\'').skip(1).step_by(2).collect();
        assert!(subtypes.len() > 5, "{account_type}: {subtypes:?}");
        for subtype in subtypes {
            let section = classify_cash_flow_section(account_type, Some(subtype));
            if let Some((_, names)) = parts.iter_mut().find(|(part, _)| *part == section) {
                names.push(subtype);
            }
        }
    }
    let [cash, investing, financing] = parts.map(|(_, names)| names);
    assert_eq!(cash, ["bank_accounts"]);
    let long_term_assets = [
        "fixed_assets",
        "goodwill",
        "intangible_assets",
        "investments",
        "other_long_term_assets",
        "shareholder_loans",
    ];
    assert_eq!(investing, long_term_assets);
    let debt_and_equity = [
        "convertible_notes",
        "long_term_debt",
        "other_long_term_liabilities",
        "short_term_debt",
        "additional_paid_in_capital",
        "common_stock",
        "other_comprehensive_income",
        "owner_draw",
        "owners_equity",
        "preferred_stock",
        "retained_earnings",
        "safes",
        "treasury_stock",
        "uncategorized_equity",
    ];
    assert_eq!(financing, debt_and_equity);

    // Money that an owner lent to the business is a loan received.
    let owner_loan = classify_cash_flow_section("liability", Some("shareholder_loans"));
    assert_eq!(owner_loan, CashFlowSection::Financing);
}

/// An account that is linked as a bank, cash or e-wallet account is cash on the dashboard and in the Cash Flow, also
/// without a subtype. The two agree with the ledger.
#[laravel::test]
async fn a_linked_money_account_is_cash_without_a_subtype(_app: Application) -> laravel::Result<()> {
    let (user, ws_id) = owner_and_workspace().await?;
    let user_id = i64::try_from(user.id).expect("user id fits i64");
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        apply_coa_preset(ws_id, "PHP", CoaPreset::PhilippinesSmb).await?;
        let accounts = AccountService::list(ws_id).await?;
        let sales = accounts.iter().find(|a| a.account_number == "40100").expect("sales").id;

        let mut linked = Vec::new();
        for (number, kind) in [
            ("10310", "bank"),
            ("10320", "cash"),
            ("10330", "ewallet"),
            ("10340", "other"),
        ] {
            let account = CreateAccountInput {
                parent_id: None,
                account_number: number.into(),
                name: format!("My {kind}"),
                account_type: "asset".into(),
                subtype: None,
                currency_code: Some("PHP".into()),
                description: None,
                bir_income_category: None,
                vat_classification: None,
                is_vat_exempt: false,
                default_atc_code: None,
            };
            let account_id = AccountService::create(ws_id, account).await?.id;
            let link = CreateFinancialAccountInput {
                account_id,
                name: format!("My {kind}"),
                institution_name: None,
                account_mask: None,
                account_kind: kind.into(),
                currency_code: None,
            };
            FinancialAccountService::create(ws_id, link).await?;
            for (date, amount) in [("2026-01-15", "100"), ("2026-02-15", "10")] {
                let input = entry(date, "Sale", account_id, sales, amount);
                JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
            }
            linked.push(account_id);
        }

        let (from, to) = (dt("2026-02-01"), dt("2026-02-28"));
        let mut in_ledger = d("0");
        for account in &linked[..3] {
            let ledger = ReportService::general_ledger(ws_id, Some(*account), from, to).await?;
            in_ledger += ledger.accounts[0].closing_balance.clone();
        }
        assert_eq!(in_ledger, d("330"));
        let dashboard = ReportService::dashboard_summary(ws_id, to).await?;
        assert_eq!(dashboard.cash_on_hand, in_ledger);
        let flow = ReportService::cash_flow(ws_id, from, to).await?;
        assert_eq!(flow.beginning_cash, d("300"));
        assert_eq!(flow.ending_cash, in_ledger);
        let changes: Vec<&str> = flow.operating_items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(changes, ["Change in My other"]);
        Ok(())
    })
    .await
}

/// The profit before the first day of the business year is retained earnings, and the profit from that day on is the net
/// income of the year. Both are the figures of the Profit & Loss for the same dates.
#[laravel::test]
async fn the_balance_sheet_shows_this_business_year_apart_from_earlier_years(app: Application) -> laravel::Result<()> {
    let (user, ws_id) = owner_and_workspace().await?;
    let user_id = i64::try_from(user.id).expect("user id fits i64");
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET fiscal_year_start_month = 7 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;

    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        apply_coa_preset(ws_id, "PHP", CoaPreset::PhilippinesSmb).await?;
        let accounts = AccountService::list(ws_id).await?;
        let number = |number: &str| {
            let account = accounts.iter().find(|a| a.account_number == number);
            account.expect("preset account").id
        };
        let (bank, capital, sales, expenses) = (number("10200"), number("30100"), number("40100"), number("60100"));
        for (date, debit, credit, amount) in [
            ("2025-08-10", bank, capital, "100"),
            ("2025-08-11", bank, sales, "500"),
            ("2026-06-30", bank, sales, "800"),
            ("2026-07-01", bank, sales, "20"),
            ("2027-01-31", expenses, bank, "5"),
            ("2027-07-01", bank, sales, "7"),
        ] {
            let input = entry(date, "Entry", debit, credit, amount);
            JournalService::create_journal(ws_id, "PHP", user_id, input, true).await?;
        }

        for (as_of, first_day, earlier, this_year) in [
            ("2026-06-30", "2025-07-01", "0", "1300"),
            ("2026-07-01", "2026-07-01", "1300", "20"),
            ("2027-01-31", "2026-07-01", "1300", "15"),
            ("2027-06-30", "2026-07-01", "1300", "15"),
            ("2027-07-01", "2027-07-01", "1315", "7"),
        ] {
            let sheet = ReportService::balance_sheet(ws_id, dt(as_of)).await?;
            assert_eq!(sheet.retained_earnings, d(earlier), "earlier years on {as_of}");
            assert_eq!(sheet.current_earnings, d(this_year), "this year on {as_of}");
            let pnl = ReportService::profit_and_loss(ws_id, dt(first_day), dt(as_of)).await?;
            assert_eq!(sheet.current_earnings, pnl.net_income, "P&L of the year to {as_of}");
            let before = ReportService::profit_and_loss(ws_id, dt("2020-01-01"), dt(first_day).yesterday()?).await?;
            assert_eq!(sheet.retained_earnings, before.net_income, "P&L before {first_day}");

            assert_eq!(sheet.total_equity, d("100") + d(earlier) + d(this_year));
            assert_eq!(sheet.total_assets, sheet.total_liabilities + sheet.total_equity);
            assert!(sheet.is_balanced);
        }
        Ok(())
    })
    .await?;

    let page: Value = app
        .get(format!(
            "/w/{SLUG}/financials?tab=balance-sheet&from=2027-01-01&to=2027-01-31"
        ))
        .acting_as(&user)
        .await
        .json();
    let sheet = &page["balanceSheet"];
    let amount = |field: &str| d(sheet[field].as_str().unwrap_or_else(|| panic!("{field}: {sheet}")));
    assert_eq!(amount("retained_earnings"), d("1300"));
    assert_eq!(amount("current_period_net_income"), d("15"));
    assert_eq!(sheet["year_label"], "Jul 2026 to Jun 2027");
    assert_eq!(amount("total_equity"), d("1415"));
    Ok(())
}

/// Entries are posted, voided and reversed over two months. Every report must give the same figures for the
/// same dates, whichever screen or assistant answer they come from.
#[laravel::test]
async fn every_report_agrees_after_voids_and_reversals_across_months(app: Application) -> laravel::Result<()> {
    let (user, ws_id) = owner_and_workspace().await?;
    let user_id = i64::try_from(user.id).expect("user id fits i64");

    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        apply_coa_preset(ws_id, "PHP", CoaPreset::PhilippinesSmb).await?;
        let accounts = AccountService::list(ws_id).await?;
        let number = |number: &str| {
            accounts
                .iter()
                .find(|a| a.account_number == number)
                .expect("preset account")
                .id
        };
        let (bank, sales, expenses) = (number("10200"), number("40100"), number("60100"));
        let other_income = accounts
            .iter()
            .find(|a| a.account_type == "other_income")
            .expect("other income account")
            .id;
        let repairs = AccountService::create(
            ws_id,
            CreateAccountInput {
                parent_id: Some(expenses),
                account_number: "60110".into(),
                name: "Repairs".into(),
                account_type: "expense".into(),
                subtype: None,
                currency_code: Some("PHP".into()),
                description: None,
                bir_income_category: None,
                vat_classification: None,
                is_vat_exempt: false,
                default_atc_code: None,
            },
        )
        .await?
        .id;

        let post = async |input| JournalService::create_journal(ws_id, "PHP", user_id, input, true).await;
        post(entry("2026-01-05", "January sale", bank, sales, "10000")).await?;
        let reversed = post(entry("2026-01-10", "Repair billed twice", repairs, bank, "1000")).await?;
        let corrected = post(entry("2026-01-12", "Repair, wrong amount", repairs, bank, "300")).await?;
        let voided = post(entry("2026-01-20", "Sale entered by mistake", bank, sales, "5000")).await?;
        post(entry("2026-02-10", "Interest", bank, other_income, "70")).await?;

        JournalService::void_journal(ws_id, user_id, voided.header.id).await?;
        for (journal, date, replacement) in [
            (reversed, "2026-02-05", None),
            (
                corrected,
                "2026-02-06",
                Some(entry("2026-02-06", "Repair, right amount", repairs, bank, "350")),
            ),
        ] {
            let amendment = AmendJournalInput {
                amendment_date: dt(date),
                reason: "Correction".into(),
                replacement,
            };
            JournalService::amend_journal(ws_id, "PHP", user_id, journal.header.id, amendment).await?;
        }

        let january = (dt("2026-01-01"), dt("2026-01-31"));
        let february = (dt("2026-02-01"), dt("2026-02-28"));
        let mut earned = d("0");
        for ((from, to), spent, net_income, cash, entries) in [
            (january, d("1300"), d("8700"), d("8700"), 2),
            (february, d("-950"), d("1020"), d("9720"), 3),
        ] {
            let pnl = ReportService::profit_and_loss(ws_id, from, to).await?;
            assert_eq!(pnl.total_expenses, spent, "P&L expenses to {to}");
            assert_eq!(pnl.net_income, net_income, "P&L net income to {to}");
            earned += &net_income;

            let (with_refs, ..) = ReportService::profit_and_loss_with_refs(ws_id, from, to, 5).await?;
            assert_eq!(with_refs.net_income, net_income, "assistant net income to {to}");
            let by_account = LedgerReadService::breakdown_profit_and_loss(ws_id, from, to, 5, 5).await?;
            assert_eq!(by_account.total, net_income, "assistant net income by account to {to}");
            let dashboard = ReportService::dashboard_summary(ws_id, to).await?;
            assert_eq!(dashboard.mtd_net_income, net_income, "dashboard net income to {to}");
            assert_eq!(dashboard.cash_on_hand, cash, "dashboard cash to {to}");
            let ledger = ReportService::general_ledger(ws_id, Some(bank), from, to).await?;
            assert_eq!(ledger.accounts[0].closing_balance, cash, "General Ledger cash to {to}");

            let trial = ReportService::trial_balance(ws_id, None, to).await?;
            assert!(trial.is_balanced);
            let bank_row = trial.rows.iter().find(|r| r.account_id == bank).expect("bank row");
            assert_eq!(
                &bank_row.net_debit - &bank_row.net_credit,
                cash,
                "Trial Balance cash to {to}"
            );

            let sheet = ReportService::balance_sheet(ws_id, to).await?;
            assert!(sheet.is_balanced);
            assert_eq!(sheet.total_assets, cash, "Balance Sheet assets to {to}");
            assert_eq!(sheet.current_earnings, earned, "Balance Sheet earnings to {to}");

            let flow = ReportService::cash_flow(ws_id, from, to).await?;
            assert!(flow.is_reconciled);
            assert_eq!(flow.net_income, net_income, "Cash Flow net income to {to}");
            assert_eq!(flow.ending_cash, cash, "Cash Flow ending cash to {to}");

            let page = CategoryActivityService::summary(ws_id, expenses, from, to, true).await?;
            assert_eq!(d(&page.total_amount), spent, "category page total to {to}");
            let rows = CategoryActivityService::transactions(ws_id, expenses, from, to, true).await?;
            let listed = rows.iter().fold(d("0"), |sum, row| sum + d(&row.total_amount));
            assert_eq!(listed, spent, "category page rows to {to}");
            assert_eq!(rows.len(), entries, "category page row count to {to}");
            let children = CategoryActivityService::child_stats(ws_id, expenses, from, to).await?;
            assert_eq!(
                d(&children[&repairs.to_string()].balance),
                spent,
                "child category to {to}"
            );

            let breakdown = LedgerReadService::breakdown_category(ws_id, expenses, from, to, true, 5, 5).await?;
            assert_eq!(breakdown.total, spent, "assistant breakdown to {to}");
            assert_eq!(breakdown.count, entries, "assistant breakdown count to {to}");
        }

        let months = CategoryActivityService::child_time_series(ws_id, expenses, january.0, february.1).await?;
        let monthly: Vec<Decimal> = months[&repairs.to_string()]
            .iter()
            .map(|point| d(&point.signed_value))
            .collect();
        assert_eq!(monthly, [d("1300"), d("-950")]);

        let ((current, current_count, _), (previous, previous_count, _)) = LedgerReadService::compare_category(
            ws_id, expenses, february.0, february.1, january.0, january.1, true, 5, 5,
        )
        .await?;
        assert_eq!((current, current_count), (d("-950"), 3));
        assert_eq!((previous, previous_count), (d("1300"), 2));
        Ok(())
    })
    .await?;

    // The rows of a query over both months, with what each is called and its amount.
    let query = async |measure: &str, group: &str, account_types: &[&str], order: &str| -> Vec<(String, Decimal)> {
        let answer: Value = app
            .post(format!("/w/{SLUG}/assistant/messages"))
            .acting_as(&user)
            .json(json!({
                "version": 2,
                "thread": str::uuid(),
                "turn": str::uuid(),
                "message": {
                    "kind": "operation",
                    "operation": "codemode.query",
                    "metric_version": 1,
                    "fields": {
                        "period": {"mode": "ranges", "ranges": [{"from": "2026-01-01", "to": "2026-02-28"}]},
                        "plan": {
                            "dataset": "posted_ledger_lines",
                            "measure": measure,
                            "group_by": [group],
                            "filters": {"account_types": account_types},
                            "order_by": order,
                            "limit": 10
                        }
                    }
                }
            }))
            .await
            .json();
        answer["result"]["rows"]
            .as_array()
            .unwrap_or_else(|| panic!("query rows: {answer}"))
            .iter()
            .map(|row| {
                (
                    row["group_labels"][0].as_str().expect("label").to_string(),
                    d(row["measure_value"].as_str().expect("measure")),
                )
            })
            .collect()
    };
    let rows = |rows: &[(&str, &str)]| -> Vec<(String, Decimal)> {
        rows.iter()
            .map(|(label, amount)| (label.to_string(), d(amount)))
            .collect()
    };
    let months = rows(&[("2026-01", "1300"), ("2026-02", "-950")]);
    for measure in ["net_activity", "balance_change"] {
        assert_eq!(
            query(measure, "month", &["expense"], "group_asc").await,
            months,
            "{measure}"
        );
    }
    // The net income of the Profit & Loss for each month, with its sign.
    assert_eq!(
        query("net_income", "month", &[], "group_asc").await,
        rows(&[("2026-01", "8700"), ("2026-02", "1020")])
    );
    assert_eq!(
        query("net_income", "account_type", &[], "measure_desc").await,
        rows(&[("revenue", "10000"), ("other_income", "70"), ("expense", "-350")])
    );
    // The largest income comes first, and money in the bank is an increase too.
    assert_eq!(
        query("balance_change", "account_type", &[], "measure_desc").await,
        rows(&[
            ("revenue", "10000"),
            ("asset", "9720"),
            ("expense", "350"),
            ("other_income", "70"),
        ])
    );
    assert_eq!(
        query(
            "balance_change",
            "account_type",
            &["revenue", "other_income"],
            "measure_asc"
        )
        .await,
        rows(&[("other_income", "70"), ("revenue", "10000")])
    );
    Ok(())
}
