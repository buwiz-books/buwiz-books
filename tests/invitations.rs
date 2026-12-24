use app::http::handlers::auth::sha256_hex;
use app::mail::WorkspaceInvitationMailable;
use app::models::User;
use laravel::db;
use laravel::http::client;
use laravel::mail::{self, MailFake};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

#[path = "../database/migrations/2027_01_31_000001_allow_one_open_invitation_per_address.rs"]
mod allow_one_open_invitation;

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

async fn remove(app: &Application, owner: &User, person: &User) {
    let members = app.get("/w/team-co/members").acting_as(owner).await.json();
    let member = members["members"]
        .as_array()
        .expect("members")
        .iter()
        .find(|member| member["email"] == person.email)
        .expect("the member")["id"]
        .clone();
    app.delete(format!("/w/team-co/members/{}", member.as_str().expect("an ID")))
        .acting_as(owner)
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
