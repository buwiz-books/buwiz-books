import { describe, expect, it } from 'vitest';
import {
    buildInitialCommitApprovalPayload,
    canSubmitInitialCommit,
    INITIAL_COMMIT_OPERATION_ORDER,
    initialCommitActionLabel,
    initialCommitTone,
    isInitialCommitCompleted,
    isInitialCommitStepCompleted,
    operationLabel,
    type InitialCommitPreview,
} from './initialCommit';

function makePreview(overrides: Partial<InitialCommitPreview> = {}): InitialCommitPreview {
    return {
        batch_id: '11111111-1111-4111-8111-111111111111',
        batch_kind: 'initial_migration',
        batch_status: 'ready_for_commit',
        batch_version: 5,
        pre_commit_verification_report_id: '22222222-2222-4222-8222-222222222222',
        pre_commit_verification_result: 'pass',
        can_commit: true,
        resumable: false,
        blocking_reason: null,
        reference_object_count: 14,
        journal_object_count: 32,
        bank_object_count: 18,
        completed_operations: [],
        approval_hash: 'a'.repeat(64),
        ...overrides,
    };
}

describe('initialCommit helpers', () => {
    it('classifies committed and post-commit statuses as completed', () => {
        for (const status of [
            'committed',
            'verifying',
            'verified',
            'remediation_required',
            'remediating',
            'parallel_running',
            'cutover_ready',
            'cutover_completed',
        ]) {
            expect(isInitialCommitCompleted(status)).toBe(true);
            expect(initialCommitTone(makePreview({ batch_status: status, can_commit: false }))).toBe('completed');
        }

        for (const status of ['received', 'mapping_review', 'validating', 'ready_for_commit', 'committing', 'failed']) {
            expect(isInitialCommitCompleted(status)).toBe(false);
        }
    });

    it('derives tone and action label for ready, resumable, and blocked states', () => {
        const ready = makePreview();
        expect(initialCommitTone(ready)).toBe('ready');
        expect(initialCommitActionLabel(ready)).toBe('Approve and commit initial migration');

        const resumable = makePreview({
            batch_status: 'committing',
            resumable: true,
            completed_operations: ['apply_reference_data'],
        });
        expect(initialCommitTone(resumable)).toBe('resumable');
        expect(initialCommitActionLabel(resumable)).toBe('Resume initial commit');
        expect(isInitialCommitStepCompleted(resumable, 'apply_reference_data')).toBe(true);
        expect(isInitialCommitStepCompleted(resumable, 'commit_journal_history')).toBe(false);
        expect(isInitialCommitStepCompleted(resumable, 'stage_bank_transactions')).toBe(false);

        const blocked = makePreview({
            batch_status: 'mapping_review',
            can_commit: false,
            blocking_reason: 'Run pre-commit validation first.',
            approval_hash: null,
            pre_commit_verification_report_id: null,
        });
        expect(initialCommitTone(blocked)).toBe('blocked');
    });

    it('enforces explicit approval, permissions, and deterministic binding before submission', () => {
        const preview = makePreview();
        expect(
            canSubmitInitialCommit({
                canManage: true,
                preview,
                explicitApproval: true,
                submitting: false,
                loading: false,
            }),
        ).toBe(true);

        expect(
            canSubmitInitialCommit({
                canManage: false,
                preview,
                explicitApproval: true,
                submitting: false,
                loading: false,
            }),
        ).toBe(false);

        expect(
            canSubmitInitialCommit({
                canManage: true,
                preview,
                explicitApproval: false,
                submitting: false,
                loading: false,
            }),
        ).toBe(false);

        expect(
            canSubmitInitialCommit({
                canManage: true,
                preview: makePreview({ approval_hash: null }),
                explicitApproval: true,
                submitting: false,
                loading: false,
            }),
        ).toBe(false);

        expect(
            canSubmitInitialCommit({
                canManage: true,
                preview: makePreview({ can_commit: false }),
                explicitApproval: true,
                submitting: false,
                loading: false,
            }),
        ).toBe(false);
    });

    it('builds trimmed approval payloads and rejects missing approval evidence', () => {
        const preview = makePreview();
        expect(buildInitialCommitApprovalPayload(preview, true, '  Reviewed QBO trial balance  ')).toEqual({
            pre_commit_verification_report_id: preview.pre_commit_verification_report_id,
            approval_hash: preview.approval_hash,
            explicit_approval: true,
            approval_note: 'Reviewed QBO trial balance',
        });

        expect(buildInitialCommitApprovalPayload(preview, true, '   ')).toEqual({
            pre_commit_verification_report_id: preview.pre_commit_verification_report_id,
            approval_hash: preview.approval_hash,
            explicit_approval: true,
            approval_note: null,
        });

        expect(buildInitialCommitApprovalPayload(preview, false, 'note')).toBeNull();
        expect(buildInitialCommitApprovalPayload(makePreview({ approval_hash: null }), true, 'note')).toBeNull();
    });

    it('formats underscored backend operation types for display', () => {
        expect(INITIAL_COMMIT_OPERATION_ORDER).toEqual([
            'apply_reference_data',
            'commit_journal_history',
            'stage_bank_transactions',
        ]);
        expect(operationLabel('apply_reference_data')).toBe('Apply reference data');
        expect(operationLabel('commit_journal_history')).toBe('Commit journal history');
        expect(operationLabel('stage_bank_transactions')).toBe('Stage bank transactions');
        expect(operationLabel('custom_step')).toBe('custom step');
    });
});
