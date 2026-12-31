use laravel::db::{self, Transaction};

/// The estimate stands beside the cost, because an empty cost says that nobody knows what a call cost. It
/// counts once for each request whose cost is unknown. A call counts for the server with at most the limit that
/// its workspace had when the call was reserved.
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
        "ALTER TABLE ai_invocations
         ADD COLUMN estimated_cost_usd NUMERIC(20, 8) CHECK (estimated_cost_usd >= 0),
         ADD COLUMN unknown_requests INTEGER NOT NULL DEFAULT 0 CHECK (unknown_requests >= 0),
         ADD COLUMN day_limit_usd NUMERIC(20, 8) CHECK (day_limit_usd >= 0),
         ADD COLUMN day_cost_usd NUMERIC(20, 8) NOT NULL GENERATED ALWAYS AS (
             COALESCE(cost_usd, 0) + COALESCE(estimated_cost_usd, 0) * unknown_requests
         ) STORED,
         ADD COLUMN server_cost_usd NUMERIC(20, 8) NOT NULL GENERATED ALWAYS AS (
             LEAST(COALESCE(cost_usd, 0) + COALESCE(estimated_cost_usd, 0) * unknown_requests, day_limit_usd)
         ) STORED"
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
