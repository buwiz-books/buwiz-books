use laravel::testing::prelude::*;

use app::models::{User, Workspace, WorkspaceMember, WorkspacePolicy, WorkspaceRole};
use laravel::auth::Authorizable;
use laravel::db;
use laravel::hash;
use laravel::str::{self, Uuid};

#[path = "support/external_database.rs"]
mod external_database;
use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;

async fn create_user(name: &str, email: &str) -> laravel::Result<User> {
    let pw = hash::make("password123").await?;
    db::query!(
        "INSERT INTO users (name, email, email_verified_at, password, created_at, updated_at)
         VALUES ({name}, {email}, now(), {pw}, now(), now())
         RETURNING id, name, email, email_verified_at, password, remember_token, two_factor, locale, last_workspace_id, created_at, updated_at"
    )
    .insert_returning_as::<User>()
    .await?
    .ok_or_else(|| laravel::Error::msg("failed to insert user"))
}

async fn create_workspace_with_owner(slug: &str, owner: &User) -> laravel::Result<(Workspace, Uuid)> {
    let ws_id = str::uuid();
    let owner_id = owner.id as i64;
    let ws: Workspace = db::query!(
        "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
         VALUES ({ws_id}, 'RBAC Test Co', {slug}, 'PHP', 'Asia/Manila', {owner_id})
         RETURNING id, name, slug, functional_currency, country_code, timezone, fiscal_year_start_month,
                   coa_preset, tax_id, is_practice, books_closed_through, created_by, created_at, updated_at"
    )
    .insert_returning_as()
    .await?
    .ok_or_else(|| laravel::Error::msg("failed to insert workspace"))?;

    let member_id = str::uuid();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {ws_id}, {owner_id}, 'owner')"
    )
    .insert()
    .await?;

    Ok((ws, member_id))
}

#[laravel::test]
async fn five_role_rbac_policy_matrix_enforces_all_permissions(_app: Application) -> laravel::Result<()> {
    let owner = create_user("Owner", "owner@rbac.test").await?;
    let admin = create_user("Admin", "admin@rbac.test").await?;
    let accountant = create_user("Accountant", "accountant@rbac.test").await?;
    let bookkeeper = create_user("Bookkeeper", "bookkeeper@rbac.test").await?;
    let viewer = create_user("Viewer", "viewer@rbac.test").await?;
    let outsider = create_user("Outsider", "outsider@rbac.test").await?;

    let (ws, _) = create_workspace_with_owner("rbac-matrix", &owner).await?;
    let ws_id = ws.id;

    for (u, role) in [
        (&admin, WorkspaceRole::Admin),
        (&accountant, WorkspaceRole::Accountant),
        (&bookkeeper, WorkspaceRole::Bookkeeper),
        (&viewer, WorkspaceRole::Viewer),
    ] {
        let mid = str::uuid();
        let uid = u.id as i64;
        let role_str = role.as_str();
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({mid}, {ws_id}, {uid}, {role_str})"
        )
        .insert()
        .await?;
    }

    // Outsider cannot even view
    assert!(!outsider.can(WorkspacePolicy::view, &ws).await?);

    // Owner has full permissions
    assert!(owner.can(WorkspacePolicy::delete_workspace, &ws).await?);
    assert!(owner.can(WorkspacePolicy::manage_owners, &ws).await?);
    assert!(owner.can(WorkspacePolicy::manage_members, &ws).await?);
    assert!(owner.can(WorkspacePolicy::close_periods, &ws).await?);
    assert!(owner.can(WorkspacePolicy::draft_journals, &ws).await?);
    assert!(owner.can(WorkspacePolicy::post_journals, &ws).await?);

    // Admin can manage members/settings/webhooks/COA/periods and draft/post journals,
    // but NOT delete workspace or manage owners
    assert!(!admin.can(WorkspacePolicy::delete_workspace, &ws).await?);
    assert!(!admin.can(WorkspacePolicy::manage_owners, &ws).await?);
    assert!(admin.can(WorkspacePolicy::manage_members, &ws).await?);
    assert!(admin.can(WorkspacePolicy::manage_webhooks, &ws).await?);
    assert!(admin.can(WorkspacePolicy::close_periods, &ws).await?);
    assert!(admin.can(WorkspacePolicy::draft_journals, &ws).await?);
    assert!(admin.can(WorkspacePolicy::post_journals, &ws).await?);

    // Accountant can manage COA, close periods, void/reverse, draft, post, reconcile,
    // but NOT manage members/settings
    assert!(!accountant.can(WorkspacePolicy::manage_members, &ws).await?);
    assert!(!accountant.can(WorkspacePolicy::manage_settings, &ws).await?);
    assert!(accountant.can(WorkspacePolicy::manage_coa, &ws).await?);
    assert!(accountant.can(WorkspacePolicy::close_periods, &ws).await?);
    assert!(accountant.can(WorkspacePolicy::void_or_reverse_journals, &ws).await?);
    assert!(accountant.can(WorkspacePolicy::draft_journals, &ws).await?);
    assert!(accountant.can(WorkspacePolicy::post_journals, &ws).await?);

    // Bookkeeper can draft journals & reconcile, but NOT post journals, manage COA, close periods, or void/reverse
    assert!(!bookkeeper.can(WorkspacePolicy::manage_coa, &ws).await?);
    assert!(!bookkeeper.can(WorkspacePolicy::close_periods, &ws).await?);
    assert!(!bookkeeper.can(WorkspacePolicy::void_or_reverse_journals, &ws).await?);
    assert!(!bookkeeper.can(WorkspacePolicy::post_journals, &ws).await?);
    assert!(bookkeeper.can(WorkspacePolicy::draft_journals, &ws).await?);
    assert!(bookkeeper.can(WorkspacePolicy::reconcile, &ws).await?);

    // Viewer can only view
    assert!(viewer.can(WorkspacePolicy::view, &ws).await?);
    assert!(!viewer.can(WorkspacePolicy::draft_journals, &ws).await?);
    assert!(!viewer.can(WorkspacePolicy::post_journals, &ws).await?);
    assert!(!viewer.can(WorkspacePolicy::reconcile, &ws).await?);

    Ok(())
}

