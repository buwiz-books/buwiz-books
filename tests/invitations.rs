use app::http::handlers::auth::sha256_hex;
use app::mail::WorkspaceInvitationMailable;
use app::models::User;
use laravel::db;
use laravel::http::client;
use laravel::mail::{self, MailFake};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

use external_database::raw_postgres::{PgConnection, query_scalar};

#[path = "../database/migrations/2027_02_01_000001_add_created_by_to_webhook_endpoints.rs"]
mod add_created_by_to_webhook_endpoints;
#[path = "../database/migrations/2027_01_31_000001_allow_one_open_invitation_per_address.rs"]
mod allow_one_open_invitation;
#[path = "support/external_database.rs"]
mod external_database;

async fn create_team(app: &Application) -> laravel::Result<User> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Team Co", "slug": "team-co" }))
        .await
        .assert_status(201);
    Ok(owner)
}

async fn invite(app: &Application, sender: &User, email: &str, role: &str) -> TestResponse {
    app.post("/w/team-co/invitations")
        .acting_as(sender)
        .json(json!({ "email": email, "role": role }))
        .await
}

fn last_token(mail: &MailFake) -> String {
    let sent = mail.sent::<WorkspaceInvitationMailable>();
    sent.last().expect("an invitation").mailable().token.clone()
}

async fn accept(app: &Application, person: &User, token: &str) -> TestResponse {
    app.post(format!("/invitations/{token}/accept")).acting_as(person).await
}

async fn join(app: &Application, mail: &MailFake, sender: &User, role: &str) -> laravel::Result<User> {
    let person = User::factory().create().await?;
    invite(app, sender, &person.email, role).await.assert_status(201);
    accept(app, &person, &last_token(mail)).await.assert_ok();
    Ok(person)
}

/// The address of a member, for changing their role or removing them.
async fn member_path(app: &Application, owner: &User, person: &User) -> String {
    let members = app.get("/w/team-co/members").acting_as(owner).await.json();
    let member = members["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["email"] == person.email)
        .expect("the member")["id"]
        .clone();
    format!("/w/team-co/members/{}", member.as_str().expect("an ID"))
}

async fn remove(app: &Application, owner: &User, person: &User) {
    app.delete(member_path(app, owner, person).await)
        .acting_as(owner)
        .await
        .assert_ok();
}

async fn change_role(app: &Application, owner: &User, person: &User, role: &str) {
    app.patch(member_path(app, owner, person).await)
        .acting_as(owner)
        .json(json!({ "role": role }))
        .await
        .assert_ok();
}

#[laravel::test]
async fn a_new_invitation_replaces_the_last_one(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let owner = create_team(&app).await?;
    let person = User::factory().create().await?;
    invite(&app, &owner, &person.email, "viewer").await.assert_status(201);
    let first = last_token(&mail);
    invite(&app, &owner, &person.email.to_uppercase(), "accountant")
        .await
        .assert_status(201);

    accept(&app, &person, &first).await.assert_status(404);
    let page = format!("/invitations/{first}");
    app.post(format!("{page}/accept"))
        .acting_as(&person)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .from(&page)
        .await
        .assert_redirect_to(&page);
    let joined = accept(&app, &person, &last_token(&mail)).await;
    joined.assert_ok();
    assert_eq!(joined.json()["role"], "accountant");

    let settings = app.get("/w/team-co/settings").acting_as(&owner).await.json();
    let invitations = settings["invitations"].as_array().expect("invitations");
    assert_eq!(invitations.len(), 1, "{invitations:?}");
    assert_eq!(invitations[0]["invited_by"], owner.id.to_string());
    Ok(())
}

#[laravel::test]
async fn a_sender_can_invite_twenty_people_an_hour(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    let owner = create_team(&app).await?;
    for number in 1..=20 {
        invite(&app, &owner, &format!("person-{number}@books.test"), "viewer")
            .await
            .assert_status(201);
    }

    invite(&app, &owner, "one-more@books.test", "viewer")
        .await
        .assert_status(429);
    let team_page = "/w/team-co/settings?tab=members";
    let from_the_page = app
        .post("/w/team-co/invitations")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .from(team_page)
        .json(json!({ "email": "one-more@books.test", "role": "viewer" }))
        .header("Accept", "text/html, application/xhtml+xml")
        .await;
    from_the_page
        .assert_redirect_to(team_page)
        .assert_invalid_messages(&[("form", "Too many requests. Try again in 3 minutes.")]);
    mail.assert_sent_times::<WorkspaceInvitationMailable>(20);
    app.assert_database_count("workspace_invitations", 20).await;

    app.travel(3.minutes());
    invite(&app, &owner, "one-more@books.test", "viewer")
        .await
        .assert_status(201);
    Ok(())
}

#[laravel::test]
async fn an_address_gets_ten_invitations_an_hour_from_all_workspaces_together(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    let owner = create_team(&app).await?;
    let other_owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&other_owner)
        .json(json!({ "name": "Other Co", "slug": "other-co" }))
        .await
        .assert_status(201);
    let senders = [(&owner, "team-co"), (&other_owner, "other-co")];
    for number in 0..11 {
        let (sender, workspace) = senders[number % 2];
        let answer = app
            .post(format!("/w/{workspace}/invitations"))
            .acting_as(sender)
            .json(json!({ "email": "Wanted@books.test", "role": "viewer" }))
            .await;
        answer.assert_status(if number < 10 { 201 } else { 429 });
    }

    mail.assert_sent_times::<WorkspaceInvitationMailable>(10);
    invite(&app, &owner, "someone-else@books.test", "viewer")
        .await
        .assert_status(201);

    let team_page = "/w/team-co/settings?tab=members";
    let from_the_page = app
        .post("/w/team-co/invitations")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .from(team_page)
        .json(json!({ "email": "wanted@books.test", "role": "viewer" }))
        .header("Accept", "text/html, application/xhtml+xml")
        .await;
    from_the_page.assert_redirect_to(team_page).assert_invalid_messages(&[(
        "form",
        "This address has received too many invitations today. Try again in 6 minutes.",
    )]);
    let refused = invite(&app, &owner, "wanted@books.test", "viewer").await;
    refused.assert_status(429).assert_header("Retry-After", "360");
    Ok(())
}

