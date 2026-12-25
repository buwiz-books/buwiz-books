use laravel::db::{self, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Turns saved earlier may be larger; they expire with their thread.
    db::query!(
        tx,
        "ALTER TABLE assistant_turns
         ADD CONSTRAINT assistant_turns_tokens_bounded
         CHECK (octet_length(tokens::text) <= 65536) NOT VALID"
    )
    .statement()
    .await?;
    Ok(())
}
