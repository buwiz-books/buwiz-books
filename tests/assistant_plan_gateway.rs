use std::time::{Duration, Instant};

use app::ai::{Ai, AiError, AiRequest, AiTool, RequestBudget, parse_json, parse_json_strict};
use app::assistant::plan::{
    ASSISTANT_PLAN, ModelPlan, PlanCallError, PlanHint, PlanKind, PlanningCatalog, ScopeChoice, build_plan_request,
    plan_catalog_with_budget, plan_question,
};
use app::models::{User, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::Method;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

const FAKE_KEY: &str = "sk-test-plan-0123456789abcdefWXYZ";

fn openai_reply(content: &str) -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": content } }],
        "usage": { "prompt_tokens": 180, "completion_tokens": 42 },
    })
}

fn valid_propose_json() -> &'static str {
    r#"{"kind":"propose","operation":"ledger.account_activity","hints":[{"field":"account","source":"question","text":"Cash in Bank"},{"field":"period","source":"question","text":"this month"}],"unused":[]}"#
}

async fn workspace(app: &Application, slug: &str) -> laravel::Result<Uuid> {
    let pw = Password::from("AiPlan!2026");
    let email = format!("{slug}@example.com");
    let owner: User = create!(User {
        name: "AI Plan",
        email: &email,
        email_verified_at: laravel::now(),
        password: &pw,
    })
    .await?;
    let resp = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": format!("{slug} books"),
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila"
        }))
        .await;
    resp.assert_status(201);
    Ok(resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap())
}

async fn connection(
    ws_id: Uuid,
    kind: &str,
    base_url: Option<&str>,
    supports_json_schema: bool,
) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let kind = kind.to_string();
    let base_url = base_url.map(str::to_string);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({id}, {ws_id}, {kind}, {kind}, {base_url}, {encrypted}, {mask}, {supports_json_schema})"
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

async fn set_task_override(ws_id: Uuid, task: &str, model_ids: &[Uuid]) -> laravel::Result<()> {
    let id = str::uuid();
    let task = task.to_string();
    let model_ids = serde_json::to_string(model_ids).unwrap();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_task_overrides (id, workspace_id, task, model_ids)
             VALUES ({id}, {ws_id}, {task}, {model_ids}::jsonb)
             ON CONFLICT (workspace_id, task) DO UPDATE SET model_ids = EXCLUDED.model_ids"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

#[derive(db::FromRow, Debug)]
struct InvocationRow {
    task: String,
    status: String,
    error_class: Option<String>,
    tokens_in: Option<i32>,
    tokens_out: Option<i32>,
}

async fn invocations(ws_id: Uuid) -> laravel::Result<Vec<InvocationRow>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT task, status, error_class, tokens_in, tokens_out
             FROM ai_invocations
             WHERE workspace_id = {ws_id}
             ORDER BY created_at, id"
        )
        .select_as()
        .await
    })
    .await
}

#[test]
fn strict_planner_parser_rejects_prose_fences_and_unknown_fields_without_changing_global_parser() {
    let bare = valid_propose_json();
    let fenced = format!("```json\n{bare}\n```");
    let prose = format!("Sure, here is the plan: {bare} Hope that helps!");
    let unknown_field =
        r#"{"kind":"propose","operation":"ledger.account_activity","hints":[],"unused":[],"total":"100.00"}"#;

    // Global parse_json keeps accepting fenced/prose JSON for existing callers.
    assert!(parse_json::<ModelPlan>(bare).is_some());
    assert!(parse_json::<ModelPlan>(&fenced).is_some());
    assert!(parse_json::<ModelPlan>(&prose).is_some());

    // Planner-only strict parser accepts only one bare JSON object matching ModelPlan.
    let parsed = parse_json_strict::<ModelPlan>(&format!("  {bare}\n")).expect("bare JSON passes strict parser");
    assert_eq!(parsed.kind, PlanKind::Propose);
    assert_eq!(parsed.operation.as_deref(), Some("ledger.account_activity"));
    assert_eq!(
        parsed.hints,
        vec![
            PlanHint {
                field: "account".into(),
                source: "question".into(),
                text: "Cash in Bank".into(),
            },
            PlanHint {
                field: "period".into(),
                source: "question".into(),
                text: "this month".into(),
            },
        ]
    );

    assert!(parse_json_strict::<ModelPlan>(&fenced).is_none());
    assert!(parse_json_strict::<ModelPlan>(&prose).is_none());
    assert!(parse_json_strict::<ModelPlan>(unknown_field).is_none());
    assert!(
        parse_json_strict::<ModelPlan>(
            r#"{"kind":"propose","operation":"ledger.account_activity","hints":[],"unused":[],"user_approved":true}"#
        )
        .is_none()
    );
    assert!(parse_json_strict::<ModelPlan>("[]").is_none());
    assert!(parse_json_strict::<ModelPlan>("").is_none());
}

