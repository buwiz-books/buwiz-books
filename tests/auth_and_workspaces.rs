use laravel::testing::prelude::*;

use app::mail::{EmailOtpMailable, EmailVerificationMailable, PasswordLinkMailable, WorkspaceInvitationMailable};
use app::models::User;
use laravel::db;
use laravel::mail::{self, MailFake};
use laravel::testing::{TestRequest, TestResponse};

async fn user_count(email: String) -> laravel::Result<i64> {
    let count: Option<i64> = db::query!("SELECT COUNT(*)::BIGINT FROM users WHERE email = {email}")
        .scalar()
        .await?;
    Ok(count.unwrap_or(0))
}

async fn confirm_email(app: &Application, session: &TestResponse, mail: &MailFake) {
    let sent = mail.sent::<EmailVerificationMailable>();
    let code = &sent.last().expect("a confirmation email").mailable().code;
    app.post("/verify-email")
        .with_cookies_from(session)
        .json(json!({ "code": code }))
        .await
        .assert_ok();
}

async fn create_workspace(app: &Application, session: &TestResponse, slug: &str) -> TestResponse {
    app.post("/workspaces")
        .with_cookies_from(session)
        .json(json!({ "name": "New Co", "slug": slug }))
        .await
}

#[laravel::test]
async fn registration_requires_matching_password_confirmation(app: Application) -> laravel::Result<()> {
    for (index, path) in ["/auth/register", "/register"].into_iter().enumerate() {
        let email = format!("confirm-{index}@example.com");

        let mismatched = app
            .post(path)
            .json(json!({
                "name": "Confirmation Mismatch",
                "email": email.clone(),
                "password": "secret-password-123",
                "password_confirmation": "different-password-123"
            }))
            .await;
        mismatched.assert_status(422);
        assert!(mismatched.json()["errors"]["password"].is_array());

        let missing = app
            .post(path)
            .json(json!({
                "name": "Confirmation Missing",
                "email": email.clone(),
                "password": "secret-password-123"
            }))
            .await;
        missing.assert_status(422);
        assert!(missing.json()["errors"]["password"].is_array());
        assert_eq!(user_count(email.clone()).await?, 0);

        let matching = app
            .post(path)
            .json(json!({
                "name": "Confirmation Match",
                "email": email.clone(),
                "password": "secret-password-123",
                "password_confirmation": "secret-password-123"
            }))
            .await;
        matching.assert_status(201);
        assert_eq!(user_count(email).await?, 1);
    }

    Ok(())
}

#[laravel::test]
async fn email_password_register_login_logout_flow(app: Application) -> laravel::Result<()> {
    let reg = app
        .post("/auth/register")
        .json(json!({
            "name": "Alice Bookkeeper",
            "email": "Alice@Example.com",
            "password": "secret-password-123",
            "password_confirmation": "secret-password-123"
        }))
        .await;
    reg.assert_status(201);
    assert_eq!(reg.json()["user"]["email"], "alice@example.com");

    let me = app.get("/auth/me").with_cookies_from(&reg).await;
    me.assert_ok();
    assert_eq!(me.json()["user"]["email"], "alice@example.com");

    let logout = app.post("/auth/logout").with_cookies_from(&reg).await;
    logout.assert_ok();

    let bad_login = app
        .post("/auth/login")
        .json(json!({
            "email": "alice@example.com",
            "password": "wrong-password"
        }))
        .await;
    bad_login.assert_status(422);

    let good_login = app
        .post("/auth/login")
        .json(json!({
            "email": "alice@example.com",
            "password": "secret-password-123"
        }))
        .await;
    good_login.assert_ok();

    app.get("/auth/me").with_cookies_from(&good_login).await.assert_ok();

    Ok(())
}

#[laravel::test]
async fn sign_ups_are_limited_by_network(app: Application) {
    let mail = mail::fake();
    app.freeze_time();
    let sign_up = |number: usize| {
        app.post("/auth/register").json(json!({
            "name": "New Person",
            "email": format!("person-{number}@books.test"),
            "password": "password123",
            "password_confirmation": "password123"
        }))
    };
    let mut browser = sign_up(1).await;
    for number in 2..=10 {
        browser.assert_status(201);
        browser = sign_up(number).with_cookies_from(&browser).await;
    }
    browser.assert_status(201);

    sign_up(11).with_cookies_from(&browser).await.assert_status(429);
    app.assert_database_count("users", 10).await;
    mail.assert_sent_times::<EmailVerificationMailable>(10);
    sign_up(11).with_ip([203, 0, 113, 7]).await.assert_status(201);
}

#[laravel::test]
async fn public_forms_share_a_count_for_everyone_on_a_network(app: Application) -> laravel::Result<()> {
    let _mail = mail::fake();
    app.freeze_time();
    let people = User::factory().count(11).create().await?;
    for (path, limit) in [
        ("/auth/login", 10),
        ("/auth/otp/request", 5),
        ("/auth/otp/verify", 10),
        ("/forgot-password", 5),
        ("/reset-password", 10),
    ] {
        for (tries, person) in people.iter().enumerate().take(limit + 1) {
            let answer = app
                .post(path)
                .acting_as(person)
                .json(json!({
                    "email": format!("someone-{tries}@books.test"),
                    "code": "000000",
                    "token": "unknown",
                    "password": "password123",
                    "password_confirmation": "password123"
                }))
                .await;
            assert_eq!(answer.status() == 429, tries == limit, "{path}, try {}", tries + 1);
        }
    }
    Ok(())
}

