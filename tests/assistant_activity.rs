use app::assistant::threads::{RecordTurn, record_turn};
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::with_admin_context;
use laravel::time::ToSpan;
use laravel::{db, foundation::Application, numeric::Decimal, str, testing::MakesHttpRequests};
use serde_json::{Value, json};

const PATH: &str = "/w/manila-trading/assistant/messages";
const THREADS_PATH: &str = "/w/manila-trading/assistant/threads";

async fn demo() -> laravel::Result<User> {
    seed_demo_workspaces().await?;
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        Ok(users.remove(0))
    })
    .await
}

fn operation(name: &str, fields: Value) -> Value {
    json!({"version":2,"thread":str::uuid(),"turn":str::uuid(),"message":{"kind":"operation","operation":name,"metric_version":1,"fields":fields}})
}

async fn send(app: &Application, user: &User, body: Value) -> Value {
    let response = app.post(PATH).acting_as(user).json(body.clone()).await;
    response.assert_status(200);
    let payload: Value = response.json();
    assert_eq!(payload["thread"], body["thread"]);
    assert_eq!(payload["turn"], body["turn"]);
    assert_eq!(payload["version"], 2);
    payload["result"].clone()
}

fn amount(value: &Value) -> Decimal {
    value.as_str().unwrap().parse().unwrap()
}

#[laravel::test]
async fn one_message_preserves_order_and_scope_for_repeated_and_exact_actions(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let month = json!({"mode":"month","year":2026,"month":12});
    let mut req = operation("ledger.account_activity", json!({}));
    let ledger =
        json!({"operation":"ledger.account_activity","metric_version":1,"fields":{"account":"10200","period":month}});
    let category =
        json!({"operation":"Category TOTAL","metric_version":1,"fields":{"category":"60400","period":month}});
    let day = json!({"operation":"/category","metric_version":1,"fields":{"category":"60400","period":{"mode":"date","date":"2026-12-01"}}});
    req["message"] = json!({"kind":"batch","actions":[day,ledger,category,ledger]});
    let reply = send(&app, &user, req).await;
    assert_eq!(reply["kind"], "batch");
    let results = reply["results"].as_array().unwrap();
    assert_eq!(results.len(), 4);
    assert_eq!(results[0]["kind"], "empty");
    assert_eq!(results[0]["operation"], "accounts.category_activity");
    assert_eq!(amount(&results[1]["metrics"][0]["net"]), Decimal::from(106550));
    assert_eq!(amount(&results[2]["metrics"][0]["net"]), Decimal::from(15000));
    assert_eq!(results[1]["metrics"], results[3]["metrics"]);
    assert_ne!(results[1]["scope"], results[3]["scope"]);
    Ok(())
}

#[laravel::test]
async fn a_bad_action_rejects_the_whole_batch_without_partial_results(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let mut req = operation("ledger.account_activity", json!({}));
    let valid = json!({"operation":"ledger.account_activity","metric_version":1,"fields":{"account":"10200","period":{"mode":"month","year":2026,"month":12}}});
    for actions in [json!([]), json!([valid]), json!([valid, valid, valid, valid, valid])] {
        req["message"] = json!({"kind":"batch","actions":actions});
        app.post(PATH)
            .acting_as(&user)
            .json(req.clone())
            .await
            .assert_status(422);
    }
    req["message"] = json!({"kind":"batch","actions":[valid,valid]});
    for fields in [
        json!({"account":"10200"}),
        json!({"account":["10200","10200"],"period":{"mode":"this_month"}}),
        json!({"account":"1020","period":{"mode":"this_month"}}),
        json!({"total":1}),
    ] {
        let mut bad = req.clone();
        bad["message"]["actions"][1]["fields"] = fields;
        app.post(PATH).acting_as(&user).json(bad).await.assert_status(422);
    }
    for key in [
        "account activ",
        "exceptions.summary",
        "category activity or account activity",
    ] {
        let mut bad = req.clone();
        bad["message"]["actions"][1]["operation"] = json!(key);
        assert_eq!(send(&app, &user, bad).await, json!({"kind":"unavailable"}));
    }
    req["message"]["actions"][1]["fields"]["account"] = json!({"id":str::uuid()});
    assert_eq!(send(&app, &user, req).await, json!({"kind":"denied"}));
    Ok(())
}

#[laravel::test]
async fn drafts_bind_scope_to_one_turn_and_cannot_replay(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let mut request = operation("ledger.account_activity", json!({"account":"10200"}));
    let choice = send(&app, &user, request.clone()).await;
    assert_eq!(choice["kind"], "choose");
    assert_eq!(choice["missing"], json!(["period"]));
    request["message"] =
        json!({"kind":"resume","draft":choice["draft"],"fields":{"period":{"mode":"month","year":2026,"month":12}}});
    let mut changed = request.clone();
    changed["message"]["fields"]["account"] = json!("60400");
    assert_eq!(send(&app, &user, changed).await["kind"], "unavailable");
    for key in ["thread", "turn"] {
        let mut other = request.clone();
        other[key] = json!(str::uuid());
        assert_eq!(send(&app, &user, other).await["kind"], "unavailable");
    }
    let result = send(&app, &user, request.clone()).await;
    assert_eq!(result["kind"], "result");
    assert_eq!(send(&app, &user, request.clone()).await["kind"], "unavailable");
    request["message"] = json!({"kind":"follow_up","scope":result["scope"]});
    let refreshed = send(&app, &user, request.clone()).await;
    assert_eq!(refreshed["metrics"], result["metrics"]);
    assert_eq!(send(&app, &user, request.clone()).await["kind"], "unavailable");
    request["message"]["scope"] = refreshed["scope"].clone();
    app.travel(6.minutes());
    assert_eq!(send(&app, &user, request).await["kind"], "unavailable");
    Ok(())
}