#[laravel::test]
async fn assistant_plan_uses_strict_schema_task_override_and_records_usage(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-happy").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let default_model = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    let planner_model = model(ws_id, conn, "gpt-4.1-nano", json!(["text"])).await?;
    set_default(ws_id, "text", &[default_model]).await?;
    set_task_override(ws_id, ASSISTANT_PLAN.name.as_str(), &[planner_model]).await?;

    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", openai_reply(valid_propose_json()))
        .prevent_stray_requests();

    let outcome = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show me Cash in Bank for this month",
        &[ScopeChoice::new("view_scope", "Current view")],
    )
    .await?
    .expect("plan outcome");

    assert_eq!(outcome.plan.kind, PlanKind::Propose);
    assert_eq!(outcome.plan.operation.as_deref(), Some("ledger.account_activity"));
    assert_eq!(outcome.http_attempts, 1);
    assert_eq!(outcome.tokens_in, Some(180));
    assert_eq!(outcome.tokens_out, Some(42));
    assert_eq!(outcome.model_label, "openai · gpt-4.1-nano");

    http.assert_sent_count(1);
    http.assert_sent(|request: &Request| {
        let body = request.data();
        request.method() == Method::POST
            && body["model"] == "gpt-4.1-nano"
            && body["response_format"]["type"] == "json_schema"
            && body["response_format"]["json_schema"]["name"] == "assistant_plan"
            && body["response_format"]["json_schema"]["strict"] == true
            && body.get("reasoning_effort").is_none()
            && body.get("tools").is_none()
            && body["max_completion_tokens"] == 1280
    });

    let rows = invocations(ws_id).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task, "assistant_plan");
    assert_eq!(rows[0].status, "ok");
    assert_eq!(rows[0].error_class, None);
    assert_eq!((rows[0].tokens_in, rows[0].tokens_out), (Some(180), Some(42)));
    Ok(())
}

#[laravel::test]
async fn savant_plans_partial_inputs_with_low_effort_and_the_same_schema_budget(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-savant").await?;
    let conn = connection(ws_id, "subq", None, true).await?;
    let savant = model(ws_id, conn, "subq-savant-1.4", json!(["text"])).await?;
    set_task_override(ws_id, ASSISTANT_PLAN.name.as_str(), &[savant]).await?;
    let partial = r#"{"kind":"propose","operation":"ledger.account_activity","hints":[{"field":"account","source":"question","text":"Cash in Bank"}],"unused":[]}"#;
    let http = client::fake()
        .with("api.subq.ai/v1/chat/completions", openai_reply(partial))
        .prevent_stray_requests();

    let outcome = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show account activity for Cash in Bank",
        &[],
    )
    .await?
    .expect("partial plan");
    assert_eq!(outcome.http_attempts, 1);
    assert_eq!(outcome.plan, serde_json::from_str::<ModelPlan>(partial).unwrap());
    http.assert_sent_count(1);
    http.assert_sent(|request: &Request| {
        let body = request.data();
        body["reasoning_effort"] == "low"
            && body["max_tokens"] == 2048
            && body["response_format"]["json_schema"]["strict"] == true
            && body.get("temperature").is_none()
            && body.get("tools").is_none()
    });
    Ok(())
}

