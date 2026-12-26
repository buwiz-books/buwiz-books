use app::models::User;
use laravel::testing::prelude::*;

async fn create_shop(app: &Application) -> laravel::Result<User> {
    let owner = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Shop", "slug": "shop" }))
        .await
        .assert_status(201);
    Ok(owner)
}

/// Each of these routes names a time limit of its own. The others get the 30 seconds of the framework. The list of routes
/// has only the names of the middleware, so the length of the limit isn't checked here.
#[laravel::test]
async fn work_on_many_rows_or_pages_has_its_own_time_limit(app: Application) {
    for (method, path) in [
        ("POST", "/ingestion/uploads"),
        ("POST", "/ingestion/bank-import-commits"),
        ("POST", "/reconciliations/smart-upload"),
        ("PATCH", "/transactions/batch"),
        ("DELETE", "/transactions/batch"),
        ("POST", "/transactions/import/bank/commit"),
        ("POST", "/transactions/import/journals/validate"),
        ("POST", "/transactions/import/journals/commit"),
    ] {
        let uri = format!("/w/{{slug}}{path}");
        let route = app
            .routes()
            .iter()
            .find(|route| route.uri == uri && route.methods.iter().any(|allowed| allowed == method))
            .unwrap_or_else(|| panic!("no route {method} {uri}"));
        assert!(
            route.middleware.iter().any(|name| name.ends_with("::Timeout")),
            "{method} {uri} has only {:?}",
            route.middleware
        );
    }
}

/// Each statement takes two requests: one reads it and one saves it.
#[laravel::test]
async fn a_person_can_upload_ten_statements_a_minute(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let owner = create_shop(&app).await?;
    let upload = || {
        app.post("/w/shop/reconciliations/smart-upload")
            .acting_as(&owner)
            .json(json!({}))
    };
    for _ in 1..=20 {
        upload().await.assert_status(422);
    }
    upload().await.assert_status(429);

    app.travel(3.seconds());
    upload().await.assert_status(422);
    Ok(())
}

#[laravel::test]
async fn a_person_can_create_twenty_businesses_an_hour(app: Application) -> laravel::Result<()> {
    app.freeze_time();
    let owner = User::factory().create().await?;
    let create = |n: i32| {
        app.post("/workspaces")
            .acting_as(&owner)
            .json(json!({ "name": "Shop", "slug": format!("shop-{n}") }))
    };
    for n in 1..=20 {
        create(n).await.assert_status(201);
    }
    create(21).await.assert_status(429);
    app.assert_database_count("workspaces", 20).await;

    let other = User::factory().create().await?;
    app.post("/workspaces")
        .acting_as(&other)
        .json(json!({ "name": "Shop", "slug": "other-shop" }))
        .await
        .assert_status(201);
    Ok(())
}

#[laravel::test]
async fn the_address_of_a_business_has_at_most_48_characters(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let create = |body| app.post("/workspaces").acting_as(&owner).json(body);

    create(json!({ "name": "Shop", "slug": "a".repeat(49) }))
        .await
        .assert_status(422);
    app.assert_database_count("workspaces", 0).await;
    create(json!({ "name": "Shop", "slug": "a".repeat(48) }))
        .await
        .assert_status(201);

    let named = create(json!({ "name": "b".repeat(100) })).await;
    named.assert_status(201);
    assert_eq!(named.json()["workspace"]["slug"], "b".repeat(48));
    Ok(())
}
