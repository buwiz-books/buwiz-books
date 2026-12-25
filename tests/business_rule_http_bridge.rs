use app::models::{User, WorkspaceRole};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn create_user(email: &str, name: &str) -> User {
    let password = Password::from("RuleBridge!2026");
    create!(User {
        name,
        email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
    .expect("create user")
}

async fn create_workspace(app: &Application, owner: &User, name: &str, slug: &str) -> Uuid {
    let response = app
        .post("/workspaces")
        .acting_as(owner)
        .json(json!({
            "name": name,
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "coa_preset": "philippines_smb",
        }))
        .await;
    response.assert_status(201);
    response.json()["workspace"]["id"]
        .as_str()
        .expect("workspace id")
        .parse()
        .expect("uuid")
}

async fn add_member(workspace_id: Uuid, user_id: i64, role: WorkspaceRole) {
    let id = str::uuid();
    let role = role.as_str().to_string();
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({id}, {workspace_id}, {user_id}, {role})"
    )
    .insert()
    .await
    .expect("add workspace member");
}

async fn stage_items(app: &Application, owner: &User, slug: &str, key: &str) -> Vec<Value> {
    let csv = concat!(
        "date,description,amount,reference,payee,currency,external_line_id\n",
        "2026-12-01,HILLTOP FUEL,-54.20,REF-1,Hilltop,PHP,line-1\n",
        "2026-12-02,HILLTOP FUEL,-55.20,REF-2,Hilltop,PHP,line-2\n"
    );
    stage_csv(app, owner, slug, key, csv).await
}

async fn stage_csv(app: &Application, owner: &User, slug: &str, key: &str, csv: &str) -> Vec<Value> {
    let upload = app
        .post(format!("/w/{slug}/ingestion/uploads"))
        .acting_as(owner)
        .json(json!({
            "ingestion_idempotency_key": key,
            "filename": "rules.csv",
            "csv_content": csv,
            "date_format": "YYYY-MM-DD",
        }))
        .await;
    upload.assert_status(201);
    let envelope_id = upload.json()["upload"]["envelope_id"]
        .as_str()
        .expect("envelope id")
        .to_string();
    let items = app
        .get(format!("/w/{slug}/ingestion/items?envelope_id={envelope_id}"))
        .acting_as(owner)
        .await;
    items.assert_status(200);
    items.json()["items"].as_array().expect("items").clone()
}

async fn expense_account_id(app: &Application, owner: &User, slug: &str) -> String {
    let response = app.get(format!("/w/{slug}/rules")).acting_as(owner).await;
    response.assert_status(200);
    response.json()["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|account| account["account_type"] == "expense")
        .expect("expense account")["id"]
        .as_str()
        .expect("account id")
        .to_string()
}

fn category_ast(account_id: &str) -> Value {
    json!({
        "schema_version": 1,
        "evaluator_version": 1,
        "normalizer_version": 1,
        "condition": {"all": [{"field": "direction", "op": "eq", "value": "outflow"}]},
        "actions": [{"family": "assign_category", "target_account_id": account_id}],
    })
}

fn tag_ast(tag: &str) -> Value {
    json!({
        "schema_version": 1,
        "evaluator_version": 1,
        "normalizer_version": 1,
        "condition": {"all": [{"field": "description_normalized", "op": "contains_token", "value": "hilltop"}]},
        "actions": [{"family": "add_tag", "tags": [tag]}],
    })
}

fn create_payload(account_id: &str, key: &str) -> Value {
    json!({
        "name": "Fuel outflows",
        "priority": 10,
        "ast": category_ast(account_id),
        "idempotency_key": key,
    })
}

async fn create_rule(app: &Application, owner: &User, slug: &str, account_id: &str, key: &str) -> Value {
    let response = app
        .post(format!("/w/{slug}/rules"))
        .acting_as(owner)
        .json(create_payload(account_id, key))
        .await;
    response.assert_status(201);
    response.json().clone()
}

async fn shown_version_id(app: &Application, user: &User, slug: &str, rule_id: &str) -> Value {
    let detail = app.get(format!("/w/{slug}/rules/{rule_id}")).acting_as(user).await;
    detail.assert_status(200);
    let detail = detail.json();
    [
        &detail["rule"]["revision_version_id"],
        &detail["rule"]["approved_version_id"],
        &detail["versions"][0]["id"],
    ]
    .into_iter()
    .find(|id| !id.is_null())
    .expect("shown version")
    .clone()
}

async fn lifecycle_version(app: &Application, user: &User, slug: &str, rule_id: &str) -> Value {
    let detail = app.get(format!("/w/{slug}/rules/{rule_id}")).acting_as(user).await;
    detail.assert_status(200);
    detail.json()["rule"]["lifecycle_version"].clone()
}

async fn transition_rule(app: &Application, owner: &User, slug: &str, rule_id: &str, target: &str, key: &str) -> Value {
    let response = app
        .post(format!("/w/{slug}/rules/{rule_id}/transitions"))
        .acting_as(owner)
        .json(json!({
            "version_id": shown_version_id(app, owner, slug, rule_id).await,
            "lifecycle_version": lifecycle_version(app, owner, slug, rule_id).await,
            "target_status": target,
            "reason": null,
            "idempotency_key": key,
        }))
        .await;
    response.assert_status(200);
    response.json().clone()
}

async fn live_rule_with_submitted_revision(app: &Application, owner: &User, slug: &str) -> (String, Value) {
    let account_id = expense_account_id(app, owner, slug).await;
    let created = create_rule(app, owner, slug, &account_id, "live-create").await;
    let rule_id = created["rule_id"].as_str().expect("rule id").to_string();
    for target in ["pending_approval", "approved", "enabled"] {
        transition_rule(app, owner, slug, &rule_id, target, &format!("live-{target}")).await;
    }
    let revised = app
        .post(format!("/w/{slug}/rules/{rule_id}/revisions"))
        .acting_as(owner)
        .json(json!({
            "name": "Fuel tags",
            "priority": 20,
            "ast": tag_ast("fuel"),
            "base_version_id": created["version_id"],
            "idempotency_key": "live-revise",
        }))
        .await;
    revised.assert_status(201);
    transition_rule(app, owner, slug, &rule_id, "pending_approval", "live-submit-revision").await;
    (rule_id, revised.json()["version_id"].clone())
}

#[laravel::test]
async fn rules_index_detail_and_create_enforce_authz_and_workspace_scope(app: Application) {
    let owner = create_user("rules-owner@example.com", "Rules Owner").await;
    let viewer = create_user("rules-viewer@example.com", "Rules Viewer").await;
    let ws_id = create_workspace(&app, &owner, "Rules Bridge Co", "rules-bridge").await;
    add_member(ws_id, viewer.id as i64, WorkspaceRole::Viewer).await;
    let account_id = expense_account_id(&app, &owner, "rules-bridge").await;

    app.get("/w/rules-bridge/rules")
        .header("Accept", "application/json")
        .await
        .assert_status(401);
    let page = app
        .get("/w/rules-bridge/rules")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    page.assert_status(200);
    page.assert_inertia()
        .component("Rules/Index")
        .equals("can_draft", true)
        .equals("can_post", true);
    let viewer_page = app
        .get("/w/rules-bridge/rules")
        .acting_as(&viewer)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await;
    viewer_page
        .assert_inertia()
        .equals("can_draft", false)
        .equals("can_post", false);

    let viewer_create = app
        .post("/w/rules-bridge/rules")
        .acting_as(&viewer)
        .json(create_payload(&account_id, "viewer-create"))
        .await;
    viewer_create.assert_status(403);

    let created_body = create_rule(&app, &owner, "rules-bridge", &account_id, "create-one").await;
    let rule_id = created_body["rule_id"].as_str().expect("rule id").to_string();
    assert_eq!(created_body["status"], "draft");
    assert_eq!(created_body["version_number"], 1);
    assert!(!created_body["canonical_sha256"].as_str().expect("hash").is_empty());

    let replay = app
        .post("/w/rules-bridge/rules")
        .acting_as(&owner)
        .json(create_payload(&account_id, "create-one"))
        .await;
    replay.assert_status(201);
    assert_eq!(replay.json()["idempotent_replay"], true);

    let conflict = app
        .post("/w/rules-bridge/rules")
        .acting_as(&owner)
        .json(json!({
            "name": "Different rule",
            "priority": 10,
            "ast": category_ast(&account_id),
            "idempotency_key": "create-one",
        }))
        .await;
    conflict.assert_status(409);

    let reserved = app
        .post("/w/rules-bridge/rules")
        .acting_as(&owner)
        .json(create_payload(&account_id, "learned-feedback:user-squat"))
        .await;
    reserved.assert_status(422);
    assert_eq!(reserved.json()["code"], "business_rule_reserved_idempotency_namespace");

    let list = app.get("/w/rules-bridge/rules").acting_as(&viewer).await;
    list.assert_status(200);
    let rules = list.json()["rules"].as_array().expect("rules").clone();
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0]["id"], rule_id);
    assert_eq!(rules[0]["provenance_summary"]["name"], "Fuel outflows");
    assert_eq!(list.json()["versions"].as_array().expect("versions").len(), 1);
    assert!(!list.json()["accounts"].as_array().expect("accounts").is_empty());
    assert!(
        list.json()["simulation_summaries"]
            .as_array()
            .expect("simulation summaries")
            .is_empty()
    );

    let detail = app
        .get(format!("/w/rules-bridge/rules/{rule_id}"))
        .acting_as(&viewer)
        .await;
    detail.assert_status(200);
    assert_eq!(detail.json()["rule"]["status"], "draft");
    assert_eq!(
        detail.json()["versions"][0]["canonical_sha256"],
        created_body["canonical_sha256"]
    );
    assert!(!detail.json()["events"].as_array().expect("events").is_empty());

    create_workspace(&app, &owner, "Rules Other Co", "rules-other").await;
    let cross = app
        .get(format!("/w/rules-other/rules/{rule_id}"))
        .acting_as(&owner)
        .await;
    cross.assert_status(404);
}