#[laravel::test]
async fn shared_budget_counts_prose_rejection_and_repair_and_stops_at_two_http_sends(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-repair").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let m1 = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    let m2 = model(ws_id, conn, "gpt-4.1-nano", json!(["text"])).await?;
    set_default(ws_id, "text", &[m1, m2]).await?;

    // Attempt 1 returns prose-wrapped JSON (rejected by strict parser); attempt 2 repairs cleanly.
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(openai_reply(&format!("Sure: {}", valid_propose_json())))
                .push(openai_reply(valid_propose_json())),
        )
        .prevent_stray_requests();

    let outcome = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show me Cash in Bank for this month",
        &[],
    )
    .await?
    .expect("repair succeeds on second HTTP attempt");
    assert_eq!(outcome.http_attempts, 2);
    http.assert_sent_count(2);

    let rows = invocations(ws_id).await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].status, "error");
    assert_eq!(rows[0].error_class.as_deref(), Some("schema_invalid"));
    assert_eq!(rows[1].status, "ok");

    // When both attempt 1 and repair fail strict parsing, stop at 2 HTTP sends without trying m2.
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(openai_reply(
                    "```json\n{\"kind\":\"clarify\",\"operation\":null,\"hints\":[],\"unused\":[]}\n```",
                ))
                .push(openai_reply(
                    "Still prose {\"kind\":\"clarify\",\"operation\":null,\"hints\":[],\"unused\":[]}",
                ))
                .push(openai_reply(valid_propose_json())),
        )
        .prevent_stray_requests();

    let err = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show me Cash in Bank for this month",
        &[],
    )
    .await?
    .unwrap_err();
    assert_eq!(err, PlanCallError::Provider(AiError::SchemaInvalid));
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn retry_after_http_dates_respect_remaining_planning_time(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-date").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let planner = model(ws_id, conn, "gpt-4o-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[planner]).await?;
    for (status, delay, fits) in [
        (429, "Wed, 21 Oct 2015 07:28:30 GMT", true),
        (503, "Fri, 01 Jan 2100 00:00:00 GMT", false),
        (503, "3600", false),
    ] {
        let http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                client::sequence()
                    .push(client::response().status(status).header("retry-after", delay))
                    .push(openai_reply(valid_propose_json())),
            )
            .prevent_stray_requests();
        let plan = plan_question(ws_id, None, WorkspaceRole::Owner, true, "Cash in Bank this month", &[]).await?;
        if fits {
            assert_eq!(plan.unwrap().http_attempts, 2);
            http.assert_sent_count(2);
        } else {
            assert_eq!(plan.unwrap_err(), PlanCallError::Provider(AiError::Timeout));
            http.assert_sent_count(1);
        }
    }
    Ok(())
}

#[laravel::test]
async fn gateway_timeout_retries_once_and_records_timeout_usage(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-504").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let planner = model(ws_id, conn, "gpt-4o-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[planner]).await?;
    // Some gateways answer 200 and give the status in the body.
    for timed_out in [
        client::response().status(504),
        client::response().json(json!({ "error": { "code": 504 } })),
    ] {
        let http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                client::sequence()
                    .push(timed_out)
                    .push(openai_reply(valid_propose_json())),
            )
            .prevent_stray_requests();
        let plan = plan_question(ws_id, None, WorkspaceRole::Owner, true, "Cash in Bank this month", &[])
            .await?
            .unwrap();
        assert_eq!(plan.http_attempts, 2);
        http.assert_sent_count(2);
    }
    let rows = invocations(ws_id).await?;
    assert_eq!(rows.len(), 4);
    let timeouts = rows.iter().filter(|row| row.error_class.as_deref() == Some("timeout"));
    assert_eq!(timeouts.count(), 2);
    Ok(())
}

