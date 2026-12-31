use app::models::{Account, User, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};

#[path = "support/external_database.rs"]
mod external_database;

const SLUG: &str = "bank-import-ai";
const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";

async fn make_user(email: &str) -> User {
    let password = Password::from("BankAi!2026");
    create!(User {
        name: "Bank AI User",
        email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
    .expect("create user")
}

async fn create_workspace(app: &Application, owner: &User, slug: &str) -> Uuid {
    let response = app
        .post("/workspaces")
        .acting_as(owner)
        .json(json!({
            "name": format!("{slug} Co"),
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "coa_preset": "philippines_smb"
        }))
        .await;
    response.assert_status(201);
    response.json()["workspace"]["id"].as_str().unwrap().parse().unwrap()
}

async fn account_id(ws_id: Uuid, user_id: i64, number: &str) -> Uuid {
    let account_number = number.to_string();
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let id: Uuid = db::query!(
            "SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {account_number} LIMIT 1"
        )
        .scalar::<Uuid>()
        .await?
        .expect("account exists");
        Ok(id)
    })
    .await
    .expect("query account")
}

async fn ai_candidates(ws_id: Uuid, user_id: i64, bank_id: Uuid) -> Vec<(String, Uuid, String, String)> {
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let accounts: Vec<Account> = db::query!(
            "SELECT * FROM accounts
             WHERE workspace_id = {ws_id} AND is_active = true AND id != {bank_id}
             ORDER BY account_number, id"
        )
        .select_as()
        .await?;
        Ok(accounts
            .into_iter()
            .enumerate()
            .map(|(index, account)| {
                (
                    format!("acct_{:03}", index + 1),
                    account.id,
                    account.account_number,
                    account.name,
                )
            })
            .collect())
    })
    .await
    .expect("load candidates")
}