#[laravel::test]
async fn strict_activity_messages_never_fall_back_to_ai(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let mut req = operation(
        "accounts.category_activity",
        json!({"category":"60400","period":{"mode":"date","date":"2026-12-01"}}),
    );
    app.post(PATH).json(req.clone()).await.assert_status(401);
    assert_eq!(send(&app, &user, req.clone()).await["kind"], "empty");
    for (key, value) in [
        ("history", json!([])),
        ("version", json!(3)),
        ("images", json!([])),
        ("question", json!("chat")),
        ("user_approved", json!(true)),
    ] {
        let mut bad = req.clone();
        bad[key] = value;
        app.post(PATH).acting_as(&user).json(bad).await.assert_status(422);
    }
    for (key, value) in [
        ("status", json!("posted")),
        ("include_children", json!("no")),
        ("period", json!({"mode":"ranges","ranges":[]})),
        ("total", json!(100)),
        ("user_approved", json!(true)),
    ] {
        let mut bad = req.clone();
        bad["message"]["fields"][key] = value;
        app.post(PATH).acting_as(&user).json(bad).await.assert_status(422);
    }
    req["message"]["fields"]["category"] = json!({"id":str::uuid()});
    assert_eq!(send(&app, &user, req.clone()).await["kind"], "denied");
    for key in ["exceptions.summary", "not.a_handler"] {
        req["message"]["operation"] = json!(key);
        assert_eq!(send(&app, &user, req.clone()).await["kind"], "unavailable");
    }
    req["message"] = json!({"kind":"question","question":"Show activity"});
    assert_eq!(send(&app, &user, req).await["kind"], "unavailable");
    Ok(())
}

#[laravel::test]
async fn approval_decisions_only_accept_an_authenticated_action_reference(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let mut req = operation("ledger.account_activity", json!({}));
    for kind in ["approve", "revoke"] {
        req["message"] = json!({"kind":kind, "action_id":str::uuid(), "nonce":str::random(48)});
        app.post(PATH).json(req.clone()).await.assert_status(401);
        assert_eq!(send(&app, &user, req.clone()).await, json!({"kind":"unavailable"}));
        for (key, value) in [
            ("user_approved", json!(true)),
            ("fields", json!({"account":"10200"})),
            ("operation", json!("ledger.account_activity")),
            ("actor", json!(user.id)),
        ] {
            let mut bad = req.clone();
            bad["message"][key] = value;
            app.post(PATH).acting_as(&user).json(bad).await.assert_status(422);
        }
    }
    Ok(())
}

#[laravel::test]
async fn activity_matches_december_ledger_and_category_without_an_ai_provider(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let month = json!({"mode":"month","year":2026,"month":12});
    let result = send(
        &app,
        &user,
        operation("ledger.account_activity", json!({"account":"10200","period":month})),
    )
    .await;
    assert_eq!(result["kind"], "result");
    assert_eq!(result["currency"], "PHP");
    let metric = &result["metrics"][0];
    assert_eq!(metric["count"], 5);
    assert_eq!(amount(&metric["debit"]), Decimal::from(192900));
    assert_eq!(amount(&metric["credit"]), Decimal::from(86350));
    assert_eq!(amount(&metric["net"]), Decimal::from(106550));
    assert_eq!(
        amount(&metric["closing"]) - amount(&metric["opening"]),
        amount(&metric["net"])
    );
    let id = result["record"]["id"].as_str().unwrap();
    let page = app
        .get(format!(
            "/w/manila-trading/transactions?account_id={id}&statuses=posted&date_from=2026-12-01&date_to=2026-12-31"
        ))
        .acting_as(&user)
        .await;
    page.assert_status(200);
    let ledger: Value = page.json();
    for side in ["debit", "credit"] {
        let total = ledger["rows"]
            .as_array()
            .unwrap()
            .iter()
            .fold(Decimal::from(0), |sum, row| sum + amount(&row[side]));
        assert_eq!(amount(&metric[side]), total);
    }
    let utilities = send(
        &app,
        &user,
        operation("accounts.category_activity", json!({"category":"60400","period":month})),
    )
    .await;
    let summary = &utilities["metrics"][0];
    assert_eq!(amount(&summary["net"]), Decimal::from(15000));
    let payment = ledger["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == summary["journals"][0]["id"])
        .unwrap();
    assert_eq!(amount(&payment["credit"]), Decimal::from(16800));
    let category = utilities["record"]["id"].as_str().unwrap();
    let page = app
        .get(format!(
            "/w/manila-trading/accounts/category/{category}?from=2026-12-01&to=2026-12-31&include_children=true"
        ))
        .acting_as(&user)
        .await;
    page.assert_status(200);
    assert_eq!(amount(&page.json()["summary"]["total_amount"]), amount(&summary["net"]));
    Ok(())
}

#[laravel::test]
async fn profit_and_loss_matches_december_1_to_14_report_and_bounds_evidence(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let dec_1_14 = json!({"mode":"ranges","ranges":[{"from":"2026-12-01","to":"2026-12-14"}]});

    let result = send(
        &app,
        &user,
        operation("reports.profit_and_loss", json!({"period": dec_1_14})),
    )
    .await;
    assert_eq!(result["kind"], "result");
    assert_eq!(result["operation"], "reports.profit_and_loss");
    assert_eq!(result["currency"], "PHP");
    assert!(result.get("record").is_none());
    assert_eq!(result["filter"], json!({"status": "posted"}));

    let metric = &result["metrics"][0];
    assert_eq!(metric["from"], "2026-12-01");
    assert_eq!(metric["to"], "2026-12-14");
    assert_eq!(amount(&metric["revenue"]), Decimal::from(178500));
    assert_eq!(amount(&metric["net"]), Decimal::from(98500));
    let count = metric["count"].as_u64().unwrap() as usize;
    let journals = metric["journals"].as_array().unwrap();
    assert!(count > 0);
    assert!(journals.len() <= 10);
    assert_eq!(metric["omitted"].as_u64().unwrap() as usize, count - journals.len());

    let page = app
        .get("/w/manila-trading/reports/profit-and-loss?from=2026-12-01&to=2026-12-14")
        .acting_as(&user)
        .await;
    page.assert_status(200);
    let report: Value = page.json();
    assert_eq!(amount(&metric["revenue"]), amount(&report["total_revenue"]));
    assert_eq!(
        amount(&metric["cost_of_revenue"]),
        amount(&report["total_cost_of_revenue"])
    );
    assert_eq!(amount(&metric["gross_profit"]), amount(&report["gross_profit"]));
    assert_eq!(amount(&metric["expenses"]), amount(&report["total_expenses"]));
    assert_eq!(amount(&metric["operating_income"]), amount(&report["operating_income"]));
    assert_eq!(amount(&metric["other_income"]), amount(&report["total_other_income"]));
    assert_eq!(
        amount(&metric["other_expenses"]),
        amount(&report["total_other_expenses"])
    );
    assert_eq!(amount(&metric["net_other_income"]), amount(&report["net_other_income"]));
    assert_eq!(amount(&metric["net"]), amount(&report["net_income"]));

    // Aliases work and missing period asks only for period, then resumes once.
    for alias in ["/earnings", "Profit & Loss", "net income", "total earnings"] {
        let mut req = operation(alias, json!({}));
        let choice = send(&app, &user, req.clone()).await;
        assert_eq!(choice["kind"], "choose");
        assert_eq!(choice["operation"], "reports.profit_and_loss");
        assert_eq!(choice["missing"], json!(["period"]));
        req["message"] = json!({"kind":"resume","draft":choice["draft"],"fields":{"period": dec_1_14}});
        let resumed = send(&app, &user, req.clone()).await;
        assert_eq!(resumed["kind"], "result");
        assert_eq!(resumed["metrics"], result["metrics"]);
        assert_eq!(send(&app, &user, req).await["kind"], "unavailable");
    }

    // Empty period returns kind="empty" with zero totals and no journals.
    let empty = send(
        &app,
        &user,
        operation(
            "reports.profit_and_loss",
            json!({"period":{"mode":"date","date":"2026-01-01"}}),
        ),
    )
    .await;
    assert_eq!(empty["kind"], "empty");
    assert_eq!(empty["metrics"][0]["count"], 0);
    assert_eq!(amount(&empty["metrics"][0]["revenue"]), Decimal::from(0));
    assert_eq!(amount(&empty["metrics"][0]["net"]), Decimal::from(0));
    assert_eq!(empty["metrics"][0]["journals"], json!([]));

    // Unexpected fields are rejected with 422.
    for (field, value) in [
        ("account", json!("10200")),
        ("category", json!("60400")),
        ("status", json!("draft")),
        ("include_children", json!(false)),
    ] {
        let mut fields = json!({"period": dec_1_14});
        fields[field] = value;
        app.post(PATH)
            .acting_as(&user)
            .json(operation("reports.profit_and_loss", fields))
            .await
            .assert_status(422);
    }

    // Multi-range period preserves shared max_refs evidence budget across ranges.
    let split = send(
        &app,
        &user,
        operation(
            "reports.profit_and_loss",
            json!({
                "period": {
                    "mode": "ranges",
                    "ranges": [
                        {"from": "2026-12-01", "to": "2026-12-14"},
                        {"from": "2026-12-15", "to": "2026-12-31"}
                    ]
                }
            }),
        ),
    )
    .await;
    assert_eq!(split["kind"], "result");
    let split_metrics = split["metrics"].as_array().unwrap();
    assert_eq!(split_metrics.len(), 2);
    assert_eq!(amount(&split_metrics[0]["net"]), Decimal::from(98500));
    let total_refs: usize = split_metrics
        .iter()
        .map(|m| m["journals"].as_array().unwrap().len())
        .sum();
    assert!(total_refs <= 10);
    for m in split_metrics {
        let c = m["count"].as_u64().unwrap() as usize;
        let j = m["journals"].as_array().unwrap().len();
        assert_eq!(m["omitted"].as_u64().unwrap() as usize, c - j);
    }

    // Works inside a multi-action batch alongside account and category activity.
    let mut batch = operation("reports.profit_and_loss", json!({}));
    batch["message"] = json!({
        "kind": "batch",
        "actions": [
            {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec_1_14}},
            {"operation": "ledger.account_activity", "metric_version": 1, "fields": {"account": "10200", "period": {"mode":"month","year":2026,"month":12}}}
        ]
    });
    let batch_reply = send(&app, &user, batch).await;
    assert_eq!(batch_reply["kind"], "batch");
    assert_eq!(batch_reply["results"][0]["operation"], "reports.profit_and_loss");
    assert_eq!(
        amount(&batch_reply["results"][0]["metrics"][0]["net"]),
        Decimal::from(98500)
    );
    assert_eq!(batch_reply["results"][1]["operation"], "ledger.account_activity");
    Ok(())
}

