use app::business_rules::scans::{ScanNote, explanation_request};
use app::ingestion::IngestionActor;
use app::ingestion::manual_csv::{ManualCsvStagingService, ManualCsvUploadInput};
use app::models::{User, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db::{self, DatabaseError};
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

fn sample() -> Value {
    json!({"row":{"description_normalized":"meralco power bill","reference_normalized":"bill-1234"},
        "matched":["a","b","c"],"effects":[{"action_family":"assign_category"},{"action_family":"add_tag"},{"action_family":"route_review"}],
        "conflicts":[]})
}

#[test]
fn model_cannot_change_scan_outcome_or_invent_evidence() {
    let snapshot = sample();
    for (outcome, evidence, valid) in [
        ("matched", "meralco", true),
        ("matched", "bill-1234", true),
        ("conflict", "meralco", false),
        ("matched", "", false),
        ("matched", "fiction", false),
    ] {
        let note: ScanNote =
            serde_json::from_value(json!({"outcome":outcome,"evidence":evidence,"highlight":"add_tag"})).unwrap();
        assert_eq!(note.checked(&snapshot).is_some(), valid);
    }
}

#[test]
fn only_actual_highlights_can_be_explained() {
    let mut snapshot = sample();
    for (outcome, highlight, valid) in [
        ("matched", "assign_party", false),
        ("conflict", "assign_category", false),
        ("conflict", "conflict", true),
        ("no_match", "no_match", true),
    ] {
        if outcome == "conflict" {
            snapshot["conflicts"] = json!([{}]);
        }
        if outcome == "no_match" {
            snapshot["conflicts"] = json!([]);
            snapshot["matched"] = json!([]);
        }
        let note: ScanNote =
            serde_json::from_value(json!({"outcome":outcome,"evidence":"meralco","highlight":highlight})).unwrap();
        assert_eq!(note.checked(&snapshot).is_some(), valid);
    }
}

async fn open_workspace(app: &Application, slug: &str) -> laravel::Result<(User, Uuid)> {
    let email = format!("{slug}@example.com");
    let password = Password::from("RuleScan!2026");
    let owner = create!(User {
        name: "Scan Owner",
        email: &email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await?;
    let created = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": slug,
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "coa_preset": "philippines_smb",
        }))
        .await;
    created.assert_status(201);
    let ws_id: Uuid = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    Ok((owner, ws_id))
}

/// Stages one bank line and returns the ID of its item.
async fn stage_line(app: &Application, owner: &User, ws_id: Uuid, slug: &str) -> laravel::Result<Value> {
    let actor_id = owner.id as i64;
    let input = ManualCsvUploadInput {
        workspace_id: ws_id,
        filename: Some("rules.csv".into()),
        csv_bytes: b"date,description,amount,reference,payee,currency,external_line_id\n\
                     2026-12-01,HILLTOP FUEL,-54.20,REF-1,Hilltop,PHP,line-1\n"
            .to_vec(),
        ingestion_idempotency_key: slug.into(),
        financial_account_id: None,
        date_format: "YYYY-MM-DD".into(),
        positive_is_inflow: true,
    };
    let upload = with_workspace_context(ws_id, Some(actor_id), WorkspaceRole::Owner, async move |_ctx| {
        ManualCsvStagingService::stage_upload(input, IngestionActor::user(actor_id, str::uuid())).await
    })
    .await?;
    let envelope_id = upload.envelope_id;
    let items = app
        .get(format!("/w/{slug}/ingestion/items?envelope_id={envelope_id}"))
        .acting_as(owner)
        .await;
    Ok(items.json()["items"][0]["id"].clone())
}