#[laravel::test]
async fn email_otp_flow_is_hashed_single_use_and_expiring(app: Application) -> laravel::Result<()> {
    let fake_mail = mail::fake();

    let req = app
        .post("/auth/otp/request")
        .json(json!({ "email": "otp-user@example.com" }))
        .await;
    req.assert_ok();

    let sent = fake_mail.sent::<EmailOtpMailable>();
    assert_eq!(sent.len(), 1, "Expected exactly one OTP email sent");
    let otp_code = sent[0].mailable().code.clone();
    assert_eq!(otp_code.len(), 6);
    assert!(otp_code.chars().all(|c| c.is_ascii_digit()));

    // Stored hash must not equal plaintext code
    let stored_hash: String =
        db::query!("SELECT code_hash FROM email_otp_codes WHERE email = 'otp-user@example.com' LIMIT 1")
            .scalar()
            .await?
            .expect("otp row exists");
    assert_ne!(stored_hash, otp_code);

    // Wrong code fails
    let wrong = if otp_code == "000000" { "111111" } else { "000000" };
    app.post("/auth/otp/verify")
        .json(json!({ "email": "otp-user@example.com", "code": wrong }))
        .await
        .assert_status(422)
        .assert_invalid(&["code"]);

    // Correct code signs user in
    let verify = app
        .post("/auth/otp/verify")
        .json(json!({
            "email": "otp-user@example.com",
            "code": otp_code,
            "name": "OTP User"
        }))
        .await;
    verify.assert_ok();
    assert_eq!(verify.json()["user"]["email"], "otp-user@example.com");

    // Session cookie from OTP verify authenticates /auth/me
    app.get("/auth/me").with_cookies_from(&verify).await.assert_ok();
    create_workspace(&app, &verify, "code-co").await.assert_status(201);

    // Single-use: replaying the same code fails
    app.post("/auth/logout").with_cookies_from(&verify).await.assert_ok();
    app.post("/auth/otp/verify")
        .json(json!({ "email": "otp-user@example.com", "code": otp_code }))
        .await
        .assert_status(422);

    // Expired OTP fails
    app.post("/auth/otp/request")
        .json(json!({ "email": "otp-user@example.com" }))
        .await
        .assert_ok();
    let second_code = fake_mail.sent::<EmailOtpMailable>()[1].mailable().code.clone();
    db::query!(
        "UPDATE email_otp_codes
         SET expires_at = now() - INTERVAL '1 minute'
         WHERE email = 'otp-user@example.com' AND consumed_at IS NULL"
    )
    .update()
    .await?;

    app.post("/auth/otp/verify")
        .json(json!({ "email": "otp-user@example.com", "code": second_code }))
        .await
        .assert_status(422);

    Ok(())
}

#[laravel::test]
async fn first_sign_in_by_code_replaces_the_password_and_stays_signed_in(app: Application) -> laravel::Result<()> {
    let fake_mail = mail::fake();

    let registered = app
        .post("/auth/register")
        .json(json!({
            "name": "Unverified User",
            "email": "unverified@example.com",
            "password": "secret-password-123",
            "password_confirmation": "secret-password-123"
        }))
        .await;
    registered.assert_status(201);

    app.post("/auth/otp/request")
        .json(json!({ "email": "unverified@example.com" }))
        .await
        .assert_ok();
    let code = fake_mail.sent::<EmailOtpMailable>()[0].mailable().code.clone();
    let verified = app
        .post("/auth/otp/verify")
        .json(json!({ "email": "unverified@example.com", "code": code }))
        .await;
    verified.assert_ok();
    app.get("/auth/me").with_cookies_from(&verified).await.assert_ok();
    create_workspace(&app, &verified, "proved-co").await.assert_status(201);

    // The password chosen before the mailbox was proved no longer works, nor does the session it opened.
    app.get("/auth/me")
        .with_cookies_from(&registered)
        .header("Accept", "application/json")
        .await
        .assert_status(401);
    app.post("/auth/login")
        .json(json!({ "email": "unverified@example.com", "password": "secret-password-123" }))
        .await
        .assert_status(422);

    Ok(())
}