#[laravel::test]
async fn largest_expense_preserves_ties_and_largest_journal_identifies_capital(
    app: Application,
) -> laravel::Result<()> {
    let user = demo().await?;

    // November 2026 largest expense: PO-000014 and PO-000015 tie at PHP 85,000.
    let nov = json!({"mode": "month", "year": 2026, "month": 11});
    let nov_expense = send(&app, &user, operation("ledger.largest_expense", json!({"period": nov}))).await;
    assert_eq!(nov_expense["kind"], "result");
    assert_eq!(nov_expense["operation"], "ledger.largest_expense");
    assert_eq!(nov_expense["currency"], "PHP");
    assert_eq!(nov_expense["filter"], json!({"status": "posted"}));
    assert!(nov_expense.get("record").is_none());

    let nov_metric = &nov_expense["metrics"][0];
    assert_eq!(nov_metric["from"], "2026-11-01");
    assert_eq!(nov_metric["to"], "2026-11-30");
    assert_eq!(amount(&nov_metric["amount"]), Decimal::from(85000));
    assert_eq!(nov_metric["tied"], true);
    assert_eq!(nov_metric["count"], 2);
    assert_eq!(nov_metric["omitted"], 0);
    let nov_entries = nov_metric["entries"].as_array().unwrap();
    let nov_numbers: Vec<&str> = nov_entries.iter().map(|e| e["number"].as_str().unwrap()).collect();
    assert_eq!(nov_numbers, vec!["PO-000015", "PO-000014"]);
    for e in nov_entries {
        assert_eq!(amount(&e["amount"]), Decimal::from(85000));
        assert_eq!(e["transaction_type"], "pay_out");
        assert_eq!(e["account_types"], json!(["expense"]));
    }
    let nov_journal_numbers: Vec<&str> = nov_metric["journals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["number"].as_str().unwrap())
        .collect();
    assert_eq!(nov_journal_numbers, nov_numbers);

    // Q4 2026 largest expense still returns the PO-000014 / PO-000015 tie (never JE-000001 capital or revenue).
    let q4 = json!({"mode": "quarter", "year": 2026, "quarter": 4});
    let q4_expense = send(&app, &user, operation("ledger.largest_expense", json!({"period": q4}))).await;
    assert_eq!(q4_expense["kind"], "result");
    assert_eq!(amount(&q4_expense["metrics"][0]["amount"]), Decimal::from(85000));
    assert_eq!(q4_expense["metrics"][0]["tied"], true);
    assert_eq!(q4_expense["metrics"][0]["count"], 2);
    let q4_expense_numbers: Vec<&str> = q4_expense["metrics"][0]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["number"].as_str().unwrap())
        .collect();
    assert_eq!(q4_expense_numbers, vec!["PO-000015", "PO-000014"]);

    // December 2026 largest expense: single winner PO-000016 (PHP 40,000 rent expense).
    let dec = json!({"mode": "month", "year": 2026, "month": 12});
    let dec_expense = send(&app, &user, operation("ledger.largest_expense", json!({"period": dec}))).await;
    assert_eq!(dec_expense["kind"], "result");
    assert_eq!(amount(&dec_expense["metrics"][0]["amount"]), Decimal::from(40000));
    assert_eq!(dec_expense["metrics"][0]["tied"], false);
    assert_eq!(dec_expense["metrics"][0]["count"], 1);
    assert_eq!(dec_expense["metrics"][0]["entries"][0]["number"], "PO-000016");

    // Q4 2026 largest journal: JE-000001 (PHP 500,000 owner initial capital infusion, asset + equity).
    let q4_journal = send(&app, &user, operation("ledger.largest_journal", json!({"period": q4}))).await;
    assert_eq!(q4_journal["kind"], "result");
    assert_eq!(q4_journal["operation"], "ledger.largest_journal");
    assert_eq!(q4_journal["currency"], "PHP");
    assert_eq!(q4_journal["filter"], json!({"status": "posted"}));
    assert!(q4_journal.get("record").is_none());
    let j_metric = &q4_journal["metrics"][0];
    assert_eq!(amount(&j_metric["amount"]), Decimal::from(500000));
    assert_eq!(j_metric["tied"], false);
    assert_eq!(j_metric["count"], 1);
    assert_eq!(j_metric["omitted"], 0);
    let je1 = &j_metric["entries"][0];
    assert_eq!(je1["number"], "JE-000001");
    assert_eq!(je1["date"], "2026-10-02");
    assert_eq!(je1["transaction_type"], "journal");
    assert!(je1["description"].as_str().unwrap().to_lowercase().contains("capital"));
    assert_eq!(je1["account_types"], json!(["asset", "equity"]));
    assert_eq!(j_metric["journals"][0]["number"], "JE-000001");

    // Aliases resolve identically.
    for alias in ["/largest", "Largest expense", "biggest spend"] {
        let via_alias = send(&app, &user, operation(alias, json!({"period": nov}))).await;
        assert_eq!(via_alias["operation"], "ledger.largest_expense");
        assert_eq!(via_alias["metrics"], nov_expense["metrics"]);
    }
    for alias in ["/topjournal", "Largest journal", "biggest entry"] {
        let via_alias = send(&app, &user, operation(alias, json!({"period": q4}))).await;
        assert_eq!(via_alias["operation"], "ledger.largest_journal");
        assert_eq!(via_alias["metrics"], q4_journal["metrics"]);
    }

    // Empty period returns kind="empty" with zero entries.
    let empty_period = json!({"mode": "month", "year": 2026, "month": 1});
    for op in ["ledger.largest_expense", "ledger.largest_journal"] {
        let empty = send(&app, &user, operation(op, json!({"period": empty_period}))).await;
        assert_eq!(empty["kind"], "empty");
        assert_eq!(empty["metrics"][0]["count"], 0);
        assert_eq!(empty["metrics"][0]["tied"], false);
        assert_eq!(empty["metrics"][0]["entries"], json!([]));
        assert_eq!(empty["metrics"][0]["journals"], json!([]));
    }

    // Unexpected fields are rejected with 422.
    app.post(PATH)
        .acting_as(&user)
        .json(operation(
            "ledger.largest_expense",
            json!({"period": nov, "account": "10200"}),
        ))
        .await
        .assert_status(422);
    app.post(PATH)
        .acting_as(&user)
        .json(operation(
            "ledger.largest_journal",
            json!({"period": q4, "status": "draft"}),
        ))
        .await
        .assert_status(422);

    // Mixed batch combines largest_expense and largest_journal cleanly.
    let mut batch = operation("ledger.largest_expense", json!({}));
    batch["message"] = json!({
        "kind": "batch",
        "actions": [
            {"operation": "ledger.largest_expense", "metric_version": 1, "fields": {"period": nov}},
            {"operation": "ledger.largest_journal", "metric_version": 1, "fields": {"period": q4}}
        ]
    });
    let batch_reply = send(&app, &user, batch).await;
    assert_eq!(batch_reply["kind"], "batch");
    assert_eq!(batch_reply["results"][0]["operation"], "ledger.largest_expense");
    assert_eq!(batch_reply["results"][0]["metrics"][0]["tied"], true);
    assert_eq!(batch_reply["results"][1]["operation"], "ledger.largest_journal");
    assert_eq!(
        batch_reply["results"][1]["metrics"][0]["entries"][0]["number"],
        "JE-000001"
    );
    Ok(())
}