async fn connection(ws_id: Uuid, kind: &str, base_url: Option<&str>) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let kind = kind.to_string();
    let base_url = base_url.map(str::to_string);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({id}, {ws_id}, {kind}, {kind}, {base_url}, {encrypted}, {mask}, true)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn model(ws_id: Uuid, connection_id: Uuid, model_id: &str, capabilities: Value) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let model_id = model_id.to_string();
    let capabilities = capabilities.to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({id}, {ws_id}, {connection_id}, {model_id}, {capabilities}::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn set_default(ws_id: Uuid, capability: &str, model_ids: &[Uuid]) -> laravel::Result<()> {
    let id = str::uuid();
    let capability = capability.to_string();
    let model_ids = serde_json::to_string(model_ids).unwrap();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_capability_defaults (id, workspace_id, capability, model_ids)
             VALUES ({id}, {ws_id}, {capability}, {model_ids}::jsonb)
             ON CONFLICT (workspace_id, capability) DO UPDATE SET model_ids = EXCLUDED.model_ids"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

fn probabilities(labels: &[String], chosen: &str, chosen_probability: f64, second_probability: f64) -> Value {
    let second = labels
        .iter()
        .find(|label| label.as_str() != chosen)
        .expect("at least two labels")
        .clone();
    let mut probabilities = Map::new();
    for label in labels {
        let value = if label == chosen {
            chosen_probability
        } else if *label == second {
            second_probability
        } else {
            0.001
        };
        probabilities.insert(label.clone(), json!(value));
    }
    Value::Object(probabilities)
}

fn choice_answer(
    labels: &[String],
    choice: &str,
    confidence: f64,
    chosen_probability: f64,
    second_probability: f64,
) -> Value {
    json!({
        "type": "choice",
        "choice": choice,
        "confidence": confidence,
        "probabilities": probabilities(labels, choice, chosen_probability, second_probability),
    })
}

fn decision_response(answers: Vec<(String, Value)>) -> Value {
    json!({
        "model": "subq-snap-test",
        "usage": { "input_tokens": 120, "output_tokens": 24 },
        "answers": Value::Object(answers.into_iter().collect::<Map<String, Value>>()),
    })
}

fn row(row: usize, description: &str) -> Value {
    json!({
        "row": row,
        "date": "2026-12-01",
        "amount": "1500.25",
        "description": description,
        "reference": format!("SYN-REF-{row:03}"),
        "party": "Synthetic Counterparty"
    })
}

fn import_payload(bank_id: Uuid, expense_id: Uuid, rows: Value) -> Value {
    json!({
        "bank_account_id": bank_id,
        "default_category_id": expense_id,
        "date_format": "YYYY-MM-DD",
        "positive_is_inflow": true,
        "rows": rows,
    })
}

#[laravel::test]
async fn validation_suggests_review_only_category_and_commit_remains_uninfluenced(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("bank-ai-owner@example.com").await;
    let ws_id = create_workspace(&app, &owner, SLUG).await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let _revenue_id = account_id(ws_id, owner_id, "40100").await;

    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET is_active = false, name = 'Inactive Unique Account'
             WHERE workspace_id = {ws_id} AND account_number = '40100'"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await?;

    let other_ws = create_workspace(&app, &owner, "bank-ai-other").await;
    with_admin_context(async move || {
        db::query!(
            "UPDATE accounts SET name = 'Cross Tenant Should Not Appear'
             WHERE workspace_id = {other_ws} AND account_number = '60100'"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await?;

    let openai_conn = connection(ws_id, "openai", None).await?;
    let openai_model = model(ws_id, openai_conn, "openai-decision", json!(["decision"])).await?;
    let subq_conn = connection(ws_id, "subq", None).await?;
    let subq_model = model(ws_id, subq_conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[openai_model, subq_model]).await?;

    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let (target_label, target_id, target_number, target_name) = candidates
        .iter()
        .find(|(_, id, _, _)| *id == expense_id)
        .expect("expense candidate")
        .clone();
    let mut labels: Vec<String> = candidates.iter().map(|(label, _, _, _)| label.clone()).collect();
    labels.push("no_confident_match".to_string());

    let answer = choice_answer(&labels, &target_label, 0.94, 0.93, 0.05);
    let http = client::fake()
        .with(
            "api.subq.ai/v1/systemone",
            decision_response(vec![("row_1".to_string(), answer)]),
        )
        .prevent_stray_requests();

    let mut explicit = row(2, "Explicit category row");
    explicit["category_id"] = json!(expense_id);
    let payload = import_payload(
        bank_id,
        expense_id,
        json!([
            row(1, "Synthetic office supplies"),
            explicit,
            json!({"row":3,"date":"not-a-date","amount":"10.00","description":"Invalid date row","reference":"SYN-REF-003","party":"Synthetic Counterparty"})
        ]),
    );
    let response = app
        .post(format!("/w/{SLUG}/transactions/import/bank/validate"))
        .acting_as(&owner)
        .json(payload)
        .await;
    response.assert_status(200);
    let body: Value = response.json();

    let suggestion = &body["rows"][0]["category_suggestion"];
    assert_eq!(suggestion["status"], "suggested");
    assert_eq!(suggestion["account_id"], target_id.to_string());
    assert_eq!(suggestion["account_number"], target_number);
    assert_eq!(suggestion["account_name"], target_name);
    assert_eq!(suggestion["account_type"], "expense");
    assert_eq!(suggestion["confidence"], 0.94);
    assert!(suggestion["invocation_id"].is_string());
    assert_eq!(suggestion["model_label"], "subq · subq-snap-test");
    assert!(body["rows"][1].get("category_suggestion").is_none());

    http.assert_sent_count(1);
    http.assert_sent(|request: &Request| {
        let data = request.data();
        let serialized = data.to_string();
        data["questions"]["row_1"].is_object()
            && data["questions"].as_object().unwrap().len() == 1
            && data["questions"]["row_1"]["type"] == "choice"
            && data["questions"]["row_1"]["criteria"]["acct_001"]
                .as_str()
                .unwrap()
                .starts_with("10100 ·")
            && data["state"][0]["amount"].is_string()
            && data["state"][0]["row"] == 1
            && data["state"][0]["amount"] == "1500.25"
            && data["state"][0]["direction"] == "bank_inflow"
            && data["state"][0]["offset_side"] == "credit"
            && !serialized.contains(&bank_id.to_string())
            && !serialized.contains(&expense_id.to_string())
            && !serialized.contains("10200 ·")
            && !serialized.contains("Inactive Unique Account")
            && !serialized.contains("Cross Tenant Should Not Appear")
    });

    let (invocation_count, journal_count): (i64, i64) = with_admin_context(async move || {
        let invocations: i64 = db::query!(
            "SELECT COUNT(*) FROM ai_invocations WHERE workspace_id = {ws_id} AND task = 'bank_import_classification'"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        let journals: i64 =
            db::query!("SELECT COUNT(*) FROM journal_headers WHERE workspace_id = {ws_id} AND source = 'import'")
                .scalar()
                .await?
                .unwrap_or(0);
        Ok((invocations, journals))
    })
    .await?;
    assert_eq!(invocation_count, 1, "only the SubQ model can decide");
    assert_eq!(journal_count, 0);

    let commit = app
        .post(format!("/w/{SLUG}/transactions/import/bank/commit"))
        .acting_as(&owner)
        .json(json!({
            "bank_account_id": bank_id,
            "default_category_id": expense_id,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "post": true,
            "rows": [row(1, "Synthetic office supplies")]
        }))
        .await;
    commit.assert_status(200);
    assert_eq!(commit.json()["imported"], 1);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test]
async fn threshold_margin_no_confident_and_refusal_abstain_without_blocking_validation(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("bank-ai-policy@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-policy").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let conn = connection(ws_id, "subq", None).await?;
    let model_id = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[model_id]).await?;

    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let target = candidates[0].0.clone();
    let mut labels: Vec<String> = candidates.iter().map(|(label, _, _, _)| label.clone()).collect();
    labels.push("no_confident_match".to_string());
    let answers = vec![
        ("row_1".to_string(), choice_answer(&labels, &target, 0.89, 0.90, 0.05)),
        ("row_2".to_string(), choice_answer(&labels, &target, 0.95, 0.50, 0.45)),
        (
            "row_3".to_string(),
            choice_answer(&labels, "no_confident_match", 0.99, 0.97, 0.01),
        ),
        (
            "row_4".to_string(),
            json!({"type":"refusal","reason":"Not enough evidence"}),
        ),
    ];
    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_response(answers))
        .prevent_stray_requests();

    let mut outflow = row(2, "unclear margin");
    outflow["amount"] = json!("-25.00");
    let rows = json!([row(1, "low confidence"), outflow, row(3, "no match"), row(4, "refusal")]);
    let response = app
        .post("/w/bank-ai-policy/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, rows))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    assert_eq!(body["valid_count"], 4);
    assert_eq!(body["rows"][0]["category_suggestion"]["status"], "abstained");
    assert_eq!(
        body["rows"][0]["category_suggestion"]["reason"],
        "below_confidence_threshold"
    );
    assert_eq!(body["rows"][0]["category_suggestion"]["confidence"], 0.89);
    assert_eq!(body["rows"][1]["category_suggestion"]["reason"], "unclear_margin");
    assert_eq!(body["rows"][2]["category_suggestion"]["reason"], "no_confident_match");
    assert_eq!(body["rows"][3]["category_suggestion"]["reason"], "provider_refusal");
    assert!(body["rows"].as_array().unwrap().iter().all(|row| row["valid"] == true));
    http.assert_sent(|request: &Request| {
        request.data()["state"][1]["direction"] == "bank_outflow"
            && request.data()["state"][1]["offset_side"] == "debit"
            && request.data()["state"][1]["amount"] == "25.00"
    });
    Ok(())
}

#[laravel::test]
async fn rows_chunk_into_decision_batches_of_twenty_five(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-chunk@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-chunk").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let conn = connection(ws_id, "subq", None).await?;
    let model_id = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[model_id]).await?;

    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let target = candidates
        .iter()
        .find(|(_, id, _, _)| *id == expense_id)
        .expect("expense candidate")
        .0
        .clone();
    let mut labels: Vec<String> = candidates.iter().map(|(label, _, _, _)| label.clone()).collect();
    labels.push("no_confident_match".to_string());
    let answers = (1..=26)
        .map(|index| {
            (
                format!("row_{index}"),
                choice_answer(&labels, &target, 0.94, 0.93, 0.05),
            )
        })
        .collect::<Vec<_>>();
    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_response(answers))
        .prevent_stray_requests();

    let rows = (1..=26)
        .map(|index| row(index, &format!("Synthetic row {index}")))
        .collect::<Vec<_>>();
    let response = app
        .post("/w/bank-ai-chunk/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, Value::Array(rows)))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    assert_eq!(body["valid_count"], 26);
    assert!(
        body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["category_suggestion"]["status"] == "suggested")
    );
    http.assert_sent_count(2);
    http.assert_sent(|request: &Request| {
        let data = request.data();
        let questions = data["questions"].as_object().unwrap();
        questions.len() == 25
            && questions.contains_key("row_1")
            && questions.contains_key("row_25")
            && !questions.contains_key("row_26")
    });
    http.assert_sent(|request: &Request| {
        let data = request.data();
        let questions = data["questions"].as_object().unwrap();
        questions.len() == 1 && !questions.contains_key("row_1") && questions.contains_key("row_26")
    });
    Ok(())
}

#[laravel::test]
async fn unconfigured_and_budget_exhausted_ai_are_nonblocking(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-unconfigured@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-unconfigured").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;

    let response = app
        .post("/w/bank-ai-unconfigured/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, json!([row(1, "No AI configured")])))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    assert_eq!(body["rows"][0]["valid"], true);
    assert_eq!(body["rows"][0]["category_suggestion"]["status"], "unavailable");
    assert_eq!(body["rows"][0]["category_suggestion"]["reason"], "ai_unconfigured");

    let conn = connection(ws_id, "subq", None).await?;
    let model_id = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[model_id]).await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE workspaces SET ai_monthly_request_cap = 0
             WHERE id = {ws_id}"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await?;

    let response = app
        .post("/w/bank-ai-unconfigured/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, json!([row(1, "Budget exhausted")])))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    assert_eq!(body["rows"][0]["valid"], true);
    assert_eq!(body["rows"][0]["category_suggestion"]["status"], "unavailable");
    assert_eq!(body["rows"][0]["category_suggestion"]["reason"], "budget_exhausted");

    with_admin_context(async move || {
        db::query!(
            "UPDATE workspaces SET ai_monthly_request_cap = NULL, ai_monthly_budget_usd = 5
             WHERE id = {ws_id}"
        )
        .statement()
        .await?;
        db::query!(
            "UPDATE ai_models SET input_price_per_mtok = NULL, output_price_per_mtok = NULL WHERE id = {model_id}"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await?;
    let response = app
        .post("/w/bank-ai-unconfigured/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, json!([row(1, "No price")])))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    assert_eq!(body["rows"][0]["valid"], true);
    assert_eq!(body["rows"][0]["category_suggestion"]["reason"], "ai_no_price");
    Ok(())
}

#[laravel::test]
async fn a_used_up_day_is_named_before_a_missing_price(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-day@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-day").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let decider = connection(ws_id, "subq", None).await?;
    let decider = model(ws_id, decider, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[decider]).await?;
    let writer = connection(ws_id, "openai", None).await?;
    let writer = model(ws_id, writer, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[writer]).await?;
    with_admin_context(async move || {
        db::query!(
            "UPDATE ai_models SET input_price_per_mtok = NULL, output_price_per_mtok = NULL WHERE id = {decider}"
        )
        .update()
        .await?;
        db::query!(
            "INSERT INTO ai_invocations (id, workspace_id, task, capability, status, cost_usd)
             VALUES (gen_random_uuid(), {ws_id}, 'earlier', 'text', 'ok', 1)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    let http = client::fake().prevent_stray_requests();

    for (limit, reason) in [("1.00", "ai_daily_limit"), ("0", "ai_over_daily_limit")] {
        with_admin_context(async move || {
            db::query!("UPDATE workspaces SET ai_daily_budget_usd = {limit}::text::numeric WHERE id = {ws_id}")
                .update()
                .await
        })
        .await?;
        let response = app
            .post("/w/bank-ai-day/transactions/import/bank/validate")
            .acting_as(&owner)
            .json(import_payload(bank_id, expense_id, json!([row(1, "Office supplies")])))
            .await;
        response.assert_status(200);
        assert_eq!(response.json()["rows"][0]["category_suggestion"]["reason"], reason);
    }
    http.assert_nothing_sent();

    // The decision model does not fit the day, and the text model costs nothing.
    let free_decider = connection(ws_id, "subq", None).await?;
    let free_decider = model(ws_id, free_decider, "subq-snap-free", json!(["decision"])).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 1, output_price_per_mtok = 1 WHERE id = {decider}")
            .update()
            .await?;
        db::query!(
            "UPDATE ai_models SET input_price_per_mtok = 0, output_price_per_mtok = 0
             WHERE id IN ({writer}, {free_decider})"
        )
        .update()
        .await
    })
    .await?;
    let ask = async || {
        app.post("/w/bank-ai-day/transactions/import/bank/validate")
            .acting_as(&owner)
            .json(import_payload(bank_id, expense_id, json!([row(1, "Office supplies")])))
            .await
            .assert_status(200);
    };
    let http = client::fake().with("api.openai.com/*", 400).prevent_stray_requests();
    ask().await;
    http.assert_sent(|request| request.url().starts_with("https://api.openai.com/"));

    // The next decision model costs nothing.
    set_default(ws_id, "decision", &[decider, free_decider]).await?;
    let http = client::fake()
        .with("api.subq.ai/*", 400)
        .with("api.openai.com/*", 400)
        .prevent_stray_requests();
    ask().await;
    http.assert_sent(|request| request.url().starts_with("https://api.subq.ai/"));

    // The budget of the month skips the same models.
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_daily_budget_usd = 5, ai_monthly_budget_usd = 1 WHERE id = {ws_id}")
            .update()
            .await
    })
    .await?;
    let http = client::fake()
        .with("api.subq.ai/*", 400)
        .with("api.openai.com/*", 400)
        .prevent_stray_requests();
    ask().await;
    http.assert_sent(|request| request.url().starts_with("https://api.subq.ai/"));
    set_default(ws_id, "decision", &[decider]).await?;
    let http = client::fake().with("api.openai.com/*", 400).prevent_stray_requests();
    ask().await;
    http.assert_sent(|request| request.url().starts_with("https://api.openai.com/"));
    Ok(())
}

/// The reasons that the row of a bank import shows for each way in which the text job fails, when the decision job
/// fails in the way `decision`. A way is a limit, a missing price, a missing model or the status of the provider.
async fn reasons_after(app: &Application, decision: &str, texts: &[&str]) -> laravel::Result<Vec<String>> {
    let slug = format!("bank-pair-{}", decision.replace('_', "-"));
    let owner = make_user(&format!("{slug}@example.com")).await;
    let ws_id = create_workspace(app, &owner, &slug).await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let subq = connection(ws_id, "subq", None).await?;
    let decider = model(ws_id, subq, "subq-snap-test", json!(["decision"])).await?;
    let openai = connection(ws_id, "openai", None).await?;
    let writer = model(ws_id, openai, "gpt-4.1-mini", json!(["text"])).await?;
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_invocations (id, workspace_id, task, capability, status, cost_usd)
             VALUES (gen_random_uuid(), {ws_id}, 'earlier', 'text', 'ok', 1)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    // The decision job may send its one request, and the cap stops the text job.
    let cap_after_decision = i32::from(matches!(decision, "401" | "503"));
    let set_up = async |capability: &str, model_id: Uuid, way: &str| -> laravel::Result<u16> {
        let chain = if way == "unconfigured" { vec![] } else { vec![model_id] };
        set_default(ws_id, capability, &chain).await?;
        let capped = way == "request_cap";
        let price = match way {
            "daily_limit" => Some("1"),
            "no_price" => None,
            _ => Some("0"),
        };
        with_admin_context(async move || {
            db::query!(
                "UPDATE ai_models SET input_price_per_mtok = {price}::text::numeric,
                                      output_price_per_mtok = {price}::text::numeric
                 WHERE id = {model_id}"
            )
            .update()
            .await?;
            db::query!(
                "UPDATE workspaces SET ai_monthly_request_cap = CASE WHEN {capped} THEN {cap_after_decision} + (
                     SELECT COALESCE(SUM(http_attempts), 0) FROM ai_invocations WHERE workspace_id = {ws_id}
                 ) END WHERE id = {ws_id}"
            )
            .update()
            .await
        })
        .await?;
        Ok(match way {
            "401" => 401,
            "503" => 503,
            _ => 400,
        })
    };

    let decision_status = set_up("decision", decider, decision).await?;
    let mut reasons = Vec::new();
    for text in texts {
        let text_status = set_up("text", writer, text).await?;
        let _http = client::fake()
            .with("api.subq.ai/*", decision_status)
            .with("api.openai.com/*", text_status)
            .prevent_stray_requests();
        let response = app
            .post(format!("/w/{slug}/transactions/import/bank/validate"))
            .acting_as(&owner)
            .json(import_payload(bank_id, expense_id, json!([row(1, "Office supplies")])))
            .await;
        response.assert_status(200);
        let reason = &response.json()["rows"][0]["category_suggestion"]["reason"];
        reasons.push(reason.as_str().unwrap_or_default().to_string());
    }
    Ok(reasons)
}

#[laravel::test]
async fn the_rows_show_the_error_of_an_asked_model_before_a_refusal(app: Application) -> laravel::Result<()> {
    let texts = [
        "daily_limit",
        "no_price",
        "unconfigured",
        "unsupported",
        "401",
        "503",
        "request_cap",
    ];
    let (day, price, none, unsupported, auth, error, cap) = (
        "ai_daily_limit",
        "ai_no_price",
        "ai_unconfigured",
        "unsupported_provider",
        "provider_auth",
        "provider_error",
        "budget_exhausted",
    );
    for (decision, expected) in [
        ("daily_limit", [day, day, day, day, auth, error, cap]),
        ("no_price", [day, price, price, price, auth, error, cap]),
        ("unconfigured", [day, price, none, unsupported, auth, error, cap]),
        ("unsupported", [day, price, none, unsupported, auth, error, cap]),
        ("401", [auth, auth, auth, auth, auth, error, auth]),
        ("503", [error, error, error, error, auth, error, error]),
    ] {
        assert_eq!(reasons_after(&app, decision, &texts).await?, expected, "{decision}");
    }
    Ok(())
}

#[laravel::test]
async fn a_long_chart_of_accounts_fits_an_unused_day(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-long-chart@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-long-chart").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let subq = connection(ws_id, "subq", None).await?;
    let decider = model(ws_id, subq, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[decider]).await?;
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO accounts (id, workspace_id, account_number, name, account_type, normal_balance)
             SELECT gen_random_uuid(), {ws_id}, 'X' || number, 'Office supplies and other expenses ' || number,
                    'expense', 'debit'
             FROM generate_series(1, 201 - (SELECT COUNT(*) FROM accounts WHERE workspace_id = {ws_id})) AS number"
        )
        .insert()
        .await?;
        db::query!("UPDATE ai_models SET input_price_per_mtok = 2.5, output_price_per_mtok = 10 WHERE id = {decider}")
            .update()
            .await
    })
    .await?;
    let http = client::fake().with("api.subq.ai/*", 400).prevent_stray_requests();
    let rows: Vec<Value> = (1..=11).map(|number| row(number, "Office supplies")).collect();
    let response = app
        .post("/w/bank-ai-long-chart/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, json!(rows)))
        .await;
    response.assert_status(200);
    http.assert_sent_count(1);
    assert_ne!(
        response.json()["rows"][0]["category_suggestion"]["reason"],
        "ai_over_daily_limit"
    );
    Ok(())
}

#[laravel::test]
async fn a_refused_key_of_the_decision_job_is_shown_before_a_day_limit_of_the_text_job(
    app: Application,
) -> laravel::Result<()> {
    assert_eq!(reasons_after(&app, "401", &["daily_limit"]).await?, ["provider_auth"]);
    Ok(())
}

#[laravel::test]
async fn a_refused_key_of_the_text_job_is_shown_before_a_missing_price_of_the_decision_job(
    app: Application,
) -> laravel::Result<()> {
    assert_eq!(reasons_after(&app, "no_price", &["401"]).await?, ["provider_auth"]);
    Ok(())
}

#[laravel::test]
async fn an_unusable_reply_or_key_is_explained_in_plain_words(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-reasons@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-reasons").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let conn = connection(ws_id, "anthropic", None).await?;
    let text_model = model(ws_id, conn, "claude-haiku-4-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[text_model]).await?;

    for (stop_reason, reason, cause) in [
        ("max_tokens", "reply_cut_off", "the reply was cut off"),
        ("refusal", "reply_refused", "the model declined"),
        (
            "end_turn",
            "provider_key_unreadable",
            "the server could not read the stored key",
        ),
    ] {
        if reason == "provider_key_unreadable" {
            with_admin_context(async move || {
                db::query!("UPDATE ai_connections SET api_key_encrypted = 'not-a-sealed-value' WHERE id = {conn}")
                    .update()
                    .await
            })
            .await?;
        }
        let _http = client::fake()
            .with(
                "api.anthropic.com/v1/messages",
                json!({ "content": [], "stop_reason": stop_reason }),
            )
            .prevent_stray_requests();
        let response = app
            .post("/w/bank-ai-reasons/transactions/import/bank/validate")
            .acting_as(&owner)
            .json(import_payload(bank_id, expense_id, json!([row(1, "Office supplies")])))
            .await;
        response.assert_status(200);
        let suggestion = &response.json()["rows"][0]["category_suggestion"];
        assert_eq!(suggestion["reason"], reason);
        assert_eq!(
            suggestion["message"],
            format!("AI classification is unavailable ({cause}); validation remains unchanged.")
        );
    }
    Ok(())
}

#[laravel::test]
async fn structured_text_provider_classifies_when_native_decision_is_unsupported(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("bank-ai-anthropic@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-anthropic").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;

    let openai_conn = connection(ws_id, "openai", None).await?;
    let openai_model = model(ws_id, openai_conn, "gpt-5.2", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[openai_model]).await?;
    let anthropic_conn = connection(ws_id, "anthropic", None).await?;
    let anthropic_model = model(ws_id, anthropic_conn, "claude-sonnet-5-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[anthropic_model]).await?;

    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let target = candidates
        .iter()
        .find(|(_, id, _, _)| *id == expense_id)
        .expect("expense candidate")
        .0
        .clone();
    let reply = json!({
        "content": [{
            "type": "tool_use",
            "name": "emit_result",
            "input": {
                "answers": [{
                    "row": 1,
                    "choice": target,
                    "confidence": 0.93,
                    "choice_probability": 0.92,
                    "runner_up_probability": 0.04
                }]
            }
        }],
        "usage": { "input_tokens": 900, "output_tokens": 90 }
    });
    let http = client::fake()
        .with("api.anthropic.com/v1/messages", reply)
        .prevent_stray_requests();

    let response = app
        .post("/w/bank-ai-anthropic/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(
            bank_id,
            expense_id,
            json!([row(1, "Synthetic office supplies")]),
        ))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    let suggestion = &body["rows"][0]["category_suggestion"];
    assert_eq!(suggestion["status"], "suggested");
    assert_eq!(suggestion["account_id"], expense_id.to_string());
    assert_eq!(suggestion["confidence"], 0.93);
    assert_eq!(suggestion["model_label"], "anthropic · claude-sonnet-5-5");
    http.assert_sent_count(1);
    http.assert_sent(|request: &Request| {
        let data = request.data();
        data.get("temperature").is_none()
            && data.get("tool_choice").is_none()
            && data["system"]
                .as_str()
                .is_some_and(|system| system.contains("emit_result"))
            && data["model"] == "claude-sonnet-5-5"
            && data["messages"][0]["content"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("acct_001") && text.contains("Synthetic office supplies"))
    });
    Ok(())
}

#[laravel::test]
async fn structured_duplicate_rows_boundaries_and_invalid_answers_fail_closed(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-structured-defense@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-structured-defense").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;

    let openai_conn = connection(ws_id, "openai", None).await?;
    let openai_model = model(ws_id, openai_conn, "gpt-5.2", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[openai_model]).await?;
    let anthropic_conn = connection(ws_id, "anthropic", None).await?;
    let anthropic_model = model(ws_id, anthropic_conn, "claude-haiku-5-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[anthropic_model]).await?;

    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let target = candidates
        .iter()
        .find(|(_, id, _, _)| *id == expense_id)
        .expect("expense candidate")
        .0
        .clone();
    let reply = json!({
        "content": [{
            "type": "tool_use",
            "name": "emit_result",
            "input": {
                "answers": [
                    {"row": 1, "choice": "acct_999", "confidence": 0.99, "choice_probability": 0.98, "runner_up_probability": 0.01},
                    {"row": 1, "choice": target.clone(), "confidence": 0.99, "choice_probability": 0.98, "runner_up_probability": 0.01},
                    {"row": 2, "choice": target.clone(), "confidence": 1.2, "choice_probability": 0.98, "runner_up_probability": 0.01},
                    {"row": 3, "choice": target.clone(), "confidence": 0.94, "choice_probability": 0.93, "runner_up_probability": 0.04},
                    {"row": 5, "choice": target.clone(), "confidence": 0.90, "choice_probability": 0.90, "runner_up_probability": 0.80},
                    {"row": 6, "choice": "acct_999", "confidence": 0.99, "choice_probability": 0.98, "runner_up_probability": 0.01}
                ]
            }
        }],
        "usage": { "input_tokens": 900, "output_tokens": 90 }
    });
    let _http = client::fake()
        .with("api.anthropic.com/v1/messages", reply)
        .prevent_stray_requests();

    let response = app
        .post("/w/bank-ai-structured-defense/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(
            bank_id,
            expense_id,
            json!([
                row(1, "duplicate row answers"),
                row(2, "invalid confidence"),
                row(3, "valid answer"),
                row(4, "missing answer"),
                row(5, "exact policy boundary"),
                row(6, "unknown candidate")
            ]),
        ))
        .await;
    response.assert_status(200);
    let rows = response.json()["rows"].clone();
    assert_eq!(rows[0]["category_suggestion"]["reason"], "malformed_answer");
    assert_eq!(rows[1]["category_suggestion"]["reason"], "malformed_answer");
    assert_eq!(rows[2]["category_suggestion"]["status"], "suggested");
    assert_eq!(rows[3]["category_suggestion"]["reason"], "missing_answer");
    assert_eq!(rows[4]["category_suggestion"]["status"], "suggested");
    assert_eq!(rows[5]["category_suggestion"]["reason"], "candidate_mismatch");
    Ok(())
}

#[laravel::test]
async fn native_schema_invalid_decision_falls_back_to_structured_text(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-native-schema@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-native-schema").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;

    let subq_conn = connection(ws_id, "subq", None).await?;
    let subq_model = model(ws_id, subq_conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[subq_model]).await?;
    let anthropic_conn = connection(ws_id, "anthropic", None).await?;
    let anthropic_model = model(ws_id, anthropic_conn, "claude-haiku-5-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[anthropic_model]).await?;

    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let target = candidates
        .iter()
        .find(|(_, id, _, _)| *id == expense_id)
        .expect("expense candidate")
        .0
        .clone();
    let reply = json!({
        "content": [{
            "type": "tool_use",
            "name": "emit_result",
            "input": {
                "answers": [{"row": 1, "choice": target, "confidence": 0.94, "choice_probability": 0.93, "runner_up_probability": 0.04}]
            }
        }],
        "usage": { "input_tokens": 900, "output_tokens": 90 }
    });
    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_response(vec![]))
        .with("api.anthropic.com/v1/messages", reply)
        .prevent_stray_requests();

    let response = app
        .post("/w/bank-ai-native-schema/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(
            bank_id,
            expense_id,
            json!([row(1, "fallback after invalid native schema")]),
        ))
        .await;
    response.assert_status(200);
    let suggestion = &response.json()["rows"][0]["category_suggestion"];
    assert_eq!(suggestion["status"], "suggested");
    assert_eq!(suggestion["model_label"], "anthropic · claude-haiku-5-5");
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn validate_endpoint_retains_authorization_and_json_contract(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-auth-owner@example.com").await;
    create_workspace(&app, &owner, "bank-ai-auth").await;

    let unauthenticated = app
        .post("/w/bank-ai-auth/transactions/import/bank/validate")
        .json(json!({}))
        .await;
    unauthenticated.assert_status(401);

    let wrong_content_type = app
        .post("/w/bank-ai-auth/transactions/import/bank/validate")
        .acting_as(&owner)
        .header("content-type", "text/plain")
        .body(br#"{"rows":[]}"#.to_vec())
        .await;
    wrong_content_type.assert_status(415);
    assert_eq!(
        wrong_content_type.header("content-type"),
        Some("application/json"),
        "errors remain JSON content negotiated"
    );
    Ok(())
}

/// Answers the first request, then keeps every later one waiting.
fn stalling_provider(first_answer: Value) -> String {
    use std::io::{Read, Write};

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut waiting = Vec::new();
        for (index, stream) in listener.incoming().enumerate() {
            let mut stream = stream.unwrap();
            if index > 0 {
                waiting.push(stream);
                continue;
            }
            let mut request = Vec::new();
            let mut buffer = [0; 8192];
            loop {
                let text = String::from_utf8_lossy(&request).to_ascii_lowercase();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length:"))
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
                let read = stream.read(&mut buffer).unwrap();
                assert!(read > 0, "the app closed the request early");
                request.extend_from_slice(&buffer[..read]);
            }
            let body = json!({
                "choices": [{ "message": { "role": "assistant", "content": first_answer.to_string() } }],
                "usage": { "prompt_tokens": 100, "completion_tokens": 50 },
            })
            .to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    url
}

#[laravel::test]
async fn a_stalled_provider_does_not_lose_the_preview() -> laravel::Result<()> {
    let (_app, database) = external_database::migrated_app("bank_import_stalled").await?;
    let url = external_database::database_url(&database)?;
    // Only the local environment can call a provider on this machine.
    let app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("APP_ENV", "local"),
            ("BROADCAST_CONNECTION", "discard"),
            ("CACHE_STORE", "memory"),
            ("QUEUE_CONNECTION", "sync"),
            ("SESSION_DRIVER", "memory"),
            ("DATABASE_URL", &url),
            ("ADMIN_DATABASE_URL", &url),
        ])
        .create();
    let result = app
        .clone()
        .scope(async move || {
            let owner = make_user("bank-ai-stalled@example.com").await;
            let ws_id = create_workspace(&app, &owner, "bank-ai-stalled").await;
            let owner_id = owner.id as i64;
            let bank_id = account_id(ws_id, owner_id, "10200").await;
            let expense_id = account_id(ws_id, owner_id, "60100").await;
            let target = ai_candidates(ws_id, owner_id, bank_id)
                .await
                .into_iter()
                .find(|(_, id, _, _)| *id == expense_id)
                .expect("expense candidate")
                .0;
            let answers: Vec<Value> = (1..=25)
                .map(|row| {
                    json!({ "row": row, "choice": target, "confidence": 0.95,
                            "choice_probability": 0.95, "runner_up_probability": 0.02 })
                })
                .collect();
            let url = stalling_provider(json!({ "answers": answers }));
            let conn = connection(ws_id, "openai_compatible", Some(&url)).await?;
            let text_model = model(ws_id, conn, "slow-model", json!(["text"])).await?;
            set_default(ws_id, "text", &[text_model]).await?;

            let rows = (1..=60).map(|index| row(index, "Office supplies")).collect::<Vec<_>>();
            let started = std::time::Instant::now();
            let response = app
                .post("/w/bank-ai-stalled/transactions/import/bank/validate")
                .acting_as(&owner)
                .json(import_payload(bank_id, expense_id, Value::Array(rows)))
                .await;
            let elapsed = started.elapsed();

            response.assert_status(200);
            assert!(
                elapsed < std::time::Duration::from_secs(28),
                "the preview took {elapsed:?}"
            );
            let body: Value = response.json();
            assert_eq!(body["valid_count"], 60);
            let reasons: Vec<&str> = body["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["category_suggestion"]["reason"].as_str().unwrap())
                .collect();
            assert_eq!(reasons[..25], ["suggested"; 25]);
            assert_eq!(reasons[25..], ["time_limit"; 35]);

            let calls: Option<String> = with_admin_context(async move || {
                db::query!(
                    "SELECT string_agg(status || ':' || COALESCE(error_class, ''), ' ' ORDER BY created_at) FROM ai_invocations
                     WHERE workspace_id = {ws_id}"
                )
                .scalar()
                .await
            })
            .await?;
            assert_eq!(calls.as_deref(), Some("ok: error:timeout"),
                "the stopped call must not stay reserved"
            );
            Ok(())
        })
        .await;
    external_database::drop_database(database).await?;
    result
}

#[laravel::test]
async fn an_import_over_the_row_limit_is_refused_with_the_limit(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-row-limit@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-row-limit").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let rows = (1..=1001)
        .map(|index| row(index, "Office supplies"))
        .collect::<Vec<_>>();
    let payload = import_payload(bank_id, expense_id, Value::Array(rows));

    for action in ["validate", "commit"] {
        let response = app
            .post(format!("/w/bank-row-limit/transactions/import/bank/{action}"))
            .acting_as(&owner)
            .json(payload.clone())
            .await;
        response.assert_status(422);
        assert_eq!(
            response.json()["message"],
            "This import has 1001 rows. The limit is 1000. Split the file and import each part."
        );
    }
    Ok(())
}

#[laravel::test]
async fn validation_over_the_ai_request_limit_keeps_the_preview_without_a_call(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("bank-ai-limit@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-limit").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let conn = connection(ws_id, "subq", None).await?;
    let model_id = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[model_id]).await?;
    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let mut labels: Vec<String> = candidates.iter().map(|(label, _, _, _)| label.clone()).collect();
    labels.push("no_confident_match".to_string());
    let answer = choice_answer(&labels, &labels[0], 0.94, 0.93, 0.05);
    let http = client::fake()
        .with(
            "api.subq.ai/v1/systemone",
            decision_response(vec![("row_1".to_string(), answer)]),
        )
        .prevent_stray_requests();
    let validate = async |rows: Value| {
        let response = app
            .post("/w/bank-ai-limit/transactions/import/bank/validate")
            .acting_as(&owner)
            .json(import_payload(bank_id, expense_id, rows))
            .await;
        response.assert_status(200);
        response.json()
    };

    app.freeze_time();
    // A business without a model sends no request, so its previews do not count for the user.
    let plain_id = create_workspace(&app, &owner, "bank-ai-no-model").await;
    let plain_bank_id = account_id(plain_id, owner_id, "10200").await;
    let plain_expense_id = account_id(plain_id, owner_id, "60100").await;
    for _ in 0..21 {
        let response = app
            .post("/w/bank-ai-no-model/transactions/import/bank/validate")
            .acting_as(&owner)
            .json(import_payload(
                plain_bank_id,
                plain_expense_id,
                json!([row(1, "Office supplies")]),
            ))
            .await;
        response.assert_status(200);
        assert_eq!(
            response.json()["rows"][0]["category_suggestion"]["reason"],
            "ai_unconfigured"
        );
    }
    for _ in 0..20 {
        let body = validate(json!([row(1, "Office supplies")])).await;
        assert_eq!(body["rows"][0]["category_suggestion"]["status"], "suggested");
    }
    http.assert_sent_count(20);

    let body = validate(json!([row(1, "Office supplies"), row(2, "Bank fee")])).await;
    assert_eq!(body["valid_count"], 2);
    for row in body["rows"].as_array().unwrap() {
        assert_eq!(row["category_suggestion"]["status"], "unavailable");
        assert_eq!(row["category_suggestion"]["reason"], "rate_limited");
    }
    http.assert_sent_count(20);
    Ok(())
}

fn app_without_a_cache_table() -> Application {
    app::testing::configure()
        .with_envs([("CACHE_STORE", "database"), ("DB_CACHE_TABLE", "missing_cache")])
        .create()
}

#[laravel::test(app = app_without_a_cache_table)]
async fn validation_keeps_the_preview_when_the_ai_requests_cannot_be_counted(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-uncounted@example.com").await;
    // The limit for new businesses is counted in the cache too, so the table is missing only after that.
    db::query!("CREATE TABLE missing_cache (LIKE cache INCLUDING ALL)")
        .statement()
        .await?;
    let ws_id = create_workspace(&app, &owner, "bank-ai-uncounted").await;
    db::query!("DROP TABLE missing_cache").statement().await?;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let conn = connection(ws_id, "subq", None).await?;
    let model_id = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[model_id]).await?;
    let http = client::fake().prevent_stray_requests();

    let response = app
        .post("/w/bank-ai-uncounted/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(
            bank_id,
            expense_id,
            json!([row(1, "Office supplies"), row(2, "Bank fee")]),
        ))
        .await;
    response.assert_status(200);
    let body: Value = response.json();
    assert_eq!(body["valid_count"], 2);
    for row in body["rows"].as_array().unwrap() {
        assert_eq!(row["category_suggestion"]["status"], "unavailable");
        assert_eq!(row["category_suggestion"]["reason"], "classification_infrastructure");
    }
    http.assert_sent_count(0);
    Ok(())
}

#[laravel::test]
async fn a_choice_that_is_not_the_most_probable_label_abstains(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-margin@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-margin").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let conn = connection(ws_id, "subq", None).await?;
    let model_id = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[model_id]).await?;
    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let mut labels: Vec<String> = candidates.iter().map(|(label, _, _, _)| label.clone()).collect();
    labels.push("no_confident_match".to_string());
    let answers = vec![
        (
            "row_1".to_string(),
            choice_answer(&labels, &labels[1], 0.95, 0.05, 0.90),
        ),
        (
            "row_2".to_string(),
            choice_answer(&labels, &labels[1], 0.95, 0.90, 0.05),
        ),
    ];
    let _http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_response(answers))
        .prevent_stray_requests();

    let response = app
        .post("/w/bank-ai-margin/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(
            bank_id,
            expense_id,
            json!([row(1, "Less probable choice"), row(2, "Most probable choice")]),
        ))
        .await;
    response.assert_status(200);
    let rows = response.json()["rows"].clone();
    assert_eq!(rows[0]["category_suggestion"]["status"], "abstained");
    assert_eq!(rows[0]["category_suggestion"]["reason"], "unclear_margin");
    assert_eq!(rows[1]["category_suggestion"]["status"], "suggested");
    Ok(())
}

