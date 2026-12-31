#![recursion_limit = "256"]

use app::assistant::runs;
use app::jobs::ExecuteAssistantRunJob;
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    queue,
    str::{self, Uuid},
    testing::{MakesHttpRequests, TestResponse},
};
use serde_json::{Value, json};

#[path = "support/external_database.rs"]
mod external_database;

const RUNS_PATH: &str = "/w/manila-trading/assistant/runs";
const THREADS_PATH: &str = "/w/manila-trading/assistant/threads";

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

#[laravel::test]
async fn assistant_runs_execute_cancel_isolate_and_recover(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let fake_queue = queue::fake();

    // 1. Enqueue month_end_check on the `ai` queue
    let create_resp = app
        .post(RUNS_PATH)
        .acting_as(&user)
        .json(json!({
            "kind": "month_end_check",
            "year": 2026,
            "month": 12
        }))
        .await;
    create_resp.assert_status(200);
    let created: Value = create_resp.json();
    let run_id: Uuid = created["run"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(created["run"]["status"], "queued");
    assert_eq!(created["run"]["steps"].as_array().unwrap().len(), 3);
    fake_queue.assert_pushed::<ExecuteAssistantRunJob>();

    // 2. Each person sees and cancels only their own runs
    let other_user = User::factory()
        .state(|u, _| u.name("Colleague").email("colleague-runs@books.local"))
        .create()
        .await?;
    let ws_id = workspace.id;
    let other_id = other_user.id as i64;
    let role_str = WorkspaceRole::Admin.as_str();
    let member_id = str::uuid();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {other_id}, {role_str})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let other_list: Value = app.get(RUNS_PATH).acting_as(&other_user).await.json();
    assert!(other_list["runs"].as_array().unwrap().is_empty());
    app.get(format!("{RUNS_PATH}/{run_id}"))
        .acting_as(&other_user)
        .await
        .assert_status(404);
    app.post(format!("{RUNS_PATH}/{run_id}/cancel"))
        .acting_as(&other_user)
        .await
        .assert_status(404);

    // 3. Execute worker: completes all 3 read-only steps and creates linked child thread (no financial bodies)
    runs::execute_run(workspace.id, user.id as i64, run_id).await?;

    let completed: Value = app.get(format!("{RUNS_PATH}/{run_id}")).acting_as(&user).await.json();
    assert_eq!(completed["run"]["status"], "completed");
    assert_eq!(completed["run"]["attempt_count"], 1);
    let steps = completed["run"]["steps"].as_array().unwrap();
    assert!(steps.iter().all(|s| s["status"] == "done"));
    let child_thread_id = completed["run"]["child_thread_id"].as_str().expect("child thread id");

    let child_detail: Value = app
        .get(format!("{THREADS_PATH}/{child_thread_id}"))
        .acting_as(&user)
        .await
        .json();
    let child_turns = child_detail["turns"].as_array().unwrap();
    assert_eq!(child_turns.len(), 3);
    assert!(child_turns.iter().all(|t| t["scope_ref"].as_str().is_some()));

    let serialized = serde_json::to_string(&completed).unwrap() + &serde_json::to_string(&child_detail).unwrap();
    for forbidden in ["178500", "98500", "40000", "500000"] {
        assert!(
            !serialized.contains(forbidden),
            "background run & child thread must not retain financial total `{forbidden}`"
        );
    }

    // 4. Cancelling a queued run prevents worker execution
    let cancel_create: Value = app
        .post(RUNS_PATH)
        .acting_as(&user)
        .json(json!({ "kind": "month_end_check", "year": 2026, "month": 11 }))
        .await
        .json();
    let cancel_id: Uuid = cancel_create["run"]["id"].as_str().unwrap().parse().unwrap();

    let cancelled: Value = app
        .post(format!("{RUNS_PATH}/{cancel_id}/cancel"))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(cancelled["run"]["status"], "cancelled");

    runs::execute_run(workspace.id, user.id as i64, cancel_id).await?;
    let after_worker: Value = app
        .get(format!("{RUNS_PATH}/{cancel_id}"))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(after_worker["run"]["status"], "cancelled");
    assert!(after_worker["run"]["child_thread_id"].is_null());

    // 5. Stale running run recovery: retry when attempt_count < max_attempts, fail when exhausted
    let retry_create: Value = app
        .post(RUNS_PATH)
        .acting_as(&user)
        .json(json!({ "kind": "month_end_check", "year": 2026, "month": 10 }))
        .await
        .json();
    let retry_id: Uuid = retry_create["run"]["id"].as_str().unwrap().parse().unwrap();

    let exhaust_create: Value = app
        .post(RUNS_PATH)
        .acting_as(&user)
        .json(json!({ "kind": "month_end_check", "year": 2026, "month": 9 }))
        .await
        .json();
    let exhaust_id: Uuid = exhaust_create["run"]["id"].as_str().unwrap().parse().unwrap();

    with_workspace_context(
        workspace.id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_| {
            db::query!(
                "UPDATE assistant_runs
                 SET status = 'running', attempt_count = 1, updated_at = NOW() - INTERVAL '10 minutes'
                 WHERE id = {retry_id}"
            )
            .update()
            .await?;
            db::query!(
                "UPDATE assistant_runs
                 SET status = 'running', attempt_count = 3, updated_at = NOW() - INTERVAL '10 minutes'
                 WHERE id = {exhaust_id}"
            )
            .update()
            .await?;
            Ok(())
        },
    )
    .await?;

    let recovered = runs::recover_stale_runs().await?;
    assert_eq!(recovered, 2);

    let retry_after: Value = app.get(format!("{RUNS_PATH}/{retry_id}")).acting_as(&user).await.json();
    assert_eq!(retry_after["run"]["status"], "queued");

    let exhaust_after: Value = app
        .get(format!("{RUNS_PATH}/{exhaust_id}"))
        .acting_as(&user)
        .await
        .json();
    assert_eq!(exhaust_after["run"]["status"], "failed");
    assert!(exhaust_after["run"]["error"].as_str().unwrap().contains("timed out"));

    Ok(())
}

