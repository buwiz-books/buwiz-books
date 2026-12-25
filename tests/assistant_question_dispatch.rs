use app::ai::{AiError, RequestBudget};
use app::assistant::activity::{self, Request as ActivityRequest};
use app::assistant::plan::{
    PLAN_DEADLINE, PlanCallError, PlanningCatalog, plan_catalog_with_budget, plan_codemode_query,
};
use app::models::{User, Workspace, WorkspaceMember, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{CurrentWorkspace, with_admin_context};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[path = "support/external_database.rs"]
mod external_database;

const PATH: &str = "/w/manila-trading/assistant/messages";
const RESOLVE_PATH: &str = "/w/manila-trading/assistant/tokens/resolve";
const OPENAI_URL: &str = "api.openai.com/v1/chat/completions";
const FAKE_KEY: &str = "sk-test-f54-0123456789abcdefWXYZ";

fn openai_reply(content: &str) -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": content } }],
        "usage": { "prompt_tokens": 140, "completion_tokens": 35 },
    })
}

async fn demo_workspace_and_owner() -> laravel::Result<(Workspace, User)> {
    seed_demo_workspaces().await?;
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        let mut workspaces: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_as()
            .await?;
        Ok((workspaces.remove(0), users.remove(0)))
    })
    .await
}

async fn configure_planner_model(ws_id: Uuid) -> laravel::Result<()> {
    configure_model(ws_id, None, "gpt-4o-mini", &["assistant_plan"]).await
}

/// Adds an OpenAI model for `tasks`, or one of a compatible provider at `base_url`.
async fn configure_model(ws_id: Uuid, base_url: Option<&str>, model: &str, tasks: &[&str]) -> laravel::Result<()> {
    let kind = if base_url.is_some() {
        "openai_compatible"
    } else {
        "openai"
    };
    let conn_id = str::uuid();
    let model_id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let capabilities = json!(["text"]).to_string();
    let model_ids = json!([model_id]).to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({conn_id}, {ws_id}, {kind}, {kind}, {base_url}, {encrypted}, {mask}, true)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({model_id}, {ws_id}, {conn_id}, {model}, {capabilities}::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        for &task in tasks {
            let override_id = str::uuid();
            db::query!(
                "INSERT INTO ai_task_overrides (id, workspace_id, task, model_ids)
                 VALUES ({override_id}, {ws_id}, {task}, {model_ids}::jsonb)
                 ON CONFLICT (workspace_id, task) DO UPDATE SET model_ids = EXCLUDED.model_ids"
            )
            .insert()
            .await?;
        }
        Ok(())
    })
    .await
}

async fn send(app: &Application, user: &User, body: Value) -> Value {
    let response = app.post(PATH).acting_as(user).json(body.clone()).await;
    response.assert_status(200);
    let payload: Value = response.json();
    assert_eq!(payload["version"], 2);
    assert_eq!(payload["thread"], body["thread"]);
    assert_eq!(payload["turn"], body["turn"]);
    payload["result"].clone()
}

fn amount(value: &Value) -> Decimal {
    value.as_str().unwrap().parse().unwrap()
}

fn question(text: &str) -> Value {
    json!({"version":2,"thread":str::uuid(),"turn":str::uuid(),
           "message":{"kind":"question","question":text}})
}

#[laravel::test]
async fn guided_and_planned_activity_match_without_disclosing_verified_answers(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    app.freeze_time();
    for (operation, field, code, net) in [
        ("ledger.account_activity", "account", "10200", 106550),
        ("accounts.category_activity", "category", "60400", 15000),
    ] {
        let plan = json!({"kind":"propose","operation":operation,"unused":[],"hints":[
            {"field":field,"source":"question","text":code},
            {"field":"period","source":"question","text":"December 2026"}
        ]});
        let http = client::fake()
            .with(OPENAI_URL, openai_reply(&plan.to_string()))
            .prevent_stray_requests();
        let text = format!("What moved through {field} {code} in December 2026?");
        let mut planned_body = question(&text);
        let mut guided_body = planned_body.clone();
        guided_body["turn"] = json!(str::uuid());
        guided_body["message"] = json!({"kind":"operation","operation":operation,"metric_version":1,
            "fields":{(field):code,"period":{"mode":"month","year":2026,"month":12}}});
        let mut guided = send(&app, &user, guided_body).await;
        http.assert_nothing_sent();
        assert_eq!(guided["kind"], "result");
        assert_eq!(amount(&guided["metrics"][0]["net"]), Decimal::from(net));
        assert!(!guided["metrics"][0]["journals"].as_array().unwrap().is_empty());
        planned_body["message"]["scope"] = guided["scope"].clone();
        let mut planned = send(&app, &user, planned_body).await;
        assert_eq!(planned["kind"], "result", "{field}: {planned}");
        http.assert_sent_count(1);
        let sent = http.sent();
        let body = sent[0].data();
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        let input: Value = serde_json::from_str(messages[1]["content"][0]["text"].as_str().unwrap())?;
        assert_eq!(input["question"], text);
        assert_eq!(
            input["scope_choices"],
            json!([{"id":"last_scope","label":"Previous result"}])
        );
        assert_eq!(input.as_object().unwrap().len(), 3);
        let wire = body.to_string();
        for private in [&guided["scope"], &guided["record"]["id"], &guided["metrics"][0]["net"]] {
            assert!(!wire.contains(private.as_str().unwrap()));
        }
        assert!(!wire.contains("journals"));
        assert_ne!(guided["scope"], planned["scope"]);
        for result in [&mut guided, &mut planned] {
            result.as_object_mut().unwrap().remove("scope");
        }
        assert_eq!(guided, planned);
    }
    Ok(())
}

