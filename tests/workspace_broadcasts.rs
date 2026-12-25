use app::events::{
    AccountUpdated, CategoryMappingUpdated, JournalAmended, JournalPosted, JournalVoided, MemberUpdated, PeriodClosed,
    PeriodReopened, ReconciliationFinalized, ReconciliationUpdated, StatementExtractionUpdated, now_iso8601,
};
use app::models::User;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use laravel::{broadcast, db, queue};
use serde_json::Value;

async fn dispatch_every_event(workspace_id: Uuid) -> laravel::Result<()> {
    let (id, text, occurred_at) = (str::uuid(), "private".to_string(), now_iso8601());
    JournalPosted {
        workspace_id,
        journal_id: id,
        entry_number: text.clone(),
        entry_date: text.clone(),
        transaction_type: text.clone(),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    JournalVoided {
        workspace_id,
        journal_id: id,
        entry_number: text.clone(),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    JournalAmended {
        workspace_id,
        original_journal_id: id,
        reversal_journal_id: id,
        replacement_journal_id: Some(id),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    ReconciliationUpdated {
        workspace_id,
        reconciliation_id: id,
        financial_account_id: id,
        action: "matched".into(),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    ReconciliationFinalized {
        workspace_id,
        reconciliation_id: id,
        financial_account_id: id,
        statement_end_date: text.clone(),
        cleared_balance: "1250.75".into(),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    PeriodClosed {
        workspace_id,
        books_closed_through: text.clone(),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    PeriodReopened {
        workspace_id,
        books_closed_through: Some(text.clone()),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    AccountUpdated {
        workspace_id,
        account_id: id,
        action: "created".into(),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    CategoryMappingUpdated {
        workspace_id,
        mapping_id: id,
        mapping_type: text.clone(),
        source_key: text.clone(),
        account_id: id,
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    MemberUpdated {
        workspace_id,
        member_user_id: 1,
        action: "joined".into(),
        role: Some(text),
        occurred_at: occurred_at.clone(),
    }
    .dispatch()
    .await?;
    StatementExtractionUpdated {
        workspace_id,
        extraction_id: id,
        status: "completed".into(),
        occurred_at,
    }
    .dispatch()
    .await
}

#[laravel::test]
async fn the_channel_of_a_workspace_says_what_changed_and_webhooks_get_the_details(
    app: Application,
) -> laravel::Result<()> {
    let _deliveries = queue::fake();
    let owner = User::factory().create().await?;
    let created = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({ "name": "Shop", "slug": "shop" }))
        .await;
    let workspace_id: Uuid = created.json()["workspace"]["id"]
        .as_str()
        .and_then(|id| id.parse().ok())
        .expect("an ID");
    app.post("/w/shop/webhooks")
        .acting_as(&owner)
        .json(json!({ "url": "https://example.com/books", "events": ["reconciliation.finalized"] }))
        .await
        .assert_status(201);

    let broadcasts = broadcast::fake();
    dispatch_every_event(workspace_id).await?;

    for event in [
        "journal.posted",
        "journal.voided",
        "journal.amended",
        "reconciliation.updated",
        "reconciliation.finalized",
        "period.closed",
        "period.reopened",
        "account.updated",
        "category_mapping.updated",
        "member.updated",
        "statement_extraction.updated",
    ] {
        let sent = broadcasts.broadcast_named(event);
        assert_eq!(sent.len(), 1, "{event}");
        assert_eq!(sent[0].channels, [format!("private-workspaces.{workspace_id}")]);
        for name in sent[0].payload.as_object().expect("an object").keys() {
            assert!(
                name.ends_with("_id") || ["action", "status", "occurred_at"].contains(&name.as_str()),
                "{event} tells {name}"
            );
        }
    }

    let details: Option<Value> = db::query!("SELECT payload->'data' FROM webhook_deliveries")
        .scalar()
        .await?;
    assert_eq!(details.expect("a delivery")["cleared_balance"], "1250.75");
    Ok(())
}