#[laravel::test]
async fn multi_workspace_creation_url_scoping_and_invitations_flow(app: Application) -> laravel::Result<()> {
    let fake_mail = mail::fake();

    let owner_session = app
        .post("/auth/register")
        .json(json!({
            "name": "Workspace Owner",
            "email": "founder@books.test",
            "password": "password123",
            "password_confirmation": "password123"
        }))
        .await;
    owner_session.assert_status(201);
    confirm_email(&app, &owner_session, &fake_mail).await;

    // Create PHP workspace (default) and USD workspace
    let ph_res = app
        .post("/workspaces")
        .with_cookies_from(&owner_session)
        .json(json!({
            "name": "Manila HQ",
            "slug": "manila-hq",
            "functional_currency": "PHP",
            "timezone": "Asia/Manila"
        }))
        .await;
    ph_res.assert_status(201);
    assert_eq!(ph_res.json()["workspace"]["functional_currency"], "PHP");

    let usd_res = app
        .post("/workspaces")
        .with_cookies_from(&owner_session)
        .json(json!({
            "name": "US Branch",
            "slug": "us-branch",
            "functional_currency": "USD",
            "timezone": "America/New_York"
        }))
        .await;
    usd_res.assert_status(201);
    assert_eq!(usd_res.json()["workspace"]["functional_currency"], "USD");

    // URL-scoped /w/{slug} isolates each workspace without session bleed
    let ph_show = app.get("/w/manila-hq").with_cookies_from(&owner_session).await;
    ph_show.assert_ok();
    assert_eq!(ph_show.json()["workspace"]["slug"], "manila-hq");
    assert!(ph_show.json()["account_count"].as_i64().unwrap_or(0) >= 21);

    let usd_show = app.get("/w/us-branch").with_cookies_from(&owner_session).await;
    usd_show.assert_ok();
    assert_eq!(usd_show.json()["workspace"]["slug"], "us-branch");

    // Invite second user to manila-hq as accountant
    app.post("/w/manila-hq/invitations")
        .with_cookies_from(&owner_session)
        .json(json!({
            "email": "cpa@books.test",
            "role": "accountant"
        }))
        .await
        .assert_status(201);

    let invites = fake_mail.sent::<WorkspaceInvitationMailable>();
    assert_eq!(invites.len(), 1);
    let token = invites[0].mailable().token.clone();

    // Public invitation preview works
    let preview = app.get(format!("/invitations/{token}")).await;
    preview.assert_ok();
    assert_eq!(preview.json()["invitation"]["status"], "pending");

    // Second user registers and accepts invitation
    let invitee_session = app
        .post("/auth/register")
        .json(json!({
            "name": "CPA Accountant",
            "email": "cpa@books.test",
            "password": "password123",
            "password_confirmation": "password123"
        }))
        .await;
    invitee_session.assert_status(201);
    confirm_email(&app, &invitee_session, &fake_mail).await;

    let accept = app
        .post(format!("/invitations/{token}/accept"))
        .with_cookies_from(&invitee_session)
        .await;
    accept.assert_ok();
    assert_eq!(accept.json()["workspace_slug"], "manila-hq");
    assert_eq!(accept.json()["role"], "accountant");

    // Re-accepting the same token returns 410 Gone
    app.post(format!("/invitations/{token}/accept"))
        .with_cookies_from(&invitee_session)
        .await
        .assert_status(410);

    // Invitee can access manila-hq, but is forbidden from us-branch
    app.get("/w/manila-hq")
        .with_cookies_from(&invitee_session)
        .await
        .assert_ok();
    app.get("/w/us-branch")
        .with_cookies_from(&invitee_session)
        .await
        .assert_status(403);

    Ok(())
}

#[laravel::test]
async fn signing_out_ends_the_page_history_of_the_browser(app: Application) -> laravel::Result<()> {
    let fake_mail = mail::fake();
    let session = app
        .post("/auth/register")
        .json(json!({
            "name": "Shared Computer",
            "email": "shared-computer@books.test",
            "password": "password123",
            "password_confirmation": "password123"
        }))
        .await;
    session.assert_status(201);
    confirm_email(&app, &session, &fake_mail).await;
    create_workspace(&app, &session, "shared-computer")
        .await
        .assert_status(201);

    let page = app
        .get("/w/shared-computer/transactions")
        .with_cookies_from(&session)
        .header("X-Inertia", "true")
        .await;
    page.assert_inertia().component("Transactions/Index");
    assert_eq!(page.json()["encryptHistory"], true);
    assert!(page.json().get("clearHistory").is_none());

    let signed_out = app
        .post("/logout")
        .with_cookies_from(&session)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    signed_out.assert_redirect_to("/login");
    let login = app
        .get("/login")
        .with_cookies_from(&signed_out)
        .header("X-Inertia", "true")
        .await;
    assert_eq!(login.json()["clearHistory"], true);
    Ok(())
}

#[laravel::test]
async fn a_refused_workspace_returns_to_its_form_with_the_reason(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Carwash", "slug": "carwash" }))
        .await
        .assert_status(201);

    for (field, body) in [
        ("slug", json!({ "name": "Carwash" })),
        ("slug", json!({ "name": "洗車" })),
        ("country_code", json!({ "name": "Shop", "country_code": "Nowhere" })),
        ("functional_currency", json!({ "name": "Shop", "country_code": "JP" })),
        (
            "functional_currency",
            json!({ "name": "Shop", "functional_currency": "Pesos" }),
        ),
        ("timezone", json!({ "name": "Shop", "timezone": "Mars/Olympus" })),
        ("coa_preset", json!({ "name": "Shop", "coa_preset": "unknown" })),
        (
            "coa_preset",
            json!({
                "name": "Shop",
                "country_code": "JP",
                "functional_currency": "JPY",
                "coa_preset": "philippines_smb"
            }),
        ),
    ] {
        app.post("/workspaces")
            .acting_as(&owner)
            .json(body.clone())
            .await
            .assert_status(422)
            .assert_invalid(&[field]);
        app.post("/workspaces")
            .acting_as(&owner)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .from("/workspaces/create")
            .json(body)
            .header("Accept", "text/html, application/xhtml+xml")
            .await
            .assert_redirect_to("/workspaces/create")
            .assert_invalid(&[field]);
    }
    app.assert_database_count("workspaces", 1).await;
    Ok(())
}

