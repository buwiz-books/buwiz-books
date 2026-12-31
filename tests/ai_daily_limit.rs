//! What the AI may cost in one day: for one business, and for all businesses of the server together.
//! The model costs 0.50 for a million tokens in and 2.00 for a million tokens out.

use std::time::{Duration, Instant};

use app::ai::{Ai, AiError, AiRequest, AiTask, AiTaskName, RequestBudget, usage};
use app::models::{AiCapability, User, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

const CHAT: AiTask = AiTask {
    name: AiTaskName::WorkspaceAssistant,
    capability: AiCapability::Text,
};
/// 1,000 tokens in and 1,024 out cost 0.002548.
const ESTIMATE: usage::TokenEstimate = usage::TokenEstimate {
    tokens_in: 1_000,
    tokens_out: 1_024,
};

fn server_with(limit: &str) -> Application {
    app::testing::configure()
        .with_envs([("BOOKS_AI_SERVER_DAILY_LIMIT_USD", limit)])
        .create()
}

fn small_server() -> Application {
    server_with("0.02")
}

fn one_call_server() -> Application {
    server_with("0.003")
}

fn two_call_server() -> Application {
    server_with("0.006")
}

fn half_dollar_server() -> Application {
    server_with("0.50")
}

/// A request of 3,000 letters whose answer has at most 1,024 tokens.
fn question() -> AiRequest {
    AiRequest::new("a".repeat(1_000)).text("b".repeat(2_000))
}

fn openai_reply() -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": "Rent" } }],
        "usage": { "prompt_tokens": 1200, "completion_tokens": 300 },
    })
}

