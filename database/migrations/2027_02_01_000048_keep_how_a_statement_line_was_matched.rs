use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Nobody recorded it for the matches that exist, so theirs stays empty.
    db::query!(
        tx,
        "ALTER TABLE reconciliation_matches
         ADD COLUMN match_source TEXT CHECK (match_source IN ('person', 'automatic'))"
    )
    .statement()
    .await?;

    Ok(())
}