#[laravel::test]
async fn long_numbers_are_masked_in_the_text_that_goes_to_a_provider(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-mask@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-mask").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let subq_conn = connection(ws_id, "subq", None).await?;
    let subq_model = model(ws_id, subq_conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[subq_model]).await?;
    let anthropic_conn = connection(ws_id, "anthropic", None).await?;
    let anthropic_model = model(ws_id, anthropic_conn, "claude-haiku-5-5", json!(["text"])).await?;
    set_default(ws_id, "text", &[anthropic_model]).await?;
    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_response(vec![]))
        .with("api.anthropic.com/v1/messages", 500)
        .prevent_stray_requests();

    let mut transfer = row(1, "TRANSFER TO 1234567890123");
    transfer["reference"] = json!("4111 1111 1111 1234");
    transfer["party"] = json!("GCash 0917-123-4567");
    let response = app
        .post("/w/bank-ai-mask/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, json!([transfer])))
        .await;
    response.assert_status(200);

    for provider in ["api.subq.ai", "api.anthropic.com"] {
        http.assert_sent(|request: &Request| {
            let sent = request.data().to_string();
            request.url().contains(provider)
                && [
                    "TRANSFER TO ****0123",
                    "****1234",
                    "GCash ****4567",
                    "2026-12-01",
                    "1500.25",
                ]
                .iter()
                .all(|text| sent.contains(text))
        });
    }
    http.assert_not_sent(|request: &Request| {
        let sent = request.data().to_string();
        ["1234567890123", "4111 1111", "0917-123"]
            .iter()
            .any(|number| sent.contains(number))
    });
    Ok(())
}

