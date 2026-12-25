use app::models::User;
use laravel::db::DatabaseError;
use laravel::foundation::Application;
use laravel::str;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

#[path = "support/external_database.rs"]
mod external_database;
use external_database::raw_postgres::PgConnection;

/// Runs `scenario` in a database of its own, so that it can take tables away.
async fn in_own_database(
    scenario: impl AsyncFnOnce(Application, PgConnection) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let database = format!("database_failures_{}", str::uuid().simple());
    external_database::admin_execute(format!("CREATE DATABASE {database}")).await?;
    let url = external_database::database_url(&database)?;
    let external_app = app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([
            ("DATABASE_URL", url.clone()),
            ("ADMIN_DATABASE_URL", url.clone()),
            ("APP_DEBUG", "false".to_string()),
        ])
        .create();
    external_app.command("migrate").await.assert_successful();
    let connection = PgConnection::connect(&url).await?;
    let app = external_app.clone();
    let outcome = external_app.scope(async move || scenario(app, connection).await).await;
    external_database::drop_database(database).await?;
    outcome
}

#[laravel::test]
async fn a_database_failure_is_a_server_error_and_a_refusal_keeps_its_reason(_app: Application) -> laravel::Result<()> {
    in_own_database(async |app, mut database| {
        let owner = User::factory().create().await?;
        app.post("/workspaces")
            .acting_as(&owner)
            .json(json!({ "name": "Carwash", "slug": "carwash" }))
            .await
            .assert_status(201);
        let send = async |path: &str, body: Value| {
            app.post(format!("/w/carwash/{path}"))
                .acting_as(&owner)
                .json(body)
                .await
        };
        let id = str::uuid();
        let line = json!({ "account_id": id, "debit": "10.00", "credit": "0" });
        let entry = json!({
            "entry_date": "2026-12-01",
            "transaction_type": "journal",
            "description": "Soap",
            "post": false,
            "lines": [line, { "account_id": id, "debit": "0", "credit": "10.00" }],
        });
        let bank_import = json!({
            "bank_account_id": id,
            "default_category_id": id,
            "rows": [{ "row": 1, "date": "2026-12-01", "amount": "10.00", "description": "Soap" }],
        });
        let journal_import = json!({
            "rows": [{ "row": 1, "reference_number": "J-1", "date": "2026-12-01", "category_number": "10200",
                       "debit": "10.00", "credit": "0", "memo": "Soap" }],
        });
        let period = json!({ "date_from": "2026-12-01", "date_to": "2026-12-31" });
        let webhook = |url: &str| json!({ "url": url, "events": ["journal.posted"] });

        let staged_bank_import = json!({ "envelope_id": id, "item_ids": [id], "default_category_id": id });
        let staged_reconciliation = json!({ "envelope_id": id, "reconciliation_id": id, "item_ids": [id] });
        let upload_account = format!("ingestion/envelopes/{id}/financial-account");

        let mut one_sided = entry.clone();
        one_sided["lines"][1]["credit"] = json!("9.00");
        for (path, body) in [
            ("transactions", one_sided),
            (
                "transactions/financial-package",
                json!({ "date_from": "2026-12-31", "date_to": "2026-12-01" }),
            ),
            ("webhooks", webhook("https://127.0.0.1/hook")),
            ("ingestion/bank-import-commits", staged_bank_import.clone()),
            ("ingestion/reconciliation-commits", staged_reconciliation.clone()),
            ("ingestion/compatibility/mode", json!({ "mode": "staging_default" })),
        ] {
            let refused = send(path, body).await;
            assert_eq!(refused.status(), 422, "{path}: {}", refused.text());
            assert_ne!(refused.json()["message"], "Server Error", "{path}");
            refused.assert_nothing_reported();
        }

        let missing = send(&upload_account, json!({ "financial_account_id": id })).await;
        missing.assert_status(404);
        assert_eq!(missing.json()["message"], "This upload was not found.");
        missing.assert_nothing_reported();

        let account = json!({ "name": "Soap", "account_type": "expense" });
        let saved = send("accounts", account.clone()).await;
        saved.assert_status(201);
        let saved = saved.json()["account"]["id"].as_str().expect("an account").to_string();
        let comments = format!("accounts/{saved}/comments");
        for (path, body, status, message) in [
            (
                "periods/reopen".to_string(),
                json!({ "reason": "Late bill" }),
                422,
                "No period is currently closed",
            ),
            (
                format!("accounts/{id}/comments"),
                json!({ "body": "Paid in cash" }),
                404,
                "Category not found",
            ),
        ] {
            let refused = send(&path, body).await;
            assert_eq!(refused.status(), status, "{path}: {}", refused.text());
            assert_eq!(refused.json()["message"], message);
            refused.assert_nothing_reported();
        }
        send("periods/close", json!({ "closed_through": "2026-01-31" }))
            .await
            .assert_status(200);
        let change =
            async |path: &str, body: Value| app.put(format!("/w/carwash/{path}")).acting_as(&owner).json(body).await;
        for (field, value, message) in [
            (
                "default_atc_code",
                "WC120".repeat(5),
                "ATC code must be at most 20 characters",
            ),
            (
                "vat_classification",
                "taxed".to_string(),
                "Invalid VAT classification 'taxed'",
            ),
        ] {
            let mut body = account.clone();
            body[field] = json!(value);
            for refused in [
                send("accounts", body.clone()).await,
                change(&format!("accounts/{saved}"), body.clone()).await,
            ] {
                assert_eq!(refused.status(), 422, "{field}: {}", refused.text());
                assert_eq!(refused.json()["message"], message);
                refused.assert_nothing_reported();
            }
        }

        let mut answers = Vec::new();
        database
            .batch(
                "CREATE FUNCTION refuse_rule() RETURNS trigger LANGUAGE plpgsql
                 AS $$ BEGIN RAISE EXCEPTION 'duplicate key' USING ERRCODE = 'unique_violation'; END $$;
                 CREATE TRIGGER refuse_rule BEFORE INSERT ON business_rules
                 FOR EACH ROW EXECUTE FUNCTION refuse_rule()",
            )
            .await?;
        let rule = json!({
            "name": "Soap",
            "priority": 10,
            "ast": {
                "schema_version": 1,
                "evaluator_version": 1,
                "normalizer_version": 1,
                "condition": { "all": [{ "field": "direction", "op": "eq", "value": "outflow" }] },
                "actions": [{ "family": "assign_category", "target_account_id": saved }],
            },
            "idempotency_key": "rule-1",
        });
        answers.push(("rules", send("rules", rule).await));
        // The import looks at the parent after it has read the other accounts, so only this column goes away.
        let under_a_parent = json!({ "rows": [{ "account_number": "60960", "name": "Brush", "account_type": "expense",
                                               "parent_id": saved }] });
        database
            .batch("ALTER TABLE accounts RENAME COLUMN parent_id TO parent_away")
            .await?;
        answers.push(("accounts/import", send("accounts/import", under_a_parent).await));
        database
            .batch("ALTER TABLE accounts RENAME COLUMN parent_away TO parent_id")
            .await?;

        for table in [
            "journal_headers",
            "webhook_endpoints",
            "workspace_api_tokens",
            "category_mappings",
            "ingestion_envelopes",
            "ingestion_compatibility_modes",
            "account_comments",
            "activity_logs",
            "rule_feedback_events",
        ] {
            database
                .batch(&format!("ALTER TABLE {table} RENAME TO {table}_away"))
                .await?;
        }
        // The workspace itself is found through this table, so only two columns go away.
        database
            .batch(
                "ALTER TABLE accounts RENAME COLUMN account_number TO number_away;
                 ALTER TABLE accounts RENAME COLUMN is_system TO system_away",
            )
            .await?;
        for (path, body) in [
            ("transactions", entry),
            ("transactions/financial-package", period),
            ("transactions/import/bank/validate", bank_import.clone()),
            ("transactions/import/bank/commit", bank_import),
            ("transactions/import/journals/validate", journal_import.clone()),
            ("transactions/import/journals/commit", journal_import),
            (
                "transactions/match/preview",
                json!({ "canonical_transaction_id": id, "duplicate_transaction_id": str::uuid() }),
            ),
            ("webhooks", webhook("https://hooks.example.com/books")),
            ("api-tokens", json!({ "name": "forms", "scopes": ["tax:read"] })),
            ("accounts", account.clone()),
            (
                "accounts/import",
                json!({ "rows": [{ "account_number": "60950", "name": "Wax", "account_type": "expense" }] }),
            ),
            (
                "accounts/presets/preview",
                json!({ "preset_id": "general_small_business" }),
            ),
            (
                "accounts/presets/apply",
                json!({ "preset_id": "general_small_business" }),
            ),
            ("ingestion/bank-import-commits", staged_bank_import),
            ("ingestion/reconciliation-commits", staged_reconciliation),
            (&upload_account, json!({ "financial_account_id": id })),
            ("ingestion/compatibility/mode", json!({ "mode": "shadow_staging" })),
            ("periods/close", json!({ "closed_through": "2026-02-28" })),
            ("periods/reopen", json!({ "reason": "Late bill" })),
            (&comments, json!({ "body": "Paid in cash" })),
        ] {
            answers.push((path, send(path, body).await));
        }
        let mapping = json!({ "account_id": id });
        let mappings = json!({ "mappings": [{ "id": id, "account_id": id }] });
        for (path, body) in [
            (format!("accounts/{saved}"), account),
            (format!("accounts/{saved}/active"), json!({ "is_active": false })),
            (format!("accounts/{saved}/active"), json!({ "is_active": true })),
            (format!("category-mappings/{id}"), mapping),
            ("category-mappings".to_string(), mappings),
        ] {
            answers.push(("a change", change(&path, body).await));
        }
        let deleted = app
            .delete(format!("/w/carwash/accounts/{saved}"))
            .acting_as(&owner)
            .await;
        answers.push(("a deleted account", deleted));
        let deleted = app
            .delete(format!("/w/carwash/{comments}/{id}"))
            .acting_as(&owner)
            .await;
        answers.push(("a deleted comment", deleted));
        for path in [&comments, &format!("rule-feedback-groups/{}", "a".repeat(64))] {
            let read = app
                .get(format!("/w/carwash/{path}"))
                .acting_as(&owner)
                .header("Accept", "application/json")
                .await;
            answers.push(("a read", read));
        }
        let exported = app
            .get("/w/carwash/transactions/export.csv")
            .acting_as(&owner)
            .header("Accept", "application/json")
            .await;
        answers.push(("transactions/export.csv", exported));
        for (path, failed) in answers {
            assert_eq!(failed.status(), 500, "{path}: {}", failed.text());
            failed.assert_reported::<DatabaseError>();
            assert_eq!(failed.json()["message"], "Server Error", "{path}");
        }
        Ok(())
    })
    .await
}