#[laravel::test]
async fn rule_revision_and_lifecycle_transitions_are_exact_and_authorized(app: Application) {
    let owner = create_user("rules-lifecycle@example.com", "Lifecycle Owner").await;
    let viewer = create_user("rules-lifecycle-viewer@example.com", "Lifecycle Viewer").await;
    let ws_id = create_workspace(&app, &owner, "Lifecycle Co", "rules-lifecycle").await;
    add_member(ws_id, viewer.id as i64, WorkspaceRole::Viewer).await;
    let account_id = expense_account_id(&app, &owner, "rules-lifecycle").await;
    let created = create_rule(&app, &owner, "rules-lifecycle", &account_id, "lifecycle-create").await;
    let rule_id = created["rule_id"].as_str().expect("rule id").to_string();
    let first_hash = created["canonical_sha256"].as_str().expect("first hash").to_string();

    let revision = app
        .post(format!("/w/rules-lifecycle/rules/{rule_id}/revisions"))
        .acting_as(&owner)
        .json(json!({
            "name": "Fuel tags",
            "priority": 20,
            "ast": tag_ast("fuel"),
            "base_version_id": created["version_id"],
            "idempotency_key": "lifecycle-edit",
        }))
        .await;
    revision.assert_status(201);
    assert_eq!(revision.json()["version_number"], 2);
    assert_ne!(revision.json()["canonical_sha256"], first_hash);

    let shown = lifecycle_version(&app, &owner, "rules-lifecycle", &rule_id).await;

    let unknown_target = app
        .post(format!("/w/rules-lifecycle/rules/{rule_id}/transitions"))
        .acting_as(&owner)
        .json(json!({
            "version_id": revision.json()["version_id"],
            "lifecycle_version": shown,
            "target_status": "archived",
            "reason": null,
            "idempotency_key": "unknown-target",
        }))
        .await;
    unknown_target.assert_status(422);

    let invalid = app
        .post(format!("/w/rules-lifecycle/rules/{rule_id}/transitions"))
        .acting_as(&owner)
        .json(json!({
            "version_id": revision.json()["version_id"],
            "lifecycle_version": shown,
            "target_status": "enabled",
            "reason": null,
            "idempotency_key": "invalid-enable",
        }))
        .await;
    invalid.assert_status(409);

    let viewer_submit = app
        .post(format!("/w/rules-lifecycle/rules/{rule_id}/transitions"))
        .acting_as(&viewer)
        .json(json!({
            "version_id": revision.json()["version_id"],
            "lifecycle_version": shown,
            "target_status": "pending_approval",
            "reason": null,
            "idempotency_key": "viewer-submit",
        }))
        .await;
    viewer_submit.assert_status(403);

    let submit = transition_rule(&app, &owner, "rules-lifecycle", &rule_id, "pending_approval", "submit").await;
    assert_eq!(submit["status"], "pending_approval");
    let approve = transition_rule(&app, &owner, "rules-lifecycle", &rule_id, "approved", "approve").await;
    assert_eq!(approve["status"], "approved");
    let enable = transition_rule(&app, &owner, "rules-lifecycle", &rule_id, "enabled", "enable").await;
    assert_eq!(enable["status"], "enabled");
    let disable = transition_rule(&app, &owner, "rules-lifecycle", &rule_id, "disabled", "disable").await;
    assert_eq!(disable["status"], "disabled");

    let detail = app
        .get(format!("/w/rules-lifecycle/rules/{rule_id}"))
        .acting_as(&owner)
        .await;
    detail.assert_status(200);
    assert_eq!(detail.json()["versions"].as_array().expect("versions").len(), 2);
    assert_eq!(detail.json()["approvals"].as_array().expect("approvals").len(), 1);
    assert_eq!(detail.json()["rule"]["status"], "disabled");
}

