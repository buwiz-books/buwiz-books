use app::models::User;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::json;

async fn workspace_with_owner(app: &Application, slug: &str) -> laravel::Result<(Uuid, User)> {
    let pw = Password::from("TmpOps!2026");
    let email = format!("{slug}@example.com");
    let owner: User = create!(User {
        name: "TMP Owner",
        email: &email,
        password: &pw,
    })
    .await?;
    let resp = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": format!("Workspace {slug}"),
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
        }))
        .await;
    resp.assert_status(201);
    Ok((resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap(), owner))
}

async fn add_member(workspace_id: Uuid, role: &str) -> laravel::Result<User> {
    let pw = Password::from("TmpOps!2026");
    let email = format!("member-{role}-{}@example.com", str::uuid());
    let user: User = create!(User {
        name: format!("Member {role}"),
        email: &email,
        password: &pw,
    })
    .await?;
    let member_id = str::uuid();
    let uid = user.id as i64;
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {workspace_id}, {uid}, {role})"
    )
    .insert()
    .await?;
    Ok(user)
}

#[laravel::test]
async fn assistant_operations_enforces_auth_and_per_operation_policies(app: Application) -> laravel::Result<()> {
    let (ws, owner) = workspace_with_owner(&app, "tmp-ops").await?;
    let (_, outsider) = workspace_with_owner(&app, "tmp-ops-outside").await?;
    let viewer = add_member(ws, "viewer").await?;
    let bookkeeper = add_member(ws, "bookkeeper").await?;
    let accountant = add_member(ws, "accountant").await?;
    let admin = add_member(ws, "admin").await?;

    let path = "/w/tmp-ops/assistant/operations";

    app.get(path).await.assert_status(401);
    app.get(path).acting_as(&outsider).await.assert_status(403);
    app.get(path).acting_as(&viewer).await.assert_status(403);

    let bk_res = app.get(path).acting_as(&bookkeeper).await;
    bk_res.assert_status(200);
    let bk_body = bk_res.json();
    assert_eq!(bk_body["version"], 1);
    let bk_ops = bk_body["operations"].as_array().expect("operations array");
    assert_eq!(bk_ops.len(), 7);
    let bk_ids: Vec<&str> = bk_ops.iter().filter_map(|o| o["id"].as_str()).collect();
    assert!(bk_ids.contains(&"ledger.account_activity"));
    assert!(bk_ids.contains(&"accounts.category_activity"));
    assert!(!bk_ids.contains(&"migration.blockers"));
    for op in bk_ops {
        assert_eq!(op["preview_only"], true);
        assert_eq!(op["verified"], false);
        assert_eq!(op["enabled"], false);
        assert_eq!(op["requires_approval"], false);
        assert_eq!(op["evidence"], json!([]));
        assert_eq!(op["effect"], "read_only");
    }

    for user in [&accountant, &admin, &owner] {
        let res = app.get(path).acting_as(user).await;
        res.assert_status(200);
        let ops = res.json()["operations"].as_array().expect("operations array").clone();
        assert_eq!(ops.len(), 8);
        let ids: Vec<&str> = ops.iter().filter_map(|o| o["id"].as_str()).collect();
        assert!(ids.contains(&"ledger.account_activity"));
        assert!(ids.contains(&"migration.blockers"));
    }

    let uid = accountant.id as i64;
    db::query!("UPDATE workspace_members SET role = 'bookkeeper' WHERE workspace_id = {ws} AND user_id = {uid}")
        .update()
        .await?;
    let downgraded = app.get(path).acting_as(&accountant).await;
    downgraded.assert_status(200);
    assert_eq!(downgraded.json(), bk_body);

    Ok(())
}