async fn make_user(name: &str) -> laravel::Result<User> {
    let password = Password::from("AiDay!2026");
    create!(User {
        name,
        email: format!("{name}@example.com"),
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
}

#[derive(Clone, Copy)]
struct Shop {
    ws_id: Uuid,
    owner_id: i64,
    connection_id: Uuid,
    model_id: Uuid,
}

impl Shop {
    /// A business in Manila whose text model has both prices.
    async fn open(app: &Application, owner: &User, slug: &str) -> laravel::Result<Self> {
        let created = app
            .post("/workspaces")
            .acting_as(owner)
            .json(json!({ "name": slug, "slug": slug, "functional_currency": "PHP", "timezone": "Asia/Manila" }))
            .await;
        created.assert_status(201);
        let shop = Self {
            ws_id: created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap(),
            owner_id: owner.id as i64,
            connection_id: str::uuid(),
            model_id: str::uuid(),
        };
        let Self {
            ws_id,
            connection_id,
            model_id,
            ..
        } = shop;
        let default_id = str::uuid();
        let (key, mask) = (
            encrypt_api_key("sk-test-0123456789")?,
            mask_api_key("sk-test-0123456789"),
        );
        let model_ids = json!([model_id]).to_string();
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO ai_connections (id, workspace_id, kind, label, api_key_encrypted, key_mask)
                 VALUES ({connection_id}, {ws_id}, 'openai', 'OpenAI', {key}, {mask})"
            )
            .insert()
            .await?;
            db::query!(
                "INSERT INTO ai_models
                     (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
                 VALUES ({model_id}, {ws_id}, {connection_id}, 'gpt-4.1-mini', '[\"text\"]'::jsonb, 0.5, 2)"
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
        Ok(shop)
    }

    /// Adds a text model after the others, with one price for tokens in and out.
    async fn add_model(self, name: &str, price: &str) -> laravel::Result<Uuid> {
        let (ws_id, connection_id, id) = (self.ws_id, self.connection_id, str::uuid());
        let (name, price) = (name.to_string(), price.to_string());
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO ai_models
                     (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
                 VALUES ({id}, {ws_id}, {connection_id}, {name}, '[\"text\"]'::jsonb, {price}::numeric, {price}::numeric)"
            )
            .insert()
            .await?;
            db::query!(
                "UPDATE ai_capability_defaults SET model_ids = model_ids || jsonb_build_array({id}::text)
                 WHERE workspace_id = {ws_id}"
            )
            .update()
            .await
        })
        .await?;
        Ok(id)
    }

    /// The models that answered the calls of this test.
    async fn answered_by(self) -> laravel::Result<Vec<String>> {
        let ws_id = self.ws_id;
        with_admin_context(async move || {
            db::query!(
                "SELECT model_name FROM ai_invocations
                 WHERE workspace_id = {ws_id} AND task <> 'earlier' AND status = 'ok' ORDER BY created_at, id"
            )
            .select_as()
            .await
        })
        .await
    }

    async fn limit(self, usd: &str) -> laravel::Result<()> {
        let (ws_id, usd) = (self.ws_id, usd.to_string());
        with_admin_context(async move || {
            db::query!("UPDATE workspaces SET ai_daily_budget_usd = {usd}::numeric WHERE id = {ws_id}")
                .update()
                .await?;
            Ok(())
        })
        .await
    }

    async fn limit_month(self, usd: &str, requests: Option<i32>) -> laravel::Result<()> {
        let (ws_id, usd) = (self.ws_id, usd.to_string());
        with_admin_context(async move || {
            db::query!(
                "UPDATE workspaces SET ai_monthly_budget_usd = {usd}::numeric, ai_monthly_request_cap = {requests}
                 WHERE id = {ws_id}"
            )
            .update()
            .await?;
            Ok(())
        })
        .await
    }

    /// Replaces every call so far with one that cost `usd`, `seconds` after midnight in Manila.
    async fn has_used(self, usd: &str, seconds: i32) -> laravel::Result<()> {
        let (ws_id, usd) = (self.ws_id, usd.to_string());
        with_admin_context(async move || {
            db::query!("DELETE FROM ai_invocations WHERE workspace_id = {ws_id}")
                .delete()
                .await?;
            db::query!(
                "INSERT INTO ai_invocations (id, workspace_id, task, capability, status, cost_usd, created_at)
                 VALUES (gen_random_uuid(), {ws_id}, 'earlier', 'text', 'ok', {usd}::numeric,
                         date_trunc('day', now(), 'Asia/Manila') + {seconds} * INTERVAL '1 second')"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await
    }

    /// Adds a call that cost `usd`, `hours` after midnight UTC.
    async fn used_at(self, usd: &str, hours: i32) -> laravel::Result<()> {
        let (ws_id, usd) = (self.ws_id, usd.to_string());
        with_admin_context(async move || {
            db::query!(
                "INSERT INTO ai_invocations (id, workspace_id, task, capability, status, cost_usd, created_at)
                 VALUES (gen_random_uuid(), {ws_id}, 'earlier', 'text', 'ok', {usd}::numeric,
                         date_trunc('day', now(), 'UTC') + {hours} * INTERVAL '1 hour')"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await
    }

    /// Moves the business to a time zone in which midnight was a moment ago.
    async fn midnight_is_now(self) -> laravel::Result<()> {
        let ws_id = self.ws_id;
        with_admin_context(async move || {
            db::query!(
                "UPDATE workspaces SET timezone = 'X+' || to_char(now() AT TIME ZONE 'UTC', 'HH24:MI:SS')
                 WHERE id = {ws_id}"
            )
            .update()
            .await?;
            Ok(())
        })
        .await
    }

    async fn ask(self) -> laravel::Result<Result<String, AiError>> {
        let answer = Ai::for_workspace(self.ws_id, None).text(CHAT, &question()).await?;
        Ok(answer.map(|outcome| outcome.value))
    }

    async fn reserve(self) -> laravel::Result<usage::ReservationOutcome> {
        usage::reserve(usage::Reservation {
            workspace_id: self.ws_id,
            user_id: None,
            task: "daily_limit",
            capability: "text",
            connection_id: self.connection_id,
            model_id: self.model_id,
            prompt_fingerprint: None,
            estimate: ESTIMATE,
        })
        .await
    }

    async fn used_today(self) -> laravel::Result<String> {
        with_admin_context(async move || usage::used_today(self.ws_id).await).await
    }

    /// Status, error class, cost and what counts for the day of each call that this test made, in order.
    async fn calls(self) -> laravel::Result<Vec<String>> {
        let ws_id = self.ws_id;
        with_admin_context(async move || {
            db::query!(
                "SELECT concat_ws(' ', status, error_class, coalesce(cost_usd::text, '-'), day_cost_usd)
                 FROM ai_invocations WHERE workspace_id = {ws_id} AND task <> 'earlier' ORDER BY created_at, id"
            )
            .select_as()
            .await
        })
        .await
    }
}

/// An app whose changes are saved, so calls on other connections see them.
async fn saving_app(server_limit: &str) -> laravel::Result<Application> {
    let outside = db::default_connection()?.outside_transaction();
    let database: String = db::query!(outside, "SELECT current_database()")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("current test database missing"))?;
    let base_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://postgres:password@127.0.0.1:5432/laravel".into());
    let (prefix, _) = base_url
        .rsplit_once('/')
        .ok_or_else(|| laravel::Error::msg("DATABASE_URL does not name a database"))?;
    let url = format!("{prefix}/{database}");
    Ok(app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url.clone()),
            ("ADMIN_DATABASE_URL", url),
            ("BOOKS_AI_SERVER_DAILY_LIMIT_USD", server_limit.to_string()),
        ])
        .create())
}

/// Opens `count` businesses, reserves ten calls at the same moment, spread over them, and returns how many
/// were taken and why the others were refused.
async fn ten_calls_at_once(
    count: usize,
    daily_limit: &'static str,
    server_limit: &str,
) -> laravel::Result<(usize, Vec<AiError>)> {
    let app = saving_app(server_limit).await?;
    let opener = app.clone();
    let name = format!("rush-{}", str::uuid().simple());
    let shops = app
        .scope(async move || {
            let owner = make_user(&name).await?;
            let mut shops = Vec::new();
            for index in 0..count {
                let shop = Shop::open(&opener, &owner, &format!("{name}-{index}")).await?;
                shop.limit(daily_limit).await?;
                shops.push(shop);
            }
            Ok::<_, laravel::Error>(shops)
        })
        .await?;

    let all = shops.clone();
    let outcomes = app
        .scope(async move || {
            let start = std::sync::Arc::new(tokio::sync::Barrier::new(10));
            let calls: Vec<_> = (0..10)
                .map(|index| {
                    let (shop, start) = (all[index % all.len()], start.clone());
                    laravel::task::spawn(async move {
                        start.wait().await;
                        shop.reserve().await
                    })
                })
                .collect();
            let mut outcomes = Vec::new();
            for call in calls {
                outcomes.push(call.await.expect("reservation task"));
            }
            outcomes
        })
        .await;

    app.scope(async move || {
        for Shop { ws_id, owner_id, .. } in shops {
            db::query!("DELETE FROM workspaces WHERE id = {ws_id}")
                .statement()
                .await?;
            db::query!(
                "DELETE FROM users WHERE id = {owner_id}
                   AND NOT EXISTS (SELECT 1 FROM workspaces WHERE created_by = {owner_id})"
            )
            .statement()
            .await?;
        }
        Ok::<_, laravel::Error>(())
    })
    .await?;

    let mut taken = 0;
    let mut refused = Vec::new();
    for outcome in outcomes {
        match outcome? {
            usage::ReservationOutcome::Reserved { .. } => taken += 1,
            usage::ReservationOutcome::Rejected(error) => refused.push(error),
            other => panic!("neither taken nor refused: {other:?}"),
        }
    }
    Ok((taken, refused))
}

#[laravel::test]
async fn a_business_stops_at_its_daily_limit(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-limit").await?, "day-limit").await?;
    shop.limit("0.01").await?;
    let http = client::fake()
        .with("api.openai.com/*", openai_reply())
        .prevent_stray_requests();

    shop.has_used("0.007", 0).await?;
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(1);

    let http = client::fake().prevent_stray_requests();
    shop.has_used("0.009", 0).await?;
    let refused = shop.ask().await?.unwrap_err();
    assert_eq!(refused, AiError::DailyLimit);
    assert_eq!(
        refused.to_string(),
        "The AI has used its money for today. You can type the numbers in the boxes. The AI is back tomorrow"
    );
    http.assert_nothing_sent();
    assert_eq!(shop.calls().await?, ["rejected daily_limit - 0.00000000"]);
    assert_eq!(shop.used_today().await?, "0.009");
    Ok(())
}

#[laravel::test]
async fn the_real_cost_replaces_the_estimate(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-cost").await?, "day-cost").await?;
    let _http = client::fake()
        .with("api.openai.com/*", openai_reply())
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    assert_eq!(shop.calls().await?, ["ok 0.001200 0.00120000"]);
    assert_eq!(shop.used_today().await?, "0.0012");
    Ok(())
}

#[laravel::test]
async fn a_call_that_timed_out_keeps_its_estimate(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-timeout").await?, "day-timeout").await?;
    let usage::ReservationOutcome::Reserved { invocation_id, .. } = shop.reserve().await? else {
        panic!("the first call of the day is taken");
    };
    assert_eq!(shop.used_today().await?, "0.002548");
    usage::finalize(usage::Finalization {
        invocation_id,
        workspace_id: shop.ws_id,
        error: Some(&AiError::Timeout),
        http_attempts: 1,
        billable_attempts: 1,
        tokens_in: None,
        tokens_out: None,
        latency_ms: 60_000,
    })
    .await?;
    assert_eq!(shop.calls().await?, ["error timeout - 0.00254800"]);
    assert_eq!(shop.used_today().await?, "0.002548");
    Ok(())
}

/// Sends one call on a day without other calls, and returns its error and what it counts for today.
async fn cost_of(shop: Shop, answer: impl Into<client::FakeHandler>) -> laravel::Result<(AiError, String)> {
    shop.has_used("0", 0).await?;
    let _http = client::fake().with("api.openai.com/*", answer).prevent_stray_requests();
    let error = shop.ask().await?.unwrap_err();
    Ok((error, shop.used_today().await?))
}

#[laravel::test]
async fn a_call_that_the_provider_refused_or_never_got_costs_nothing(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-refused").await?, "day-refused").await?;
    for status in [400, 401, 403, 404, 429, 503, 529] {
        let (error, used) = cost_of(shop, status).await?;
        assert_eq!(used, "0", "{status}: {error}");
        assert!(shop.calls().await?[0].ends_with(" 0.000000 0.00000000"), "{status}");
    }
    let (error, used) = cost_of(shop, client::failed_connection()).await?;
    assert_eq!((error, used.as_str()), (AiError::Unreachable, "0"));
    Ok(())
}

#[laravel::test]
async fn a_timeout_and_a_broken_reply_keep_the_estimate(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-unclear").await?, "day-unclear").await?;
    let (error, used) = cost_of(shop, 408).await?;
    assert_eq!((error, used.as_str()), (AiError::Timeout, "0.002548"));
    // Each of these is sent three times.
    for status in [500, 502, 504, 524] {
        let (error, used) = cost_of(shop, status).await?;
        assert_eq!(used, "0.007644", "{status}: {error}");
    }
    let (error, used) = cost_of(shop, "{\"choices\": [").await?;
    assert_eq!((error, used.as_str()), (AiError::SchemaInvalid, "0.002548"));
    Ok(())
}

#[laravel::test]
async fn a_refusal_inside_a_reply_costs_what_its_status_costs(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-inside").await?, "day-inside").await?;
    for (code, cost) in [(400, "0"), (429, "0"), (503, "0"), (408, "0.002548"), (500, "0.002548")] {
        let reply = json!({ "error": { "code": code, "message": "No" } });
        let (error, used) = cost_of(shop, reply).await?;
        assert_eq!(used, cost, "{code}: {error}");
    }
    Ok(())
}

#[laravel::test]
async fn the_limit_is_the_reason_when_it_refuses_the_larger_request_after_a_cut_off_reply(
    app: Application,
) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-cut-off").await?, "day-cut-off").await?;
    // One request is estimated at 0.002548, and at 0.004596 with twice the room for the answer.
    shop.has_used("0.996", 0).await?;
    let mut cut_off = openai_reply();
    cut_off["choices"][0]["finish_reason"] = json!("length");
    cut_off["choices"][0]["message"]["content"] = json!("{");
    let http = client::fake()
        .with("api.openai.com/*", cut_off)
        .prevent_stray_requests();
    let request = question().schema("answer", json!({ "type": "object" }));
    let budget = RequestBudget::new(3, Duration::from_secs(20));
    let answer = Ai::for_workspace(shop.ws_id, None)
        .json_strict_bounded::<Value>(CHAT, &request, &budget)
        .await?;
    assert_eq!(answer.map(|outcome| outcome.value), Err(AiError::DailyLimit));
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn a_request_that_cannot_be_built_costs_nothing(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-unbuilt").await?, "day-unbuilt").await?;
    let (connection_id, key) = (shop.connection_id, encrypt_api_key("sk-test\n0123456789")?);
    with_admin_context(async move || {
        db::query!("UPDATE ai_connections SET api_key_encrypted = {key} WHERE id = {connection_id}")
            .update()
            .await
    })
    .await?;
    let http = client::fake()
        .with("api.openai.com/*", openai_reply())
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::Unsupported));
    http.assert_sent_count(0);
    assert_eq!(shop.used_today().await?, "0");
    Ok(())
}

#[laravel::test]
async fn a_token_count_below_zero_is_a_broken_reply(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-negative").await?, "day-negative").await?;
    for (tokens_in, tokens_out) in [(-9_000_000, 300), (1_200, -9_000_000)] {
        let mut reply = openai_reply();
        reply["usage"] = json!({ "prompt_tokens": tokens_in, "completion_tokens": tokens_out });
        let (error, used) = cost_of(shop, reply).await?;
        assert_eq!((error, used.as_str()), (AiError::SchemaInvalid, "0.002548"));
    }
    Ok(())
}

#[laravel::test]
async fn a_call_larger_than_the_whole_day_says_so(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-large").await?;
    let shop = Shop::open(&app, &owner, "day-large").await?;
    shop.has_used("0.001", 0).await?;
    let model_id = shop.model_id;
    let price = async |usd: &str| {
        let usd = usd.to_string();
        with_admin_context(async move || {
            db::query!("UPDATE ai_models SET output_price_per_mtok = {usd}::numeric WHERE id = {model_id}")
                .update()
                .await
        })
        .await
    };
    let http = client::fake().prevent_stray_requests();

    shop.limit("0.01").await?;
    price("20").await?;
    let refused = shop.ask().await?.unwrap_err();
    assert_eq!(refused, AiError::OverDailyLimit);
    assert_eq!(
        refused.to_string(),
        "This is more than the AI may cost in one day here. An admin can raise the limit or pick a cheaper model. You can type the numbers in the boxes"
    );

    shop.limit("100").await?;
    price("5000").await?;
    let refused = shop.ask().await?.unwrap_err();
    assert_eq!(refused, AiError::OverServerLimit);
    assert_eq!(
        refused.to_string(),
        "This is more than the AI may cost in one day on this server. An admin can pick a cheaper model. You can type the numbers in the boxes"
    );
    http.assert_nothing_sent();
    let settings = app.get("/w/day-large/ai").acting_as(&owner).await.json();
    assert_eq!(settings["used_today_usd"], "0.001");
    Ok(())
}

#[laravel::test]
async fn a_model_that_does_not_fit_the_day_is_skipped(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-chain").await?, "day-chain").await?;
    let free = shop.add_model("gpt-4.1-nano", "0").await?;
    shop.has_used("1.00", 0).await?;
    let http = client::fake()
        .with("api.openai.com/*", openai_reply())
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(1);
    assert_eq!(shop.answered_by().await?, ["gpt-4.1-nano"]);

    let mut reply = openai_reply();
    reply["choices"][0]["message"]["content"] = json!("{}");
    let http = client::fake().with("api.openai.com/*", reply).prevent_stray_requests();
    let request = question().schema("answer", json!({ "type": "object" }));
    let answer = Ai::for_workspace(shop.ws_id, None)
        .json_strict_bounded::<Value>(CHAT, &request, &RequestBudget::new(3, Duration::from_secs(20)))
        .await?;
    assert_eq!(answer.map(|outcome| outcome.value), Ok(json!({})));
    http.assert_sent_count(1);

    // No model of the chain fits.
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET output_price_per_mtok = 5000 WHERE id = {free}")
            .update()
            .await
    })
    .await?;
    let http = client::fake().prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::DailyLimit));
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn the_next_model_answers_when_the_second_request_does_not_fit(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-chain-again").await?, "day-chain-again").await?;
    shop.add_model("gpt-4.1-nano", "0").await?;
    let mut cut_off = openai_reply();
    cut_off["choices"][0]["finish_reason"] = json!("length");
    cut_off["choices"][0]["message"]["content"] = json!("");
    for (used, first) in [
        ("0.996", client::response().json(cut_off)),
        ("0.997", client::response().status(500)),
    ] {
        shop.has_used(used, 0).await?;
        let http = client::fake()
            .with("api.openai.com/*", client::sequence().push(first).push(openai_reply()))
            .prevent_stray_requests();
        assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
        http.assert_sent_count(2);
        assert_eq!(shop.answered_by().await?, ["gpt-4.1-nano"]);
    }
    Ok(())
}

