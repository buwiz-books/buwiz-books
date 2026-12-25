import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { TmpOperation } from './operations';
import { QuestionPicker } from './QuestionPicker';

const operation = (id: string, label: string, parameters: TmpOperation['parameters'] = []): TmpOperation => ({
    id,
    label,
    slash: `/${id.split('.')[1]}`,
    description: label,
    surface: 'service',
    intent: [label],
    parameters,
    controls: {},
    effect: 'read_only',
    risk: 'low',
    approval: 'not_required',
    requires_approval: false,
    metric_version: 1,
    preview_only: true,
    enabled: false,
    verified: false,
    evidence: [],
});
const scope = { name: 'scope', description: 'Scope', required: true, kind: 'view', resolver: 'view:current' } as const;

describe('Question choices', () => {
    it('offers only the activities that a picker can fill in', () => {
        const operations = [
            operation('reports.profit_and_loss', 'Profit and loss'),
            operation('analysis.compare', 'Compare periods', [scope]),
            operation('analysis.breakdown', 'Break down scope', [scope]),
            operation('codemode.query', 'Exploratory ledger query'),
        ];
        const ids = ['reports.profit_and_loss', 'analysis.compare', 'analysis.breakdown', 'codemode.query'] as const;
        const html = renderToStaticMarkup(
            <QuestionPicker
                slug="demo"
                choice={{ kind: 'choose', missing: ['operation'], operations: [...ids], candidates: [] }}
                operations={operations}
                runnable={[...ids]}
                loading={false}
                answer={vi.fn()}
                dismiss={vi.fn()}
            />,
        );
        expect(html).toContain('Which activity should Books check?');
        expect(html.match(/<button>[^<]+/g)).toEqual(['<button>Dismiss', '<button>Profit and loss']);
    });
});
