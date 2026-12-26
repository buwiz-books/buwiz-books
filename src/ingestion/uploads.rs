//! Takes uploaded files out again: one upload when a person removes it, and the files of refused
//! uploads after a while.

use laravel::db;
use laravel::http::StatusCode;
use laravel::str::{self, Uuid};
use laravel::time::{Dates, ToSpan};

use super::{
    CommitState, EnvelopeIngestionState, IngestionActor, IngestionService, ItemIngestionState,
    lock_items_in_canonical_order,
};
use crate::accounting::statement_pictures::ProofPages;
use crate::migration::write_authority::assert_operational_write_allowed;
use crate::models::WorkspaceRole;
use crate::proposals::lock_assignment_advisory_in_canonical_order;
use crate::tenancy::{with_admin_context, with_workspace_context};

/// A person can look at a refused file for this long, to see what was wrong with it.
const REFUSED_FILE_DAYS: i64 = 30;

/// Ends an uploaded CSV file with its rows and deletes the file. Must run inside `with_workspace_context`.
pub async fn remove_upload(workspace_id: Uuid, envelope_id: Uuid, actor: IngestionActor) -> laravel::Result<()> {
    assert_operational_write_allowed(workspace_id).await?;
    let upload: Option<Uuid> = db::query!(
        "SELECT id FROM ingestion_envelopes
         WHERE workspace_id = {workspace_id} AND id = {envelope_id}
           AND source_channel = 'manual_csv' AND ingestion_state IN ('normalized', 'quarantined')
         FOR UPDATE"
    )
    .scalar()
    .await?;
    if upload.is_none() {
        return Err(laravel::abort_with(StatusCode::NOT_FOUND, "This upload was not found."));
    }

    let item_ids: Vec<Uuid> = db::query!(
        "SELECT id FROM ingestion_items
         WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id}
         ORDER BY id"
    )
    .select_as()
    .await?;
    lock_items_in_canonical_order(workspace_id, item_ids).await?;
    let in_use: Option<Uuid> = db::query!(
        "SELECT item.id FROM ingestion_items item
         WHERE item.workspace_id = {workspace_id} AND item.envelope_id = {envelope_id}
           AND (
               item.commit_state IN (
                   'commit_in_progress', 'journal_draft_committed', 'journal_post_committed', 'statement_line_committed'
               )
               OR item.review_state = 'proposal_open'
               OR EXISTS (
                   SELECT 1 FROM proposal_items proposal
                   WHERE proposal.workspace_id = item.workspace_id
                     AND proposal.ingestion_item_id = item.id
                     AND proposal.open_status IS NOT NULL
               )
           )
         LIMIT 1"
    )
    .scalar()
    .await?;
    if in_use.is_some() {
        return Err(laravel::abort_with(
            StatusCode::CONFLICT,
            "Rows of this upload are in the books or in an open proposal, so it stays.",
        ));
    }

    let reason = || Some("removed by a member".to_string());
    IngestionService::transition_envelope_ingestion_state(
        workspace_id,
        envelope_id,
        EnvelopeIngestionState::Removed,
        actor,
        reason(),
    )
    .await?;
    let artifact_ids: Vec<Uuid> = db::query!(
        "SELECT id FROM ingestion_artifacts
         WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id} AND retention_state <> 'purged'
         ORDER BY id"
    )
    .select_as()
    .await?;
    for artifact_id in artifact_ids {
        IngestionService::purge_artifact(workspace_id, artifact_id, actor, reason()).await?;
    }
    Ok(())
}