#[laravel::test]
async fn accounts_follow_a_new_functional_currency(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    for slug in ["carwash", "other"] {
        app.post("/workspaces")
            .acting_as(&owner)
            .json(json!({ "name": slug, "slug": slug, "functional_currency": "PHP" }))
            .await
            .assert_status(201);
    }
    app.post("/w/carwash/accounts")
        .acting_as(&owner)
        .json(json!({
            "account_number": "10950",
            "name": "Euro account",
            "account_type": "asset",
            "currency_code": "EUR"
        }))
        .await
        .assert_status(201);

    let currencies = async |slug: &str| -> laravel::Result<Vec<String>> {
        db::query!(
            "SELECT DISTINCT a.currency_code FROM accounts a
             INNER JOIN workspaces w ON w.id = a.workspace_id
             WHERE w.slug = {slug} ORDER BY 1"
        )
        .select_as()
        .await
    };
    assert_eq!(currencies("carwash").await?, ["EUR", "PHP"]);

    app.patch("/w/carwash/settings")
        .acting_as(&owner)
        .json(json!({ "functional_currency": "USD" }))
        .await
        .assert_ok();
    assert_eq!(currencies("carwash").await?, ["EUR", "USD"]);
    assert_eq!(currencies("other").await?, ["PHP"]);
    Ok(())
}

/// Opens books in PHP with a bank account in each of the two currencies and returns the ID of the one in PHP.
async fn books_with_bank_accounts(app: &Application, owner: &User) -> String {
    app.post("/workspaces")
        .acting_as(owner)
        .json(json!({ "name": "Carwash", "slug": "carwash", "functional_currency": "PHP" }))
        .await
        .assert_status(201);
    let mut ids = Vec::new();
    for (number, currency) in [("10950", "PHP"), ("10960", "EUR")] {
        let ledger = app
            .post("/w/carwash/accounts")
            .acting_as(owner)
            .json(json!({ "account_number": number, "name": currency, "account_type": "asset", "currency_code": currency }))
            .await;
        ledger.assert_status(201);
        let bank = app
            .post("/w/carwash/financial-accounts")
            .acting_as(owner)
            .json(json!({
                "account_id": ledger.json()["account"]["id"],
                "name": format!("{currency} bank"),
                "account_kind": "bank",
                "currency_code": currency,
            }))
            .await;
        bank.assert_status(201);
        ids.push(
            bank.json()["financial_account"]["id"]
                .as_str()
                .expect("bank account")
                .to_string(),
        );
    }
    ids.swap_remove(0)
}

async fn currencies_of_the_books() -> laravel::Result<Vec<String>> {
    db::query!(
        "SELECT 'books ' || functional_currency FROM workspaces
         UNION SELECT 'ledger ' || currency_code FROM accounts
         UNION SELECT 'bank ' || currency_code FROM financial_accounts
         ORDER BY 1"
    )
    .select_as()
    .await
}

const BOOKS_IN_PHP: [&str; 5] = ["bank EUR", "bank PHP", "books PHP", "ledger EUR", "ledger PHP"];

#[laravel::test]
async fn bank_accounts_follow_a_new_functional_currency(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    books_with_bank_accounts(&app, &owner).await;
    assert_eq!(currencies_of_the_books().await?, BOOKS_IN_PHP);

    app.patch("/w/carwash/settings")
        .acting_as(&owner)
        .json(json!({ "functional_currency": "USD" }))
        .await
        .assert_ok();
    assert_eq!(
        currencies_of_the_books().await?,
        ["bank EUR", "bank USD", "books USD", "ledger EUR", "ledger USD"]
    );
    Ok(())
}

#[laravel::test]
async fn the_functional_currency_stays_while_bank_lines_are_staged_in_it(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    books_with_bank_accounts(&app, &owner).await;
    app.post("/w/carwash/ingestion/uploads")
        .acting_as(&owner)
        .json(json!({
            "ingestion_idempotency_key": "december",
            "filename": "december.csv",
            "csv_content": "date,description,amount,reference,payee,currency,external_line_id\n\
                            2026-12-01,HILLTOP FUEL,-54.20,REF-1,Hilltop,PHP,line-1\n",
            "date_format": "YYYY-MM-DD",
        }))
        .await
        .assert_status(201);
    let uploads = app.get("/w/carwash/ingestion/envelopes").acting_as(&owner).await.json();
    let upload = uploads["envelopes"][0]["id"].as_str().expect("the upload").to_string();

    let refused = app
        .patch("/w/carwash/settings")
        .acting_as(&owner)
        .json(json!({ "functional_currency": "USD" }))
        .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["message"],
        "Functional currency cannot be changed while bank lines in PHP are staged or imported"
    );
    assert_eq!(currencies_of_the_books().await?, BOOKS_IN_PHP);

    app.delete(format!("/w/carwash/ingestion/envelopes/{upload}"))
        .acting_as(&owner)
        .await
        .assert_ok();
    app.patch("/w/carwash/settings")
        .acting_as(&owner)
        .json(json!({ "functional_currency": "USD" }))
        .await
        .assert_ok();
    assert_eq!(
        currencies_of_the_books().await?,
        ["bank EUR", "bank USD", "books USD", "ledger EUR", "ledger USD"]
    );
    Ok(())
}