async fn finish(shop: Shop, invocation_id: Uuid) -> laravel::Result<()> {
    usage::finalize(usage::Finalization {
        invocation_id,
        workspace_id: shop.ws_id,
        error: None,
        http_attempts: 1,
        billable_attempts: 1,
        tokens_in: Some(100),
        tokens_out: Some(10),
        latency_ms: 1,
    })
    .await?;
    Ok(())
}

async fn open_calls(shop: Shop, count: usize) -> laravel::Result<Vec<Uuid>> {
    let mut calls = Vec::new();
    for _ in 0..count {
        match shop.reserve().await? {
            usage::ReservationOutcome::Reserved { invocation_id, .. } => calls.push(invocation_id),
            outcome => panic!("{outcome:?}"),
        }
    }
    Ok(calls)
}

#[laravel::test]
async fn the_money_that_open_calls_hold_counts_as_used(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-held").await?, "day-held").await?;
    shop.limit("0.01").await?;
    let open = open_calls(shop, 3).await?;
    let http = client::fake().prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::DailyLimit));
    http.assert_nothing_sent();

    // The first request of a call fits, and the second one does not.
    finish(shop, open[0]).await?;
    let http = client::fake().with("api.openai.com/*", 500).prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::Provider(500)));
    http.assert_sent_count(1);

    finish(shop, open[1]).await?;
    finish(shop, open[2]).await?;
    let http = client::fake()
        .with("api.openai.com/*", openai_reply())
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test(app = two_call_server)]
async fn the_money_that_open_calls_of_others_hold_counts_as_used(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-held-server").await?;
    let first = Shop::open(&app, &owner, "day-held-one").await?;
    let second = Shop::open(&app, &owner, "day-held-two").await?;
    let open = open_calls(first, 2).await?;
    let http = client::fake().prevent_stray_requests();
    let refused = second.ask().await?.unwrap_err();
    assert_eq!(refused, AiError::ServerLimit);
    assert_eq!(
        refused.to_string(),
        "The AI on this server has used its money for today. You can type the numbers in the boxes. Try again later"
    );
    http.assert_nothing_sent();

    finish(first, open[0]).await?;
    let outcome = second.reserve().await?;
    assert!(is_taken(&outcome), "{outcome:?}");
    Ok(())
}

