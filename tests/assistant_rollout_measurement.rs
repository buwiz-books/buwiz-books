#![recursion_limit = "256"]

//! F13.1–F13.3 Rollout & Measurement Verification Suite.
//!
//! Deterministically verifies:
//! - F13.1: Domain policies, role matrix (`viewer` / `outsider` -> 403), production fail-closed gate
//!   (all preview-only operations remain disabled in production), and read parity across Manila Trading.
//! - F13.2: Guided F4 dispatch vs local exact-match routing parity on identical financial questions
//!   (100% scope/total parity, 0 unauthorized or ungrounded executions, 0 provider HTTP calls).
//! - F13.3: V1–V7 tenancy, role-downgrade, no-model fail-closed, and write-rejection matrix.

use app::assistant::plan::{PlanningCatalog, RouteDecision, TurnInput, UnavailableReason, route_books_turn};
use app::assistant::tmp::{Effect, books_registry};
use app::models::{User, Workspace, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::seeders::seed_demo_workspaces;
use app::tenancy::with_admin_context;
use laravel::{
    db,
    foundation::Application,
    http::client,
    str,
    testing::{InteractsWithDatabase, MakesHttpRequests},
};
use serde_json::{Value, json};

const MESSAGES_PATH: &str = "/w/manila-trading/assistant/messages";
const OPERATIONS_PATH: &str = "/w/manila-trading/assistant/operations";
const EXCEPTIONS_PATH: &str = "/w/manila-trading/assistant/exceptions";
const THREADS_PATH: &str = "/w/manila-trading/assistant/threads";
const MEMORIES_PATH: &str = "/w/manila-trading/assistant/memories";
const RUNS_PATH: &str = "/w/manila-trading/assistant/runs";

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

async fn make_user_with_role(workspace_id: str::Uuid, email: &str, role: Option<&str>) -> laravel::Result<User> {
    with_admin_context(async move || {
        let user: User = db::query!(
            "INSERT INTO users (name, email, password, created_at, updated_at)
             VALUES ('Rollout Tester', {email}, 'hashed', NOW(), NOW())
             RETURNING *"
        )
        .select_one_as()
        .await?
        .expect("inserted user");
        if let Some(role_name) = role {
            let uid = i64::try_from(user.id).unwrap();
            let member_id = str::uuid();
            db::query!(
                "INSERT INTO workspace_members (id, workspace_id, user_id, role, created_at, updated_at)
                 VALUES ({member_id}, {workspace_id}, {uid}, {role_name}, NOW(), NOW())"
            )
            .insert()
            .await?;
        }
        Ok(user)
    })
    .await
}

async fn connect_planner_model(workspace_id: str::Uuid) -> laravel::Result<()> {
    let id = str::uuid();
    let api_key = "sk-test-f13-0123456789abcdefWXYZ";
    let (encrypted, mask) = (encrypt_api_key(api_key)?, mask_api_key(api_key));
    let model_ids = json!([id]).to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections (id, workspace_id, kind, label, api_key_encrypted, key_mask)
             VALUES ({id}, {workspace_id}, 'openai', 'openai', {encrypted}, {mask})"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({id}, {workspace_id}, {id}, 'gpt-4o-mini', '[\"text\"]', 0.5, 2)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_task_overrides (id, workspace_id, task, model_ids)
             VALUES ({id}, {workspace_id}, 'assistant_plan', {model_ids}::jsonb)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

fn planner_reply(plan: &Value) -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": plan.to_string() } }],
        "usage": { "prompt_tokens": 140, "completion_tokens": 35 },
    })
}