#[laravel::test]
async fn shared_budget_counts_compatible_schema_fallback_and_transport_retries(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-fallback-cap").await?;
    let conn = connection(ws_id, "openai_compatible", Some("https://llm.example.test/v1/"), true).await?;
    let m1 = model(ws_id, conn, "llama-a", json!(["text"])).await?;
    let m2 = model(ws_id, conn, "llama-b", json!(["text"])).await?;
    set_default(ws_id, "text", &[m1, m2]).await?;

    // 1st HTTP attempt: 400 Unsupported on native json_schema.
    // 2nd HTTP attempt: prompt-schema fallback returns prose-wrapped JSON.
    // Budget (2 HTTP sends) is now exhausted -> NO 3rd HTTP send for repair or m2 fallback.
    let http = client::fake()
        .with(
            "llm.example.test/v1/chat/completions",
            client::sequence()
                .push(
                    client::response()
                        .status(400)
                        .json(json!({ "error": "json_schema unsupported" })),
                )
                .push(openai_reply(&format!("```json\n{}\n```", valid_propose_json())))
                .push(openai_reply(valid_propose_json())),
        )
        .prevent_stray_requests();

    let err = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show me Cash in Bank for this month",
        &[],
    )
    .await?
    .unwrap_err();
    assert_eq!(err, PlanCallError::Provider(AiError::SchemaInvalid));
    http.assert_sent_count(2);

    // A 503 from m1 moves on to m2, whose 503 uses up the 2nd HTTP attempt -> NO 3rd HTTP send.
    let http = client::fake()
        .with(
            "llm.example.test/v1/chat/completions",
            client::sequence()
                .push(client::response().status(503).json(json!({ "error": "busy" })))
                .push(client::response().status(503).json(json!({ "error": "still busy" })))
                .push(openai_reply(valid_propose_json())),
        )
        .prevent_stray_requests();

    let err = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show me Cash in Bank for this month",
        &[],
    )
    .await?
    .unwrap_err();
    assert_eq!(err, PlanCallError::Provider(AiError::Provider(503)));
    http.assert_sent_count(2);
    http.assert_sent(|request: &Request| request.data()["model"] == "llama-a");
    http.assert_sent(|request: &Request| request.data()["model"] == "llama-b");
    Ok(())
}

#[laravel::test]
async fn planner_rechecks_the_last_monthly_slot_for_schema_and_transport_retries(
    app: Application,
) -> laravel::Result<()> {
    for status in [400, 503] {
        let ws_id = workspace(&app, &format!("plan-last-slot-{status}")).await?;
        let conn = connection(ws_id, "openai_compatible", Some("https://llm.example.test/v1/"), true).await?;
        let model_id = model(ws_id, conn, "llama", json!(["text"])).await?;
        set_default(ws_id, "text", &[model_id]).await?;
        with_admin_context(async move || {
            db::query!("UPDATE workspaces SET ai_monthly_request_cap = 1 WHERE id = {ws_id}")
                .statement()
                .await?;
            Ok(())
        })
        .await?;
        let http = client::fake()
            .with(
                "llm.example.test/v1/chat/completions",
                client::sequence()
                    .push(client::response().status(status).json(json!({"error":"retry"})))
                    .push(openai_reply(valid_propose_json())),
            )
            .prevent_stray_requests();
        let result = plan_question(
            ws_id,
            None,
            WorkspaceRole::Accountant,
            true,
            "Show me cash this month",
            &[],
        )
        .await?;
        assert_eq!(result.unwrap_err(), PlanCallError::Provider(AiError::RequestCap));
        http.assert_sent_count(1);
        let rows = invocations(ws_id).await?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].status, "error");
        assert_eq!(rows[1].status, "rejected");
    }
    Ok(())
}

