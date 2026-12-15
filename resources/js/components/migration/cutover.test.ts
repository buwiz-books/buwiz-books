import { describe, expect, it } from 'vitest';
import {
    CUTOVER_CONFIRMATION_TEXT,
    archiveFileSupported,
    attestationFormMode,
    chainBatches,
    checklistRows,
    archiveMemberCompleteness,
    commitEligibility,
    currentArchiveAttestation,
    cutoverAttestationIdempotencyKey,
    cutoverBatchActorRole,
    latestFinalVerification,
    latestPassedFinalVerification,
    readyReportIdFromEvents,
    idempotencyKey,
    staleArchiveAttestations,
    terminalArchiveRecoveryConfirmationMatches,
    terminalArchiveRecoveryEvidence,
    terminalArchiveReplacementKeyScope,
    typedConfirmationMatches,
    type CutoverAttestation,
} from '@/components/migration/cutover';
import type {
    VerificationException,
    VerificationReportDetail,
    VerificationReportSummary,
} from '@/components/migration/migrationVerification';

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

const exception = (id: string, status = 'open'): VerificationException =>
    ({
        id,
        batch_id: 'batch',
        root_batch_id: 'root',
        verification_report_id: 'report',
        verification_report_sha256: 'report-hash',
        version: 1,
        resolution_evidence: null,
        closure_valid: false,
        linked_exact_evidence: { parallel_comparisons: [], verification_report: null },
        object_identity_id: null,
        migration_object_id: null,
        severity: 'critical',
        reason_code: 'final_archive_hash_set_mismatch',
        status,
        owner_explanation: 'terminal proof failed',
        control_total_id: null,
        object_source_type: null,
        object_source_identity_key: null,
        object_identity_basis: null,
        object_journal_group_key: null,
    }) as VerificationException;

const reportDetail = (id: string, exceptions: VerificationException[] = []): VerificationReportDetail => ({
    report: {
        ...report(id),
        input_snapshot_id: null,
        verifier_version: 'v',
        rules_version: 'r',
        summary: {},
    },
    corrective_remediation_eligibility: { create_allowed: false, recovery_required: false },
    control_totals: [],
    exceptions,
    acceptances: [],
});

const attestation = (overrides: Partial<CutoverAttestation>): CutoverAttestation => ({
    id: 'attestation',
    attestation_type: 'tax_bir_currency_signoff',
    bound_artifact_id: 'artifact-a',
    bound_verification_report_id: null,
    exact_evidence_sha256: 'hash-a',
    statement: 'signed',
    evidence_json: { archive_payload_sha256: 'payload-a', final_archive_verification_report_id: 'report-a' },
    signer_capability: 'owner',
    created_at: '2026-12-14',
    ...overrides,
});

