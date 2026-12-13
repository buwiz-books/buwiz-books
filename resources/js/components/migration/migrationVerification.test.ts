import { describe, expect, it } from 'vitest';
import {
    acceptanceScopePayload,
    bankRemediationCandidates,
    controlsByFamily,
    correctiveDecisionMatches,
    exceptionMatches,
    journalRemediationCandidates,
    openExceptions,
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
                        object_source_type: 'journal_entry',
                        object_journal_group_key: 'T-9',
                    },
                    {
                        ...exception('e4', 'closed-journal-id'),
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
                { ...exception('e1', 'bank-id'), object_source_type: 'bank_transaction' },
                { ...exception('e2', 'journal-id'), object_source_type: 'journal_entry' },
                { ...exception('e3', 'accepted-bank-id'), object_source_type: 'bank_transaction', status: 'accepted' },
            ]),
        ).toEqual(['bank-id']);
        expect(
            bankRemediationCandidates([
                { ...exception('e4', 'bank-identity-201'), object_source_type: 'bank_transaction' },
            ]),
        ).toEqual(['bank-identity-201']);
        expect(bankRemediationCandidates([exception('e5', 'bank-id')])).toEqual([]);
    });

    it('filters exceptions without treating negative sentinel evidence as status', () => {
        const row = exception('e1', null);
        expect(exceptionMatches(row, 'critical', 'open', 'count')).toBe(true);
        expect(exceptionMatches(row, 'warning', 'open', 'count')).toBe(false);
        expect(exceptionMatches(row, 'critical', 'accepted', 'count')).toBe(false);
        expect(openExceptions([row, { ...row, id: 'e2', status: 'accepted' }])).toEqual([row]);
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
});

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
        control_total_id: null,
        object_identity_id: objectIdentityId,
        migration_object_id: null,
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
