import { describe, expect, it } from 'vitest';
import {
    acceptanceScopePayload,
    bankRemediationCandidates,
    controlsByFamily,
    correctiveComparisonCandidates,
    correctiveDecisionMatches,
    exceptionMatches,
    exceptionResolutionEligibility,
    exceptionResolutionIdempotencyKey,
    journalRemediationCandidates,
    openExceptions,
    remediationEvidenceTargetLinks,
    utf8ByteLength,
} from '@/components/migration/migrationVerification';

describe('migration verification helpers', () => {
    it('builds exact acceptance scope payloads without synthetic fallback scopes', () => {
        expect(acceptanceScopePayload('entire', ['b'], ['a'])).toEqual({ scope: 'entire_exact_report' });
        expect(acceptanceScopePayload('exceptions', ['b', 'a'], [])).toEqual({ exception_ids: ['a', 'b'] });
        expect(acceptanceScopePayload('controls', [], ['b', 'a'])).toEqual({ control_total_ids: ['a', 'b'] });
        expect(acceptanceScopePayload('exceptions', [], [])).toBeNull();
    });

    it('groups control totals by backend report family in stable order', () => {
        const rows = controlsByFamily([
            control('2', 'trial_balance'),
            control('1', 'journal_count'),
            control('3', 'trial_balance'),
        ]);
        expect(rows.map(([family]) => family)).toEqual(['journal_count', 'trial_balance']);
        expect(rows[1][1].map((row) => row.id)).toEqual(['2', '3']);
    });

    it('uses only exact exception/object evidence for remediation candidates', () => {
        const controls = [
            control('c1', 'journal_count', { subject_type: 'journal_group', subject_key: 'T-1', result: 'unresolved' }),
            control('c2', 'journal_count', { subject_type: 'journal_group', subject_key: 'T-2', result: 'matched' }),
        ];
        expect(journalRemediationCandidates(controls)).toEqual(['T-1']);
        expect(
            journalRemediationCandidates(
                [],
                [
                    {
                        ...exception('e3', 'journal-id'),
                        reason_code: 'journal_effect_oracle_mismatch',
                        object_source_type: 'journal_entry',
                        object_journal_group_key: 'T-9',
                    },
                    {
                        ...exception('e3-missing-version', 'journal-missing-version-id'),
                        reason_code: 'journal_effect_oracle_mismatch',
                        object_source_type: 'journal_entry',
                        object_journal_group_key: 'T-missing-version',
                        migration_object_id: null,
                    },
                    {
                        ...exception('e4', 'closed-journal-id'),
                        reason_code: 'journal_effect_oracle_mismatch',
                        object_source_type: 'journal_entry',
                        object_journal_group_key: 'T-accepted',
                        status: 'accepted',
                    },
                ],
            ),
        ).toEqual(['T-9']);
        expect(
            journalRemediationCandidates(
                [
                    control('c3', 'journal_count', {
                        subject_type: 'journal_group',
                        subject_key: 'T-1',
                        result: 'matched',
                    }),
                ],
                [{ ...exception('e5', null), reason_code: 'journal_effect_oracle_mismatch' }],
            ),
        ).toEqual([]);
        expect(
            journalRemediationCandidates(
                [],
                [
                    {
                        ...exception('opening-1', 'opening-object-id'),
                        reason_code: 'journal_effect_oracle_mismatch',
                        object_source_type: 'opening_balance',
                        object_journal_group_key: 'opening-balances',
                    },
                    {
                        ...exception('opening-wrong-key', 'opening-object-id'),
                        reason_code: 'journal_effect_oracle_mismatch',
                        object_source_type: 'opening_balance',
                        object_journal_group_key: 'T-not-opening',
                    },
                ],
            ),
        ).toEqual(['opening-balances']);
        expect(
            journalRemediationCandidates(
                [],
                [
                    {
                        ...exception('journal-census', 'journal-census-id'),
                        reason_code: 'source_object_unresolved',
                        object_source_type: 'journal_entry',
                        object_journal_group_key: 'T-census',
                    },
                    {
                        ...exception('opening-census', 'opening-census-id'),
                        reason_code: 'source_object_unresolved',
                        object_source_type: 'opening_balance',
                        object_journal_group_key: 'opening-balances',
                    },
                ],
            ),
        ).toEqual([]);
        expect(
            journalRemediationCandidates(
                [
                    control('c-broken', 'journal_count', {
                        subject_type: 'journal_group',
                        subject_key: 'T-broken',
                        result: 'unresolved',
                    }),
                    control('c-healthy', 'journal_count', {
                        subject_type: 'journal_group',
                        subject_key: 'T-healthy',
                        result: 'matched',
                    }),
                ],
                [{ ...exception('e6', null), reason_code: 'journal_sum_mismatch' }],
            ),
        ).toEqual(['T-broken']);
        expect(
            bankRemediationCandidates([
                {
                    ...exception('e1', 'bank-id'),
                    reason_code: 'bank_lineage_unresolved',
                    object_source_type: 'bank_transaction',
                },
                {
                    ...exception('bank-missing-version', 'bank-missing-version-id'),
                    reason_code: 'bank_lineage_unresolved',
                    object_source_type: 'bank_transaction',
                    migration_object_id: null,
                },
                {
                    ...exception('e2', 'journal-id'),
                    reason_code: 'journal_effect_oracle_mismatch',
                    object_source_type: 'journal_entry',
                },
                {
                    ...exception('e3', 'accepted-bank-id'),
                    reason_code: 'bank_lineage_unresolved',
                    object_source_type: 'bank_transaction',
                    status: 'accepted',
                },
                {
                    ...exception('e4', 'quarantined-bank-id'),
                    reason_code: 'source_object_unresolved',
                    object_source_type: 'bank_transaction',
                },
            ]),
        ).toEqual(['bank-id']);
        expect(
            bankRemediationCandidates([
                {
                    ...exception('e4', 'bank-identity-201'),
                    reason_code: 'bank_usage_link_oracle_mismatch',
                    object_source_type: 'bank_transaction',
                },
            ]),
        ).toEqual(['bank-identity-201']);
        expect(
            bankRemediationCandidates([
                { ...exception('e5', 'bank-id'), reason_code: 'bank_lineage_unresolved' },
                {
                    ...exception('e6', 'bank-census-id'),
                    reason_code: 'source_object_unresolved',
                    object_source_type: 'bank_transaction',
                },
            ]),
        ).toEqual([]);
    });

    it('filters exceptions without treating negative sentinel evidence as status', () => {
        const row = exception('e1', null);
        expect(exceptionMatches(row, 'critical', 'open', 'count')).toBe(true);
        expect(exceptionMatches(row, 'warning', 'open', 'count')).toBe(false);
        expect(exceptionMatches(row, 'critical', 'accepted', 'count')).toBe(false);
        expect(openExceptions([row, { ...row, id: 'e2', status: 'accepted' }])).toEqual([row]);
    });

    it('shows corrective mapping lineage without widening to original application ownership', () => {
        const operations = [
            operation('op-apply', 'apply_corrective_mapping'),
            operation('op-reference', 'apply_reference_data'),
        ];
        const corrective = targetLink('link-corrective', {
            operation_id: 'op-apply',
            approved_mapping_decision_id: 'decision-1',
            approved_mapping_version: 3,
            approved_mapping_sha256: 'approved-hash',
            approved_mapping_dependency_sha256: 'dependency-hash',
        });
        const originalApplication = targetLink('link-original', {
            operation_id: 'op-reference',
            approved_mapping_decision_id: 'decision-original',
        });
        const unaffiliatedMapping = targetLink('link-unaffiliated', {
            operation_id: null,
            approved_mapping_decision_id: 'decision-unaffiliated',
        });
        const reversal = targetLink('link-reversal', {
            link_role: 'reversal_of_migration',
            operation_id: 'op-reference',
        });
        expect(
            remediationEvidenceTargetLinks(
                [corrective, originalApplication, unaffiliatedMapping, reversal],
                operations,
            ),
        ).toEqual([corrective, reversal]);
    });

    it('matches corrective decisions only by exact parent and report binding', () => {
        const diff = {
            decision_evidence: {
                corrective_remediation: {
                    parent_batch_id: 'parent',
                    remediates_verification_report_id: 'report',
                },
            },
        };
        expect(correctiveDecisionMatches(diff, 'parent', 'report')).toBe(true);
        expect(correctiveDecisionMatches(diff, 'other', 'report')).toBe(false);
        expect(correctiveDecisionMatches({}, 'parent', 'report')).toBe(false);
    });

    it('gates exception recovery on exact projected version, role, status, and evidence class', () => {
        const base = { ...exception('recoverable', null), reason_code: 'journal_sum_mismatch' };
        expect(exceptionResolutionEligibility(base, 'accepted', true, true).eligible).toBe(true);
        expect(exceptionResolutionEligibility(base, 'accepted', true, false).eligible).toBe(false);
        expect(exceptionResolutionEligibility({ ...base, status: 'accepted' }, 'accepted', true, true).eligible).toBe(
            false,
        );
        expect(exceptionResolutionEligibility({ ...base, version: 0 }, 'accepted', true, true).eligible).toBe(false);
        expect(
            exceptionResolutionEligibility({ ...base, reason_code: 'source_object_unresolved' }, 'accepted', true, true)
                .eligible,
        ).toBe(false);
    });

    it('requires linked parallel evidence for manual resolution but never treats acknowledgment as closure', () => {
        const base = exception('parallel', null);
        expect(exceptionResolutionEligibility(base, 'resolved', true, true).eligible).toBe(false);
        const parallel = {
            ...base,
            linked_exact_evidence: {
                ...base.linked_exact_evidence,
                parallel_comparisons: [
                    {
                        comparison_id: 'comparison',
                        canonical_comparison_sha256: 'hash',
                        root_chain_sequence: 1,
                        comparison_period_start: '2026-11-01',
                        comparison_period_end: '2026-11-07',
                        currency_code: 'PHP',
                        financial_account_id: null,
                        drift_classification: 'source_change',
                    },
                ],
            },
        };
        expect(exceptionResolutionEligibility(parallel, 'resolved', true, true).eligible).toBe(true);
        expect(
            exceptionResolutionEligibility({ ...parallel, status: 'acknowledged' }, 'acknowledged', true, true)
                .eligible,
        ).toBe(false);
    });

    it('selects only later non-original root-chain comparison evidence for resolution', () => {
        const base = {
            ...exception('parallel', null),
            linked_exact_evidence: {
                verification_report: null,
                parallel_comparisons: [
                    {
                        comparison_id: 'original',
                        canonical_comparison_sha256: 'original-hash',
                        root_chain_sequence: 2,
                        comparison_period_start: '2026-11-01',
                        comparison_period_end: '2026-11-07',
                        currency_code: 'PHP',
                        financial_account_id: null,
                        drift_classification: 'source_change',
                    },
                ],
            },
        };
        const candidate = (id: string, rootChainSequence: number) => ({
            id,
            comparison_period_start: '2026-11-01',
            comparison_period_end: '2026-11-07',
            currency_code: 'PHP',
            financial_account_id: null,
            comparison_epoch: 1,
            root_chain_sequence: rootChainSequence,
            drift_classification: 'none',
            canonical_comparison_sha256: `${id}-hash`,
            exception_count: 0,
        });
        expect(
            correctiveComparisonCandidates(base, [
                candidate('earlier', 1),
                candidate('original', 3),
                candidate('same-position', 2),
                { ...candidate('wrong-window', 4), comparison_period_end: '2026-11-30' },
                { ...candidate('drifted-later', 5), drift_classification: 'source_change' },
                { ...candidate('unresolved-later', 6), drift_classification: 'unresolved' },
                candidate('later', 3),
                candidate('latest', 7),
            ]).map((row) => row.id),
        ).toEqual(['later', 'latest']);
    });

    it('builds deterministic exception recovery idempotency keys for unchanged user intent', async () => {
        const input = {
            exceptionId: 'exception-1',
            action: 'accepted' as const,
            exactExceptionVersion: 3,
            reason: 'Exact signed reason',
            evidenceJson: { outer: { b: 2, a: 1 }, z: true },
        };
        const reordered = {
            ...input,
            evidenceJson: { z: true, outer: { a: 1, b: 2 } },
        };
        const key = await exceptionResolutionIdempotencyKey(input);
        expect(key).toBe(await exceptionResolutionIdempotencyKey(reordered));
        expect(key.length).toBeLessThanOrEqual(256);
        expect(key).toContain('exception-resolution-exception-1-accepted-');
        expect(key).not.toBe(
            await exceptionResolutionIdempotencyKey({ ...input, reason: 'Changed exact signed reason' }),
        );
        expect(key).not.toBe(await exceptionResolutionIdempotencyKey({ ...input, exactExceptionVersion: 4 }));
    });

    it('counts exception recovery reason limits in UTF-8 bytes', () => {
        expect(utf8ByteLength('abc')).toBe(3);
        expect(utf8ByteLength('😀')).toBe(4);
        expect(utf8ByteLength('😀'.repeat(1024))).toBe(4096);
        expect(utf8ByteLength('😀'.repeat(1025))).toBe(4100);
    });
});