#[laravel::test]
async fn recent_scans_skip_oversized_rows_without_truncating_or_explaining_them(app: Application) {
    let owner = create_user("long@example.com", "Scan Owner").await;
    create_workspace(&app, &owner, "Long Co", "long-co").await;
    let csv = format!(
        "date,description,amount,reference,payee,currency,external_line_id\n\
         2026-12-01,{},-54.20,REF-1,Hilltop,PHP,line-1\n",
        "x".repeat(1025)
    );
    stage_items(&app, &owner, "long-co", "standard").await;
    let oversized = stage_csv(&app, &owner, "long-co", "long", &csv).await;
    let path = "/w/long-co/rules/scans";
    for body in [json!({}), json!({"draft":{"ast":tag_ast("fuel"),"priority":0}})] {
        let response = app.post(path).acting_as(&owner).json(body).await;
        response.assert_status(200);
        let scan = response.json();
        assert_eq!(scan["skipped"], 1);
        let rows = scan["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r["ingestion_item_id"] != oversized[0]["id"]));
    }
    app.post(path)
        .acting_as(&owner)
        .json(json!({"item_id":oversized[0]["id"],"explain":true}))
        .await
        .assert_status(422);
}

#[laravel::test]
async fn editor_and_scan_are_scoped_and_drafts_do_not_change_enabled_outputs(app: Application) {
    let owner = create_user("scan@example.com", "Scan Owner").await;
    let viewer = create_user("scan-viewer@example.com", "Scan Viewer").await;
    let ws_id = create_workspace(&app, &owner, "Scan Co", "scan-co").await;
    create_workspace(&app, &owner, "Second Co", "other-co").await;
    add_member(ws_id, viewer.id as i64, WorkspaceRole::Viewer).await;
    let account = expense_account_id(&app, &owner, "scan-co").await;
    let items = stage_items(&app, &owner, "scan-co", "scan-upload").await;
    let item = &items[0]["id"];
    let path = "/w/scan-co/rules/scans";
    app.post(path).json(json!({})).await.assert_status(401);
    app.post(path)
        .acting_as(&viewer)
        .json(json!({}))
        .await
        .assert_status(403);
    app.get("/w/scan-co/rules/new")
        .acting_as(&viewer)
        .await
        .assert_status(403);
    app.get("/w/scan-co/rules/new")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
        .assert_inertia()
        .component("Rules/Editor");
    app.post("/w/other-co/rules/scans")
        .acting_as(&owner)
        .json(json!({"item_id":item}))
        .await
        .assert_status(404);
    app.post(path)
        .acting_as(&owner)
        .json(json!({"explain":true}))
        .await
        .assert_status(422);
    let created = create_rule(&app, &owner, "scan-co", &account, "scan-rule").await;
    let id = created["rule_id"].as_str().unwrap();
    app.get(format!("/w/other-co/rules/{id}/edit"))
        .acting_as(&owner)
        .await
        .assert_status(404);
    app.get(format!("/w/scan-co/rules/{id}/edit"))
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
        .assert_inertia()
        .component("Rules/Editor")
        .equals("rule_id", id);
    let mut ast = tag_ast("fuel");
    ast["stage"] = json!("enrich");
    ast["condition"] =
        json!({"all":[{"field":"prior_category","op":"eq","value":account,"producer":created["canonical_sha256"]}]});
    let draft = json!({"draft":{"ast":ast,"priority":0}});
    app.post(path)
        .acting_as(&owner)
        .json(draft.clone())
        .await
        .assert_status(422);
    for status in ["pending_approval", "approved", "enabled"] {
        transition_rule(&app, &owner, "scan-co", id, status, status).await;
    }
    let preview = app.post(path).acting_as(&owner).json(draft).await;
    preview.assert_status(200);
    assert_eq!(preview.json()["rows"][0]["matched"].as_array().unwrap().len(), 2);
    let scan = app
        .post(path)
        .acting_as(&owner)
        .json(json!({"item_id":item,"explain":true}))
        .await;
    scan.assert_status(200);
    assert_eq!(scan.json()["rows"][0]["matched"], json!([created["canonical_sha256"]]));
    assert_eq!(scan.json()["rows"][0]["row"]["source_channel"], "manual_csv");
    assert_eq!(scan.json()["ai"]["error"], "unconfigured");
    app.assert_database_count("business_rules", 1).await;
    app.assert_database_count("rule_simulations", 0).await;

    let consumer = app
        .post("/w/scan-co/rules")
        .acting_as(&owner)
        .json(json!({"ast":ast,"priority":0,"name":"Fuel tag","idempotency_key":"consumer"}))
        .await;
    consumer.assert_status(201);
    let simulation = app
        .post("/w/scan-co/rules/simulations")
        .acting_as(&owner)
        .json(
            json!({"rule_version_ids":[consumer.json()["version_id"]],"ingestion_item_ids":[item],
        "expires_in_seconds":3600,"idempotency_key":"chained-test"}),
        )
        .await;
    simulation.assert_status(201);
    assert_eq!(simulation.json()["evaluation_count"], 1);
    let path = format!(
        "/w/scan-co/rules/simulations/{}",
        simulation.json()["simulation_id"].as_str().unwrap()
    );
    let detail = app.get(&path).acting_as(&owner).await;
    detail.assert_status(200);
    let stored = detail.json();
    assert_eq!(stored["simulation"]["inert_preview"], true);
    assert_eq!(stored["simulation"]["rule_snapshots_json"].as_array().unwrap().len(), 1);
    assert_eq!(
        stored["evaluations"][0]["output_json"]["matched_rule_version_hashes"],
        json!([consumer.json()["canonical_sha256"]])
    );
    assert_eq!(detail.json()["evaluations"][0]["outcome"], "match");
    assert_eq!(detail.json()["freshness"], "fresh");
    transition_rule(&app, &owner, "scan-co", id, "disabled", "disable-producer").await;
    let detail = app.get(&path).acting_as(&owner).await;
    assert_eq!(detail.json()["freshness"], "stale");
}

async fn scan_with_provider(app: &Application, kind: &str, model: &str, key: &str) -> laravel::Result<()> {
    let slug = format!("rules-{kind}");
    let owner = create_user(&format!("{slug}@example.com"), "Scan reviewer").await;
    let ws = create_workspace(app, &owner, &slug, &slug).await;
    let account = expense_account_id(app, &owner, &slug).await;
    let items = stage_items(app, &owner, &slug, "fuel-upload").await;
    let created = create_rule(app, &owner, &slug, &account, "fuel-rule").await;
    for status in ["pending_approval", "approved", "enabled"] {
        transition_rule(app, &owner, &slug, created["rule_id"].as_str().unwrap(), status, status).await;
    }
    let encrypted = app::models::encrypt_api_key(key)?;
    let connection = str::uuid();
    let model_row = str::uuid();
    let default_id = str::uuid();
    app::tenancy::with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
            (id,workspace_id,kind,label,api_key_encrypted,key_mask,supports_json_schema)
            VALUES ({connection},{ws},{kind},{kind},{encrypted},'test',true)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models
            (id,workspace_id,connection_id,model_id,capabilities,input_price_per_mtok,output_price_per_mtok)
            VALUES ({model_row},{ws},{connection},{model},'[\"text\"]'::jsonb,1,1)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_capability_defaults
            (id,workspace_id,capability,model_ids)
            VALUES ({default_id},{ws},'text',jsonb_build_array({model_row}::uuid))"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    let response = app
        .post(format!("/w/{slug}/rules/scans"))
        .acting_as(&owner)
        .json(json!({"item_id":items[0]["id"],"explain":true}))
        .await;
    response.assert_status(200);
    let result = response.json();
    assert_eq!(result["rows"][0]["matched"], json!([created["canonical_sha256"]]));
    let ai = &result["ai"];
    assert!(ai["note"]["evidence"].is_string(), "{kind}: {}", ai["error"]);
    assert!(ai["invocation_id"].is_string());
    assert_eq!(ai["model"], format!("{kind} · {model}"));
    println!("{model}: workspace scan verified match, verbatim evidence, suggestion and invocation");
    Ok(())
}

#[laravel::test]
async fn workspace_provider_explains_a_scan_without_writing_simulations(app: Application) -> laravel::Result<()> {
    let _http=laravel::http::client::fake().with("api.subq.ai/v1/chat/completions",
        json!({"choices":[{"message":{"role":"assistant","content":r#"{"outcome":"matched","evidence":"hilltop","highlight":"assign_category"}"#}}]}))
        .prevent_stray_requests();
    scan_with_provider(&app, "subq", "subq-savant-1.4", "fake-scan-test-only").await?;
    app.assert_database_count("rule_simulations", 0).await;
    app.assert_database_count("ai_invocations", 1).await;
    Ok(())
}

#[laravel::test]
#[ignore = "Opt-in paid requests with synthetic data only"]
async fn synthetic_rule_scan_live(app: Application) -> laravel::Result<()> {
    for (kind, model, variable) in [
        ("subq", "subq-savant-1.4", "SUBQ_BUWIZ_BOOKS_API"),
        ("anthropic", "claude-haiku-4-5", "ANTHROPIC_API_KEY"),
    ] {
        let key = std::env::var(variable).expect("missing opt-in provider key");
        scan_with_provider(&app, kind, model, &key).await?;
    }
    app.assert_database_count("rule_simulations", 0).await;
    Ok(())
}

#[laravel::test]
async fn rule_simulation_bridge_materializes_replays_and_isolates_workspaces(app: Application) {
    let owner = create_user("rules-simulation@example.com", "Simulation Owner").await;
    let viewer = create_user("rules-simulation-viewer@example.com", "Simulation Viewer").await;
    let ws_id = create_workspace(&app, &owner, "Rule Simulation Co", "rules-simulation").await;
    add_member(ws_id, viewer.id as i64, WorkspaceRole::Viewer).await;
    let account_id = expense_account_id(&app, &owner, "rules-simulation").await;
    let items = stage_items(&app, &owner, "rules-simulation", "simulation-upload").await;
    let item_id = items[0]["id"].as_str().expect("item id").to_string();
    let created = create_rule(&app, &owner, "rules-simulation", &account_id, "simulation-rule").await;
    let version_id = created["version_id"].as_str().expect("version id").to_string();

    let invalid = app
        .post("/w/rules-simulation/rules/simulations")
        .acting_as(&owner)
        .json(json!({
            "rule_version_ids": [],
            "ingestion_item_ids": [item_id],
            "expires_in_seconds": 3600,
            "idempotency_key": "invalid-simulation",
        }))
        .await;
    invalid.assert_status(422);

    let viewer_simulation = app
        .post("/w/rules-simulation/rules/simulations")
        .acting_as(&viewer)
        .json(json!({
            "rule_version_ids": [version_id],
            "ingestion_item_ids": [item_id],
            "expires_in_seconds": 3600,
            "idempotency_key": "viewer-simulation",
        }))
        .await;
    viewer_simulation.assert_status(403);

    let second = create_rule(&app, &owner, "rules-simulation", &account_id, "simulation-rule-two").await;
    let second_version_id = second["version_id"].as_str().expect("second version id").to_string();
    let cohort = app
        .post("/w/rules-simulation/rules/simulations")
        .acting_as(&owner)
        .json(json!({
            "rule_version_ids": [version_id, second_version_id],
            "ingestion_item_ids": [item_id],
            "expires_in_seconds": 3600,
            "idempotency_key": "simulation-inert-cohort",
        }))
        .await;
    cohort.assert_status(422);

    let payload = json!({
        "rule_version_ids": [version_id],
        "ingestion_item_ids": [item_id],
        "expires_in_seconds": 3600,
        "idempotency_key": "simulation-one",
    });
    let simulation = app
        .post("/w/rules-simulation/rules/simulations")
        .acting_as(&owner)
        .json(payload.clone())
        .await;
    simulation.assert_status(201);
    assert_eq!(simulation.json()["evaluation_count"], 1);
    assert_eq!(simulation.json()["inert_preview"], true);
    assert_eq!(simulation.json()["idempotent_replay"], false);
    let simulation_id = simulation.json()["simulation_id"]
        .as_str()
        .expect("simulation id")
        .to_string();

    let detail = app
        .get(format!("/w/rules-simulation/rules/simulations/{simulation_id}"))
        .acting_as(&viewer)
        .await;
    detail.assert_status(200);
    assert_eq!(detail.json()["freshness"], "fresh");
    assert_eq!(detail.json()["simulation"]["inert_preview"], true);
    assert_eq!(
        detail.json()["simulation"]["snapshot_sha256"],
        simulation.json()["snapshot_sha256"]
    );
    let evaluations = detail.json()["evaluations"].as_array().expect("evaluations").clone();
    assert_eq!(evaluations.len(), 1);
    assert_eq!(evaluations[0]["outcome"], "match");
    assert_eq!(
        evaluations[0]["output_json"]["effects"][0]["action_family"],
        "assign_category"
    );
    assert_eq!(evaluations[0]["description"], "HILLTOP FUEL");

    let replay = app
        .post("/w/rules-simulation/rules/simulations")
        .acting_as(&owner)
        .json(payload)
        .await;
    replay.assert_status(201);
    assert_eq!(replay.json()["idempotent_replay"], true);
    assert_eq!(replay.json()["simulation_id"], simulation_id);

    let conflict = app
        .post("/w/rules-simulation/rules/simulations")
        .acting_as(&owner)
        .json(json!({
            "rule_version_ids": [version_id],
            "ingestion_item_ids": [item_id],
            "expires_in_seconds": 3601,
            "idempotency_key": "simulation-one",
        }))
        .await;
    conflict.assert_status(409);

    create_workspace(&app, &owner, "Simulation Other Co", "rules-simulation-other").await;
    let cross = app
        .get(format!("/w/rules-simulation-other/rules/simulations/{simulation_id}"))
        .acting_as(&owner)
        .await;
    cross.assert_status(404);
}

#[laravel::test]
async fn an_edit_of_a_rule_that_waits_for_approval_is_refused_with_the_reason(app: Application) {
    let owner = create_user("rules-waiting@example.com", "Waiting Owner").await;
    create_workspace(&app, &owner, "Waiting Co", "rules-waiting").await;
    let account_id = expense_account_id(&app, &owner, "rules-waiting").await;
    let created = create_rule(&app, &owner, "rules-waiting", &account_id, "waiting-create").await;
    let rule_id = created["rule_id"].as_str().expect("rule id").to_string();
    transition_rule(
        &app,
        &owner,
        "rules-waiting",
        &rule_id,
        "pending_approval",
        "waiting-submit",
    )
    .await;

    let edit = app
        .post(format!("/w/rules-waiting/rules/{rule_id}/revisions"))
        .acting_as(&owner)
        .json(json!({
            "name": "Fuel tags",
            "priority": 20,
            "ast": tag_ast("fuel"),
            "base_version_id": created["version_id"],
            "idempotency_key": "waiting-edit",
        }))
        .await;
    edit.assert_status(409);
    assert_eq!(
        edit.json()["message"],
        "This rule waits for approval. Reject it before you edit it."
    );
}

#[laravel::test]
async fn an_approval_applies_only_to_the_version_that_the_page_showed(app: Application) -> laravel::Result<()> {
    let owner = create_user("rules-shown@example.com", "Shown Owner").await;
    let slug = "rules-shown";
    create_workspace(&app, &owner, "Shown Co", slug).await;
    let account_id = expense_account_id(&app, &owner, slug).await;
    let created = create_rule(&app, &owner, slug, &account_id, "shown-create").await;
    let rule_id = created["rule_id"].as_str().expect("rule id").to_string();
    transition_rule(&app, &owner, slug, &rule_id, "pending_approval", "shown-submit-v1").await;
    transition_rule(&app, &owner, slug, &rule_id, "rejected", "shown-reject-v1").await;
    let revised = app
        .post(format!("/w/{slug}/rules/{rule_id}/revisions"))
        .acting_as(&owner)
        .json(json!({
            "name": "Fuel tags",
            "priority": 20,
            "ast": tag_ast("fuel"),
            "base_version_id": created["version_id"],
            "idempotency_key": "shown-revise",
        }))
        .await;
    revised.assert_status(201);
    transition_rule(&app, &owner, slug, &rule_id, "pending_approval", "shown-submit-v2").await;

    let shown = lifecycle_version(&app, &owner, slug, &rule_id).await;
    let approve = async |version_id: &Value, key: &str| {
        app.post(format!("/w/{slug}/rules/{rule_id}/transitions"))
            .acting_as(&owner)
            .json(json!({
                "target_status": "approved",
                "version_id": version_id,
                "lifecycle_version": shown,
                "reason": null,
                "idempotency_key": key,
            }))
            .await
    };
    let stale = approve(&created["version_id"], "shown-approve-v1").await;
    stale.assert_status(409);
    assert_eq!(stale.json()["message"], "This rule was changed. Look at it again.");
    app.assert_database_count("business_rule_version_approvals", 0).await;
    let rule_uuid: Uuid = rule_id.parse().expect("uuid");
    let status: Option<String> = db::query!("SELECT status FROM business_rules WHERE id = {rule_uuid}")
        .scalar()
        .await?;
    assert_eq!(status.as_deref(), Some("pending_approval"));

    approve(&revised.json()["version_id"], "shown-approve-v2")
        .await
        .assert_status(200);
    Ok(())
}

#[laravel::test]
async fn a_rejection_applies_only_to_the_state_that_the_page_showed(app: Application) {
    let owner = create_user("rules-shown-state@example.com", "Shown State Owner").await;
    let slug = "rules-shown-state";
    create_workspace(&app, &owner, "Shown State Co", slug).await;
    let (rule_id, revision_id) = live_rule_with_submitted_revision(&app, &owner, slug).await;
    let shown = lifecycle_version(&app, &owner, slug, &rule_id).await;
    let send = async |target: &str, lifecycle_version: &Value, key: &str| {
        app.post(format!("/w/{slug}/rules/{rule_id}/transitions"))
            .acting_as(&owner)
            .json(json!({
                "target_status": target,
                "version_id": revision_id,
                "lifecycle_version": lifecycle_version,
                "reason": null,
                "idempotency_key": key,
            }))
            .await
    };
    send("approved", &shown, "shown-state-approve").await.assert_status(200);

    let stale = send("rejected", &shown, "shown-state-reject").await;
    stale.assert_status(409);
    assert_eq!(stale.json()["code"], "business_rule_changed");
    assert_eq!(stale.json()["message"], "This rule was changed. Look at it again.");
    let detail = app.get(format!("/w/{slug}/rules/{rule_id}")).acting_as(&owner).await;
    assert_eq!(detail.json()["rule"]["revision_version_id"], revision_id);
    assert_eq!(detail.json()["rule"]["revision_status"], "approved");

    let replay = send("approved", &shown, "shown-state-approve").await;
    replay.assert_status(200);
    assert_eq!(replay.json()["idempotent_replay"], true);
    assert_eq!(replay.json()["status"], "approved");

    let current = lifecycle_version(&app, &owner, slug, &rule_id).await;
    send("rejected", &current, "shown-state-discard")
        .await
        .assert_status(200);
}

#[laravel::test]
async fn an_edit_beside_an_open_revision_is_refused_with_the_next_step(app: Application) {
    let owner = create_user("rules-open-revision@example.com", "Open Revision Owner").await;
    let slug = "rules-open-revision";
    create_workspace(&app, &owner, "Open Revision Co", slug).await;
    let (rule_id, revision_id) = live_rule_with_submitted_revision(&app, &owner, slug).await;
    let refusal = async |key: &str| {
        let edit = app
            .post(format!("/w/{slug}/rules/{rule_id}/revisions"))
            .acting_as(&owner)
            .json(json!({
                "name": "Diesel tags",
                "priority": 20,
                "ast": tag_ast("diesel"),
                "base_version_id": revision_id,
                "idempotency_key": key,
            }))
            .await;
        edit.assert_status(409);
        assert_eq!(edit.json()["code"], "business_rule_not_editable");
        edit.json()["message"].clone()
    };
    assert_eq!(
        refusal("open-revision-edit-submitted").await,
        "This rule waits for approval. Reject it before you edit it."
    );
    transition_rule(&app, &owner, slug, &rule_id, "approved", "open-revision-approve").await;
    assert_eq!(
        refusal("open-revision-edit-approved").await,
        "Enable or discard the approved revision before you edit the rule."
    );
}

#[laravel::test]
async fn a_second_edit_from_the_same_version_is_refused(app: Application) {
    let owner = create_user("rules-same-base@example.com", "Same Base Owner").await;
    let slug = "rules-same-base";
    create_workspace(&app, &owner, "Same Base Co", slug).await;
    let account_id = expense_account_id(&app, &owner, slug).await;
    let created = create_rule(&app, &owner, slug, &account_id, "same-base-create").await;
    let rule_id = created["rule_id"].as_str().expect("rule id").to_string();
    let edit = async |tag: &str, key: &str| {
        app.post(format!("/w/{slug}/rules/{rule_id}/revisions"))
            .acting_as(&owner)
            .json(json!({
                "name": "Fuel tags",
                "priority": 20,
                "ast": tag_ast(tag),
                "base_version_id": created["version_id"],
                "idempotency_key": key,
            }))
            .await
    };
    let first = edit("fuel", "same-base-first").await;
    first.assert_status(201);
    let second = edit("diesel", "same-base-second").await;
    second.assert_status(409);
    assert_eq!(second.json()["message"], "This rule was changed. Look at it again.");

    let detail = app.get(format!("/w/{slug}/rules/{rule_id}")).acting_as(&owner).await;
    assert_eq!(detail.json()["versions"].as_array().expect("versions").len(), 2);
    assert_eq!(detail.json()["versions"][0]["id"], first.json()["version_id"]);

    let replay = edit("fuel", "same-base-first").await;
    replay.assert_status(201);
    assert_eq!(replay.json()["idempotent_replay"], true);
}
