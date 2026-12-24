use app::models::User;
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::Method;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::{MakesHttpRequests, TestResponse};
use serde_json::{Value, json};

const SLUG: &str = "save-co";

async fn create_user(email: &str) -> User {
    let password = Password::from("SaveTest!2026");
    create!(User {
        name: "Ana Reyes",
        email,
        email_verified_at: laravel::now(),
        password: &password
    })
    .await
    .expect("create user")
}

struct Books {
    owner: User,
    cash: String,
    revenue: String,
}

async fn books(app: &Application) -> Books {
    let owner = create_user("save-owner@example.com").await;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Save Co", "slug": SLUG, "functional_currency": "PHP" }))
        .await
        .assert_status(201);
    let accounts = app.get(path("/accounts")).acting_as(&owner).await.json();
    let first_of = |kind: &str| {
        accounts["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .find(|account| account["account_type"] == kind && account["is_active"] != false)
            .and_then(|account| account["id"].as_str())
            .expect("account of type")
            .to_string()
    };
    let (cash, revenue) = (first_of("asset"), first_of("revenue"));
    Books { owner, cash, revenue }
}

fn path(rest: &str) -> String {
    format!("/w/{SLUG}{rest}")
}

fn entry(books: &Books, post: bool, credit: &str) -> Value {
    json!({
        "entry_date": "2026-03-10",
        "transaction_type": "journal",
        "description": "Counter sale",
        "post": post,
        "lines": [
            { "account_id": books.cash, "debit": "800.00", "credit": "0" },
            { "account_id": books.revenue, "debit": "0", "credit": credit },
        ],
    })
}

/// Sends a save the way the Inertia router does, from `page`.
async fn browser_save(
    app: &Application,
    user: &User,
    method: Method,
    page: &str,
    to: &str,
    body: Value,
) -> TestResponse {
    app.request(method, to)
        .acting_as(user)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .from(page)
        .json(body)
        .header("Accept", "text/html, application/xhtml+xml")
        .await
}

async fn api_entry(app: &Application, books: &Books, post: bool) -> String {
    let created = app
        .post(path("/transactions"))
        .acting_as(&books.owner)
        .json(entry(books, post, "800.00"))
        .await;
    created.assert_status(201);
    created.json()["transaction"]["header"]["id"]
        .as_str()
        .expect("transaction id")
        .to_string()
}

async fn journal_count(app: &Application, books: &Books) -> usize {
    app.get(path("/transactions")).acting_as(&books.owner).await.json()["transactions"]
        .as_array()
        .expect("transactions")
        .len()
}

#[laravel::test]
async fn entry_saves_send_the_browser_to_the_next_page(app: Application) {
    let books = books(&app).await;
    let owner = &books.owner;
    let ledger = path("/transactions");
    let form = path("/transactions/create");

    browser_save(&app, owner, Method::POST, &form, &ledger, entry(&books, true, "800.00"))
        .await
        .assert_redirect_to(&ledger);

    let draft = api_entry(&app, &books, false).await;
    let draft_page = path(&format!("/transactions/{draft}"));
    browser_save(
        &app,
        owner,
        Method::PUT,
        &draft_page,
        &draft_page,
        entry(&books, false, "800.00"),
    )
    .await
    .assert_status(303)
    .assert_redirect_to(&draft_page);
    for action in ["post", "void"] {
        browser_save(
            &app,
            owner,
            Method::POST,
            &draft_page,
            &format!("{draft_page}/{action}"),
            json!({}),
        )
        .await
        .assert_redirect_to(&draft_page);
    }

    let posted = api_entry(&app, &books, true).await;
    let posted_page = path(&format!("/transactions/{posted}"));
    browser_save(
        &app,
        owner,
        Method::PUT,
        &posted_page,
        &posted_page,
        json!({ "reference": "OR-7" }),
    )
    .await
    .assert_status(303)
    .assert_redirect_to(&posted_page);
    browser_save(
        &app,
        owner,
        Method::POST,
        &posted_page,
        &format!("{posted_page}/amend"),
        json!({ "amendment_date": "2026-03-11", "reason": "Wrong day" }),
    )
    .await
    .assert_redirect_to(&posted_page);

    let unwanted = api_entry(&app, &books, false).await;
    let unwanted_page = path(&format!("/transactions/{unwanted}"));
    browser_save(&app, owner, Method::DELETE, &unwanted_page, &unwanted_page, json!({}))
        .await
        .assert_status(303)
        .assert_redirect_to(&ledger);
}

#[laravel::test]
async fn settings_saves_return_the_browser_to_the_page_it_was_on(app: Application) {
    let books = books(&app).await;
    let owner = &books.owner;
    let category_page = path("/accounts?selected=1");
    let category = path(&format!("/accounts/{}", books.revenue));
    browser_save(
        &app,
        owner,
        Method::PUT,
        &category_page,
        &category,
        json!({ "name": "Store sales" }),
    )
    .await
    .assert_status(303)
    .assert_redirect_to(&category_page);
    browser_save(&app, owner, Method::DELETE, &category_page, &category, json!({}))
        .await
        .assert_status(303)
        .assert_redirect_to(&category_page);

    let ledger = path("/transactions");
    for (to, body) in [
        ("/periods/close", json!({ "closed_through": "2026-01-31" })),
        (
            "/periods/reopen",
            json!({ "new_closed_through": null, "reason": "Late receipt" }),
        ),
    ] {
        browser_save(&app, owner, Method::POST, &ledger, &path(to), body)
            .await
            .assert_redirect_to(&ledger);
    }

    let team_page = path("/settings?tab=members");
    let _mail = laravel::mail::fake();
    browser_save(
        &app,
        owner,
        Method::POST,
        &team_page,
        &path("/invitations"),
        json!({ "email": "new-staff@example.com", "role": "accountant" }),
    )
    .await
    .assert_redirect_to(&team_page);

    let staff = create_user("save-staff@example.com").await;
    let member = add_member(&staff).await;
    let member_path = path(&format!("/members/{member}"));
    browser_save(
        &app,
        owner,
        Method::PATCH,
        &team_page,
        &member_path,
        json!({ "role": "viewer" }),
    )
    .await
    .assert_status(303)
    .assert_redirect_to(&team_page);
    browser_save(&app, owner, Method::DELETE, &team_page, &member_path, json!({}))
        .await
        .assert_status(303)
        .assert_redirect_to(&team_page);
}

#[laravel::test]
async fn an_accepted_invitation_opens_the_workspace(app: Application) {
    let books = books(&app).await;
    let staff = create_user("save-staff@example.com").await;
    let token = "browser-invitation-token";
    invite(&books, token, "viewer").await;

    let page = format!("/invitations/{token}");
    browser_save(&app, &staff, Method::POST, &page, &format!("{page}/accept"), json!({}))
        .await
        .assert_redirect_to(path("/transactions"));
}

#[laravel::test]
async fn a_revoked_invitation_cannot_be_accepted(app: Application) {
    let books = books(&app).await;
    let staff = create_user("save-staff@example.com").await;
    let invitation = invite(&books, "revoked-token", "viewer").await;
    let team_page = path("/settings?tab=members");
    let revoke = path(&format!("/invitations/{invitation}"));

    for _ in 0..2 {
        browser_save(&app, &books.owner, Method::DELETE, &team_page, &revoke, json!({}))
            .await
            .assert_status(303)
            .assert_redirect_to(&team_page);
    }
    let (page, accept) = ("/invitations/revoked-token", "/invitations/revoked-token/accept");
    app.post(accept)
        .acting_as(&staff)
        .json(json!({}))
        .await
        .assert_status(410);
    browser_save(&app, &staff, Method::POST, page, accept, json!({}))
        .await
        .assert_redirect_to(page);

    let logged: Option<i64> = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*) FROM activity_logs WHERE action = 'invitation.revoked' AND entity_id = {invitation}"
        )
        .scalar()
        .await
    })
    .await
    .expect("activity");
    assert_eq!(logged, Some(1));
}

