use app::accounting::journal::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
use app::assistant::codemode_query::{MAX_QUERY_ROWS, MAX_RESPONSE_BYTES};
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    numeric::Decimal,
    str::{self, Uuid},
    testing::MakesHttpRequests,
    time::civil::Date,
};
use serde_json::{Value, json};
use std::str::FromStr;

const ACTIVITY_PATH: &str = "/w/manila-trading/assistant/messages";

async fn demo() -> laravel::Result<(User, Workspace)> {
    seed_demo_workspaces().await?;
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        let mut workspaces: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_as()
            .await?;
        Ok((users.remove(0), workspaces.remove(0)))
    })
    .await
}

fn operation_payload(period: Value, plan: Value) -> Value {
    json!({
        "version": 2,
        "thread": str::uuid(),
        "turn": str::uuid(),
        "message": {
            "kind": "operation",
            "operation": "codemode.query",
            "metric_version": 1,
            "fields": {
                "period": period,
                "plan": plan,
            }
        }
    })
}

/// Asks for March 2027, a month without demo entries.
async fn ask(app: &Application, user: &User, plan: Value) -> Value {
    let period = json!({"mode": "ranges", "ranges": [{"from": "2027-03-01", "to": "2027-03-31"}]});
    let response = app
        .post(ACTIVITY_PATH)
        .acting_as(user)
        .json(operation_payload(period, plan))
        .await;
    response.assert_status(200);
    let mut body: Value = response.json();
    body["result"].take()
}

/// The accounts and dimensions that the entries of a test are posted to.
struct Books {
    workspace: Uuid,
    actor: i64,
    bank: Uuid,
    revenue: Uuid,
    expense: Uuid,
    department: Uuid,
    location: Uuid,
}

async fn books(user: &User, workspace: &Workspace) -> laravel::Result<Books> {
    let (ws_id, actor) = (workspace.id, i64::try_from(user.id).unwrap());
    with_workspace_context(ws_id, Some(actor), WorkspaceRole::Owner, async move |_| {
        let account = async |account_type: &str| -> laravel::Result<Uuid> {
            Ok(db::query!(
                "SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_type = {account_type} AND is_active
                 ORDER BY account_number LIMIT 1"
            )
            .scalar()
            .await?
            .expect("demo account"))
        };
        let (department, location) = (str::uuid(), str::uuid());
        db::query!(
            "INSERT INTO dimensions (id, workspace_id, dimension_type, code, name)
             VALUES ({department}, {ws_id}, 'department', 'FIELD-T', 'Field Operations'),
                    ({location}, {ws_id}, 'location', 'BAG-T', 'Baguio Branch')"
        )
        .insert()
        .await?;
        Ok(Books {
            workspace: ws_id,
            actor,
            bank: account("asset").await?,
            revenue: account("revenue").await?,
            expense: account("expense").await?,
            department,
            location,
        })
    })
    .await
}

fn line(account_id: Uuid, debit: &str, credit: &str, dimension_id: Option<Uuid>) -> JournalLineInput {
    JournalLineInput {
        account_id,
        description: None,
        debit: Decimal::from_str(debit).unwrap(),
        credit: Decimal::from_str(credit).unwrap(),
        party_id: None,
        tax_code_id: None,
        dimension_id,
    }
}

impl Books {
    /// Posts an entry in March 2027. `location` goes to the location column of the debit lines.
    async fn post(
        &self,
        transaction_type: TransactionKind,
        (currency_code, exchange_rate): (&str, Option<&str>),
        lines: Vec<JournalLineInput>,
        location: Option<Uuid>,
    ) -> laravel::Result<()> {
        let (ws_id, actor) = (self.workspace, self.actor);
        let input = CreateJournalInput {
            entry_date: Date::constant(2027, 3, 10),
            transaction_type,
            description: "March entry".to_string(),
            reference: None,
            currency_code: currency_code.to_string(),
            exchange_rate: exchange_rate.map(|rate| Decimal::from_str(rate).unwrap()),
            party_id: None,
            idempotency_key: None,
            lines,
        };
        with_workspace_context(ws_id, Some(actor), WorkspaceRole::Owner, async move |_| {
            let id = JournalService::create_journal(ws_id, "PHP", actor, input, false)
                .await?
                .header
                .id;
            db::query!(
                "UPDATE journal_lines SET location_dimension_id = {location}
                 WHERE workspace_id = {ws_id} AND journal_header_id = {id} AND debit > 0"
            )
            .update()
            .await?;
            JournalService::post_draft(ws_id, actor, id).await?;
            Ok(())
        })
        .await
    }
}