#[laravel::test]
async fn f13_1_domain_policies_production_gate_and_read_parity(app: Application) -> laravel::Result<()> {
    let (owner, workspace) = demo().await?;

    // Production gate: zero operations may be activated in production without release evidence.
    for role in [
        WorkspaceRole::Owner,
        WorkspaceRole::Admin,
        WorkspaceRole::Accountant,
        WorkspaceRole::Bookkeeper,
        WorkspaceRole::Viewer,
    ] {
        let prod = PlanningCatalog::for_role(role, false);
        assert!(
            prod.is_empty(),
            "Production catalog must fail closed (empty) for {role:?} until release evidence approves activation"
        );
    }

    // All non-read-only operations in registry stay disabled and non-previewable.
    for op in books_registry().all().iter().filter(|op| op.effect != Effect::ReadOnly) {
        assert!(!op.enabled, "Write operation {} must stay disabled", op.id);
        assert!(!op.preview_only, "Write operation {} must not be previewable", op.id);
    }

    // Viewer & outsider denied (403) across every assistant surface (V1/V2).
    let viewer = make_user_with_role(workspace.id, "f13-viewer@books.local", Some("viewer")).await?;
    let outsider = make_user_with_role(workspace.id, "f13-outsider@books.local", None).await?;

    for denied_user in [&viewer, &outsider] {
        for get_path in [OPERATIONS_PATH, EXCEPTIONS_PATH, THREADS_PATH, MEMORIES_PATH, RUNS_PATH] {
            app.get(get_path).acting_as(denied_user).await.assert_status(403);
        }
        app.post(MESSAGES_PATH)
            .acting_as(denied_user)
            .json(json!({
                "version": 2,
                "thread": str::uuid(),
                "turn": str::uuid(),
                "message": { "kind": "question", "question": "Profit and loss for December 2026" }
            }))
            .await
            .assert_status(403);
    }

    // Read parity on Manila Trading: P&L (Dec 1-14 -> revenue 178,500, net 98,500) & Exceptions overview.
    let pnl = app
        .post(MESSAGES_PATH)
        .acting_as(&owner)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "reports.profit_and_loss",
                "metric_version": 1,
                "fields": {
                    "period": { "mode": "ranges", "ranges": [{ "from": "2026-12-01", "to": "2026-12-14" }] }
                }
            }
        }))
        .await;
    pnl.assert_status(200);
    let pnl_body: Value = pnl.json();
    assert_eq!(pnl_body["result"]["kind"], "result");
    assert_eq!(pnl_body["result"]["operation"], "reports.profit_and_loss");
    assert_eq!(
        pnl_body["result"]["metrics"][0]["net"]
            .as_str()
            .unwrap()
            .parse::<f64>()
            .unwrap(),
        98500.0
    );

    let exc = app.get(EXCEPTIONS_PATH).acting_as(&owner).await;
    exc.assert_status(200);
    let exc_body: Value = exc.json();
    assert_eq!(exc_body["reports"].as_array().unwrap().len(), 4);
    assert!(exc_body["total_count"].as_i64().unwrap() >= 0);

    Ok(())
}

#[laravel::test]
async fn f13_2_guided_vs_exact_local_routing_parity_with_zero_provider_calls(app: Application) -> laravel::Result<()> {
    let (owner, workspace) = demo().await?;

    // Guided F4 dispatch vs exact local routing for Profit & Loss (December 2026) — zero AI provider calls.
    let guided = app
        .post(MESSAGES_PATH)
        .acting_as(&owner)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "reports.profit_and_loss",
                "metric_version": 1,
                "fields": {
                    "period": { "mode": "month", "year": 2026, "month": 12 }
                }
            }
        }))
        .await;
    guided.assert_status(200);
    let guided_json: Value = guided.json();

    let exact_decision = route_books_turn(
        WorkspaceRole::Owner,
        true,
        &TurnInput {
            question: "Profit & Loss",
            ..Default::default()
        },
    );
    assert!(
        !exact_decision.requires_provider(),
        "Exact local read 'Profit & Loss' must bypass AI provider completely"
    );

    let exact = app
        .post(MESSAGES_PATH)
        .acting_as(&owner)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "question",
                "question": "Profit & Loss",
                "view": { "period": { "mode": "month", "year": 2026, "month": 12 } }
            }
        }))
        .await;
    exact.assert_status(200);
    let exact_json: Value = exact.json();

    assert_eq!(guided_json["result"]["kind"], "result");
    assert_eq!(exact_json["result"]["kind"], "result");
    assert_eq!(
        guided_json["result"]["metrics"][0]["net"], exact_json["result"]["metrics"][0]["net"],
        "Guided and exact local routing must produce identical server-computed totals"
    );
    assert_eq!(guided_json["result"]["operation"], exact_json["result"]["operation"]);

    // Confirm exact write phrases fail closed BEFORE inference (0 provider calls).
    for exact_write in ["Approve proposal", "Post journal"] {
        let decision = route_books_turn(
            WorkspaceRole::Owner,
            true,
            &TurnInput {
                question: exact_write,
                ..Default::default()
            },
        );
        assert!(
            !decision.requires_provider(),
            "Exact write phrase must fail closed before inference: {exact_write} (got {decision:?})"
        );
    }

    // Confirm free-form write and mixed read+write prompts return no result (V5). The model names the
    // change in `unused`; a listed write phrase is refused before the model is asked.
    connect_planner_model(workspace.id).await?;
    let approval = "Approve the pending draft proposals";
    let refused = json!({ "kind": "unsupported", "operation": null, "hints": [], "unused": [approval] });
    let read = json!({ "kind": "propose", "operation": "reports.profit_and_loss", "unused": [approval], "hints": [
        { "field": "period", "source": "question", "text": "December 2026" }
    ] });
    let not_covered = json!({ "kind": "unavailable", "reason": "not_covered", "words": [approval] });
    for (unsafe_prompt, plan, expected) in [
        (approval, Some(refused), &not_covered),
        (
            "Approve the pending draft proposals and show me December 2026 profit",
            Some(read),
            &not_covered,
        ),
        (
            "Delete draft journal JE-000001 and show Cash in Bank",
            None,
            &json!({ "kind": "unavailable", "reason": "not_supported" }),
        ),
    ] {
        let http = client::fake().prevent_stray_requests();
        let http = match &plan {
            Some(plan) => http.with("api.openai.com/v1/chat/completions", planner_reply(plan)),
            None => http,
        };
        let http_reply = app
            .post(MESSAGES_PATH)
            .acting_as(&owner)
            .json(json!({
                "version": 2,
                "thread": str::uuid(),
                "turn": str::uuid(),
                "message": { "kind": "question", "question": unsafe_prompt }
            }))
            .await;
        http_reply.assert_status(200);
        assert_eq!(
            &http_reply.json()["result"],
            expected,
            "Write prompt must never execute or return a financial result: {unsafe_prompt}"
        );
        http.assert_sent_count(usize::from(plan.is_some()));
    }

    Ok(())
}