#[laravel::test]
async fn a_free_model_answers_when_the_budget_of_the_month_is_used_up(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("month-chain").await?, "month-chain").await?;
    let (ws_id, free) = (shop.ws_id, shop.add_model("gpt-4.1-nano", "0").await?);
    shop.limit_month("0.5", None).await?;
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_invocations (id, workspace_id, task, capability, status, cost_usd)
             VALUES (gen_random_uuid(), {ws_id}, 'earlier', 'text', 'ok', 0.5)"
        )
        .insert()
        .await
    })
    .await?;
    let mut reply = openai_reply();
    reply["choices"][0]["message"]["content"] = json!("{}");
    let request = question().schema("answer", json!({ "type": "object" }));
    let bounded = async || {
        let answer = Ai::for_workspace(shop.ws_id, None)
            .json_strict_bounded::<Value>(CHAT, &request, &RequestBudget::new(3, Duration::from_secs(20)))
            .await?;
        Ok::<_, laravel::Error>(answer.map(|outcome| outcome.value))
    };
    let http = client::fake().with("api.openai.com/*", reply).prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("{}".to_string()));
    assert_eq!(bounded().await?, Ok(json!({})));
    http.assert_sent_count(2);
    assert_eq!(shop.answered_by().await?, ["gpt-4.1-nano", "gpt-4.1-nano"]);

    // The cap on requests stops the free model too, and no second model is asked.
    let http = client::fake().prevent_stray_requests();
    shop.limit_month("0.5", Some(0)).await?;
    let before = shop.calls().await?.len();
    assert_eq!(shop.ask().await?, Err(AiError::RequestCap));
    assert_eq!(bounded().await?, Err(AiError::RequestCap));
    assert_eq!(shop.calls().await?.len(), before + 2);

    // No model of the chain fits.
    shop.limit_month("0.5", None).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET output_price_per_mtok = 1 WHERE id = {free}")
            .update()
            .await
    })
    .await?;
    assert_eq!(shop.ask().await?, Err(AiError::Budget));
    assert_eq!(bounded().await?, Err(AiError::Budget));
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn the_error_of_an_asked_model_stays_when_the_fallback_does_not_fit(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-asked").await?, "day-asked").await?;
    shop.add_model("gpt-4.1", "5000").await?;
    for (status, error) in [
        (503, AiError::Provider(503)),
        (429, AiError::RateLimited),
        (500, AiError::Provider(500)),
    ] {
        let http = client::fake().with("api.openai.com/*", status).prevent_stray_requests();
        assert_eq!(shop.ask().await?, Err(error));
        http.assert_sent_count(3);
    }
    Ok(())
}