#[laravel::test]
async fn reversed_expense_in_same_period_does_not_win_largest_expense(app: Application) -> laravel::Result<()> {
    use app::accounting::{AmendJournalInput, CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
    use app::tenancy::with_workspace_context;
    use laravel::str::Uuid;
    use laravel::time::civil::Date;

    let user = demo().await?;
    let (ws_id, cash_id, rent_id): (Uuid, Uuid, Uuid) = with_admin_context(async move || {
        let ws_id: Uuid = db::query!("SELECT id FROM workspaces WHERE slug = 'manila-trading'")
            .scalar()
            .await?
            .expect("demo workspace");
        let cash_id: Uuid =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = '10200'")
                .scalar()
                .await?
                .expect("cash account");
        let rent_id: Uuid = db::query!(
            "SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_type = 'expense' AND parent_id IS NOT NULL ORDER BY account_number ASC LIMIT 1"
        )
        .scalar()
        .await?
        .expect("expense account");
        Ok((ws_id, cash_id, rent_id))
    })
    .await?;

    let actor_id = i64::try_from(user.id).expect("user id fits i64");
    with_workspace_context(
        ws_id,
        Some(actor_id),
        app::models::WorkspaceRole::Owner,
        async move |_| {
            let orig = JournalService::create_journal(
                ws_id,
                "PHP",
                actor_id,
                CreateJournalInput {
                    entry_date: "2026-12-10".parse::<Date>().unwrap(),
                    transaction_type: TransactionKind::PayOut,
                    description: "Canceled duplicate wire".to_string(),
                    reference: Some("DUP-WIRE".to_string()),
                    currency_code: "PHP".to_string(),
                    exchange_rate: None,
                    party_id: None,
                    idempotency_key: None,
                    lines: vec![
                        JournalLineInput {
                            account_id: rent_id,
                            description: None,
                            debit: Decimal::from(999999),
                            credit: Decimal::from(0),
                            party_id: None,
                            tax_code_id: None,
                            dimension_id: None,
                        },
                        JournalLineInput {
                            account_id: cash_id,
                            description: None,
                            debit: Decimal::from(0),
                            credit: Decimal::from(999999),
                            party_id: None,
                            tax_code_id: None,
                            dimension_id: None,
                        },
                    ],
                },
                true,
            )
            .await?;

            JournalService::amend_journal(
                ws_id,
                "PHP",
                actor_id,
                orig.header.id,
                AmendJournalInput {
                    amendment_date: "2026-12-11".parse::<Date>().unwrap(),
                    reason: "Duplicate entry reversed".to_string(),
                    replacement: None,
                },
            )
            .await?;
            Ok(())
        },
    )
    .await?;

    let dec = json!({"mode": "month", "year": 2026, "month": 12});
    let dec_expense = send(&app, &user, operation("ledger.largest_expense", json!({"period": dec}))).await;
    assert_eq!(dec_expense["kind"], "result");
    assert_eq!(amount(&dec_expense["metrics"][0]["amount"]), Decimal::from(40000));
    assert_eq!(dec_expense["metrics"][0]["entries"][0]["number"], "PO-000016");
    Ok(())
}

#[laravel::test]
async fn compare_and_breakdown_run_on_verified_scope_and_explain_why_lower(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let thread = str::uuid();
    let dec_1_14 = json!({"mode": "ranges", "ranges": [{"from": "2026-12-01", "to": "2026-12-14"}]});

    // 1. Cash in Bank (10200) Dec 1-14 = PHP 106,550 vs Nov 1-14 = PHP 175,520 -> delta = -PHP 68,970.
    let cash_req = json!({
        "version": 2,
        "thread": thread,
        "turn": str::uuid(),
        "message": {
            "kind": "operation",
            "operation": "ledger.account_activity",
            "metric_version": 1,
            "fields": {"account": "10200", "period": dec_1_14}
        }
    });
    let cash = send(&app, &user, cash_req).await;
    assert_eq!(cash["kind"], "result");
    assert_eq!(amount(&cash["metrics"][0]["net"]), Decimal::from(106550));
    let cash_scope = cash["scope"].as_str().unwrap().to_string();

    let cmp = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "analysis.compare",
                "metric_version": 1,
                "fields": {"scope": cash_scope}
            }
        }),
    )
    .await;
    assert_eq!(cmp["kind"], "result");
    assert_eq!(cmp["operation"], "analysis.compare");
    assert_eq!(cmp["target_operation"], "ledger.account_activity");
    assert_eq!(cmp["record"]["label"], cash["record"]["label"]);
    let cm = &cmp["metrics"][0];
    assert_eq!(cm["from"], "2026-12-01");
    assert_eq!(cm["to"], "2026-12-14");
    assert_eq!(cm["prior_from"], "2026-11-01");
    assert_eq!(cm["prior_to"], "2026-11-14");
    assert_eq!(amount(&cm["current"]["net"]), Decimal::from(106550));
    assert_eq!(amount(&cm["previous"]["net"]), Decimal::from(175520));
    assert_eq!(amount(&cm["delta"]), Decimal::from(-68970));
    assert!(cm["journals"].as_array().unwrap().len() <= 10);

    // 2. Breakdown chained on compare's returned scope: exact sum(contributors) + remainder == total.
    let bd = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "analysis.breakdown",
                "metric_version": 1,
                "fields": {"scope": cmp["scope"]}
            }
        }),
    )
    .await;
    assert_eq!(bd["kind"], "result");
    assert_eq!(bd["operation"], "analysis.breakdown");
    assert_eq!(bd["target_operation"], "ledger.account_activity");
    let bm = &bd["metrics"][0];
    assert_eq!(amount(&bm["total"]), Decimal::from(106550));
    let mut sum = amount(&bm["remainder"]);
    for c in bm["contributors"].as_array().unwrap() {
        sum += amount(&c["amount"]);
    }
    assert_eq!(sum, Decimal::from(106550));

    // 2b. Credit-normal account (40100 Sales Revenue) breakdown matches account_activity sign (positive).
    let rev_act = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "ledger.account_activity",
                "metric_version": 1,
                "fields": {"account": "40100", "period": dec_1_14}
            }
        }),
    )
    .await;
    assert_eq!(rev_act["kind"], "result");
    let rev_net = amount(&rev_act["metrics"][0]["net"]);
    assert!(rev_net > Decimal::from(0));
    let rev_bd = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "analysis.breakdown",
                "metric_version": 1,
                "fields": {"scope": rev_act["scope"]}
            }
        }),
    )
    .await;
    assert_eq!(rev_bd["kind"], "result");
    assert_eq!(amount(&rev_bd["metrics"][0]["total"]), rev_net);
    let mut rev_sum = amount(&rev_bd["metrics"][0]["remainder"]);
    for c in rev_bd["metrics"][0]["contributors"].as_array().unwrap() {
        rev_sum += amount(&c["amount"]);
    }
    assert_eq!(rev_sum, rev_net);

    // 3. P&L Dec 1-14 breakdown & compare: contributors + remainder == net income (98,500).
    let pnl = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "reports.profit_and_loss",
                "metric_version": 1,
                "fields": {"period": dec_1_14}
            }
        }),
    )
    .await;
    assert_eq!(pnl["kind"], "result");
    let pnl_bd = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "analysis.breakdown",
                "metric_version": 1,
                "fields": {"scope": pnl["scope"]}
            }
        }),
    )
    .await;
    assert_eq!(pnl_bd["kind"], "result");
    assert_eq!(pnl_bd["target_operation"], "reports.profit_and_loss");
    let pbm = &pnl_bd["metrics"][0];
    assert_eq!(amount(&pbm["total"]), Decimal::from(98500));
    let mut pnl_sum = amount(&pbm["remainder"]);
    for c in pbm["contributors"].as_array().unwrap() {
        pnl_sum += amount(&c["amount"]);
    }
    assert_eq!(pnl_sum, Decimal::from(98500));

    // 4. Fail-closed checks: missing or unknown/cross-thread scope -> unavailable; malformed -> 422.
    for follow_up in ["analysis.compare", "analysis.breakdown"] {
        assert_eq!(
            send(&app, &user, operation(follow_up, json!({}))).await,
            json!({"kind":"unavailable","reason":"needs_result"})
        );
    }

    let foreign = send(
        &app,
        &user,
        operation("analysis.compare", json!({"scope": cash["scope"]})),
    )
    .await;
    assert_eq!(foreign["kind"], "unavailable");

    app.post(PATH)
        .acting_as(&user)
        .json(operation("analysis.compare", json!({"scope": "not-a-uuid"})))
        .await
        .assert_status(422);
    Ok(())
}

