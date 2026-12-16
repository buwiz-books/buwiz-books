use app::assistant::activity::{self, Request as ActivityRequest};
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
    let conn_id = str::uuid();
    let model_id = str::uuid();
    let override_id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let capabilities = json!(["text"]).to_string();
    let model_ids = json!([model_id]).to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({conn_id}, {ws_id}, 'openai', 'openai', NULL, {encrypted}, {mask}, true)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({model_id}, {ws_id}, {conn_id}, 'gpt-4o-mini', {capabilities}::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_task_overrides (id, workspace_id, task, model_ids)
             VALUES ({override_id}, {ws_id}, 'assistant_plan', {model_ids}::jsonb)
             ON CONFLICT (workspace_id, task) DO UPDATE SET model_ids = EXCLUDED.model_ids"
        )
        .insert()
        .await?;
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
        app.post(PATH)
            .acting_as(&user)
            .json(body.clone())
            .await
            .assert_status(429);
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
                r#"{"kind":"propose","operation":"ledger.account_activity","hints":[{"field":"account","source":"question","text":"10200"}]}"#,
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
                r#"{"kind":"propose","operation":"ledger.account_activity","hints":[{"field":"account","source":"view_scope","text":"this account"},{"field":"period","source":"question","text":"Dec 2026"}]}"#,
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
async fn preview_elevated_and_mutating_questions_fail_closed_with_zero_ai_calls(
    app: Application,
) -> laravel::Result<()> {
    let (ws, user) = demo_workspace_and_owner().await?;
    configure_planner_model(ws.id).await?;

    let http = client::fake().prevent_stray_requests();

    for question in [
        "profit and loss",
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