/// The labels, total debit, total credit and line count of each row.
fn rows(result: &Value) -> Value {
    result["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            json!([
                row["group_labels"],
                row["total_debit"],
                row["total_credit"],
                row["line_count"]
            ])
        })
        .collect()
}

#[laravel::test]
async fn codemode_query_groups_posted_lines_with_exact_scope_totals_and_truncation(
    app: Application,
) -> laravel::Result<()> {
    let (user, _ws) = demo().await?;

    // Group posted lines in Dec 1–14, 2026 by account_type (untruncated)
    let period = json!({"mode": "ranges", "ranges": [{"from": "2026-12-01", "to": "2026-12-14"}]});
    let full_plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "total_debit",
        "group_by": ["account_type"],
        "filters": {"exclude_reversals": true},
        "currency_mode": "functional",
        "order_by": "measure_desc",
        "limit": 50
    });

    let full_resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(period.clone(), full_plan))
        .await;
    full_resp.assert_status(200);
    let full_body: Value = full_resp.json();
    let full_res = &full_body["result"];
    assert_eq!(full_res["kind"], "result");
    assert_eq!(full_res["card"], "query_result");
    assert_eq!(full_res["exploratory"], true);
    assert_eq!(full_res["status_scope"], "posted");
    assert_eq!(full_res["rows_truncated"], false);
    assert_eq!(full_res["bytes_truncated"], false);
    let total_lines = full_res["total_matching_lines"].as_i64().unwrap();
    let total_journals = full_res["total_matching_journals"].as_i64().unwrap();
    assert!(total_lines > total_journals, "posted journals have >=2 lines each");
    assert!(full_res["source_refs"].as_array().unwrap().len() <= 10);
    assert!(full_res["rows"].as_array().unwrap().len() >= 2);

    // Same query with limit: 1 must report rows_truncated: true while preserving full scope totals
    let trunc_plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "total_debit",
        "group_by": ["account_type"],
        "filters": {"exclude_reversals": true},
        "currency_mode": "functional",
        "order_by": "measure_desc",
        "limit": 1
    });
    let trunc_resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(period, trunc_plan))
        .await;
    trunc_resp.assert_status(200);
    let trunc_body = trunc_resp.json();
    let trunc_res = &trunc_body["result"];
    assert_eq!(trunc_res["rows_truncated"], true);
    assert_eq!(trunc_res["returned_rows"], 1);
    assert_eq!(trunc_res["total_matching_lines"], total_lines);
    assert_eq!(trunc_res["total_matching_journals"], total_journals);
    assert_eq!(trunc_res["scope_total_debit"], full_res["scope_total_debit"]);

    // Empty period returns kind: "empty"
    let empty_period = json!({"mode": "ranges", "ranges": [{"from": "2020-01-01", "to": "2020-01-31"}]});
    let empty_plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "net_activity",
        "group_by": ["account_type"],
        "limit": 10
    });
    let empty_resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(empty_period, empty_plan))
        .await;
    empty_resp.assert_status(200);
    let empty_body = empty_resp.json();
    let empty_res = &empty_body["result"];
    assert_eq!(empty_res["kind"], "empty");
    assert_eq!(empty_res["total_matching_lines"], 0);
    assert_eq!(empty_res["returned_rows"], 0);

    Ok(())
}

