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
        "reports.profit_and_loss",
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
    for key in ["reports.profit_and_loss", "not.a_handler"] {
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