#[laravel::test]
async fn the_functional_currency_stays_while_a_bank_account_in_it_has_a_reconciliation(
    app: Application,
) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let bank = books_with_bank_accounts(&app, &owner).await;
    app.post("/w/carwash/reconciliations")
        .acting_as(&owner)
        .json(json!({
            "financial_account_id": bank,
            "statement_start_date": "2026-11-01",
            "statement_end_date": "2026-11-30",
            "statement_ending_balance": "100",
        }))
        .await
        .assert_status(201);

    let refused = app
        .patch("/w/carwash/settings")
        .acting_as(&owner)
        .json(json!({ "functional_currency": "USD" }))
        .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["message"],
        "Functional currency cannot be changed while a bank account in PHP has a reconciliation"
    );
    assert_eq!(currencies_of_the_books().await?, BOOKS_IN_PHP);
    Ok(())
}

#[laravel::test]
async fn the_limit_of_a_workspace_name_counts_characters(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "洗".repeat(60), "slug": "carwash" }))
        .await
        .assert_status(201);

    for (length, status) in [(60, 200), (160, 200), (161, 422)] {
        let saved = app
            .patch("/w/carwash/settings")
            .acting_as(&owner)
            .json(json!({ "name": "洗".repeat(length), "timezone": "Asia/Tokyo" }))
            .await;
        saved.assert_status(status);
        if status == 200 {
            assert_eq!(saved.json()["workspace"]["timezone"], "Asia/Tokyo");
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_guest_returns_to_the_page_they_asked_for_after_signing_in(app: Application) -> laravel::Result<()> {
    let person = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&person)
        .json(json!({ "name": "Shop", "slug": "shop" }))
        .await
        .assert_status(201);
    let sign_in = || {
        app.post("/login")
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .from("/login")
            .json(json!({ "email": person.email, "password": "password" }))
            .header("Accept", "text/html, application/xhtml+xml")
    };

    let page = "/w/shop/transactions?search=rent";
    let guest = app.get(page).await;
    guest.assert_redirect_to("/login");
    sign_in()
        .with_cookies_from(&guest)
        .await
        .assert_status(409)
        .assert_header("X-Inertia-Location", page);
    sign_in().await.assert_redirect_to("/w/shop");

    for (path, accept) in [
        ("/w/shop/transactions", "application/json"),
        ("/w/shop/transactions/export.csv", "application/json, text/csv"),
    ] {
        app.get(path).header("Accept", accept).await.assert_status(401);
    }
    Ok(())
}

#[laravel::test]
async fn a_guest_returns_to_a_page_and_never_to_a_file(app: Application) -> laravel::Result<()> {
    let person = User::factory().create().await?;
    for slug in ["first", "second"] {
        app.post("/workspaces")
            .acting_as(&person)
            .json(json!({ "name": slug, "slug": slug }))
            .await
            .assert_status(201);
    }
    let sign_in = |guest: &TestResponse| {
        app.post("/login")
            .with_cookies_from(guest)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .from("/login")
            .json(json!({ "email": person.email, "password": "password" }))
            .header("Accept", "text/html, application/xhtml+xml")
    };
    let id = "7f8f9f1e-0c3f-4d0e-9a53-1f0a4bb6a001";

    for file in [
        format!("/w/second/reconciliations/{id}/statement-document"),
        format!("/w/second/reconciliations/{id}/statement-pages/1"),
        format!("/w/second/ingestion/artifacts/{id}/bytes"),
        "/w/second/transactions/export.csv?search=rent".to_string(),
    ] {
        let guest = app.get(&file).await;
        guest.assert_redirect_to("/login");
        sign_in(&guest).await.assert_redirect_to("/w/second");
    }

    // A page shows its pictures from such an address.
    let page = "/w/second/review/transactions?item=1";
    let picture = format!("/w/second/ingestion/artifacts/{id}/bytes");
    let guest = app.get(picture).from(page).await;
    sign_in(&guest).await.assert_redirect_to(page);
    Ok(())
}

#[laravel::test]
async fn a_new_password_leads_to_the_page_that_the_guest_asked_for(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let person = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&person)
        .json(json!({ "name": "Shop", "slug": "shop" }))
        .await
        .assert_status(201);
    let page = "/w/shop/transactions?search=rent";
    let guest = app.get(page).await;
    app.post("/forgot-password")
        .json(json!({ "email": person.email }))
        .await
        .assert_ok();
    let queued = mail.queued::<PasswordLinkMailable>();
    let link = &queued.last().expect("an email with a link").mailable().url;
    let (_, link) = link.split_once("/reset-password/").expect("a link");
    let (token, _) = link.split_once('?').expect("the address in the link");

    let saved = app
        .post("/reset-password")
        .with_cookies_from(&guest)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .json(json!({
            "token": token,
            "email": person.email,
            "password": "a-new-password",
            "password_confirmation": "a-new-password"
        }))
        .header("Accept", "text/html, application/xhtml+xml")
        .await;
    saved.assert_status(409).assert_header("X-Inertia-Location", page);
    let opened = app
        .get(page)
        .with_cookies_from(&saved)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    opened.assert_inertia().flash("success", "Your new password is saved.");
    Ok(())
}