#[laravel::test]
async fn codemode_query_split_journal_distinct_count_and_no_sensitive_memo_leak(
    app: Application,
) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let ws_id = workspace.id;
    let uid = i64::try_from(user.id).unwrap();

    // Create a 3-line split posted journal on 2026-06-15 with a synthetic secret marker in description/memo
    let (exp_a, exp_b, cash) = with_workspace_context(ws_id, Some(uid), WorkspaceRole::Owner, async move |_| {
        #[derive(db::FromRow)]
        struct AccRow {
            id: Uuid,
        }
        let exps: Vec<AccRow> = db::query!(
            "SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_type = 'expense' AND is_active = true ORDER BY account_number LIMIT 2"
        )
        .select_as()
        .await?;
        let cash: AccRow = db::query!(
            "SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_type = 'asset' AND is_active = true ORDER BY account_number LIMIT 1"
        )
        .select_as()
        .await?
        .remove(0);

        let input = CreateJournalInput {
            entry_date: Date::constant(2026, 12, 20),
            transaction_type: TransactionKind::Journal,
            description: "SECRET_MEMO_TOKEN_999 split expense".to_string(),
            reference: Some("SECRET_REF_TOKEN_999".to_string()),
            currency_code: "PHP".to_string(),
            exchange_rate: None,
            party_id: None,
            idempotency_key: None,
            lines: vec![
                JournalLineInput {
                    account_id: exps[0].id,
                    description: Some("LINE_SECRET_PASSWORD_123".to_string()),
                    debit: Decimal::from_str("300.00").unwrap(),
                    credit: Decimal::from(0_i64),
                    party_id: None,
                    tax_code_id: None,
                    dimension_id: None,
                },
                JournalLineInput {
                    account_id: exps[1].id,
                    description: Some("LINE_SECRET_API_KEY_456".to_string()),
                    debit: Decimal::from_str("200.00").unwrap(),
                    credit: Decimal::from(0_i64),
                    party_id: None,
                    tax_code_id: None,
                    dimension_id: None,
                },
                JournalLineInput {
                    account_id: cash.id,
                    description: Some("Cash credit".to_string()),
                    debit: Decimal::from(0_i64),
                    credit: Decimal::from_str("500.00").unwrap(),
                    party_id: None,
                    tax_code_id: None,
                    dimension_id: None,
                },
            ],
        };
        JournalService::create_journal(ws_id, &workspace.functional_currency, uid, input, true).await?;
        Ok((exps[0].id, exps[1].id, cash.id))
    })
    .await?;

    let period = json!({"mode": "ranges", "ranges": [{"from": "2026-12-20", "to": "2026-12-20"}]});
    let plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "journal_count",
        "group_by": ["dimension"],
        "filters": {"account_ids": [exp_a, exp_b, cash]},
        "limit": 10
    });

    let resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(period, plan))
        .await;
    resp.assert_status(200);
    let raw_text = resp.text();
    assert!(!raw_text.contains("SECRET_MEMO_TOKEN_999"));
    assert!(!raw_text.contains("SECRET_REF_TOKEN_999"));
    assert!(!raw_text.contains("LINE_SECRET_PASSWORD_123"));
    assert!(!raw_text.contains("LINE_SECRET_API_KEY_456"));

    let res = &serde_json::from_str::<Value>(&raw_text).unwrap()["result"];
    assert_eq!(res["total_matching_lines"], 3);
    assert_eq!(res["total_matching_journals"], 1);
    let row = &res["rows"][0];
    assert_eq!(row["group_labels"][0], "Unassigned");
    assert_eq!(row["line_count"], 3);
    assert_eq!(row["journal_count"], 1);
    assert_eq!(row["total_debit"], "500.00");
    assert_eq!(row["total_credit"], "500.00");

    Ok(())
}

#[laravel::test]
async fn codemode_query_validates_currency_mode_period_cap_and_rejects_raw_sql_fields(
    app: Application,
) -> laravel::Result<()> {
    let (user, _ws) = demo().await?;

    // Original currency monetary query without currency grouping must fail closed (422)
    let period = json!({"mode": "ranges", "ranges": [{"from": "2026-12-01", "to": "2026-12-14"}]});
    let bad_currency_plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "net_activity",
        "group_by": ["account_type"],
        "currency_mode": "original",
        "limit": 10
    });
    let resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(period.clone(), bad_currency_plan))
        .await;
    resp.assert_status(422);

    // A change in balance by month must name account types that increase on the same side (422)
    let mixed_balances_plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "balance_change",
        "group_by": ["month"],
        "limit": 10
    });
    let resp_mixed = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(period.clone(), mixed_balances_plan))
        .await;
    resp_mixed.assert_status(422);

    // Period > 366 days must fail closed (422)
    let huge_period = json!({"mode": "ranges", "ranges": [{"from": "2024-01-01", "to": "2026-12-31"}]});
    let ok_plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "net_activity",
        "group_by": ["account_type"],
        "limit": 10
    });
    let resp_huge = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(huge_period, ok_plan))
        .await;
    resp_huge.assert_status(422);

    // Unknown/raw SQL field inside plan must fail closed (deny_unknown_fields)
    let injected_plan = json!({
        "dataset": "posted_ledger_lines",
        "measure": "net_activity",
        "sql": "SELECT * FROM users"
    });
    let resp_sql = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(operation_payload(period, injected_plan))
        .await;
    resp_sql.assert_status(422);

    Ok(())
}