#[laravel::test]
async fn an_accepted_invitation_cannot_be_revoked(app: Application) {
    let books = books(&app).await;
    let staff = create_user("save-staff@example.com").await;
    let invitation = invite(&books, "accepted-token", "viewer").await;
    app.post("/invitations/accepted-token/accept")
        .acting_as(&staff)
        .json(json!({}))
        .await
        .assert_status(200);

    let team_page = path("/settings?tab=members");
    let revoke = path(&format!("/invitations/{invitation}"));
    browser_save(&app, &books.owner, Method::DELETE, &team_page, &revoke, json!({}))
        .await
        .assert_redirect_to(&team_page)
        .assert_invalid(&["form"]);
}

#[laravel::test]
async fn only_someone_who_can_send_an_invitation_can_revoke_it(app: Application) {
    let books = books(&app).await;
    let staff = create_user("save-staff@example.com").await;
    let member = add_member(&staff).await;
    let viewer_invite = invite(&books, "viewer-token", "viewer").await;
    let revoke = |id: Uuid| app.delete(path(&format!("/invitations/{id}"))).acting_as(&staff);

    revoke(viewer_invite).await.assert_status(403);
    app.patch(path(&format!("/members/{member}")))
        .acting_as(&books.owner)
        .json(json!({ "role": "admin" }))
        .await
        .assert_status(200);
    revoke(viewer_invite).await.assert_status(200);
    let owner_invite = invite(&books, "owner-token", "owner").await;
    revoke(owner_invite).await.assert_status(403);
    revoke(str::uuid()).await.assert_status(404);
}

