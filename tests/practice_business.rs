//! A business that is only for practice sends nothing out.

use app::mail::WorkspaceInvitationMailable;
use app::models::User;
use laravel::db;
use laravel::mail;
use laravel::testing::prelude::*;
use practice::assert_nothing_goes_out;
use serde_json::{Value, json};

#[path = "support/practice.rs"]
mod practice;

async fn make(app: &Application, owner: &User, slug: &str, is_practice: Option<bool>) -> Value {
    let mut body = json!({ "name": slug, "slug": slug });
    if let Some(is_practice) = is_practice {
        body["is_practice"] = json!(is_practice);
    }
    let made = app.post("/workspaces").acting_as(owner).json(body).await;
    made.assert_status(201);
    made.json()["workspace"].clone()
}

#[laravel::test]
async fn no_key_and_no_address_for_other_programs(app: Application) -> laravel::Result<()> {
    let jen = User::factory().create().await?;
    make(&app, &jen, "practice", Some(true)).await;
    make(&app, &jen, "real", None).await;
    for (path, body) in [
        ("api-tokens", json!({ "name": "forms", "scopes": ["tax:read"] })),
        (
            "webhooks",
            json!({ "url": "https://hooks.example.com/books", "events": ["journal.posted"] }),
        ),
    ] {
        let refused = app
            .post(format!("/w/practice/{path}"))
            .acting_as(&jen)
            .json(body.clone())
            .await;
        refused.assert_status(422);
        assert_eq!(
            refused.json()["message"],
            "This business is only for practice. Nothing goes out."
        );
        app.post(format!("/w/real/{path}"))
            .acting_as(&jen)
            .json(body)
            .await
            .assert_status(201);
    }
    assert_nothing_goes_out("practice").await
}

#[laravel::test]
async fn no_ai_connection_in_a_practice_business(app: Application) -> laravel::Result<()> {
    let jen = User::factory().create().await?;
    make(&app, &jen, "practice", Some(true)).await;
    make(&app, &jen, "real", None).await;
    let add = |slug: &str| {
        app.post(format!("/w/{slug}/ai/connections"))
            .acting_as(&jen)
            .json(json!({ "kind": "openai", "label": "OpenAI", "api_key": "a-made-up-key" }))
    };
    let change = |slug: &str, id: &str| {
        app.patch(format!("/w/{slug}/ai/connections/{id}"))
            .acting_as(&jen)
            .json(json!({ "api_key": "another-made-up-key" }))
    };
    let added = add("real").await;
    added.assert_status(201);
    let added = added.json();
    let id = added["connection_id"].as_str().expect("an ID");
    change("real", id).await.assert_status(200);

    for refused in [add("practice").await, change("practice", id).await] {
        refused.assert_status(422);
        assert_eq!(
            refused.json()["message"],
            "This business is only for practice. Nothing goes out, so no AI connection can be added."
        );
    }
    assert_nothing_goes_out("practice").await
}

#[laravel::test]
async fn nobody_is_invited_to_a_practice_business(app: Application) -> laravel::Result<()> {
    let mail = mail::fake();
    let jen = User::factory().create().await?;
    make(&app, &jen, "practice", Some(true)).await;
    make(&app, &jen, "real", None).await;
    let invite = |slug: &str| {
        app.post(format!("/w/{slug}/invitations"))
            .acting_as(&jen)
            .json(json!({ "email": "ana@example.com", "role": "bookkeeper" }))
    };
    let refused = invite("practice").await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["message"],
        "This business is only for practice. Nothing goes out, so nobody can be invited."
    );
    mail.assert_sent_times::<WorkspaceInvitationMailable>(0);

    invite("real").await.assert_status(201);
    mail.assert_sent_times::<WorkspaceInvitationMailable>(1);
    assert_nothing_goes_out("practice").await
}

#[laravel::test]
async fn practice_stays_practice(app: Application) -> laravel::Result<()> {
    let jen = User::factory().create().await?;
    assert_eq!(make(&app, &jen, "practice", Some(true)).await["is_practice"], true);
    assert_eq!(make(&app, &jen, "real", None).await["is_practice"], false);

    for (slug, is_practice) in [("practice", true), ("real", false)] {
        let saved = app
            .patch(format!("/w/{slug}/settings"))
            .acting_as(&jen)
            .json(json!({ "name": "Another name", "is_practice": !is_practice }))
            .await;
        saved.assert_status(200);
        assert_eq!(saved.json()["workspace"]["name"], "Another name");
        assert_eq!(saved.json()["workspace"]["is_practice"], is_practice);

        let page = app
            .get(format!("/w/{slug}/today"))
            .acting_as(&jen)
            .header("X-Inertia", "true")
            .await
            .json();
        assert_eq!(page["props"]["workspace"]["is_practice"], is_practice);
        let listed = page["props"]["workspaces"].as_array().expect("workspaces");
        let listed = listed.iter().find(|listed| listed["slug"] == slug);
        assert_eq!(listed.expect("the business")["is_practice"], is_practice);
    }
    let real: Option<bool> = db::query!("SELECT is_practice FROM workspaces WHERE slug = 'real'")
        .scalar()
        .await?;
    assert_eq!(real, Some(false));
    assert_nothing_goes_out("practice").await
}