#[laravel::test]
async fn codemode_query_result_names_the_applied_filters(app: Application) -> laravel::Result<()> {
    let (user, _ws) = demo().await?;

    let filtered = ask(
        &app,
        &user,
        json!({
            "dataset": "posted_ledger_lines",
            "measure": "total_debit",
            "filters": {
                "account_types": ["expense"],
                "transaction_types": ["pay_out"],
                "account_ids": [str::uuid(), str::uuid()],
                "dimension_ids": [str::uuid()],
            }
        }),
    )
    .await;
    assert_eq!(filtered["account_types"], json!(["expense"]));
    assert_eq!(filtered["transaction_types"], json!(["pay_out"]));
    assert_eq!(filtered["account_filter_count"], 2);
    assert_eq!(filtered["dimension_filter_count"], 1);

    let (account, dimension) = (str::uuid(), str::uuid());
    let repeated = ask(
        &app,
        &user,
        json!({
            "dataset": "posted_ledger_lines",
            "measure": "total_debit",
            "filters": {
                "account_types": ["expense", "asset", "expense"],
                "transaction_types": ["pay_out", "pay_out", "pay_in"],
                "account_ids": [account, str::uuid(), account],
                "dimension_ids": [dimension, dimension],
            }
        }),
    )
    .await;
    assert_eq!(repeated["account_types"], json!(["expense", "asset"]));
    assert_eq!(repeated["transaction_types"], json!(["pay_out", "pay_in"]));
    assert_eq!(repeated["account_filter_count"], 2);
    assert_eq!(repeated["dimension_filter_count"], 1);

    let unfiltered = ask(
        &app,
        &user,
        json!({"dataset": "posted_ledger_lines", "measure": "total_debit"}),
    )
    .await;
    assert_eq!(unfiltered["account_types"], json!([]));
    assert_eq!(unfiltered["transaction_types"], json!([]));
    assert_eq!(unfiltered["account_filter_count"], 0);
    assert_eq!(unfiltered["dimension_filter_count"], 0);

    Ok(())
}

#[laravel::test]
async fn codemode_query_result_names_the_chosen_accounts_and_dimensions_of_the_workspace(
    app: Application,
) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let books = books(&user, &workspace).await?;
    let ws_id = workspace.id;
    let (accounts, elsewhere): (Vec<(Uuid, String)>, Uuid) = with_admin_context(async move || {
        let accounts = db::query!(
            "SELECT id, name FROM accounts WHERE workspace_id = {ws_id} ORDER BY account_number DESC LIMIT 7"
        )
        .select_as()
        .await?;
        let elsewhere = db::query!("SELECT id FROM accounts WHERE workspace_id <> {ws_id} LIMIT 1")
            .scalar()
            .await?
            .expect("account of another workspace");
        Ok((accounts, elsewhere))
    })
    .await?;
    let ids: Vec<Uuid> = [elsewhere, accounts[0].0]
        .into_iter()
        .chain(accounts.iter().map(|(id, _)| *id))
        .collect();
    let names: Vec<&String> = accounts.iter().take(5).map(|(_, name)| name).collect();

    let chosen = ask(
        &app,
        &user,
        json!({
            "dataset": "posted_ledger_lines",
            "measure": "total_debit",
            "filters": {
                "account_ids": ids,
                "dimension_ids": [books.location, books.department],
            }
        }),
    )
    .await;
    assert_eq!(chosen["account_filter_count"], 8);
    assert_eq!(chosen["account_names"], json!(names));
    assert_eq!(chosen["dimension_names"], json!(["Baguio Branch", "Field Operations"]));

    let unfiltered = ask(
        &app,
        &user,
        json!({"dataset": "posted_ledger_lines", "measure": "total_debit"}),
    )
    .await;
    assert_eq!(unfiltered["account_names"], json!([]));
    assert_eq!(unfiltered["dimension_names"], json!([]));
    Ok(())
}

