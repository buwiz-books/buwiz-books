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

#[path = "support/migration_state.rs"]
mod migration_state;
use migration_state::set_migration_state;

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

async fn journal_count() -> i64 {
    with_admin_context(async move || db::query!("SELECT COUNT(*) FROM journal_headers").scalar().await)
        .await
        .expect("journals")
        .expect("a count")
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

/// The entry as its page shows it.
async fn shown_entry(app: &Application, user: &User, id: &str) -> Value {
    let page = app
        .get(path(&format!("/transactions/{id}")))
        .acting_as(user)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    page.assert_status(200);
    page.json()["props"]["entry"].clone()
}

#[laravel::test]
async fn a_draft_keeps_its_party_until_a_save_changes_it(app: Application) {
    let books = books(&app).await;
    let owner = &books.owner;
    let created = app
        .post(path("/parties"))
        .acting_as(owner)
        .json(json!({ "name": "Meralco", "party_type": "vendor" }))
        .await;
    created.assert_status(201);
    let meralco = created.json()["party"]["id"].clone();

    let draft = api_entry(&app, &books, false).await;
    let page = path(&format!("/transactions/{draft}"));
    let without_party = entry(&books, false, "800.00");
    let with_party = |party: &Value| {
        let mut save = without_party.clone();
        save["party_id"] = party.clone();
        save
    };
    for (save, party) in [
        (with_party(&meralco), &meralco),
        (without_party.clone(), &meralco),
        (with_party(&Value::Null), &Value::Null),
    ] {
        browser_save(&app, owner, Method::PUT, &page, &page, save.clone())
            .await
            .assert_valid(&["form"]);
        assert_eq!(&shown_entry(&app, owner, &draft).await["party_id"], party, "{save}");
    }

    let posted = path(&format!("/transactions/{}", api_entry(&app, &books, true).await));
    for party in [meralco, Value::Null] {
        app.put(&posted)
            .acting_as(owner)
            .json(json!({ "party_id": party }))
            .await
            .assert_status(422);
    }
}

async fn locations(journal: &str) -> Vec<Option<Uuid>> {
    let journal: Uuid = journal.parse().expect("journal id");
    with_admin_context(async move || {
        db::query!(
            "SELECT location_dimension_id FROM journal_lines WHERE journal_header_id = {journal} ORDER BY line_number"
        )
        .select_as()
        .await
    })
    .await
    .expect("locations")
}

#[laravel::test]
async fn a_line_that_a_save_names_by_its_id_keeps_its_location(app: Application) {
    let books = books(&app).await;
    let owner = &books.owner;
    let line = |id: &Value, account: &str, debit: &str, credit: &str| json!({ "id": id, "account_id": account, "debit": debit, "credit": credit });
    let mut save = entry(&books, false, "800.00");
    save["lines"] = json!([
        line(&Value::Null, &books.cash, "500.00", "0"),
        line(&Value::Null, &books.cash, "300.00", "0"),
        line(&Value::Null, &books.revenue, "0", "800.00"),
    ]);
    let created = app
        .post(path("/transactions"))
        .acting_as(owner)
        .json(save.clone())
        .await;
    created.assert_status(201);
    let created = created.json()["transaction"].clone();
    let draft = created["header"]["id"].as_str().expect("draft");

    let mut branches = Vec::new();
    for (position, name) in ["Makati", "Cebu"].into_iter().enumerate() {
        let made = app
            .post(path("/dimensions"))
            .acting_as(owner)
            .json(json!({ "dimension_type": "location", "code": name, "name": name }))
            .await;
        made.assert_status(201);
        let branch: Uuid = made.json()["dimension"]["id"]
            .as_str()
            .expect("branch")
            .parse()
            .expect("branch id");
        let line_id: Uuid = created["lines"][position]["id"]
            .as_str()
            .expect("line")
            .parse()
            .expect("line id");
        with_admin_context(async move || {
            db::query!("UPDATE journal_lines SET location_dimension_id = {branch} WHERE id = {line_id}")
                .update()
                .await
        })
        .await
        .expect("set location");
        branches.push(branch);
    }
    let cebu = Some(branches[1]);

    // The first line is removed, the second one is copied, and a line is put before the last one.
    let shown = shown_entry(&app, owner, draft).await;
    let (second, last) = (&shown["lines"][1]["id"], &shown["lines"][2]["id"]);
    save["lines"] = json!([
        line(second, &books.cash, "250.00", "0"),
        line(second, &books.cash, "250.00", "0"),
        line(&Value::Null, &books.cash, "300.00", "0"),
        line(last, &books.revenue, "0", "800.00"),
    ]);
    let page = path(&format!("/transactions/{draft}"));
    browser_save(&app, owner, Method::PUT, &page, &page, save)
        .await
        .assert_valid(&["form"]);
    assert_eq!(locations(draft).await, [cebu, cebu, None, None]);
}

#[laravel::test]
async fn a_draft_that_changed_since_it_was_opened_is_not_saved_or_posted(app: Application) {
    let books = books(&app).await;
    let owner = &books.owner;
    let staff = create_user("save-staff@example.com").await;
    add_member(&staff).await;
    let draft = api_entry(&app, &books, false).await;
    // Everything in a test happens at one time of the database, so the draft has to be older.
    let id: Uuid = draft.parse().expect("draft id");
    with_admin_context(async move || {
        db::query!("UPDATE journal_headers SET updated_at = updated_at - interval '1 minute' WHERE id = {id}")
            .update()
            .await
    })
    .await
    .expect("an older draft");
    let opened = shown_entry(&app, owner, &draft).await["updated_at"].clone();

    let page = path(&format!("/transactions/{draft}"));
    let post = format!("{page}/post");
    let save = |amount: &str, opened: Option<&Value>| {
        let mut save = entry(&books, false, amount);
        save["lines"][0]["debit"] = json!(amount);
        if let Some(opened) = opened {
            save["expected_updated_at"] = opened.clone();
        }
        save
    };
    app.put(&page)
        .acting_as(&staff)
        .json(save("900.00", None))
        .await
        .assert_status(200);

    let outdated = json!({ "expected_updated_at": opened });
    app.put(&page)
        .acting_as(owner)
        .json(save("850.00", Some(&opened)))
        .await
        .assert_status(409);
    app.post(&post)
        .acting_as(owner)
        .json(outdated.clone())
        .await
        .assert_status(409);
    let message = "This entry has changed since it was read.";
    for (method, to, body) in [
        (Method::PUT, &page, save("850.00", Some(&opened))),
        (Method::POST, &post, outdated),
    ] {
        let refused = browser_save(&app, owner, method, &page, to, body).await;
        refused.assert_redirect_to(&page);
        refused.assert_invalid_messages(&[("form", message)]);
    }

    let current = shown_entry(&app, owner, &draft).await;
    assert_eq!(current["status"], "draft");
    assert_eq!(current["total_debit"], "900.00000000");
    app.put(&page)
        .acting_as(owner)
        .json(save("850.00", Some(&current["updated_at"])))
        .await
        .assert_status(200);
    let current = shown_entry(&app, owner, &draft).await;
    assert_eq!(current["total_debit"], "850.00000000");
    app.post(&post)
        .acting_as(owner)
        .json(json!({ "expected_updated_at": current["updated_at"] }))
        .await
        .assert_status(200);
    assert_eq!(shown_entry(&app, owner, &draft).await["status"], "posted");
}

#[laravel::test]
async fn a_request_can_create_at_most_500_entries(app: Application) {
    let books = books(&app).await;
    let too_many = vec![entry(&books, false, "800.00"); 501];
    let refused = app
        .post(path("/transactions/batch"))
        .acting_as(&books.owner)
        .json(json!({ "entries": too_many }))
        .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["message"],
        "One request can create at most 500 entries, and this one has 501. Send the rest in another request."
    );
    assert_eq!(journal_count().await, 0);
}

