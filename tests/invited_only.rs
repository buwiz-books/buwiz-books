use app::mail::{EmailOtpMailable, EmailVerificationMailable, WorkspaceInvitationMailable};
use app::models::User;
use laravel::db;
use laravel::mail::{self, MailFake};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;

const FOUNDER: &str = "founder@books.test";
const JEN: &str = "jen@books.test";

fn invited_only() -> Application {
    app::testing::configure()
        .with_envs([
            ("BOOKS_SIGN_UP", "invited"),
            ("BOOKS_FOUNDERS", "somebody@books.test, Founder@Books.test"),
        ])
        .create()
}

async fn register(app: &Application, path: &str, email: &str) -> TestResponse {
    app.post(path)
        .json(json!({
            "name": "New Person",
            "email": email,
            "password": "password123",
            "password_confirmation": "password123",
        }))
        .await
}

async fn sign_in_by_code(app: &Application, mail: &MailFake, paths: [&str; 2], email: &str) -> TestResponse {
    app.post(paths[0]).json(json!({ "email": email })).await.assert_ok();
    let sent = mail.sent::<EmailOtpMailable>();
    let code = &sent.last().expect("an email with a code").mailable().code;
    app.post(paths[1]).json(json!({ "email": email, "code": code })).await
}

async fn create_workspace(app: &Application, person: &User, slug: &str) -> TestResponse {
    app.post("/workspaces")
        .acting_as(person)
        .json(json!({ "name": slug, "slug": slug }))
        .await
}

async fn invite(app: &Application, founder: &User, email: &str) {
    app.post("/w/carinderia/invitations")
        .acting_as(founder)
        .json(json!({ "email": email, "role": "owner" }))
        .await
        .assert_status(201);
}

async fn founder_with_workspace(app: &Application) -> laravel::Result<User> {
    let founder = User::factory().state(|user, _| user.email(FOUNDER)).create().await?;
    create_workspace(app, &founder, "carinderia").await.assert_status(201);
    Ok(founder)
}

#[laravel::test(app = invited_only)]
async fn a_stranger_gets_no_account(app: Application) {
    let mail = mail::fake();
    for path in ["/register", "/auth/register"] {
        register(&app, path, "stranger@books.test")
            .await
            .assert_status(422)
            .assert_invalid(&["email"]);
    }
    for paths in [
        ["/login/otp", "/login/otp/verify"],
        ["/auth/otp/request", "/auth/otp/verify"],
    ] {
        sign_in_by_code(&app, &mail, paths, "stranger@books.test")
            .await
            .assert_status(422)
            .assert_invalid(&["code"]);
    }
    app.assert_database_count("users", 0).await;
}

#[laravel::test(app = invited_only)]
async fn an_invited_person_opens_an_account_and_joins(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    invite(&app, &founder, "Jen@Books.test").await;

    let session = register(&app, "/auth/register", JEN).await;
    session.assert_status(201);
    let codes = mail.sent::<EmailVerificationMailable>();
    let code = &codes.last().expect("an email with a code").mailable().code;
    app.post("/verify-email")
        .with_cookies_from(&session)
        .json(json!({ "code": code }))
        .await
        .assert_ok();
    let invitations = mail.sent::<WorkspaceInvitationMailable>();
    let token = &invitations.last().expect("an invitation").mailable().token;
    app.post(format!("/invitations/{token}/accept"))
        .with_cookies_from(&session)
        .await
        .assert_ok();

    app.assert_database_count("users", 2).await;
    app.assert_database_count("workspace_members", 2).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn an_invited_person_opens_an_account_with_a_code(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    invite(&app, &founder, JEN).await;
    sign_in_by_code(&app, &mail, ["/auth/otp/request", "/auth/otp/verify"], JEN)
        .await
        .assert_ok();
    app.assert_database_count("users", 2).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn an_old_or_taken_back_invitation_opens_nothing(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    let founder = founder_with_workspace(&app).await?;
    invite(&app, &founder, JEN).await;
    invite(&app, &founder, "ben@books.test").await;
    db::query!("UPDATE workspace_invitations SET expires_at = now() - INTERVAL '1 second' WHERE email = {JEN}")
        .update()
        .await?;
    db::query!("UPDATE workspace_invitations SET revoked_at = now() WHERE email = 'ben@books.test'")
        .update()
        .await?;

    for email in [JEN, "ben@books.test"] {
        register(&app, "/auth/register", email).await.assert_status(422);
    }
    app.assert_database_count("users", 1).await;
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn only_a_founder_opens_a_business(app: Application) -> laravel::Result<()> {
    let founder = User::factory().state(|user, _| user.email(FOUNDER)).create().await?;
    let jen = User::factory().state(|user, _| user.email(JEN)).create().await?;
    for slug in ["one", "two", "three"] {
        create_workspace(&app, &founder, slug).await.assert_status(201);
    }
    create_workspace(&app, &jen, "four").await.assert_status(403);
    app.assert_database_count("workspaces", 3).await;

    for (person, may_create) in [(&founder, true), (&jen, false)] {
        app.get("/workspaces/create")
            .acting_as(person)
            .await
            .assert_inertia()
            .equals("can_create_workspace", may_create)
            .equals("sign_up_open", false);
    }
    Ok(())
}

#[laravel::test(app = invited_only)]
async fn a_founder_opens_the_first_account(app: Application) {
    let _mail = mail::fake();
    register(&app, "/auth/register", FOUNDER).await.assert_status(201);
}
