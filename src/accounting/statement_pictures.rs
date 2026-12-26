//! Deletes the stored pictures of a bank statement that leaves a reconciliation, and keeps those that prove an entry.
//!
//! Every way to take a statement away goes through [`delete_statement_pictures`]: the removal and the replacement of the
//! document, and the cancellation of the reconciliation. All pictures are rows of the database, so they go with the transaction of the caller.

use laravel::db;
use laravel::str::{self, Uuid};

use crate::ingestion::IngestionActor;
use crate::ingestion::uploads::withdraw_statement;

pub(crate) enum StatementEnd<'a> {
    Removed,
    /// Another file takes its place. This is its hash.
    ReplacedBy(&'a str),
    /// The reconciliation is cancelled, so its matches prove nothing and none of its reads stay with it.
    Cancelled,
}

/// The pages of a statement file that hold a line which is still in the books.
pub(crate) struct ProofPages {
    /// A line whose page is not known keeps every page.
    all: bool,
    pages: Vec<i32>,
}

impl ProofPages {
    /// The pages for `string_to_array`, or `None` for every page.
    pub(crate) fn csv(&self) -> Option<String> {
        (!self.all).then(|| self.pages.iter().map(i32::to_string).collect::<Vec<_>>().join(","))
    }

    /// The pages of a file with a line that became an entry. No reconciliation has the file.
    pub(crate) async fn of_entries(workspace_id: Uuid, file_sha256: String) -> laravel::Result<ProofPages> {
        Self::find(workspace_id, Uuid::nil(), Some(file_sha256), false).await
    }

    /// A line is in the books when it is matched here, or when its staged line became an entry that still exists.
    async fn find(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        file_sha256: Option<String>,
        matches_stay: bool,
    ) -> laravel::Result<ProofPages> {
        // A line without a read belongs to the attached statement only when it names a page. One from a CSV file does not.
        let pages: Vec<Option<i32>> = db::query!(
            "SELECT COALESCE(
                        line.page,
                        (read.result #>> ARRAY['lines', substring(line.external_id FROM ':line:([0-9]+)$'), 'page'])::int
                    ) AS page
             FROM reconciliation_matches match
             JOIN statement_lines line
               ON line.workspace_id = match.workspace_id AND line.id = match.statement_line_id
             LEFT JOIN statement_extractions read
               ON read.workspace_id = line.workspace_id AND read.id = line.extraction_id
             WHERE {matches_stay}
               AND match.workspace_id = {workspace_id} AND match.reconciliation_id = {reconciliation_id}
               AND (read.file_sha256 = {file_sha256} OR (line.extraction_id IS NULL AND line.page IS NOT NULL))
             UNION
             SELECT item.page
             FROM ingestion_items item
             JOIN statement_extractions read
               ON read.workspace_id = item.workspace_id AND read.id = item.extraction_id
             WHERE item.workspace_id = {workspace_id} AND read.file_sha256 = {file_sha256}
               AND EXISTS (
                   SELECT 1 FROM journal_headers entry
                   WHERE entry.workspace_id = item.workspace_id AND entry.id = item.committed_journal_id
               )"
        )
        .select_as()
        .await?;
        Ok(ProofPages {
            all: pages.contains(&None),
            pages: pages.into_iter().flatten().collect(),
        })
    }
}

