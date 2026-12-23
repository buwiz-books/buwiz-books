use laravel::db;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn owner(app: &Application) -> TestResponse {
    let session = app
        .post("/auth/register")
        .json(json!({
            "name": "Country Owner",
            "email": "country@books.test",
            "password": "password123",
            "password_confirmation": "password123"
        }))
        .await;
    session.assert_status(201);
    db::query!("UPDATE users SET email_verified_at = now() WHERE email = 'country@books.test'")
        .update()
        .await
        .expect("confirm the email");
    session
}

async fn create(app: &Application, session: &TestResponse, body: Value) -> (u16, Value) {
    let response = app.post("/workspaces").with_cookies_from(session).json(body).await;
    (response.status().as_u16(), response.json())
}

async fn labelled_accounts(slug: &str) -> laravel::Result<i64> {
    let slug = slug.to_string();
    let count: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
         WHERE w.slug = {slug} AND (a.vat_classification IS NOT NULL OR a.default_atc_code IS NOT NULL)"
    )
    .scalar()
    .await?;
    Ok(count.unwrap_or(0))
}

#[laravel::test]
async fn the_country_chooses_the_accounts_of_a_new_workspace(app: Application) -> laravel::Result<()> {
    let session = owner(&app).await;

    let (status, body) = create(
        &app,
        &session,
        json!({ "name": "US Co", "slug": "us-co", "country_code": "us", "functional_currency": "USD" }),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(body["workspace"]["country_code"], "US");
    assert_eq!(body["workspace"]["timezone"], "UTC");
    assert_eq!(labelled_accounts("us-co").await?, 0);
    let philippine_names: Option<i64> = db::query!(
        "SELECT COUNT(*) FROM accounts a JOIN workspaces w ON w.id = a.workspace_id
         WHERE w.slug = 'us-co' AND a.name ~* 'vat|expanded|2307|percentage tax'"
    )
    .scalar()
    .await?;
    assert_eq!(philippine_names, Some(0));

    // The country decides, not the currency.
    let (status, _) = create(
        &app,
        &session,
        json!({ "name": "Peso Co", "slug": "peso-co", "country_code": "US", "functional_currency": "PHP" }),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(labelled_accounts("peso-co").await?, 0);

    // A client that does not send a country keeps its old result.
    let (status, body) = create(
        &app,
        &session,
        json!({ "name": "PH Co", "slug": "ph-co", "functional_currency": "PHP" }),
    )
    .await;
    assert_eq!(status, 201);
    assert_eq!(body["workspace"]["country_code"], "PH");
    assert!(labelled_accounts("ph-co").await? > 0);

    for body in [
        json!({ "name": "Bad", "slug": "bad", "country_code": "XX", "functional_currency": "USD" }),
        json!({ "name": "Bad", "slug": "bad", "country_code": "US" }),
        json!({ "name": "Bad", "slug": "bad", "country_code": "US", "functional_currency": "USD", "coa_preset": "philippines_smb" }),
    ] {
        assert_eq!(create(&app, &session, body).await.0, 422);
    }
    Ok(())
}

#[laravel::test]
async fn bir_screens_are_only_for_the_philippines(app: Application) -> laravel::Result<()> {
    let session = owner(&app).await;
    create(
        &app,
        &session,
        json!({ "name": "Move Co", "slug": "move-co", "country_code": "PH", "functional_currency": "PHP" }),
    )
    .await;
    let get = async |path: &str| {
        let response = app
            .get(format!("/w/move-co{path}"))
            .header("accept", "application/json")
            .with_cookies_from(&session)
            .await;
        (response.status().as_u16(), response.json())
    };
    let presets = |body: &Value| body["presets"].as_array().expect("presets").len();

    assert_eq!(get("/reports/tax-summary").await.0, 200);
    assert_eq!(presets(&get("/accounts/presets").await.1), 4);
    let labels = labelled_accounts("move-co").await?;

    let saved = app
        .patch("/w/move-co/settings")
        .with_cookies_from(&session)
        .json(json!({ "country_code": "CA" }))
        .await;
    saved.assert_ok();
    assert_eq!(saved.json()["workspace"]["country_code"], "CA");

    assert_eq!(get("/reports/tax-summary").await.0, 404);
    let (_, catalog) = get("/accounts/presets").await;
    assert_eq!(presets(&catalog), 1);
    assert_eq!(catalog["recommended_preset_id"], "general_small_business");
    let refused = app
        .post("/w/move-co/accounts/presets/preview")
        .with_cookies_from(&session)
        .json(json!({ "preset_id": "philippines_smb" }))
        .await;
    refused.assert_status(422);

    // The labels stay, so a wrong choice can be undone.
    assert_eq!(labelled_accounts("move-co").await?, labels);
    app.patch("/w/move-co/settings")
        .with_cookies_from(&session)
        .json(json!({ "country_code": "PH" }))
        .await
        .assert_ok();
    assert_eq!(get("/reports/tax-summary").await.0, 200);
    Ok(())
}