const attestationDetail = (attestations: CutoverAttestation[]) => ({
    cutover_evidence: {
        final_archive_members: [],
        attestations,
        exception_resolutions: [],
        final_archive_supersessions: [],
    },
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

    it('chooses the newest passed final-cutover report even when a later rerun fails', () => {
        expect(
            latestPassedFinalVerification([
                report('passed', 'final_cutover_verification', 'passed'),
                report('failed', 'final_cutover_verification', 'failed'),
            ])?.id,
        ).toBe('passed');
        expect(latestPassedFinalVerification([report('failed', 'final_cutover_verification', 'failed')])).toBeNull();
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
    it('uses the newest failed report that still owns active critical terminal exceptions', () => {
        const first = report('first-failed', 'final_cutover_verification', 'failed');
        const second = report('second-failed', 'final_cutover_verification', 'failed');
        const selection = terminalArchiveRecoveryEvidence([first, second], {
            [first.id]: reportDetail(first.id, [exception('terminal-exception')]),
            [second.id]: reportDetail(second.id, []),
        });
        expect(selection?.report.id).toBe(first.id);
        expect(selection?.activeCriticalExceptions.map((row) => row.id)).toEqual(['terminal-exception']);
    });

    it('does not offer terminal recovery when repeated failure evidence has no active critical exception', () => {
        const failed = report('failed', 'final_cutover_verification', 'failed');
        expect(
            terminalArchiveRecoveryEvidence([failed], {
                [failed.id]: reportDetail(failed.id, [exception('closed-exception', 'resolved')]),
            }),
        ).toBeNull();
    });

    it('matches cutover signoffs only to the current artifact and applicable passed report evidence', () => {
        const stale = attestation({ id: 'stale', bound_artifact_id: 'artifact-a' });
        const current = attestation({
            id: 'current',
            bound_artifact_id: 'artifact-b',
            bound_verification_report_id: 'report-b',
            evidence_json: { archive_payload_sha256: 'payload-b', final_archive_verification_report_id: 'report-b' },
        });
        const detail = attestationDetail([stale, current]);
        expect(
            currentArchiveAttestation(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', ['report-b'])?.id,
        ).toBe('current');
        expect(
            currentArchiveAttestation(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', ['report-a']),
        ).toBeNull();
        expect(
            currentArchiveAttestation(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-a', ['report-b']),
        ).toBeNull();
        expect(
            currentArchiveAttestation(
                attestationDetail([{ ...current, bound_verification_report_id: null }]),
                'tax_bir_currency_signoff',
                'artifact-b',
                'payload-b',
                ['report-b'],
            ),
        ).toBeNull();
        expect(
            staleArchiveAttestations(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', ['report-b']).map(
                (row) => row.id,
            ),
        ).toEqual(['stale']);
    });

    it('requires cutoff signoffs to bind both the current artifact and exact passed report', () => {
        const current = attestation({
            attestation_type: 'cutoff_no_quickbooks_writes',
            bound_artifact_id: 'artifact-b',
            bound_verification_report_id: 'report-b',
            evidence_json: { archive_payload_sha256: 'payload-b', final_archive_verification_report_id: 'report-b' },
        });
        const detail = attestationDetail([current]);
        expect(
            currentArchiveAttestation(detail, 'cutoff_no_quickbooks_writes', 'artifact-b', 'payload-b', ['report-b'])
                ?.id,
        ).toBe('attestation');
        expect(
            currentArchiveAttestation(detail, 'cutoff_no_quickbooks_writes', 'artifact-b', 'payload-b', ['report-a']),
        ).toBeNull();
    });

    it('treats backend-valid structural signoffs without redundant report evidence as current', () => {
        const nonredundant = attestation({
            id: 'nonredundant-current',
            bound_artifact_id: 'artifact-b',
            bound_verification_report_id: 'report-b',
            evidence_json: { archive_payload_sha256: 'payload-b' },
        });
        const detail = attestationDetail([nonredundant]);

        expect(
            currentArchiveAttestation(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', ['report-b'])?.id,
        ).toBe('nonredundant-current');
        expect(
            staleArchiveAttestations(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', ['report-b']),
        ).toEqual([]);
    });

    it('fails closed when redundant report evidence contradicts structural binding', () => {
        const contradictory = attestation({
            id: 'contradictory-redundant-key',
            bound_artifact_id: 'artifact-b',
            bound_verification_report_id: 'report-b',
            evidence_json: { archive_payload_sha256: 'payload-b', final_archive_verification_report_id: 'report-c' },
        });
        const detail = attestationDetail([contradictory]);

        expect(
            currentArchiveAttestation(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', [
                'report-b',
                'report-c',
            ]),
        ).toBeNull();
        expect(
            staleArchiveAttestations(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', [
                'report-b',
                'report-c',
            ]).map((row) => row.id),
        ).toEqual(['contradictory-redundant-key']);
    });

    it('fails closed when redundant report evidence is malformed', () => {
        const malformed = attestation({
            id: 'malformed-redundant-key',
            bound_artifact_id: 'artifact-b',
            bound_verification_report_id: 'report-b',
            evidence_json: { archive_payload_sha256: 'payload-b', final_archive_verification_report_id: 42 },
        });
        const detail = attestationDetail([malformed]);

        expect(
            currentArchiveAttestation(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', ['report-b']),
        ).toBeNull();
        expect(
            staleArchiveAttestations(detail, 'tax_bir_currency_signoff', 'artifact-b', 'payload-b', ['report-b']).map(
                (row) => row.id,
            ),
        ).toEqual(['malformed-redundant-key']);
    });

    it('renders committed cutover attestations as read-only history instead of writable forms', () => {
        const legacyUnbound = attestation({
            id: 'legacy-unbound',
            attestation_type: 'bank_reconciliation_report_only_signoff',
            bound_verification_report_id: null,
        });
        const committedDetail = attestationDetail([legacyUnbound]);
        const current = currentArchiveAttestation(
            committedDetail,
            'bank_reconciliation_report_only_signoff',
            'artifact-b',
            'payload-b',
            ['report-b'],
        );
        expect(current).toBeNull();
        expect(
            attestationFormMode({
                hasCurrentAttestation: Boolean(current),
                isPostFlip: false,
                batchStatuses: ['cutover_committed'],
            }),
        ).toBe('read_only');
        expect(
            staleArchiveAttestations(
                committedDetail,
                'bank_reconciliation_report_only_signoff',
                'artifact-b',
                'payload-b',
                ['report-b'],
            ).map((row) => row.id),
        ).toEqual(['legacy-unbound']);
        expect(
            attestationFormMode({
                hasCurrentAttestation: false,
                isPostFlip: true,
                batchStatuses: ['verified'],
            }),
        ).toBe('read_only');
        expect(
            attestationFormMode({
                hasCurrentAttestation: true,
                isPostFlip: true,
                batchStatuses: ['cutover_committed'],
            }),
        ).toBe('signed');
        expect(
            attestationFormMode({
                hasCurrentAttestation: false,
                isPostFlip: false,
                batchStatuses: ['verifying'],
            }),
        ).toBe('form');
    });

    it('builds exact deterministic attestation idempotency keys without truncating report bindings', async () => {
        const input = {
            batchId: 'batch-current',
            attestationType: 'bank_reconciliation_report_only_signoff',
            statement: 'I reviewed the exact replacement evidence.',
            evidenceJson: {
                archive_payload_sha256: 'payload-current',
                final_archive_verification_report_id: 'd72239cb-ad02-4a8e-a114-cdfb8f3f55dc',
                reconciliation_evidence_basis: 'report_only_or_not_applicable_no_fabricated_matches',
            },
            boundArtifactId: 'artifact-current',
            boundReportId: 'd72239cb-ad02-4a8e-a114-cdfb8f3f55dc',
        };
        const key = await cutoverAttestationIdempotencyKey(input);
        expect(key).toBe(await cutoverAttestationIdempotencyKey(input));
        expect(key).toContain('artifact-current');
        expect(key.length).toBeLessThanOrEqual(256);
        expect(key).not.toContain('d72239cb-ad02-4a8e-a114-cdfb-19404d21-ff82-4606-b851-dd675f63cd9a');
        await expect(
            cutoverAttestationIdempotencyKey({
                ...input,
                boundReportId: 'd72239cb-ad02-4a8e-a114-cdfb99999999',
                evidenceJson: {
                    ...input.evidenceJson,
                    final_archive_verification_report_id: 'd72239cb-ad02-4a8e-a114-cdfb99999999',
                },
            }),
        ).resolves.not.toBe(key);
        await expect(cutoverAttestationIdempotencyKey({ ...input, statement: 'changed intent' })).resolves.not.toBe(
            key,
        );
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
            corrective_remediation_eligibility: { create_allowed: false, recovery_required: false },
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
        missingCurrentAttestations: [],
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
        [{ missingCurrentAttestations: ['tax/BIR/currency signoff'] }, 'requires fresh tax/BIR/currency signoff'],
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
