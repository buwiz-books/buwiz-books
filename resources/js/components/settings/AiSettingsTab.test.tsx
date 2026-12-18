import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { AiModelItem, AiTaskSpec } from '@/types/ai';
import { TaskRoutingOverridesCard } from './AiSettingsTab';

const MODELS: AiModelItem[] = [
    {
        id: 'model-haiku',
        connection_id: 'conn-1',
        model_id: 'claude-haiku-4-5-20251001',
        display_name: 'Claude Haiku 4.5',
        capabilities: ['text'],
        verified_capabilities: ['text'],
        input_price_per_mtok: null,
        output_price_per_mtok: null,
        image_price: null,
        enabled: true,
    },
    {
        id: 'model-savant',
        connection_id: 'conn-2',
        model_id: 'subq-savant-1.4',
        display_name: 'SubQ Savant 1.4',
        capabilities: ['text'],
        verified_capabilities: ['text'],
        input_price_per_mtok: null,
        output_price_per_mtok: null,
        image_price: null,
        enabled: true,
    },
    {
        id: 'model-disabled',
        connection_id: 'conn-1',
        model_id: 'claude-old',
        display_name: 'Disabled Model',
        capabilities: ['text'],
        verified_capabilities: [],
        input_price_per_mtok: null,
        output_price_per_mtok: null,
        image_price: null,
        enabled: false,
    },
];

const TASKS: AiTaskSpec[] = [
    {
        name: 'assistant_plan',
        capability: 'text',
        label: 'Assistant routing & planning',
        hint: 'Fast non-reasoning model recommended for Books AI intent routing.',
    },
    {
        name: 'statement_extraction',
        capability: 'vision',
        label: 'Statement OCR & extraction',
        hint: 'Reads uploaded bank statement scans and PDFs.',
    },
];

const MODELS_BY_ID = new Map(MODELS.map((m) => [m.id, m]));
const labelOf = (model: AiModelItem) => model.display_name ?? model.model_id;

describe('TaskRoutingOverridesCard', () => {
    it('shows inherited capability defaults and hides disabled or wrong-capability models', () => {
        const html = renderToStaticMarkup(
            <TaskRoutingOverridesCard
                tasks={TASKS}
                taskOverrides={{ assistant_plan: [], statement_extraction: [] }}
                defaults={{
                    text: ['model-savant'],
                    vision: [],
                    decision: [],
                    image_generation: [],
                    embeddings: [],
                }}
                models={MODELS}
                modelsById={MODELS_BY_ID}
                modelLabel={labelOf}
                busy={null}
                onSave={vi.fn()}
            />,
        );
        expect(html).toContain('Task routing overrides');
        expect(html).toContain('assistant_plan');
        expect(html).toContain('Using Text default (SubQ Savant 1.4).');
        expect(html).toContain('Using Vision / OCR default (off).');
        expect(html).toContain('Claude Haiku 4.5');
        expect(html).not.toContain('Disabled Model');
    });

    it('renders active custom override chain with Reset to default action', () => {
        const html = renderToStaticMarkup(
            <TaskRoutingOverridesCard
                tasks={TASKS}
                taskOverrides={{ assistant_plan: ['model-haiku'], statement_extraction: [] }}
                defaults={{
                    text: ['model-savant'],
                    vision: [],
                    decision: [],
                    image_generation: [],
                    embeddings: [],
                }}
                models={MODELS}
                modelsById={MODELS_BY_ID}
                modelLabel={labelOf}
                busy={null}
                onSave={vi.fn()}
            />,
        );
        expect(html).toContain('Custom override active');
        expect(html).toContain('Reset to default');
        expect(html).toContain('Move Assistant routing &amp; planning model up');
        expect(html).toContain('Add a fallback…');
    });
});
