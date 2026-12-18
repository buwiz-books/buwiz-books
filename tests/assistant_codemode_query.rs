use app::accounting::journal::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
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
    assert!(resp_sql.status().as_u16() >= 400, "raw sql field must be rejected");

    Ok(())
}