#[laravel::test]
async fn a_model_that_does_not_support_the_request_counts_as_not_asked(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-unsupported").await?, "day-unsupported").await?;
    shop.add_model("gpt-4.1", "5000").await?;
    let http = client::fake().with("api.openai.com/*", 400).prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::OverServerLimit));
    http.assert_sent_count(1);

    // A model that was asked before it still gives the answer.
    let shop = Shop::open(&app, &make_user("day-unsupported-two").await?, "day-unsupported-two").await?;
    shop.add_model("gpt-4.1-nano", "0").await?;
    shop.add_model("gpt-4.1", "5000").await?;
    let http = client::fake()
        .with(
            "api.openai.com/*",
            client::sequence().push(503).push(503).push(503).push(400),
        )
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::Provider(503)));
    http.assert_sent_count(4);
    Ok(())
}

#[laravel::test]
async fn a_planner_call_asks_the_last_model_that_fits_again(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-last").await?, "day-last").await?;
    shop.add_model("gpt-4.1", "5000").await?;
    let mut reply = openai_reply();
    reply["choices"][0]["message"]["content"] = json!("{}");
    let request = question().schema("answer", json!({ "type": "object" }));
    for (second, answer) in [
        (client::response().json(reply), Ok(json!({}))),
        (client::response().status(503), Err(AiError::Provider(503))),
    ] {
        let calls = shop.calls().await?.len();
        let http = client::fake()
            .with("api.openai.com/*", client::sequence().push(503).push(second))
            .prevent_stray_requests();
        let budget = RequestBudget::new(3, Duration::from_secs(20));
        let result = Ai::for_workspace(shop.ws_id, None)
            .json_strict_bounded::<Value>(CHAT, &request, &budget)
            .await?;
        assert_eq!(result.map(|outcome| outcome.value), answer);
        http.assert_sent_count(2);
        let asked = shop.calls().await?.split_off(calls);
        assert!(
            asked.iter().take(2).all(|call| !call.starts_with("rejected")),
            "{asked:?}"
        );
    }
    assert_eq!(shop.answered_by().await?, ["gpt-4.1-mini"]);
    Ok(())
}

#[laravel::test]
async fn a_planner_call_asks_the_first_model_again_when_its_call_used_the_room_of_the_next(
    app: Application,
) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-used-room").await?, "day-used-room").await?;
    shop.add_model("gpt-4.1", "2.2").await?;
    shop.limit("0.01").await?;
    // Room for either model, and after a failed call only for the cheaper one.
    shop.has_used("0.0042", 0).await?;
    let mut reply = openai_reply();
    reply["choices"][0]["message"]["content"] = json!("{}");
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(reply))
        .prevent_stray_requests();
    let request = question().schema("answer", json!({ "type": "object" }));
    let budget = RequestBudget::new(3, Duration::from_secs(20));
    let answer = Ai::for_workspace(shop.ws_id, None)
        .json_strict_bounded::<Value>(CHAT, &request, &budget)
        .await?;
    assert_eq!(answer.map(|outcome| outcome.value), Ok(json!({})));
    http.assert_sent_count(2);
    assert_eq!(shop.answered_by().await?, ["gpt-4.1-mini"]);
    Ok(())
}

fn is_taken(outcome: &usage::ReservationOutcome) -> bool {
    matches!(outcome, usage::ReservationOutcome::Reserved { .. })
}

#[laravel::test]
async fn a_business_counts_for_the_server_with_at_most_two_days(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-share").await?;
    let mut shops = Vec::new();
    for name in ["one", "two", "three", "four"] {
        shops.push(Shop::open(&app, &owner, &format!("day-share-{name}")).await?);
    }
    // The server allows 5.00, and each of these two counts for 2.00.
    shops[0].used_at("900", 0).await?;
    shops[1].used_at("900", 0).await?;
    shops[2].used_at("0.99", 0).await?;
    let outcome = shops[3].reserve().await?;
    assert!(is_taken(&outcome), "{outcome:?}");
    shops[2].used_at("0.009", 0).await?;
    assert_eq!(
        shops[3].reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::ServerLimit)
    );
    Ok(())
}

