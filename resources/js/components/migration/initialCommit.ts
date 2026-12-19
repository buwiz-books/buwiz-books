export interface InitialCommitPreview {
    batch_id: string;
    batch_kind: string;
    batch_status: string;
    batch_version: number;
    pre_commit_verification_report_id: string | null;
    pre_commit_verification_result: string | null;
    can_commit: boolean;
    resumable: boolean;
    blocking_reason: string | null;
    reference_object_count: number;
    journal_object_count: number;
    bank_object_count: number;
    completed_operations: string[];
    approval_hash: string | null;
}

export interface InitialCommitApprovalRequest {
    pre_commit_verification_report_id: string;
    approval_hash: string;
    explicit_approval: boolean;
    approval_note: string | null;
}

export interface InitialCommitReferenceDataSummary {
    batch_id: string;
    operation_id: string;
    status: string;
    idempotent_replay: boolean;
    created_count: number;
    reused_existing_count: number;
    target_link_count: number;
}

export interface InitialCommitJournalHistorySummary {
    batch_id: string;
    operation_id: string;
    status: string;
    idempotent_replay: boolean;
    journal_count: number;
    posted_count: number;
    voided_count: number;
    reversal_count: number;
    line_count: number;
    target_link_count: number;
    archived_journal_object_count: number;
}

export interface InitialCommitBankStagingSummary {
    batch_id: string;
    operation_id: string;
    status: string;
    idempotent_replay: boolean;
    envelope_count: number;
    item_count: number;
    target_link_count: number;
}

export interface InitialCommitResult {
    batch_id: string;
    batch_status: string;
    pre_commit_verification_report_id: string;
    approval_hash: string;
    idempotent_replay: boolean;
    resumed: boolean;
    reference_data: InitialCommitReferenceDataSummary;
    journal_history: InitialCommitJournalHistorySummary;
    bank_staging: InitialCommitBankStagingSummary;
}

const COMMITTED_OR_LATER_STATUSES = new Set([
    'committed',
    'verifying',
    'verified',
    'remediation_required',
    'remediating',
    'parallel_running',
    'cutover_ready',
    'cutover_completed',
]);

export const INITIAL_COMMIT_OPERATION_ORDER = [
    'apply_reference_data',
    'commit_journal_history',
    'stage_bank_transactions',
] as const;

export function isInitialCommitCompleted(status: string): boolean {
    return COMMITTED_OR_LATER_STATUSES.has(status);
}

export function isInitialCommitStepCompleted(preview: InitialCommitPreview, operationType: string): boolean {
    if (isInitialCommitCompleted(preview.batch_status)) {
        return true;
    }
    return preview.completed_operations.includes(operationType);
}

export type InitialCommitTone = 'completed' | 'resumable' | 'ready' | 'blocked';

export function initialCommitTone(preview: InitialCommitPreview): InitialCommitTone {
    if (isInitialCommitCompleted(preview.batch_status)) {
        return 'completed';
    }
    if (preview.can_commit && preview.resumable) {
        return 'resumable';
    }
    if (preview.can_commit) {
        return 'ready';
    }
    return 'blocked';
}

export function initialCommitActionLabel(preview: InitialCommitPreview): string {
    return preview.resumable ? 'Resume initial commit' : 'Approve and commit initial migration';
}

export function operationLabel(operationKey: string): string {
    switch (operationKey) {
        case 'apply_reference_data':
            return 'Apply reference data';
        case 'commit_journal_history':
            return 'Commit journal history';
        case 'stage_bank_transactions':
            return 'Stage bank transactions';
        default:
            return operationKey.replaceAll('-', ' ').replaceAll('_', ' ');
    }
}

export function canSubmitInitialCommit(args: {
    canManage: boolean;
    preview: InitialCommitPreview | null;
    explicitApproval: boolean;
    submitting: boolean;
    loading: boolean;
}): boolean {
    const { canManage, preview, explicitApproval, submitting, loading } = args;
    if (!canManage || !preview || !explicitApproval || submitting || loading) {
        return false;
    }
    if (!preview.can_commit) {
        return false;
    }
    return Boolean(preview.pre_commit_verification_report_id?.trim() && preview.approval_hash?.trim());
}

export function buildInitialCommitApprovalPayload(
    preview: InitialCommitPreview,
    explicitApproval: boolean,
    approvalNote: string,
): InitialCommitApprovalRequest | null {
    const reportId = preview.pre_commit_verification_report_id?.trim();
    const approvalHash = preview.approval_hash?.trim();
    if (!explicitApproval || !reportId || !approvalHash) {
        return null;
    }
    const trimmedNote = approvalNote.trim();
    return {
        pre_commit_verification_report_id: reportId,
        approval_hash: approvalHash,
        explicit_approval: true,
        approval_note: trimmedNote.length > 0 ? trimmedNote : null,
    };
}
