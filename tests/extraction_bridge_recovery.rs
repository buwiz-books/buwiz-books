//! Which completed statement reads the scheduler sends to staging again.

use std::collections::BTreeSet;

use app::jobs::{NormalizeStatementExtractionJob, recover_completed_extraction_bridges};
use laravel::db;
use laravel::hash;
use laravel::queue;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;

#[path = "support/migration_state.rs"]
mod migration_state;
use migration_state::set_migration_state;

async fn business(workspace_id: Uuid, slug: &str) -> laravel::Result<()> {
    let password = hash::make("password123").await?;
    let email = format!("{slug}@example.com");
    let owner_id: i64 = db::query!(
        "INSERT INTO users (name, email, password, email_verified_at, created_at, updated_at)
         VALUES ('Recovery Owner', {email}, {password}, now(), now(), now())
         RETURNING id"
    )
    .insert_returning_id()
    .await?
    .expect("user id");
    db::query!(
        "INSERT INTO workspaces (id, name, slug, functional_currency, timezone, created_by)
         VALUES ({workspace_id}, 'Recovery Co', {slug}, 'PHP', 'Asia/Manila', {owner_id})"
    )
    .insert()
    .await?;
    Ok(())
}

async fn completed_reads(workspace_id: Uuid, count: i32) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO statement_extractions
             (id, workspace_id, file_sha256, filename, content_type, file_data, page_count, status, result)
         SELECT gen_random_uuid(), {workspace_id}, encode(sha256(content), 'hex'), 'statement.pdf', 'application/pdf',
                content, 1, 'completed', '{{}}'::jsonb
         FROM generate_series(1, {count}) n, convert_to(n::text, 'UTF8') content"
    )
    .insert()
    .await?;
    Ok(())
}

#[laravel::test]
async fn a_read_waits_while_the_workspace_takes_no_operational_writes(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let workspace_id = str::uuid();
    business(workspace_id, "recovery-states").await?;
    completed_reads(workspace_id, 1).await?;

    for (mode, write_policy, sent) in [
        ("normal", None, 1),
        ("migration_trial", None, 0),
        ("quickbooks_authoritative_shadow", Some("hard_read_only"), 0),
        ("quickbooks_authoritative_shadow", Some("drift_allowed"), 1),
        ("cutover_frozen", Some("hard_read_only"), 0),
        ("books_authoritative", None, 1),
    ] {
        set_migration_state(workspace_id, mode, write_policy).await?;
        assert_eq!(
            recover_completed_extraction_bridges().await?,
            sent,
            "{mode} {write_policy:?}"
        );
    }
    queue.assert_pushed_times::<NormalizeStatementExtractionJob>(3);
    Ok(())
}

#[laravel::test]
async fn waiting_reads_of_one_business_do_not_hold_up_another(_app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (first, last) = (Uuid::from_u128(1), Uuid::from_u128(u128::MAX));
    business(first, "recovery-first").await?;
    business(last, "recovery-last").await?;
    completed_reads(first, 100).await?;
    completed_reads(last, 1).await?;
    set_migration_state(first, "migration_trial", None).await?;

    assert_eq!(recover_completed_extraction_bridges().await?, 1);

    let sent: BTreeSet<Uuid> = queue
        .pushed::<NormalizeStatementExtractionJob>()
        .iter()
        .map(|pushed| pushed.job().workspace_id)
        .collect();
    assert_eq!(sent, BTreeSet::from([last]));
    Ok(())
}

async fn envelopes_after_staging(workspace_id: Uuid, extraction_id: Uuid) -> laravel::Result<i64> {
    NormalizeStatementExtractionJob {
        workspace_id,
        extraction_id,
    }
    .handle()
    .await?;
    let envelopes = db::query!("SELECT COUNT(*) FROM ingestion_envelopes WHERE source_extraction_id = {extraction_id}")
        .scalar()
        .await?;
    Ok(envelopes.unwrap_or(0))
}

#[laravel::test]
async fn staging_starts_only_after_the_migration_trial(_app: Application) -> laravel::Result<()> {
    let workspace_id = str::uuid();
    business(workspace_id, "recovery-trial").await?;
    completed_reads(workspace_id, 1).await?;
    let extraction_id: Uuid = db::query!("SELECT id FROM statement_extractions WHERE workspace_id = {workspace_id}")
        .scalar()
        .await?
        .expect("statement read");

    set_migration_state(workspace_id, "migration_trial", None).await?;
    assert_eq!(envelopes_after_staging(workspace_id, extraction_id).await?, 0);

    set_migration_state(workspace_id, "normal", None).await?;
    assert_eq!(envelopes_after_staging(workspace_id, extraction_id).await?, 1);
    Ok(())
}