#[laravel::test]
async fn an_address_has_one_count_of_invitations_in_every_browser(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    app.freeze_time();
    let owner = create_team(&app).await?;
    let person = User::factory().create().await?;
    for _ in 1..=10 {
        invite(&app, &owner, &person.email, "viewer").await.assert_status(201);
    }

    let browser = app.get("/auth/me").acting_as(&person).await;
    browser.assert_cookie_present("known_browser");
    app.post("/w/team-co/invitations")
        .with_cookies_from(&browser)
        .acting_as(&owner)
        .json(json!({ "email": person.email, "role": "viewer" }))
        .await
        .assert_status(429);
    Ok(())
}

#[laravel::test]
async fn an_address_gets_thirty_invitations_a_day(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    app.freeze_time();
    let owner = create_team(&app).await?;
    let mut statuses = Vec::new();
    for _ in 1..=5 {
        for _ in 1..=10 {
            let answer = invite(&app, &owner, "wanted@books.test", "viewer").await;
            statuses.push(answer.status().as_u16());
        }
        app.travel(1.hours());
    }

    let sent = statuses.iter().take_while(|status| **status == 201).count();
    assert!((30..40).contains(&sent), "{sent} of 50 were sent");
    Ok(())
}

#[laravel::test]
async fn a_sender_can_invite_a_hundred_people_a_day_from_all_workspaces_together(
    app: Application,
) -> laravel::Result<()> {
    let _mail = mail::fake();
    app.freeze_time();
    let owner = create_team(&app).await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Other Co", "slug": "other-co" }))
        .await
        .assert_status(201);
    let mut statuses = Vec::new();
    for hour in 1..=7 {
        for number in 1..=20 {
            let workspace = ["team-co", "other-co"][number % 2];
            let answer = app
                .post(format!("/w/{workspace}/invitations"))
                .acting_as(&owner)
                .json(json!({ "email": format!("person-{hour}-{number}@books.test"), "role": "viewer" }))
                .await;
            statuses.push(answer.status().as_u16());
        }
        app.travel(1.hours());
    }

    let sent = statuses.iter().take_while(|status| **status == 201).count();
    assert!((100..130).contains(&sent), "{sent} of 140 were sent");
    Ok(())
}

