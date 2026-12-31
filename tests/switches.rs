//! What the switches of the server close.

use app::models::User;
use laravel::http::client;
use laravel::testing::prelude::*;

fn without_chat() -> Application {
    app::testing::configure()
        .with_envs([("BOOKS_ASSISTANT_CHAT", "false")])
        .create()
}

async fn open_shop(app: &Application) -> laravel::Result<User> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Carinderia", "slug": "carinderia" }))
        .await
        .assert_status(201);
    Ok(owner)
}

#[laravel::test(app = without_chat)]
async fn a_closed_chat_sends_nothing(app: Application) -> laravel::Result<()> {
    let owner = open_shop(&app).await?;
    let http = client::fake().prevent_stray_requests();
    let (thread, turn) = (laravel::str::uuid(), laravel::str::uuid());
    for message in [
        json!({ "question": "Explain this." }),
        json!({
            "version": 2, "thread": thread, "turn": turn,
            "message": { "kind": "question", "question": "How much did we spend?" },
        }),
    ] {
        let refused = app
            .post("/w/carinderia/assistant/messages")
            .acting_as(&owner)
            .json(message)
            .await;
        refused.assert_status(404);
        assert_eq!(refused.json()["message"], "The chat is not open on this server.");
    }
    http.assert_nothing_sent();
    app.assert_database_count("ai_invocations", 0).await;
    app.assert_database_count("assistant_threads", 0).await;
    app.get("/w/carinderia")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
        .assert_inertia()
        .equals("chat_open", false);
    Ok(())
}

#[laravel::test(app = without_chat)]
async fn a_closed_chat_closes_only_its_own_addresses(app: Application) -> laravel::Result<()> {
    let owner = open_shop(&app).await?;
    for path in ["threads", "runs", "memories", "operations"] {
        let refused = app
            .get(format!("/w/carinderia/assistant/{path}"))
            .acting_as(&owner)
            .header("Accept", "application/json")
            .await;
        refused.assert_status(404);
        assert_eq!(refused.json()["message"], "The chat is not open on this server.");
    }
    for path in ["threads", "runs", "tokens", "draft-journal-preview"] {
        let refused = app
            .post(format!("/w/carinderia/assistant/{path}"))
            .acting_as(&owner)
            .json(json!({}))
            .await;
        refused.assert_status(404);
        assert_eq!(refused.json()["message"], "The chat is not open on this server.");
    }

    let to_review = app
        .get("/w/carinderia/assistant/exceptions")
        .acting_as(&owner)
        .header("Accept", "application/json")
        .await;
    to_review.assert_status(200);
    assert_eq!(to_review.json()["total_count"], 0);
    app.assert_database_count("assistant_threads", 0).await;
    Ok(())
}

#[test]
fn the_server_does_not_start_with_an_ai_limit_below_zero() {
    for name in ["BOOKS_AI_SERVER_DAILY_LIMIT_USD", "BOOKS_AI_BUSINESS_DAILY_MAX_USD"] {
        let start = |amount: &str| {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_books"))
                .arg("list")
                .env(name, amount)
                .output()
                .unwrap();
            let text = [output.stdout, output.stderr].concat();
            (output.status.success(), String::from_utf8_lossy(&text).into_owned())
        };
        let (started, text) = start("-1");
        assert!(!started);
        let sentence = format!("`{name}` is set to `-1`, which is invalid: it must be an amount in USD, 0 or more");
        assert!(text.contains(&sentence), "{text}");
        let (started, text) = start("0");
        assert!(started, "{text}");
    }
}

#[laravel::test]
async fn the_chat_is_open_in_tests_without_a_setting(app: Application) -> laravel::Result<()> {
    let owner = open_shop(&app).await?;
    let answered = app
        .post("/w/carinderia/assistant/messages")
        .acting_as(&owner)
        .json(json!({ "question": "Explain this." }))
        .await;
    answered.assert_status(200);
    assert_eq!(answered.json(), json!({ "error": "unconfigured" }));
    app.get("/w/carinderia")
        .acting_as(&owner)
        .header("X-Inertia", "true")
        .header("X-Requested-With", "XMLHttpRequest")
        .await
        .assert_inertia()
        .equals("chat_open", true);
    Ok(())
}