#[laravel::test]
async fn calls_that_cost_more_than_their_estimate_leave_room_for_other_businesses(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("day-costly").await?;
    let costly = Shop::open(&app, &owner, "day-costly-one").await?;
    let other = Shop::open(&app, &owner, "day-costly-two").await?;
    let mut open_calls = Vec::new();
    for _ in 0..6 {
        match costly.reserve().await? {
            usage::ReservationOutcome::Reserved { invocation_id, .. } => open_calls.push(invocation_id),
            outcome => panic!("{outcome:?}"),
        }
    }
    for invocation_id in open_calls {
        usage::finalize(usage::Finalization {
            invocation_id,
            workspace_id: costly.ws_id,
            error: None,
            http_attempts: 1,
            billable_attempts: 1,
            tokens_in: Some(0),
            tokens_out: Some(1_500_000),
            latency_ms: 1,
        })
        .await?;
    }
    assert_eq!(costly.used_today().await?, "18");
    let outcome = other.reserve().await?;
    assert!(is_taken(&outcome), "{outcome:?}");
    Ok(())
}

#[laravel::test]
async fn a_business_uses_at_most_two_days_in_one_day_of_the_server(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-zone").await?, "day-zone").await?;
    let ws_id = shop.ws_id;
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET timezone = 'UTC' WHERE id = {ws_id}")
            .update()
            .await
    })
    .await?;
    shop.used_at("1.00", 0).await?;
    assert_eq!(
        shop.reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::DailyLimit)
    );

    // Its next day starts, so it can use the AI again.
    shop.midnight_is_now().await?;
    assert_eq!(shop.used_today().await?, "0");
    let outcome = shop.reserve().await?;
    assert!(is_taken(&outcome), "{outcome:?}");
    assert_eq!(shop.used_today().await?, "0.002548");

    // Its own day has room, but the day of the server would pass 2.00.
    shop.used_at("0.996", 0).await?;
    assert_eq!(shop.used_today().await?, "0.002548");
    assert_eq!(
        shop.reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::DailyLimit)
    );
    Ok(())
}

#[laravel::test]
async fn a_request_is_sent_again_only_while_the_day_of_the_server_has_room_for_the_business(
    app: Application,
) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-zone-again").await?, "day-zone-again").await?;
    shop.midnight_is_now().await?;
    shop.used_at("1.996", 0).await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::Provider(500)));
    http.assert_sent_count(1);
    assert_eq!(shop.calls().await?, ["error provider - 0.00254800"]);
    Ok(())
}

#[laravel::test(app = small_server)]
async fn a_limit_that_is_lowered_later_changes_nothing_for_the_server(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-lowered").await?;
    let first = Shop::open(&app, &owner, "day-lowered-one").await?;
    let second = Shop::open(&app, &owner, "day-lowered-two").await?;
    first.used_at("0.018", 0).await?;
    first.limit("0").await?;
    assert_eq!(
        second.reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::ServerLimit)
    );
    Ok(())
}

#[laravel::test(app = small_server)]
async fn two_days_of_a_business_in_one_day_of_the_server_both_count(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-two").await?;
    let manila = Shop::open(&app, &owner, "day-two-manila").await?;
    let other = Shop::open(&app, &owner, "day-two-other").await?;
    manila.limit("0.01").await?;
    // Midnight in Manila is at 16:00 UTC.
    manila.used_at("0.009", 15).await?;
    assert!(matches!(
        other.reserve().await?,
        usage::ReservationOutcome::Reserved { .. }
    ));
    manila.used_at("0.009", 17).await?;
    assert_eq!(
        other.reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::ServerLimit)
    );
    Ok(())
}

#[laravel::test(app = one_call_server)]
async fn a_request_is_sent_again_only_while_the_day_has_room(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-again").await?, "day-again").await?;
    let answers = |first: u16| client::sequence().push(first).push(first).push(openai_reply());
    let http = client::fake()
        .with("api.openai.com/*", answers(500))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::Provider(500)));
    http.assert_sent_count(1);
    assert_eq!(shop.calls().await?, ["error provider - 0.00254800"]);
    assert_eq!(shop.used_today().await?, "0.002548");

    // A refused request costs nothing, so the next one needs no more room.
    shop.has_used("0", 0).await?;
    let http = client::fake()
        .with("api.openai.com/*", answers(503))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(3);
    assert_eq!(shop.used_today().await?, "0.0012");
    Ok(())
}

#[laravel::test(app = two_call_server)]
async fn a_request_is_sent_again_only_while_the_server_has_room(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-again-server").await?;
    let shop = Shop::open(&app, &owner, "day-again-one").await?;
    let other = Shop::open(&app, &owner, "day-again-two").await?;
    other.used_at("0.002", 0).await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::Provider(500)));
    http.assert_sent_count(1);
    assert_eq!(shop.calls().await?, ["error provider - 0.00254800"]);
    Ok(())
}

#[laravel::test]
async fn a_call_that_is_dropped_while_it_waits_has_sent_one_request(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-wait").await?, "day-wait").await?;
    let http = client::fake()
        .with(
            "api.openai.com/*",
            client::response().status(429).header("retry-after", "20"),
        )
        .prevent_stray_requests();
    let answer = Ai::for_workspace(shop.ws_id, None)
        .until(Instant::now() + Duration::from_secs(2))
        .text(CHAT, &question())
        .await?;
    assert_eq!(answer.map(|outcome| outcome.value), Err(AiError::Timeout));
    http.assert_sent_count(1);
    assert_eq!(shop.calls().await?, ["error timeout 0.000000 0.00000000"]);
    let ws_id = shop.ws_id;
    let month = with_admin_context(async move || usage::this_month(ws_id).await).await?;
    assert_eq!(month.requests, 1);
    Ok(())
}

#[laravel::test]
async fn a_wait_that_ends_after_the_deadline_ends_the_tries(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-forever").await?, "day-forever").await?;
    for asked in [u64::MAX.to_string(), format!("{}0", u64::MAX)] {
        let http = client::fake()
            .with(
                "api.openai.com/*",
                client::response().status(429).header("retry-after", asked.as_str()),
            )
            .prevent_stray_requests();
        assert_eq!(shop.ask().await?, Err(AiError::RateLimited));
        http.assert_sent_count(1);
    }
    Ok(())
}

