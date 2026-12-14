import { describe, expect, it } from 'vitest';
import {
    CUTOVER_CONFIRMATION_TEXT,
    archiveFileSupported,
    attestationSigned,
    chainBatches,
    checklistRows,
    archiveMemberCompleteness,
    commitEligibility,
    cutoverBatchActorRole,
    latestFinalVerification,
    readyReportIdFromEvents,
    idempotencyKey,
    terminalArchiveRecoveryConfirmationMatches,
    terminalArchiveReplacementKeyScope,
    typedConfirmationMatches,
} from '@/components/migration/cutover';
import type { VerificationReportDetail, VerificationReportSummary } from '@/components/migration/migrationVerification';

const batch = (id: string, root: string, kind: string, status = 'verified') => ({
    id,
    root_batch_id: root,
    batch_kind: kind,
    status,
    migration_mode: 'full_history',
    cutoff_date: '2026-12-31',
    source_snapshot_sha256: null,
});

const report = (id: string, type = 'final_cutover_verification', result = 'passed'): VerificationReportSummary => ({
    id,
    batch_id: 'batch',
    operation_id: null,
    verification_type: type,
    overall_result: result,
    critical_count: 0,
    blocking_count: 0,
    report_sha256: `${id}-hash`,
});

describe('cutover chain helpers', () => {
    it('selects root, final archive, and cutover batches only from the exact root chain', () => {
        const chain = chainBatches(
            [
                batch('root', 'root', 'initial_migration', 'parallel_running'),
                batch('archive', 'root', 'final_archive'),
                batch('cutover', 'root', 'cutover'),
                batch('other-cutover', 'other', 'cutover'),
            ],
            'root',
        );
        expect(chain.root?.id).toBe('root');
        expect(chain.finalArchive?.id).toBe('archive');
        expect(chain.cutover?.id).toBe('cutover');
    });

    it('keeps the directly opened root available when the limited batch list omits it', () => {
        const root = batch('root', 'root', 'initial_migration', 'parallel_running');
        expect(chainBatches([], 'root', root).root?.id).toBe('root');
    });

    it('uses exact authority evidence to choose the current archive among immutable replacements', () => {
        const batches = [
            batch('root', 'root', 'initial_migration', 'parallel_running'),
            batch('wrong-archive', 'root', 'final_archive', 'verifying'),
            batch('replacement-archive', 'root', 'final_archive', 'verifying'),
            batch('cutover', 'root', 'cutover'),
        ];
        expect(chainBatches(batches, 'root', undefined, 'replacement-archive').finalArchive?.id).toBe(
            'replacement-archive',
        );
        expect(chainBatches(batches, 'root', undefined, 'wrong-archive').finalArchive?.id).toBe('wrong-archive');
        expect(chainBatches(batches, 'root', undefined, null).finalArchive).toBeNull();
        expect(chainBatches(batches, 'root').finalArchive).toBeNull();
    });

    it('chooses the latest final-cutover verification report only', () => {
        expect(latestFinalVerification([report('pre', 'pre_commit_validation'), report('final')])?.id).toBe('final');
        expect(latestFinalVerification([report('post', 'post_commit_verification')])).toBeNull();
    });

    it('uses the exact evented report that transitioned the batch to cutover_ready', () => {
        expect(
            readyReportIdFromEvents([
                {
                    id: 'event',
                    event_type: 'status_transition',
                    previous_status: 'verified',
                    next_status: 'cutover_ready',
                    previous_terminal_chain_effect: null,
                    next_terminal_chain_effect: null,
                    verification_report_id: 'ready-report',
                    reason: null,
                    metadata: {},
                    actor_type: 'user',
                    actor_user_id: 1,
                    batch_version: 4,
                    created_at: '2026-12-14',
                },
            ]),
        ).toBe('ready-report');
    });
});

describe('cutover evidence helpers', () => {
    it('detects signed attestations by exact type', () => {
        const detail = {
            cutover_evidence: {
                final_archive_members: [],
                attestations: [
                    {
                        id: 'attestation',
                        attestation_type: 'tax_bir_currency_signoff',
                        bound_artifact_id: null,
                        bound_verification_report_id: null,
                        exact_evidence_sha256: 'hash',
                        statement: 'signed',
                        evidence_json: {},
                        signer_capability: 'owner',
                        created_at: '2026-12-14',
                    },
                ],
                exception_resolutions: [],
                final_archive_supersessions: [],
            },
        };
        expect(attestationSigned(detail, 'tax_bir_currency_signoff')).toBe(true);
        expect(attestationSigned(detail, 'cutoff_no_quickbooks_writes')).toBe(false);
    });

    it('maps backend control rows into checklist rows without inventing readiness', () => {
        const detail = {
            report: {
                ...report('report'),
                input_snapshot_id: null,
                verifier_version: 'v',
                rules_version: 'r',
                summary: {},
            },
            control_totals: [
                {
                    id: 'control',
                    report_kind: 'custom_control',
                    subject_type: 'batch',
                    subject_key: 'q4_parallel_proof',
                    measure: 'value',
                    period_start: null,
                    period_end: null,
                    currency_code: 'PHP',
                    accounting_basis: null,
                    expected_value: null,
                    actual_value: null,
                    delta_value: null,
                    expected_count: null,
                    actual_count: null,
                    count_delta: null,
                    canonical_comparison_sha256: 'control-hash',
                    tolerance_policy: { label: 'Q4 proof', detail: { qualifying_weeks: 4 } },
                    result: 'matched',
                },
            ],
            exceptions: [],
            acceptances: [],
        } satisfies VerificationReportDetail;
        expect(checklistRows(detail)).toEqual([
            {
                key: 'q4_parallel_proof',
                label: 'Q4 proof',
                result: 'matched',
                detail: { qualifying_weeks: 4 },
                hash: 'control-hash',
            },
        ]);
    });
});