#[laravel::test]
async fn shared_budget_allows_model_fallback_within_two_http_attempts(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-model-fallback").await?;
    let conn1 = connection(ws_id, "openai", None, true).await?;
    let conn2 = connection(
        ws_id,
        "openai_compatible",
        Some("https://backup.example.test/v1/"),
        true,
    )
    .await?;
    let m1 = model(ws_id, conn1, "gpt-4.1-mini", json!(["text"])).await?;
    let m2 = model(ws_id, conn2, "backup-model", json!(["text"])).await?;
    set_default(ws_id, "text", &[m1, m2]).await?;

    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::response().status(401).json(json!({ "error": "bad key" })),
        )
        .with(
            "backup.example.test/v1/chat/completions",
            openai_reply(valid_propose_json()),
        )
        .prevent_stray_requests();

    let outcome = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show me Cash in Bank for this month",
        &[],
    )
    .await?
    .expect("fallback model succeeds on attempt 2");
    assert_eq!(outcome.http_attempts, 2);
    assert_eq!(outcome.model_label, "openai_compatible · backup-model");
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn rejects_mixed_tools_schema_expired_deadline_quota_cap_and_empty_catalog(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-guards").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let m = model(ws_id, conn, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[m]).await?;

    let http = client::fake().prevent_stray_requests();
    let catalog = PlanningCatalog::for_role(WorkspaceRole::Accountant, true);

    // 1. Mixed tools + schema is rejected before any reservation or HTTP send.
    let mixed = build_plan_request("Show Cash in Bank this month", &catalog, &[])
        .expect("plan request")
        .tool(AiTool::new(
            "forbidden_tool",
            "Never allowed",
            json!({"type": "object"}),
        ));
    let budget = RequestBudget::new(2, Duration::from_secs(10));
    let err = Ai::for_workspace(ws_id, None)
        .json_strict_bounded::<ModelPlan>(ASSISTANT_PLAN, &mixed, &budget)
        .await?
        .unwrap_err();
    assert_eq!(err, AiError::Unsupported);
    assert_eq!(budget.http_attempts_used(), 0);

    // 2. Missing schema is rejected before any reservation or HTTP send.
    let no_schema = AiRequest::new("Plan").text("Show Cash in Bank");
    let err = Ai::for_workspace(ws_id, None)
        .json_strict_bounded::<ModelPlan>(ASSISTANT_PLAN, &no_schema, &budget)
        .await?
        .unwrap_err();
    assert_eq!(err, AiError::Unsupported);

    // 3. Expired deadline stops immediately with 0 HTTP sends and 0 reservations.
    let expired = RequestBudget::new(2, Duration::ZERO);
    let err = plan_catalog_with_budget(ws_id, None, &catalog, "Show Cash in Bank this month", &[], &expired)
        .await?
        .unwrap_err();
    assert_eq!(err, PlanCallError::Provider(AiError::Timeout));
    assert_eq!(expired.http_attempts_used(), 0);

    // 4. Empty eligible catalog (production preview-only or Viewer) makes 0 HTTP sends.
    let prod_err = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        false,
        "Show Cash in Bank this month",
        &[],
    )
    .await?
    .unwrap_err();
    assert_eq!(prod_err, PlanCallError::NoEligibleOperations);

    let viewer_err = plan_question(
        ws_id,
        None,
        WorkspaceRole::Viewer,
        true,
        "Show Cash in Bank this month",
        &[],
    )
    .await?
    .unwrap_err();
    assert_eq!(viewer_err, PlanCallError::NoEligibleOperations);

    http.assert_nothing_sent();
    assert!(invocations(ws_id).await?.is_empty());

    // 5. Existing workspace monthly quota cap blocks planning with AiError::RequestCap and 0 HTTP sends.
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 0 WHERE id = {ws_id}")
            .statement()
            .await?;
        Ok(())
    })
    .await?;

    let err = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show Cash in Bank this month",
        &[],
    )
    .await?
    .unwrap_err();
    assert_eq!(err, PlanCallError::Provider(AiError::RequestCap));
    http.assert_nothing_sent();

    let rows = invocations(ws_id).await?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].task, "assistant_plan");
    assert_eq!(rows[0].status, "rejected");
    assert_eq!(rows[0].error_class.as_deref(), Some("budget"));
    Ok(())
}

#[test]
fn planning_can_be_disabled_independently_without_sending_http_requests() {
    let disabled_app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("BOOKS_ACTIVITY_PILOT", "true"), ("BOOKS_ASSISTANT_PLANNING", "false")])
        .create();

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    rt.block_on(disabled_app.scope(async || {
        let http = client::fake().prevent_stray_requests();
        let err = plan_question(
            str::uuid(),
            None,
            WorkspaceRole::Accountant,
            true,
            "Show Cash in Bank this month",
            &[],
        )
        .await
        .expect("no db error")
        .unwrap_err();
        assert_eq!(err, PlanCallError::Disabled);
        http.assert_nothing_sent();
    }));
}