#[laravel::test]
async fn long_numbers_are_masked_in_the_accounts_that_a_provider_can_choose(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-mask-accounts@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-mask-accounts").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    for (number, name) in [("10201", "Savings 1234567890123"), ("10202", "Savings 9876543210123")] {
        app.post("/w/bank-ai-mask-accounts/accounts")
            .acting_as(&owner)
            .json(json!({ "account_number": number, "name": name, "account_type": "asset" }))
            .await
            .assert_status(201);
    }
    let subq_conn = connection(ws_id, "subq", None).await?;
    let subq_model = model(ws_id, subq_conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[subq_model]).await?;
    let text_conn = connection(ws_id, "openai_compatible", Some("https://text.example.test/v1")).await?;
    let text_model = model(ws_id, text_conn, "text-test", json!(["text"])).await?;
    set_default(ws_id, "text", &[text_model]).await?;

    let (chosen, savings_id, _, _) = ai_candidates(ws_id, owner_id, bank_id)
        .await
        .into_iter()
        .find(|(_, _, number, _)| number == "10202")
        .expect("savings candidate");
    let answers = json!({ "answers": [{ "row": 1, "choice": chosen, "confidence": 0.95,
                                        "choice_probability": 0.95, "runner_up_probability": 0.02 }] });
    let http = client::fake()
        .with("api.subq.ai/v1/systemone", decision_response(vec![]))
        .with(
            "text.example.test/*",
            json!({
                "choices": [{ "message": { "role": "assistant", "content": answers.to_string() } }],
                "usage": { "prompt_tokens": 100, "completion_tokens": 50 },
            }),
        )
        .prevent_stray_requests();

    let response = app
        .post("/w/bank-ai-mask-accounts/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, json!([row(1, "To savings")])))
        .await;
    response.assert_status(200);
    let suggestion = &response.json()["rows"][0]["category_suggestion"];
    assert_eq!(suggestion["account_id"], savings_id.to_string());
    assert_eq!(suggestion["account_name"], "Savings 9876543210123");

    for provider in ["api.subq.ai", "text.example.test"] {
        http.assert_sent(|request: &Request| {
            let sent = request.data().to_string();
            request.url().contains(provider)
                && ["10201 · Savings ****0123", "10202 · Savings ****0123"]
                    .iter()
                    .all(|text| sent.contains(text))
        });
    }
    http.assert_not_sent(|request: &Request| {
        let sent = request.data().to_string();
        sent.contains("1234567890123") || sent.contains("9876543210123")
    });
    Ok(())
}

