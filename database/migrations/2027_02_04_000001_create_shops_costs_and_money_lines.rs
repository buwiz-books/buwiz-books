use laravel::db::{self, Transaction};

/// The shops of a business, what they paid for, and all money that moved. A row is replaced or taken back, never erased.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "CREATE TABLE shops (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             name TEXT NOT NULL,
             colour TEXT NOT NULL,
             dimension_id UUID NOT NULL,
             income_account_id UUID NOT NULL,
             drawer_place_id UUID,
             box_place_id UUID,
             gcash_place_id UUID,
             closes_at TIME NOT NULL,
             day_ends_at TIME NOT NULL DEFAULT '04:00',
             open_days TEXT NOT NULL DEFAULT '1234567'
                 CHECK (open_days <> '' AND open_days ~ '^1?2?3?4?5?6?7?$'),
             stays_in_drawer NUMERIC(20,8) NOT NULL DEFAULT 0 CHECK (stays_in_drawer >= 0),
             asks_user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
             closed_on DATE,
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             FOREIGN KEY (workspace_id, dimension_id) REFERENCES dimensions (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, income_account_id) REFERENCES accounts (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, drawer_place_id)
                 REFERENCES financial_accounts (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, box_place_id)
                 REFERENCES financial_accounts (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, gcash_place_id)
                 REFERENCES financial_accounts (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE UNIQUE INDEX idx_shops_one_open_name
         ON shops (workspace_id, lower(name))
         WHERE closed_on IS NULL"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE costs (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             shop_id UUID NOT NULL,
             day DATE NOT NULL,
             person_id UUID,
             what TEXT NOT NULL CHECK (length(what) BETWEEN 1 AND 120),
             account_id UUID NOT NULL,
             total NUMERIC(20,8) NOT NULL CHECK (total > 0),
             currency VARCHAR(3) NOT NULL,
             state TEXT NOT NULL DEFAULT 'counted' CHECK (state IN ('counted', 'replaced', 'taken_back')),
             came_from TEXT NOT NULL DEFAULT 'boxes',
             rev INTEGER NOT NULL DEFAULT 1 CHECK (rev > 0),
             replaces_id UUID,
             created_by BIGINT REFERENCES users(id),
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             FOREIGN KEY (workspace_id, shop_id) REFERENCES shops (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, person_id) REFERENCES parties (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, account_id) REFERENCES accounts (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, replaces_id) REFERENCES costs (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_costs_ws_shop_day ON costs (workspace_id, shop_id, day)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE TABLE money_lines (
             id UUID PRIMARY KEY,
             workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
             group_id UUID NOT NULL,
             day DATE NOT NULL,
             shop_id UUID NOT NULL,
             place_id UUID NOT NULL,
             direction TEXT NOT NULL CHECK (direction IN ('in', 'out')),
             amount NUMERIC(20,8) NOT NULL CHECK (amount > 0),
             why TEXT NOT NULL CHECK (why IN (
                 'start', 'sale', 'cost', 'owner_took', 'owner_put', 'old_debt', 'deposit', 'borrowed', 'moved', 'gap'
             )),
             person_id UUID,
             cost_id UUID,
             state TEXT NOT NULL DEFAULT 'counted' CHECK (state IN ('counted', 'replaced', 'taken_back')),
             came_from TEXT NOT NULL DEFAULT 'boxes',
             created_by BIGINT REFERENCES users(id),
             created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
             UNIQUE (workspace_id, id),
             FOREIGN KEY (workspace_id, shop_id) REFERENCES shops (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, place_id)
                 REFERENCES financial_accounts (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, person_id) REFERENCES parties (workspace_id, id) ON DELETE RESTRICT,
             FOREIGN KEY (workspace_id, cost_id) REFERENCES costs (workspace_id, id) ON DELETE RESTRICT
         )"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_money_lines_ws_place_day ON money_lines (workspace_id, place_id, day)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_money_lines_ws_group ON money_lines (workspace_id, group_id)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE INDEX idx_money_lines_ws_cost ON money_lines (workspace_id, cost_id)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE financial_accounts
         ADD COLUMN shop_id UUID,
         ADD CONSTRAINT financial_accounts_shop_fkey
             FOREIGN KEY (workspace_id, shop_id) REFERENCES shops (workspace_id, id) ON DELETE RESTRICT"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE shops ENABLE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE shops FORCE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_shops ON shops
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE costs ENABLE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE costs FORCE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_costs ON costs
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE money_lines ENABLE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE money_lines FORCE ROW LEVEL SECURITY"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "CREATE POLICY tenant_isolation_money_lines ON money_lines
         FOR ALL TO app_runtime
         USING (workspace_id = current_workspace_id())
         WITH CHECK (workspace_id = current_workspace_id())"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "REVOKE DELETE ON shops, costs, money_lines FROM app_runtime"
    )
    .statement()
    .await?;

    Ok(())
}
