use app::accounting::expected_account_type_for_mapping;
use app::events::AccountUpdated;
use app::models::{User, WorkspaceRole};
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::event;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

async fn make_user(name: &str, email: &str) -> laravel::Result<User> {
    let pw = Password::from("CoaTestPass!2026");
    create!(User {
        name,
        email,
        email_verified_at: laravel::now(),
        password: &pw,
    })
    .await
}

async fn add_member(ws_id: Uuid, user: &User, role: WorkspaceRole) -> laravel::Result<()> {
    let member_id = str::uuid();
    let uid = user.id as i64;
    let role_str = role.as_str().to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({member_id}, {ws_id}, {uid}, {role_str})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

async fn create_workspace(app: &Application, owner: &User, name: &str, slug: &str, ccy: &str) -> Uuid {
    let resp = app
        .post("/workspaces")
        .acting_as(owner)
        .json(json!({
            "name": name,
            "slug": slug,
            "functional_currency": ccy,
            "timezone": "Asia/Manila"
        }))
        .await;
    resp.assert_status(201);
    let preset = if ccy == "PHP" {
        "philippines_smb"
    } else {
        "general_small_business"
    };
    assert_list_is_complete(app, owner, slug, preset, "renumber").await;
    resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap()
}

#[laravel::test]
async fn accounts_presets_and_import_enforce_manage_coa_rbac(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner COA", "owner-coa-rbac@example.com").await?;
    let admin = make_user("Admin COA", "admin-coa-rbac@example.com").await?;
    let accountant = make_user("Accountant COA", "acct-coa-rbac@example.com").await?;
    let bookkeeper = make_user("Bookkeeper COA", "bk-coa-rbac@example.com").await?;
    let viewer = make_user("Viewer COA", "viewer-coa-rbac@example.com").await?;

    let ws_id = create_workspace(&app, &owner, "RBAC COA Co", "rbac-coa-co", "PHP").await;
    add_member(ws_id, &admin, WorkspaceRole::Admin).await?;
    add_member(ws_id, &accountant, WorkspaceRole::Accountant).await?;
    add_member(ws_id, &bookkeeper, WorkspaceRole::Bookkeeper).await?;
    add_member(ws_id, &viewer, WorkspaceRole::Viewer).await?;

    for denied in [&bookkeeper, &viewer] {
        app.get("/w/rbac-coa-co/accounts/presets")
            .acting_as(denied)
            .await
            .assert_status(403);

        app.post("/w/rbac-coa-co/accounts/presets/preview")
            .acting_as(denied)
            .json(json!({ "preset_id": "philippines_smb" }))
            .await
            .assert_status(403);

        app.post("/w/rbac-coa-co/accounts/presets/apply")
            .acting_as(denied)
            .json(json!({ "preset_id": "philippines_smb" }))
            .await
            .assert_status(403);

        app.post("/w/rbac-coa-co/accounts/import")
            .acting_as(denied)
            .json(json!({
                "rows": [{
                    "name": "Denied Expense",
                    "account_number": "69100",
                    "account_type": "expense"
                }]
            }))
            .await
            .assert_status(403);
    }

    for allowed in [&owner, &admin, &accountant] {
        let cat = app.get("/w/rbac-coa-co/accounts/presets").acting_as(allowed).await;
        cat.assert_status(200);
        let body: Value = cat.json();
        assert_eq!(body["recommended_preset_id"], "philippines_smb");
        assert_eq!(body["presets"].as_array().unwrap().len(), 4);
    }

    Ok(())
}

#[laravel::test]
async fn a_non_vat_workspace_starts_with_non_vat_sales(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner Non VAT", "owner-non-vat@example.com").await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Non VAT Co", "slug": "non-vat-co", "coa_preset": "philippines_smb_non_vat" }))
        .await
        .assert_status(201);
    assert_list_is_complete(&app, &owner, "non-vat-co", "philippines_smb_non_vat", "renumber").await;

    let (wrong, tax_codes): (i64, i64) = with_admin_context(async move || {
        let wrong: Option<i64> = db::query!(
            "SELECT COUNT(*) FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
             WHERE w.slug = 'non-vat-co' AND a.account_number IN ('40100', '40200')
               AND (a.vat_classification, a.default_atc_code) IS DISTINCT FROM ('non_vat', 'PT010')"
        )
        .scalar()
        .await?;
        let tax_codes: Option<i64> = db::query!(
            "SELECT COUNT(*) FROM tax_codes t JOIN workspaces w ON w.id = t.workspace_id
             WHERE w.slug = 'non-vat-co' AND (t.tax_type = 'vat' OR t.code = 'NON-VAT-3')"
        )
        .scalar()
        .await?;
        Ok((wrong.unwrap_or(-1), tax_codes.unwrap_or(0)))
    })
    .await?;
    assert_eq!(wrong, 0);
    assert_eq!(tax_codes, 1, "only the 3% code, and no VAT code");

    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET name = 'Prepaid rent', subtype = 'prepaid_expenses' WHERE account_number = '12200'
               AND workspace_id = (SELECT id FROM workspaces WHERE slug = 'non-vat-co')"
        )
        .update()
        .await
    })
    .await?;
    let preview: Value = app
        .post("/w/non-vat-co/accounts/presets/preview")
        .acting_as(&owner)
        .json(json!({ "preset_id": "philippines_smb" }))
        .await
        .json();
    let warnings = preview["warnings"].as_array().expect("warnings");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.as_str().is_some_and(|w| w.contains("keeps its VAT label")))
            .count(),
        2,
        "{preview}"
    );
    assert!(
        warns_about(
            &preview,
            "Percentage Tax Withheld (Form 2307) is left out: 12200 is used by Prepaid rent."
        ),
        "{preview}"
    );

    let preview: Value = app
        .post("/w/non-vat-co/accounts/presets/preview")
        .acting_as(&owner)
        .json(json!({ "preset_id": "philippines_smb_8_percent" }))
        .await
        .json();
    let warnings = preview["warnings"].to_string();
    assert_eq!(warnings.matches("keeps the 3% tax code").count(), 2, "{preview}");

    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Eight Co", "slug": "eight-co", "coa_preset": "philippines_smb_8_percent" }))
        .await
        .assert_status(201);
    let percentage_tax: Option<i64> = with_admin_context(async move || {
        db::query!(
            "SELECT (SELECT COUNT(*) FROM accounts a WHERE a.workspace_id = w.id
                       AND (a.default_atc_code IS NOT NULL OR (a.account_type = 'revenue' AND a.vat_classification = 'vatable')))
                  + (SELECT COUNT(*) FROM tax_codes t WHERE t.workspace_id = w.id AND t.tax_type IN ('vat', 'percentage'))
             FROM workspaces w WHERE w.slug = 'eight-co'"
        )
        .scalar()
        .await
    })
    .await?;
    assert_eq!(percentage_tax, Some(0));
    Ok(())
}

