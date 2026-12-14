import { describe, expect, it } from 'vitest';
import {
    blankPredicate,
    buildAst,
    changeJoin,
    changeOperator,
    conditionDepth,
    parseAstDraft,
    type JsonObject,
} from './ast';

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
    it.each(['description_normalized', 'reference_normalized', 'strong_reference', 'prior_tag'])(
        'preserves individual %s list values and tags containing commas',
        (field) => {
            const rule = {
                ...ast,
                stage: 'enrich',
                condition: { all: [{ field, op: 'in', value: ['fuel, diesel', 'oil'] }] },
                actions: [{ family: 'add_tag', tags: ['fuel, diesel', 'a,b,c'] }],
            };
            const draft = parseAstDraft(rule);
            expect(draft && buildAst(draft).ast).toEqual(rule);
        },
    );
    it('keeps a comma-containing single value intact when changing comparisons', () => {
        const scalar = { ...blankPredicate(), field: 'description_normalized', value: 'fuel, diesel' };
        const list = changeOperator(scalar, 'in');
        expect(list.values).toEqual(['fuel, diesel']);
        expect(changeOperator(list, 'eq').value).toBe(scalar.value);
    });
    it('restores every list item when switching back to is one of', () => {
        const list = { ...blankPredicate(), field: 'reference_normalized', op: 'in', values: ['fuel, diesel', 'oil'] };
        const single = changeOperator(list, 'eq');
        expect(single.value).toBe('fuel, diesel');
        const restored = changeOperator(changeOperator(single, 'is_null'), 'in');
        expect(restored.values).toEqual(list.values);
        expect(changeOperator({ ...single, value: 'gas' }, 'in').values).toEqual(['gas', 'oil']);
        expect(changeOperator({ ...single, value: 'oil' }, 'in').values).toEqual(['oil']);
        expect(changeOperator({ ...single, value: '' }, 'in').values).toEqual(['oil']);
    });
    it('can undo negation without growing the group or changing a pinned rule hash', () => {
        const group = parseAstDraft(ast)!.condition;
        if (!('join' in group)) throw new Error('Expected an AND group');
        const inverted = changeJoin(group, 'not');
        expect(conditionDepth(inverted)).toBe(conditionDepth(group) + 1);
        expect(changeJoin(inverted, 'all')).toEqual(group);
    });
    it('keeps a nested OR intact when the parent changes from NOT to AND and back', () => {
        const draft = parseAstDraft(ast)!;
        if (!('join' in draft.condition)) throw new Error('Expected an AND group');
        const inner = draft.condition.children[0];
        if (!('join' in inner)) throw new Error('Expected an OR group');
        const inverted = changeJoin(inner, 'not');
        const all = changeJoin(inverted, 'all');
        expect(all.children).toEqual(inverted.children);
        const restored = changeJoin(all, 'not');
        const original = buildAst({ ...draft, condition: inner }).ast!;
        expect(buildAst({ ...draft, condition: restored }).ast?.condition).toEqual({
            not: { all: [original.condition] },
        });
    });
    it('does not drop unsupported children or silently match empty groups', () => {
        expect(parseAstDraft({ ...ast, condition: { any: [] } })).toBeNull();
        expect(
            parseAstDraft({ ...ast, condition: { all: [ast.condition, { field: 'unknown', op: 'eq' }] } }),
        ).toBeNull();
    });
});
