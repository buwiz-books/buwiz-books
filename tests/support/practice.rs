use laravel::db;

/// A practice business stays one, no other program has a key or an address of it, it has no AI connection, and nobody is invited. Every test runs this at its end.
pub async fn assert_nothing_goes_out(slug: &str) -> laravel::Result<()> {
    let found: Option<(bool, i64, i64, i64, i64)> = db::query!(
        "SELECT w.is_practice,
                (SELECT COUNT(*) FROM workspace_api_tokens t WHERE t.workspace_id = w.id),
                (SELECT COUNT(*) FROM webhook_endpoints e WHERE e.workspace_id = w.id),
                (SELECT COUNT(*) FROM ai_connections c WHERE c.workspace_id = w.id),
                (SELECT COUNT(*) FROM workspace_invitations i WHERE i.workspace_id = w.id)
         FROM workspaces w WHERE w.slug = {slug}"
    )
    .select_one_as()
    .await?;
    assert_eq!(found, Some((true, 0, 0, 0, 0)));
    Ok(())
}