#[laravel::test]
async fn a_refused_save_returns_to_its_page_after_signing_in(app: Application) -> laravel::Result<()> {
    let person = User::factory().create().await?;
    for slug in ["first", "second"] {
        app.post("/workspaces")
            .acting_as(&person)
            .json(json!({ "name": slug, "slug": slug }))
            .await
            .assert_status(201);
    }
    let save_from = |page: &str| {
        app.post("/w/second/transactions")
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .from(page)
            .json(json!({ "description": "Rent" }))
            .header("Accept", "text/html, application/xhtml+xml")
    };
    let sign_in = |guest: &TestResponse| {
        app.post("/login")
            .with_cookies_from(guest)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .from("/login")
            .json(json!({ "email": person.email, "password": "password" }))
            .header("Accept", "text/html, application/xhtml+xml")
    };

    let form = "/w/second/transactions/create?type=expense";
    let guest = save_from(form).await;
    guest.assert_redirect_to("/login");
    sign_in(&guest).await.assert_redirect_to(form);

    for elsewhere in [
        "https://elsewhere.test/w/second/transactions/create",
        "http://localhost.elsewhere.test/w/second",
        "/workspaces/create",
    ] {
        let guest = save_from(elsewhere).await;
        guest.assert_redirect_to("/login");
        sign_in(&guest).await.assert_redirect_to("/w/first");
    }

    // The page that the person asked for last wins.
    let guest = save_from(form).await;
    let guest = app.get("/w/first/accounts").with_cookies_from(&guest).await;
    sign_in(&guest)
        .await
        .assert_status(409)
        .assert_header("X-Inertia-Location", "/w/first/accounts");
    Ok(())
}

#[laravel::test]
async fn guest_only_pages_redirect_signed_in_users_to_their_workspace(app: Application) -> laravel::Result<()> {
    let fake_mail = mail::fake();
    app.get("/login")
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
        .assert_ok();
    app.get("/register")
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
        .assert_ok();

    let session = app
        .post("/auth/register")
        .json(json!({
            "name": "Signed In",
            "email": "signed-in@books.test",
            "password": "password123",
            "password_confirmation": "password123"
        }))
        .await;
    session.assert_status(201);

    app.get("/home")
        .with_cookies_from(&session)
        .await
        .assert_redirect_to("/workspaces/create");

    confirm_email(&app, &session, &fake_mail).await;
    app.post("/workspaces")
        .with_cookies_from(&session)
        .json(json!({ "name": "Signed In Co", "slug": "signed-in-co" }))
        .await
        .assert_status(201);

    for path in ["/login", "/register"] {
        app.get(path)
            .with_cookies_from(&session)
            .await
            .assert_redirect_to("/home");
    }
    app.post("/login/otp")
        .with_cookies_from(&session)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .json(json!({ "email": "signed-in@books.test" }))
        .await
        .assert_redirect_to("/home");

    app.get("/home")
        .with_cookies_from(&session)
        .await
        .assert_redirect_to("/w/signed-in-co");
    app.get("/login")
        .with_cookies_from(&session)
        .follow_redirects()
        .await
        .assert_ok();

    app.get("/login")
        .with_cookies_from(&session)
        .with_ip([127, 0, 0, 1])
        .header("x-forwarded-proto", "https")
        .await
        .assert_header_contains("location", "https://");

    Ok(())
}

/// Signs in by email code in a new browser, with the answer that the page gets.
async fn sign_in_by_code(app: &Application, mail: &MailFake, email: &str, remember: bool) -> TestResponse {
    app.post("/login/otp").json(json!({ "email": email })).await.assert_ok();
    let sent = mail.sent::<EmailOtpMailable>();
    let code = &sent.last().expect("an email with a code").mailable().code;
    app.post("/login/otp/verify")
        .json(json!({ "email": email, "code": code, "remember": remember }))
        .await
}

#[laravel::test]
async fn sign_in_with_a_code_still_builds_a_user(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let known = User::factory().create().await?;
    let unconfirmed = User::factory().unverified().create().await?;

    for email in ["new@example.com", &known.email, &unconfirmed.email] {
        let signed_in = sign_in_by_code(&app, &mail, email, true).await;
        signed_in.assert_ok();
        assert_eq!(signed_in.json()["user"]["email"], email);
    }
    Ok(())
}