#[laravel::test]
async fn category_mappings_save_together_or_not_at_all(app: Application) {
    let books = books(&app).await;
    let owner = &books.owner;
    let created = app
        .post(path("/accounts"))
        .acting_as(owner)
        .json(json!({ "name": "Store float", "account_type": "asset", "subtype": "cash" }))
        .await;
    created.assert_status(201);
    let float = created.json()["account"]["id"].as_str().expect("account").to_string();
    let before = mappings(&app, owner).await;
    let id_of = |key: &str| before.iter().find(|m| m["source_key"] == key).expect("mapping")["id"].clone();
    let (cash, bank) = (id_of("default_cash"), id_of("default_bank"));

    let page = path("/settings?tab=mappings");
    let to = path("/category-mappings");
    let refused = json!({ "mappings": [
        { "id": cash, "account_id": float },
        { "id": bank, "account_id": books.revenue },
    ] });
    browser_save(&app, owner, Method::PUT, &page, &to, refused)
        .await
        .assert_redirect_to(&page)
        .assert_invalid(&["form"]);
    assert_eq!(mappings(&app, owner).await, before);

    let accepted = json!({ "mappings": [
        { "id": cash, "account_id": float },
        { "id": bank, "account_id": float },
    ] });
    browser_save(&app, owner, Method::PUT, &page, &to, accepted)
        .await
        .assert_status(303)
        .assert_redirect_to(&page);
    for mapping in mappings(&app, owner).await {
        let moved = mapping["id"] == cash || mapping["id"] == bank;
        assert_eq!(mapping["account_id"] == float.as_str(), moved, "{mapping}");
    }
}

#[laravel::test]
async fn a_refused_save_returns_to_the_form_with_the_reason(app: Application) {
    let books = books(&app).await;
    let form = path("/transactions/create");
    let refused = browser_save(
        &app,
        &books.owner,
        Method::POST,
        &form,
        &path("/transactions"),
        entry(&books, true, "700.00"),
    )
    .await;
    refused.assert_redirect_to(&form);
    refused.assert_invalid(&["form"]);

    app.post(path("/transactions"))
        .acting_as(&books.owner)
        .json(entry(&books, true, "700.00"))
        .await
        .assert_status(422);
    assert_eq!(journal_count(&app, &books).await, 0);

    // Browsers repeat a PUT after a 302, so a refused edit needs a 303.
    let posted = api_entry(&app, &books, true).await;
    let posted_page = path(&format!("/transactions/{posted}"));
    browser_save(
        &app,
        &books.owner,
        Method::PUT,
        &posted_page,
        &posted_page,
        entry(&books, true, "700.00"),
    )
    .await
    .assert_status(303)
    .assert_redirect_to(&posted_page)
    .assert_invalid(&["form"]);
}

#[laravel::test]
async fn a_corrected_form_saves_after_a_refusal(app: Application) {
    let books = books(&app).await;
    let (form, ledger) = (path("/transactions/create"), path("/transactions"));
    for (credit, next_page) in [("700.00", &form), ("800.00", &ledger)] {
        let mut body = entry(&books, true, credit);
        body["idempotency_key"] = json!("form-1");
        browser_save(&app, &books.owner, Method::POST, &form, &ledger, body)
            .await
            .assert_redirect_to(next_page);
    }
    assert_eq!(journal_count(&app, &books).await, 1);
}

#[laravel::test]
async fn an_invalid_field_keeps_its_own_message(app: Application) {
    let books = books(&app).await;
    let ledger = path("/transactions");
    browser_save(
        &app,
        &books.owner,
        Method::POST,
        &ledger,
        &path("/periods/close"),
        json!({ "closed_through": "" }),
    )
    .await
    .assert_redirect_to(&ledger)
    .assert_invalid(&["closed_through"]);
}

#[laravel::test]
async fn one_form_makes_one_entry(app: Application) {
    let books = books(&app).await;
    let (form, ledger) = (path("/transactions/create"), path("/transactions"));
    let mut body = entry(&books, true, "800.00");
    body["idempotency_key"] = json!("form-1");
    for _ in 0..2 {
        browser_save(&app, &books.owner, Method::POST, &form, &ledger, body.clone())
            .await
            .assert_redirect_to(&ledger);
    }
    assert_eq!(journal_count(&app, &books).await, 1);

    body["description"] = json!("Changed after the first save");
    let changed = browser_save(&app, &books.owner, Method::POST, &form, &ledger, body).await;
    changed.assert_redirect_to(&form);
    changed.assert_invalid_messages(&[("form", "This entry is already saved. Open the ledger to see it.")]);
    assert_eq!(journal_count(&app, &books).await, 1);
}

async fn add_member(user: &User) -> Uuid {
    let (id, user_id) = (str::uuid(), user.id as i64);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             SELECT {id}, id, {user_id}, 'accountant' FROM workspaces WHERE slug = {SLUG}"
        )
        .insert()
        .await
    })
    .await
    .expect("add member");
    id
}

async fn mappings(app: &Application, user: &User) -> Vec<Value> {
    app.get(path("/category-mappings")).acting_as(user).await.json()["category_mappings"]
        .as_array()
        .expect("mappings")
        .clone()
}

async fn invite(books: &Books, token: &str, role: &'static str) -> Uuid {
    let token_hash = app::http::handlers::auth::sha256_hex(token);
    let (id, owner_id) = (str::uuid(), books.owner.id as i64);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_invitations (id, workspace_id, email, role, token_hash, invited_by, expires_at)
             SELECT {id}, id, 'save-staff@example.com', {role}, {token_hash}, {owner_id}, now() + interval '1 day'
             FROM workspaces WHERE slug = {SLUG}"
        )
        .insert()
        .await
    })
    .await
    .expect("invitation");
    id
}