function operation(id: string, operation_type: string) {
    return {
        id,
        operation_key: operation_type,
        operation_type,
        status: 'succeeded',
        attempt_count: 1,
        failure_reason: null,
        request_sha256: 'request-hash',
        result_sha256: 'result-hash',
        created_at: '2026-12-13T00:00:00Z',
        updated_at: '2026-12-13T00:00:00Z',
    };
}

function targetLink(id: string, overrides: Record<string, unknown> = {}) {
    return {
        id,
        object_identity_id: `${id}-identity`,
        migration_object_id: `${id}-object`,
        link_kind: 'ownership',
        target_type: 'account',
        link_role: 'primary',
        link_version: 1,
        supersedes_link_id: null,
        journal_header_id: null,
        ingestion_item_id: null,
        migration_exception_id: null,
        target_hash_sha256: null,
        target_version: null,
        action: 'reused_existing',
        assertion_state: 'linked',
        reason: null,
        approved_mapping_decision_id: null,
        approved_mapping_version: null,
        approved_mapping_sha256: null,
        approved_mapping_dependency_sha256: null,
        operation_id: null,
        created_at: '2026-12-13T00:00:00Z',
        ...overrides,
    };
}

function control(id: string, report_kind: string, overrides: Record<string, unknown> = {}) {
    return {
        id,
        report_kind,
        subject_type: 'batch',
        subject_key: 'batch',
        measure: 'count',
        period_start: null,
        period_end: null,
        currency_code: 'PHP',
        accounting_basis: null,
        expected_value: '1.00000000',
        actual_value: '1.00000000',
        delta_value: '0.00000000',
        expected_count: 1,
        actual_count: 1,
        count_delta: 0,
        canonical_comparison_sha256: 'hash',
        tolerance_policy: {},
        result: 'matched',
        ...overrides,
    };
}

function exception(id: string, objectIdentityId: string | null) {
    return {
        id,
        batch_id: 'batch',
        root_batch_id: 'root-batch',
        verification_report_id: 'report',
        verification_report_sha256: 'report-hash',
        version: 1,
        resolution_evidence: null,
        linked_exact_evidence: {
            parallel_comparisons: [],
            verification_report: {
                verification_report_id: 'report',
                report_sha256: 'report-hash',
            },
        },
        control_total_id: null,
        object_identity_id: objectIdentityId,
        migration_object_id: objectIdentityId === null ? null : `${objectIdentityId}-version`,
        severity: 'critical',
        reason_code: 'count_mismatch',
        status: 'open',
        owner_explanation: 'count mismatch evidence',
        object_source_type: null,
        object_source_identity_key: null,
        object_identity_basis: null,
        object_journal_group_key: null,
    };
}