async fn start_december_check(app: &Application, user: &User) -> TestResponse {
    app.post(RUNS_PATH)
        .acting_as(user)
        .json(json!({ "kind": "month_end_check", "year": 2026, "month": 12 }))
        .await
}

#[laravel::test]
async fn a_person_can_start_thirty_runs_a_minute(app: Application) -> laravel::Result<()> {
    let (user, _workspace) = demo().await?;
    let _queue = queue::fake();
    app.freeze_time();

    for _ in 0..30 {
        let started = start_december_check(&app, &user).await;
        started.assert_status(200);
        let run_id = started.json()["run"]["id"].as_str().unwrap().to_string();
        app.post(format!("{RUNS_PATH}/{run_id}/cancel"))
            .acting_as(&user)
            .await
            .assert_status(200);
    }
    start_december_check(&app, &user).await.assert_status(429);

    Ok(())
}

#[laravel::test]
async fn a_month_end_check_does_not_start_in_production() -> laravel::Result<()> {
    let (_app, database) = external_database::migrated_app("assistant_runs_production").await?;
    let url = external_database::database_url(&database)?;
    let production = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "production"),
            ("BOOKS_ASSISTANT_CHAT", "true"),
            ("BOOKS_ACTIVITY_PILOT", "true"),
            ("DATABASE_URL", &url),
            ("ADMIN_DATABASE_URL", &url),
        ])
        .create();
    let outcome: laravel::Result<(u16, Option<i64>)> = production
        .scope(async || {
            let (user, _workspace) = demo().await?;
            let _queue = queue::fake();
            let refused = start_december_check(&production, &user).await;
            let saved = with_admin_context(async || db::query!("SELECT COUNT(*) FROM assistant_runs").scalar().await);
            Ok((refused.status().as_u16(), saved.await?))
        })
        .await;

    external_database::drop_database(database).await?;
    assert_eq!(outcome?, (403, Some(0)));
    Ok(())
}