#[laravel::test]
async fn accounts_presets_preview_conflict_renumber_plan_hash_and_apply(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner Preset", "owner-preset@example.com").await?;
    let ws_id = create_workspace(&app, &owner, "Preset Co", "preset-co", "USD").await;

    // Clear auto-seeded accounts & mappings so we can test fresh preview + conflict handling.
    with_admin_context(async move || {
        db::query!("DELETE FROM category_mappings WHERE workspace_id = {ws_id}")
            .delete()
            .await?;
        db::query!("DELETE FROM tax_codes WHERE workspace_id = {ws_id}")
            .delete()
            .await?;
        db::query!("DELETE FROM accounts WHERE workspace_id = {ws_id}")
            .delete()
            .await?;
        db::query!("UPDATE workspaces SET coa_preset = NULL, country_code = 'PH' WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;

    // Create a conflicting account using preset number "10100" (preset expects asset) with type expense,
    // plus a same-type account "10200" with another name and no subtype, which the preset does not use.
    app.post("/w/preset-co/accounts")
        .acting_as(&owner)
        .json(json!({
            "account_number": "10100",
            "name": "Legacy Expense Bucket",
            "account_type": "expense"
        }))
        .await
        .assert_status(201);

    app.post("/w/preset-co/accounts")
        .acting_as(&owner)
        .json(json!({
            "account_number": "10200",
            "name": "Primary Checking",
            "account_type": "asset"
        }))
        .await
        .assert_status(201);

    // Unknown preset returns 422
    app.post("/w/preset-co/accounts/presets/preview")
        .acting_as(&owner)
        .json(json!({ "preset_id": "nonexistent_preset" }))
        .await
        .assert_status(422);

    // Preview philippines_smb with renumber on conflict
    let preview_resp = app
        .post("/w/preset-co/accounts/presets/preview")
        .acting_as(&owner)
        .json(json!({
            "preset_id": "philippines_smb",
            "options": { "on_conflict": "renumber" }
        }))
        .await;
    preview_resp.assert_status(200);
    let preview: Value = preview_resp.json();
    assert_eq!(preview["preset_id"], "philippines_smb");
    assert_eq!(preview["is_noop"], false);
    assert_eq!(preview["conflicts"].as_array().unwrap().len(), 1);
    assert_eq!(preview["conflicts"][0]["account_number"], "10100");
    assert_eq!(preview["conflicts"][0]["existing_account_type"], "expense");
    assert_eq!(preview["conflicts"][0]["preset_account_type"], "asset");
    assert_eq!(preview["will_reuse"].as_array().unwrap().len(), 0);
    assert_eq!(preview["will_fill_subtype"].as_array().unwrap().len(), 0);
    assert!(warns_about(&preview, "Primary Checking (10200)"), "{preview}");
    assert!(
        preview["will_create"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["renumbered_from"] == "10100" && c["account_number"] != "10100")
    );
    let plan_hash = preview["plan_hash"].as_str().unwrap().to_string();
    assert!(!plan_hash.is_empty());

    // Without renumbering, the template has no account for the mapping of the conflicting number.
    let skipping: Value = app
        .post("/w/preset-co/accounts/presets/preview")
        .acting_as(&owner)
        .json(json!({ "preset_id": "philippines_smb", "options": { "on_conflict": "skip" } }))
        .await
        .json();
    assert!(
        warns_about(&skipping, "core:default_cash because account 10100 was skipped"),
        "{skipping}"
    );

    // Mismatched expected_plan_hash returns 409 Conflict
    app.post("/w/preset-co/accounts/presets/apply")
        .acting_as(&owner)
        .json(json!({
            "preset_id": "philippines_smb",
            "expected_plan_hash": "deadbeef",
            "options": { "on_conflict": "renumber" }
        }))
        .await
        .assert_status(409);

    // Apply with valid plan_hash (JSON response)
    let apply_resp = app
        .post("/w/preset-co/accounts/presets/apply")
        .acting_as(&owner)
        .json(json!({
            "preset_id": "philippines_smb",
            "expected_plan_hash": plan_hash,
            "options": { "on_conflict": "renumber" }
        }))
        .await;
    apply_resp.assert_status(200);
    let applied: Value = apply_resp.json();
    assert_eq!(
        applied["created"].as_u64().unwrap(),
        preview["will_create"].as_array().unwrap().len() as u64
    );
    assert_eq!(
        applied["mappings_written"].as_u64().unwrap(),
        preview["will_map"].as_array().unwrap().len() as u64
    );
    assert_list_is_complete(&app, &owner, "preset-co", "philippines_smb", "renumber").await;

    // Re-previewing the same preset is now a no-op (existing conflict account 10100 remains untouched,
    // and the renumbered Cash on Hand matches by name+type!).
    let noop_preview = app
        .post("/w/preset-co/accounts/presets/preview")
        .acting_as(&owner)
        .json(json!({
            "preset_id": "philippines_smb",
            "options": { "on_conflict": "renumber" }
        }))
        .await;
    noop_preview.assert_status(200);
    let noop_body: Value = noop_preview.json();
    assert_eq!(noop_body["is_noop"], true);
    assert_eq!(noop_body["will_create"].as_array().unwrap().len(), 0);
    assert_eq!(noop_body["will_map"].as_array().unwrap().len(), 0);
    assert_eq!(noop_body["will_fill_subtype"].as_array().unwrap().len(), 0);

    // Applying philippines_smb also seeds PH BIR tax codes on non-PHP workspaces
    let tax_code_count: i64 = with_admin_context(async move || {
        let cnt: i64 = db::query!("SELECT COUNT(*) FROM tax_codes WHERE workspace_id = {ws_id}")
            .scalar()
            .await?
            .unwrap_or(0);
        Ok(cnt)
    })
    .await?;
    assert!(tax_code_count > 0);

    // X-Inertia apply returns 303 See Other -> /w/{slug}/accounts
    let inertia_apply = app
        .post("/w/preset-co/accounts/presets/apply")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .json(json!({
            "preset_id": "general_small_business",
            "options": { "on_conflict": "skip" }
        }))
        .await;
    inertia_apply.assert_status(303);
    assert_eq!(inertia_apply.header("location"), Some("/w/preset-co/accounts"));
    assert_list_is_complete(&app, &owner, "preset-co", "general_small_business", "skip").await;
    let again: Value = app
        .post("/w/preset-co/accounts/presets/preview")
        .acting_as(&owner)
        .json(json!({ "preset_id": "general_small_business", "options": { "on_conflict": "skip" } }))
        .await
        .json();
    assert_eq!(again["is_noop"], true, "{again}");

    Ok(())
}

#[laravel::test]
async fn accounts_import_is_atomic_and_matches_single_account_validation(app: Application) -> laravel::Result<()> {
    let owner = make_user("Owner Import", "owner-import@example.com").await?;
    let ws_id = create_workspace(&app, &owner, "Import Co", "import-co", "PHP").await;

    let count_accounts = async || -> laravel::Result<i64> {
        with_admin_context(async move || {
            let cnt: i64 = db::query!("SELECT COUNT(*) FROM accounts WHERE workspace_id = {ws_id}")
                .scalar()
                .await?
                .unwrap_or(0);
            Ok(cnt)
        })
        .await
    };

    let initial_count = count_accounts().await?;

    // Empty rows -> 422
    app.post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .json(json!({ "rows": [] }))
        .await
        .assert_status(422);

    // Invalid account_type on row 2 -> entire batch rolls back (0 rows added)
    app.post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .json(json!({
            "rows": [
                {
                    "name": "Should Roll Back 1",
                    "account_number": "68100",
                    "account_type": "expense"
                },
                {
                    "name": "Bad Type Row",
                    "account_number": "68200",
                    "account_type": "imaginary_type"
                }
            ]
        }))
        .await
        .assert_status(422);
    assert_eq!(count_accounts().await?, initial_count);

    // Missing account_number -> 422, 0 rows added
    app.post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .json(json!({
            "rows": [
                {
                    "name": "Should Roll Back 2",
                    "account_number": "68101",
                    "account_type": "expense"
                },
                {
                    "name": "No Number Row",
                    "account_type": "expense"
                }
            ]
        }))
        .await
        .assert_status(422);
    assert_eq!(count_accounts().await?, initial_count);

    // Duplicate account_number within batch -> 422, 0 rows added
    app.post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .json(json!({
            "rows": [
                {
                    "name": "Dup One",
                    "account_number": "68300",
                    "account_type": "expense"
                },
                {
                    "name": "Dup Two",
                    "account_number": "68300",
                    "account_type": "expense"
                }
            ]
        }))
        .await
        .assert_status(422);
    assert_eq!(count_accounts().await?, initial_count);

    // Mismatched parent account_type (existing 10100 is asset, child is expense) -> 422, 0 rows added
    app.post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .json(json!({
            "rows": [
                {
                    "name": "Valid Sibling",
                    "account_number": "68400",
                    "account_type": "expense"
                },
                {
                    "name": "Mismatched Parent Child",
                    "account_number": "68401",
                    "parent_account_number": "10100",
                    "account_type": "expense"
                }
            ]
        }))
        .await
        .assert_status(422);
    assert_eq!(count_accounts().await?, initial_count);

    // Valid atomic import with in-batch parent/child (child listed before parent!) + deactivated status
    let ok_resp = app
        .post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .json(json!({
            "rows": [
                {
                    "name": "Cloud Hosting Child",
                    "account_number": "68501",
                    "parent_account_number": "68500",
                    "account_type": "expense",
                    "status": "active",
                    "description": "Monthly cloud bills"
                },
                {
                    "name": "Infrastructure Parent",
                    "account_number": "68500",
                    "account_type": "expense",
                    "status": "active"
                },
                {
                    "name": "Legacy Archived Expense",
                    "account_number": "68502",
                    "account_type": "expense",
                    "status": "deactivated"
                }
            ]
        }))
        .await;
    ok_resp.assert_status(201);
    let ok_body: Value = ok_resp.json();
    assert_eq!(ok_body["imported"], 3);
    assert_eq!(ok_body["skipped"], 0);
    assert_eq!(ok_body["failed"], 0);
    assert_eq!(count_accounts().await?, initial_count + 3);

    let accounts = ok_body["accounts"].as_array().unwrap();
    let parent = accounts.iter().find(|a| a["account_number"] == "68500").unwrap();
    let child = accounts.iter().find(|a| a["account_number"] == "68501").unwrap();
    let archived = accounts.iter().find(|a| a["account_number"] == "68502").unwrap();
    assert_eq!(child["parent_id"], parent["id"]);
    assert_eq!(archived["is_active"], false);

    // X-Inertia import returns 303 See Other -> /w/{slug}/accounts
    let inertia_import = app
        .post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .json(json!({
            "rows": [
                {
                    "name": "Inertia Imported Expense",
                    "account_number": "68600",
                    "account_type": "expense"
                }
            ]
        }))
        .await;
    inertia_import.assert_status(303);
    assert_eq!(inertia_import.header("location"), Some("/w/import-co/accounts"));
    assert_eq!(count_accounts().await?, initial_count + 4);

    // Ambiguous parent_name (two accounts with same name + type) -> 422, 0 rows added
    app.post("/w/import-co/accounts/import")
        .acting_as(&owner)
        .json(json!({
            "rows": [
                {
                    "name": "Duplicate Parent Name",
                    "account_number": "68701",
                    "account_type": "expense"
                },
                {
                    "name": "Duplicate Parent Name",
                    "account_number": "68702",
                    "account_type": "expense"
                },
                {
                    "name": "Ambiguous Child",
                    "account_number": "68703",
                    "parent_name": "Duplicate Parent Name",
                    "account_type": "expense"
                }
            ]
        }))
        .await
        .assert_status(422);
    assert_eq!(count_accounts().await?, initial_count + 4);

    Ok(())
}

async fn blank_workspace(app: &Application, slug: &str) -> laravel::Result<User> {
    let owner = make_user("Template Owner", &format!("{slug}@example.com")).await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": slug, "slug": slug, "country_code": "PH", "blank_for_migration": true }))
        .await
        .assert_status(201);
    Ok(owner)
}

async fn import_rows(app: &Application, owner: &User, slug: &str, rows: Value) -> Value {
    let resp = app
        .post(format!("/w/{slug}/accounts/import"))
        .acting_as(owner)
        .json(json!({ "rows": rows }))
        .await;
    resp.assert_status(201);
    resp.json()["accounts"].clone()
}

async fn preview_preset(app: &Application, owner: &User, slug: &str, preset: &str) -> Value {
    let resp = app
        .post(format!("/w/{slug}/accounts/presets/preview"))
        .acting_as(owner)
        .json(json!({ "preset_id": preset }))
        .await;
    resp.assert_status(200);
    resp.json()
}

/// Checks that applying the same list again adds nothing, and that its preview stays the same.
async fn assert_list_is_complete(app: &Application, owner: &User, slug: &str, preset: &str, on_conflict: &str) {
    let post = async |action: &str| {
        let resp = app
            .post(format!("/w/{slug}/accounts/presets/{action}"))
            .acting_as(owner)
            .json(json!({ "preset_id": preset, "options": { "on_conflict": on_conflict } }))
            .await;
        resp.assert_status(200);
        resp.json()
    };
    let second = post("preview").await;
    for key in [
        "will_create",
        "will_fill_subtype",
        "will_map",
        "will_add_tax_codes",
        "will_link_tax_codes",
    ] {
        assert_eq!(second[key], json!([]), "{slug} {preset} {on_conflict} {key}: {second}");
    }
    assert_eq!(second["is_noop"], true, "{slug} {preset} {on_conflict}: {second}");
    post("apply").await;
    assert_eq!(post("preview").await, second, "{slug} {preset} {on_conflict}");
}

/// Applies the list and checks that a second time has nothing left to do.
async fn apply_preset(app: &Application, owner: &User, slug: &str, preview: &Value) -> Value {
    let resp = app
        .post(format!("/w/{slug}/accounts/presets/apply"))
        .acting_as(owner)
        .json(json!({ "preset_id": preview["preset_id"], "expected_plan_hash": preview["plan_hash"] }))
        .await;
    resp.assert_status(200);
    let preset = preview["preset_id"].as_str().expect("preset");
    assert_list_is_complete(app, owner, slug, preset, "renumber").await;
    resp.json()
}

fn planned_mappings(preview: &Value) -> Vec<&str> {
    preview["will_map"]
        .as_array()
        .expect("will_map")
        .iter()
        .map(|m| m["source_key"].as_str().expect("source_key"))
        .collect()
}

fn warns_about(preview: &Value, text: &str) -> bool {
    preview["warnings"]
        .as_array()
        .expect("warnings")
        .iter()
        .any(|w| w.as_str().is_some_and(|w| w.contains(text)))
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_template_uses_an_account_without_a_subtype_only_when_the_name_matches(
    app: Application,
) -> laravel::Result<()> {
    let slug = "template-names";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Land", "account_number": "10100", "account_type": "asset" },
        { "name": "cash in bank", "account_number": "10200", "account_type": "asset" },
        { "name": "Equipment", "account_number": "11000", "account_type": "asset" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let preview = preview_preset(&app, &owner, slug, "general_small_business").await;
    assert_eq!(
        preview["will_fill_subtype"],
        json!([{ "name": "cash in bank", "subtype": "bank" }])
    );
    let mapped = planned_mappings(&preview);
    assert!(mapped.contains(&"default_bank"), "{preview}");
    assert!(!mapped.contains(&"default_cash"), "{preview}");
    assert!(!mapped.contains(&"accounts_receivable"), "{preview}");
    assert!(warns_about(&preview, "Land (10100)"), "{preview}");
    assert!(warns_about(&preview, "Equipment (11000)"), "{preview}");
    assert!(!warns_about(&preview, "Cannot set mapping"), "{preview}");

    apply_preset(&app, &owner, slug, &preview).await;
    let used: Option<i64> = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*) FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
             WHERE w.slug = 'template-names' AND a.name IN ('Land', 'Equipment')
               AND (a.subtype IS NOT NULL OR EXISTS (SELECT 1 FROM category_mappings m WHERE m.account_id = a.id))"
        )
        .scalar()
        .await
    })
    .await?;
    assert_eq!(used, Some(0));
    let again = preview_preset(&app, &owner, slug, "general_small_business").await;
    assert_eq!(again["is_noop"], true, "{again}");
    Ok(())
}

/// The name of the account that a tax code posts to.
async fn tax_code_account(slug: &str, code: &str) -> laravel::Result<Option<String>> {
    let (slug, code) = (slug.to_string(), code.to_string());
    let account: Option<(Option<String>,)> = with_admin_context(async move || {
        db::query!(
            "SELECT a.name
             FROM tax_codes t
             JOIN workspaces w ON w.id = t.workspace_id
             LEFT JOIN accounts a ON a.id = t.account_id
             WHERE w.slug = {slug} AND t.code = {code}"
        )
        .select_one_as()
        .await
    })
    .await?;
    Ok(account.expect("tax code").0)
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_template_links_its_tax_codes_to_the_accounts_that_it_uses(app: Application) -> laravel::Result<()> {
    let slug = "template-tax-codes";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Customer Deposits", "account_number": "21100", "account_type": "liability" },
        { "name": "Deposits Paid", "account_number": "21300", "account_type": "asset" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert!(warns_about(&preview, "Customer Deposits (21100)"), "{preview}");
    apply_preset(&app, &owner, slug, &preview).await;

    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    assert_eq!(
        tax_code_account(slug, "EWT-WC100").await?.as_deref(),
        Some("Expanded Withholding Tax Payable")
    );
    assert_eq!(
        tax_code_account(slug, "NON-VAT-3").await?.as_deref(),
        Some("Percentage Tax Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_template_maps_an_account_with_another_name_only_when_its_subtype_is_the_same_kind(
    app: Application,
) -> laravel::Result<()> {
    let slug = "template-kinds";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Land", "account_number": "10100", "account_type": "asset", "subtype": "fixed_assets" },
        { "name": "BDO Checking", "account_number": "10200", "account_type": "asset", "subtype": "bank_accounts" },
        { "name": "Customers", "account_number": "11000", "account_type": "asset", "subtype": "account_receivable" },
        { "name": "Supplies", "account_number": "12000", "account_type": "asset", "subtype": "inventory" },
        { "name": "Accounts Payable", "account_number": "20100", "account_type": "liability", "subtype": "accrued_expenses" },
        { "name": "SSS Payable", "account_number": "21200", "account_type": "liability", "subtype": "payroll_liabilities" },
        { "name": "Capital", "account_number": "30100", "account_type": "equity", "subtype": "owners_equity" },
        { "name": "Product Sales", "account_number": "40100", "account_type": "revenue", "subtype": "sales_revenue" },
        { "name": "Consulting", "account_number": "40200", "account_type": "revenue", "subtype": "partner_revenue" },
        { "name": "Purchases", "account_number": "50100", "account_type": "cost_of_revenue", "subtype": "cost_of_goods" },
        { "name": "Office Costs", "account_number": "60100", "account_type": "expense", "subtype": "general_operations" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    let mapped = planned_mappings(&preview);
    for used in [
        "default_bank",
        "accounts_receivable",
        "accounts_payable",
        "owner_equity",
        "default_revenue",
        "default_cogs",
        "default_expense",
        "input_vat",
        "default_cash",
        "withholding_tax_payable",
    ] {
        assert!(mapped.contains(&used), "{used}: {preview}");
    }
    assert_eq!(
        preview["warnings"],
        json!([
            "Cash on Hand gets the number 10101: 10100 is used by Land.",
            "Supplies (12000) is not Input VAT Receivable from the template, so Input VAT Receivable gets the number 12001.",
            "Expanded Withholding Tax Payable gets the number 21201: 21200 is used by SSS Payable.",
            "Service Revenue is left out: 40200 is used by Consulting."
        ])
    );

    apply_preset(&app, &owner, slug, &preview).await;
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "core:default_cash"), Some("10101"));
    assert_eq!(mapped_number(&mappings, "tax:withholding_tax_payable"), Some("21201"));
    assert_eq!(
        tax_code_account(slug, "EWT-WC100").await?.as_deref(),
        Some("Expanded Withholding Tax Payable")
    );
    let again = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(again["is_noop"], true, "{again}");
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_template_does_not_map_to_a_deactivated_account(app: Application) -> laravel::Result<()> {
    let slug = "template-inactive";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Cash in Bank", "account_number": "10200", "account_type": "asset", "status": "deactivated" }
    ]);
    let bank = import_rows(&app, &owner, slug, rows).await[0]["id"].clone();

    let preview = preview_preset(&app, &owner, slug, "general_small_business").await;
    assert!(warns_about(&preview, "10200 Cash in Bank is deactivated"), "{preview}");
    assert!(!warns_about(&preview, "Cannot set mapping"), "{preview}");
    assert!(!planned_mappings(&preview).contains(&"default_bank"), "{preview}");

    app.put(format!("/w/{slug}/accounts/{}/active", bank.as_str().expect("id")))
        .acting_as(&owner)
        .json(json!({ "is_active": true }))
        .await
        .assert_status(200);
    let preview = preview_preset(&app, &owner, slug, "general_small_business").await;
    assert!(!warns_about(&preview, "is deactivated"), "{preview}");
    assert!(planned_mappings(&preview).contains(&"default_bank"), "{preview}");
    Ok(())
}

#[laravel::test]
async fn a_template_adds_the_tax_codes_that_the_business_does_not_have(app: Application) -> laravel::Result<()> {
    let slug = "vat-registered";
    let owner = make_user("Owner VAT", "vat-registered@example.com").await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": slug, "slug": slug, "coa_preset": "philippines_smb_non_vat" }))
        .await
        .assert_status(201);
    assert_list_is_complete(&app, &owner, slug, "philippines_smb_non_vat", "renumber").await;
    let tax_codes = |preview: &Value| -> Vec<String> {
        preview["will_add_tax_codes"]
            .as_array()
            .expect("will_add_tax_codes")
            .iter()
            .map(|t| t["code"].as_str().expect("code").to_string())
            .collect()
    };

    let current = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert_eq!(current["is_noop"], true, "{current}");
    assert_eq!(current["changes_preset"], false);

    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(preview["is_noop"], false, "{preview}");
    assert_eq!(preview["changes_preset"], true);
    assert_eq!(tax_codes(&preview), ["VAT-12", "VAT-ZERO", "VAT-EXEMPT"]);

    let applied = apply_preset(&app, &owner, slug, &preview).await;
    assert_eq!(applied["tax_codes_added"], 3);
    let stored: Option<i64> = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*) FROM tax_codes t JOIN workspaces w ON w.id = t.workspace_id
             WHERE w.slug = 'vat-registered' AND t.code IN ('VAT-12', 'VAT-ZERO', 'VAT-EXEMPT')"
        )
        .scalar()
        .await
    })
    .await?;
    assert_eq!(stored, Some(3));
    let again = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(again["is_noop"], true, "{again}");
    assert!(!warns_about(&again, "VAT-12"), "{again}");

    let back = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert_eq!(back["is_noop"], false, "{back}");
    assert!(tax_codes(&back).is_empty());
    assert!(warns_about(&back, "VAT-12, VAT-EXEMPT, VAT-ZERO"), "{back}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_import_names_the_row_number_that_was_sent(app: Application) -> laravel::Result<()> {
    let slug = "import-rows";
    let owner = blank_workspace(&app, slug).await?;
    let refused = app
        .post(format!("/w/{slug}/accounts/import"))
        .acting_as(&owner)
        .json(json!({
            "rows": [
                { "row": 7, "name": "Rent", "account_number": "60200", "account_type": "expense" },
                { "row": 9, "name": "Lease", "account_number": "60200", "account_type": "expense" }
            ]
        }))
        .await;
    refused.assert_status(422);
    let body = refused.json().to_string();
    assert!(body.contains("Row 9:"), "{body}");
    Ok(())
}

async fn workspace_with_preset(app: &Application, slug: &str, preset: &str) -> laravel::Result<User> {
    let owner = make_user("List Owner", &format!("{slug}@example.com")).await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": slug, "slug": slug, "country_code": "PH", "coa_preset": preset }))
        .await
        .assert_status(201);
    assert_list_is_complete(app, &owner, slug, preset, "renumber").await;
    Ok(owner)
}

/// The number, id, name and state of each account.
async fn stored_accounts(slug: &str) -> laravel::Result<Vec<(String, Uuid, String, bool)>> {
    let slug = slug.to_string();
    with_admin_context(async move || {
        db::query!(
            "SELECT a.account_number, a.id, a.name, a.is_active
             FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
             WHERE w.slug = {slug} ORDER BY a.account_number"
        )
        .select_as()
        .await
    })
    .await
}

/// Each mapping as "type:key", with the number of its account.
async fn stored_mappings(slug: &str) -> laravel::Result<Vec<(String, String)>> {
    let slug = slug.to_string();
    with_admin_context(async move || {
        db::query!(
            "SELECT m.mapping_type || ':' || m.source_key, a.account_number
             FROM category_mappings m
             JOIN accounts a ON a.id = m.account_id
             JOIN workspaces w ON w.id = m.workspace_id
             WHERE w.slug = {slug} ORDER BY 1"
        )
        .select_as()
        .await
    })
    .await
}

fn mapped_number<'a>(mappings: &'a [(String, String)], key: &str) -> Option<&'a str> {
    mappings
        .iter()
        .find(|(mapping, _)| mapping == key)
        .map(|(_, number)| number.as_str())
}