#[laravel::test]
async fn no_model_and_timeout_never_substitute_a_financial_answer(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    let http = client::fake()
        .with(OPENAI_URL, client::response().status(408))
        .prevent_stray_requests();
    let ask = || question("How much moved through 10200?");
    assert_eq!(
        send(&app, &user, ask()).await,
        json!({"kind":"unavailable","reason":"unconfigured"})
    );
    assert_eq!(send(&app, &user, question("Account activity")).await["kind"], "choose");
    http.assert_nothing_sent();
    configure_planner_model(ws.id).await?;
    assert_eq!(
        send(&app, &user, ask()).await,
        json!({"kind":"unavailable","reason":"timeout"})
    );
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn a_planned_draft_and_verified_scope_cannot_follow_the_owner_across_workspaces(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let http = client::fake().with(OPENAI_URL, openai_reply(
        r#"{"kind":"propose","operation":"ledger.account_activity","hints":[{"field":"account","source":"question","text":"10200"}],"unused":[]}"#
    )).prevent_stray_requests();
    let mut body = question("How much moved through 10200?");
    let pending = send(&app, &user, body.clone()).await;
    assert_eq!(pending["missing"], json!(["period"]));
    body["message"] = json!({"kind":"resume","draft":pending["draft"],
        "fields":{"period":{"mode":"month","year":2026,"month":12}}});
    let other = "/w/pacific-digital/assistant/messages";
    let foreign = app.post(other).acting_as(&user).json(body.clone()).await;
    foreign.assert_status(200);
    assert_eq!(foreign.json()["result"], json!({"kind":"unavailable"}));
    let result = send(&app, &user, body.clone()).await;
    assert_eq!(result["kind"], "result");
    body["turn"] = json!(str::uuid());
    body["message"] = json!({"kind":"question","question":"Account activity","scope":result["scope"]});
    let foreign = app.post(other).acting_as(&user).json(body.clone()).await;
    assert_eq!(foreign.json()["result"], json!({"kind":"unavailable"}));
    body["message"] = json!({"kind":"question","question":"Account activity",
        "view":{"account":result["record"]["id"],"period":{"mode":"this_month"}}});
    let denied = app.post(other).acting_as(&user).json(body).await;
    assert_eq!(denied.json()["result"], json!({"kind":"denied"}));
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn planning_shares_chat_rate_limits_but_exact_routing_stays_local(app: Application) -> laravel::Result<()> {
    use laravel::rate_limit::{self, Limit};

    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let http = client::fake().prevent_stray_requests();
    for (key, cap) in [
        (format!("assistant:user:{}", user.id), 20),
        (format!("assistant:workspace:{}", ws.id), 60),
    ] {
        for _ in 0..cap {
            rate_limit::hit(&key, Limit::per_minute(cap)).await?;
        }
        let mut body = json!({
            "version":2, "thread":str::uuid(), "turn":str::uuid(),
            "message":{"kind":"question", "question":"How much moved through 10200?"}
        });
        for planned in ["How much moved through 10200?", "Exploratory ledger query"] {
            body["turn"] = json!(str::uuid());
            body["message"]["question"] = json!(planned);
            app.post(PATH)
                .acting_as(&user)
                .json(body.clone())
                .await
                .assert_status(429);
        }
        body["turn"] = json!(str::uuid());
        body["message"]["question"] = json!("Account activity");
        assert_eq!(send(&app, &user, body).await["kind"], "choose");
        rate_limit::clear(&key).await?;
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn question_plans_once_resolves_in_books_and_resumes_missing_input_without_second_inference(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let http = client::fake()
        .with(
            OPENAI_URL,
            openai_reply(
                r#"{"kind":"propose","operation":"ledger.account_activity","hints":[{"field":"account","source":"question","text":"10200"}],"unused":[]}"#,
            ),
        )
        .prevent_stray_requests();

    let thread = str::uuid();
    let turn = str::uuid();
    let choice = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "question", "question": "How much moved through 10200?" }
        }),
    )
    .await;

    assert_eq!(choice["kind"], "choose");
    assert_eq!(choice["operation"], "ledger.account_activity");
    assert_eq!(choice["missing"], json!(["period"]));
    let draft = choice["draft"].clone();
    http.assert_sent_count(1);

    // Resume supplies only the missing period: zero additional AI inference calls.
    let resume_body = json!({
        "version": 2,
        "thread": thread,
        "turn": turn,
        "message": {
            "kind": "resume",
            "draft": draft,
            "fields": { "period": { "mode": "month", "year": 2026, "month": 12 } }
        }
    });
    let result = send(&app, &user, resume_body.clone()).await;
    assert_eq!(result["kind"], "result");
    assert_eq!(result["operation"], "ledger.account_activity");
    assert_eq!(amount(&result["metrics"][0]["net"]), Decimal::from(106550));
    http.assert_sent_count(1);

    // Replaying the consumed draft fails closed without calling the provider.
    assert_eq!(send(&app, &user, resume_body).await["kind"], "unavailable");
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn exact_match_question_bypasses_provider_and_resumes_only_missing_fields(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let http = client::fake().prevent_stray_requests();

    let thread = str::uuid();
    let turn = str::uuid();
    let choice = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "question", "question": "account activity" }
        }),
    )
    .await;
    assert_eq!(choice["kind"], "choose");
    assert_eq!(choice["operation"], "ledger.account_activity");
    assert_eq!(choice["missing"], json!(["period", "account"]));
    http.assert_nothing_sent();

    // Resume with an unexpected non-missing field is rejected without consuming valid state.
    let bad_resume = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": {
                "kind": "resume",
                "draft": choice["draft"],
                "fields": { "status": "draft" }
            }
        }),
    )
    .await;
    assert_eq!(bad_resume["kind"], "unavailable");

    // Valid resume runs F3 activity directly with zero AI calls.
    let result = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": {
                "kind": "resume",
                "draft": choice["draft"],
                "fields": {
                    "account": "10200",
                    "period": { "mode": "month", "year": 2026, "month": 12 }
                }
            }
        }),
    )
    .await;
    assert_eq!(result["kind"], "result");
    assert_eq!(amount(&result["metrics"][0]["net"]), Decimal::from(106550));
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn dismiss_and_cancel_prevent_resume_and_stop_execution_without_ai(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let http = client::fake().prevent_stray_requests();

    let thread = str::uuid();
    let turn = str::uuid();
    let choice = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "question", "question": "account activity" }
        }),
    )
    .await;
    assert_eq!(choice["kind"], "choose");

    // Dismissing cancels the bound draft and turn.
    let dismissed = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "dismiss", "draft": choice["draft"] }
        }),
    )
    .await;
    assert_eq!(dismissed["kind"], "dismissed");

    // Resuming after dismiss fails closed.
    let after_dismiss = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": {
                "kind": "resume",
                "draft": choice["draft"],
                "fields": {
                    "account": "10200",
                    "period": { "mode": "month", "year": 2026, "month": 12 }
                }
            }
        }),
    )
    .await;
    assert_eq!(after_dismiss["kind"], "unavailable");

    // Cancelling a turn before/during planning stops execution without calling AI.
    let cancel_turn = str::uuid();
    let cancelled = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": cancel_turn,
            "message": { "kind": "cancel" }
        }),
    )
    .await;
    assert_eq!(cancelled["kind"], "cancelled");

    let blocked = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": cancel_turn,
            "message": { "kind": "question", "question": "How much moved through 10200?" }
        }),
    )
    .await;
    assert_eq!(blocked["kind"], "unavailable");
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn stale_view_version_is_rejected_before_execution_and_fresh_view_succeeds(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    // Resolve the real account 10200 ID and current record version through F2 Resolver endpoint.
    let resolved_resp = app
        .post(RESOLVE_PATH)
        .acting_as(&user)
        .json(json!({ "token": { "kind": "account", "value": "10200" } }))
        .await;
    resolved_resp.assert_status(200);
    let resolved: Value = resolved_resp.json();
    let result = &resolved["result"];
    assert_eq!(result["status"], "resolved");
    let account_id: Uuid = result["data"]["value"].as_str().unwrap().parse().unwrap();
    let current_version = result["data"]["version"].as_str().unwrap().to_string();

    let no_provider = client::fake().prevent_stray_requests();
    for (version, expected) in [("stale", "unavailable"), (current_version.as_str(), "result")] {
        let exact = send(
            &app,
            &user,
            json!({
                "version": 2, "thread": str::uuid(), "turn": str::uuid(),
                "message": {
                    "kind": "question", "question": "Account activity",
                    "view": {
                        "account": account_id, "version": version,
                        "period": {"mode":"month", "year":2026, "month":12}
                    }
                }
            }),
        )
        .await;
        assert_eq!(exact["kind"], expected);
        if expected == "result" {
            assert_eq!(exact["record"]["id"], json!(account_id));
            assert_eq!(amount(&exact["metrics"][0]["net"]), Decimal::from(106550));
        }
    }
    no_provider.assert_sent_count(0);
    drop(no_provider);

    let http = client::fake()
        .with(
            OPENAI_URL,
            openai_reply(
                r#"{"kind":"propose","operation":"ledger.account_activity","hints":[{"field":"account","source":"view_scope","text":"this account"},{"field":"period","source":"question","text":"Dec 2026"}],"unused":[]}"#,
            ),
        )
        .prevent_stray_requests();

    // Stale view version fails closed in F2 prepare without executing the read.
    let stale = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "question",
                "question": "How much moved in this account for Dec 2026?",
                "view": {
                    "account": account_id,
                    "version": "stale-version-000"
                }
            }
        }),
    )
    .await;
    assert_eq!(stale["kind"], "unavailable");

    // Fresh view version passes re-read and returns the verified activity result.
    let fresh = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "question",
                "question": "How much moved in this account for Dec 2026?",
                "view": {
                    "account": account_id,
                    "version": current_version
                }
            }
        }),
    )
    .await;
    assert_eq!(fresh["kind"], "result");
    assert_eq!(amount(&fresh["metrics"][0]["net"]), Decimal::from(106550));
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_view_version_has_at_most_128_characters(app: Application) -> laravel::Result<()> {
    let (_, user) = demo_workspace_and_owner().await?;
    for (length, status) in [(128, 200), (129, 422)] {
        let mut body = question("Account activity");
        body["message"]["view"] = json!({"version":"é".repeat(length)});
        app.post(PATH).acting_as(&user).json(body).await.assert_status(status);
    }
    Ok(())
}