#[laravel::test]
async fn a_refused_address_uses_none_of_the_workspace_limit(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    app.freeze_time();
    let owner = create_team(&app).await?;
    let mut senders = vec![owner];
    for _ in 1..=11 {
        let admin = User::factory().create().await?;
        let (admin_id, member_id) = (admin.id as i64, laravel::str::uuid());
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             SELECT {member_id}, id, {admin_id}, 'admin' FROM workspaces WHERE slug = 'team-co'"
        )
        .insert()
        .await?;
        senders.push(admin);
    }
    for _ in 1..=10 {
        invite(&app, &senders[0], "wanted@books.test", "viewer")
            .await
            .assert_status(201);
    }
    for sender in &senders[1..=5] {
        for _ in 1..=20 {
            invite(&app, sender, "wanted@books.test", "viewer")
                .await
                .assert_status(429);
        }
    }

    for sender in &senders[6..] {
        for number in 1..=15 {
            invite(
                &app,
                sender,
                &format!("person-{}-{number}@books.test", sender.id),
                "viewer",
            )
            .await
            .assert_status(201);
        }
    }
    invite(&app, &senders[11], "one-more@books.test", "viewer")
        .await
        .assert_status(429);
    Ok(())
}

#[laravel::test]
async fn everyone_in_a_workspace_shares_a_limit_of_invitations_a_day(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    app.freeze_time();
    let owner = create_team(&app).await?;
    let admin = join(&app, &mail, &owner, "admin").await?;
    let mut statuses = Vec::new();
    for hour in 1..=3 {
        app.travel(1.hours());
        for sender in [&owner, &admin] {
            for number in 1..=20 {
                let email = format!("person-{hour}-{}-{number}@books.test", sender.id);
                statuses.push(invite(&app, sender, &email, "viewer").await.status().as_u16());
            }
        }
    }

    let sent = statuses.iter().take_while(|status| **status == 201).count();
    assert!((100..120).contains(&sent), "{sent} of 120 were sent");
    assert!(statuses[sent..].iter().all(|status| *status == 429));
    Ok(())
}

#[laravel::test]
async fn a_removed_member_leaves_no_invitations_behind(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let owner = create_team(&app).await?;
    let admin = join(&app, &mail, &owner, "admin").await?;
    let friend = User::factory().create().await?;
    for sender in [&owner, &admin] {
        invite(&app, sender, &friend.email, "viewer").await.assert_status(201);
    }
    let from_admin = last_token(&mail);
    let colleague = User::factory().create().await?;
    invite(&app, &owner, &colleague.email, "viewer")
        .await
        .assert_status(201);
    let from_owner = last_token(&mail);

    // Someone can join while the next email to them is being sent, which leaves an open invitation for a member.
    let (to_admin, email, owner_id) = (sha256_hex("to-admin"), &admin.email, owner.id as i64);
    db::query!(
        "INSERT INTO workspace_invitations (id, workspace_id, email, role, token_hash, invited_by, expires_at)
         SELECT gen_random_uuid(), id, {email}, 'admin', {to_admin}, {owner_id}, now() + INTERVAL '1 day'
         FROM workspaces WHERE slug = 'team-co'"
    )
    .insert()
    .await?;

    remove(&app, &owner, &admin).await;
    accept(&app, &friend, &from_admin).await.assert_status(410);
    accept(&app, &admin, "to-admin").await.assert_status(410);
    accept(&app, &colleague, &from_owner).await.assert_ok();

    invite(&app, &owner, &admin.email, "viewer").await.assert_status(201);
    accept(&app, &admin, &last_token(&mail)).await.assert_ok();
    Ok(())
}

/// Makes an API token and a webhook, and returns the token.
async fn connect_apps(app: &Application, person: &User) -> String {
    app.post("/w/team-co/webhooks")
        .acting_as(person)
        .json(json!({ "url": format!("https://example.com/{}", person.id), "events": ["member.updated"] }))
        .await
        .assert_status(201);
    let created = app
        .post("/w/team-co/api-tokens")
        .acting_as(person)
        .json(json!({ "name": person.name }))
        .await;
    created.assert_status(201);
    assert_eq!(created.json()["token"]["created_by_name"], person.name);
    created.json()["plaintext_token"].as_str().expect("a token").to_string()
}

async fn read_tax_figures(app: &Application, token: &str) -> TestResponse {
    app.get("/api/v1/workspaces/team-co/tax-summary?from=2026-01-01&to=2026-03-31")
        .token(token)
        .await
}

