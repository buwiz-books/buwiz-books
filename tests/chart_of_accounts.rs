use app::models::User;
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::Uuid;
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};
use tokio::sync::oneshot;

#[path = "support/external_database.rs"]
mod external_database;
#[path = "support/migration_state.rs"]
mod migration_state;
use migration_state::set_migration_state;

async fn workspace(app: &Application, slug: &str) -> laravel::Result<(User, Uuid)> {
    let password = Password::from("ChartOfAccounts!2026");
    let email = format!("{slug}@example.com");
    let owner = create!(User {
        name: "Owner",
        email: &email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await?;
    let resp = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": slug, "slug": slug, "coa_preset": "philippines_smb" }))
        .await;
    resp.assert_status(201);
    Ok((owner, id_of(&resp.json()["workspace"])))
}

fn id_of(row: &Value) -> Uuid {
    row["id"].as_str().expect("id").parse().expect("uuid")
}

async fn add_account(app: &Application, owner: &User, slug: &str, body: Value) -> Value {
    let resp = app
        .post(format!("/w/{slug}/accounts"))
        .acting_as(owner)
        .json(body)
        .await;
    resp.assert_status(201);
    resp.json()["account"].clone()
}

async fn put_under(
    app: Application,
    owner: User,
    slug: &'static str,
    name: &'static str,
    id: Uuid,
    parent: Uuid,
) -> u16 {
    app.clone()
        .scope(async move || {
            app.put(format!("/w/{slug}/accounts/{id}"))
                .acting_as(&owner)
                .json(json!({ "name": name, "parent_id": parent.to_string() }))
                .await
                .status()
                .as_u16()
        })
        .await
}

async fn wait_for_blocked_sessions(app: &Application, expected: i64) -> laravel::Result<()> {
    app.scope(async move || {
        let conn = db::default_connection()?.outside_transaction();
        for _ in 0..500 {
            let blocked: Option<i64> = db::query!(
                conn.clone(),
                "SELECT COUNT(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'"
            )
            .scalar()
            .await?;
            if blocked == Some(expected) {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        Err(laravel::Error::msg("the requests never waited for each other"))
    })
    .await
}

#[laravel::test]
async fn two_moves_at_the_same_time_cannot_make_a_loop(_app: Application) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("chart_of_accounts").await?;
    let result = async {
        let fixture_app = external_app.clone();
        let (owner, first, second) = external_app
            .scope(async move || {
                let (owner, _) = workspace(&fixture_app, "two-moves").await?;
                let first = json!({ "name": "First", "account_type": "expense" });
                let first = add_account(&fixture_app, &owner, "two-moves", first).await;
                let second = json!({ "name": "Second", "account_type": "expense" });
                let second = add_account(&fixture_app, &owner, "two-moves", second).await;
                Ok::<_, laravel::Error>((owner, id_of(&first), id_of(&second)))
            })
            .await?;

        // Holds both rows, so that the two moves overlap.
        let (held_tx, held) = oneshot::channel::<()>();
        let (release, release_rx) = oneshot::channel::<()>();
        let holder_app = external_app.clone();
        let holder = tokio::spawn(async move {
            holder_app
                .scope(async move || {
                    with_admin_context(async move || {
                        db::query!("SELECT id FROM accounts WHERE id IN ({first}, {second}) FOR NO KEY UPDATE")
                            .statement()
                            .await?;
                        let _ = held_tx.send(());
                        let _ = release_rx.await;
                        Ok(())
                    })
                    .await
                })
                .await
        });
        held.await
            .map_err(|_| laravel::Error::msg("the rows were never held"))?;

        let moves = [("First", first, second), ("Second", second, first)].map(|(name, id, parent)| {
            tokio::spawn(put_under(
                external_app.clone(),
                owner.clone(),
                "two-moves",
                name,
                id,
                parent,
            ))
        });
        wait_for_blocked_sessions(&external_app, 2).await?;
        let _ = release.send(());
        holder.await.map_err(|error| laravel::Error::msg(error.to_string()))??;

        let mut statuses = Vec::new();
        for handle in moves {
            statuses.push(handle.await.map_err(|error| laravel::Error::msg(error.to_string()))?);
        }
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 422]);
        Ok(())
    }
    .await;
    drop(external_app);
    external_database::drop_database(database).await?;
    result
}

async fn set_active(app: &Application, owner: &User, slug: &str, id: Uuid, is_active: bool) -> (u16, Value) {
    let resp = app
        .put(format!("/w/{slug}/accounts/{id}/active"))
        .acting_as(owner)
        .json(json!({ "is_active": is_active }))
        .await;
    (resp.status().as_u16(), resp.json())
}

async fn listed(app: &Application, owner: &User, slug: &str, id: Uuid) -> Value {
    let resp = app.get(format!("/w/{slug}/accounts")).acting_as(owner).await;
    resp.assert_status(200);
    resp.json()["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|a| id_of(a) == id)
        .expect("listed account")
        .clone()
}

async fn account_numbered(app: &Application, owner: &User, slug: &str, number: &str) -> Value {
    let resp = app.get(format!("/w/{slug}/accounts")).acting_as(owner).await;
    resp.json()["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|a| a["account_number"] == number)
        .expect("numbered account")
        .clone()
}

async fn post_expense(app: &Application, owner: &User, slug: &str, account: Uuid) {
    let bank = id_of(&account_numbered(app, owner, slug, "10200").await);
    app.post(format!("/w/{slug}/transactions"))
        .acting_as(owner)
        .json(json!({
            "entry_date": "2026-12-05",
            "transaction_type": "journal",
            "description": "Power bill",
            "post": true,
            "lines": [
                { "account_id": account.to_string(), "debit": "500.00" },
                { "account_id": bank.to_string(), "credit": "500.00" }
            ]
        }))
        .await
        .assert_status(201);
}

#[laravel::test]
async fn a_deactivated_account_can_be_made_active_again(app: Application) -> laravel::Result<()> {
    let slug = "activate-again";
    let (owner, _) = workspace(&app, slug).await?;
    let parent = id_of(&account_numbered(&app, &owner, slug, "60400").await);
    let account = json!({
        "parent_id": parent.to_string(),
        "account_number": "60410",
        "name": "Power",
        "account_type": "expense",
        "subtype": "utilities",
        "description": "Meralco",
        "bir_income_category": "utilities_expense",
        "vat_classification": "vatable",
        "default_atc_code": "WC158"
    });
    let id = id_of(&add_account(&app, &owner, slug, account).await);
    let without_change = |mut account: Value| {
        account.as_object_mut().expect("account").remove("updated_at");
        account
    };
    let before = without_change(listed(&app, &owner, slug, id).await);

    for (is_active, stored) in [(false, false), (true, true)] {
        app.put(format!("/w/{slug}/accounts/{id}/active"))
            .acting_as(&owner)
            .header("X-Inertia", "true")
            .header("X-Requested-With", "XMLHttpRequest")
            .json(json!({ "is_active": is_active }))
            .await
            .assert_status(303);
        assert_eq!(listed(&app, &owner, slug, id).await["is_active"], stored);
    }

    assert_eq!(without_change(listed(&app, &owner, slug, id).await), before);
    assert_eq!(before["has_transactions"], false);
    post_expense(&app, &owner, slug, id).await;
    assert_eq!(listed(&app, &owner, slug, id).await["has_transactions"], true);
    Ok(())
}

#[laravel::test]
async fn accounts_that_the_books_need_stay_active(app: Application) -> laravel::Result<()> {
    let slug = "stay-active";
    let (owner, ws_id) = workspace(&app, slug).await?;
    let system = id_of(&account_numbered(&app, &owner, slug, "21300").await);
    let mapped = id_of(&account_numbered(&app, &owner, slug, "10200").await);
    let savings = json!({ "name": "Savings", "account_type": "asset", "account_number": "10210" });
    let savings = id_of(&add_account(&app, &owner, slug, savings).await);
    let bank = app
        .post(format!("/w/{slug}/financial-accounts"))
        .acting_as(&owner)
        .json(json!({ "account_id": savings.to_string(), "name": "BPI Savings", "account_kind": "bank" }))
        .await;
    bank.assert_status(201);

    for id in [system, mapped, savings] {
        assert_eq!(set_active(&app, &owner, slug, id, false).await.0, 422);
        app.delete(format!("/w/{slug}/accounts/{id}"))
            .acting_as(&owner)
            .await
            .assert_status(422);
        assert_eq!(listed(&app, &owner, slug, id).await["is_active"], true);
    }
    let (_, refused) = set_active(&app, &owner, slug, savings, false).await;
    assert!(
        refused
            .to_string()
            .contains("The financial account 'BPI Savings' uses this account, so it stays active"),
        "{refused}"
    );

    with_admin_context(async move || {
        db::query!("UPDATE financial_accounts SET is_active = FALSE WHERE workspace_id = {ws_id}")
            .update()
            .await
    })
    .await?;
    assert_eq!(set_active(&app, &owner, slug, savings, false).await.0, 200);
    Ok(())
}

#[laravel::test]
async fn activating_an_account_needs_the_right_to_manage_accounts(app: Application) -> laravel::Result<()> {
    let slug = "activate-rights";
    let (owner, ws_id) = workspace(&app, slug).await?;
    let (stranger, _) = workspace(&app, "activate-stranger").await?;
    let id = id_of(&account_numbered(&app, &owner, slug, "60200").await);
    let missing = laravel::str::uuid();
    assert_eq!(set_active(&app, &owner, slug, missing, true).await.0, 404);
    assert_eq!(set_active(&app, &stranger, "activate-stranger", id, false).await.0, 404);

    let (member_id, viewer_id) = (laravel::str::uuid(), stranger.id as i64);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {viewer_id}, 'viewer')"
        )
        .insert()
        .await
    })
    .await?;
    assert_eq!(set_active(&app, &stranger, slug, id, false).await.0, 403);
    assert_eq!(listed(&app, &owner, slug, id).await["is_active"], true);
    Ok(())
}

