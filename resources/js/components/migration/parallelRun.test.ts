import { describe, expect, it } from 'vitest';
import {
    agingSummary,
    coverageAssessment,
    decimalControlSummary,
    driftLabel,
    effectiveDriftState,
    exactCountDelta,
    parallelAuthorityActive,
    parallelAuthorityPostFlip,
    rowHashSummary,
} from './parallelRun';

const completeCoverage = {
    object_families: {
        complete: true,
        required_transaction_object_types: ['journal_entry', 'bank_transaction'],
        recognized_object_types: ['journal_entry', 'bank_transaction'],
        missing_transaction_object_types: [],
        member_metadata_present: true,
        member_metadata_complete: true,
        declared_member_count: 2,
        invalid_core_schema_member_count: 0,
    },
    watermark: {
        complete: true,
        window_count: 4,
        gap_count: 0,
        overlap_count: 0,
        first_window_start: '2026-11-01',
        latest_window_end: '2026-11-28',
    },
};

describe('parallel run comparison evidence helpers', () => {
    it('keeps a clean none classification only when coverage is machine-complete', () => {
        const canonical = { coverage_completeness: completeCoverage, drift: { oracle_or_evidence_problems: [] } };
        expect(coverageAssessment(canonical).state).toBe('complete');
        expect(effectiveDriftState('none', canonical)).toBe('none');
        expect(driftLabel(effectiveDriftState('none', canonical))).toBe('No drift proven');
    });

    it('never renders none as clean when coverage is incomplete', () => {
        const canonical = {
            coverage_completeness: {
                object_families: {
                    ...completeCoverage.object_families,
                    complete: false,
                    missing_transaction_object_types: ['bank_transaction'],
                },
                watermark: completeCoverage.watermark,
            },
            drift: { oracle_or_evidence_problems: ['missing core transaction coverage'] },
        };
        expect(coverageAssessment(canonical).state).toBe('incomplete');
        expect(coverageAssessment(canonical).missingTransactionObjectTypes).toEqual(['bank_transaction']);
        expect(effectiveDriftState('none', canonical)).toBe('coverage_incomplete');
    });

    it('treats absent machine coverage as unknown unresolved evidence', () => {
        expect(coverageAssessment({}).state).toBe('unknown');
        expect(effectiveDriftState('none', {})).toBe('coverage_unknown');
        expect(effectiveDriftState('unexpected-value', completeCoverage)).toBe('unknown');
    });

    it('renders exact decimal control strings without numeric coercion', () => {
        expect(
            decimalControlSummary({
                expected: '0.00000001',
                actual: '100.12345678',
                delta: '100.12345677',
                result: 'documented_difference',
            }),
        ).toEqual({
            expected: '0.00000001',
            actual: '100.12345678',
            delta: '100.12345677',
            result: 'documented_difference',
        });
        expect(exactCountDelta(0)).toBe('0');
        expect(exactCountDelta(null)).toBe('Not evaluable');
    });

    it('detects the exact hard-read-only shadow authority tuple', () => {
        expect(
            parallelAuthorityActive({
                current_authoritative_system: 'quickbooks_online',
                migration_interaction_mode: 'quickbooks_authoritative_shadow',
                parallel_run_write_policy: 'hard_read_only',
                comparison_epoch: 1,
            }),
        ).toBe(true);
        expect(
            parallelAuthorityActive({
                current_authoritative_system: 'quickbooks_online',
                migration_interaction_mode: 'quickbooks_authoritative_shadow',
                parallel_run_write_policy: 'drift_allowed',
                comparison_epoch: 1,
            }),
        ).toBe(false);
    });

    it('detects the exact post-flip Books-authoritative tuple', () => {
        expect(
            parallelAuthorityPostFlip({
                current_authoritative_system: 'books',
                migration_interaction_mode: 'books_authoritative',
                parallel_run_write_policy: null,
                comparison_epoch: 2,
            }),
        ).toBe(true);
        expect(
            parallelAuthorityPostFlip({
                current_authoritative_system: 'quickbooks_online',
                migration_interaction_mode: 'cutover_frozen',
                parallel_run_write_policy: 'hard_read_only',
                comparison_epoch: 1,
            }),
        ).toBe(false);
    });

    it('extracts hash-only and aging evidence truthfully', () => {
        const canonical = {
            row_hash_evidence: {
                unchanged_count: 3,
                missing_count: 1,
                new_count: 1,
                ordering_instability: false,
                missing_rows_auto_removed: false,
                changed_objects_semantics: 'missing-plus-new candidates',
            },
            unresolved_exception_aging: {
                open_count: 2,
                acknowledged_count: 1,
                oldest_open_created_at: '2026-11-08 10:00:00+00',
                basis: 'root-chain unresolved migration exceptions',
            },
        };
        expect(rowHashSummary(canonical)).toMatchObject({
            unchangedCount: 3,
            missingCount: 1,
            newCount: 1,
            missingRowsAutoRemoved: false,
        });
        expect(agingSummary(canonical)).toEqual({
            openCount: 2,
            acknowledgedCount: 1,
            oldestOpenCreatedAt: '2026-11-08 10:00:00+00',
            agingBasis: 'root-chain unresolved migration exceptions',
        });
    });
});
