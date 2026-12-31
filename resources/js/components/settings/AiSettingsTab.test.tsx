import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { AI_ERROR_MESSAGES, type AiModelItem, type AiTaskSpec } from '@/types/ai';
import { aiErrorText, needsKeyAgain, TaskRoutingOverridesCard, toggleModelEnabled } from './AiSettingsTab';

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

describe('needsKeyAgain', () => {
    it('keeps the key for another path on the same host', () => {
        expect(needsKeyAgain('https://router.example/api/v1', 'https://Router.example:443/api/v2')).toBe(false);
    });

    it.each(['https://elsewhere.example/api/v1', 'https://router.example:8443/api/v1', 'http://router.example/api/v1'])(
        'asks for the key again for %s',
        (typed) => {
            expect(needsKeyAgain('https://router.example/api/v1', typed)).toBe(true);
        },
    );

    it('asks for the key when the browser cannot read the saved address', () => {
        expect(needsKeyAgain('https://256.1.1.1/v1', 'https://router.example/api/v1')).toBe(true);
        expect(needsKeyAgain('https://256.1.1.1/v1', 'https://256.1.1.1/v1')).toBe(false);
    });

    it('waits until the address is complete', () => {
        expect(needsKeyAgain('https://router.example/api/v1', 'https://')).toBe(false);
        expect(needsKeyAgain(null, '')).toBe(false);
    });
});

describe('toggleModelEnabled', () => {
    afterEach(() => vi.unstubAllGlobals());

    it.each([
        ['model-haiku', false],
        ['model-disabled', true],
    ])('sends nothing but the other state of %s', async (id, enabled) => {
        const fetchMock = vi.fn().mockResolvedValue(new Response('{}', { status: 200 }));
        vi.stubGlobal('fetch', fetchMock);

        await toggleModelEnabled(`/w/manila/ai/models/${id}`, MODELS_BY_ID.get(id)!);

        expect(fetchMock).toHaveBeenCalledExactlyOnceWith(
            `/w/manila/ai/models/${id}`,
            expect.objectContaining({ method: 'PATCH', body: JSON.stringify({ enabled }) }),
        );
    });
});

describe('aiErrorText', () => {
    it('explains a refused check without speaking of the model list', () => {
        expect(aiErrorText('unsupported', 'verification')).toBe(
            'The provider refused this check. Check the model ID and that this model can do it.',
        );
        expect(aiErrorText('unsupported', 'connection-test')).toBe(AI_ERROR_MESSAGES.unsupported);
    });

    it('has a text for a check that hit the token limit', () => {
        expect(aiErrorText('truncated', 'verification')).toBe('The model reached its answer limit before it finished.');
    });

    it.each([
        'unconfigured',
        'auth',
        'key_unreadable',
        'rate_limited',
        'timeout',
        'unreachable',
        'blocked_url',
        'schema_invalid',
        'truncated',
        'refused',
        'unsupported',
        'budget',
        'daily_limit',
        'server_limit',
        'over_daily_limit',
        'over_server_limit',
        'no_price',
        'provider',
    ])('has its own text for %s', (reason) => {
        expect(AI_ERROR_MESSAGES[reason]).toMatch(/\.$/);
        expect(AI_ERROR_MESSAGES[reason]).not.toContain('boxes');
        if (reason !== 'provider') expect(aiErrorText(reason, 'connection-test')).not.toBe(AI_ERROR_MESSAGES.provider);
    });

    it('falls back to the general text for an unknown or missing reason', () => {
        expect(aiErrorText('something-new', 'verification')).toBe(AI_ERROR_MESSAGES.provider);
        expect(aiErrorText(null, 'connection-test')).toBe(AI_ERROR_MESSAGES.provider);
    });
});