#[laravel::test]
async fn role_changes_and_removals_are_logged(app: Application) -> laravel::Result<()> {
    let owner = create_user("Owner", "owner@rbac.test").await?;
    let colleague = create_user("Colleague", "colleague@rbac.test").await?;
    let (ws, _) = create_workspace_with_owner("logged-members", &owner).await?;
    let (member_id, ws_id, user_id) = (str::uuid(), ws.id, colleague.id as i64);
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {ws_id}, {user_id}, 'admin')"
    )
    .insert()
    .await?;

    let member = format!("/w/logged-members/members/{member_id}");
    for role in ["viewer", "viewer"] {
        app.patch(&member)
            .acting_as(&owner)
            .json(json!({ "role": role }))
            .await
            .assert_ok();
    }
    app.delete(&member).acting_as(&owner).await.assert_ok();

    app.assert_database_count("activity_logs", 2).await;
    for (action, metadata) in [
        (
            "member.role_changed",
            json!({ "user_id": user_id, "from": "admin", "to": "viewer" }),
        ),
        ("member.removed", json!({ "user_id": user_id, "role": "viewer" })),
    ] {
        app.assert_database_has(
            "activity_logs",
            json!({
                "workspace_id": ws_id,
                "actor_user_id": owner.id,
                "action": action,
                "entity_type": "workspace_member",
                "entity_id": member_id,
                "metadata": metadata,
            }),
        )
        .await;
    }
    Ok(())
}

#[laravel::test]
async fn an_unknown_role_is_refused_with_the_reason(app: Application) -> laravel::Result<()> {
    let owner = create_user("Owner", "owner@rbac.test").await?;
    let (_, member_id) = create_workspace_with_owner("unknown-role", &owner).await?;
    for request in [
        app.patch(format!("/w/unknown-role/members/{member_id}"))
            .json(json!({ "role": "boss" })),
        app.post("/w/unknown-role/invitations")
            .json(json!({ "email": "boss@rbac.test", "role": "boss" })),
    ] {
        let refused = request.acting_as(&owner).await;
        refused.assert_status(422);
        assert_eq!(refused.json()["message"], "Invalid workspace role");
    }
    Ok(())
}