/// Moves each new call to the same time of the day before, as if midnight came right after its reservation.
async fn reserve_before_midnight() -> laravel::Result<()> {
    with_admin_context(async || {
        db::query!(
            "CREATE FUNCTION reserve_before_midnight() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 NEW.created_at := NEW.created_at - INTERVAL '24 hours';
                 RETURN NEW;
             END $$"
        )
        .statement()
        .await?;
        db::query!(
            "CREATE TRIGGER reserve_before_midnight BEFORE INSERT ON ai_invocations
             FOR EACH ROW WHEN (NEW.task <> 'earlier') EXECUTE FUNCTION reserve_before_midnight()"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_request_that_is_sent_again_after_midnight_counts_for_the_day_of_its_call(
    app: Application,
) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-late").await?, "day-late").await?;
    shop.limit("0.01").await?;
    reserve_before_midnight().await?;
    // The new day has 0.007 already. Two estimates still fit in the day before.
    shop.has_used("0.007", 0).await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(2);
    assert_eq!(shop.used_today().await?, "0.007");
    Ok(())
}

#[laravel::test(app = small_server)]
async fn a_request_that_is_sent_again_after_midnight_counts_for_that_day_of_the_server(
    app: Application,
) -> laravel::Result<()> {
    let owner = make_user("day-late-server").await?;
    let shop = Shop::open(&app, &owner, "day-late-one").await?;
    let other = Shop::open(&app, &owner, "day-late-two").await?;
    reserve_before_midnight().await?;
    // The server has 0.02 for a day: the day before has room for one estimate, and the new day for none.
    other.used_at("0.016", -1).await?;
    other.used_at("0.019", 0).await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Err(AiError::Provider(500)));
    http.assert_sent_count(1);

    with_admin_context(async || {
        db::query!("DELETE FROM ai_invocations WHERE cost_usd = 0.016 OR task <> 'earlier'")
            .delete()
            .await
    })
    .await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn one_business_uses_at_most_what_the_server_lets_it(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-most").await?;
    let costly = Shop::open(&app, &owner, "day-most-costly").await?;
    let other = Shop::open(&app, &owner, "day-most-other").await?;
    let saved = app
        .patch("/w/day-most-costly/ai")
        .acting_as(&owner)
        .json(json!({ "daily_budget_usd": "5" }))
        .await;
    saved.assert_status(200);
    let budget = &saved.json()["budget"];
    assert_eq!(budget["daily_budget_usd"], "5.00");
    assert_eq!(budget["daily_limit_usd"], "1");
    assert_eq!(budget["server_limits_day"], true);

    // One answer costs much more than its estimate.
    let model_id = costly.model_id;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET output_price_per_mtok = 900 WHERE id = {model_id}")
            .update()
            .await
    })
    .await?;
    let mut long_reply = openai_reply();
    long_reply["usage"]["completion_tokens"] = json!(9_000);
    let http = client::fake()
        .with("api.openai.com/*", long_reply)
        .prevent_stray_requests();
    assert_eq!(costly.ask().await?, Ok("Rent".to_string()));
    assert_eq!(costly.used_today().await?, "8.1006");
    assert_eq!(costly.ask().await?, Err(AiError::DailyLimit));
    http.assert_sent_count(1);
    assert_eq!(other.ask().await?, Ok("Rent".to_string()));

    costly.has_used("0.1", 0).await?;
    assert_eq!(costly.ask().await?, Err(AiError::DailyLimit));
    Ok(())
}

#[laravel::test(app = half_dollar_server)]
async fn the_lower_of_the_two_limits_holds(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-lower").await?;
    let shop = Shop::open(&app, &owner, "day-lower").await?;
    let save = async |amount: &str| {
        let saved = app
            .patch("/w/day-lower/ai")
            .acting_as(&owner)
            .json(json!({ "daily_budget_usd": amount, "monthly_budget_usd": "5" }))
            .await;
        saved.assert_status(200);
        saved.json()["budget"].clone()
    };
    let limits = |own: &str, holds: &str, server: bool| {
        json!({
            "daily_budget_usd": own, "daily_limit_usd": holds, "server_limits_day": server,
            "monthly_budget_usd": "5.00", "monthly_request_cap": null,
        })
    };
    assert_eq!(save("0.40").await, limits("0.40", "0.40", false));
    assert_eq!(save("1.00").await, limits("1.00", "0.50", true));

    shop.has_used("0.497", 0).await?;
    assert!(matches!(
        shop.reserve().await?,
        usage::ReservationOutcome::Reserved { .. }
    ));
    shop.has_used("0.498", 0).await?;
    assert_eq!(
        shop.reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::DailyLimit)
    );
    Ok(())
}

#[laravel::test(app = small_server)]
async fn all_businesses_share_the_limit_of_the_server(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-server").await?;
    let first = Shop::open(&app, &owner, "day-server-one").await?;
    let second = Shop::open(&app, &owner, "day-server-two").await?;
    let cost_now = async |shop: Shop, usd: &str| {
        shop.has_used(usd, 0).await?;
        let ws_id = shop.ws_id;
        // The day of the server starts at another hour than the day in Manila.
        db::query!("UPDATE ai_invocations SET created_at = now() WHERE workspace_id = {ws_id}")
            .update()
            .await
    };
    cost_now(first, "0.012").await?;
    cost_now(second, "0.005").await?;
    assert!(matches!(
        second.reserve().await?,
        usage::ReservationOutcome::Reserved { .. }
    ));

    cost_now(second, "0.007").await?;
    let http = client::fake().prevent_stray_requests();
    for shop in [first, second] {
        assert_eq!(shop.ask().await?, Err(AiError::ServerLimit));
        assert_eq!(shop.calls().await?, ["rejected server_limit - 0.00000000"]);
    }
    http.assert_nothing_sent();
    Ok(())
}

#[laravel::test]
async fn ten_calls_at_once_do_not_pass_the_limit(_app: Application) -> laravel::Result<()> {
    assert_eq!(
        ten_calls_at_once(1, "0.01", "5").await?,
        (3, vec![AiError::DailyLimit; 7])
    );
    Ok(())
}

#[laravel::test]
async fn ten_calls_of_five_businesses_at_once_do_not_pass_the_limit_of_the_server(
    _app: Application,
) -> laravel::Result<()> {
    assert_eq!(
        ten_calls_at_once(5, "1.00", "0.01").await?,
        (3, vec![AiError::ServerLimit; 7])
    );
    Ok(())
}