#[laravel::test]
async fn a_profit_and_loss_comparison_names_every_part_of_the_change(app: Application) -> laravel::Result<()> {
    use app::accounting::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
    use app::tenancy::with_workspace_context;
    use laravel::str::Uuid;

    let user = demo().await?;
    let actor_id = i64::try_from(user.id).expect("user id fits i64");
    let ws_id: Uuid = with_admin_context(async move || {
        db::query!("SELECT id FROM workspaces WHERE slug = 'manila-trading'")
            .scalar()
            .await
    })
    .await?
    .expect("demo workspace");
    with_workspace_context(ws_id, Some(actor_id), WorkspaceRole::Owner, async move |_| {
        for (day, account, amount) in [
            ("2026-12-28", "80100", 500),
            ("2026-12-29", "80100", 1200),
            ("2026-12-30", "80100", 1200),
            ("2026-12-30", "50100", 300),
        ] {
            let mut lines = Vec::new();
            for (number, debit, credit) in [(account, amount, 0), ("10200", 0, amount)] {
                let account_id: Uuid =
                    db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
                        .scalar()
                        .await?
                        .expect("demo account");
                lines.push(JournalLineInput {
                    account_id,
                    description: None,
                    debit: Decimal::from(debit),
                    credit: Decimal::from(credit),
                    party_id: None,
                    tax_code_id: None,
                    dimension_id: None,
                });
            }
            JournalService::create_journal(
                ws_id,
                "PHP",
                actor_id,
                CreateJournalInput {
                    entry_date: day.parse().unwrap(),
                    transaction_type: TransactionKind::PayOut,
                    description: format!("{account} on {day}"),
                    reference: None,
                    currency_code: "PHP".to_string(),
                    exchange_rate: None,
                    party_id: None,
                    idempotency_key: None,
                    lines,
                },
                true,
            )
            .await?;
        }
        Ok(())
    })
    .await?;

    let thread = str::uuid();
    for (day, cost_of_revenue, net_other_income, net) in [("2026-12-29", 0, -700, -700), ("2026-12-30", 300, 0, -300)] {
        let mut read = operation("reports.profit_and_loss", json!({"period":{"mode":"date","date":day}}));
        read["thread"] = json!(thread);
        let result = send(&app, &user, read).await;
        let mut compare = operation("analysis.compare", json!({"scope":result["scope"]}));
        compare["thread"] = json!(thread);
        let comparison = send(&app, &user, compare).await;
        let change = &comparison["metrics"][0];
        assert_eq!(
            [
                "revenue_delta",
                "cost_of_revenue_delta",
                "expenses_delta",
                "net_other_income_delta",
                "delta"
            ]
            .map(|part| amount(&change[part])),
            [0, cost_of_revenue, 0, net_other_income, net].map(Decimal::from),
            "{day}: {comparison}"
        );
        assert_eq!(
            amount(&change["revenue_delta"])
                - amount(&change["cost_of_revenue_delta"])
                - amount(&change["expenses_delta"])
                + amount(&change["net_other_income_delta"]),
            amount(&change["delta"])
        );
    }
    Ok(())
}