/// Writes a chain in which each account is the parent of the next one.
async fn write_chain(ws_id: Uuid, first_number: i64, length: i64) -> laravel::Result<Vec<Uuid>> {
    let ids: Vec<Uuid> = (0..length).map(|_| laravel::str::uuid()).collect();
    let chain = ids.clone();
    with_admin_context(async move || {
        let mut parent: Option<Uuid> = None;
        for (id, number) in chain.into_iter().zip(first_number..) {
            let number = number.to_string();
            db::query!(
                "INSERT INTO accounts (id, workspace_id, parent_id, account_number, name, account_type, normal_balance)
                 VALUES ({id}, {ws_id}, {parent}, {number}, {number}, 'expense', 'debit')"
            )
            .insert()
            .await?;
            parent = Some(id);
        }
        Ok(())
    })
    .await?;
    Ok(ids)
}

async fn save(app: &Application, owner: &User, slug: &str, id: Uuid, name: &str, parent: Option<Uuid>) -> u16 {
    app.put(format!("/w/{slug}/accounts/{id}"))
        .acting_as(owner)
        .json(json!({ "name": name, "parent_id": parent.map(|p| p.to_string()) }))
        .await
        .status()
        .as_u16()
}

#[laravel::test]
async fn a_moved_account_takes_its_children_into_the_depth_limit(app: Application) -> laravel::Result<()> {
    let slug = "chart-depth";
    let (owner, ws_id) = workspace(&app, slug).await?;
    let first = write_chain(ws_id, 90000, 10).await?;
    let second = write_chain(ws_id, 91000, 10).await?;

    assert_eq!(
        save(&app, &owner, slug, second[0], "Too deep", Some(first[9])).await,
        422
    );
    assert_eq!(
        save(&app, &owner, slug, second[0], "Too deep", Some(first[1])).await,
        422
    );
    assert_eq!(
        save(&app, &owner, slug, second[0], "At the limit", Some(first[0])).await,
        200
    );
    assert_eq!(save(&app, &owner, slug, second[0], "Top again", None).await, 200);
    assert_eq!(
        save(&app, &owner, slug, second[9], "Without children", Some(first[9])).await,
        200
    );
    Ok(())
}

