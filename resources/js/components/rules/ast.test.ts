import { describe, expect, it } from 'vitest';
import { buildAst, parseAstDraft, type JsonObject } from './ast';

describe('Rule editor', () => {
    const ast: JsonObject = {
        schema_version: 1,
        evaluator_version: 1,
        normalizer_version: 1,
        stage: 'review',
        condition: {
            all: [
                {
                    any: [
                        { field: 'source_channel', op: 'in', value: ['email', 'webhook'] },
                        { field: 'content_type', op: 'eq', value: 'application/pdf' },
                    ],
                },
                {
                    not: {
                        all: [
                            { field: 'reference_normalized', op: 'is_null' },
                            { field: 'prior_tag', op: 'eq', value: 'utilities', producer: 'a'.repeat(64) },
                        ],
                    },
                },
                { field: 'amount', op: 'lte', value: '-50000', currency: 'PHP' },
            ],
        },
        actions: [{ family: 'route_review', target_review_state: 'needs_review' }],
    };
    it('preserves mixed groups, previous versions, source metadata and exact money', () => {
        const parsed = parseAstDraft(ast);
        expect(parsed && buildAst(parsed).ast).toEqual(ast);
    });
    it('does not drop unsupported children or silently match empty groups', () => {
        expect(parseAstDraft({ ...ast, condition: { any: [] } })).toBeNull();
        expect(
            parseAstDraft({ ...ast, condition: { all: [ast.condition, { field: 'unknown', op: 'eq' }] } }),
        ).toBeNull();
    });
});