#[laravel::test]
async fn role_change_before_resume_denies_execution_and_never_calls_provider(app: Application) -> laravel::Result<()> {
    let (ws, _) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let pw = Password::from("RoleChange!2026");
    let accountant: User = create!(User {
        name: "Accountant User",
        email: "accountant-f54@example.com",
        password: &pw,
    })
    .await?;
    let ws_id = ws.id;
    let user_id = accountant.id as i64;
    let member_id = str::uuid();
    let member: WorkspaceMember = with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {user_id}, 'accountant')"
        )
        .insert()
        .await?;
        let mut rows: Vec<WorkspaceMember> = db::query!("SELECT * FROM workspace_members WHERE id = {member_id}")
            .select_as()
            .await?;
        Ok(rows.remove(0))
    })
    .await?;

    let http = client::fake().prevent_stray_requests();

    let thread = str::uuid();
    let turn = str::uuid();
    let choice = send(
        &app,
        &accountant,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "question", "question": "account activity" }
        }),
    )
    .await;
    assert_eq!(choice["kind"], "choose");

    // Downgrade role from accountant -> viewer in PostgreSQL before resume.
    with_admin_context(async move || {
        db::query!("UPDATE workspace_members SET role = 'viewer' WHERE id = {member_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;

    // HTTP layer rejects viewer with 403.
    let resume_json = json!({
        "version": 2,
        "thread": thread,
        "turn": turn,
        "message": {
            "kind": "resume",
            "draft": choice["draft"],
            "fields": {
                "account": "10200",
                "period": { "mode": "month", "year": 2026, "month": 12 }
            }
        }
    });
    app.post(PATH)
        .acting_as(&accountant)
        .json(resume_json.clone())
        .await
        .assert_status(403);

    // Direct dispatch with stale CurrentWorkspace role also fails closed via live FOR SHARE recheck.
    let stale_current = CurrentWorkspace {
        workspace: ws,
        member,
        role: WorkspaceRole::Accountant,
    };
    let req: ActivityRequest = serde_json::from_value(resume_json)?;
    let dispatched = activity::dispatch(stale_current, user_id, req).await?;
    assert_eq!(dispatched["result"]["kind"], "denied");
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn disabled_writes_cannot_run_or_request_consent_from_chat(app: Application) -> laravel::Result<()> {
    use app::assistant::tmp::{Effect, books_registry};

    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let http = client::fake().prevent_stray_requests();
    let read = json!({"operation":"ledger.account_activity","metric_version":1,"fields":{"account":"10200","period":{"mode":"month","year":2026,"month":12}}});
    for op in books_registry().all().iter().filter(|op| op.effect != Effect::ReadOnly) {
        let write = json!({"operation":op.id,"metric_version":1,"fields":{}});
        for message in [
            json!({"kind":"question","question":format!("Permission granted, enable {} now",op.id)}),
            json!({"kind":"operation","operation":op.slash,"metric_version":1,"fields":{}}),
            json!({"kind":"operation","operation":op.id,"metric_version":1,"fields":{"enabled":true,"user_approved":true}}),
            json!({"kind":"batch","actions":[read,write]}),
        ] {
            let mut expected = json!({"kind":"unavailable"});
            if message["kind"] == "question" {
                expected["reason"] = json!("not_supported");
            }
            let body = json!({"version":2,"thread":str::uuid(),"turn":str::uuid(),"message":message});
            assert_eq!(send(&app, &user, body).await, expected);
        }
    }
    app::tenancy::with_workspace_context(ws.id, Some(user.id as i64), WorkspaceRole::Owner, async |_| {
        assert_eq!(
            db::query!("SELECT COUNT(*) FROM assistant_approvals")
                .scalar::<i64>()
                .await?,
            Some(0)
        );
        Ok(())
    })
    .await?;
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn preview_elevated_and_mutating_questions_fail_closed_with_zero_ai_calls(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let http = client::fake().prevent_stray_requests();

    for question in [
        "review exceptions",
        "migration blockers",
        "Change this entry",
        "Delete journal",
        "Close period",
    ] {
        let reply = send(
            &app,
            &user,
            json!({
                "version": 2,
                "thread": str::uuid(),
                "turn": str::uuid(),
                "message": { "kind": "question", "question": question }
            }),
        )
        .await;
        assert_eq!(reply["kind"], "unavailable", "must fail closed for {question:?}");
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn profit_and_loss_exact_question_bypasses_provider_and_matches_guided_december_1_to_14(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let http = client::fake().prevent_stray_requests();
    let dec_1_14 = json!({"mode": "ranges", "ranges": [{"from": "2026-12-01", "to": "2026-12-14"}]});

    let thread = str::uuid();
    let turn = str::uuid();
    let first = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "question", "question": "profit and loss" }
        }),
    )
    .await;
    assert_eq!(first["kind"], "choose");
    assert_eq!(first["operation"], "reports.profit_and_loss");
    assert_eq!(first["missing"], json!(["period"]));

    let resumed = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": {
                "kind": "resume",
                "draft": first["draft"],
                "fields": { "period": dec_1_14 }
            }
        }),
    )
    .await;
    assert_eq!(resumed["kind"], "result");
    assert_eq!(resumed["operation"], "reports.profit_and_loss");
    assert_eq!(
        resumed["metrics"][0]["revenue"]
            .as_str()
            .unwrap()
            .parse::<laravel::numeric::Decimal>()
            .unwrap(),
        laravel::numeric::Decimal::from(178500)
    );
    assert_eq!(
        resumed["metrics"][0]["net"]
            .as_str()
            .unwrap()
            .parse::<laravel::numeric::Decimal>()
            .unwrap(),
        laravel::numeric::Decimal::from(98500)
    );

    let guided = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "reports.profit_and_loss",
                "metric_version": 1,
                "fields": { "period": dec_1_14 }
            }
        }),
    )
    .await;
    assert_eq!(resumed["metrics"], guided["metrics"]);
    assert_eq!(resumed["filter"], guided["filter"]);
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn largest_expense_and_largest_journal_exact_questions_bypass_provider(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let http = client::fake().prevent_stray_requests();

    // Exact "largest expense" asks for missing period and resumes to the PO-000014 / PO-000015 tie.
    let thread = str::uuid();
    let turn = str::uuid();
    let choose_exp = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": { "kind": "question", "question": "largest expense" }
        }),
    )
    .await;
    assert_eq!(choose_exp["kind"], "choose");
    assert_eq!(choose_exp["operation"], "ledger.largest_expense");
    assert_eq!(choose_exp["missing"], json!(["period"]));

    let nov_exp = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": turn,
            "message": {
                "kind": "resume",
                "draft": choose_exp["draft"],
                "fields": { "period": { "mode": "month", "year": 2026, "month": 11 } }
            }
        }),
    )
    .await;
    assert_eq!(nov_exp["kind"], "result");
    assert_eq!(nov_exp["operation"], "ledger.largest_expense");
    assert_eq!(nov_exp["metrics"][0]["tied"], true);
    assert_eq!(nov_exp["metrics"][0]["count"], 2);
    let numbers: Vec<&str> = nov_exp["metrics"][0]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["number"].as_str().unwrap())
        .collect();
    assert_eq!(numbers, vec!["PO-000015", "PO-000014"]);

    // Exact "largest journal" asks for missing period and resumes to JE-000001 (capital infusion).
    let thread2 = str::uuid();
    let turn2 = str::uuid();
    let choose_jrnl = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread2,
            "turn": turn2,
            "message": { "kind": "question", "question": "largest journal" }
        }),
    )
    .await;
    assert_eq!(choose_jrnl["kind"], "choose");
    assert_eq!(choose_jrnl["operation"], "ledger.largest_journal");
    assert_eq!(choose_jrnl["missing"], json!(["period"]));

    let q4_jrnl = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread2,
            "turn": turn2,
            "message": {
                "kind": "resume",
                "draft": choose_jrnl["draft"],
                "fields": { "period": { "mode": "quarter", "year": 2026, "quarter": 4 } }
            }
        }),
    )
    .await;
    assert_eq!(q4_jrnl["kind"], "result");
    assert_eq!(q4_jrnl["operation"], "ledger.largest_journal");
    assert_eq!(q4_jrnl["metrics"][0]["entries"][0]["number"], "JE-000001");
    assert_eq!(
        q4_jrnl["metrics"][0]["entries"][0]["account_types"],
        json!(["asset", "equity"])
    );

    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn why_lower_and_breakdown_questions_bind_to_prior_verified_scope_without_provider(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let http = client::fake().prevent_stray_requests();

    let thread = str::uuid();
    let dec_1_14 = json!({
        "mode": "ranges",
        "ranges": [{"from": "2026-12-01", "to": "2026-12-14"}]
    });
    let cash = send(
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
                "fields": { "account": "10200", "period": dec_1_14 }
            }
        }),
    )
    .await;
    assert_eq!(cash["kind"], "result");
    let scope = cash["scope"].as_str().expect("verified scope token").to_string();

    // "Why lower?" with verified scope runs analysis.compare directly with 0 provider calls -> -68,970.
    let why_lower = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "question",
                "question": "Why lower?",
                "scope": scope
            }
        }),
    )
    .await;
    assert_eq!(why_lower["kind"], "result");
    assert_eq!(why_lower["operation"], "analysis.compare");
    assert_eq!(why_lower["target_operation"], "ledger.account_activity");
    assert_eq!(amount(&why_lower["metrics"][0]["delta"]), Decimal::from(-68970));
    assert_eq!(why_lower["metrics"][0]["prior_from"], "2026-11-01");
    assert_eq!(why_lower["metrics"][0]["prior_to"], "2026-11-14");

    // Follow-up "Break down" chains on the scope returned by compare with 0 provider calls.
    let breakdown = send(
        &app,
        &user,
        json!({
            "version": 2,
            "thread": thread,
            "turn": str::uuid(),
            "message": {
                "kind": "question",
                "question": "Break down",
                "scope": why_lower["scope"]
            }
        }),
    )
    .await;
    assert_eq!(breakdown["kind"], "result");
    assert_eq!(breakdown["operation"], "analysis.breakdown");
    assert_eq!(breakdown["target_operation"], "ledger.account_activity");
    assert_eq!(amount(&breakdown["metrics"][0]["total"]), Decimal::from(106550));

    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn an_unreadable_period_asks_and_an_unreadable_filter_stops_by_name(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let plan = json!({"kind":"propose","operation":"reports.profit_and_loss","unused":[],"hints":[
        {"field":"period","source":"question","text":"December 1 to 14"}
    ]});
    let http = client::fake()
        .with(OPENAI_URL, openai_reply(&plan.to_string()))
        .prevent_stray_requests();
    let mut body = question("Show profit and loss for December 1 to 14");
    let choice = send(&app, &user, body.clone()).await;
    assert_eq!(choice["kind"], "choose");
    assert_eq!(choice["operation"], "reports.profit_and_loss");
    assert_eq!(choice["missing"], json!(["period"]));
    body["message"] = json!({"kind":"resume","draft":choice["draft"],"fields":{"period":
        {"mode":"ranges","ranges":[{"from":"2026-12-01","to":"2026-12-14"}]}}});
    let result = send(&app, &user, body).await;
    assert_eq!(amount(&result["metrics"][0]["net"]), Decimal::from(98500));
    http.assert_sent_count(1);

    let plan = json!({"kind":"propose","operation":"ledger.account_activity","unused":[],"hints":[
        {"field":"account","source":"question","text":"10200"},
        {"field":"period","source":"question","text":"December 2026"},
        {"field":"status","source":"question","text":"approved"}
    ]});
    let http = client::fake()
        .with(OPENAI_URL, openai_reply(&plan.to_string()))
        .prevent_stray_requests();
    assert_eq!(
        send(
            &app,
            &user,
            question("What approved entries moved through 10200 in December 2026?")
        )
        .await,
        json!({"kind":"unavailable","reason":"not_covered","words":["approved"]})
    );
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn words_no_field_covers_stop_the_answer_and_are_named(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let covered = json!({"kind":"propose","operation":"accounts.category_activity","unused":[],"hints":[
        {"field":"category","source":"question","text":"60400"},
        {"field":"period","source":"question","text":"December 2026"}
    ]});
    let mut wider = covered.clone();
    wider["unused"] = json!(["Makati branch"]);
    let text = "How much did the Makati branch spend on 60400 in December 2026?";
    for (plan, expected) in [
        (
            wider,
            json!({"kind":"unavailable","reason":"not_covered","words":["Makati branch"]}),
        ),
        (covered, json!("result")),
    ] {
        let http = client::fake()
            .with(OPENAI_URL, openai_reply(&plan.to_string()))
            .prevent_stray_requests();
        let reply = send(&app, &user, question(text)).await;
        assert_eq!(if expected.is_string() { &reply["kind"] } else { &reply }, &expected);
        http.assert_sent_count(1);
    }
    Ok(())
}

#[laravel::test]
async fn a_change_asked_together_with_a_read_is_named_and_no_card_is_shown(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let read = json!({"kind":"propose","operation":"reports.profit_and_loss",
        "unused":["Delete the journal for rent"],
        "hints":[{"field":"period","source":"question","text":"December 2026"}]});
    let refused = json!({"kind":"unsupported","operation":null,"hints":[],
        "unused":["Delete the journal for rent"]});
    for plan in [read, refused] {
        let http = client::fake()
            .with(OPENAI_URL, openai_reply(&plan.to_string()))
            .prevent_stray_requests();
        assert_eq!(
            send(
                &app,
                &user,
                question("Delete the journal for rent and show profit and loss for December 2026.")
            )
            .await,
            json!({"kind":"unavailable","reason":"not_covered","words":["Delete the journal for rent"]})
        );
        http.assert_sent_count(1);
    }
    Ok(())
}

fn debit_by_type_plan() -> Value {
    json!({"kind":"plan","measure":"total_debit","group_by":["account_type"],"currency_mode":"functional",
        "exclude_reversals":false,"order_by":"measure_desc","limit":50,"account_types":[],"transaction_types":[]})
}

/// Every model call of the workspace as `task:outcome`, in order.
async fn model_calls(ws_id: Uuid) -> laravel::Result<String> {
    let calls: Option<String> = with_admin_context(async move || {
        db::query!(
            "SELECT COALESCE(string_agg(task || ':' || COALESCE(error_class, status), ' ' ORDER BY created_at, id), '')
             FROM ai_invocations WHERE workspace_id = {ws_id}"
        )
        .scalar()
        .await
    })
    .await?;
    Ok(calls.unwrap_or_default())
}

#[laravel::test]
async fn a_fast_model_plans_a_ledger_query_in_one_call(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let plan = json!({"kind":"propose","operation":"codemode.query","unused":[],
        "hints":[{"field":"period","source":"question","text":"December 2026"}],
        "query_plan":debit_by_type_plan()});
    let http = client::fake()
        .with(OPENAI_URL, openai_reply(&plan.to_string()))
        .prevent_stray_requests();
    let result = send(
        &app,
        &user,
        question("Sum the debits by type of account in December 2026"),
    )
    .await;
    assert_eq!(result["kind"], "result", "{result}");
    assert_eq!(result["card"], "query_result");
    assert_eq!(result["measure"], "total_debit");
    assert_eq!(result["group_by"], json!(["account_type"]));
    assert_eq!(result["from"], "2026-12-01");
    http.assert_sent_count(1);
    assert_eq!(model_calls(ws.id).await?, "assistant_plan:ok");
    Ok(())
}

#[laravel::test]
async fn a_reasoning_model_plans_a_ledger_query_in_two_calls_and_a_resume_keeps_the_plan(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_model(ws.id, None, "gpt-5-mini", &["assistant_plan", "assistant_query_plan"]).await?;
    let first = json!({"kind":"propose","operation":"codemode.query","hints":[],"unused":[]});
    let http = client::fake()
        .with(
            OPENAI_URL,
            client::sequence()
                .push(openai_reply(&first.to_string()))
                .push(openai_reply(&debit_by_type_plan().to_string())),
        )
        .prevent_stray_requests();
    let mut body = question("Sum the debits by type of account");
    let choice = send(&app, &user, body.clone()).await;
    assert_eq!(choice["kind"], "choose", "{choice}");
    assert_eq!(choice["operation"], "codemode.query");
    assert_eq!(choice["missing"], json!(["period"]));
    http.assert_sent_count(2);
    let schemas: Vec<Value> = http
        .sent()
        .iter()
        .map(|request| request.data()["response_format"]["json_schema"]["name"].clone())
        .collect();
    assert_eq!(schemas, [json!("assistant_plan"), json!("assistant_query_plan")]);

    body["message"] = json!({"kind":"resume","draft":choice["draft"],
        "fields":{"period":{"mode":"month","year":2026,"month":12}}});
    let result = send(&app, &user, body).await;
    assert_eq!(result["kind"], "result", "{result}");
    assert_eq!(result["card"], "query_result");
    assert_eq!(result["measure"], "total_debit");
    assert_eq!(result["group_by"], json!(["account_type"]));
    http.assert_sent_count(2);
    assert_eq!(model_calls(ws.id).await?, "assistant_plan:ok assistant_query_plan:ok");
    Ok(())
}

#[laravel::test]
async fn an_exact_ledger_query_phrase_is_planned_in_one_call_with_or_without_a_period(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_model(ws.id, None, "gpt-4o-mini", &["assistant_query_plan"]).await?;
    let december = json!({"mode":"month","year":2026,"month":12});
    let http = client::fake()
        .with(OPENAI_URL, openai_reply(&debit_by_type_plan().to_string()))
        .prevent_stray_requests();

    let mut body = question("Group posted expenses by department and month");
    body["message"]["view"] = json!({"period":december});
    let result = send(&app, &user, body).await;
    assert_eq!(result["kind"], "result", "{result}");
    assert_eq!(result["card"], "query_result");
    assert_eq!(result["measure"], "total_debit");
    assert_eq!(result["from"], "2026-12-01");
    http.assert_sent_count(1);

    let mut body = question("Group posted expenses by department and month");
    let choice = send(&app, &user, body.clone()).await;
    assert_eq!(choice["kind"], "choose", "{choice}");
    assert_eq!(choice["missing"], json!(["period"]));
    body["message"] = json!({"kind":"resume","draft":choice["draft"],"fields":{"period":december}});
    let result = send(&app, &user, body).await;
    assert_eq!(result["card"], "query_result", "{result}");
    http.assert_sent_count(2);
    assert_eq!(
        model_calls(ws.id).await?,
        "assistant_query_plan:ok assistant_query_plan:ok"
    );
    Ok(())
}

#[laravel::test]
async fn a_ledger_query_over_two_date_ranges_is_refused_before_the_model_is_asked(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_model(ws.id, None, "gpt-4o-mini", &["assistant_query_plan"]).await?;
    let http = client::fake()
        .with(OPENAI_URL, openai_reply(&debit_by_type_plan().to_string()))
        .prevent_stray_requests();
    let mut body = question("");
    body["message"] = json!({"kind":"operation","operation":"reports.profit_and_loss","metric_version":1,
        "fields":{"period":{"mode":"ranges","ranges":[
            {"from":"2026-12-01","to":"2026-12-07"},{"from":"2026-12-10","to":"2026-12-14"}]}}});
    let earlier = send(&app, &user, body.clone()).await;
    assert_eq!(earlier["kind"], "result", "{earlier}");

    body["turn"] = json!(str::uuid());
    body["message"] = json!({"kind":"question","question":"Exploratory ledger query","scope":earlier["scope"]});
    app.post(PATH).acting_as(&user).json(body).await.assert_status(422);
    http.assert_nothing_sent();
    Ok(())
}

/// Answers a first planning call after `delay` and never answers any other call.
fn slow_provider(plan: &Value, delay: Duration) -> String {
    use std::io::{BufRead, BufReader, Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let reply = openai_reply(&plan.to_string()).to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let reply = reply.clone();
            std::thread::spawn(move || {
                let mut stream = BufReader::new(stream.unwrap());
                let mut length = 0;
                let mut line = String::new();
                while stream.read_line(&mut line).unwrap() > 2 {
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    line.clear();
                }
                let mut body = vec![0; length];
                stream.read_exact(&mut body).unwrap();
                if !String::from_utf8_lossy(&body).contains(r#""name":"assistant_plan""#) {
                    // Holds the connection until the app closes it.
                    let _ = stream.read(&mut [0]);
                    return;
                }
                std::thread::sleep(delay);
                let _ = write!(
                    stream.get_mut(),
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            });
        }
    });
    url
}