#[laravel::test]
async fn a_move_takes_an_account_out_of_a_loop(app: Application) -> laravel::Result<()> {
    let slug = "chart-loop";
    let (owner, ws_id) = workspace(&app, slug).await?;
    let pair = write_chain(ws_id, 90000, 2).await?;
    let top = write_chain(ws_id, 91000, 1).await?[0];
    let (first, second) = (pair[0], pair[1]);
    with_admin_context(async move || {
        db::query!("UPDATE accounts SET parent_id = {second} WHERE id = {first}")
            .update()
            .await
    })
    .await?;

    assert_eq!(save(&app, &owner, slug, first, "Moved", Some(top)).await, 200);
    assert_eq!(listed(&app, &owner, slug, first).await["parent_id"], top.to_string());
    assert_eq!(save(&app, &owner, slug, top, "Top", Some(second)).await, 422);
    Ok(())
}

#[laravel::test]
async fn an_account_below_the_depth_limit_can_be_renamed(app: Application) -> laravel::Result<()> {
    let slug = "chart-rename";
    let (owner, ws_id) = workspace(&app, slug).await?;
    let chain = write_chain(ws_id, 90000, 15).await?;

    assert_eq!(
        save(&app, &owner, slug, chain[14], "Renamed", Some(chain[13])).await,
        200
    );
    assert_eq!(listed(&app, &owner, slug, chain[14]).await["name"], "Renamed");
    Ok(())
}