const VAT_ACCOUNTS: [&str; 3] = ["12000", "21100", "40300"];

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_business_without_vat_has_no_vat_accounts(app: Application) -> laravel::Result<()> {
    for (slug, blank_slug, preset) in [
        ("three-percent", "three-percent-later", "philippines_smb_non_vat"),
        ("eight-percent", "eight-percent-later", "philippines_smb_8_percent"),
    ] {
        let owner = workspace_with_preset(&app, slug, preset).await?;
        let blank_owner = blank_workspace(&app, blank_slug).await?;
        let preview = preview_preset(&app, &blank_owner, blank_slug, preset).await;
        assert_eq!(preview["warnings"], json!([]), "{preview}");
        apply_preset(&app, &blank_owner, blank_slug, &preview).await;

        let catalog: Value = app
            .get(format!("/w/{slug}/accounts/presets"))
            .acting_as(&owner)
            .await
            .json();
        let listed = catalog["presets"]
            .as_array()
            .expect("presets")
            .iter()
            .find(|p| p["id"] == preset)
            .expect("preset")["account_count"]
            .clone();

        for slug in [slug, blank_slug] {
            let accounts = stored_accounts(slug).await?;
            assert_eq!(accounts.len(), 20, "{slug}");
            assert_eq!(listed, 20, "{slug}");
            assert!(
                accounts
                    .iter()
                    .all(|(number, ..)| !VAT_ACCOUNTS.contains(&number.as_str())),
                "{slug}: {accounts:?}"
            );
            let mappings = stored_mappings(slug).await?;
            assert_eq!(mapped_number(&mappings, "tax:input_vat"), None, "{slug}");
            assert_eq!(mapped_number(&mappings, "tax:output_vat"), None, "{slug}");
            assert_eq!(
                mapped_number(&mappings, "tax:withholding_tax_payable"),
                Some("21200"),
                "{slug}"
            );
            assert_eq!(mapped_number(&mappings, "tax:cwt_receivable"), Some("12100"), "{slug}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_vat_business_keeps_its_vat_accounts(app: Application) -> laravel::Result<()> {
    let slug = "vat-accounts";
    workspace_with_preset(&app, slug, "philippines_smb").await?;
    let accounts = stored_accounts(slug).await?;
    assert_eq!(accounts.len(), 23);
    for number in VAT_ACCOUNTS {
        assert!(accounts.iter().any(|(stored, ..)| stored == number), "{number}");
    }
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:input_vat"), Some("12000"));
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21100"));
    Ok(())
}

#[laravel::test]
async fn changing_the_list_deletes_no_account(app: Application) -> laravel::Result<()> {
    let slug = "changed-list";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    // A list that was made before it had an account for what the owner takes.
    with_admin_context(async move || {
        db::query!(
            "DELETE FROM category_mappings WHERE source_key = 'owner_draw'
               AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .delete()
        .await?;
        db::query!(
            "DELETE FROM accounts WHERE account_number = '30300'
               AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .delete()
        .await
    })
    .await?;
    let accounts = stored_accounts(slug).await?;
    let mappings = stored_mappings(slug).await?;
    assert_eq!(accounts.len(), 22);

    for preset in [
        "philippines_smb_non_vat",
        "philippines_smb_8_percent",
        "general_small_business",
    ] {
        let preview = preview_preset(&app, &owner, slug, preset).await;
        apply_preset(&app, &owner, slug, &preview).await;

        let mut now = stored_accounts(slug).await?;
        now.retain(|(number, ..)| number != "30300");
        assert_eq!(now, accounts, "{preset}");
        let mut now = stored_mappings(slug).await?;
        assert_eq!(mapped_number(&now, "core:owner_draw"), Some("30300"), "{preset}");
        now.retain(|(key, _)| key != "core:owner_draw");
        assert_eq!(now, mappings, "{preset}");
    }
    Ok(())
}

#[laravel::test]
async fn every_list_has_an_account_for_what_the_owner_takes(app: Application) -> laravel::Result<()> {
    for (slug, preset) in [
        ("draw-vat", "philippines_smb"),
        ("draw-non-vat", "philippines_smb_non_vat"),
        ("draw-eight", "philippines_smb_8_percent"),
        ("draw-general", "general_small_business"),
    ] {
        workspace_with_preset(&app, slug, preset).await?;
        let draw: Option<(String, String, Option<String>)> = with_admin_context(async move || {
            db::query!(
                "SELECT a.name, a.account_type, a.subtype
                 FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
                 WHERE w.slug = {slug} AND a.account_number = '30300'"
            )
            .select_one_as()
            .await
        })
        .await?;
        assert_eq!(
            draw,
            Some(("Owner's Draw".into(), "equity".into(), Some("owner_draw".into()))),
            "{preset}"
        );
        let mappings = stored_mappings(slug).await?;
        assert_eq!(mapped_number(&mappings, "core:owner_draw"), Some("30300"), "{preset}");
    }
    assert_eq!(expected_account_type_for_mapping("core", "owner_draw"), Some("equity"));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_owners_draw_gets_a_free_number_when_another_account_has_its_number(
    app: Application,
) -> laravel::Result<()> {
    let slug = "draw-number-taken";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Partner B Capital", "account_number": "30300", "account_type": "equity", "subtype": "owners_equity" },
        { "name": "Partner C Capital", "account_number": "30301", "account_type": "equity", "subtype": "owners_equity" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let partners = stored_accounts(slug).await?;

    let preview = preview_preset(&app, &owner, slug, "philippines_smb_8_percent").await;
    assert_eq!(preview["conflicts"], json!([]), "{preview}");
    assert_eq!(
        preview["warnings"],
        json!([
            "Partner B Capital (30300) is not Owner's Draw from the template, so Owner's Draw gets the number 30302."
        ])
    );
    apply_preset(&app, &owner, slug, &preview).await;

    let accounts = stored_accounts(slug).await?;
    assert!(
        partners.iter().all(|partner| accounts.contains(partner)),
        "{accounts:?}"
    );
    assert!(
        accounts
            .iter()
            .any(|(number, _, name, _)| number == "30302" && name == "Owner's Draw"),
        "{accounts:?}"
    );
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "core:owner_draw"),
        Some("30302")
    );
    let again = preview_preset(&app, &owner, slug, "philippines_smb_8_percent").await;
    assert_eq!(again["is_noop"], true, "{again}");

    rename_account(slug, "30302", "Taken by Jen").await?;
    let renamed = preview_preset(&app, &owner, slug, "philippines_smb_8_percent").await;
    assert_eq!(renamed["is_noop"], true, "{renamed}");
    Ok(())
}

/// Each account as "number name".
async fn account_names(slug: &str) -> laravel::Result<Vec<String>> {
    let accounts = stored_accounts(slug).await?.into_iter();
    Ok(accounts
        .map(|(number, _, name, _)| format!("{number} {name}"))
        .collect())
}

async fn rename_account(slug: &str, number: &str, name: &str) -> laravel::Result<()> {
    let (slug, number, name) = (slug.to_string(), number.to_string(), name.to_string());
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET name = {name} WHERE account_number = {number}
               AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

async fn map_account(slug: &str, source_key: &str, number: &str) -> laravel::Result<()> {
    let (id, slug, source_key, number) = (
        str::uuid(),
        slug.to_string(),
        source_key.to_string(),
        number.to_string(),
    );
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO category_mappings (id, workspace_id, mapping_type, source_key, account_id)
             SELECT {id}, a.workspace_id, 'tax', {source_key}, a.id
             FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
             WHERE w.slug = {slug} AND a.account_number = {number}"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// The id, number, name and subtype of an account.
type AccountDetails = (Uuid, String, String, Option<String>);

/// Applies the list, checks that no account changed and that a second time does nothing, and returns the new accounts.
async fn accounts_added_by(app: &Application, owner: &User, slug: &str, preset: &str) -> laravel::Result<Vec<String>> {
    let details = async || -> laravel::Result<Vec<AccountDetails>> {
        let slug = slug.to_string();
        with_admin_context(async move || {
            db::query!(
                "SELECT a.id, a.account_number, a.name, a.subtype
                 FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
                 WHERE w.slug = {slug} ORDER BY a.account_number"
            )
            .select_as()
            .await
        })
        .await
    };
    let before = details().await?;
    let preview = preview_preset(app, owner, slug, preset).await;
    apply_preset(app, owner, slug, &preview).await;
    let mut accounts = details().await?;
    assert!(before.iter().all(|account| accounts.contains(account)), "{accounts:?}");

    let again = preview_preset(app, owner, slug, preset).await;
    assert_eq!(again["is_noop"], true, "{again}");
    apply_preset(app, owner, slug, &again).await;
    assert_eq!(details().await?, accounts);

    accounts.retain(|account| !before.contains(account));
    Ok(accounts
        .into_iter()
        .map(|(_, number, name, _)| format!("{number} {name}"))
        .collect())
}

#[laravel::test]
async fn an_account_with_a_tax_subtype_and_another_name_is_not_a_vat_account(app: Application) -> laravel::Result<()> {
    let slug = "income-tax-payable";
    let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
    let rows = json!([
        { "name": "Prepaid Income Tax", "account_number": "12000", "account_type": "asset", "subtype": "tax_asset" },
        { "name": "Income Tax Payable", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert_eq!(
        added,
        [
            "12001 Input VAT Receivable",
            "21101 Output VAT Payable",
            "40300 VAT-Exempt Sales"
        ]
    );
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:input_vat"), Some("12001"));
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21101"));
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_account_without_a_subtype_and_with_another_name_is_not_the_account_of_the_list(
    app: Application,
) -> laravel::Result<()> {
    let slug = "no-subtypes";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "SSS Payable", "account_number": "21100", "account_type": "liability" },
        { "name": "Partner B Capital", "account_number": "30300", "account_type": "equity" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    for account in [
        "12000 Input VAT Receivable",
        "21101 Output VAT Payable",
        "30301 Owner's Draw",
    ] {
        assert!(added.iter().any(|a| a == account), "{account}: {added:?}");
    }
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:input_vat"), Some("12000"));
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21101"));
    assert_eq!(mapped_number(&mappings, "core:owner_draw"), Some("30301"));
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_mapped_account_is_the_account_of_the_list(app: Application) -> laravel::Result<()> {
    let slug = "own-vat-payable";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "SSS Payable", "account_number": "21100", "account_type": "liability" },
        { "name": "PhilHealth Payable", "account_number": "21200", "account_type": "liability", "subtype": "payroll_liabilities" },
        { "name": "VAT Payable", "account_number": "21500", "account_type": "liability" },
        { "name": "Tax Withheld", "account_number": "21600", "account_type": "liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    map_account(slug, "output_vat", "21500").await?;
    map_account(slug, "withholding_tax_payable", "21600").await?;

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().all(|account| !account.contains("Output VAT")), "{added:?}");
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21500"));
    assert_eq!(tax_code_account(slug, "VAT-12").await?.as_deref(), Some("VAT Payable"));
    for code in ["EWT-WI010", "EWT-WC100", "EWT-WC120", "EWT-WC158", "EWT-WC160"] {
        assert_eq!(
            tax_code_account(slug, code).await?.as_deref(),
            Some("Tax Withheld"),
            "{code}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn another_account_on_the_number_of_vat_exempt_sales_adds_no_second_one(app: Application) -> laravel::Result<()> {
    let slug = "delivery-income";
    let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
    let rows = json!([
        { "name": "Delivery Income", "account_number": "40300", "account_type": "revenue", "subtype": "sales_revenue" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert_eq!(added, ["12000 Input VAT Receivable", "21100 Output VAT Payable"]);

    for (number, name) in [("40300", "Delivery Fees"), ("21100", "VAT to Pay")] {
        rename_account(slug, number, name).await?;
        let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
        assert!(added.is_empty(), "{name}: {added:?}");
    }
    assert!(
        account_names(slug)
            .await?
            .iter()
            .all(|account| !account.contains("VAT-Exempt Sales"))
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_owners_draw_on_another_number_is_the_account_of_the_list(app: Application) -> laravel::Result<()> {
    let slug = "draw-on-39000";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Owner's Draw", "account_number": "39000", "account_type": "equity", "subtype": "owner_draw" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb_8_percent").await?;
    assert!(
        added.iter().all(|account| !account.contains("Owner's Draw")),
        "{added:?}"
    );
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "core:owner_draw"),
        Some("39000")
    );
    Ok(())
}

#[laravel::test]
async fn the_vat_list_uses_the_tax_accounts_of_the_general_list(app: Application) -> laravel::Result<()> {
    let slug = "general-to-vat";
    let owner = workspace_with_preset(&app, slug, "general_small_business").await?;
    let accounts = stored_accounts(slug).await?;
    let id = |number: &str| accounts.iter().find(|(n, ..)| n == number).expect("account").1;
    for (debit, credit) in [("12000", "10200"), ("10200", "21100")] {
        app.post(format!("/w/{slug}/transactions"))
            .acting_as(&owner)
            .json(json!({
                "entry_date": "2026-12-05",
                "transaction_type": "journal",
                "description": "Tax",
                "currency_code": "PHP",
                "lines": [
                    { "account_id": id(debit), "debit": "120", "credit": "0" },
                    { "account_id": id(credit), "debit": "0", "credit": "120" }
                ],
                "post": true
            }))
            .await
            .assert_status(201);
    }

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert_eq!(
        added,
        [
            "12100 Creditable Withholding Tax (Form 2307)",
            "12200 Percentage Tax Withheld (Form 2307)",
            "21300 Percentage Tax Payable"
        ]
    );
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:input_vat"), Some("12000"));
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21100"));
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Sales Tax Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_owners_draw_counts_by_its_subtype_or_with_a_curly_apostrophe(app: Application) -> laravel::Result<()> {
    let preset = "philippines_smb_8_percent";
    for (slug, name, subtype) in [
        ("owners-drawings", "Owner's Drawings", Some("owner_draw")),
        ("curly-draw", "Owner\u{2019}s Draw", None),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([{ "name": name, "account_number": "30300", "account_type": "equity", "subtype": subtype }]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, preset).await;
        apply_preset(&app, &owner, slug, &preview).await;

        let draws: Vec<String> = account_names(slug).await?;
        assert!(draws.contains(&format!("30300 {name}")), "{draws:?}");
        assert!(!draws.iter().any(|account| account.starts_with("30301")), "{draws:?}");
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, "core:owner_draw"),
            Some("30300"),
            "{name}"
        );
        let again = preview_preset(&app, &owner, slug, preset).await;
        assert_eq!(again["is_noop"], true, "{again}");
    }

    let slug = "two-partners";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Jen's Drawings", "account_number": "30300", "account_type": "equity", "subtype": "owner_draw" },
        { "name": "Luz's Drawings", "account_number": "30400", "account_type": "equity", "subtype": "owner_draw" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, preset).await?;
    assert!(added.iter().any(|a| a == "30301 Owner's Draw"), "{added:?}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_deactivated_owners_draw_stops_its_line(app: Application) -> laravel::Result<()> {
    let slug = "inactive-draw";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Owner's Draw", "account_number": "30300", "account_type": "equity", "status": "deactivated" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "general_small_business").await;
    assert!(
        warns_about(&preview, "30300 Owner's Draw is deactivated. Activate it to use it."),
        "{preview}"
    );
    let added = accounts_added_by(&app, &owner, slug, "general_small_business").await?;
    assert!(added.iter().all(|a| !a.contains("Owner's Draw")), "{added:?}");
    assert_eq!(mapped_number(&stored_mappings(slug).await?, "core:owner_draw"), None);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn skipping_leaves_out_an_account_whose_number_is_taken(app: Application) -> laravel::Result<()> {
    for (slug, preset, rows, name, mapping, warning) in [
        (
            "skip-income-tax",
            "philippines_smb",
            json!([
                { "name": "Income Tax Payable", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
            ]),
            "Output VAT Payable",
            "tax:output_vat",
            "Skipped Output VAT Payable: number 21100 is already used by Income Tax Payable. It gets no account and no category mapping. Tax codes without an account: VAT-12.",
        ),
        (
            "skip-two-partners",
            "philippines_smb_8_percent",
            json!([
                { "name": "Jen's Drawings", "account_number": "30300", "account_type": "equity", "subtype": "owner_draw" },
                { "name": "Luz's Drawings", "account_number": "30400", "account_type": "equity", "subtype": "owner_draw" }
            ]),
            "Owner's Draw",
            "core:owner_draw",
            "Skipped Owner's Draw: number 30300 is already used by Jen's Drawings. It gets no account and no category mapping.",
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        import_rows(&app, &owner, slug, rows).await;
        let input = json!({ "preset_id": preset, "options": { "on_conflict": "skip" } });
        let preview: Value = app
            .post(format!("/w/{slug}/accounts/presets/preview"))
            .acting_as(&owner)
            .json(input.clone())
            .await
            .json();
        assert_eq!(preview["warnings"], json!([warning]), "{slug}");
        apply_with(&app, &owner, slug, preset, "skip").await;

        assert_eq!(mapped_number(&stored_mappings(slug).await?, mapping), None, "{slug}");
        let accounts = account_names(slug).await?;
        assert!(accounts.iter().all(|account| !account.contains(name)), "{accounts:?}");
        let again: Value = app
            .post(format!("/w/{slug}/accounts/presets/preview"))
            .acting_as(&owner)
            .json(input)
            .await
            .json();
        assert_eq!(again["is_noop"], true, "{again}");
    }
    assert_eq!(tax_code_account("skip-income-tax", "VAT-12").await?, None);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_error_option_refuses_a_list_whose_number_is_taken(app: Application) -> laravel::Result<()> {
    let slug = "error-income-tax";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Income Tax Payable", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let input = json!({ "preset_id": "philippines_smb", "options": { "on_conflict": "error" } });
    for action in ["preview", "apply"] {
        let refused = app
            .post(format!("/w/{slug}/accounts/presets/{action}"))
            .acting_as(&owner)
            .json(input.clone())
            .await;
        refused.assert_status(422);
        let body = refused.json().to_string();
        assert!(
            body.contains("Account number 21100 conflicts with existing liability account 'Income Tax Payable'"),
            "{body}"
        );
    }
    assert_eq!(account_names(slug).await?, ["21100 Income Tax Payable"]);

    rename_account(slug, "21100", "Output VAT Payable").await?;
    apply_with(&app, &owner, slug, "philippines_smb", "error").await;
    let again: Value = app
        .post(format!("/w/{slug}/accounts/presets/preview"))
        .acting_as(&owner)
        .json(input)
        .await
        .json();
    assert_eq!(again["is_noop"], true, "{again}");
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "tax:output_vat"),
        Some("21100")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_name_of_the_list_comes_before_the_name_of_another_list(app: Application) -> laravel::Result<()> {
    let slug = "two-tax-names";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Sales Tax Payable", "account_number": "21050", "account_type": "liability", "subtype": "tax_liability" },
        { "name": "Output VAT Payable", "account_number": "21500", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().all(|account| !account.contains("Output VAT")), "{added:?}");
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "tax:output_vat"),
        Some("21500")
    );
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_name_of_another_list_counts_only_on_the_number_of_the_list(app: Application) -> laravel::Result<()> {
    let slug = "tax-receivable-12500";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Tax Receivable", "account_number": "12500", "account_type": "asset", "subtype": "tax_asset" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().any(|a| a == "12000 Input VAT Receivable"), "{added:?}");
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:input_vat"), Some("12000"));
    assert!(mappings.iter().all(|(_, number)| number != "12500"), "{mappings:?}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_name_owners_draw_comes_before_the_subtype(app: Application) -> laravel::Result<()> {
    let slug = "draw-by-name";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Jen's Drawings", "account_number": "30300", "account_type": "equity", "subtype": "owner_draw" },
        { "name": "Owner's Draw", "account_number": "39000", "account_type": "equity", "subtype": "owners_equity" }
    ]);
    import_rows(&app, &owner, slug, rows).await;

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb_8_percent").await?;
    assert!(
        added.iter().all(|account| !account.contains("Owner's Draw")),
        "{added:?}"
    );
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "core:owner_draw"),
        Some("39000")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_number_does_not_give_a_line_the_account_that_another_line_claims(app: Application) -> laravel::Result<()> {
    let preset = "philippines_smb";
    let slug = "draw-on-capital";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Owner's Draw", "account_number": "30100", "account_type": "equity", "subtype": "owners_equity" },
        { "name": "Output VAT Payable", "account_number": "21200", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, preset).await?;
    for account in ["30101 Owner's Capital", "21201 Expanded Withholding Tax Payable"] {
        assert!(added.iter().any(|a| a == account), "{account}: {added:?}");
    }
    let mappings = stored_mappings(slug).await?;
    for (key, number) in [
        ("core:owner_equity", "30101"),
        ("core:owner_draw", "30100"),
        ("tax:withholding_tax_payable", "21201"),
        ("tax:output_vat", "21200"),
    ] {
        assert_eq!(mapped_number(&mappings, key), Some(number), "{key}");
    }

    let slug = "mapped-to-withholding";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Output VAT Payable", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    map_account(slug, "withholding_tax_payable", "21100").await?;
    let added = accounts_added_by(&app, &owner, slug, preset).await?;
    assert!(added.iter().all(|a| !a.contains("Output VAT")), "{added:?}");
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:withholding_tax_payable"), Some("21100"));
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21100"));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_says_how_to_keep_an_account_with_a_similar_name(app: Application) -> laravel::Result<()> {
    let slug = "vat-payable";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "VAT Payable", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["warnings"],
        json!([
            "VAT Payable (21100) is not Output VAT Payable from the template, so Output VAT Payable gets the number 21101. To use VAT Payable instead, rename it to \"Output VAT Payable\" first."
        ])
    );

    rename_account(slug, "21100", "Output VAT Payable").await?;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().all(|account| !account.contains("Output VAT")), "{added:?}");
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "tax:output_vat"),
        Some("21100")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_names_an_account_that_has_the_number_of_another_line(app: Application) -> laravel::Result<()> {
    let slug = "vat-on-withholding";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Cash in Bank", "account_number": "10200", "account_type": "asset", "subtype": "bank" },
        { "name": "Output VAT Payable", "account_number": "21200", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    let accounts = import_rows(&app, &owner, slug, rows).await;
    let id = |number: &str| {
        let accounts = accounts.as_array().expect("accounts").iter();
        accounts
            .filter(|a| a["account_number"] == number)
            .map(|a| a["id"].clone())
            .next()
    };
    app.post(format!("/w/{slug}/transactions"))
        .acting_as(&owner)
        .json(json!({
            "entry_date": "2026-12-05",
            "transaction_type": "journal",
            "description": "VAT",
            "post": true,
            "lines": [
                { "account_id": id("10200"), "debit": "120", "credit": "0" },
                { "account_id": id("21200"), "debit": "0", "credit": "120" }
            ]
        }))
        .await
        .assert_status(201);

    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["warnings"],
        json!(["Expanded Withholding Tax Payable gets the number 21201: 21200 is used by Output VAT Payable."])
    );
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().all(|account| !account.contains("Output VAT")), "{added:?}");
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21200"));
    assert_eq!(mapped_number(&mappings, "tax:withholding_tax_payable"), Some("21201"));
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    for code in ["EWT-WI010", "EWT-WC100", "EWT-WC120", "EWT-WC158", "EWT-WC160"] {
        assert_eq!(
            tax_code_account(slug, code).await?.as_deref(),
            Some("Expanded Withholding Tax Payable"),
            "{code}"
        );
    }

    rename_account(slug, "21201", "Tax Withheld").await?;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.is_empty(), "{added:?}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_owners_draw_on_the_number_of_the_capital_stays_the_owners_draw(app: Application) -> laravel::Result<()> {
    for (slug, subtype) in [("draw-as-equity", "owners_equity"), ("draw-as-draw", "owner_draw")] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "Owner's Draw", "account_number": "30100", "account_type": "equity", "subtype": subtype }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, "general_small_business").await;
        assert_eq!(
            preview["warnings"],
            json!(["Owner's Capital gets the number 30101: 30100 is used by Owner's Draw."]),
            "{subtype}"
        );
        let added = accounts_added_by(&app, &owner, slug, "general_small_business").await?;
        assert!(
            added.iter().all(|account| !account.contains("Owner's Draw")),
            "{added:?}"
        );
        let mappings = stored_mappings(slug).await?;
        assert_eq!(mapped_number(&mappings, "core:owner_draw"), Some("30100"), "{subtype}");
        assert_eq!(
            mapped_number(&mappings, "core:owner_equity"),
            Some("30101"),
            "{subtype}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn skipping_leaves_out_the_line_whose_number_a_named_account_has(app: Application) -> laravel::Result<()> {
    let withholding_codes = " Tax codes without an account: EWT-WI010, EWT-WC100, EWT-WC120, EWT-WC158, EWT-WC160.";
    for (slug, name, number, account_type, subtype, own_mapping, other_name, other_mapping, codes) in [
        (
            "skip-withholding",
            "Output VAT Payable",
            "21200",
            "liability",
            "tax_liability",
            "tax:output_vat",
            "Expanded Withholding Tax Payable",
            "tax:withholding_tax_payable",
            withholding_codes,
        ),
        (
            "skip-capital-equity",
            "Owner's Draw",
            "30100",
            "equity",
            "owners_equity",
            "core:owner_draw",
            "Owner's Capital",
            "core:owner_equity",
            "",
        ),
        (
            "skip-capital-draw",
            "Owner's Draw",
            "30100",
            "equity",
            "owner_draw",
            "core:owner_draw",
            "Owner's Capital",
            "core:owner_equity",
            "",
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": name, "account_number": number, "account_type": account_type, "subtype": subtype }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let post = async |action: &str, on_conflict: &str| {
            app.post(format!("/w/{slug}/accounts/presets/{action}"))
                .acting_as(&owner)
                .json(json!({ "preset_id": "philippines_smb", "options": { "on_conflict": on_conflict } }))
                .await
        };
        post("preview", "error").await.assert_status(422);

        let preview: Value = post("preview", "skip").await.json();
        assert_eq!(
            preview["warnings"],
            json!([format!(
                "Skipped {other_name}: number {number} is already used by {name}. It gets no account and no category mapping.{codes}"
            )]),
            "{slug}"
        );
        apply_with(&app, &owner, slug, "philippines_smb", "skip").await;
        let mappings = stored_mappings(slug).await?;
        assert_eq!(mapped_number(&mappings, own_mapping), Some(number), "{slug}");
        assert_eq!(mapped_number(&mappings, other_mapping), None, "{slug}");
        let accounts = account_names(slug).await?;
        assert_eq!(accounts.iter().filter(|a| a.contains(name)).count(), 1, "{accounts:?}");
        assert!(accounts.iter().all(|a| !a.contains(other_name)), "{accounts:?}");
        let again: Value = post("preview", "skip").await.json();
        assert_eq!(again["is_noop"], true, "{again}");
    }
    let slug = "skip-withholding";
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    assert_eq!(tax_code_account(slug, "EWT-WC100").await?, None);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_list_without_vat_leaves_an_output_vat_account_for_the_vat_list(app: Application) -> laravel::Result<()> {
    let slug = "vat-comes-later";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Output VAT Payable", "account_number": "21200", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert_eq!(
        preview["warnings"],
        json!(["Expanded Withholding Tax Payable gets the number 21201: 21200 is used by Output VAT Payable."])
    );
    accounts_added_by(&app, &owner, slug, "philippines_smb_non_vat").await?;
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:withholding_tax_payable"), Some("21201"));
    assert!(mappings.iter().all(|(_, number)| number != "21200"), "{mappings:?}");

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert_eq!(added, ["12000 Input VAT Receivable", "40300 VAT-Exempt Sales"]);
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21200"));
    assert_eq!(mapped_number(&mappings, "tax:withholding_tax_payable"), Some("21201"));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_only_owner_draw_counts_on_the_number_of_the_capital(app: Application) -> laravel::Result<()> {
    let slug = "drawings-on-capital";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Owner's Drawings", "account_number": "30100", "account_type": "equity", "subtype": "owner_draw" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb_8_percent").await?;
    assert!(added.iter().any(|a| a == "30101 Owner's Capital"), "{added:?}");
    assert!(added.iter().all(|a| !a.contains("Owner's Draw")), "{added:?}");
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "core:owner_draw"), Some("30100"));
    assert_eq!(mapped_number(&mappings, "core:owner_equity"), Some("30101"));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_percentage_tax_account_is_found_by_its_tax_code(app: Application) -> laravel::Result<()> {
    let slug = "vat-on-percentage-tax";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Output VAT Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().any(|a| a == "21301 Percentage Tax Payable"), "{added:?}");

    rename_account(slug, "21301", "3% Tax Due").await?;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.is_empty(), "{added:?}");
    assert_eq!(
        tax_code_account(slug, "NON-VAT-3").await?.as_deref(),
        Some("3% Tax Due")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_mapping_of_another_line_takes_no_account_from_the_line_with_its_number(
    app: Application,
) -> laravel::Result<()> {
    for (slug, preset, key) in [
        ("percentage-as-vat", "philippines_smb", "output_vat"),
        (
            "percentage-as-withholding",
            "philippines_smb_8_percent",
            "withholding_tax_payable",
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "Percentage Tax Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        map_account(slug, key, "21300").await?;

        let added = accounts_added_by(&app, &owner, slug, preset).await?;
        assert!(added.iter().all(|a| !a.contains("Percentage Tax Payable")), "{added:?}");
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, &format!("tax:{key}")),
            Some("21300"),
            "{slug}"
        );
    }
    assert_eq!(
        tax_code_account("percentage-as-vat", "NON-VAT-3").await?.as_deref(),
        Some("Percentage Tax Payable")
    );
    Ok(())
}

async fn remap(slug: &str, source_key: &str, number: &str) -> laravel::Result<()> {
    let (slug, source_key, number) = (slug.to_string(), source_key.to_string(), number.to_string());
    with_admin_context(async move || {
        db::query!(
            "UPDATE category_mappings m SET account_id = a.id
             FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
             WHERE m.workspace_id = w.id AND w.slug = {slug} AND m.source_key = {source_key}
               AND a.account_number = {number}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn defaults_on_other_accounts_of_the_list_add_nothing(app: Application) -> laravel::Result<()> {
    let slug = "own-defaults";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    remap(slug, "default_revenue", "40200").await?;
    remap(slug, "default_expense", "60200").await?;
    let accounts = stored_accounts(slug).await?;
    let mappings = stored_mappings(slug).await?;
    for preset in ["philippines_smb", "philippines_smb_non_vat", "general_small_business"] {
        for on_conflict in ["error", "skip", "renumber"] {
            apply_with(&app, &owner, slug, preset, on_conflict).await;
            assert_eq!(stored_accounts(slug).await?, accounts, "{preset} {on_conflict}");
            assert_eq!(stored_mappings(slug).await?, mappings, "{preset} {on_conflict}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_label_check_reads_the_account_on_the_number_of_the_list(app: Application) -> laravel::Result<()> {
    let slug = "own-revenue";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    let rows = json!([
        { "name": "Wash Sales", "account_number": "40500", "account_type": "revenue", "subtype": "sales_revenue" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    remap(slug, "default_revenue", "40500").await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert!(
        warns_about(&preview, "Sales Revenue - Vatable (40100) keeps its VAT label"),
        "{preview}"
    );
    assert_eq!(preview["will_create"], json!([]), "{preview}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_line_that_nothing_would_find_again_is_left_out(app: Application) -> laravel::Result<()> {
    let slug = "vat-on-percentage-tax-8";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Output VAT Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let post = async |action: &str, on_conflict: &str| {
        app.post(format!("/w/{slug}/accounts/presets/{action}"))
            .acting_as(&owner)
            .json(json!({ "preset_id": "philippines_smb_8_percent", "options": { "on_conflict": on_conflict } }))
            .await
    };
    post("preview", "error").await.assert_status(422);
    for on_conflict in ["skip", "renumber"] {
        let preview: Value = post("preview", on_conflict).await.json();
        assert_eq!(
            preview["warnings"],
            json!(["Percentage Tax Payable is left out: 21300 is used by Output VAT Payable."]),
            "{on_conflict}"
        );
    }

    apply_with(&app, &owner, slug, "philippines_smb_8_percent", "renumber").await;
    let accounts = stored_accounts(slug).await?;
    assert!(
        accounts.iter().all(|(_, _, name, _)| name != "Percentage Tax Payable"),
        "{accounts:?}"
    );
    for _ in 0..2 {
        apply_with(&app, &owner, slug, "philippines_smb_8_percent", "renumber").await;
        assert_eq!(stored_accounts(slug).await?, accounts);
    }
    Ok(())
}

async fn apply_with(app: &Application, owner: &User, slug: &str, preset: &str, on_conflict: &str) {
    app.post(format!("/w/{slug}/accounts/presets/apply"))
        .acting_as(owner)
        .json(json!({ "preset_id": preset, "options": { "on_conflict": on_conflict } }))
        .await
        .assert_status(200);
    assert_list_is_complete(app, owner, slug, preset, on_conflict).await;
}

/// Stores a tax code that posts to the account with that number, or to none.
async fn store_tax_code(slug: &str, code: &str, number: Option<&str>) -> laravel::Result<()> {
    let (id, slug, code, number) = (
        str::uuid(),
        slug.to_string(),
        code.to_string(),
        number.map(str::to_string),
    );
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO tax_codes (id, workspace_id, code, name, tax_type, rate, account_id)
             SELECT {id}, w.id, {code}, {code}, 'other', 0.03, a.id
             FROM workspaces w LEFT JOIN accounts a ON a.workspace_id = w.id AND a.account_number = {number}
             WHERE w.slug = {slug}"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_mapped_strict_account_with_a_new_name_is_not_the_account_of_another_line(
    app: Application,
) -> laravel::Result<()> {
    for (slug, preset, name, number, account_type, subtype, new_name, key, other_key, other) in [
        (
            "vat-to-pay",
            "philippines_smb",
            "Output VAT Payable",
            "21200",
            "liability",
            "tax_liability",
            "VAT to Pay",
            "tax:output_vat",
            "tax:withholding_tax_payable",
            "21201 Expanded Withholding Tax Payable",
        ),
        (
            "vat-to-pay-non-vat",
            "philippines_smb_non_vat",
            "Output VAT Payable",
            "21200",
            "liability",
            "tax_liability",
            "VAT to Pay",
            "tax:output_vat",
            "tax:withholding_tax_payable",
            "21201 Expanded Withholding Tax Payable",
        ),
        (
            "drawings",
            "philippines_smb",
            "Owner's Draw",
            "30100",
            "equity",
            "owners_equity",
            "Drawings",
            "core:owner_draw",
            "core:owner_equity",
            "30101 Owner's Capital",
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": name, "account_number": number, "account_type": account_type, "subtype": subtype }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        apply_with(&app, &owner, slug, "philippines_smb", "skip").await;
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, key),
            Some(number),
            "{slug}"
        );
        rename_account(slug, number, new_name).await?;

        let added = accounts_added_by(&app, &owner, slug, preset).await?;
        assert_eq!(added, [other], "{slug}");
        let mappings = stored_mappings(slug).await?;
        assert_eq!(mapped_number(&mappings, key), Some(number), "{slug}");
        assert_eq!(mapped_number(&mappings, other_key), other.split(' ').next(), "{slug}");
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_tax_code_without_an_account_gets_the_account_of_its_line(app: Application) -> laravel::Result<()> {
    let slug = "code-without-account";
    let owner = blank_workspace(&app, slug).await?;
    store_tax_code(slug, "VAT-12", None).await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["will_link_tax_codes"],
        json!([
            { "code": "VAT-12", "name": "12% Standard VAT", "account_number": "21100", "account_name": "Output VAT Payable" }
        ])
    );
    accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );

    let slug = "only-a-code-to-link";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE tax_codes SET account_id = NULL
             WHERE code = 'VAT-12' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await
    })
    .await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(preview["is_noop"], false, "{preview}");
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.is_empty(), "{added:?}");
    assert_eq!(
        tax_code_account(slug, "VAT-12").await?.as_deref(),
        Some("Output VAT Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_skipped_percentage_tax_account_can_be_added_later(app: Application) -> laravel::Result<()> {
    let slug = "percentage-tax-later";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Output VAT Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    apply_with(&app, &owner, slug, "philippines_smb_non_vat", "skip").await;
    assert_eq!(tax_code_account(slug, "NON-VAT-3").await?, None);

    let added = accounts_added_by(&app, &owner, slug, "philippines_smb_non_vat").await?;
    assert_eq!(added, ["21301 Percentage Tax Payable"]);
    assert_eq!(
        tax_code_account(slug, "NON-VAT-3").await?.as_deref(),
        Some("Percentage Tax Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_tax_name_of_the_general_list_counts_only_on_its_own_number(app: Application) -> laravel::Result<()> {
    let slug = "sales-tax-21300";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Sales Tax Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb_non_vat").await?;
    assert!(added.iter().any(|a| a == "21301 Percentage Tax Payable"), "{added:?}");
    assert_eq!(
        tax_code_account(slug, "NON-VAT-3").await?.as_deref(),
        Some("Percentage Tax Payable")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_curly_apostrophe_is_the_same_name_for_every_line(app: Application) -> laravel::Result<()> {
    for (slug, number, subtype) in [
        ("curly-no-subtype", "30100", None),
        ("curly-other-subtype", "30100", Some("retained_earnings")),
        ("curly-other-number", "39000", Some("owner_equity")),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "Owner\u{2019}s Capital", "account_number": number, "account_type": "equity", "subtype": subtype }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(preview["warnings"], json!([]), "{slug}");
        apply_preset(&app, &owner, slug, &preview).await;
        let accounts = account_names(slug).await?;
        assert_eq!(
            accounts.iter().filter(|a| a.contains("s Capital")).count(),
            1,
            "{accounts:?}"
        );
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, "core:owner_equity"),
            Some(number),
            "{slug}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_gives_no_rename_hint_for_an_account_that_a_tax_code_uses(app: Application) -> laravel::Result<()> {
    let slug = "percentage-tax-on-vat-number";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Tax Due", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    store_tax_code(slug, "NON-VAT-3", Some("21100")).await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["warnings"],
        json!(["Tax Due (21100) is another account of the template, so Output VAT Payable gets the number 21101."])
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_names_a_deactivated_account_that_a_link_points_to(app: Application) -> laravel::Result<()> {
    for (slug, own, name, by_mapping) in [
        ("inactive-by-code", "29000", "Percentage Tax Payable", false),
        ("inactive-by-mapping", "21500", "VAT Payable", true),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": if by_mapping { "SSS Payable" } else { "Output VAT Payable" }, "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" },
            { "name": name, "account_number": own, "account_type": "liability", "subtype": "tax_liability" }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        if by_mapping {
            map_account(slug, "output_vat", own).await?;
        } else {
            store_tax_code(slug, "NON-VAT-3", Some(own)).await?;
        }
        accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET is_active = false WHERE account_number = {own}
                   AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;

        if by_mapping {
            with_admin_context(async move || {
                db::query!(
                    "UPDATE tax_codes SET account_id = NULL
                     WHERE code = 'VAT-12' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
                )
                .update()
                .await
            })
            .await?;
        }

        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert!(
            warns_about(
                &preview,
                &format!("{own} {name} is deactivated. Activate it to use it.")
            ),
            "{preview}"
        );
        assert_eq!(preview["will_create"], json!([]), "{slug}");
        assert_eq!(preview["will_link_tax_codes"], json!([]), "{slug}");
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_vat_account_counts_by_its_short_name(app: Application) -> laravel::Result<()> {
    let slug = "short-vat-names";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Input VAT", "account_number": "12000", "account_type": "asset", "subtype": "tax_asset" },
        { "name": "Output VAT", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().all(|a| !a.contains("put VAT")), "{added:?}");
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:input_vat"), Some("12000"));
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21100"));
    assert_eq!(tax_code_account(slug, "VAT-12").await?.as_deref(), Some("Output VAT"));

    for (slug, name, other, output_vat) in [
        ("deferred-vat", "Deferred Output VAT", "Output VAT", "21500"),
        ("deferred-vat-only", "Deferred Output VAT", "Loans", "21101"),
        ("income-tax", "Income Tax Payable", "Loans", "21101"),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": name, "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" },
            { "name": other, "account_number": "21500", "account_type": "liability", "subtype": "tax_liability" }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, "tax:output_vat"),
            Some(output_vat),
            "{slug}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_list_without_vat_leaves_the_vat_accounts_of_the_business_alone(app: Application) -> laravel::Result<()> {
    for (slug, preset) in [
        ("own-vat-non-vat", "philippines_smb_non_vat"),
        ("own-vat-8-percent", "philippines_smb_8_percent"),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "Input VAT", "account_number": "12000", "account_type": "asset", "subtype": "tax_asset" },
            { "name": "Output VAT Payable", "account_number": "21100", "account_type": "liability" }
        ]);
        let accounts = import_rows(&app, &owner, slug, rows).await;
        store_tax_code(slug, "VAT-12", None).await?;

        let added = accounts_added_by(&app, &owner, slug, preset).await?;
        assert!(added.iter().all(|a| !a.contains("VAT")), "{slug}: {added:?}");
        let mappings = stored_mappings(slug).await?;
        assert_eq!(mapped_number(&mappings, "tax:input_vat"), None, "{slug}");
        assert_eq!(mapped_number(&mappings, "tax:output_vat"), None, "{slug}");
        assert_eq!(tax_code_account(slug, "VAT-12").await?, None, "{slug}");

        for account in accounts.as_array().expect("accounts") {
            let id = account["id"].as_str().expect("id");
            app.put(format!("/w/{slug}/accounts/{id}/active"))
                .acting_as(&owner)
                .json(json!({ "is_active": false }))
                .await
                .assert_status(200);
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_preview_of_a_list_without_vat_counts_the_vat_mappings_that_stay(app: Application) -> laravel::Result<()> {
    let slug = "vat-mappings-stay";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    let mappings = stored_mappings(slug).await?;
    for preset in [
        "philippines_smb",
        "philippines_smb_non_vat",
        "philippines_smb_8_percent",
    ] {
        let preview = preview_preset(&app, &owner, slug, preset).await;
        assert_eq!(preview["keeps_existing_mappings"], mappings.len(), "{preset}");
        assert_eq!(preview["will_map"], json!([]), "{preset}");
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_output_vat_account_is_found_by_its_tax_code(app: Application) -> laravel::Result<()> {
    let slug = "vat-code";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "VAT Payable", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    store_tax_code(slug, "VAT-12", Some("21100")).await?;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().all(|a| !a.contains("Output VAT")), "{added:?}");
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "tax:output_vat"),
        Some("21100")
    );
    Ok(())
}

#[laravel::test]
async fn the_preview_names_an_account_that_keeps_a_vat_list_line_out(app: Application) -> laravel::Result<()> {
    for (slug, subtype) in [
        ("delivery-with-subtype", Some("sales_revenue")),
        ("delivery-without", None),
    ] {
        let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
        let rows = json!([
            { "name": "Delivery Income", "account_number": "40300", "account_type": "revenue", "subtype": subtype }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let without_vat = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
        assert_eq!(label_warnings(&without_vat, "40300"), ["Add"]);
        assert_eq!(
            without_vat["warnings"].to_string().matches("Delivery Income").count(),
            1,
            "{without_vat}"
        );

        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        let lines: Vec<&str> = preview["warnings"]
            .as_array()
            .expect("warnings")
            .iter()
            .filter_map(Value::as_str)
            .filter(|w| w.contains("Delivery Income"))
            .collect();
        assert_eq!(
            lines,
            ["40300 Delivery Income stays as it is, so VAT-Exempt Sales is not added."],
            "{slug}"
        );
        let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
        assert!(added.iter().all(|a| !a.contains("VAT-Exempt Sales")), "{added:?}");
    }

    let slug = "general-exempt";
    let owner = workspace_with_preset(&app, slug, "general_small_business").await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert!(!warns_about(&preview, "stays as it is"), "{preview}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_gives_no_rename_hint_for_an_account_that_another_line_uses(
    app: Application,
) -> laravel::Result<()> {
    let slug = "withholding-on-vat-number";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Expanded Withholding Tax Payable", "account_number": "21100", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["warnings"],
        json!([
            "Expanded Withholding Tax Payable (21100) is another account of the template, so Output VAT Payable gets the number 21101."
        ])
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_mapped_account_with_the_name_of_its_line_gets_a_missing_subtype(app: Application) -> laravel::Result<()> {
    for (slug, name, filled) in [
        ("mapped-full-name", "Output VAT Payable", true),
        ("mapped-short-name", "Output VAT", true),
        ("mapped-other-name", "VAT to Pay", false),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([{ "name": name, "account_number": "21100", "account_type": "liability" }]);
        import_rows(&app, &owner, slug, rows).await;
        map_account(slug, "output_vat", "21100").await?;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        let expected = if filled {
            json!([{ "name": name, "subtype": "tax_liability" }])
        } else {
            json!([])
        };
        assert_eq!(preview["will_fill_subtype"], expected, "{slug}");
        apply_preset(&app, &owner, slug, &preview).await;
    }
    Ok(())
}

#[laravel::test]
async fn applying_a_list_counts_the_tax_codes_that_it_links(app: Application) -> laravel::Result<()> {
    let slug = "count-linked-codes";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE tax_codes SET account_id = NULL
             WHERE tax_type = 'ewt' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await
    })
    .await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    rename_account(slug, "21200", "Tax Withheld").await?;
    let renamed = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_ne!(renamed["plan_hash"], preview["plan_hash"]);
    assert_eq!(renamed["will_link_tax_codes"][0]["account_name"], "Tax Withheld");

    let applied = apply_preset(&app, &owner, slug, &renamed).await;
    assert_eq!(applied["tax_codes_linked"], 5);
    assert_eq!(applied["tax_codes_added"], 0);
    let again = apply_preset(
        &app,
        &owner,
        slug,
        &preview_preset(&app, &owner, slug, "philippines_smb").await,
    )
    .await;
    assert_eq!(again["tax_codes_linked"], 0);
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_list_without_vat_leaves_an_account_of_a_vat_code_alone(app: Application) -> laravel::Result<()> {
    for (slug, number, line, new_number, code) in [
        (
            "vat-code-on-withholding",
            "21200",
            "Expanded Withholding Tax Payable",
            "21201",
            "EWT-WC100",
        ),
        (
            "vat-code-on-percentage",
            "21300",
            "Percentage Tax Payable",
            "21301",
            "NON-VAT-3",
        ),
    ] {
        let preset = "philippines_smb_non_vat";
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "VAT Payable", "account_number": number, "account_type": "liability", "subtype": "tax_liability" }
        ]);
        let accounts = import_rows(&app, &owner, slug, rows).await;
        store_tax_code(slug, "VAT-12", Some(number)).await?;
        let preview = preview_preset(&app, &owner, slug, preset).await;
        let sentence = format!("{line} gets the number {new_number}: {number} is used by VAT Payable.");
        assert!(warns_about(&preview, &sentence), "{preview}");

        let added = accounts_added_by(&app, &owner, slug, preset).await?;
        assert!(added.contains(&format!("{new_number} {line}")), "{added:?}");
        let mappings = stored_mappings(slug).await?;
        assert!(mappings.iter().all(|(_, n)| n != number), "{mappings:?}");
        assert_eq!(tax_code_account(slug, code).await?.as_deref(), Some(line));
        assert_eq!(tax_code_account(slug, "VAT-12").await?.as_deref(), Some("VAT Payable"));

        let id = accounts[0]["id"].as_str().expect("id");
        app.put(format!("/w/{slug}/accounts/{id}/active"))
            .acting_as(&owner)
            .json(json!({ "is_active": false }))
            .await
            .assert_status(200);
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_counts_an_account_of_two_lines_once(app: Application) -> laravel::Result<()> {
    let slug = "one-account-two-lines";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Expanded Withholding Tax Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    store_tax_code(slug, "NON-VAT-3", Some("21300")).await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["will_reuse"],
        json!([{ "name": "Expanded Withholding Tax Payable", "account_number": "21300", "matched_by": "name" }])
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_rename_hint_needs_a_subtype_that_fits_the_line(app: Application) -> laravel::Result<()> {
    let hint = " To use Dues instead, rename it to \"Output VAT Payable\" first.";
    for (slug, subtype, hint) in [
        ("dues-no-subtype", None, hint),
        ("dues-tax", Some("tax_liability"), hint),
        ("dues-payroll", Some("payroll_liabilities"), ""),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "Dues", "account_number": "21100", "account_type": "liability", "subtype": subtype }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(
            preview["warnings"],
            json!([format!(
                "Dues (21100) is not Output VAT Payable from the template, so Output VAT Payable gets the number 21101.{hint}"
            )]),
            "{slug}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_name_claims_an_account_before_a_number_does(app: Application) -> laravel::Result<()> {
    for (slug, name, number, new_account) in [
        (
            "withholding-on-percentage",
            "Expanded Withholding Tax Payable",
            "21300",
            "21301 Percentage Tax Payable",
        ),
        (
            "percentage-on-withholding",
            "Percentage Tax Payable",
            "21200",
            "21201 Expanded Withholding Tax Payable",
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([{ "name": name, "account_number": number, "account_type": "liability" }]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        apply_preset(&app, &owner, slug, &preview).await;
        let accounts = account_names(slug).await?;
        assert!(accounts.iter().any(|a| a == new_account), "{slug}: {accounts:?}");
        assert_eq!(accounts.iter().filter(|a| a.contains(name)).count(), 1, "{accounts:?}");

        let withholding = if number == "21300" { number } else { "21201" };
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, "tax:withholding_tax_payable"),
            Some(withholding),
            "{slug}"
        );
        for (code, account) in [
            ("NON-VAT-3", "Percentage Tax Payable"),
            ("EWT-WI010", "Expanded Withholding Tax Payable"),
        ] {
            assert_eq!(tax_code_account(slug, code).await?.as_deref(), Some(account), "{slug}");
        }
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn two_lines_can_claim_the_account_that_their_tax_codes_post_to(app: Application) -> laravel::Result<()> {
    let slug = "taxes-payable";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([{ "name": "Taxes Payable", "account_number": "21200", "account_type": "liability" }]);
    import_rows(&app, &owner, slug, rows).await;
    for code in [
        "VAT-12",
        "EWT-WI010",
        "EWT-WC100",
        "EWT-WC120",
        "EWT-WC158",
        "EWT-WC160",
    ] {
        store_tax_code(slug, code, Some("21200")).await?;
    }
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(
        added
            .iter()
            .all(|a| !a.contains("Output VAT") && !a.contains("Expanded Withholding")),
        "{added:?}"
    );
    let mappings = stored_mappings(slug).await?;
    for key in ["tax:output_vat", "tax:withholding_tax_payable"] {
        assert_eq!(mapped_number(&mappings, key), Some("21200"), "{key}");
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_active_account_of_a_tax_code_comes_before_a_deactivated_one(app: Application) -> laravel::Result<()> {
    let slug = "two-withholding-accounts";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Output VAT Payable", "account_number": "21200", "account_type": "liability", "subtype": "tax_liability" },
        { "name": "Old Tax Withheld", "account_number": "21500", "account_type": "liability", "subtype": "tax_liability", "status": "deactivated" },
        { "name": "Tax Withheld", "account_number": "21600", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    store_tax_code(slug, "EWT-WI010", Some("21500")).await?;
    for code in ["EWT-WC100", "EWT-WC120", "EWT-WC158", "EWT-WC160"] {
        store_tax_code(slug, code, Some("21600")).await?;
    }
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(preview["warnings"], json!([]));
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(
        added.iter().all(|a| !a.contains("Withholding Tax Payable")),
        "{added:?}"
    );
    let mappings = stored_mappings(slug).await?;
    assert_eq!(mapped_number(&mappings, "tax:withholding_tax_payable"), Some("21600"));
    assert_eq!(mapped_number(&mappings, "tax:output_vat"), Some("21200"));
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn an_active_account_on_the_number_comes_before_a_deactivated_name(app: Application) -> laravel::Result<()> {
    for (slug, drawer, cash) in [
        ("cash-drawer", true, "10100 Cash Drawer"),
        ("no-cash-drawer", false, "10100 Cash on Hand"),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let mut rows = vec![
            json!({ "name": "Cash on Hand", "account_number": "10900", "account_type": "asset", "subtype": "cash", "status": "deactivated" }),
        ];
        if drawer {
            rows.push(
                json!({ "name": "Cash Drawer", "account_number": "10100", "account_type": "asset", "subtype": "cash" }),
            );
        }
        import_rows(&app, &owner, slug, json!(rows)).await;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(preview["warnings"], json!([]), "{slug}");
        accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
        let accounts = account_names(slug).await?;
        assert!(accounts.iter().any(|a| a == cash), "{accounts:?}");
        assert!(accounts.iter().all(|a| !a.starts_with("10101")), "{accounts:?}");
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, "core:default_cash"),
            Some("10100"),
            "{slug}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_line_that_is_left_out_stays_out_after_a_rename_and_a_change_of_list(
    app: Application,
) -> laravel::Result<()> {
    let slug = "prepaid-rent";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Prepaid rent", "account_number": "12200", "account_type": "asset", "subtype": "prepaid_expenses" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(
        added.iter().all(|a| !a.contains("Percentage Tax Withheld")),
        "{added:?}"
    );
    rename_account(slug, "12200", "Prepaid shop rent").await?;
    for preset in [
        "philippines_smb_non_vat",
        "philippines_smb_8_percent",
        "philippines_smb",
    ] {
        let added = accounts_added_by(&app, &owner, slug, preset).await?;
        assert!(added.is_empty(), "{preset}: {added:?}");
    }

    let slug = "supplies";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Supplies", "account_number": "12000", "account_type": "asset", "subtype": "inventory" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "general_small_business").await;
    assert_eq!(
        preview["warnings"],
        json!(["Tax Receivable is left out: 12000 is used by Supplies."])
    );
    let added = accounts_added_by(&app, &owner, slug, "general_small_business").await?;
    assert!(added.iter().all(|a| !a.contains("Tax Receivable")), "{added:?}");
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert_eq!(added.iter().filter(|a| a.starts_with("120")).count(), 1, "{added:?}");
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "tax:input_vat"),
        Some("12001")
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_names_a_percentage_tax_account_with_another_subtype(app: Application) -> laravel::Result<()> {
    for (slug, number) in [("withheld-on-12200", "12200"), ("withheld-on-12900", "12900")] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "Percentage Tax Withheld (Form 2307)", "account_number": number, "account_type": "asset", "subtype": "tax_asset" }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(
            preview["warnings"],
            json!([format!(
                "Percentage Tax Withheld (Form 2307) ({number}) is not marked as percentage tax withheld. Create another account with that subtype to record it."
            )])
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_list_without_vat_names_the_labels_of_an_account_that_its_line_does_not_use(
    app: Application,
) -> laravel::Result<()> {
    let slug = "consulting-label";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET name = 'Consulting', subtype = 'sales', default_atc_code = 'PT010'
             WHERE account_number = '40200' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await
    })
    .await?;
    let label = "Consulting (40200) keeps its VAT label.";
    let left_out = "Service Revenue is left out: 40200 is used by Consulting.";
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert!(warns_about(&preview, left_out), "{preview}");
    assert!(warns_about(&preview, label), "{preview}");

    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET vat_classification = NULL
             WHERE account_number = '40200' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await
    })
    .await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_8_percent").await;
    assert!(warns_about(&preview, left_out), "{preview}");
    assert!(
        warns_about(&preview, "Consulting (40200) keeps the 3% tax code PT010."),
        "{preview}"
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_lists_only_the_numbers_of_lines_that_get_a_new_one(app: Application) -> laravel::Result<()> {
    let slug = "van-on-rent";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Deposits", "account_number": "10100", "account_type": "liability" },
        { "name": "Van", "account_number": "60200", "account_type": "asset", "subtype": "fixed_assets" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    let conflicts = preview["conflicts"].as_array().expect("conflicts");
    assert_eq!(conflicts.len(), 1, "{preview}");
    assert_eq!(conflicts[0]["account_number"], "10100");
    assert!(
        warns_about(&preview, "Rent Expense is left out: 60200 is used by Van."),
        "{preview}"
    );
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(added.iter().any(|a| a == "10101 Cash on Hand"), "{added:?}");
    assert!(added.iter().all(|a| !a.contains("Rent Expense")), "{added:?}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_asks_to_activate_only_an_account_that_the_line_would_use(app: Application) -> laravel::Result<()> {
    let slug = "inactive-unrelated";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Till", "account_number": "10100", "account_type": "asset", "subtype": "cash", "status": "deactivated" },
        { "name": "Land", "account_number": "10200", "account_type": "asset", "status": "deactivated" },
        { "name": "Prepaid rent", "account_number": "12100", "account_type": "asset", "status": "deactivated" },
        { "name": "Prepaid ads", "account_number": "12200", "account_type": "asset", "status": "deactivated" },
        { "name": "Delivery Income", "account_number": "40300", "account_type": "revenue", "status": "deactivated" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["warnings"],
        json!([
            "10100 Till is deactivated. Activate it to use it.",
            "Land (10200) is not Cash in Bank from the template, so it gets no subtype and no category mapping. Choose its subtype if it is the same kind of account.",
            "40300 Delivery Income stays as it is, so VAT-Exempt Sales is not added.",
            "Prepaid ads (12200) is not marked as percentage tax withheld. Create another account with that subtype to record it.",
            "Cannot set mapping tax:cwt_receivable because account 12100 (Prepaid rent) is not marked as creditable withholding tax"
        ])
    );
    accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    let mappings = stored_mappings(slug).await?;
    for key in ["core:default_cash", "core:default_bank", "tax:cwt_receivable"] {
        assert_eq!(mapped_number(&mappings, key), None, "{key}");
    }
    Ok(())
}

#[laravel::test]
async fn an_exempt_sales_account_with_a_new_name_is_the_account_of_its_line(app: Application) -> laravel::Result<()> {
    let slug = "exempt-renamed";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    rename_account(slug, "40300", "Rice Sales").await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(preview["warnings"], json!([]));
    assert_eq!(preview["is_noop"], true, "{preview}");
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_names_the_tax_codes_of_every_line_without_an_account(app: Application) -> laravel::Result<()> {
    let codes = "Tax codes without an account: EWT-WI010, EWT-WC100, EWT-WC120, EWT-WC158, EWT-WC160.";
    for (slug, on_conflict, account, sentence) in [
        (
            "codes-deactivated",
            "renumber",
            json!({ "name": "Expanded Withholding Tax Payable", "account_number": "21200", "account_type": "liability", "subtype": "tax_liability", "status": "deactivated" }),
            "21200 Expanded Withholding Tax Payable is deactivated. Activate it to use it.",
        ),
        (
            "codes-other-type",
            "skip",
            json!({ "name": "Van", "account_number": "21200", "account_type": "asset" }),
            "Skipped Expanded Withholding Tax Payable (liability): account number 21200 is already used by asset.",
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        import_rows(&app, &owner, slug, json!([account])).await;
        let preview: Value = app
            .post(format!("/w/{slug}/accounts/presets/preview"))
            .acting_as(&owner)
            .json(json!({ "preset_id": "philippines_smb", "options": { "on_conflict": on_conflict } }))
            .await
            .json();
        assert_eq!(preview["warnings"][0], format!("{sentence} {codes}"), "{slug}");
    }
    Ok(())
}

#[laravel::test]
async fn every_list_checks_the_labels_of_the_sales_accounts_on_its_numbers(app: Application) -> laravel::Result<()> {
    for (slug, name, subtype) in [
        ("consulting-not-used", "Consulting", "sales_revenue"),
        ("service-without-code", "Service Revenue", "service_revenue"),
    ] {
        let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET name = {name}, subtype = {subtype}, default_atc_code = NULL
                 WHERE account_number = '40200' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;
        let label = format!(
            "{name} (40200) keeps its VAT label. Change it on the account if the business changed its VAT registration."
        );
        let no_code = format!(
            "{name} (40200) has no tax code. Add PT010 on the account if the business pays the 3% percentage tax."
        );
        for (preset, expected) in [("philippines_smb_non_vat", no_code), ("philippines_smb", label)] {
            let preview = preview_preset(&app, &owner, slug, preset).await;
            let lines: Vec<&str> = preview["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .filter_map(Value::as_str)
                .filter(|w| w.contains(name))
                .collect();
            let mut sentences = vec![expected.as_str()];
            if name == "Consulting" {
                sentences.insert(0, "Service Revenue is left out: 40200 is used by Consulting.");
            }
            assert_eq!(lines, sentences, "{slug} {preset}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn an_account_that_keeps_vat_exempt_sales_out_gets_no_label_sentence(app: Application) -> laravel::Result<()> {
    let slug = "delivery-label";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    use_exempt_number_for_delivery(slug).await?;
    label_account(slug, "40300", Some("vatable"), None).await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["warnings"],
        json!(["40300 Delivery Income stays as it is, so VAT-Exempt Sales is not added."])
    );
    Ok(())
}

#[laravel::test]
async fn the_preview_checks_the_vat_label_and_the_tax_code_separately(app: Application) -> laravel::Result<()> {
    for (slug, preset, code, sentence) in [
        (
            "vatable-without-code",
            "philippines_smb_non_vat",
            None,
            "has no tax code. Add PT010 on the account if the business pays the 3% percentage tax.",
        ),
        (
            "vatable-with-code",
            "philippines_smb_8_percent",
            Some("PT010"),
            "keeps the 3% tax code PT010. Remove it if the business uses the 8% income tax rate.",
        ),
    ] {
        let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET default_atc_code = {code}
                 WHERE account_number = '40100' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;
        let preview = preview_preset(&app, &owner, slug, preset).await;
        for sentence in ["keeps its VAT label.", sentence] {
            assert!(
                warns_about(&preview, &format!("Sales Revenue - Vatable (40100) {sentence}")),
                "{sentence}: {preview}"
            );
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_mapped_sales_account_is_checked_under_any_name_and_number(app: Application) -> laravel::Result<()> {
    for (slug, preset, key, name, number, (account_type, subtype), label, expected) in [
        (
            "carwash-income",
            "philippines_smb_non_vat",
            "default_revenue",
            "Carwash Income",
            "41000",
            ("revenue", "sales"),
            "vatable",
            vec!["Label", "Add"],
        ),
        (
            "own-exempt-sales",
            "philippines_smb_non_vat",
            "default_revenue",
            "Exempt Sales",
            "40900",
            ("revenue", "sales"),
            "vat_exempt",
            vec![],
        ),
        (
            "own-salaries",
            "philippines_smb",
            "default_expense",
            "Salaries",
            "60900",
            ("expense", "operating_expense"),
            "non_vat",
            vec![],
        ),
    ] {
        let owner = workspace_with_preset(&app, slug, preset).await?;
        let rows =
            json!([{ "name": name, "account_number": number, "account_type": account_type, "subtype": subtype }]);
        import_rows(&app, &owner, slug, rows).await;
        remap(slug, key, number).await?;
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET vat_classification = {label}
                 WHERE account_number = {number} AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;
        let preview = preview_preset(&app, &owner, slug, preset).await;
        assert_eq!(label_warnings(&preview, number), expected, "{slug}: {preview}");
        assert_eq!(
            preview["warnings"].as_array().map(Vec::len),
            Some(expected.len()),
            "{slug}: {preview}"
        );
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_says_how_to_record_percentage_tax_withheld_when_its_line_is_left_out(
    app: Application,
) -> laravel::Result<()> {
    let slug = "advances-on-12200";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Advances to Suppliers", "account_number": "12200", "account_type": "asset", "subtype": "prepaid_expenses" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert_eq!(
        preview["warnings"],
        json!([
            "Percentage Tax Withheld (Form 2307) is left out: 12200 is used by Advances to Suppliers. Create another account with that subtype to record it."
        ])
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_renumbered_sales_account_keeps_its_label_sentences_after_a_change_of_list(
    app: Application,
) -> laravel::Result<()> {
    let label = "keeps its VAT label.";
    let no_code = "has no tax code. Add PT010";
    for (slug, first, name, second, sentences) in [
        (
            "from-vat",
            "philippines_smb",
            "Sales Revenue - Vatable",
            "philippines_smb_non_vat",
            vec![label, no_code],
        ),
        (
            "to-vat",
            "philippines_smb_non_vat",
            "Sales Revenue",
            "philippines_smb",
            vec![label],
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": "Van", "account_number": "40100", "account_type": "asset", "subtype": "fixed_assets" }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let added = accounts_added_by(&app, &owner, slug, first).await?;
        assert!(added.contains(&format!("40101 {name}")), "{added:?}");
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, "core:default_revenue"),
            Some("40101")
        );
        let preview = preview_preset(&app, &owner, slug, second).await;
        for sentence in sentences {
            assert!(
                warns_about(&preview, &format!("{name} (40101) {sentence}")),
                "{sentence}: {preview}"
            );
        }
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_counts_only_the_accounts_that_the_lines_use(app: Application) -> laravel::Result<()> {
    let slug = "reused-accounts";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Cash on Hand", "account_number": "10100", "account_type": "asset", "subtype": "cash", "status": "deactivated" },
        { "name": "Land", "account_number": "10200", "account_type": "asset" },
        { "name": "Customers", "account_number": "11000", "account_type": "asset", "subtype": "accounts_receivable" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(
        preview["will_reuse"],
        json!([{ "name": "Customers", "account_number": "11000", "matched_by": "number" }])
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_gives_no_hint_when_an_account_for_percentage_tax_withheld_exists(
    app: Application,
) -> laravel::Result<()> {
    let hint = " Create another account with that subtype to record it.";
    for (slug, subtype, sentence) in [
        (
            "withheld-left-out",
            Some("prepaid_expenses"),
            "Percentage Tax Withheld (Form 2307) is left out: 12200 is used by Advances to Suppliers.",
        ),
        (
            "withheld-not-marked",
            None,
            "Advances to Suppliers (12200) is not marked as percentage tax withheld.",
        ),
    ] {
        for (status, hint) in [("active", ""), ("deactivated", hint)] {
            let slug = &format!("{slug}-{status}");
            let owner = blank_workspace(&app, slug).await?;
            let rows = json!([
                { "name": "Advances to Suppliers", "account_number": "12200", "account_type": "asset", "subtype": subtype },
                { "name": "3% Withheld", "account_number": "12900", "account_type": "asset", "subtype": "percentage_tax_withheld", "status": status }
            ]);
            import_rows(&app, &owner, slug, rows).await;
            let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
            assert_eq!(preview["warnings"], json!([format!("{sentence}{hint}")]), "{slug}");
        }
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_tax_payable_lines_do_not_use_another_account_on_their_numbers(app: Application) -> laravel::Result<()> {
    let slug = "income-tax-21200";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Income Tax Payable", "account_number": "21200", "account_type": "liability", "subtype": "tax_liability" },
        { "name": "Local Tax Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    for account in ["21201 Expanded Withholding Tax Payable", "21301 Percentage Tax Payable"] {
        assert!(added.iter().any(|a| a == account), "{account}: {added:?}");
    }
    assert_eq!(
        mapped_number(&stored_mappings(slug).await?, "tax:withholding_tax_payable"),
        Some("21201")
    );
    for code in ["EWT-WI010", "EWT-WC100", "EWT-WC120", "EWT-WC158", "EWT-WC160"] {
        assert_eq!(
            tax_code_account(slug, code).await?.as_deref(),
            Some("Expanded Withholding Tax Payable"),
            "{code}"
        );
    }
    assert_eq!(
        tax_code_account(slug, "NON-VAT-3").await?.as_deref(),
        Some("Percentage Tax Payable")
    );

    let slug = "local-tax-21300";
    let owner = blank_workspace(&app, slug).await?;
    let rows = json!([
        { "name": "Local Tax Payable", "account_number": "21300", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_8_percent").await;
    assert_eq!(
        preview["warnings"],
        json!(["Percentage Tax Payable is left out: 21300 is used by Local Tax Payable."])
    );
    Ok(())
}

/// Sets the VAT label and the tax code of an account that nothing else marks as exempt.
async fn label_account(slug: &str, number: &str, label: Option<&str>, code: Option<&str>) -> laravel::Result<()> {
    let (slug, number) = (slug.to_string(), number.to_string());
    let (label, code) = (label.map(str::to_string), code.map(str::to_string));
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET vat_classification = {label}, default_atc_code = {code},
                    is_vat_exempt = false, bir_income_category = NULL
             WHERE account_number = {number} AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

/// The sentences about the labels of the account on that number.
fn label_warnings(preview: &Value, number: &str) -> Vec<&'static str> {
    [
        ("Label", "keeps its VAT label."),
        ("Add", "has no tax code. Add PT010"),
        ("Remove", "keeps the 3% tax code PT010."),
    ]
    .into_iter()
    .filter(|(_, sentence)| warns_about(preview, &format!("({number}) {sentence}")))
    .map(|(name, _)| name)
    .collect()
}

#[laravel::test]
async fn the_preview_gives_the_label_sentences_of_the_table(app: Application) -> laravel::Result<()> {
    let slug = "label-table";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    let lists = [
        "philippines_smb",
        "philippines_smb_non_vat",
        "philippines_smb_8_percent",
        "general_small_business",
    ];
    let pt010 = Some("PT010");
    // For each list: 40100 and 40200, then 40300. The table is in docs/buwiz-forms-export.md.
    let table = [
        (
            Some("vatable"),
            None,
            [["", "Label"], ["Label, Add", "Label"], ["Label", "Label"]],
        ),
        (
            Some("vatable"),
            pt010,
            [
                ["Remove", "Label, Remove"],
                ["Label", "Label, Remove"],
                ["Label, Remove", "Label, Remove"],
            ],
        ),
        (
            Some("zero_rated"),
            None,
            [["Label", "Label"], ["Label, Add", "Label"], ["Label", "Label"]],
        ),
        (
            Some("zero_rated"),
            pt010,
            [
                ["Label, Remove", "Label, Remove"],
                ["Label", "Label, Remove"],
                ["Label, Remove", "Label, Remove"],
            ],
        ),
        (Some("vat_exempt"), None, [["Label", ""], ["", ""], ["", ""]]),
        (
            Some("vat_exempt"),
            pt010,
            [["Label, Remove", "Remove"], ["Remove", "Remove"], ["Remove", "Remove"]],
        ),
        (Some("non_vat"), None, [["Label", "Label"], ["Add", ""], ["", ""]]),
        (
            Some("non_vat"),
            pt010,
            [["Label, Remove", "Label, Remove"], ["", "Remove"], ["Remove", "Remove"]],
        ),
        (None, None, [["", ""], ["Add", ""], ["", ""]]),
        (
            None,
            pt010,
            [["Remove", "Remove"], ["", "Remove"], ["Remove", "Remove"]],
        ),
    ];
    for (label, code, cells) in table {
        for number in ["40100", "40200", "40300"] {
            label_account(slug, number, label, code).await?;
        }
        for (list, cell) in lists.into_iter().zip(cells.into_iter().chain([["", ""]])) {
            let preview = preview_preset(&app, &owner, slug, list).await;
            for (number, expected) in [("40100", cell[0]), ("40200", cell[0]), ("40300", cell[1])] {
                assert_eq!(
                    label_warnings(&preview, number).join(", "),
                    expected,
                    "{list} {number} {label:?} {code:?}: {preview}"
                );
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn a_list_without_vat_checks_the_sales_account_on_the_exempt_number(app: Application) -> laravel::Result<()> {
    let slug = "delivery-non-vat";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    rename_account(slug, "40300", "Delivery Income").await?;
    label_account(slug, "40300", Some("vatable"), None).await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert!(
        warns_about(&preview, "Delivery Income (40300) keeps its VAT label."),
        "{preview}"
    );
    Ok(())
}

#[laravel::test]
async fn the_preview_never_adds_pt010_to_exempt_sales(app: Application) -> laravel::Result<()> {
    let slug = "rice-sales";
    let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
    rename_account(slug, "40200", "Rice Sales").await?;
    for (label, is_exempt, category, expected) in [
        (Some("vat_exempt"), false, None, vec![]),
        (None, true, None, vec![]),
        (Some("non_vat"), false, Some("exempt_sales"), vec![]),
        (Some("non_vat"), false, Some("exempt_income"), vec![]),
        (Some("non_vat"), false, None, vec!["Add"]),
    ] {
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET vat_classification = {label}, is_vat_exempt = {is_exempt},
                        bir_income_category = {category}, default_atc_code = NULL
                 WHERE account_number = '40200' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
        assert_eq!(
            label_warnings(&preview, "40200"),
            expected,
            "{label:?} {is_exempt} {category:?}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn applying_a_list_that_only_links_tax_codes_tells_about_the_account(app: Application) -> laravel::Result<()> {
    let slug = "only-links";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE tax_codes SET account_id = NULL
             WHERE code = 'VAT-12' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await
    })
    .await?;
    let accounts = stored_accounts(slug).await?;
    let output_vat = accounts.iter().find(|(n, ..)| n == "21100").expect("Output VAT").1;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    let events = event::fake();
    apply_preset(&app, &owner, slug, &preview).await;
    events.assert_dispatched_where::<AccountUpdated>(|event| {
        event.action == "preset_applied" && event.account_id == output_vat
    });
    Ok(())
}

#[laravel::test]
async fn the_preview_gives_the_label_sentence_for_the_other_lines_of_the_table(
    app: Application,
) -> laravel::Result<()> {
    let slug = "other-lines";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    let vat = ["philippines_smb"].as_slice();
    let philippine = [
        "philippines_smb",
        "philippines_smb_non_vat",
        "philippines_smb_8_percent",
    ]
    .as_slice();
    let table = [
        ("12000", "vatable", vat),
        ("21100", "vatable", vat),
        ("21300", "non_vat", philippine),
        ("50100", "vatable", philippine),
        ("60100", "vatable", philippine),
        ("60200", "vatable", philippine),
        ("60300", "vatable", philippine),
        ("60400", "vatable", philippine),
        ("70100", "non_vat", philippine),
        ("80100", "non_vat", philippine),
    ];
    for label in [
        Some("vatable"),
        Some("zero_rated"),
        Some("vat_exempt"),
        Some("non_vat"),
        None,
    ] {
        for (number, ..) in table {
            label_account(slug, number, label, None).await?;
        }
        for list in philippine.iter().copied().chain(["general_small_business"]) {
            let preview = preview_preset(&app, &owner, slug, list).await;
            for (number, line_label, lists) in table {
                let expected: &[&str] = if lists.contains(&list) && label.is_some_and(|l| l != line_label) {
                    &["Label"]
                } else {
                    &[]
                };
                assert_eq!(
                    label_warnings(&preview, number),
                    expected,
                    "{list} {number} {label:?}: {preview}"
                );
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn an_expense_account_gets_the_label_sentence_on_its_number_or_by_its_name(
    app: Application,
) -> laravel::Result<()> {
    let slug = "own-expense-label";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    label_account(slug, "60100", Some("non_vat"), None).await?;
    let mut current = "60100";
    for (number, name, expected) in [
        ("60100", "Office Costs", vec!["Label"]),
        ("60900", "Salaries", vec![]),
        ("60900", "Operating Expenses", vec!["Label"]),
    ] {
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET account_number = {number}, name = {name}
                 WHERE account_number = {current} AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;
        current = number;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(
            mapped_number(&stored_mappings(slug).await?, "core:default_expense"),
            Some(number)
        );
        assert_eq!(label_warnings(&preview, number), expected, "{name}: {preview}");
    }
    Ok(())
}

#[laravel::test]
async fn an_account_that_a_list_made_stays_its_account_after_a_rename(app: Application) -> laravel::Result<()> {
    let slug = "renamed-percentage-tax";
    let owner = workspace_with_preset(&app, slug, "philippines_smb_8_percent").await?;
    rename_account(slug, "21300", "3% tax").await?;
    let again = preview_preset(&app, &owner, slug, "philippines_smb_8_percent").await;
    assert_eq!(again["warnings"], json!([]));
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb_non_vat").await?;
    assert!(added.is_empty(), "{added:?}");
    assert_eq!(tax_code_account(slug, "NON-VAT-3").await?.as_deref(), Some("3% tax"));

    let slug = "renamed-general";
    let owner = workspace_with_preset(&app, slug, "general_small_business").await?;
    for (number, name) in [
        ("12000", "Tax to claim"),
        ("21100", "Tax on sales"),
        ("21200", "Tax we withheld"),
    ] {
        rename_account(slug, number, name).await?;
    }
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert_eq!(
        added,
        [
            "12100 Creditable Withholding Tax (Form 2307)",
            "12200 Percentage Tax Withheld (Form 2307)",
            "21300 Percentage Tax Payable"
        ]
    );
    let mappings = stored_mappings(slug).await?;
    for (key, number) in [
        ("tax:input_vat", "12000"),
        ("tax:output_vat", "21100"),
        ("tax:withholding_tax_payable", "21200"),
    ] {
        assert_eq!(mapped_number(&mappings, key), Some(number), "{key}");
    }
    for (code, name) in [("VAT-12", "Tax on sales"), ("EWT-WC100", "Tax we withheld")] {
        assert_eq!(tax_code_account(slug, code).await?.as_deref(), Some(name), "{code}");
    }

    let slug = "changed-general";
    let owner = workspace_with_preset(&app, slug, "general_small_business").await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET name = 'SSS Payable', subtype = 'payroll_liabilities'
             WHERE account_number = '21200' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await
    })
    .await?;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    assert!(
        added.iter().any(|a| a == "21201 Expanded Withholding Tax Payable"),
        "{added:?}"
    );
    Ok(())
}

#[laravel::test]
async fn two_lines_can_share_an_account_by_a_mapping_and_by_its_number(app: Application) -> laravel::Result<()> {
    let slug = "shop-rent";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    remap(slug, "default_expense", "60200").await?;
    rename_account(slug, "60200", "Shop rent").await?;
    for on_conflict in ["error", "skip", "renumber"] {
        let resp = app
            .post(format!("/w/{slug}/accounts/presets/preview"))
            .acting_as(&owner)
            .json(json!({ "preset_id": "philippines_smb", "options": { "on_conflict": on_conflict } }))
            .await;
        resp.assert_status(200);
        let preview: Value = resp.json();
        assert_eq!(preview["warnings"], json!([]), "{on_conflict}");
        assert_eq!(preview["is_noop"], true, "{on_conflict}: {preview}");
    }
    Ok(())
}

async fn clear_subtype(slug: &str, number: &str) -> laravel::Result<()> {
    let (slug, number) = (slug.to_string(), number.to_string());
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET subtype = NULL
             WHERE account_number = {number} AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_preview_asks_for_the_subtype_of_an_account_that_a_line_uses(app: Application) -> laravel::Result<()> {
    let slug = "bank-without-subtype";
    let preset = "philippines_smb";
    let owner = workspace_with_preset(&app, slug, preset).await?;
    rename_account(slug, "10200", "BDO Savings").await?;
    clear_subtype(slug, "10200").await?;
    let sentence = "BDO Savings (10200) is not Cash in Bank from the template, so it gets no subtype. Choose its subtype if it is the same kind of account.";
    let preview = preview_preset(&app, &owner, slug, preset).await;
    assert_eq!(preview["warnings"], json!([sentence]));
    assert_eq!(preview["will_fill_subtype"], json!([]));

    remap(slug, "default_cash", "10200").await?;
    let preview = preview_preset(&app, &owner, slug, preset).await;
    assert_eq!(preview["warnings"], json!([sentence]), "two lines share the account");

    rename_account(slug, "10200", "Cash in Bank").await?;
    let preview = preview_preset(&app, &owner, slug, preset).await;
    assert_eq!(preview["warnings"], json!([]));
    assert_eq!(
        preview["will_fill_subtype"],
        json!([{ "name": "Cash in Bank", "subtype": "bank" }])
    );

    let slug = "code-without-subtype";
    let preset = "philippines_smb_non_vat";
    let owner = workspace_with_preset(&app, slug, preset).await?;
    rename_account(slug, "21300", "3% tax").await?;
    clear_subtype(slug, "21300").await?;
    assert_eq!(tax_code_account(slug, "NON-VAT-3").await?.as_deref(), Some("3% tax"));
    let preview = preview_preset(&app, &owner, slug, preset).await;
    assert_eq!(
        preview["warnings"],
        json!([
            "3% tax (21300) is not Percentage Tax Payable from the template, so it gets no subtype. Choose its subtype if it is the same kind of account."
        ])
    );
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_line_reads_the_subtype_that_the_same_plan_gives_to_an_account(app: Application) -> laravel::Result<()> {
    for (slug, name, number, account_type, subtype, key, mapped, added) in [
        (
            "rent-on-expenses",
            "Rent Expense",
            "60100",
            "expense",
            "rent",
            "default_expense",
            "60101",
            Some("60101 Operating Expenses"),
        ),
        (
            "service-on-sales",
            "Service Revenue",
            "40100",
            "revenue",
            "service_revenue",
            "default_revenue",
            "40101",
            Some("40101 Sales Revenue - Vatable"),
        ),
        (
            "bank-on-cash",
            "Cash in Bank",
            "10100",
            "asset",
            "bank",
            "default_cash",
            "10100",
            None,
        ),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([{ "name": name, "account_number": number, "account_type": account_type }]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(
            preview["will_fill_subtype"],
            json!([{ "name": name, "subtype": subtype }])
        );
        assert!(!warns_about(&preview, "gets no subtype"), "{preview}");
        apply_preset(&app, &owner, slug, &preview).await;
        let mappings = stored_mappings(slug).await?;
        assert_eq!(mapped_number(&mappings, &format!("core:{key}")), Some(mapped), "{slug}");
        let accounts = account_names(slug).await?;
        let on_next_number = accounts.iter().find(|a| a.starts_with(&number.replace("100", "101")));
        assert_eq!(on_next_number.map(String::as_str), added, "{slug}");
    }
    Ok(())
}

/// Every name of a list stands on the number of the next line with the same type, without a subtype.
#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn applying_a_list_once_is_enough_when_names_and_numbers_are_mixed(app: Application) -> laravel::Result<()> {
    let presets = [
        "philippines_smb",
        "philippines_smb_non_vat",
        "philippines_smb_8_percent",
        "general_small_business",
    ];
    for (index, preset) in presets.into_iter().enumerate() {
        let source = format!("lines-{index}");
        workspace_with_preset(&app, &source, preset).await?;
        let lines: Vec<(String, String, String)> = with_admin_context(async move || {
            db::query!(
                "SELECT a.account_type, a.account_number, a.name
                 FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
                 WHERE w.slug = {source} ORDER BY a.account_number"
            )
            .select_as()
            .await
        })
        .await?;
        let mixed: Vec<Value> = lines
            .iter()
            .map(|(account_type, number, name)| {
                let same_type: Vec<_> = lines.iter().filter(|line| line.0 == *account_type).collect();
                let position = same_type.iter().position(|line| line.1 == *number).expect("line");
                let next = &same_type[(position + 1) % same_type.len()].1;
                json!({ "name": name, "account_number": next, "account_type": account_type })
            })
            .collect();
        let every_second = |rest: usize| mixed.iter().skip(rest).step_by(2).cloned().collect::<Vec<_>>();
        let mut with_deactivated = mixed.clone();
        for row in with_deactivated.iter_mut().step_by(2) {
            row["status"] = json!("deactivated");
        }
        let parts = [mixed.clone(), every_second(0), every_second(1), with_deactivated];
        for (part, rows) in parts.into_iter().enumerate() {
            for on_conflict in ["renumber", "skip"] {
                let slug = format!("mixed-{index}-{part}-{on_conflict}");
                let owner = blank_workspace(&app, &slug).await?;
                import_rows(&app, &owner, &slug, json!(rows)).await;
                apply_with(&app, &owner, &slug, preset, on_conflict).await;
                for next in presets {
                    apply_with(&app, &owner, &slug, next, on_conflict).await;
                }
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_3_percent_list_adds_pt010_to_ordinary_sales_on_the_exempt_number(app: Application) -> laravel::Result<()> {
    let slug = "delivery-without-code";
    let preset = "philippines_smb_non_vat";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    use_exempt_number_for_delivery(slug).await?;
    label_account(slug, "40300", Some("non_vat"), None).await?;
    let preview = preview_preset(&app, &owner, slug, preset).await;
    assert!(
        warns_about(
            &preview,
            "Delivery Income (40300) has no tax code. Add PT010 on the account if the business pays the 3% percentage tax."
        ),
        "{preview}"
    );

    label_account(slug, "40300", Some("vat_exempt"), Some("PT010")).await?;
    let preview = preview_preset(&app, &owner, slug, preset).await;
    assert!(
        warns_about(
            &preview,
            "Delivery Income (40300) keeps the 3% tax code PT010. Remove it if its income does not take the 3% percentage tax, such as VAT-exempt sales, interest or capital gains."
        ),
        "{preview}"
    );
    Ok(())
}

#[laravel::test]
async fn the_vat_list_asks_to_remove_pt010_after_the_label_is_changed(app: Application) -> laravel::Result<()> {
    let slug = "now-registered";
    let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
    accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    label_account(slug, "40100", Some("vatable"), Some("PT010")).await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(label_warnings(&preview, "40100"), ["Remove"]);
    assert!(
        warns_about(
            &preview,
            "Sales Revenue (40100) keeps the 3% tax code PT010. Remove it if the business is registered for VAT."
        ),
        "{preview}"
    );
    Ok(())
}

/// Makes the account on 40300 an ordinary sales account.
async fn use_exempt_number_for_delivery(slug: &str) -> laravel::Result<()> {
    let slug = slug.to_string();
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET name = 'Delivery Income', subtype = 'sales_revenue'
             WHERE account_number = '40300' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

async fn set_income_category(slug: &str, number: &str, category: Option<&str>) -> laravel::Result<()> {
    let (slug, number, category) = (slug.to_string(), number.to_string(), category.map(str::to_string));
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET bir_income_category = {category}
             WHERE account_number = {number} AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_income_category_says_whether_pt010_belongs_on_an_account(app: Application) -> laravel::Result<()> {
    // Whether the 3% tax is on the category. The table is in docs/buwiz-forms-export.md.
    let categories = [
        ("sales_of_goods_and_services", true),
        ("gross_sales_goods", true),
        ("gross_receipts_services", true),
        ("professional_and_service_fees", true),
        ("exempt_sales", false),
        ("rental_income", true),
        ("other_taxable_income", false),
        ("capital_gains", false),
        ("income_under_final_tax", false),
        ("exempt_income", false),
    ];
    let form = include_str!("../resources/js/lib/coa.ts");
    let options = form
        .split("const BIR_INCOME_OPTIONS")
        .nth(1)
        .and_then(|rest| rest.split("];").next())
        .expect("income categories of the form");
    let of_the_form: Vec<&str> = options
        .split("value: '")
        .skip(1)
        .filter_map(|option| option.split('\'').next())
        .collect();
    assert_eq!(of_the_form, categories.map(|(category, _)| category));

    let slug = "category-table";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    use_exempt_number_for_delivery(slug).await?;
    let others = [(None, true), (Some("Grants"), false)];
    let categories = categories.map(|(category, takes_tax)| (Some(category), takes_tax));
    for (category, takes_tax) in categories.into_iter().chain(others) {
        for code in [None, Some("PT010")] {
            for number in ["40100", "40300"] {
                label_account(slug, number, Some("non_vat"), code).await?;
                set_income_category(slug, number, category).await?;
            }
            let has_code = code.is_some();
            let in_3_percent_list = match (takes_tax, has_code) {
                (true, false) => vec!["Add"],
                (false, true) => vec!["Remove"],
                _ => vec![],
            };
            for (list, expected) in [
                (
                    "philippines_smb",
                    if has_code {
                        vec!["Label", "Remove"]
                    } else {
                        vec!["Label"]
                    },
                ),
                ("philippines_smb_non_vat", in_3_percent_list),
                (
                    "philippines_smb_8_percent",
                    if has_code { vec!["Remove"] } else { vec![] },
                ),
                ("general_small_business", vec![]),
            ] {
                let preview = preview_preset(&app, &owner, slug, list).await;
                for number in ["40100", "40300"] {
                    assert_eq!(
                        label_warnings(&preview, number),
                        expected,
                        "{list} {number} {category:?} {code:?}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[laravel::test]
async fn the_3_percent_list_keeps_pt010_off_bank_interest(app: Application) -> laravel::Result<()> {
    let slug = "bank-interest";
    let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
    let rows = json!([
        { "name": "Bank Interest", "account_number": "40300", "account_type": "revenue", "subtype": "sales_revenue" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    for (code, expected) in [(None, vec![]), (Some("PT010"), vec!["Remove"])] {
        label_account(slug, "40300", Some("non_vat"), code).await?;
        set_income_category(slug, "40300", Some("income_under_final_tax")).await?;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
        assert_eq!(label_warnings(&preview, "40300"), expected, "{preview}");
    }
    Ok(())
}

#[laravel::test]
async fn an_account_with_the_name_of_a_line_gets_its_subtype_when_the_line_uses_another(
    app: Application,
) -> laravel::Result<()> {
    for (slug, number, name, subtype, key, other) in [
        (
            "own-cash",
            "10100",
            "Cash on Hand",
            "cash",
            "default_cash",
            json!({ "name": "GCash", "account_number": "10300", "account_type": "asset", "subtype": "cash" }),
        ),
        (
            "own-bank",
            "10200",
            "Cash in Bank",
            "bank",
            "default_bank",
            json!({ "name": "BDO Savings", "account_number": "10400", "account_type": "asset", "subtype": "bank" }),
        ),
        (
            "own-withholding",
            "21200",
            "Expanded Withholding Tax Payable",
            "tax_liability",
            "withholding_tax_payable",
            json!({ "name": "BIR Payable", "account_number": "21250", "account_type": "liability", "subtype": "tax_liability" }),
        ),
    ] {
        let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
        import_rows(&app, &owner, slug, json!([other])).await;
        clear_subtype(slug, number).await?;
        remap(slug, key, other["account_number"].as_str().expect("number")).await?;
        let mappings = stored_mappings(slug).await?;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(
            preview["will_fill_subtype"],
            json!([{ "name": name, "subtype": subtype }]),
            "{slug}"
        );
        assert_eq!(preview["will_create"], json!([]), "{slug}");
        assert_eq!(preview["warnings"], json!([]), "{slug}");
        apply_preset(&app, &owner, slug, &preview).await;
        assert_eq!(stored_mappings(slug).await?, mappings, "{slug}");
    }

    let slug = "own-percentage-tax";
    let owner = workspace_with_preset(&app, slug, "philippines_smb_8_percent").await?;
    let rows = json!([
        { "name": "BIR Payable", "account_number": "21350", "account_type": "liability", "subtype": "tax_liability" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    store_tax_code(slug, "NON-VAT-3", Some("21350")).await?;
    clear_subtype(slug, "21300").await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert_eq!(
        preview["will_fill_subtype"],
        json!([{ "name": "Percentage Tax Payable", "subtype": "tax_liability" }])
    );
    apply_preset(&app, &owner, slug, &preview).await;
    assert_eq!(
        tax_code_account(slug, "NON-VAT-3").await?.as_deref(),
        Some("BIR Payable")
    );
    Ok(())
}

#[laravel::test]
async fn an_account_that_stays_on_the_exempt_number_is_checked_like_ordinary_sales(
    app: Application,
) -> laravel::Result<()> {
    let slug = "delivery-stays";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    use_exempt_number_for_delivery(slug).await?;
    let stays = "40300 Delivery Income stays as it is, so VAT-Exempt Sales is not added.";
    let keeps_label = "Delivery Income (40300) keeps its VAT label. Change it on the account if the business changed its VAT registration.";
    let keeps_code =
        "Delivery Income (40300) keeps the 3% tax code PT010. Remove it if the business is registered for VAT.";
    // The cells of 40100 and 40200 for the VAT list, and those of 40300 with a VAT-exempt label. The table is in docs/buwiz-forms-export.md.
    for (label, code, expected) in [
        (Some("vatable"), None, vec![stays]),
        (Some("vatable"), Some("PT010"), vec![stays, keeps_code]),
        (Some("zero_rated"), None, vec![stays, keeps_label]),
        (Some("zero_rated"), Some("PT010"), vec![stays, keeps_label, keeps_code]),
        (Some("vat_exempt"), None, vec![stays]),
        (Some("vat_exempt"), Some("PT010"), vec![stays, keeps_code]),
        (Some("non_vat"), None, vec![stays, keeps_label]),
        (Some("non_vat"), Some("PT010"), vec![stays, keeps_label, keeps_code]),
        (None, None, vec![stays]),
        (None, Some("PT010"), vec![stays, keeps_code]),
    ] {
        label_account(slug, "40300", label, code).await?;
        set_income_category(slug, "40300", Some("sales_of_goods_and_services")).await?;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(preview["warnings"], json!(expected), "{label:?} {code:?}");
    }
    Ok(())
}

#[laravel::test]
async fn the_3_percent_list_keeps_pt010_off_the_exempt_sales_of_the_general_list(
    app: Application,
) -> laravel::Result<()> {
    let slug = "general-tax-exempt";
    let owner = workspace_with_preset(&app, slug, "general_small_business").await?;
    for (name, subtype) in [
        ("Tax-Exempt Sales", "exempt_sales"),
        ("Rice", "exempt_sales"),
        ("VAT-Exempt Sales", "sales"),
    ] {
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET name = {name}, subtype = {subtype}
                 WHERE account_number = '40300' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;
        for (code, expected) in [(None, vec![]), (Some("PT010"), vec!["Remove"])] {
            label_account(slug, "40300", None, code).await?;
            let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
            assert_eq!(label_warnings(&preview, "40300"), expected, "{name}: {preview}");
        }
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn a_new_number_is_never_the_number_of_another_line(app: Application) -> laravel::Result<()> {
    let slug = "many-inventories";
    let owner = blank_workspace(&app, slug).await?;
    let rows: Vec<Value> = (12000..12100)
        .map(|number| {
            json!({ "name": format!("Inventory {number}"), "account_number": number.to_string(), "account_type": "asset", "subtype": "inventory" })
        })
        .collect();
    import_rows(&app, &owner, slug, json!(rows)).await;
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
    for account in [
        "12101 Input VAT Receivable",
        "12100 Creditable Withholding Tax (Form 2307)",
        "12200 Percentage Tax Withheld (Form 2307)",
    ] {
        assert!(added.iter().any(|a| a == account), "{account}: {added:?}");
    }
    Ok(())
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn the_preview_gives_the_rename_hint_for_the_tax_payable_lines(app: Application) -> laravel::Result<()> {
    let preset = "philippines_smb_non_vat";
    for (slug, name, number, new_number, line) in [
        (
            "ewt-payable",
            "EWT Payable",
            "21200",
            "21201",
            "Expanded Withholding Tax Payable",
        ),
        ("tax-3-payable", "3% Tax", "21300", "21301", "Percentage Tax Payable"),
    ] {
        let owner = blank_workspace(&app, slug).await?;
        let rows = json!([
            { "name": name, "account_number": number, "account_type": "liability", "subtype": "tax_liability" }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        let preview = preview_preset(&app, &owner, slug, preset).await;
        assert_eq!(
            preview["warnings"],
            json!([format!(
                "{name} ({number}) is not {line} from the template, so {line} gets the number {new_number}. To use {name} instead, rename it to \"{line}\" first."
            )])
        );
        rename_account(slug, number, line).await?;
        let added = accounts_added_by(&app, &owner, slug, preset).await?;
        assert!(added.iter().all(|a| !a.contains(line)), "{added:?}");
    }
    Ok(())
}

#[laravel::test]
async fn a_sales_account_of_a_mapping_is_checked_without_an_account_on_40100(app: Application) -> laravel::Result<()> {
    let slug = "carwash-only";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    let rows = json!([
        { "name": "Carwash Income", "account_number": "41000", "account_type": "revenue", "subtype": "sales" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    remap(slug, "default_revenue", "41000").await?;
    label_account(slug, "41000", Some("vatable"), None).await?;
    with_admin_context(async move || {
        db::query!(
            "DELETE FROM accounts WHERE account_number = '40100'
               AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .delete()
        .await
    })
    .await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
    assert_eq!(label_warnings(&preview, "41000"), ["Label", "Add"]);
    let added = accounts_added_by(&app, &owner, slug, "philippines_smb_non_vat").await?;
    assert!(added.iter().all(|a| !a.starts_with("40100")), "{added:?}");
    Ok(())
}

#[laravel::test]
async fn an_account_of_two_sales_lines_is_checked_once(app: Application) -> laravel::Result<()> {
    let slug = "exempt-default";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    remap(slug, "default_revenue", "40300").await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(preview["warnings"], json!([]), "on 40300");

    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET account_number = '40900'
             WHERE account_number = '40300' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
        )
        .update()
        .await
    })
    .await?;
    let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
    assert_eq!(preview["warnings"], json!([]), "on another number");
    Ok(())
}

#[laravel::test]
async fn exempt_sales_with_another_name_keep_their_label(app: Application) -> laravel::Result<()> {
    for (slug, label, is_exempt, category) in [
        ("rice-all", Some("vat_exempt"), false, Some("exempt_sales")),
        ("rice-category", None, false, Some("exempt_sales")),
        ("rice-income", None, false, Some("exempt_income")),
        ("rice-mark", None, true, None),
        ("rice-label", Some("vat_exempt"), false, None),
    ] {
        let owner = workspace_with_preset(&app, slug, "philippines_smb_non_vat").await?;
        let rows = json!([
            { "name": "Rice Sales", "account_number": "40300", "account_type": "revenue", "subtype": "sales_revenue" }
        ]);
        import_rows(&app, &owner, slug, rows).await;
        with_admin_context(async move || {
            db::query!(
                "UPDATE accounts SET vat_classification = {label}, is_vat_exempt = {is_exempt},
                        bir_income_category = {category}
                 WHERE account_number = '40300' AND workspace_id = (SELECT id FROM workspaces WHERE slug = {slug})"
            )
            .update()
            .await
        })
        .await?;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb_non_vat").await;
        assert_eq!(
            label_warnings(&preview, "40300"),
            Vec::<&str>::new(),
            "{slug}: {preview}"
        );

        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(
            label_warnings(&preview, "40300"),
            Vec::<&str>::new(),
            "{slug}: {preview}"
        );
        assert!(
            warns_about(
                &preview,
                "40300 Rice Sales stays as it is, so VAT-Exempt Sales is not added."
            ),
            "{slug}: {preview}"
        );
        let added = accounts_added_by(&app, &owner, slug, "philippines_smb").await?;
        assert!(
            added.iter().all(|a| !a.contains("VAT-Exempt Sales")),
            "{slug}: {added:?}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_mapped_exempt_sales_account_keeps_its_label_in_the_vat_list(app: Application) -> laravel::Result<()> {
    let slug = "mapped-exempt";
    let owner = workspace_with_preset(&app, slug, "philippines_smb").await?;
    let rows = json!([
        { "name": "Rice Sales", "account_number": "40900", "account_type": "revenue", "subtype": "sales_revenue" }
    ]);
    import_rows(&app, &owner, slug, rows).await;
    remap(slug, "default_revenue", "40900").await?;
    for (label, expected) in [("vat_exempt", vec![]), ("non_vat", vec!["Label"])] {
        label_account(slug, "40900", Some(label), None).await?;
        let preview = preview_preset(&app, &owner, slug, "philippines_smb").await;
        assert_eq!(label_warnings(&preview, "40900"), expected, "{label}: {preview}");
    }
    Ok(())
}