#[laravel::test]
async fn entries_created_together_are_returned_as_they_were_sent(app: Application) {
    let books = books(&app).await;
    let sent = [("pay_in", "key-2"), ("journal", "key-1"), ("pay_in", "key-0")];
    let entries: Vec<Value> = sent
        .iter()
        .map(|(kind, key)| {
            let mut entry = entry(&books, true, "800.00");
            entry["transaction_type"] = json!(kind);
            entry["idempotency_key"] = json!(key);
            entry
        })
        .collect();
    let created = app
        .post(path("/transactions/batch"))
        .acting_as(&books.owner)
        .json(json!({ "entries": entries }))
        .await;
    created.assert_status(201);
    let created = created.json();
    let returned: Vec<_> = created["transactions"]
        .as_array()
        .expect("transactions")
        .iter()
        .map(|entry| {
            let field = |name: &str| entry["header"][name].as_str().expect("a text").to_string();
            (
                field("transaction_type"),
                field("idempotency_key"),
                field("entry_number"),
            )
        })
        .collect();
    let expected = [
        ("pay_in", "key-2", "PI-000001"),
        ("journal", "key-1", "JE-000001"),
        ("pay_in", "key-0", "PI-000002"),
    ];
    assert_eq!(
        returned,
        expected.map(|(kind, key, number)| (kind.to_string(), key.to_string(), number.to_string()))
    );
    assert_eq!(journal_count().await, 3);
}

#[laravel::test]
async fn an_amount_that_the_database_cannot_hold_is_refused_in_plain_words(app: Application) {
    let books = books(&app).await;
    let mut save = entry(&books, false, "9999999999999.00");
    save["lines"][0]["debit"] = json!("9999999999999.00");
    let refused = app.post(path("/transactions")).acting_as(&books.owner).json(save).await;
    refused.assert_status(422);
    assert_eq!(refused.json()["message"], "An amount is too large.");
}

