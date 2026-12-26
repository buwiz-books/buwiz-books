pub mod bank_staging;
pub mod cutover;
pub mod file_import;
pub mod initial_commit;
pub mod journal_history;
pub mod mapping_review;
pub mod parallel_run;
pub(crate) mod recovery_projection;
pub mod reference_data;
pub mod remediation;
pub mod snapshot_import;
pub mod verification;
pub(crate) mod write_authority;

use laravel::db;
use laravel::str::Uuid;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::services::QuickbooksMigration;
use crate::tenancy::with_admin_context;

pub const NOT_AVAILABLE: &str = "The move from QuickBooks is not available yet.";

/// Whether this server offers the move from QuickBooks.
pub fn is_enabled() -> bool {
    laravel::config().section::<QuickbooksMigration>().enabled
}

/// A workspace that already has a batch can open the page even when the server doesn't offer the move.
pub async fn can_open(workspace_id: Uuid) -> laravel::Result<bool> {
    if is_enabled() {
        return Ok(true);
    }
    let has_batch: Option<bool> = with_admin_context(async move || {
        db::query!("SELECT EXISTS (SELECT 1 FROM migration_batches WHERE workspace_id = {workspace_id})")
            .scalar()
            .await
    })
    .await?;
    Ok(has_batch.unwrap_or(false))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationBatchKind {
    InitialMigration,
    DeltaRefresh,
    CorrectiveRemediation,
    FinalArchive,
    Cutover,
}

impl MigrationBatchKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InitialMigration => "initial_migration",
            Self::DeltaRefresh => "delta_refresh",
            Self::CorrectiveRemediation => "corrective_remediation",
            Self::FinalArchive => "final_archive",
            Self::Cutover => "cutover",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationBatchStatus {
    Received,
    Normalizing,
    MappingReview,
    Validating,
    ReadyForCommit,
    Committing,
    Committed,
    Verifying,
    Verified,
    RemediationRequired,
    Remediating,
    ParallelRunning,
    CutoverReady,
    CutoverCommitted,
    Failed,
    Quarantined,
    Cancelled,
}

impl MigrationBatchStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Received => "received",
            Self::Normalizing => "normalizing",
            Self::MappingReview => "mapping_review",
            Self::Validating => "validating",
            Self::ReadyForCommit => "ready_for_commit",
            Self::Committing => "committing",
            Self::Committed => "committed",
            Self::Verifying => "verifying",
            Self::Verified => "verified",
            Self::RemediationRequired => "remediation_required",
            Self::Remediating => "remediating",
            Self::ParallelRunning => "parallel_running",
            Self::CutoverReady => "cutover_ready",
            Self::CutoverCommitted => "cutover_committed",
            Self::Failed => "failed",
            Self::Quarantined => "quarantined",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Failed | Self::Quarantined | Self::Cancelled | Self::CutoverCommitted
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationOperationStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Skipped,
}