#[laravel::test]
async fn category_breakdown_nets_reversals_and_zero_net_transfers(app: Application) -> laravel::Result<()> {
    use app::accounting::{AmendJournalInput, CreateJournalInput, JournalLineInput, JournalService, TransactionKind};
    use app::tenancy::with_workspace_context;
    use laravel::str::Uuid;
    use laravel::time::civil::Date;

    let user = demo().await?;
    let ws_id: Uuid = with_admin_context(async move || {
        let ws_id: Uuid = db::query!("SELECT id FROM workspaces WHERE slug = 'manila-trading' LIMIT 1")
            .scalar()
            .await?
            .expect("demo workspace");
        Ok(ws_id)
    })
    .await?;
    let actor_id = i64::try_from(user.id).expect("user id fits i64");

    with_workspace_context(
        ws_id,
        Some(actor_id),
        app::models::WorkspaceRole::Owner,
        async move |_| {
            let cash: Uuid =
                db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = '10200' LIMIT 1")
                    .scalar()
                    .await?
                    .expect("cash account");
            let sub_a: Uuid =
                db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = '60410' LIMIT 1")
                    .scalar()
                    .await?
                    .expect("60410 account");
            let sub_b: Uuid =
                db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = '60420' LIMIT 1")
                    .scalar()
                    .await?
                    .expect("60420 account");

            let orig = JournalService::create_journal(
                ws_id,
                "PHP",
                actor_id,
                CreateJournalInput {
                    entry_date: "2026-12-10".parse::<Date>().unwrap(),
                    transaction_type: TransactionKind::PayOut,
                    description: "Reversed utility".to_string(),
                    reference: None,
                    currency_code: "PHP".to_string(),
                    exchange_rate: None,
                    party_id: None,
                    idempotency_key: None,
                    lines: vec![
                        JournalLineInput {
                            account_id: sub_a,
                            description: None,
                            debit: Decimal::from(50000),
                            credit: Decimal::from(0),
                            party_id: None,
                            tax_code_id: None,
                            dimension_id: None,
                        },
                        JournalLineInput {
                            account_id: cash,
                            description: None,
                            debit: Decimal::from(0),
                            credit: Decimal::from(50000),
                            party_id: None,
                            tax_code_id: None,
                            dimension_id: None,
                        },
                    ],
                },
                true,
            )
            .await?;
            JournalService::amend_journal(
                ws_id,
                "PHP",
                actor_id,
                orig.header.id,
                AmendJournalInput {
                    amendment_date: "2026-12-11".parse::<Date>().unwrap(),
                    reason: "Reversed utility test".to_string(),
                    replacement: None,
                },
            )
            .await?;

            JournalService::create_journal(
                ws_id,
                "PHP",
                actor_id,
                CreateJournalInput {
                    entry_date: "2026-12-12".parse::<Date>().unwrap(),
                    transaction_type: TransactionKind::PayOut,
                    description: "Internal utility reclass".to_string(),
                    reference: None,
                    currency_code: "PHP".to_string(),
                    exchange_rate: None,
                    party_id: None,
                    idempotency_key: None,
                    lines: vec![
                        JournalLineInput {
                            account_id: sub_a,
                            description: None,
                            debit: Decimal::from(12000),
                            credit: Decimal::from(0),
                            party_id: None,
                            tax_code_id: None,
                            dimension_id: None,
                        },
                        JournalLineInput {
                            account_id: sub_b,
                            description: None,
                            debit: Decimal::from(0),
                            credit: Decimal::from(12000),
                            party_id: None,
                            tax_code_id: None,
                            dimension_id: None,
                        },
                    ],
                },
                true,
            )
            .await?;
            Ok(())
        },
    )
    .await?;

    let thread = str::uuid();
    let dec = json!({"mode": "month", "year": 2026, "month": 12});
    let cat = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "accounts.category_activity",
                "metric_version": 1,
                "fields": {"category": "60400", "period": dec, "include_children": true}
            }
        }),
    )
    .await;
    assert_eq!(cat["kind"], "result");
    let cat_total = amount(&cat["metrics"][0]["net"]);
    let cat_count = cat["metrics"][0]["count"].as_u64().unwrap();

    let bd = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "analysis.breakdown",
                "metric_version": 1,
                "fields": {"scope": cat["scope"]}
            }
        }),
    )
    .await;
    assert_eq!(bd["kind"], "result");
    assert_eq!(amount(&bd["metrics"][0]["total"]), cat_total);
    assert_eq!(bd["metrics"][0]["count"].as_u64().unwrap(), cat_count);
    Ok(())
}