#[laravel::test]
async fn an_account_with_vat_cannot_be_vat_exempt(app: Application) -> laravel::Result<()> {
    let slug = "vat-labels";
    let (owner, _) = workspace(&app, slug).await?;
    let fx_gain = account_numbered(&app, &owner, slug, "70100").await;
    let sales = account_numbered(&app, &owner, slug, "40200").await;

    for vat in ["vatable", "zero_rated"] {
        let labels = json!({
            "name": "Contradiction",
            "account_number": "49000",
            "account_type": "revenue",
            "vat_classification": vat,
            "is_vat_exempt": true
        });
        app.post(format!("/w/{slug}/accounts"))
            .acting_as(&owner)
            .json(labels.clone())
            .await
            .assert_status(422);
        app.put(format!("/w/{slug}/accounts/{}", id_of(&sales)))
            .acting_as(&owner)
            .json(labels.clone())
            .await
            .assert_status(422);
        let import = app
            .post(format!("/w/{slug}/accounts/import"))
            .acting_as(&owner)
            .json(json!({ "rows": [labels] }))
            .await;
        import.assert_status(422);
        assert!(import.json().to_string().contains("Row 1"));
    }

    assert_eq!(
        (&fx_gain["vat_classification"], &fx_gain["is_vat_exempt"]),
        (&json!("non_vat"), &json!(true))
    );
    app.put(format!("/w/{slug}/accounts/{}", id_of(&fx_gain)))
        .acting_as(&owner)
        .json(fx_gain)
        .await
        .assert_status(200);
    Ok(())
}

