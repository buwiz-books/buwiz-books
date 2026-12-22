use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "INSERT INTO category_mappings (id, workspace_id, mapping_type, source_key, account_id)
         SELECT gen_random_uuid(), a.workspace_id, 'tax', 'cwt_receivable', a.id
         FROM (
             SELECT DISTINCT ON (workspace_id) workspace_id, id
             FROM accounts
             WHERE subtype = 'cwt_asset' AND account_type = 'asset' AND is_active
             ORDER BY workspace_id, account_number
         ) a
         ON CONFLICT (workspace_id, mapping_type, source_key) DO NOTHING"
    )
    .statement()
    .await?;

    Ok(())
}
