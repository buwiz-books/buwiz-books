use app::assistant::threads::sweep_expired_threads_task;
use app::models::User;
use laravel::db;
use laravel::testing::prelude::*;

/// Joins the workspace as a bookkeeper, with one of everything that the assistant keeps for a person.
async fn join_and_ask(name: &str) -> laravel::Result<User> {
    let person = User::factory().create().await?;
    let user_id = person.id as i64;
    db::query!(
        "WITH shop AS (SELECT id FROM workspaces WHERE slug = 'shop'),
              member AS (
                  INSERT INTO workspace_members (id, workspace_id, user_id, role)
                  SELECT gen_random_uuid(), id, {user_id}, 'bookkeeper' FROM shop
              ),
              thread AS (
                  INSERT INTO assistant_threads (id, workspace_id, actor_id, title)
                  SELECT gen_random_uuid(), id, {user_id}, {name} FROM shop
                  RETURNING id, workspace_id, actor_id, title
              ),
              turn AS (
                  INSERT INTO assistant_turns (id, thread_id, workspace_id, actor_id, question)
                  SELECT gen_random_uuid(), id, workspace_id, actor_id, title FROM thread
              ),
              memory AS (
                  INSERT INTO assistant_memories (id, workspace_id, actor_id, key, value)
                  SELECT gen_random_uuid(), workspace_id, actor_id, 'name', title FROM thread
              )
         INSERT INTO assistant_runs (id, workspace_id, actor_id, kind, title, status)
         SELECT gen_random_uuid(), workspace_id, actor_id, 'month_end_check', title, 'completed' FROM thread"
    )
    .insert()
    .await?;
    Ok(person)
}

async fn whose_records_are_left() -> laravel::Result<Vec<String>> {
    db::query!(
        "SELECT 'memory of ' || value FROM assistant_memories
         UNION ALL SELECT 'run of ' || title FROM assistant_runs
         UNION ALL SELECT 'thread of ' || title FROM assistant_threads
         UNION ALL SELECT 'turn of ' || question FROM assistant_turns
         ORDER BY 1"
    )
    .select_as()
    .await
}

#[laravel::test]
async fn the_sweep_deletes_what_the_assistant_kept_for_removed_members(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Shop", "slug": "shop" }))
        .await
        .assert_status(201);
    join_and_ask("Ana").await?;
    let ben = join_and_ask("Ben").await?;

    sweep_expired_threads_task().await?;
    assert_eq!(whose_records_are_left().await?.len(), 8);

    let members = app.get("/w/shop/members").acting_as(&owner).await.json();
    let member = members["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["email"] == ben.email)
        .expect("Ben")["id"]
        .clone();
    app.delete(format!("/w/shop/members/{}", member.as_str().expect("an ID")))
        .acting_as(&owner)
        .await
        .assert_ok();
    sweep_expired_threads_task().await?;
    assert_eq!(
        whose_records_are_left().await?,
        ["memory of Ana", "run of Ana", "thread of Ana", "turn of Ana"]
    );
    Ok(())
}
