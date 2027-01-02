//! Every address under a business that changes something refuses a viewer and a stranger. The list comes from the
//! routes of the app, so a new address is tried by itself.

use app::models::User;
use laravel::db;
use laravel::foundation::Application;
use laravel::http::Method;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use serde_json::{Value, json};

/// What a viewer may send, because it only reads.
const OPEN_TO_A_VIEWER: [&str; 2] = [
    "POST /w/{slug}/transactions/financial-package",
    "POST /w/{slug}/transactions/match/preview",
];

/// Every field that an address asks for before it looks at the role. Each address takes the ones it knows.
fn body(version_id: &Value) -> Value {
    let id = str::uuid();
    json!({
        "role": "accountant",
        "email": "new@example.com",
        "version_id": version_id,
        "lifecycle_version": 1,
        "target_status": "pending_approval",
        "reason": "A test",
        "idempotency_key": "write-routes",
        "bank_account_id": id,
        "default_category_id": id,
        "rows": [],
        "entries": [{ "entry_date": "2026-11-10", "transaction_type": "journal", "description": "A test", "lines": [] }],
        "ids": [id],
        "updates": {},
        "canonical_transaction_id": id,
        "duplicate_transaction_id": id,
        "entry_date": "2026-11-10",
        "amendment_date": "2026-11-10",
        "transaction_type": "journal",
        "description": "A test",
        "lines": [],
        "preset_id": "philippines_smb",
        "body": "A test",
        "name": "A test",
        "account_type": "asset",
        "is_active": true,
        "mappings": [],
        "account_id": id,
        "closed_through": "2026-10-31",
        "party_type": "vendor",
        "dimension_type": "location",
        "code": "SHOP",
        "from_currency": "USD",
        "to_currency": "PHP",
        "rate": "56",
        "effective_date": "2026-11-10",
        "action": "shop.save",
        "version": 1,
        "repeat_key": "write-routes",
        "save": true,
        "blanks": {},
    })
}

#[laravel::test(app = app::testing::create_with_quickbooks_migration)]
async fn every_write_address_refuses_a_viewer_and_a_stranger(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let viewer = User::factory().create().await?;
    let stranger = User::factory().create().await?;
    let created = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Carwash", "slug": "carwash" }))
        .await;
    created.assert_status(201);
    let workspace_id: Uuid = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    let (member_id, viewer_id) = (str::uuid(), viewer.id as i64);
    db::query!(
        "INSERT INTO workspace_members (id, workspace_id, user_id, role)
         VALUES ({member_id}, {workspace_id}, {viewer_id}, 'viewer')"
    )
    .insert()
    .await?;

    // Some addresses look for their record before they look at the role.
    let accounts = app.get("/w/carwash/accounts").acting_as(&owner).await.json();
    let account_id = &accounts["accounts"][0]["id"];
    let draft = app
        .post("/w/carwash/transactions")
        .acting_as(&owner)
        .json(json!({
            "entry_date": "2026-11-10",
            "transaction_type": "journal",
            "description": "Counter sale",
            "lines": [
                { "account_id": account_id, "debit": "800.00", "credit": "0" },
                { "account_id": account_id, "debit": "0", "credit": "800.00" },
            ],
        }))
        .await;
    draft.assert_status(201);
    let draft = draft.json()["transaction"]["header"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let rule = app
        .post("/w/carwash/rules")
        .acting_as(&owner)
        .json(json!({
            "name": "Soap",
            "priority": 10,
            "ast": {
                "schema_version": 1,
                "evaluator_version": 1,
                "normalizer_version": 1,
                "condition": { "all": [{ "field": "direction", "op": "eq", "value": "outflow" }] },
                "actions": [{ "family": "assign_category", "target_account_id": account_id }],
            },
            "idempotency_key": "rule-1",
        }))
        .await;
    rule.assert_status(201);
    let version_id = rule.json()["version_id"].clone();
    let rule = rule.json()["rule_id"].as_str().unwrap().to_string();

    let mut tried = Vec::new();
    let mut wrong = Vec::new();
    for route in app.routes().iter().filter(|route| route.uri.starts_with("/w/{slug}")) {
        for method in route
            .methods
            .iter()
            .filter(|m| !matches!(m.as_str(), "GET" | "HEAD" | "OPTIONS"))
        {
            let name = format!("{method} {}", route.uri);
            let record = if route.uri.contains("/rules/") { &rule } else { &draft };
            let path = route
                .uri
                .replace("{slug}", "carwash")
                .split('/')
                .map(|part| {
                    if part.starts_with('{') {
                        record.clone()
                    } else {
                        part.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("/");
            let method: Method = method.parse().expect("one method for each write address");
            for (who, user) in [("viewer", &viewer), ("stranger", &stranger)] {
                if who == "viewer" && OPEN_TO_A_VIEWER.contains(&name.as_str()) {
                    continue;
                }
                let answer = app
                    .request(method.clone(), &path)
                    .acting_as(user)
                    // The addresses of the cards answer only the person that the page was made for.
                    .header("X-Books-Person", user.id.to_string())
                    .json(body(&version_id))
                    .await;
                if answer.status() != 403 {
                    wrong.push(format!(
                        "{name} answered a {who} with {}: {}",
                        answer.status(),
                        answer.text()
                    ));
                }
            }
            tried.push(name);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(tried.len() > 120, "found only {} write addresses", tried.len());
    for open in OPEN_TO_A_VIEWER {
        assert!(tried.iter().any(|name| name == open), "{open} is gone");
    }
    Ok(())
}