#[laravel::test]
async fn a_code_sign_in_is_remembered(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let person = User::factory().create().await?;
    let signed_in = sign_in_by_code(&app, &mail, &person.email, true).await;

    app.travel(3.hours());
    app.get("/account").with_cookies_from(&signed_in).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn without_the_tick_it_is_not_remembered(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let person = User::factory().create().await?;
    let signed_in = sign_in_by_code(&app, &mail, &person.email, false).await;
    app.get("/account").with_cookies_from(&signed_in).await.assert_ok();

    app.travel(3.hours());
    app.get("/account")
        .with_cookies_from(&signed_in)
        .await
        .assert_redirect_to("/login");
    Ok(())
}

#[laravel::test]
async fn a_guest_lands_on_the_page_of_the_link(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let person = User::factory().create().await?;
    for (link, page) in [
        ("/account", "/account"),
        ("https://example.com/account", "/workspaces/create"),
        ("//example.com/account", "/workspaces/create"),
    ] {
        let guest = app.get(format!("/login?redirect={link}")).await;
        app.post("/login/otp")
            .json(json!({ "email": person.email }))
            .await
            .assert_ok();
        let sent = mail.sent::<EmailOtpMailable>();
        let code = &sent.last().expect("an email with a code").mailable().code;
        app.post("/login/otp/verify")
            .with_cookies_from(&guest)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .json(json!({ "email": person.email, "code": code, "remember": true }))
            .header("Accept", "text/html, application/xhtml+xml")
            .await
            .assert_redirect_to(page);
    }
    Ok(())
}

#[laravel::test]
async fn signing_out_on_one_device_ends_keep_me_signed_in_on_the_other(app: Application) -> laravel::Result<()> {
    let person = User::factory().create().await?;
    let sign_in = || {
        app.post("/login")
            .json(json!({ "email": person.email, "password": "password", "remember": true }))
    };
    let (phone, laptop) = (sign_in().await, sign_in().await);

    let signed_out = app.post("/logout").with_cookies_from(&phone).json(json!({})).await;
    signed_out.assert_ok().assert_cookie_expired("remember_web");
    app.get("/account")
        .with_cookies_from(&signed_out)
        .await
        .assert_redirect_to("/login");

    // The laptop stays signed in until its session runs out, and is not remembered after that.
    app.get("/account").with_cookies_from(&laptop).await.assert_ok();
    app.travel(3.hours());
    app.get("/account")
        .with_cookies_from(&laptop)
        .await
        .assert_redirect_to("/login");
    Ok(())
}

/// Someone else has two businesses. The person keeps the books of both, signs in, and opens Carwash.
async fn keeper_of_two_businesses_opens_carwash(app: &Application) -> laravel::Result<(User, TestResponse)> {
    let owner = User::factory().create().await?;
    let keeper = User::factory().create().await?;
    for (name, slug) in [("Carinderia", "carinderia"), ("Carwash", "carwash")] {
        app.post("/workspaces")
            .acting_as(&owner)
            .json(json!({ "name": name, "slug": slug }))
            .await
            .assert_status(201);
    }
    let keeper_id = keeper.id as i64;
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         SELECT gen_random_uuid(), id, {keeper_id}, 'bookkeeper' FROM workspaces"
    )
    .statement()
    .await?;
    db::query!("UPDATE workspaces SET created_at = created_at - INTERVAL '1 day' WHERE slug = 'carinderia'")
        .statement()
        .await?;

    let signed_in = app
        .post("/login")
        .json(json!({ "email": keeper.email, "password": "password", "remember": true }))
        .await;
    assert_eq!(last_opened(app, &signed_in).await, None);
    assert_start_page(app, &signed_in, "/w/carinderia").await;
    visit(app, "/w/carwash/transactions", &signed_in).await.assert_ok();
    Ok((keeper, signed_in))
}

fn visit(app: &Application, path: &str, browser: &TestResponse) -> TestRequest {
    app.get(path)
        .with_cookies_from(browser)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
}

/// The name of the business that the menu gets as the last one opened.
async fn last_opened(app: &Application, browser: &TestResponse) -> Option<String> {
    let props = visit(app, "/account", browser).await.json()["props"].clone();
    let workspaces = props["workspaces"].as_array().expect("businesses");
    let last = workspaces.iter().find(|w| w["id"] == props["last_workspace_id"])?;
    last["name"].as_str().map(str::to_owned)
}

async fn assert_start_page(app: &Application, browser: &TestResponse, path: &str) {
    app.get("/home")
        .with_cookies_from(browser)
        .await
        .assert_redirect_to(path);
}

#[laravel::test]
async fn the_business_opened_last_outlives_the_session(app: Application) -> laravel::Result<()> {
    let (keeper, signed_in) = keeper_of_two_businesses_opens_carwash(&app).await?;
    app.travel(3.hours());
    assert_eq!(last_opened(&app, &signed_in).await.as_deref(), Some("Carwash"));
    assert_start_page(&app, &signed_in, "/w/carwash").await;

    app.post("/login")
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .json(json!({ "email": keeper.email, "password": "password" }))
        .await
        .assert_redirect_to("/w/carwash");
    Ok(())
}