#[laravel::test]
async fn workflow_binds_step_outputs_and_stops_on_failure_or_cancel(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let thread = str::uuid();
    let dec14 = json!({"mode": "ranges", "ranges": [{"from": "2026-12-01", "to": "2026-12-14"}]});

    // 1. 3-step workflow: account_activity -> compare (from step 0) -> breakdown (from step 1)
    let wf = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "workflow",
                "steps": [
                    {
                        "operation": "ledger.account_activity",
                        "metric_version": 1,
                        "fields": {"account": "10200", "period": dec14}
                    },
                    {
                        "operation": "analysis.compare",
                        "metric_version": 1,
                        "bind": {"scope": {"from_step": 0, "output": "scope"}}
                    },
                    {
                        "operation": "analysis.breakdown",
                        "metric_version": 1,
                        "bind": {"scope": {"from_step": 1, "output": "scope"}}
                    }
                ]
            }
        }),
    )
    .await;
    assert_eq!(wf["kind"], "workflow");
    assert_eq!(wf["status"], "completed");
    assert_eq!(wf["steps"].as_array().unwrap().len(), 3);
    assert_eq!(wf["steps"][0]["status"], "done");
    assert_eq!(
        amount(&wf["steps"][0]["result"]["metrics"][0]["net"]),
        Decimal::from(106_550)
    );
    assert_eq!(wf["steps"][1]["status"], "done");
    assert_eq!(
        amount(&wf["steps"][1]["result"]["metrics"][0]["delta"]),
        Decimal::from(-68_970)
    );
    assert_eq!(wf["steps"][2]["status"], "done");
    assert_eq!(
        amount(&wf["steps"][2]["result"]["metrics"][0]["total"]),
        Decimal::from(106_550)
    );

    // 2. Step count cap (<2 or >4) and invalid bindings fail with 422 before execution
    app.post(PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "workflow",
                "steps": [
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}},
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}},
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}},
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}},
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}}
                ]
            }
        }))
        .await
        .assert_status(422);

    app.post(PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "workflow",
                "steps": [
                    {
                        "operation": "analysis.compare",
                        "metric_version": 1,
                        "bind": {"scope": {"from_step": 1, "output": "scope"}}
                    },
                    {
                        "operation": "reports.profit_and_loss",
                        "metric_version": 1,
                        "fields": {"period": dec14}
                    }
                ]
            }
        }))
        .await
        .assert_status(422);

    // 3. Stop on failure: step 0 succeeds, step 1 fails gate, step 2 is skipped
    let stopped = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "workflow",
                "steps": [
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}},
                    {"operation": "reports.balance_sheet", "metric_version": 1, "fields": {}},
                    {
                        "operation": "analysis.compare",
                        "metric_version": 1,
                        "bind": {"scope": {"from_step": 0, "output": "scope"}}
                    }
                ]
            }
        }),
    )
    .await;
    assert_eq!(stopped["kind"], "workflow");
    assert_eq!(stopped["status"], "failed");
    assert_eq!(stopped["steps"][0]["status"], "done");
    assert_eq!(stopped["steps"][1]["status"], "failed");
    assert_eq!(stopped["steps"][1]["result"]["kind"], "unavailable");
    assert_eq!(stopped["steps"][2]["status"], "skipped");
    assert!(stopped["steps"][2].get("result").is_none());

    // 3b. Unresolved account on a later step preserves earlier results and marks failed/skipped
    let unresolved = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "workflow",
                "steps": [
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}},
                    {
                        "operation": "ledger.account_activity",
                        "metric_version": 1,
                        "fields": {"account": "Nonexistent Account 99999", "period": dec14}
                    },
                    {
                        "operation": "analysis.compare",
                        "metric_version": 1,
                        "bind": {"scope": {"from_step": 0, "output": "scope"}}
                    }
                ]
            }
        }),
    )
    .await;
    assert_eq!(unresolved["kind"], "workflow");
    assert_eq!(unresolved["status"], "failed");
    assert_eq!(unresolved["steps"][0]["status"], "done");
    assert_eq!(
        amount(&unresolved["steps"][0]["result"]["metrics"][0]["net"]),
        Decimal::from(98_500)
    );
    assert_eq!(unresolved["steps"][1]["status"], "failed");
    assert_eq!(unresolved["steps"][1]["result"]["kind"], "choose");
    assert_eq!(unresolved["steps"][2]["status"], "skipped");

    // 4. Cancel on the turn stops remaining steps
    let cancelled_turn = str::uuid();
    let cancel_res = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": cancelled_turn,
            "message": {"kind": "cancel"}
        }),
    )
    .await;
    assert_eq!(cancel_res["kind"], "cancelled");

    let cancelled_wf = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": cancelled_turn,
            "message": {
                "kind": "workflow",
                "steps": [
                    {"operation": "reports.profit_and_loss", "metric_version": 1, "fields": {"period": dec14}},
                    {
                        "operation": "analysis.compare",
                        "metric_version": 1,
                        "bind": {"scope": {"from_step": 0, "output": "scope"}}
                    }
                ]
            }
        }),
    )
    .await;
    assert_eq!(cancelled_wf["kind"], "workflow");
    assert_eq!(cancelled_wf["status"], "cancelled");
    assert_eq!(cancelled_wf["steps"][0]["status"], "cancelled");
    assert_eq!(cancelled_wf["steps"][1]["status"], "cancelled");
    Ok(())
}