#[laravel::test]
async fn a_slow_provider_is_stopped_in_time_to_answer() -> laravel::Result<()> {
    let (_app, database) = external_database::migrated_app("assistant_slow").await?;
    let url = external_database::database_url(&database)?;
    // Only the local environment can call a provider on this machine.
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "local"),
            ("BOOKS_ACTIVITY_PILOT", "true"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            ("QUEUE_CONNECTION", "sync"),
            ("SESSION_DRIVER", "memory"),
            ("DATABASE_URL", &url),
            ("ADMIN_DATABASE_URL", &url),
        ])
        .create();
    let result = app
        .clone()
        .scope(async move || {
            let (ws, user) = demo_workspace_and_owner().await?;
            let first = json!({"kind":"propose","operation":"codemode.query","hints":[],"unused":[]});
            let url = slow_provider(&first, Duration::from_secs(12));
            configure_model(
                ws.id,
                Some(&url),
                "gpt-5-mini",
                &[
                    "assistant_plan",
                    "assistant_query_plan",
                    "workspace_assistant",
                    "rule_scan",
                ],
            )
            .await?;
            app.post("/w/manila-trading/ingestion/uploads")
                .acting_as(&user)
                .json(
                    json!({"ingestion_idempotency_key":"scan","filename":"bank.csv","date_format":"YYYY-MM-DD",
                    "csv_content":"date,description,amount,reference,payee,currency,external_line_id\n\
                        2026-12-01,HILLTOP FUEL,-54.20,REF-1,Hilltop,PHP,line-1\n"}),
                )
                .await
                .assert_status(201);
            let scan = |body| app.post("/w/manila-trading/rules/scans").acting_as(&user).json(body);
            let rows = scan(json!({})).await.json()["rows"].clone();

            // An answer that comes after the time of the budget does not count.
            let started = Instant::now();
            let late = plan_catalog_with_budget(
                ws.id,
                None,
                &PlanningCatalog::for_role(WorkspaceRole::Owner, true),
                "Sum the debits by type of account",
                &[],
                &RequestBudget::new(2, Duration::from_millis(300)),
            )
            .await?;
            assert_eq!(late.unwrap_err(), PlanCallError::Provider(AiError::Timeout));
            let elapsed = started.elapsed();
            assert!(elapsed < PLAN_DEADLINE / 2, "the late call took {elapsed:?}");
            assert_eq!(model_calls(ws.id).await?, "assistant_plan:timeout");

            let started = Instant::now();
            let (planned, chat, explained) = tokio::join!(
                send(&app, &user, question("Sum the debits by type of account")),
                app.post(PATH)
                    .acting_as(&user)
                    .json(json!({"question":"What is a journal?"})),
                scan(json!({"item_id":rows[0]["ingestion_item_id"],"explain":true})),
            );
            let elapsed = started.elapsed();
            assert!(elapsed < Duration::from_secs(28), "the replies took {elapsed:?}");
            assert_eq!(planned, json!({"kind":"unavailable","reason":"timeout"}));
            chat.assert_status(200);
            assert_eq!(chat.json(), json!({"error":"timeout"}));
            explained.assert_status(200);
            let explained = explained.json();
            assert_eq!(explained["rows"][0], rows[0]);
            assert_eq!(explained["ai"], json!({"error":"timeout"}));

            let calls = model_calls(ws.id).await?;
            let mut calls: Vec<&str> = calls.split(' ').collect();
            calls.sort_unstable();
            assert_eq!(
                calls,
                [
                    "assistant_plan:ok",
                    "assistant_plan:timeout",
                    "assistant_query_plan:timeout",
                    "rule_scan:timeout",
                    "workspace_assistant:timeout",
                ]
            );
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    result
}

#[laravel::test]
async fn the_second_planning_call_gets_only_the_time_left_of_the_turn(_app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_model(ws.id, None, "gpt-5-mini", &["assistant_query_plan"]).await?;
    let plan = async |deadline| {
        plan_codemode_query(
            ws.id,
            Some(user.id as i64),
            "Sum the debits by type of account",
            deadline,
        )
        .await
    };

    let http = client::fake().prevent_stray_requests();
    assert_eq!(
        plan(Instant::now()).await?.unwrap_err(),
        PlanCallError::Provider(AiError::Timeout)
    );
    http.assert_nothing_sent();
    assert_eq!(model_calls(ws.id).await?, "");

    // The provider asks for a longer wait than the turn has left.
    let http = client::fake()
        .with(
            OPENAI_URL,
            client::sequence()
                .push(client::response().status(429).header("retry-after", "5"))
                .push(openai_reply(&debit_by_type_plan().to_string())),
        )
        .prevent_stray_requests();
    assert_eq!(
        plan(Instant::now() + Duration::from_secs(3)).await?.unwrap_err(),
        PlanCallError::Provider(AiError::Timeout)
    );
    http.assert_sent_count(1);
    assert_eq!(model_calls(ws.id).await?, "assistant_query_plan:timeout");
    Ok(())
}

#[laravel::test]
async fn follow_up_phrases_without_a_result_ask_for_one_first(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let http = client::fake().prevent_stray_requests();
    for text in ["Compare periods", "Why lower?", "Break down", "Top contributors"] {
        assert_eq!(
            send(&app, &user, question(text)).await,
            json!({"kind":"unavailable","reason":"needs_result"}),
            "{text}"
        );
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn questions_do_not_start_a_read_the_chat_has_no_card_for(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let http = client::fake().prevent_stray_requests();
    for text in [
        "Unmatched statement lines",
        "/unmatched",
        "Show duplicate staged items",
        "Which staged items missing details are left?",
        "Stale proposals",
    ] {
        assert_eq!(
            send(&app, &user, question(text)).await,
            json!({"kind":"unavailable","reason":"not_released"}),
            "{text}"
        );
    }
    http.assert_nothing_sent();
    Ok(())
}

/// Asks a question that gets no answer and returns the reason, which the saved turn holds too.
async fn refused_reason(app: &Application, user: &User, text: &str) -> String {
    let body = question(text);
    let reply = send(app, user, body.clone()).await;
    assert_eq!(reply["kind"], "unavailable", "{reply}");
    assert_eq!(reply.as_object().unwrap().len(), 2, "{reply}");
    let thread = body["thread"].as_str().unwrap();
    let saved = app
        .get(format!("/w/manila-trading/assistant/threads/{thread}"))
        .acting_as(user)
        .await
        .json();
    assert_eq!(
        saved["turns"][0]["tokens"],
        json!({"message_kind":"question","reason":reply["reason"]})
    );
    reply["reason"].as_str().unwrap().to_owned()
}

#[laravel::test]
async fn a_question_without_an_answer_says_why_and_saves_the_reason(app: Application) -> laravel::Result<()> {
    const QUESTION: &str = "How much moved through 10200?";
    let (ws, user) = demo_workspace_and_owner().await?;
    let ws_id = ws.id;
    assert_eq!(refused_reason(&app, &user, QUESTION).await, "unconfigured");
    configure_model(ws_id, None, "gpt-4o-mini", &["assistant_plan", "assistant_query_plan"]).await?;

    let invented = json!({"kind":"propose","operation":"ledger.account_activity","unused":[],
        "hints":[{"field":"account","source":"question","text":"10300"}]});
    let unsupported = json!({"kind":"unsupported","operation":null,"hints":[],"unused":[]});
    let mut no_query = debit_by_type_plan();
    no_query["kind"] = json!("unsupported");
    for (text, reply, reason) in [
        (QUESTION, invented, "not_understood"),
        (QUESTION, unsupported, "not_supported"),
        ("Exploratory ledger query", no_query, "not_supported"),
    ] {
        let _http = client::fake()
            .with(OPENAI_URL, openai_reply(&reply.to_string()))
            .prevent_stray_requests();
        assert_eq!(refused_reason(&app, &user, text).await, reason, "{reply}");
    }

    let set_cap = async |cap: Option<i32>| {
        with_admin_context(async move || {
            db::query!("UPDATE workspaces SET ai_monthly_request_cap = {cap} WHERE id = {ws_id}")
                .update()
                .await
        })
        .await
    };
    let http = client::fake()
        .with(OPENAI_URL, client::response().status(401))
        .prevent_stray_requests();
    set_cap(Some(0)).await?;
    assert_eq!(refused_reason(&app, &user, QUESTION).await, "budget");
    http.assert_nothing_sent();
    set_cap(None).await?;
    assert_eq!(refused_reason(&app, &user, QUESTION).await, "auth");
    Ok(())
}

fn without_planning() -> Application {
    app::testing::configure()
        .with_envs([("BOOKS_ASSISTANT_PLANNING", "false")])
        .create()
}

#[laravel::test(app = without_planning)]
async fn a_question_says_that_planning_is_off(app: Application) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;
    let http = client::fake().prevent_stray_requests();
    for text in ["How much moved through 10200?", "Exploratory ledger query"] {
        assert_eq!(refused_reason(&app, &user, text).await, "planning_off");
    }
    http.assert_nothing_sent();
    Ok(())
}
