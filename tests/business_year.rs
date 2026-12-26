use app::models::User;
use app::seeders::seed_demo_workspaces;
use app::tenancy::with_admin_context;
use laravel::db;
use laravel::foundation::Application;
use laravel::testing::MakesHttpRequests;
use laravel::time::Timestamp;
use serde_json::{Value, json};

const WORKSPACE: &str = "/w/manila-trading";

/// The owner of a business in Manila whose year starts in July.
async fn owner_with_a_july_year(app: &Application) -> laravel::Result<User> {
    seed_demo_workspaces().await?;
    let owner: User = with_admin_context(async move || {
        db::query!("SELECT * FROM users WHERE email = 'demo@books.local'")
            .select_one_as()
            .await
    })
    .await?
    .expect("demo owner");
    app.patch(format!("{WORKSPACE}/settings"))
        .acting_as(&owner)
        .json(json!({ "fiscal_year_start_month": 7 }))
        .await
        .assert_status(200);
    Ok(owner)
}

async fn page(app: &Application, owner: &User, path: &str) -> Value {
    let response = app.get(format!("{WORKSPACE}{path}")).acting_as(owner).await;
    response.assert_status(200);
    response.json()
}

async fn utilities_path(app: &Application, owner: &User) -> String {
    let accounts = page(app, owner, "/accounts").await;
    let accounts = accounts["accounts"].as_array().expect("accounts");
    let utilities = accounts.iter().find(|a| a["account_number"] == "60400").expect("60400");
    format!("/accounts/category/{}", utilities["id"].as_str().expect("id"))
}

#[laravel::test]
async fn pages_open_on_the_business_year_that_holds_today_in_the_time_zone_of_the_business(
    app: Application,
) -> laravel::Result<()> {
    let owner = owner_with_a_july_year(&app).await?;
    let category = utilities_path(&app, &owner).await;
    // The last minute of June and the first of July in Manila, on the same day in UTC.
    for (now, from, to, year) in [
        ("2026-06-30T15:59:00Z", "2025-07-01", "2026-06-30", 2025),
        ("2026-06-30T16:00:00Z", "2026-07-01", "2026-07-31", 2026),
    ] {
        app.travel_to(now.parse::<Timestamp>()?);
        let range = page(&app, &owner, &category).await["date_range"].clone();
        assert_eq!(range, json!({ "from": from, "to": to }), "{now}");
        assert_eq!(page(&app, &owner, "/reconciliations").await["year"], year, "{now}");
    }
    Ok(())
}

#[laravel::test]
async fn a_chart_of_quarters_counts_them_from_the_start_month(app: Application) -> laravel::Result<()> {
    let owner = owner_with_a_july_year(&app).await?;
    let category = utilities_path(&app, &owner).await;
    let summary = page(&app, &owner, &format!("{category}?from=2024-08-15&to=2026-12-31")).await["summary"].clone();
    assert_eq!(summary["granularity"], "quarter");
    let buckets = summary["buckets"].as_array().expect("buckets");
    assert_eq!(buckets.len(), 10);
    let bucket = |i: usize| (&buckets[i]["label"], &buckets[i]["start"], &buckets[i]["end"]);
    assert_eq!(
        bucket(0),
        (&json!("Jul to Sep 2024"), &json!("2024-07-01"), &json!("2024-09-30"))
    );
    assert_eq!(
        bucket(9),
        (&json!("Oct to Dec 2026"), &json!("2026-10-01"), &json!("2026-12-31"))
    );
    Ok(())
}

#[laravel::test]
async fn every_page_gets_the_start_month(app: Application) -> laravel::Result<()> {
    let owner = owner_with_a_july_year(&app).await?;
    for path in ["", "/settings", "/transactions", "/financials"] {
        let response = app
            .get(format!("{WORKSPACE}{path}"))
            .acting_as(&owner)
            .header("X-Inertia", "true")
            .await;
        response.assert_status(200);
        let props = response.json()["props"].clone();
        assert_eq!(props["workspace"]["fiscal_year_start_month"], 7, "{path}");
        let workspaces = props["workspaces"].as_array().expect("workspaces");
        let same = workspaces
            .iter()
            .find(|w| w["slug"] == "manila-trading")
            .expect("in the list");
        assert_eq!(same["fiscal_year_start_month"], 7, "{path}");
    }
    Ok(())
}

#[laravel::test]
async fn the_assistant_names_a_period_by_its_months(app: Application) -> laravel::Result<()> {
    let owner = owner_with_a_july_year(&app).await?;
    let quarter = json!({"mode": "quarter", "year": 2026, "quarter": 3});
    let year = json!({"mode": "ranges", "ranges": [{"from": "2026-07-01", "to": "2027-06-30"}]});
    for (period, from, to, label) in [
        (quarter, "2027-01-01", "2027-03-31", "Jan to Mar 2027"),
        (year, "2026-07-01", "2027-06-30", "Jul 2026 to Jun 2027"),
    ] {
        let response = app
            .post(format!("{WORKSPACE}/assistant/tokens/resolve"))
            .acting_as(&owner)
            .json(json!({
                "binding": {"operation": "reports.profit_and_loss", "field": "period"},
                "token": {"kind": "period", "value": period},
            }))
            .await;
        response.assert_status(200);
        let result = response.json()["result"].clone();
        assert_eq!(result["label"], label);
        assert_eq!(result["data"]["ranges"], json!([{"from": from, "to": to}]));
    }
    Ok(())
}

#[laravel::test]
async fn the_books_close_through_today_at_the_latest_in_the_time_zone_of_the_business(
    app: Application,
) -> laravel::Result<()> {
    let owner = owner_with_a_july_year(&app).await?;
    // It is already 1 January in Manila.
    app.travel_to("2026-12-31T16:00:00Z".parse::<Timestamp>()?);
    let close = async |day: &str| {
        app.post(format!("{WORKSPACE}/periods/close"))
            .acting_as(&owner)
            .json(json!({ "closed_through": day }))
            .await
    };
    for day in ["2062-12-31", "2027-01-02"] {
        let refused = close(day).await;
        refused.assert_status(422);
        assert_eq!(
            refused.json()["message"],
            "The books can be closed through today (2027-01-01) at the latest"
        );
    }
    let closed = close("2027-01-01").await;
    closed.assert_status(200);
    assert_eq!(closed.json()["books_closed_through"], "2027-01-01");
    Ok(())
}