#[laravel::test]
async fn a_busy_first_model_hands_the_second_send_to_the_next_model(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-busy-first").await?;
    let first = connection(ws_id, "openai", None, true).await?;
    let second = connection(
        ws_id,
        "openai_compatible",
        Some("https://backup.example.test/v1/"),
        true,
    )
    .await?;
    let m1 = model(ws_id, first, "gpt-4.1-mini", json!(["text"])).await?;
    let m2 = model(ws_id, second, "backup-model", json!(["text"])).await?;
    set_default(ws_id, "text", &[m1, m2]).await?;

    for busy in [
        client::response().status(503),
        client::response().status(429).header("retry-after", "6"),
        client::response().status(503).header("retry-after", "3600"),
    ] {
        let http = client::fake()
            .with("api.openai.com/v1/chat/completions", busy)
            .with(
                "backup.example.test/v1/chat/completions",
                openai_reply(valid_propose_json()),
            )
            .prevent_stray_requests();
        let started = Instant::now();
        let outcome = plan_question(
            ws_id,
            None,
            WorkspaceRole::Accountant,
            true,
            "Show me Cash in Bank for this month",
            &[],
        )
        .await?
        .expect("the second model plans");
        assert_eq!(outcome.http_attempts, 2);
        assert_eq!(outcome.model_label, "openai_compatible · backup-model");
        assert!(started.elapsed() < Duration::from_secs(6));
        http.assert_sent_count(2);
    }
    let classes: Vec<_> = invocations(ws_id)
        .await?
        .into_iter()
        .filter_map(|row| row.error_class)
        .collect();
    assert_eq!(classes.len(), 3);
    assert!(!classes.iter().any(|class| class == "timeout"), "{classes:?}");
    Ok(())
}

#[laravel::test]
async fn a_refused_plan_leaves_the_second_send_to_the_next_model(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-refused").await?;
    let first = connection(ws_id, "anthropic", None, true).await?;
    let second = connection(ws_id, "openai", None, true).await?;
    let m1 = model(ws_id, first, "claude-haiku-4-5", json!(["text"])).await?;
    let m2 = model(ws_id, second, "gpt-4.1-mini", json!(["text"])).await?;
    set_default(ws_id, "text", &[m1, m2]).await?;

    let http = client::fake()
        .with(
            "api.anthropic.com/v1/messages",
            json!({ "content": [], "stop_reason": "refusal", "usage": { "input_tokens": 90, "output_tokens": 3 } }),
        )
        .with("api.openai.com/v1/chat/completions", openai_reply(valid_propose_json()))
        .prevent_stray_requests();
    let outcome = plan_question(
        ws_id,
        None,
        WorkspaceRole::Accountant,
        true,
        "Show me Cash in Bank for this month",
        &[],
    )
    .await?
    .expect("the second model plans");
    assert_eq!(outcome.http_attempts, 2);
    assert_eq!(outcome.model_label, "openai · gpt-4.1-mini");
    http.assert_sent_count(2);

    let rows = invocations(ws_id).await?;
    let refused = rows.iter().find(|row| row.status == "error").expect("refused attempt");
    assert_eq!(refused.error_class.as_deref(), Some("refused"));
    assert_eq!((refused.tokens_in, refused.tokens_out), (Some(90), Some(3)));
    Ok(())
}

#[laravel::test]
async fn the_planner_gives_thinking_claude_models_more_tokens_and_low_effort(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "plan-claude").await?;
    let conn = connection(ws_id, "anthropic", None, true).await?;
    let plan: Value = serde_json::from_str(valid_propose_json()).unwrap();
    for (model_id, limit, effort) in [
        ("claude-haiku-5-5", 2048, json!("low")),
        ("claude-haiku-4-5", 1280, Value::Null),
    ] {
        let planner = model(ws_id, conn, model_id, json!(["text"])).await?;
        set_default(ws_id, "text", &[planner]).await?;
        let http = client::fake()
            .with(
                "api.anthropic.com/v1/messages",
                json!({ "content": [{ "type": "tool_use", "name": "emit_result", "input": plan }] }),
            )
            .prevent_stray_requests();
        plan_question(
            ws_id,
            None,
            WorkspaceRole::Accountant,
            true,
            "Show me Cash in Bank for this month",
            &[],
        )
        .await?
        .expect("plan outcome");
        http.assert_sent_count(1);
        http.assert_sent(|request: &Request| {
            let body = request.data();
            body["model"] == model_id && body["max_tokens"] == limit && body["output_config"]["effort"] == effort
        });
    }
    Ok(())
}