describe('typed irreversible confirmation', () => {
    it('requires the exact confirmation text', () => {
        expect(typedConfirmationMatches(CUTOVER_CONFIRMATION_TEXT)).toBe(true);
        expect(typedConfirmationMatches(` ${CUTOVER_CONFIRMATION_TEXT} `)).toBe(true);
        expect(typedConfirmationMatches('make books authoritative')).toBe(false);
        expect(typedConfirmationMatches('yes')).toBe(false);
    });

    it('requires exact terminal archive replacement confirmation and stable intent scope inputs', () => {
        expect(terminalArchiveRecoveryConfirmationMatches('REPLACE TERMINAL ARCHIVE')).toBe(true);
        expect(terminalArchiveRecoveryConfirmationMatches('replace terminal archive')).toBe(false);
        const input = {
            rootBatchId: 'root',
            supersededBatchId: 'wrong-archive',
            filename: 'correct.zip',
            size: 123,
            lastModified: 456,
        };
        expect(terminalArchiveReplacementKeyScope(input)).toBe(terminalArchiveReplacementKeyScope({ ...input }));
        expect(terminalArchiveReplacementKeyScope(input)).not.toBe(
            terminalArchiveReplacementKeyScope({ ...input, filename: 'other.zip' }),
        );
    });

    it('allows exactly owner admin and accountant as batch actors', () => {
        expect(cutoverBatchActorRole('owner')).toBe(true);
        expect(cutoverBatchActorRole('admin')).toBe(true);
        expect(cutoverBatchActorRole('accountant')).toBe(true);
        expect(cutoverBatchActorRole('member')).toBe(false);
        expect(cutoverBatchActorRole(null)).toBe(false);
    });

    it('bounds generated idempotency keys by UTF-8 bytes without splitting Unicode sequences', () => {
        const key = idempotencyKey(`archive-${'😀'.repeat(200)}`);
        expect(new TextEncoder().encode(key).length).toBeLessThanOrEqual(256);
        expect(key).not.toContain('\ufffd');
        expect(key).toMatch(/[0-9a-f-]{36}$/);
    });

    it('supports only QuickBooks archive file extensions', () => {
        expect(archiveFileSupported('export.zip')).toBe(true);
        expect(archiveFileSupported('export.XLSX')).toBe(true);
        expect(archiveFileSupported('export.csv')).toBe(false);
        expect(archiveFileSupported('export.exe')).toBe(false);
    });
});

describe('commit eligibility', () => {
    const base = {
        canManage: true,
        ownerOrAccountant: true,
        batchStatus: 'cutover_ready',
        readyReportId: 'ready-report',
        report: report('ready-report'),
        reportDetailLoading: false,
        reportDetailError: null,
        evidenceLoading: false,
        evidenceError: null,
        archiveMemberCount: 3,
        isPostFlip: false,
    };

    it('is eligible only for exact ready state and exact passed report evidence', () => {
        expect(commitEligibility(base).eligible).toBe(true);
    });

    it.each([
        [{ batchStatus: 'verifying' }, 'not in exact cutover_ready'],
        [{ readyReportId: null }, 'exact verification report'],
        [{ report: report('other-report') }, 'exact verification report'],
        [{ report: report('ready-report', 'final_cutover_verification', 'unresolved') }, 'did not pass'],
        [{ evidenceLoading: true }, 'still loading'],
        [{ evidenceError: 'missing' }, 'unavailable'],
        [{ isPostFlip: true }, 'already committed'],
        [{ canManage: false }, 'migration management access'],
        [{ ownerOrAccountant: false }, 'Only an owner or accountant'],
        [{ archiveMemberCount: 0 }, 'member names, hashes, and completeness evidence'],
    ])('blocks unsafe commit state %#', (patch, message) => {
        const result = commitEligibility({ ...base, ...patch });
        expect(result.eligible).toBe(false);
        expect(result.reason).toContain(message);
    });

    it('extracts terminal archive schema completeness evidence without synthesis', () => {
        const member = {
            member_ordinal: 1,
            member_name: 'Journal.csv',
            sheet_name: null,
            byte_size: 264,
            content_sha256: 'content-hash',
            row_count: 2,
            canonical_headers_sha256: 'headers-hash',
            schema_status: 'valid',
            inferred_object_type: 'journal_entry',
            object_type_basis: 'member_context',
            created_at: '2026-12-14',
            evidence_json: {
                schema_validation: {
                    validation_detail: 'core schema valid',
                    matched_required_families: ['date', 'account'],
                    missing_required_families: [],
                    canonical_headers_preview: ['date', 'transaction_type'],
                },
            },
        };
        expect(archiveMemberCompleteness(member)).toEqual({
            validationDetail: 'core schema valid',
            matchedRequiredFamilies: ['date', 'account'],
            missingRequiredFamilies: [],
            canonicalHeadersPreview: ['date', 'transaction_type'],
        });
    });
});