#[laravel::test]
async fn codemode_query_groups_a_location_the_same_from_either_dimension_column(
    app: Application,
) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let books = books(&user, &workspace).await?;
    let (bank, expense) = (books.bank, books.expense);
    for (amount, dimension, location) in [
        ("120", Some(books.location), None),
        ("80", Some(books.department), Some(books.location)),
        ("5", None, None),
    ] {
        let lines = vec![line(expense, amount, "0", dimension), line(bank, "0", amount, None)];
        books
            .post(TransactionKind::PayOut, ("PHP", None), lines, location)
            .await?;
    }

    let key = |label: &Value| match label.as_str().unwrap() {
        "Baguio Branch" => books.location.to_string(),
        "Field Operations" => books.department.to_string(),
        _ => "unassigned".to_string(),
    };
    for (group_by, expected) in [
        (
            json!(["location"]),
            json!([
                [["Baguio Branch"], "200.00", "0.00", 2],
                [["Unassigned"], "5.00", "0.00", 1]
            ]),
        ),
        (
            json!(["dimension"]),
            json!([
                [["Unassigned"], "125.00", "0.00", 2],
                [["Field Operations"], "80.00", "0.00", 1]
            ]),
        ),
        (
            json!(["location", "dimension"]),
            json!([
                [["Baguio Branch", "Unassigned"], "120.00", "0.00", 1],
                [["Baguio Branch", "Field Operations"], "80.00", "0.00", 1],
                [["Unassigned", "Unassigned"], "5.00", "0.00", 1]
            ]),
        ),
        (
            json!(["dimension", "location"]),
            json!([
                [["Unassigned", "Baguio Branch"], "120.00", "0.00", 1],
                [["Field Operations", "Baguio Branch"], "80.00", "0.00", 1],
                [["Unassigned", "Unassigned"], "5.00", "0.00", 1]
            ]),
        ),
    ] {
        let result = ask(
            &app,
            &user,
            json!({
                "dataset": "posted_ledger_lines",
                "measure": "total_debit",
                "group_by": group_by,
                "filters": {"account_types": ["expense"]},
            }),
        )
        .await;
        assert_eq!(rows(&result), expected, "grouped by {group_by}");
        for row in result["rows"].as_array().unwrap() {
            let keys: Vec<_> = row["group_labels"].as_array().unwrap().iter().map(key).collect();
            assert_eq!(row["group_keys"], json!(keys), "keys grouped by {group_by}");
        }
    }

    Ok(())
}