/// Locks the reads whose pictures go with the statement of a reconciliation, and returns those that are linked to it. They
/// come before the reconciliation in the lock order.
pub(crate) async fn lock_statement_reads(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<Vec<Uuid>> {
    #[derive(db::FromRow)]
    struct LockedRead {
        id: Uuid,
        reconciliation_id: Option<Uuid>,
    }

    let reads: Vec<LockedRead> = db::query!(
        "SELECT read.id, read.reconciliation_id FROM statement_extractions read
         WHERE read.workspace_id = {workspace_id}
           AND (read.reconciliation_id = {reconciliation_id} OR (read.reconciliation_id IS NULL AND read.file_sha256 IN (
               SELECT linked.file_sha256 FROM statement_extractions linked
               WHERE linked.workspace_id = {workspace_id} AND linked.reconciliation_id = {reconciliation_id}
           )))
         ORDER BY read.id
         FOR UPDATE OF read"
    )
    .select_as()
    .await?;
    Ok(reads
        .into_iter()
        .filter(|read| read.reconciliation_id == Some(reconciliation_id))
        .map(|read| read.id)
        .collect())
}

/// Deletes the pictures of the statement of a reconciliation, with the copies that its read and the review list have.
/// The caller holds the reconciliation and deletes or replaces the document itself.
pub(crate) async fn delete_statement_pictures(
    workspace_id: Uuid,
    reconciliation_id: Uuid,
    actor_user_id: i64,
    end: StatementEnd<'_>,
) -> laravel::Result<()> {
    let attached: Option<String> = db::query!(
        "SELECT encode(sha256(file_data), 'hex') FROM reconciliation_statement_documents
         WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
    )
    .scalar()
    .await?;
    let is_cancelled = matches!(end, StatementEnd::Cancelled);
    let next_file = match end {
        StatementEnd::ReplacedBy(file_sha256) => Some(file_sha256.to_string()),
        StatementEnd::Removed | StatementEnd::Cancelled => None,
    };
    let is_same_file = attached.is_some() && attached == next_file;
    if is_same_file {
        db::query!(
            "DELETE FROM reconciliation_statement_pages
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id} AND NOT kept_as_proof"
        )
        .delete()
        .await?;
    } else {
        db::query!(
            "UPDATE reconciliation_statement_pages
             SET kept_as_proof = TRUE, file_sha256 = {attached}
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id} AND NOT kept_as_proof"
        )
        .update()
        .await?;
    }
    // The next statement shows its own pages, also those that were kept from an earlier upload of the same file.
    db::query!(
        "DELETE FROM reconciliation_statement_pages
         WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}
           AND kept_as_proof AND file_sha256 = {next_file}"
    )
    .delete()
    .await?;

    let files: Vec<Option<String>> = db::query!(
        "SELECT file_sha256 FROM reconciliation_statement_pages
         WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id} AND kept_as_proof
         UNION
         SELECT {attached}::text WHERE {attached}::text IS NOT NULL AND NOT {is_same_file}
         UNION
         SELECT file_sha256 FROM statement_extractions
         WHERE {is_cancelled} AND workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
    )
    .select_as()
    .await?;
    for file_sha256 in files {
        let proof = ProofPages::find(workspace_id, reconciliation_id, file_sha256.clone(), !is_cancelled).await?;
        let kept = proof.csv();
        db::query!(
            "DELETE FROM reconciliation_statement_pages
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}
               AND kept_as_proof AND file_sha256 IS NOT DISTINCT FROM {file_sha256}
               AND NOT page_index = ANY(string_to_array({kept}, ',')::int[])"
        )
        .delete()
        .await?;
        if let Some(file_sha256) = file_sha256 {
            delete_pictures_of_reads(workspace_id, reconciliation_id, actor_user_id, file_sha256, &proof).await?;
        }
    }
    Ok(())
}

/// The reads of a file that belong to the reconciliation, and those that a newer read of the same file replaced. Another
/// read of the file that somebody can still import is an upload of its own.
async fn delete_pictures_of_reads(
    workspace_id: Uuid,
    reconciliation_id: Uuid,
    actor_user_id: i64,
    file_sha256: String,
    proof: &ProofPages,
) -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct ReadRow {
        id: Uuid,
        envelope_id: Option<Uuid>,
    }

    let reads: Vec<ReadRow> = db::query!(
        "SELECT read.id, envelope.id AS envelope_id
         FROM statement_extractions read
         LEFT JOIN ingestion_envelopes envelope
           ON envelope.workspace_id = read.workspace_id AND envelope.source_extraction_id = read.id
         WHERE read.workspace_id = {workspace_id} AND read.file_sha256 = {file_sha256}
           AND (read.reconciliation_id = {reconciliation_id}
                OR (read.reconciliation_id IS NULL AND envelope.ingestion_state = 'superseded'))
         ORDER BY read.id"
    )
    .select_as()
    .await?;
    for read in reads {
        let read_id = read.id;
        // The reconciliation is locked already, so this does not wait for somebody who holds the read.
        let is_free: Option<Uuid> = db::query!(
            "SELECT id FROM statement_extractions
             WHERE workspace_id = {workspace_id} AND id = {read_id}
             FOR UPDATE SKIP LOCKED"
        )
        .scalar()
        .await?;
        if is_free.is_none() {
            return Err(laravel::Error::msg(
                "Someone else is working on this statement at the same moment. Try again.",
            ));
        }
        if let Some(envelope_id) = read.envelope_id {
            let actor = IngestionActor::user(actor_user_id, str::uuid());
            withdraw_statement(workspace_id, envelope_id, proof, actor, "the statement was removed").await?;
        }
        delete_read_pictures(workspace_id, read_id).await?;
    }
    Ok(())
}

/// Deletes the file and the page pictures of one read. What was read stays. The caller holds the read.
pub(crate) async fn delete_read_pictures(workspace_id: Uuid, read_id: Uuid) -> laravel::Result<()> {
    db::query!(
        "DELETE FROM statement_extraction_pages
         WHERE workspace_id = {workspace_id} AND extraction_id = {read_id}"
    )
    .delete()
    .await?;
    db::query!(
        "UPDATE statement_extractions SET file_data = NULL, updated_at = now()
         WHERE workspace_id = {workspace_id} AND id = {read_id} AND file_data IS NOT NULL"
    )
    .update()
    .await?;
    Ok(())
}