#[laravel::test]
async fn a_removed_member_leaves_no_working_token_or_webhook_behind(app: Application) -> laravel::Result<()> {
    let (mail, _deliveries) = (mail::fake(), queue::fake());
    let owner = create_team(&app).await?;
    let admin = join(&app, &mail, &owner, "admin").await?;
    let owner_token = connect_apps(&app, &owner).await;
    let admin_token = connect_apps(&app, &admin).await;
    // An empty workspace has no figures to export, which is a different answer from a refused token.
    read_tax_figures(&app, &admin_token).await.assert_status(422);

    remove(&app, &owner, &admin).await;
    read_tax_figures(&app, &admin_token).await.assert_status(401);
    read_tax_figures(&app, &owner_token).await.assert_status(422);

    let settings = app.get("/w/team-co/settings").acting_as(&owner).await.json();
    let webhooks = settings["webhooks"].as_array().expect("webhooks");
    let state = |person: &User| {
        let creator = person.id.to_string();
        let webhook = webhooks
            .iter()
            .find(|webhook| webhook["created_by"] == creator)
            .expect("their webhook");
        assert_eq!(webhook["created_by_name"], person.name);
        (webhook["id"].as_str().expect("an ID"), webhook["is_active"].clone())
    };
    assert_eq!(state(&owner).1, true);
    let (paused, is_active) = state(&admin);
    assert_eq!(is_active, false);

    let logged: Vec<String> = db::query!(
        "SELECT action FROM activity_logs WHERE action IN ('api_token.revoked', 'webhook_endpoint.paused') ORDER BY action"
    )
    .select_as()
    .await?;
    assert_eq!(logged, ["api_token.revoked", "webhook_endpoint.paused"]);

    let resumed = app
        .patch(format!("/w/team-co/webhooks/{paused}"))
        .acting_as(&owner)
        .json(json!({ "is_active": true }))
        .await;
    resumed.assert_ok();
    assert_eq!(resumed.json()["endpoint"]["is_active"], true);
    Ok(())
}

#[laravel::test]
async fn webhooks_hear_who_joins(app: Application) -> laravel::Result<()> {
    let (mail, _deliveries) = (mail::fake(), queue::fake());
    let owner = create_team(&app).await?;
    connect_apps(&app, &owner).await;
    let person = join(&app, &mail, &owner, "accountant").await?;
    let used = last_token(&mail);
    accept(&app, &person, &used).await.assert_status(410);
    // Someone can join while the next email to them is being sent, which leaves an open invitation for a member.
    db::query!("UPDATE workspace_invitations SET accepted_at = NULL")
        .update()
        .await?;
    accept(&app, &person, &used).await.assert_status(409);

    let sent: Vec<String> = db::query!(
        "SELECT concat_ws(' ', event_name, payload->'data'->>'action', payload->'data'->>'member_user_id',
                          payload->'data'->>'role')
         FROM webhook_deliveries"
    )
    .select_as()
    .await?;
    assert_eq!(sent, [format!("member.updated joined {} accountant", person.id)]);
    Ok(())
}