#[laravel::test]
async fn an_account_with_transactions_is_deactivated_and_not_deleted(app: Application) -> laravel::Result<()> {
    let slug = "used-account";
    let (owner, _) = workspace(&app, slug).await?;
    let used = json!({ "name": "Power", "account_type": "expense", "account_number": "60410" });
    let used = id_of(&add_account(&app, &owner, slug, used).await);
    let unused = json!({ "name": "Water", "account_type": "expense", "account_number": "60420" });
    let unused = id_of(&add_account(&app, &owner, slug, unused).await);
    post_expense(&app, &owner, slug, used).await;

    // The bank account of the entry must stay active, so its reason is another one.
    let bank = id_of(&account_numbered(&app, &owner, slug, "10200").await);
    for (id, reason) in [(used, "deactivate it instead"), (bank, "category mappings")] {
        let refused = app.delete(format!("/w/{slug}/accounts/{id}")).acting_as(&owner).await;
        refused.assert_status(422);
        let body = refused.json().to_string();
        assert!(body.contains(reason), "{body}");
        assert_eq!(listed(&app, &owner, slug, id).await["is_active"], true);
    }
    app.delete(format!("/w/{slug}/accounts/{unused}"))
        .acting_as(&owner)
        .await
        .assert_status(200);

    assert_eq!(set_active(&app, &owner, slug, used, false).await.0, 200);
    assert_eq!(set_active(&app, &owner, slug, used, true).await.0, 200);
    Ok(())
}

#[laravel::test]
async fn subtypes_are_stored_in_one_spelling(app: Application) -> laravel::Result<()> {
    let slug = "subtype-spelling";
    let (owner, _) = workspace(&app, slug).await?;
    let body = |subtype: &str| json!({ "name": "Wallet", "account_type": "asset", "subtype": subtype });
    let created = add_account(&app, &owner, slug, body(" Bank ")).await;
    assert_eq!(created["subtype"], "bank");
    assert_eq!(
        add_account(&app, &owner, slug, body("  ")).await["subtype"],
        Value::Null
    );

    let updated = app
        .put(format!("/w/{slug}/accounts/{}", id_of(&created)))
        .acting_as(&owner)
        .json(body("Bank-Accounts"))
        .await;
    updated.assert_status(200);
    assert_eq!(updated.json()["account"]["subtype"], "bank_accounts");

    let mut row = body("Money  Market");
    row["account_number"] = json!("10990");
    let imported = app
        .post(format!("/w/{slug}/accounts/import"))
        .acting_as(&owner)
        .json(json!({ "rows": [row] }))
        .await;
    imported.assert_status(201);
    assert_eq!(imported.json()["accounts"][0]["subtype"], "money_market");
    Ok(())
}

#[laravel::test]
async fn accounts_do_not_change_while_a_migration_freezes_the_business(app: Application) -> laravel::Result<()> {
    let slug = "frozen-accounts";
    let (owner, ws_id) = workspace(&app, slug).await?;
    let soap = json!({ "name": "Soap", "account_type": "expense", "account_number": "60950" });
    let soap_id = id_of(&add_account(&app, &owner, slug, soap.clone()).await);
    let mapping: Option<Uuid> = db::query!("SELECT id FROM category_mappings WHERE workspace_id = {ws_id} LIMIT 1")
        .scalar()
        .await?;
    let mapping = mapping.expect("a mapping of the preset");
    set_migration_state(ws_id, "migration_trial", None).await?;

    let target = json!({ "account_id": soap_id });
    let targets = json!({ "mappings": [{ "id": mapping, "account_id": soap_id }] });
    let account = format!("accounts/{soap_id}");
    let active = format!("{account}/active");
    for (method, path, body) in [
        ("POST", "accounts", soap.clone()),
        ("POST", "accounts/import", json!({ "rows": [soap.clone()] })),
        (
            "POST",
            "accounts/presets/apply",
            json!({ "preset_id": "philippines_smb" }),
        ),
        ("PUT", &account, soap),
        ("PUT", &active, json!({ "is_active": false })),
        ("PUT", &active, json!({ "is_active": true })),
        ("DELETE", &account, json!({})),
        ("PUT", &format!("category-mappings/{mapping}"), target),
        ("PUT", "category-mappings", targets),
    ] {
        let url = format!("/w/{slug}/{path}");
        let request = match method {
            "POST" => app.post(url),
            "PUT" => app.put(url),
            _ => app.delete(url),
        };
        let refused = request.acting_as(&owner).json(body).await;
        assert_eq!(refused.status(), 409, "{method} {path}: {}", refused.text());
        let message = refused.json()["message"].to_string();
        assert!(message.contains("hard-blocked"), "{method} {path}: {message}");
    }
    Ok(())
}