#[laravel::test]
async fn codemode_query_filters_and_currency_modes_return_exact_amounts(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let books = books(&user, &workspace).await?;
    let (bank, revenue, expense) = (books.bank, books.revenue, books.expense);
    books
        .post(
            TransactionKind::PayOut,
            ("USD", Some("56")),
            vec![
                line(expense, "100", "0", Some(books.department)),
                line(bank, "0", "100", None),
            ],
            None,
        )
        .await?;
    books
        .post(
            TransactionKind::PayOut,
            ("PHP", None),
            vec![line(expense, "250.50", "0", None), line(bank, "0", "250.50", None)],
            Some(books.location),
        )
        .await?;
    books
        .post(
            TransactionKind::PayIn,
            ("PHP", None),
            vec![line(bank, "900", "0", None), line(revenue, "0", "900", None)],
            None,
        )
        .await?;

    let (mut answers, mut expected) = (json!({}), json!({}));
    for (name, options, expected_rows) in [
        (
            "functional currency",
            json!({"group_by": ["currency"]}),
            json!([[["USD"], "5600.00", "5600.00", 2], [["PHP"], "1150.50", "1150.50", 4]]),
        ),
        (
            "original currency",
            json!({"group_by": ["currency"], "currency_mode": "original"}),
            json!([[["PHP"], "1150.50", "1150.50", 4], [["USD"], "100.00", "100.00", 2]]),
        ),
        (
            "money out",
            json!({"group_by": ["account_type"], "filters": {"transaction_types": ["pay_out"]}}),
            json!([[["expense"], "5850.50", "0.00", 2], [["asset"], "0.00", "5850.50", 2]]),
        ),
        (
            "money in",
            json!({"group_by": ["account_type"], "filters": {"transaction_types": ["pay_in"]}}),
            json!([[["asset"], "900.00", "0.00", 1], [["revenue"], "0.00", "900.00", 1]]),
        ),
        (
            "money in and out",
            json!({"group_by": ["transaction_type"], "filters": {"transaction_types": ["pay_in", "pay_out"]}}),
            json!([
                [["pay_out"], "5850.50", "5850.50", 4],
                [["pay_in"], "900.00", "900.00", 2]
            ]),
        ),
        (
            "one department",
            json!({"group_by": ["dimension"], "filters": {"dimension_ids": [books.department]}}),
            json!([[["Field Operations"], "5600.00", "0.00", 1]]),
        ),
        (
            "one location",
            json!({"group_by": ["location"], "filters": {"dimension_ids": [books.location]}}),
            json!([[["Baguio Branch"], "250.50", "0.00", 1]]),
        ),
        (
            "every location",
            json!({"group_by": ["location"]}),
            json!([
                [["Unassigned"], "6500.00", "6750.50", 5],
                [["Baguio Branch"], "250.50", "0.00", 1]
            ]),
        ),
    ] {
        let mut plan = json!({"dataset": "posted_ledger_lines", "measure": "total_debit"});
        plan.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        answers[name] = rows(&ask(&app, &user, plan).await);
        expected[name] = expected_rows;
    }
    assert_eq!(answers, expected);

    Ok(())
}

#[laravel::test]
async fn codemode_query_drops_only_the_rows_that_do_not_fit_the_byte_limit(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let books = books(&user, &workspace).await?;
    let ws_id = books.workspace;
    let accounts: Vec<Uuid> = with_workspace_context(ws_id, Some(books.actor), WorkspaceRole::Owner, async move |_| {
        #[derive(db::FromRow)]
        struct Row {
            id: Uuid,
        }
        db::query!(
            "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance)
                 SELECT gen_random_uuid(), {ws_id}, 'WIDE-' || n, repeat('Long name ', 20) || n, 'expense', 'debit'
                 FROM generate_series(100, 219) AS n"
        )
        .insert()
        .await?;
        let rows: Vec<Row> =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number LIKE 'WIDE-%'")
                .select_as()
                .await?;
        Ok(rows.into_iter().map(|row| row.id).collect())
    })
    .await?;
    assert_eq!(accounts.len(), 120);
    let mut lines: Vec<_> = accounts.into_iter().map(|id| line(id, "1", "0", None)).collect();
    lines.push(line(books.bank, "0", "120", None));
    books.post(TransactionKind::Journal, ("PHP", None), lines, None).await?;

    let mut result = ask(
        &app,
        &user,
        json!({
            "dataset": "posted_ledger_lines",
            "measure": "total_debit",
            "group_by": ["account"],
            "filters": {"account_types": ["expense"]},
            "limit": MAX_QUERY_ROWS,
        }),
    )
    .await;
    assert_eq!(result["bytes_truncated"], true);
    assert_eq!(result["rows_truncated"], false);
    assert_eq!(result["total_matching_lines"], 120);
    let returned = result["rows"].as_array().unwrap().len();
    assert!(returned < 120, "all rows were returned");
    assert_eq!(result["returned_rows"], returned);

    assert!(result.to_string().len() <= MAX_RESPONSE_BYTES);
    // The query leaves 512 bytes for the fields that its caller adds, so one more row must not fit in the rest...
    let row_bytes = result["rows"][0].to_string().len() + 1;
    for field in ["card", "scope"] {
        result.as_object_mut().unwrap().remove(field);
    }
    result["kind"] = json!("query_result");
    let (bytes, limit) = (result.to_string().len(), MAX_RESPONSE_BYTES - 512);
    assert!(
        (limit - row_bytes + 1..=limit).contains(&bytes),
        "{returned} rows of {row_bytes} bytes make an answer of {bytes} bytes"
    );

    Ok(())
}
