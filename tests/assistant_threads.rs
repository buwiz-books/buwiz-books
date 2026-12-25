use app::assistant::threads;
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    str::{self, Uuid},
    testing::{InteractsWithDatabase, MakesHttpRequests},
    time::ToSpan,
};
use serde_json::{Value, json};

const THREADS_PATH: &str = "/w/manila-trading/assistant/threads";
const MESSAGES_PATH: &str = "/w/manila-trading/assistant/messages";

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

fn turn(thread_id: Uuid, question: &str) -> threads::RecordTurn {
    threads::RecordTurn {
        thread_id,
        turn_id: str::uuid(),
        invocation_id: None,
        question: question.to_string(),
        operation: None,
        result_kind: Some("unavailable".to_string()),
        tokens: json!({}),
        scope_ref: None,
        scope_ttl_secs: None,
        elapsed_ms: None,
    }
}

async fn expire(thread_id: Uuid) -> laravel::Result<()> {
    with_admin_context(async move || {
        db::query!("UPDATE assistant_threads SET expires_at = NOW() - INTERVAL '1 day' WHERE id = {thread_id}")
            .update()
            .await?;
        Ok(())
    })
    .await
}

async fn questions(app: &Application, user: &User, thread_id: Uuid) -> Vec<String> {
    let shown = app.get(format!("{THREADS_PATH}/{thread_id}")).acting_as(user).await;
    shown.assert_status(200);
    shown.json()["turns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|turn| turn["question"].as_str().unwrap().to_string())
        .collect()
}

async fn another_person_and_business() -> laravel::Result<(i64, Uuid)> {
    let person = User::factory().create().await?;
    let business: Option<Uuid> = with_admin_context(async || {
        db::query!("SELECT id FROM workspaces WHERE slug = 'pacific-digital'")
            .scalar()
            .await
    })
    .await?;
    Ok((person.id as i64, business.expect("second demo business")))
}

#[laravel::test]
async fn assistant_threads_crud_isolation_no_answer_bodies_and_retention(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;

    // 1. Create, list, show, rename
    let created_resp = app
        .post(THREADS_PATH)
        .acting_as(&user)
        .json(json!({ "title": "December Cash Check" }))
        .await;
    created_resp.assert_status(200);
    let created: Value = created_resp.json();
    let thread_id: Uuid = created["thread"]["id"].as_str().expect("thread id").parse().unwrap();
    assert_eq!(created["thread"]["title"], "December Cash Check");

    let listed_resp = app.get(THREADS_PATH).acting_as(&user).await;
    listed_resp.assert_status(200);
    let listed: Value = listed_resp.json();
    assert_eq!(listed["threads"].as_array().unwrap().len(), 1);
    assert_eq!(listed["threads"][0]["id"], thread_id.to_string());

    let renamed_resp = app
        .patch(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&user)
        .json(json!({ "title": "Q4 Cash Review" }))
        .await;
    renamed_resp.assert_status(200);
    let renamed: Value = renamed_resp.json();
    assert_eq!(renamed["thread"]["title"], "Q4 Cash Review");

    // 2. Each person sees and changes only their own threads
    let other_user = User::factory()
        .state(|u, _| u.name("Colleague").email("colleague-f9@books.local"))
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

    let other_list_resp = app.get(THREADS_PATH).acting_as(&other_user).await;
    other_list_resp.assert_status(200);
    let other_list: Value = other_list_resp.json();
    assert!(other_list["threads"].as_array().unwrap().is_empty());

    app.get(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&other_user)
        .await
        .assert_status(404);
    app.patch(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&other_user)
        .json(json!({ "title": "Hijacked" }))
        .await
        .assert_status(404);
    app.delete(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&other_user)
        .await
        .assert_status(404);

    // 3. Running a v2 activity read persists turn metadata + scope_ref WITHOUT financial answer bodies
    let turn_id = str::uuid();
    let read_resp = app
        .post(MESSAGES_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": thread_id,
            "turn": turn_id,
            "message": {
                "kind": "operation",
                "operation": "ledger.account_activity",
                "metric_version": 1,
                "fields": {
                    "account": "10200",
                    "period": { "mode": "month", "year": 2026, "month": 12 }
                }
            }
        }))
        .await;
    read_resp.assert_status(200);
    let read_reply: Value = read_resp.json();
    let scope_ref = read_reply["result"]["scope"].as_str().expect("verified scope ref");

    let detail_resp = app.get(format!("{THREADS_PATH}/{thread_id}")).acting_as(&user).await;
    detail_resp.assert_status(200);
    let detail: Value = detail_resp.json();
    let turns = detail["turns"].as_array().unwrap();
    assert_eq!(turns.len(), 1);
    assert_eq!(turns[0]["id"], turn_id.to_string());
    assert_eq!(turns[0]["operation"], "ledger.account_activity");
    assert_eq!(turns[0]["result_kind"], "result");
    assert_eq!(turns[0]["scope_ref"], scope_ref);
    assert_eq!(turns[0]["scope_expired"], false);
    // Refresh inputs (record, period ranges, fields) are preserved without financial bodies
    assert_eq!(turns[0]["tokens"]["fields"]["account"], "10200");
    assert_eq!(turns[0]["tokens"]["resolved"]["record"]["label"], "Cash in Bank");
    assert_eq!(turns[0]["tokens"]["resolved"]["ranges"][0]["from"], "2026-12-01");

    // Batch read persists nested scope references
    let batch_turn = str::uuid();
    let batch_resp = app
        .post(MESSAGES_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": thread_id,
            "turn": batch_turn,
            "message": {
                "kind": "batch",
                "actions": [
                    {
                        "operation": "ledger.account_activity",
                        "metric_version": 1,
                        "fields": { "account": "10200", "period": { "mode": "month", "year": 2026, "month": 12 } }
                    },
                    {
                        "operation": "ledger.account_activity",
                        "metric_version": 1,
                        "fields": { "account": "10200", "period": { "mode": "month", "year": 2026, "month": 11 } }
                    }
                ]
            }
        }))
        .await;
    batch_resp.assert_status(200);
    let batch_detail: Value = app
        .get(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&user)
        .await
        .json();
    let batch_saved = batch_detail["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == batch_turn.to_string())
        .expect("batch turn must be persisted");
    assert!(
        batch_saved["scope_ref"].as_str().is_some(),
        "batch turn must persist a scope_ref"
    );
    assert_eq!(batch_saved["tokens"]["resolved_results"].as_array().unwrap().len(), 2);

    // Verify NO verified financial answer bodies are persisted in thread detail
    let serialized = serde_json::to_string(&batch_detail).unwrap();
    for forbidden in ["106550", "192900", "86350", "\"metrics\"", "\"journals\""] {
        assert!(
            !serialized.contains(forbidden),
            "saved thread detail must not retain financial answer body token `{forbidden}`"
        );
    }

    // 4. Expired scope reports scope_expired = true
    with_workspace_context(
        workspace.id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_| {
            db::query!(
                "UPDATE assistant_turns
                 SET scope_expires_at = NOW() - INTERVAL '1 minute'
                 WHERE id = {turn_id}"
            )
            .update()
            .await?;
            Ok(())
        },
    )
    .await?;

    let expired_resp = app.get(format!("{THREADS_PATH}/{thread_id}")).acting_as(&user).await;
    expired_resp.assert_status(200);
    let expired_detail: Value = expired_resp.json();
    let expired_turn = expired_detail["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == turn_id.to_string())
        .expect("first turn must be persisted");
    assert_eq!(expired_turn["scope_expired"], true);

    // 5. 30-day retention sweep excludes and removes expired threads
    with_workspace_context(
        workspace.id,
        Some(user.id as i64),
        WorkspaceRole::Owner,
        async move |_| {
            db::query!(
                "UPDATE assistant_threads
                 SET expires_at = NOW() - INTERVAL '1 day'
                 WHERE id = {thread_id}"
            )
            .update()
            .await?;
            Ok(())
        },
    )
    .await?;

    app.get(format!("{THREADS_PATH}/{thread_id}"))
        .acting_as(&user)
        .await
        .assert_status(404);

    threads::sweep_expired_threads_task().await?;
    app.assert_database_missing("assistant_threads", json!({ "id": thread_id }))
        .await;

    Ok(())
}

#[laravel::test]
async fn a_turn_sent_to_an_expired_thread_starts_it_afresh(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let actor = user.id as i64;
    let thread_id = str::uuid();

    threads::record_turn(workspace.id, actor, WorkspaceRole::Owner, turn(thread_id, "First")).await?;
    assert_eq!(questions(&app, &user, thread_id).await, ["First"]);

    expire(thread_id).await?;
    threads::record_turn(workspace.id, actor, WorkspaceRole::Owner, turn(thread_id, "Second")).await?;
    assert_eq!(questions(&app, &user, thread_id).await, ["Second"]);

    Ok(())
}

#[laravel::test]
async fn a_turn_belongs_to_the_business_and_the_person_of_its_thread(_app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let owner = user.id as i64;
    let (person, business) = another_person_and_business().await?;
    let thread = threads::create_thread(workspace.id, owner, WorkspaceRole::Owner, "Cash check").await?;
    let thread_id = thread.id;
    let insert_turn = async |workspace_id: Uuid, actor_id: i64| {
        let id = str::uuid();
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO assistant_turns (id, thread_id, workspace_id, actor_id, question)
                 VALUES ({id}, {thread_id}, {workspace_id}, {actor_id}, 'Cash?')"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await
    };

    insert_turn(workspace.id, owner).await?;
    for (workspace_id, actor_id) in [(business, owner), (workspace.id, person)] {
        let refused = insert_turn(workspace_id, actor_id).await.unwrap_err();
        assert!(db::is_foreign_key_violation(&refused), "{refused}");
    }

    threads::delete_thread(workspace.id, owner, WorkspaceRole::Owner, thread_id).await?;
    let left: Option<i64> = with_admin_context(async move || {
        db::query!("SELECT COUNT(*) FROM assistant_turns WHERE thread_id = {thread_id}")
            .scalar()
            .await
    })
    .await?;
    assert_eq!(left, Some(0));

    Ok(())
}

#[laravel::test]
async fn a_person_can_start_thirty_threads_a_minute(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let colleague = User::factory().create().await?;
    let (member_id, workspace_id, colleague_id) = (str::uuid(), workspace.id, colleague.id as i64);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {workspace_id}, {colleague_id}, 'admin')"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    app.freeze_time();
    let start = async |person: &User, path: &str| {
        app.post(path)
            .acting_as(person)
            .json(json!({ "title": "Cash check" }))
            .await
    };

    for _ in 0..30 {
        start(&user, THREADS_PATH).await.assert_status(200);
    }
    start(&user, THREADS_PATH).await.assert_status(429);
    start(&colleague, THREADS_PATH).await.assert_status(200);
    start(&user, "/w/pacific-digital/assistant/threads")
        .await
        .assert_status(200);

    app.travel(1.minutes());
    start(&user, THREADS_PATH).await.assert_status(200);

    Ok(())
}