/// Takes the rows of a removed statement out of the review list, apart from those that are committed, and deletes the file
/// and its pictures. The pages in `proof` stay.
pub(crate) async fn withdraw_statement(
    workspace_id: Uuid,
    envelope_id: Uuid,
    proof: &ProofPages,
    actor: IngestionActor,
) -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct OpenRow {
        id: Uuid,
        commit_state: String,
    }

    let item_ids: Vec<Uuid> = db::query!(
        "SELECT id FROM ingestion_items
         WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id}
         ORDER BY id"
    )
    .select_as()
    .await?;
    lock_assignment_advisory_in_canonical_order(workspace_id, &item_ids).await?;
    let envelope_state: Option<String> = db::query!(
        "SELECT ingestion_state FROM ingestion_envelopes
         WHERE workspace_id = {workspace_id} AND id = {envelope_id}
         FOR UPDATE"
    )
    .scalar()
    .await?;
    let row_count = item_ids.len();
    lock_items_in_canonical_order(workspace_id, item_ids).await?;

    let reason = || Some("the statement was removed".to_string());
    let open_rows: Vec<OpenRow> = db::query!(
        "SELECT id, commit_state FROM ingestion_items
         WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id}
           AND ingestion_state IN ('normalized', 'quarantined')
           AND commit_state NOT IN (
               'commit_in_progress', 'journal_draft_committed', 'journal_post_committed', 'statement_line_committed'
           )
         ORDER BY id"
    )
    .select_as()
    .await?;
    let all_open = open_rows.len() == row_count;
    for row in open_rows {
        if row.commit_state == CommitState::ReadyToCommit.as_str() {
            IngestionService::transition_commit_state(workspace_id, row.id, CommitState::NotReady, actor, reason())
                .await?;
        }
        IngestionService::transition_item_ingestion_state(
            workspace_id,
            row.id,
            ItemIngestionState::Removed,
            actor,
            reason(),
        )
        .await?;
    }
    if all_open && matches!(envelope_state.as_deref(), Some("normalized" | "quarantined")) {
        IngestionService::transition_envelope_ingestion_state(
            workspace_id,
            envelope_id,
            EnvelopeIngestionState::Removed,
            actor,
            reason(),
        )
        .await?;
    }

    let kept_pages = proof.csv();
    let picture_ids: Vec<Uuid> = db::query!(
        "SELECT id FROM ingestion_artifacts
         WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id} AND retention_state <> 'purged'
           AND (artifact_kind = 'original_upload'
                OR (artifact_kind = 'rendered_page' AND NOT page_index = ANY(string_to_array({kept_pages}, ',')::int[])))
         ORDER BY id"
    )
    .select_as()
    .await?;
    for picture_id in picture_ids {
        IngestionService::purge_artifact_in(workspace_id, picture_id, actor, reason(), true).await?;
    }
    Ok(())
}

/// Deletes the files of refused CSV uploads after [`REFUSED_FILE_DAYS`]. The upload stays listed with its errors.
pub async fn purge_refused_uploads() -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct RefusedFile {
        workspace_id: Uuid,
        artifact_id: Uuid,
    }

    let refused_before = laravel::now().minus(REFUSED_FILE_DAYS.days()).timestamp();
    let files: Vec<RefusedFile> = with_admin_context(async move || {
        db::query!(
            "SELECT artifact.workspace_id, artifact.id AS artifact_id
             FROM ingestion_artifacts artifact
             JOIN ingestion_envelopes envelope
               ON envelope.workspace_id = artifact.workspace_id AND envelope.id = artifact.envelope_id
             WHERE envelope.source_channel = 'manual_csv'
               AND envelope.ingestion_state = 'quarantined'
               AND envelope.created_at <= {refused_before}
               AND artifact.retention_state <> 'purged'
             ORDER BY artifact.workspace_id, artifact.id"
        )
        .select_as()
        .await
    })
    .await?;

    for file in files {
        let purged = with_workspace_context(file.workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            IngestionService::purge_artifact(
                file.workspace_id,
                file.artifact_id,
                IngestionActor::job(str::uuid()),
                Some(format!("refused {REFUSED_FILE_DAYS} days ago")),
            )
            .await
        })
        .await;
        // A workspace that takes no writes right now keeps the file until it does.
        if let Err(error) = purged
            && error.status() != StatusCode::CONFLICT
        {
            laravel::report(error);
        }
    }
    Ok(())
}