#[laravel::test]
async fn an_action_over_the_size_limit_is_refused_and_not_saved(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let small = json!({"operation":"not.a_handler","metric_version":1,"fields":{}});
    let mut long_name = small.clone();
    long_name["operation"] = json!("n".repeat(5_000));
    let mut large_fields = small.clone();
    large_fields["fields"] = json!({"note":"x".repeat(100_000)});
    for large in [long_name, large_fields] {
        let mut single = large.clone();
        single["kind"] = json!("operation");
        for message in [
            single,
            json!({"kind":"batch","actions":[small,large]}),
            json!({"kind":"workflow","steps":[small,large]}),
        ] {
            let thread = str::uuid();
            app.post(PATH)
                .acting_as(&user)
                .json(json!({"version":2,"thread":thread,"turn":str::uuid(),"message":message}))
                .await
                .assert_status(422);
            app.get(format!("{THREADS_PATH}/{thread}"))
                .acting_as(&user)
                .await
                .assert_status(404);
        }
    }
    Ok(())
}

#[laravel::test]
async fn four_actions_of_the_largest_size_are_saved_with_the_turn(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    // {"note":"…"} is exactly 4,096 bytes long.
    let action = json!({"operation":"not.a_handler","metric_version":1,"fields":{"note":"x".repeat(4_085)}});
    let thread = str::uuid();
    let body = json!({"version":2,"thread":thread,"turn":str::uuid(),
        "message":{"kind":"batch","actions":[action,action,action,action]}});
    assert_eq!(send(&app, &user, body).await["kind"], "unavailable");
    let saved = app
        .get(format!("{THREADS_PATH}/{thread}"))
        .acting_as(&user)
        .await
        .json();
    let turns = saved["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["tokens"]["actions"][3]["fields"], action["fields"]);
    Ok(())
}

#[laravel::test]
async fn the_database_keeps_no_turn_with_more_than_64_kb_of_fields(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let workspace: Workspace = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
        .select_one_as()
        .await?
        .unwrap();
    for (length, saved) in [(65_000, true), (66_000, false)] {
        let thread = str::uuid();
        let recorded = record_turn(
            workspace.id,
            user.id as i64,
            WorkspaceRole::Owner,
            RecordTurn {
                thread_id: thread,
                turn_id: str::uuid(),
                invocation_id: None,
                question: "Account activity".into(),
                operation: None,
                result_kind: None,
                tokens: json!({"note":"x".repeat(length)}),
                scope_ref: None,
                scope_ttl_secs: None,
                elapsed_ms: None,
            },
        )
        .await;
        assert_eq!(recorded.is_ok(), saved, "{length}");
        app.get(format!("{THREADS_PATH}/{thread}"))
            .acting_as(&user)
            .await
            .assert_status(if saved { 200 } else { 404 });
    }
    Ok(())
}

#[laravel::test]
async fn a_ledger_query_with_an_unreadable_plan_or_period_is_bad_input(app: Application) -> laravel::Result<()> {
    let user = demo().await?;
    let december = json!({"mode":"month","year":2026,"month":12});
    let plan = json!({"dataset":"posted_ledger_lines","measure":"total_debit","group_by":["account_type"]});
    let mut other_measure = plan.clone();
    other_measure["measure"] = json!("profit");
    for (period, plan) in [
        (&december, other_measure),
        (&december, json!("not a plan")),
        (&json!({"mode":"moon"}), plan.clone()),
        (
            &json!({"mode":"ranges","ranges":[{"from":"","to":"2026-12-14"}]}),
            plan.clone(),
        ),
    ] {
        app.post(PATH)
            .acting_as(&user)
            .json(operation("codemode.query", json!({"period":period,"plan":plan})))
            .await
            .assert_status(422);
    }
    let valid = operation("codemode.query", json!({"period":december,"plan":plan}));
    assert_eq!(send(&app, &user, valid).await["kind"], "result");
    Ok(())
}

#[laravel::test]
async fn picking_a_period_and_running_the_read_accept_the_same_number_of_ranges(
    app: Application,
) -> laravel::Result<()> {
    const OPERATIONS_PATH: &str = "/w/manila-trading/assistant/operations";
    let user = demo().await?;
    let guided = app.get(OPERATIONS_PATH).acting_as(&user).await.json();
    let runnable = app
        .get(format!("{OPERATIONS_PATH}?version=2"))
        .acting_as(&user)
        .await
        .json();
    let mut limits = Vec::new();
    for op in guided["operations"].as_array().unwrap() {
        let id = op["id"].as_str().unwrap();
        let Some(limit) = op["controls"]["period"]["period"]["max_ranges"].as_u64() else {
            continue;
        };
        limits.push((id, limit));
        for (count, status) in [(limit, 200), (limit + 1, 422)] {
            let days: Vec<Value> = (1..=count)
                .map(|day| json!({"from":format!("2026-12-0{day}"),"to":format!("2026-12-0{day}")}))
                .collect();
            let period = json!({"mode":"ranges","ranges":days});
            app.post("/w/manila-trading/assistant/tokens/resolve")
                .acting_as(&user)
                .json(json!({"binding":{"operation":id,"field":"period"},"token":{"kind":"period","value":period}}))
                .await
                .assert_status(status);
            if !runnable["operations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|op| op["id"] == id)
            {
                continue;
            }
            let mut fields = json!({"period":period});
            match id {
                "ledger.account_activity" => fields["account"] = json!("10200"),
                "accounts.category_activity" => fields["category"] = json!("60400"),
                "codemode.query" => {
                    fields["plan"] = json!({"dataset":"posted_ledger_lines","measure":"total_debit"});
                }
                _ => {}
            }
            let response = app.post(PATH).acting_as(&user).json(operation(id, fields)).await;
            response.assert_status(status);
            if status == 200 && id != "codemode.query" {
                let metrics = response.json()["result"]["metrics"].clone();
                assert_eq!(metrics.as_array().unwrap().len() as u64, count, "{id}");
            }
        }
    }
    assert_eq!(
        limits,
        [
            ("ledger.account_activity", 4),
            ("accounts.category_activity", 4),
            ("reports.profit_and_loss", 4),
            ("ledger.largest_expense", 4),
            ("ledger.largest_journal", 4),
            ("exceptions.summary", 1),
            ("codemode.query", 1),
        ]
    );
    Ok(())
}
