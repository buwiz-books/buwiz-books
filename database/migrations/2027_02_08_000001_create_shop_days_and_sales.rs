use laravel::db::{self, Transaction};

/// One row for each shop and day, and every sale. A row is replaced or taken back, never erased.
///
/// A day belongs to its workspace through the key of its shop. It has no key of its own to `workspaces`, because a save
/// makes the row before it may hold the row of the workspace, see `lock_order`.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE shop_days (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL,
             shop_id UUID NOT NULL,
             day DATE NOT NULL,
             state TEXT NOT NULL DEFAULT 'open' CHECK (state IN ('open', 'waiting', 'saved', 'rest')),
             start_amount NUMERIC(20,8),
             counted_amount NUMERIC(20,8),
             should_be NUMERIC(20,8),
             said_total NUMERIC(20,8),
             gap NUMERIC(20,8),
             gap_answer TEXT,
             stays_for_tomorrow NUMERIC(20,8),
             sure BOOLEAN NOT NULL DEFAULT TRUE,
             saved_by BIGINT REFERENCES users(id),
             saved_at TIMESTAMPTZ,
             rev INTEGER NOT NULL DEFAULT 0,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             UNIQUE (workspace_id, shop_id, day),
             CHECK (state <> 'saved' OR saved_at IS NOT NULL),
             FOREIGN KEY (workspace_id, shop_id) REFERENCES shops (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE sales (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             shop_id UUID NOT NULL,
             shop_day_id UUID,
             till TEXT NOT NULL DEFAULT 'main',
             kind TEXT NOT NULL CHECK (kind IN ('day_total', 'unpaid', 'old_debt')),
             state TEXT NOT NULL DEFAULT 'counted' CHECK (state IN ('counted', 'replaced', 'taken_back')),
             day DATE NOT NULL,
             happened_at TIMESTAMPTZ,
             total NUMERIC(20,8) NOT NULL CHECK (total >= 0),
             discount NUMERIC(20,8) NOT NULL DEFAULT 0,
             tax_total NUMERIC(20,8) NOT NULL DEFAULT 0,
             currency VARCHAR(3) NOT NULL,
             person_id UUID,
             inside_sale_id UUID,
             due_on DATE,
             paper_number TEXT,
             income_account_id UUID,
             income_category TEXT,
             vat_class TEXT,
             sure BOOLEAN NOT NULL DEFAULT TRUE,
             came_from TEXT NOT NULL DEFAULT 'boxes',
             rev INTEGER NOT NULL DEFAULT 1,
             replaces_id UUID,
             created_by BIGINT REFERENCES users(id),
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             CHECK (kind = 'day_total' OR person_id IS NOT NULL),
             CHECK (kind <> 'day_total' OR inside_sale_id IS NULL),
             FOREIGN KEY (workspace_id, shop_id) REFERENCES shops (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, shop_day_id) REFERENCES shop_days (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, person_id) REFERENCES parties (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, inside_sale_id) REFERENCES sales (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, income_account_id) REFERENCES accounts (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, replaces_id) REFERENCES sales (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE UNIQUE INDEX idx_sales_one_total_a_day
         ON sales (workspace_id, shop_id, day, till)
         WHERE kind = 'day_total' AND state = 'counted'"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_sales_ws_person ON sales (workspace_id, person_id) WHERE state = 'counted'"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE costs
         ADD COLUMN shop_day_id UUID,
         ADD CONSTRAINT costs_shop_day_fkey
             FOREIGN KEY (workspace_id, shop_day_id) REFERENCES shop_days (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE money_lines
         ADD COLUMN shop_day_id UUID,
         ADD COLUMN sale_id UUID,
         ADD CONSTRAINT money_lines_shop_day_fkey
             FOREIGN KEY (workspace_id, shop_day_id) REFERENCES shop_days (workspace_id, id) ON DELETE RESTRICT,
         ADD CONSTRAINT money_lines_sale_fkey
             FOREIGN KEY (workspace_id, sale_id) REFERENCES sales (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_sales_ws_shop_day_id ON sales (workspace_id, shop_day_id) WHERE shop_day_id IS NOT NULL"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_costs_ws_shop_day_id ON costs (workspace_id, shop_day_id) WHERE shop_day_id IS NOT NULL"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_money_lines_ws_shop_day_id ON money_lines (workspace_id, shop_day_id) WHERE shop_day_id IS NOT NULL"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_money_lines_ws_person ON money_lines (workspace_id, person_id) WHERE person_id IS NOT NULL"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE shop_days ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;

    db::query!(tx, "ALTER TABLE shop_days FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;

    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_shop_days ON shop_days
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(tx, "ALTER TABLE sales ENABLE ROW LEVEL SECURITY")
        .statement()
        .await?;

    db::query!(tx, "ALTER TABLE sales FORCE ROW LEVEL SECURITY")
        .statement()
        .await?;

    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_sales ON sales
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(tx, "REVOKE DELETE ON shop_days, sales FROM app_runtime")
        .statement()
        .await?;

    Ok(())
}