#[laravel::test]
async fn the_ledger_sends_only_the_entries_of_the_chosen_dates(app: Application) {
    let books = books(&app).await;
    let owner = &books.owner;
    let mut numbers = Vec::new();
    for date in ["2026-03-10", "2026-02-10"] {
        let mut save = entry(&books, true, "800.00");
        save["entry_date"] = json!(date);
        let created = app.post(path("/transactions")).acting_as(owner).json(save).await;
        created.assert_status(201);
        let number = &created.json()["transaction"]["header"]["entry_number"];
        numbers.push(number.as_str().expect("entry number").to_string());
    }

    let march = path("/transactions?date_from=2026-03-01&date_to=2026-03-31");
    let page = app
        .get(&march)
        .acting_as(owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    let api = app.get(&march).acting_as(owner).await;
    for answer in [&page, &api] {
        answer.assert_status(200);
        assert!(answer.text().contains(&numbers[0]));
        assert!(!answer.text().contains(&numbers[1]));
    }
    assert_eq!(page.json()["props"].get("entries"), None);
    assert_eq!(api.json().get("transactions"), None);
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
    assert_eq!(journal_count().await, 0);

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
async fn entries_periods_and_comments_do_not_change_while_a_migration_freezes_the_business(
    app: Application,
) -> laravel::Result<()> {
    let books = books(&app).await;
    let draft = path(&format!("/transactions/{}", api_entry(&app, &books, false).await));
    let posted = path(&format!("/transactions/{}", api_entry(&app, &books, true).await));
    let ws_id: Uuid = with_admin_context(async move || {
        db::query!("SELECT id FROM workspaces WHERE slug = {SLUG}")
            .scalar()
            .await
    })
    .await?
    .expect("a workspace");
    set_migration_state(ws_id, "migration_trial", None).await?;

    let amendment = json!({ "amendment_date": "2026-03-11", "reason": "Wrong day" });
    for (method, url, body) in [
        (Method::POST, path("/transactions"), entry(&books, true, "800.00")),
        (Method::PUT, draft.clone(), entry(&books, false, "800.00")),
        (Method::POST, format!("{draft}/post"), json!({})),
        (Method::DELETE, draft, json!({})),
        (Method::POST, format!("{posted}/void"), json!({})),
        (Method::POST, format!("{posted}/amend"), amendment),
        (
            Method::POST,
            path("/periods/close"),
            json!({ "closed_through": "2026-01-31" }),
        ),
        (Method::POST, path("/periods/reopen"), json!({ "reason": "Late bill" })),
        (
            Method::POST,
            path(&format!("/accounts/{}/comments", books.cash)),
            json!({ "body": "Counted" }),
        ),
    ] {
        let refused = app
            .request(method.clone(), &url)
            .acting_as(&books.owner)
            .json(body)
            .await;
        assert_eq!(refused.status(), 409, "{method} {url}: {}", refused.text());
        let message = refused.json()["message"].to_string();
        assert!(message.contains("hard-blocked"), "{method} {url}: {message}");
    }
    Ok(())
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
    assert_eq!(journal_count().await, 1);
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
    assert_eq!(journal_count().await, 1);

    body["description"] = json!("Changed after the first save");
    let changed = browser_save(&app, &books.owner, Method::POST, &form, &ledger, body).await;
    changed.assert_redirect_to(&form);
    changed.assert_invalid_messages(&[("form", "This entry is already saved. Open the ledger to see it.")]);
    assert_eq!(journal_count().await, 1);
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

#[laravel::test]
async fn a_save_that_meets_another_save_keeps_the_form_and_asks_to_try_again(app: Application) -> laravel::Result<()> {
    let books = books(&app).await;
    let message = "Someone else was saving at the same time. Try again.";
    let page = path("/transactions/create");
    for code in ["40P01", "40001"] {
        db::default_connection()?
            .query(db::AssertSqlSafe(format!(
                "CREATE OR REPLACE FUNCTION meet_another_save() RETURNS trigger LANGUAGE plpgsql
                 AS $$ BEGIN RAISE EXCEPTION 'secret detail' USING ERRCODE = '{code}'; END $$"
            )))
            .statement()
            .await?;
        db::query!(
            "CREATE OR REPLACE TRIGGER meet_another_save BEFORE INSERT ON journal_headers
             FOR EACH ROW EXECUTE FUNCTION meet_another_save()"
        )
        .statement()
        .await?;

        let body = entry(&books, true, "800.00");
        let saved = browser_save(
            &app,
            &books.owner,
            Method::POST,
            &page,
            &path("/transactions"),
            body.clone(),
        )
        .await;
        saved.assert_redirect_to(&page);
        saved.assert_invalid_messages(&[("form", message)]);
        saved.assert_reported::<db::DatabaseError>();

        let saved = app.post(path("/transactions")).acting_as(&books.owner).json(body).await;
        saved.assert_status(409);
        assert_eq!(saved.json(), json!({ "message": message }));
    }
    assert_eq!(journal_count().await, 0);
    Ok(())
}