#[laravel::test]
async fn last_owner_protection_blocks_demotion_and_removal_at_app_and_db_layers(
    app: Application,
) -> laravel::Result<()> {
    let owner1 = create_user("Sole Owner", "sole-owner@rbac.test").await?;
    let owner2 = create_user("Second Owner", "second-owner@rbac.test").await?;
    let (ws, owner1_member_id) = create_workspace_with_owner("last-owner-guard", &owner1).await?;

    // Application guard rejects sole owner demotion/removal
    assert!(
        WorkspaceMember::ensure_not_last_owner(ws.id, owner1_member_id)
            .await
            .is_err()
    );

    // The person who tries it gets the reason
    let member = format!("/w/last-owner-guard/members/{owner1_member_id}");
    for request in [app.patch(&member).json(json!({ "role": "admin" })), app.delete(&member)] {
        let refused = request.acting_as(&owner1).await;
        refused.assert_status(422);
        assert_eq!(refused.json()["message"], "Workspace must retain at least one owner");
    }
    app.assert_database_has("workspace_members", json!({ "id": owner1_member_id, "role": "owner" }))
        .await;

    // Postgres trigger rejects direct SQL demotion of sole owner
    let demote_err = db::query!("UPDATE workspace_members SET role = 'admin' WHERE id = {owner1_member_id}")
        .update()
        .await;
    assert!(demote_err.is_err(), "DB trigger must block demoting the last owner");

    // Postgres trigger rejects direct SQL deletion of sole owner
    let delete_err = db::query!("DELETE FROM workspace_members WHERE id = {owner1_member_id}")
        .delete()
        .await;
    assert!(delete_err.is_err(), "DB trigger must block deleting the last owner");

    // Adding a second owner allows demoting the first owner
    let owner2_member_id = str::uuid();
    let ws_id = ws.id;
    let owner2_id = owner2.id as i64;
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({owner2_member_id}, {ws_id}, {owner2_id}, 'owner')"
    )
    .insert()
    .await?;

    WorkspaceMember::ensure_not_last_owner(ws.id, owner1_member_id).await?;
    db::query!("UPDATE workspace_members SET role = 'admin' WHERE id = {owner1_member_id}")
        .update()
        .await?;

    Ok(())
}

#[laravel::test]
async fn two_owners_who_leave_at_the_same_moment_keep_one_owner(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("last_owner").await?;
    let mut colleague = PgConnection::connect(&external_database::database_url(&database)?).await?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            for (slug, leave) in [("both-step-down", "demote"), ("both-go", "remove")] {
                let first = create_user("First", &format!("first@{slug}.test")).await?;
                let second = create_user("Second", &format!("second@{slug}.test")).await?;
                let (ws, first_member) = create_workspace_with_owner(slug, &first).await?;
                let (second_member, ws_id, second_id) = (str::uuid(), ws.id, second.id as i64);
                db::query!(
                    "INSERT INTO workspace_members (id, workspace_id, user_id, role)
                     VALUES ({second_member}, {ws_id}, {second_id}, 'owner')"
                )
                .insert()
                .await?;

                let step_down = format!("UPDATE workspace_members SET role = 'admin' WHERE id = '{second_member}'");
                colleague.batch(&format!("BEGIN; {step_down}")).await?;
                let member = format!("/w/{slug}/members/{first_member}");
                let request = if leave == "demote" {
                    app.patch(&member).json(json!({ "role": "admin" }))
                } else {
                    app.delete(&member)
                };
                let (refused, committed) =
                    tokio::join!(request.acting_as(&first), finish_once_waited_for(&mut colleague, 1, ""),);
                committed?;
                assert_eq!(refused.status(), 422, "{leave}: {}", refused.text());
                assert_eq!(refused.json()["message"], "Workspace must retain at least one owner");
            }
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}