#[laravel::test]
async fn a_member_who_may_not_invite_any_more_leaves_nothing_working(app: Application) -> laravel::Result<()> {
    let (mail, _deliveries) = (mail::fake(), queue::fake());
    let owner = create_team(&app).await?;
    let partner = join(&app, &mail, &owner, "owner").await?;
    let token = connect_apps(&app, &partner).await;
    let mut invited = Vec::new();
    for role in ["owner", "viewer"] {
        let person = User::factory().create().await?;
        invite(&app, &partner, &person.email, role).await.assert_status(201);
        invited.push((person, last_token(&mail)));
    }
    let colleague = User::factory().create().await?;
    invite(&app, &owner, &colleague.email, "viewer")
        .await
        .assert_status(201);
    let from_owner = last_token(&mail);

    change_role(&app, &owner, &partner, "viewer").await;
    for (person, token) in &invited {
        accept(&app, person, token).await.assert_status(410);
    }
    app.assert_database_count("workspace_members", 2).await;
    accept(&app, &colleague, &from_owner).await.assert_ok();
    read_tax_figures(&app, &token).await.assert_status(401);
    assert_eq!(still_working().await?, 0);

    let mut logged: Vec<String> = db::query!(
        "SELECT action FROM activity_logs
         WHERE action IN ('invitation.revoked', 'api_token.revoked', 'webhook_endpoint.paused')"
    )
    .select_as()
    .await?;
    logged.sort();
    assert_eq!(
        logged,
        [
            "api_token.revoked",
            "invitation.revoked",
            "invitation.revoked",
            "webhook_endpoint.paused"
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_new_role_runs_the_same_clean_up(app: Application) -> laravel::Result<()> {
    let (mail, _deliveries) = (mail::fake(), queue::fake());
    let owner = create_team(&app).await?;
    connect_apps(&app, &owner).await;
    for role in ["accountant", "bookkeeper", "viewer"] {
        let admin = join(&app, &mail, &owner, "admin").await?;
        let token = connect_apps(&app, &admin).await;
        assert_eq!(still_working().await?, 4);

        change_role(&app, &owner, &admin, role).await;
        read_tax_figures(&app, &token).await.assert_status(401);
        let id = admin.id as i64;
        let living_keys: Option<i64> =
            db::query!("SELECT count(*) FROM workspace_api_tokens WHERE created_by = {id} AND revoked_at IS NULL")
                .scalar()
                .await?;
        let active_addresses: Option<i64> =
            db::query!("SELECT count(*) FROM webhook_endpoints WHERE created_by = {id} AND is_active")
                .scalar()
                .await?;
        assert_eq!((living_keys, active_addresses), (Some(0), Some(0)), "{role}");
        assert_eq!(still_working().await?, 2, "the token and the webhook of the owner");
    }
    Ok(())
}

#[laravel::test]
async fn an_owner_who_becomes_an_admin_keeps_what_an_admin_may_have(app: Application) -> laravel::Result<()> {
    let (mail, _deliveries) = (mail::fake(), queue::fake());
    let owner = create_team(&app).await?;
    let partner = join(&app, &mail, &owner, "owner").await?;
    connect_apps(&app, &partner).await;
    let mut invited = Vec::new();
    for role in ["owner", "viewer"] {
        let person = User::factory().create().await?;
        invite(&app, &partner, &person.email, role).await.assert_status(201);
        invited.push((person, last_token(&mail)));
    }

    change_role(&app, &owner, &partner, "admin").await;
    let [(new_owner, as_owner), (viewer, as_viewer)] = &invited[..] else {
        panic!("two people are invited");
    };
    accept(&app, new_owner, as_owner).await.assert_status(410);
    accept(&app, viewer, as_viewer).await.assert_ok();
    assert_eq!(still_working().await?, 2, "the token and the webhook");
    Ok(())
}

/// Commits what `holder` has open as soon as a request waits for it.
async fn commit_once_waited_for(holder: &mut PgConnection) -> laravel::Result<()> {
    for _ in 0..500 {
        // A transaction keeps seeing the connections of its first look, unless it clears them.
        holder.batch("SELECT pg_stat_clear_snapshot()").await?;
        let is_waited_for: bool = query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                            WHERE datname = current_database() AND wait_event_type = 'Lock')",
        )
        .fetch_one(holder)
        .await?;
        if is_waited_for {
            return Ok(holder.batch("COMMIT").await?);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Err(laravel::Error::msg("no request waits for the open transaction"))
}

/// Counts what still works after requests of a removed admin waited for the removal, and after a removal waited for
/// the admin's new token.
async fn left_after_removals_and_requests_at_once(app: &Application, url: &str) -> laravel::Result<[i64; 2]> {
    let mail = mail::fake();
    let owner = create_team(app).await?;
    let mut holder = PgConnection::connect(url).await?;

    let created = app
        .post("/w/team-co/webhooks")
        .acting_as(&owner)
        .json(json!({ "url": "https://example.com/paused", "events": ["member.updated"] }))
        .await;
    let paused = created.json()["endpoint"]["id"].as_str().expect("an ID").to_string();
    db::query!("UPDATE webhook_endpoints SET is_active = FALSE")
        .update()
        .await?;
    let requests = [
        (
            app.post("/w/team-co/webhooks"),
            json!({ "url": "https://example.com/late", "events": ["member.updated"] }),
        ),
        (app.post("/w/team-co/api-tokens"), json!({ "name": "Late" })),
        (
            app.patch(format!("/w/team-co/webhooks/{paused}")),
            json!({ "is_active": true }),
        ),
    ];
    for (request, body) in requests {
        let admin = join(app, &mail, &owner, "admin").await?;
        let removal = format!("BEGIN; DELETE FROM workspace_members WHERE user_id = {}", admin.id);
        holder.batch(&removal).await?;
        let (refused, removed) = tokio::join!(
            request.acting_as(&admin).json(body),
            commit_once_waited_for(&mut holder)
        );
        removed?;
        refused.assert_status(422);
    }
    let after_waiting_requests = still_working().await?;

    let admin = join(app, &mail, &owner, "admin").await?;
    let new_token = format!(
        "BEGIN;
         SELECT id FROM workspace_members WHERE user_id = {id} FOR SHARE;
         INSERT INTO workspace_api_tokens (id, workspace_id, name, token_hash, token_last4, created_by)
         SELECT gen_random_uuid(), id, 'New', 'hash', 'last', {id} FROM workspaces",
        id = admin.id
    );
    holder.batch(&new_token).await?;
    let ((), created) = tokio::join!(remove(app, &owner, &admin), commit_once_waited_for(&mut holder));
    created?;
    Ok([after_waiting_requests, still_working().await?])
}

async fn still_working() -> laravel::Result<i64> {
    let count = db::query!(
        "SELECT (SELECT count(*) FROM webhook_endpoints WHERE is_active)
              + (SELECT count(*) FROM workspace_api_tokens WHERE revoked_at IS NULL)"
    )
    .scalar()
    .await?;
    Ok(count.expect("a count"))
}

#[laravel::test]
async fn requests_at_the_moment_of_the_removal_leave_nothing_working(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("removals").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let left = external_app
        .scope(async move || left_after_removals_and_requests_at_once(&app, &url).await)
        .await;
    external_database::drop_database(database).await?;

    assert_eq!(left?, [0, 0]);
    Ok(())
}

#[laravel::test]
async fn only_an_owner_replaces_an_open_invitation_as_an_owner(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let owner = create_team(&app).await?;
    let admin = join(&app, &mail, &owner, "admin").await?;
    let partner = User::factory().create().await?;
    invite(&app, &owner, &partner.email, "owner").await.assert_status(201);

    invite(&app, &admin, &partner.email, "viewer").await.assert_status(409);
    mail.assert_sent_times::<WorkspaceInvitationMailable>(2);
    invite(&app, &owner, &partner.email, "owner").await.assert_status(201);

    db::query!("UPDATE workspace_invitations SET expires_at = now() WHERE role = 'owner'")
        .update()
        .await?;
    invite(&app, &admin, &partner.email, "viewer").await.assert_status(201);
    accept(&app, &partner, &last_token(&mail)).await.assert_ok();
    Ok(())
}

fn app_with_resend() -> Application {
    app::testing::configure()
        .with_envs([("MAIL_MAILER", "resend"), ("RESEND_API_KEY", "re_test")])
        .create()
}

#[laravel::test(app = app_with_resend)]
async fn a_failed_email_keeps_the_last_invitation(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let owner = create_team(&app).await?;
    let person = User::factory().create().await?;
    invite(&app, &owner, &person.email, "viewer").await.assert_status(201);
    let token = last_token(&mail);
    drop(mail);

    let _outage = client::fake().with("api.resend.com/*", 503);
    invite(&app, &owner, &person.email, "accountant")
        .await
        .assert_status(500);
    let joined = accept(&app, &person, &token).await;
    joined.assert_ok();
    assert_eq!(joined.json()["role"], "viewer");
    Ok(())
}

#[laravel::test]
async fn the_migration_keeps_only_the_invitations_that_should_still_work(app: Application) -> laravel::Result<()> {
    let owner = create_team(&app).await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Other Co", "slug": "other-co" }))
        .await
        .assert_status(201);
    let removed = User::factory().create().await?;
    let (owner_id, removed_id) = (owner.id as i64, removed.id as i64);
    let open: Option<String> = db::transaction(async |tx| {
        db::query!(tx, "DROP INDEX idx_workspace_invitations_one_open")
            .statement()
            .await?;
        db::query!(
            tx,
            "INSERT INTO workspace_invitations
                 (id, workspace_id, email, role, token_hash, invited_by, expires_at, created_at, accepted_at, revoked_at)
             SELECT gen_random_uuid(), w.id, old.email, 'viewer', old.what, old.sender,
                    now() + make_interval(days => 7 - old.sent), now() - make_interval(days => old.sent),
                    now() - make_interval(days => old.accepted), now() - make_interval(days => old.revoked)
             FROM (VALUES
                 ('only one', 'team-co', 'one@books.test', {owner_id}, 3, NULL::int, NULL::int),
                 ('same address elsewhere', 'other-co', 'one@books.test', {owner_id}, 2, NULL, NULL),
                 ('first of two', 'team-co', 'two@books.test', {owner_id}, 3, NULL, NULL),
                 ('second of two', 'team-co', 'Two@books.test', {owner_id}, 2, NULL, NULL),
                 ('newest is revoked', 'team-co', 'undone@books.test', {owner_id}, 3, NULL, NULL),
                 ('revoked', 'team-co', 'undone@books.test', {owner_id}, 2, NULL, 1),
                 ('expired, first of two', 'team-co', 'late@books.test', {owner_id}, 20, NULL, NULL),
                 ('expired, second of two', 'team-co', 'late@books.test', {owner_id}, 10, NULL, NULL),
                 ('before joining', 'team-co', 'joined@books.test', {owner_id}, 5, NULL, NULL),
                 ('used to join', 'team-co', 'joined@books.test', {owner_id}, 5, 4, NULL),
                 ('after leaving', 'team-co', 'back@books.test', {owner_id}, 1, NULL, NULL),
                 ('used before leaving', 'team-co', 'back@books.test', {owner_id}, 5, 4, NULL),
                 ('from a removed member', 'team-co', 'friend@books.test', {removed_id}, 3, NULL, NULL)
             ) AS old (what, workspace, email, sender, sent, accepted, revoked)
             JOIN workspaces w ON w.slug = old.workspace"
        )
        .insert()
        .await?;
        allow_one_open_invitation::migrate(tx).await?;
        db::query!(
            tx,
            "SELECT string_agg(token_hash, '; ' ORDER BY token_hash)
             FROM workspace_invitations
             WHERE accepted_at IS NULL AND revoked_at IS NULL"
        )
        .scalar()
        .await
    })
    .await?;

    assert_eq!(
        open.as_deref(),
        Some(
            "after leaving; expired, second of two; newest is revoked; only one; same address elsewhere; second of two"
        )
    );
    Ok(())
}

#[laravel::test]
async fn the_migration_revokes_only_the_tokens_of_people_who_left(app: Application) -> laravel::Result<()> {
    let owner = create_team(&app).await?;
    let removed = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&removed)
        .json(json!({ "name": "Other Co", "slug": "other-co" }))
        .await
        .assert_status(201);
    let (owner_id, removed_id) = (owner.id as i64, removed.id as i64);
    let working: Option<String> = db::transaction(async |tx| {
        db::query!(tx, "ALTER TABLE webhook_endpoints DROP COLUMN created_by")
            .statement()
            .await?;
        db::query!(
            tx,
            "INSERT INTO workspace_api_tokens (id, workspace_id, name, token_hash, token_last4, created_by, revoked_at)
             SELECT gen_random_uuid(), w.id, old.name, old.name, 'last', old.creator, now() - make_interval(days => old.revoked)
             FROM (VALUES
                 ('of a member', 'team-co', {owner_id}, NULL::int),
                 ('of a member, revoked', 'team-co', {owner_id}, 1),
                 ('of someone who left', 'team-co', {removed_id}, NULL),
                 ('of the same person elsewhere', 'other-co', {removed_id}, NULL),
                 ('of nobody known', 'team-co', NULL, NULL)
             ) AS old (name, workspace, creator, revoked)
             JOIN workspaces w ON w.slug = old.workspace"
        )
        .insert()
        .await?;
        add_created_by_to_webhook_endpoints::migrate(tx).await?;
        db::query!(
            tx,
            "SELECT string_agg(name, '; ' ORDER BY name) FROM workspace_api_tokens WHERE revoked_at IS NULL"
        )
        .scalar()
        .await
    })
    .await?;

    assert_eq!(
        working.as_deref(),
        Some("of a member; of nobody known; of the same person elsewhere")
    );
    Ok(())
}