#[laravel::test]
async fn a_key_that_is_refused_for_two_chunks_in_a_row_is_not_sent_again(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-refused@example.com").await;
    let rows = (1..=60).map(|index| row(index, "Office supplies")).collect::<Vec<_>>();
    // Each case is (slug, the decision provider, the status of its text model, requests, suggestions).
    for (slug, decision_kind, text_works, requests, suggested) in [
        ("bank-ai-refused", "subq", false, 6, 0),
        ("bank-ai-refused-text", "openai", false, 4, 0),
        ("bank-ai-refused-decision", "subq", true, 5, 60),
    ] {
        let ws_id = create_workspace(&app, &owner, slug).await;
        let owner_id = owner.id as i64;
        let bank_id = account_id(ws_id, owner_id, "10200").await;
        let expense_id = account_id(ws_id, owner_id, "60100").await;
        let conn = connection(ws_id, decision_kind, None).await?;
        let decision_model = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
        set_default(ws_id, "decision", &[decision_model]).await?;
        let mut text_models = Vec::new();
        for host in ["first", "second"] {
            let url = format!("https://{host}.example.test/v1");
            let conn = connection(ws_id, "openai_compatible", Some(&url)).await?;
            text_models.push(model(ws_id, conn, "text-test", json!(["text"])).await?);
        }
        set_default(ws_id, "text", &text_models).await?;

        let target = ai_candidates(ws_id, owner_id, bank_id).await[0].0.clone();
        let answers: Vec<Value> = (1..=60)
            .map(|row| {
                json!({ "row": row, "choice": target, "confidence": 0.95,
                        "choice_probability": 0.95, "runner_up_probability": 0.02 })
            })
            .collect();
        let reply = json!({
            "choices": [{ "message": { "role": "assistant", "content": json!({ "answers": answers }).to_string() } }],
            "usage": { "prompt_tokens": 100, "completion_tokens": 50 },
        });
        let http = client::fake().with("api.subq.ai/v1/systemone", 401);
        let http = if text_works {
            http.with("first.example.test/*", reply)
        } else {
            http.with("first.example.test/*", 401)
                .with("second.example.test/*", 401)
        }
        .prevent_stray_requests();

        let response = app
            .post(format!("/w/{slug}/transactions/import/bank/validate"))
            .acting_as(&owner)
            .json(import_payload(bank_id, expense_id, json!(rows)))
            .await;
        response.assert_status(200);
        let body: Value = response.json();
        assert_eq!(body["valid_count"], 60);
        let reasons: Vec<&str> = body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["category_suggestion"]["reason"].as_str().unwrap())
            .collect();
        assert_eq!(
            reasons.iter().filter(|reason| **reason == "suggested").count(),
            suggested,
            "{slug}"
        );
        assert_eq!(
            reasons.iter().filter(|reason| **reason == "provider_auth").count(),
            60 - suggested,
            "{slug}"
        );
        http.assert_sent_count(requests);
    }
    Ok(())
}

