use app::accounting::{
    AccountService, AmendJournalInput, CategoryActivityService, CoaPreset, CreateAccountInput, CreateJournalInput,
    JournalLineInput, JournalService, LedgerReadService, ReportService, TransactionKind, apply_coa_preset,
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
            "PHP",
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
                        "measure": "net_activity",
                        "group_by": ["month"],
                        "filters": {"account_types": ["expense"]},
                        "order_by": "group_asc",
                        "limit": 10
                    }
                }
            }
        }))
        .await
        .json();
    let monthly: Vec<(&str, Decimal)> = answer["result"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("query rows: {answer}"))
        .iter()
        .map(|row| {
            (
                row["group_keys"][0].as_str().expect("month"),
                d(row["measure_value"].as_str().expect("measure")),
            )
        })
        .collect();
    assert_eq!(monthly, [("2026-01", d("1300")), ("2026-02", d("-950"))]);
    Ok(())
}
