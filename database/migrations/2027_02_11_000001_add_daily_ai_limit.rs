use laravel::db::{self, Transaction};

/// The estimate stands beside the cost, because an empty cost says that nobody knows what a call cost.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE workspaces
         ADD COLUMN ai_daily_budget_usd NUMERIC(12, 2) NOT NULL DEFAULT 1.00 CHECK (ai_daily_budget_usd >= 0)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE ai_invocations ADD COLUMN estimated_cost_usd NUMERIC(20, 8) CHECK (estimated_cost_usd >= 0)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_ai_invocations_created ON ai_invocations (created_at)"
    )
    .statement()
    .await?;

    Ok(())
}