#[laravel::test]
async fn a_business_that_the_person_left_gives_way_to_the_oldest(app: Application) -> laravel::Result<()> {
    let (keeper, signed_in) = keeper_of_two_businesses_opens_carwash(&app).await?;
    let keeper_id = keeper.id as i64;
    db::query!(
        "DELETE FROM workspace_members
         WHERE user_id = {keeper_id} AND workspace_id = (SELECT id FROM workspaces WHERE slug = 'carwash')"
    )
    .delete()
    .await?;

    assert_eq!(last_opened(&app, &signed_in).await, None);
    assert_start_page(&app, &signed_in, "/w/carinderia").await;
    Ok(())
}

#[laravel::test]
async fn businesses_of_the_same_moment_keep_the_order_of_joining(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let [person, colleague] = [User::factory().create().await?, User::factory().create().await?];
    for (owner, slug) in [(&person, "first"), (&colleague, "second")] {
        app.post("/workspaces")
            .acting_as(owner)
            .json(json!({ "name": slug, "slug": slug }))
            .await
            .assert_status(201);
    }
    app.post("/w/second/invitations")
        .acting_as(&colleague)
        .json(json!({ "email": person.email, "role": "viewer" }))
        .await
        .assert_status(201);
    let token = mail.sent::<WorkspaceInvitationMailable>()[0].mailable().token.clone();
    app.post(format!("/invitations/{token}/accept"))
        .acting_as(&person)
        .await
        .assert_ok();
    let person_id = person.id as i64;
    let joined: Vec<String> = db::query!(
        "SELECT w.slug || ' ' || (wm.user_id = {person_id})::text
         FROM workspace_members wm INNER JOIN workspaces w ON w.id = wm.workspace_id
         ORDER BY wm.created_at"
    )
    .select_as()
    .await?;
    assert_eq!(joined, ["first true", "second false", "second true"]);
    let moments: Option<i64> = db::query!("SELECT count(DISTINCT created_at) FROM workspace_members")
        .scalar()
        .await?;
    assert_eq!(moments, Some(3));

    db::query!("UPDATE workspaces SET created_at = now()").update().await?;
    for order in [["first", "second"], ["second", "first"]] {
        for (joined_at, slug) in (1..).zip(order) {
            db::query!(
                "UPDATE workspace_members SET created_at = to_timestamp({joined_at}::int)
                 WHERE user_id = {person_id} AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await?;
        }
        app.get("/home")
            .acting_as(&person)
            .await
            .assert_redirect_to(format!("/w/{}", order[0]));
        let list = app
            .get("/workspaces")
            .acting_as(&person)
            .header("Accept", "application/json")
            .await
            .json();
        let page = app
            .get("/account")
            .acting_as(&person)
            .header("X-Inertia", "true")
            .await
            .json();
        for workspaces in [&list["workspaces"], &page["props"]["workspaces"]] {
            let slugs: Vec<_> = workspaces.as_array().unwrap().iter().map(|w| &w["slug"]).collect();
            assert_eq!(slugs, order);
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_deleted_business_is_no_longer_the_last_one(app: Application) -> laravel::Result<()> {
    let (keeper, signed_in) = keeper_of_two_businesses_opens_carwash(&app).await?;
    db::query!("DELETE FROM workspaces WHERE slug = 'carwash'")
        .delete()
        .await?;

    assert_eq!(User::find_or_fail(keeper.id).await?.last_workspace_id, None);
    assert_start_page(&app, &signed_in, "/w/carinderia").await;
    Ok(())
}

#[laravel::test]
async fn a_request_in_the_background_keeps_the_business_opened_last(app: Application) -> laravel::Result<()> {
    let (_, signed_in) = keeper_of_two_businesses_opens_carwash(&app).await?;
    app.get("/w/carinderia/members")
        .with_cookies_from(&signed_in)
        .header("Accept", "application/json")
        .await
        .assert_ok();
    for (header, value) in [
        ("X-Live-Update", "true"),
        ("X-Inertia-Partial-Component", "Transactions/Index"),
    ] {
        visit(&app, "/w/carinderia/transactions", &signed_in)
            .header(header, value)
            .await
            .assert_ok();
    }
    assert_eq!(last_opened(&app, &signed_in).await.as_deref(), Some("Carwash"));
    assert_start_page(&app, &signed_in, "/w/carwash").await;
    Ok(())
}

#[laravel::test]
async fn the_person_is_written_only_when_the_business_changes(app: Application) -> laravel::Result<()> {
    let (keeper, signed_in) = keeper_of_two_businesses_opens_carwash(&app).await?;
    let keeper_id = keeper.id as i64;
    let row = async || {
        db::query!("SELECT ctid::text FROM users WHERE id = {keeper_id}")
            .scalar::<String>()
            .await
    };
    let before = row().await?;
    visit(&app, "/w/carwash/transactions", &signed_in).await.assert_ok();
    assert_eq!(row().await?, before);

    visit(&app, "/w/carinderia/transactions", &signed_in).await.assert_ok();
    assert_ne!(row().await?, before);
    assert_eq!(User::find_or_fail(keeper.id).await?.updated_at, keeper.updated_at);
    Ok(())
}