#[laravel::test]
async fn a_long_thread_shows_its_newest_turns_oldest_first(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let (workspace_id, actor) = (workspace.id, user.id as i64);
    let thread = threads::create_thread(workspace_id, actor, WorkspaceRole::Owner, "Long thread").await?;
    let thread_id = thread.id;
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO assistant_turns (id, thread_id, workspace_id, actor_id, question, created_at)
             SELECT gen_random_uuid(), {thread_id}, {workspace_id}, {actor}, 'Question ' || n,
                    NOW() - make_interval(mins => 300 - n)
             FROM generate_series(1, 203) AS n"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let shown = questions(&app, &user, thread_id).await;
    let newest: Vec<String> = (4..=203).map(|n| format!("Question {n}")).collect();
    assert_eq!(shown, newest);

    Ok(())
}

/// How many rows of a table a person sees in a business, when the query itself has no condition.
async fn visible_rows(table: &'static str, workspace: Uuid, actor: i64) -> laravel::Result<u64> {
    with_workspace_context(workspace, Some(actor), WorkspaceRole::Owner, async move |_| {
        db::table(table).count().await
    })
    .await
}

#[laravel::test]
async fn row_rules_keep_assistant_and_ai_rows_to_their_business_and_person(_app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let (workspace_id, actor) = (workspace.id, user.id as i64);
    let (person, business) = another_person_and_business().await?;
    threads::record_turn(workspace_id, actor, WorkspaceRole::Owner, turn(str::uuid(), "Cash?")).await?;
    let id = str::uuid();
    with_workspace_context(workspace_id, Some(actor), WorkspaceRole::Owner, async move |_| {
        db::query!("INSERT INTO ai_capability_defaults (id, workspace_id, capability) VALUES ({id}, {workspace_id}, 'text')")
            .insert()
            .await?;
        db::query!("INSERT INTO ai_task_overrides (id, workspace_id, task) VALUES ({id}, {workspace_id}, 'assistant_plan')")
            .insert()
            .await?;
        db::query!(
            "INSERT INTO ai_invocations (id, workspace_id, user_id, task, capability, status)
             VALUES ({id}, {workspace_id}, {actor}, 'assistant_plan', 'text', 'ok')"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_feedback (id, workspace_id, invocation_id, user_id, task, subject_type, subject_id, suggested, accepted)
             VALUES ({id}, {workspace_id}, {id}, {actor}, 'assistant_plan', 'question', {id}, '{{}}', TRUE)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    for (table, personal) in [
        ("assistant_threads", true),
        ("assistant_turns", true),
        ("ai_capability_defaults", false),
        ("ai_task_overrides", false),
        ("ai_invocations", false),
        ("ai_feedback", false),
    ] {
        assert_eq!(visible_rows(table, workspace_id, actor).await?, 1, "{table}: own rows");
        assert_eq!(
            visible_rows(table, business, actor).await?,
            0,
            "{table}: another business"
        );
        if personal {
            assert_eq!(
                visible_rows(table, workspace_id, person).await?,
                0,
                "{table}: another person"
            );
        }
    }

    Ok(())
}

#[laravel::test]
async fn the_hourly_task_removes_only_expired_threads_in_every_business(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;
    let actor = user.id as i64;
    let (_person, business) = another_person_and_business().await?;
    let mut expired = Vec::new();
    let mut live = Vec::new();
    for workspace_id in [workspace.id, business] {
        let old = threads::create_thread(workspace_id, actor, WorkspaceRole::Owner, "Old").await?;
        expire(old.id).await?;
        expired.push(old.id);
        let new = threads::create_thread(workspace_id, actor, WorkspaceRole::Owner, "New").await?;
        live.push(new.id);
    }

    threads::sweep_expired_threads_task().await?;

    for id in expired {
        app.assert_database_missing("assistant_threads", json!({ "id": id }))
            .await;
    }
    for id in live {
        app.assert_database_has("assistant_threads", json!({ "id": id })).await;
    }

    Ok(())
}
