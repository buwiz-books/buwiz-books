import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { EvaluationCard } from '@/pages/Rules/Index';
import type { JsonValue } from '@/types/books';

function renderEvidence(output: JsonValue, outcome = 'no_match') {
    return renderToStaticMarkup(
        <EvaluationCard
            accounts={[]}
            parties={[]}
            simulation={{ input_rows_json: [{ ingestion_item_id: 'item', row: { description_normalized: 'fuel' } }] }}
            evaluation={{
                id: 'evaluation',
                rule_version_id: 'version',
                ingestion_item_id: 'item',
                outcome,
                output_json: output,
                version_number: 1,
                canonical_sha256: 'hash',
                row_index: 0,
                transaction_date: '2026-12-01',
                description: 'Fuel',
                amount: '25.00',
                currency_code: 'PHP',
                direction: 'outflow',
                ingestion_state: 'accepted',
                review_state: 'pending',
                commit_state: 'pending',
            }}
        />,
    );
}

describe('Saved simulation evidence', () => {
    it('distinguishes a comma inside a saved tag from a separator between tags', () => {
        const renderTags = (tags: string[]) =>
            renderEvidence({ effects: [{ action_family: 'add_tag', tags }] }, 'match');
        expect(renderTags(['fuel, diesel', 'oil'])).toContain('Would add tags &quot;fuel, diesel&quot;, oil');
        expect(renderTags(['fuel', 'diesel', 'oil'])).toContain('Would add tags fuel, diesel, oil');
    });

    it('names each missing input instead of reporting an ordinary condition mismatch', () => {
        const html = renderEvidence({ missing_inputs: ['prior_category', 'prior_party'] });
        expect(html).toContain('Missing inputs: prior category, prior party');
        expect(html).not.toContain('structured conditions did not match');
    });

    it('does not attribute absent source metadata to an earlier rule', () => {
        const html = renderEvidence({ missing_inputs: ['source_connection_id', 'content_type'] });
        expect(html).toContain('Missing inputs: source connection id, content type');
        expect(html).not.toContain('earlier stage');
    });

    it('keeps the ordinary explanation for old snapshots and empty evidence', () => {
        const snapshots: JsonValue[] = [{}, { missing_inputs: null }, { missing_inputs: [] }];
        for (const output of snapshots) {
            expect(renderEvidence(output)).toContain('structured conditions did not match');
        }
    });
});