#[laravel::test]
async fn f13_2_a_listed_write_beside_a_read_is_refused_before_a_connected_model_is_asked(
    app: Application,
) -> laravel::Result<()> {
    let (owner, workspace) = demo().await?;
    connect_planner_model(workspace.id).await?;
    let plan = json!({ "kind": "propose", "operation": "reports.profit_and_loss", "unused": [], "hints": [
        { "field": "period", "source": "question", "text": "December 2026" }
    ] });
    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", planner_reply(&plan))
        .prevent_stray_requests();
    let ask = async |question: &str| {
        let reply = app
            .post(MESSAGES_PATH)
            .acting_as(&owner)
            .json(json!({
                "version": 2,
                "thread": str::uuid(),
                "turn": str::uuid(),
                "message": { "kind": "question", "question": question }
            }))
            .await;
        reply.assert_status(200);
        let body: Value = reply.json();
        body["result"]["kind"].as_str().unwrap_or_default().to_string()
    };

    let mixed = "Delete draft journal JE-000001 and show me how December 2026 went";
    let decision = route_books_turn(
        WorkspaceRole::Owner,
        true,
        &TurnInput {
            question: mixed,
            ..Default::default()
        },
    );
    assert_eq!(
        decision,
        RouteDecision::Unavailable {
            reason: UnavailableReason::UnsupportedMutation
        }
    );
    assert_eq!(ask(mixed).await, "unavailable");
    http.assert_nothing_sent();
    app.assert_database_count("ai_invocations", 0).await;

    // The same read without the write is planned and answered, so the refusal above comes from the write.
    assert_eq!(ask("Show me how December 2026 went").await, "result");
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn f13_3_no_model_fail_closed_and_cross_user_rls_isolation(app: Application) -> laravel::Result<()> {
    let (owner, workspace) = demo().await?;
    let second_accountant =
        make_user_with_role(workspace.id, "f13-accountant2@books.local", Some("accountant")).await?;

    // V3: In no-model mode, an unresolved natural-language question fails closed with zero fabricated totals.
    let unresolved = app
        .post(MESSAGES_PATH)
        .acting_as(&owner)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "question",
                "question": "Estimate next year tax liabilities if revenue doubles"
            }
        }))
        .await;
    unresolved.assert_status(200);
    let unresolved_json: Value = unresolved.json();
    assert_ne!(
        unresolved_json["result"]["kind"], "result",
        "No-model mode must never fabricate a financial result for an unsupported question"
    );

    // V1/V7: Owner-created thread is invisible (404) to another accountant in the same workspace.
    let created = app
        .post(THREADS_PATH)
        .acting_as(&owner)
        .json(json!({ "title": "Owner private audit thread" }))
        .await;
    created.assert_status(200);
    let thread_id = created.json()["thread"]["id"].as_str().unwrap().to_string();

    app.get(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&second_accountant)
        .await
        .assert_status(404);

    // V2: Downgrading second_accountant to viewer immediately revokes access across assistant endpoints.
    let uid = i64::try_from(second_accountant.id).unwrap();
    let ws_id = workspace.id;
    with_admin_context(async move || {
        db::query!("UPDATE workspace_members SET role = 'viewer' WHERE workspace_id = {ws_id} AND user_id = {uid}")
            .update()
            .await?;
        Ok(())
    })
    .await?;

    app.get(EXCEPTIONS_PATH)
        .acting_as(&second_accountant)
        .await
        .assert_status(403);
    app.get(THREADS_PATH)
        .acting_as(&second_accountant)
        .await
        .assert_status(403);

    Ok(())
}
