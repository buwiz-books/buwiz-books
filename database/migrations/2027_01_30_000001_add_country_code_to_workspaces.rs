use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE workspaces
         ADD COLUMN country_code VARCHAR(2) DEFAULT 'PH' CHECK (country_code ~ '^[A-Z]{{2}}$')"
    )
    .statement()
    .await?;

    // Without a sign of the Philippines, the country is unknown until the owner chooses it in Settings.
    db::query!(
        tx,
        "UPDATE workspaces SET country_code = NULL
         WHERE functional_currency <> 'PHP'
           AND COALESCE(coa_preset, '') NOT LIKE 'philippines%'
           AND tax_id IS NULL"
    )
    .update()
    .await?;

    Ok(())
}
