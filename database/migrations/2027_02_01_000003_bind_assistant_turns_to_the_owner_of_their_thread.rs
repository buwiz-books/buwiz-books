use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE assistant_threads
         ADD CONSTRAINT assistant_threads_owner_id_key UNIQUE (workspace_id, actor_id, id)"
    )
    .statement()
    .await?;

    db::query!(
        tx,
        "ALTER TABLE assistant_turns
         DROP CONSTRAINT assistant_turns_thread_id_fkey,
         ADD CONSTRAINT assistant_turns_thread_owner_fkey
         FOREIGN KEY (workspace_id, actor_id, thread_id)
         REFERENCES assistant_threads (workspace_id, actor_id, id) ON DELETE CASCADE"
    )
    .statement()
    .await?;

    Ok(())
}