#[laravel::test]
async fn a_new_day_starts_at_midnight_where_the_business_is(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-midnight").await?, "day-midnight").await?;
    shop.limit("0.01").await?;
    shop.has_used("0.01", -1).await?;
    assert_eq!(shop.used_today().await?, "0");
    assert!(matches!(
        shop.reserve().await?,
        usage::ReservationOutcome::Reserved { .. }
    ));

    shop.has_used("0.01", 0).await?;
    assert_eq!(shop.used_today().await?, "0.01");
    assert_eq!(
        shop.reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::DailyLimit)
    );
    Ok(())
}

#[laravel::test]
async fn the_day_starts_at_midnight_utc_when_the_time_zone_is_unknown(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-unknown").await?;
    let shop = Shop::open(&app, &owner, "day-unknown").await?;
    let ws_id = shop.ws_id;
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET timezone = 'Etc/Unknown' WHERE id = {ws_id}")
            .update()
            .await
    })
    .await?;
    shop.used_at("0.5", -1).await?;
    shop.used_at("0.25", 0).await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(2);
    let settings = app.get("/w/day-unknown/ai").acting_as(&owner).await;
    settings.assert_status(200);
    assert_eq!(settings.json()["used_today_usd"], "0.253748");
    Ok(())
}

#[laravel::test(app = small_server)]
async fn a_call_that_costs_nothing_passes_every_money_limit(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-free").await?, "day-free").await?;
    let (ws_id, model_id) = (shop.ws_id, shop.model_id);
    shop.limit("0.01").await?;
    shop.has_used("2.01", 0).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_invocations SET created_at = now() WHERE workspace_id = {ws_id}")
            .update()
            .await?;
        db::query!("UPDATE workspaces SET ai_monthly_budget_usd = 1 WHERE id = {ws_id}")
            .update()
            .await
    })
    .await?;
    assert_eq!(
        shop.reserve().await?,
        usage::ReservationOutcome::Rejected(AiError::Budget)
    );
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 0, output_price_per_mtok = 0 WHERE id = {model_id}")
            .update()
            .await
    })
    .await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_call_to_a_free_model_does_not_wait_for_the_token_of_the_server(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-free-token").await?, "day-free-token").await?;
    let model_id = shop.model_id;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 0, output_price_per_mtok = 0 WHERE id = {model_id}")
            .update()
            .await
    })
    .await?;
    let http = client::fake()
        .with("api.openai.com/*", client::sequence().push(500).push(openai_reply()))
        .prevent_stray_requests();

    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let holder = laravel::task::spawn(async move {
        let conn = db::default_connection()?.outside_transaction();
        conn.transaction(async move |tx| {
            db::query!(
                tx,
                "SELECT pg_advisory_xact_lock(hashtextextended('ai-usage-server', 0))"
            )
            .statement()
            .await?;
            let _ = locked_tx.send(());
            let _ = release_rx.await;
            Ok(())
        })
        .await
    });
    locked_rx.await.expect("the token is held");

    // The request is also sent again, which counts for the day once more.
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    let outcome = shop.reserve().await?;
    assert!(is_taken(&outcome), "{outcome:?}");

    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 1, output_price_per_mtok = 1 WHERE id = {model_id}")
            .update()
            .await
    })
    .await?;
    assert_eq!(shop.reserve().await?, usage::ReservationOutcome::Busy);
    let _ = release_tx.send(());
    holder.await.expect("the holder of the token")?;
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_model_without_a_price_is_not_called(app: Application) -> laravel::Result<()> {
    let shop = Shop::open(&app, &make_user("day-price").await?, "day-price").await?;
    let price = async |usd: Option<&str>| {
        let (model_id, usd) = (shop.model_id, usd.map(str::to_string));
        with_admin_context(async move || {
            db::query!(
                "UPDATE ai_models SET input_price_per_mtok = {usd}::numeric, output_price_per_mtok = {usd}::numeric
                 WHERE id = {model_id}"
            )
            .update()
            .await
        })
        .await
    };
    let http = client::fake()
        .with("api.openai.com/*", openai_reply())
        .prevent_stray_requests();

    price(None).await?;
    assert_eq!(shop.ask().await?, Err(AiError::NoPrice));
    assert_eq!(shop.reserve().await?, usage::ReservationOutcome::Unpriced);
    http.assert_nothing_sent();
    assert!(shop.calls().await?.is_empty());

    price(Some("0")).await?;
    shop.limit("0").await?;
    assert_eq!(shop.ask().await?, Ok("Rent".to_string()));
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn the_limit_is_seen_and_changed_in_the_settings(app: Application) -> laravel::Result<()> {
    let owner = make_user("day-settings").await?;
    let shop = Shop::open(&app, &owner, "day-settings").await?;
    shop.has_used("0.009548", 0).await?;
    let settings = async || app.get("/w/day-settings/ai").acting_as(&owner).await.json();
    let change = async |person: &User, amount: Value| {
        app.patch("/w/day-settings/ai")
            .acting_as(person)
            .json(json!({ "daily_budget_usd": amount }))
            .await
    };
    let before = settings().await;
    assert_eq!(before["budget"]["daily_budget_usd"], "1.00");
    assert_eq!(before["used_today_usd"], "0.009548");

    let saved = change(&owner, json!("2.50")).await;
    saved.assert_status(200);
    assert_eq!(saved.json()["budget"]["daily_budget_usd"], "2.50");

    let bookkeeper = make_user("day-bookkeeper").await?;
    let (id, ws_id, user_id, role) = (
        str::uuid(),
        shop.ws_id,
        bookkeeper.id as i64,
        WorkspaceRole::Bookkeeper.as_str(),
    );
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role) VALUES ({id}, {ws_id}, {user_id}, {role})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    change(&bookkeeper, json!("9.00")).await.assert_status(403);
    for wrong in [
        json!(null),
        json!(""),
        json!("-1"),
        json!("much"),
        json!("9999999999.995"),
        json!("10000000000"),
    ] {
        change(&owner, wrong).await.assert_status(422);
    }
    assert_eq!(settings().await["budget"]["daily_budget_usd"], "2.50");
    Ok(())
}
