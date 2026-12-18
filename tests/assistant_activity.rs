use app::models::User;
use app::seeders::seed_demo_workspaces;
use app::tenancy::with_admin_context;
use laravel::time::ToSpan;
use laravel::{db, foundation::Application, numeric::Decimal, str, testing::MakesHttpRequests};
use serde_json::{Value, json};

const PATH: &str = "/w/manila-trading/assistant/messages";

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
        "ledger.largest_expense",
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
    for key in ["ledger.largest_expense", "not.a_handler"] {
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