#[laravel::test]
async fn one_refusal_of_a_fallback_model_does_not_stop_the_first_model(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-fallback@example.com").await;
    let rows = (1..=60).map(|index| row(index, "Office supplies")).collect::<Vec<_>>();
    for (slug, kind, url, capability, refusal, reason) in [
        (
            "bank-ai-fallback-text",
            "openai_compatible",
            Some("https://text.example.test/v1"),
            "text",
            401,
            "provider_auth",
        ),
        (
            "bank-ai-fallback-decision",
            "subq",
            None,
            "decision",
            401,
            "provider_auth",
        ),
        (
            "bank-ai-fallback-unsupported",
            "subq",
            None,
            "decision",
            400,
            "ai_unconfigured",
        ),
    ] {
        let ws_id = create_workspace(&app, &owner, slug).await;
        let owner_id = owner.id as i64;
        let bank_id = account_id(ws_id, owner_id, "10200").await;
        let expense_id = account_id(ws_id, owner_id, "60100").await;
        let mut models = Vec::new();
        for _ in ["first", "second"] {
            let conn = connection(ws_id, kind, url).await?;
            models.push(model(ws_id, conn, "subq-snap-test", json!([capability])).await?);
        }
        set_default(ws_id, capability, &models).await?;

        let mut labels: Vec<String> = ai_candidates(ws_id, owner_id, bank_id)
            .await
            .into_iter()
            .map(|(label, _, _, _)| label)
            .collect();
        labels.push("no_confident_match".to_string());
        let reply = if capability == "decision" {
            let answer = choice_answer(&labels, &labels[0], 0.94, 0.93, 0.05);
            decision_response((1..=60).map(|row| (format!("row_{row}"), answer.clone())).collect())
        } else {
            let answers: Vec<Value> = (1..=60)
                .map(|row| {
                    json!({ "row": row, "choice": labels[0], "confidence": 0.95,
                            "choice_probability": 0.95, "runner_up_probability": 0.02 })
                })
                .collect();
            json!({
                "choices": [{ "message": { "role": "assistant", "content": json!({ "answers": answers }).to_string() } }],
                "usage": { "prompt_tokens": 100, "completion_tokens": 50 },
            })
        };
        // For the first chunk the first model is busy, three tries long, and the second model refuses. After
        // that the first model answers.
        let replies = client::sequence()
            .push(429)
            .push(429)
            .push(429)
            .push(refusal)
            .when_empty(reply);
        let http = client::fake().with("*", replies).prevent_stray_requests();

        let response = app
            .post(format!("/w/{slug}/transactions/import/bank/validate"))
            .acting_as(&owner)
            .json(import_payload(bank_id, expense_id, json!(rows)))
            .await;
        response.assert_status(200);
        let body: Value = response.json();
        let reasons: Vec<&str> = body["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["category_suggestion"]["reason"].as_str().unwrap())
            .collect();
        assert_eq!(reasons[..25], [reason; 25], "{slug}");
        assert_eq!(reasons[25..], ["suggested"; 35], "{slug}");
        http.assert_sent_count(6);
    }
    Ok(())
}

#[laravel::test]
async fn one_unusable_decision_does_not_stop_the_other_rows(app: Application) -> laravel::Result<()> {
    let owner = make_user("bank-ai-one-bad@example.com").await;
    let ws_id = create_workspace(&app, &owner, "bank-ai-one-bad").await;
    let owner_id = owner.id as i64;
    let bank_id = account_id(ws_id, owner_id, "10200").await;
    let expense_id = account_id(ws_id, owner_id, "60100").await;
    let conn = connection(ws_id, "subq", None).await?;
    let model_id = model(ws_id, conn, "subq-snap-test", json!(["decision"])).await?;
    set_default(ws_id, "decision", &[model_id]).await?;
    let candidates = ai_candidates(ws_id, owner_id, bank_id).await;
    let mut labels: Vec<String> = candidates.iter().map(|(label, _, _, _)| label.clone()).collect();
    labels.push("no_confident_match".to_string());
    let answer = choice_answer(&labels, &labels[0], 0.94, 0.93, 0.05);
    let _http = client::fake()
        .with(
            "api.subq.ai/v1/systemone",
            client::sequence()
                .push(decision_response(vec![]))
                .push(decision_response(vec![("row_26".to_string(), answer)])),
        )
        .prevent_stray_requests();

    let rows = (1..=26).map(|index| row(index, "Office supplies")).collect::<Vec<_>>();
    let response = app
        .post("/w/bank-ai-one-bad/transactions/import/bank/validate")
        .acting_as(&owner)
        .json(import_payload(bank_id, expense_id, Value::Array(rows)))
        .await;
    response.assert_status(200);
    let rows = response.json()["rows"].clone();
    assert_eq!(rows[0]["category_suggestion"]["reason"], "schema_invalid");
    assert_eq!(rows[25]["category_suggestion"]["status"], "suggested");
    Ok(())
}