impl MigrationOperationStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Cancelled | Self::Skipped)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationLinkKind {
    Ownership,
    Usage,
    Evidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationLinkAction {
    Created,
    ReusedExisting,
    LinkedExisting,
    Referenced,
    Evidenced,
}

impl MigrationLinkAction {
    pub fn valid_for_kind(self, kind: MigrationLinkKind) -> bool {
        match kind {
            MigrationLinkKind::Ownership => matches!(self, Self::Created | Self::ReusedExisting | Self::LinkedExisting),
            MigrationLinkKind::Usage => self == Self::Referenced,
            MigrationLinkKind::Evidence => self == Self::Evidenced,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationResult {
    Passed,
    PassedWithRemediation,
    DocumentedDifference,
    Failed,
    Unresolved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalChainEffect {
    BlockingUnresolved,
    NonAuthoritative,
    Superseded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthoritySystem {
    Books,
    QuickBooksOnline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationInteractionMode {
    Normal,
    MigrationTrial,
    QuickBooksAuthoritativeShadow,
    CutoverFrozen,
    BooksAuthoritative,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParallelRunWritePolicy {
    HardReadOnly,
    DriftAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceAuthorityState {
    pub authoritative_system: AuthoritySystem,
    pub interaction_mode: MigrationInteractionMode,
    pub write_policy: Option<ParallelRunWritePolicy>,
    pub comparison_epoch: u64,
}

impl WorkspaceAuthorityState {
    pub fn valid_combination(self) -> bool {
        let mode_valid = match self.authoritative_system {
            AuthoritySystem::Books => matches!(
                self.interaction_mode,
                MigrationInteractionMode::Normal | MigrationInteractionMode::BooksAuthoritative
            ),
            AuthoritySystem::QuickBooksOnline => matches!(
                self.interaction_mode,
                MigrationInteractionMode::MigrationTrial
                    | MigrationInteractionMode::QuickBooksAuthoritativeShadow
                    | MigrationInteractionMode::CutoverFrozen
            ),
        };
        let policy_valid = match self.interaction_mode {
            MigrationInteractionMode::QuickBooksAuthoritativeShadow => self.write_policy.is_some(),
            MigrationInteractionMode::CutoverFrozen => self.write_policy == Some(ParallelRunWritePolicy::HardReadOnly),
            _ => self.write_policy.is_none(),
        };
        mode_valid && policy_valid
    }

    pub fn hard_read_only(self) -> bool {
        self.valid_combination()
            && (self.interaction_mode == MigrationInteractionMode::CutoverFrozen
                || (self.interaction_mode == MigrationInteractionMode::QuickBooksAuthoritativeShadow
                    && self.write_policy == Some(ParallelRunWritePolicy::HardReadOnly)))
    }

    pub fn transition(
        self,
        authoritative_system: AuthoritySystem,
        interaction_mode: MigrationInteractionMode,
        write_policy: Option<ParallelRunWritePolicy>,
    ) -> Option<Self> {
        let write_policy_changed =
            self.write_policy != write_policy && (self.write_policy.is_some() || write_policy.is_some());
        let next = Self {
            authoritative_system,
            interaction_mode,
            write_policy,
            comparison_epoch: self.comparison_epoch + u64::from(write_policy_changed),
        };
        next.valid_combination().then_some(next)
    }
}

pub fn batch_transition_is_valid(
    kind: MigrationBatchKind,
    from: MigrationBatchStatus,
    to: MigrationBatchStatus,
) -> bool {
    if from == to || from.is_terminal() {
        return false;
    }
    match to {
        MigrationBatchStatus::Failed | MigrationBatchStatus::Quarantined | MigrationBatchStatus::Cancelled => {
            !matches!(from, MigrationBatchStatus::CutoverCommitted)
        }
        MigrationBatchStatus::Normalizing => from == MigrationBatchStatus::Received,
        MigrationBatchStatus::MappingReview => from == MigrationBatchStatus::Normalizing,
        MigrationBatchStatus::Validating => from == MigrationBatchStatus::MappingReview,
        MigrationBatchStatus::ReadyForCommit => from == MigrationBatchStatus::Validating,
        MigrationBatchStatus::Committing => from == MigrationBatchStatus::ReadyForCommit,
        MigrationBatchStatus::Committed => from == MigrationBatchStatus::Committing,
        MigrationBatchStatus::Verifying => {
            matches!(
                from,
                MigrationBatchStatus::Committed | MigrationBatchStatus::Remediating
            ) || (kind == MigrationBatchKind::FinalArchive && from == MigrationBatchStatus::Normalizing)
                || (kind == MigrationBatchKind::Cutover && from == MigrationBatchStatus::Validating)
        }
        MigrationBatchStatus::Verified => from == MigrationBatchStatus::Verifying,
        MigrationBatchStatus::RemediationRequired => {
            from == MigrationBatchStatus::Verifying
                && !matches!(kind, MigrationBatchKind::FinalArchive | MigrationBatchKind::Cutover)
        }
        MigrationBatchStatus::Remediating => {
            from == MigrationBatchStatus::RemediationRequired
                && !matches!(kind, MigrationBatchKind::FinalArchive | MigrationBatchKind::Cutover)
        }
        MigrationBatchStatus::ParallelRunning => {
            kind == MigrationBatchKind::InitialMigration && from == MigrationBatchStatus::Verified
        }
        MigrationBatchStatus::CutoverReady => {
            kind == MigrationBatchKind::Cutover && from == MigrationBatchStatus::Verified
        }
        MigrationBatchStatus::CutoverCommitted => {
            kind == MigrationBatchKind::Cutover && from == MigrationBatchStatus::CutoverReady
        }
        MigrationBatchStatus::Received => false,
    }
}

pub fn operation_transition_is_valid(from: MigrationOperationStatus, to: MigrationOperationStatus) -> bool {
    if from == to || from.is_terminal() {
        return false;
    }
    match to {
        MigrationOperationStatus::Running => matches!(
            from,
            MigrationOperationStatus::Pending | MigrationOperationStatus::Failed
        ),
        MigrationOperationStatus::Succeeded
        | MigrationOperationStatus::Failed
        | MigrationOperationStatus::Cancelled => from == MigrationOperationStatus::Running,
        MigrationOperationStatus::Skipped => from == MigrationOperationStatus::Pending,
        MigrationOperationStatus::Pending => false,
    }
}

pub fn object_successor_is_linear(
    current_version: Option<(u32, bool)>,
    next_version: u32,
    supersedes_current: bool,
) -> bool {
    match current_version {
        None => next_version == 1 && !supersedes_current,
        Some((version, _)) => next_version == version + 1 && supersedes_current,
    }
}

pub fn link_successor_is_linear(current_version: Option<u32>, next_version: u32, supersedes_current: bool) -> bool {
    match current_version {
        None => next_version == 1 && !supersedes_current,
        Some(version) => next_version == version + 1 && supersedes_current,
    }
}

pub fn post_commit_result_is_batch_verified(
    result: VerificationResult,
    all_documented_differences_accepted: bool,
) -> bool {
    match result {
        VerificationResult::Passed | VerificationResult::PassedWithRemediation => true,
        VerificationResult::DocumentedDifference => all_documented_differences_accepted,
        VerificationResult::Failed | VerificationResult::Unresolved => false,
    }
}

pub fn terminal_batch_blocks_chain(status: MigrationBatchStatus, terminal_effect: Option<TerminalChainEffect>) -> bool {
    if matches!(
        status,
        MigrationBatchStatus::RemediationRequired | MigrationBatchStatus::Remediating
    ) {
        return true;
    }
    if !matches!(
        status,
        MigrationBatchStatus::Failed | MigrationBatchStatus::Quarantined | MigrationBatchStatus::Cancelled
    ) {
        return false;
    }
    matches!(terminal_effect, None | Some(TerminalChainEffect::BlockingUnresolved))
}

/// Removes database-wide comparison ordering counters from client projections while preserving
/// the immutable stored evidence and its exact comparison identifiers, hashes, and scoped ordinals.
pub(crate) fn redact_internal_parallel_comparison_sequences(value: &Value) -> Value {
    fn redact(value: &mut Value) {
        match value {
            Value::Object(object) => {
                let internal_keys = object
                    .keys()
                    .filter(|key| {
                        key.as_str() == "comparison_sequence" || key.as_str().ends_with("_comparison_sequence")
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                for key in internal_keys {
                    object.remove(&key);
                }
                for nested in object.values_mut() {
                    redact(nested);
                }
            }
            Value::Array(values) => {
                for nested in values {
                    redact(nested);
                }
            }
            _ => {}
        }
    }

    let mut redacted = value.clone();
    redact(&mut redacted);
    redacted
}

fn canonical_json_string(value: &Value) -> String {
    match value {
        Value::Object(object) => {
            let mut entries = object.iter().collect::<Vec<_>>();
            entries.sort_by_key(|(left, _)| *left);
            let entries = entries
                .into_iter()
                .map(|(key, value)| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(key).expect("serializing a string key cannot fail"),
                        canonical_json_string(value)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{entries}}}")
        }
        Value::Array(values) => {
            let values = values.iter().map(canonical_json_string).collect::<Vec<_>>().join(",");
            format!("[{values}]")
        }
        _ => value.to_string(),
    }
}

pub fn dependency_input_sha256(value: &Value) -> String {
    hex::encode(Sha256::digest(canonical_json_string(value).as_bytes()))
}

pub fn inherited_mapping_requires_reapproval(
    approved_dependency_sha256: &str,
    current_dependency_sha256: &str,
) -> bool {
    approved_dependency_sha256 != current_dependency_sha256
}