#[laravel::test]
async fn a_scan_over_the_ai_request_limit_keeps_its_result_without_a_call(app: Application) -> laravel::Result<()> {
    let (owner, ws_id) = open_workspace(&app, "scan-limit").await?;
    let (connection_id, model_id, default_id) = (str::uuid(), str::uuid(), str::uuid());
    let model_ids = json!([model_id]).to_string();
    let (key, mask) = (
        encrypt_api_key("sk-test-0123456789")?,
        mask_api_key("sk-test-0123456789"),
    );
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask)
             VALUES ({connection_id}, {ws_id}, 'openai_compatible', 'Notes', 'https://notes.example.test/v1', {key}, {mask})"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({model_id}, {ws_id}, {connection_id}, 'note-model', '[\"text\"]'::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        db::query!(
            "INSERT INTO ai_capability_defaults (id, workspace_id, capability, model_ids)
             VALUES ({default_id}, {ws_id}, 'text', {model_ids}::jsonb)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let item_id = stage_line(&app, &owner, ws_id, "scan-limit").await?;

    let note = json!({ "outcome": "no_match", "evidence": "hilltop", "highlight": "no_match" }).to_string();
    let http = client::fake()
        .with(
            "notes.example.test/*",
            json!({ "choices": [{ "message": { "role": "assistant", "content": note } }] }),
        )
        .prevent_stray_requests();
    let scan = async |explain: bool| {
        let response = app
            .post("/w/scan-limit/rules/scans")
            .acting_as(&owner)
            .json(json!({ "item_id": item_id, "explain": explain }))
            .await;
        response.assert_status(200);
        response.json()
    };

    app.freeze_time();
    for _ in 0..20 {
        assert_eq!(scan(true).await["ai"]["note"]["evidence"], "hilltop");
    }
    let limited = scan(true).await;
    assert_eq!(limited["ai"], json!({ "error": "rate_limited" }));
    assert_eq!(limited["rows"], scan(false).await["rows"]);
    http.assert_sent_count(20);
    Ok(())
}

#[test]
fn long_numbers_are_masked_in_the_text_for_the_note() {
    let mut snapshot = sample();
    snapshot["row"]["description_normalized"] = json!("transfer to 1234567890123");
    snapshot["row"]["reference_normalized"] = json!("card 4111-1111-1111-1234");
    let request = format!("{:?}", explanation_request(&snapshot));
    assert!(
        request.contains("transfer to ****0123") && request.contains("card ****1234"),
        "{request}"
    );
    assert!(
        !request.contains("1234567890123") && !request.contains("4111"),
        "{request}"
    );
}

#[test]
fn a_note_can_quote_a_masked_number() {
    let mut snapshot = sample();
    snapshot["row"]["description_normalized"] = json!("transfer to 1234567890123");
    for (evidence, quoted) in [
        ("transfer to ****0123", true),
        ("transfer to", true),
        ("transfer to 1234567890123", false),
        ("transfer to ****9999", false),
    ] {
        let note: ScanNote =
            serde_json::from_value(json!({ "outcome": "matched", "evidence": evidence, "highlight": "add_tag" }))
                .unwrap();
        let checked = note.checked(&snapshot);
        assert_eq!(checked.is_some(), quoted, "{evidence}: {checked:?}");
    }
}

fn app_without_a_cache_table() -> Application {
    app::testing::configure()
        .with_envs([("CACHE_STORE", "database"), ("DB_CACHE_TABLE", "missing_cache")])
        .create()
}

#[laravel::test(app = app_without_a_cache_table)]
async fn a_scan_keeps_its_result_when_the_ai_requests_cannot_be_counted(app: Application) -> laravel::Result<()> {
    // The limit for new businesses is counted in the cache too, so the table is missing only after that.
    db::query!("CREATE TABLE missing_cache (LIKE cache INCLUDING ALL)")
        .statement()
        .await?;
    let (owner, ws_id) = open_workspace(&app, "scan-uncounted").await?;
    db::query!("DROP TABLE missing_cache").statement().await?;
    let item_id = stage_line(&app, &owner, ws_id, "scan-uncounted").await?;
    let http = client::fake().prevent_stray_requests();
    let scan = async |explain: bool| {
        app.post("/w/scan-uncounted/rules/scans")
            .acting_as(&owner)
            .json(json!({ "item_id": item_id, "explain": explain }))
            .await
    };

    let explained = scan(true).await;
    explained.assert_status(200);
    explained.assert_reported::<DatabaseError>();
    assert_eq!(explained.json()["ai"], json!({ "error": "internal_error" }));
    assert_eq!(explained.json()["rows"], scan(false).await.json()["rows"]);
    http.assert_sent_count(0);
    Ok(())
}
