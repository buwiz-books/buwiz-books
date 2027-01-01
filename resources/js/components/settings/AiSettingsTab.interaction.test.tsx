// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AiCapability, AiModelItem, AiSettingsPayload } from '@/types/ai';
import { AiSettingsTab } from './AiSettingsTab';

const showToast = vi.hoisted(() => vi.fn());
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast }) }));

const model = (id: string, servable?: AiCapability[]): AiModelItem => ({
    id,
    connection_id: 'conn',
    model_id: id,
    display_name: null,
    capabilities: ['text', 'embeddings'],
    verified_capabilities: [],
    servable_capabilities: servable,
    input_price_per_mtok: null,
    output_price_per_mtok: null,
    image_price: null,
    enabled: true,
});
const settings: AiSettingsPayload = {
    switches: [
        {
            name: 'chat',
            on: true,
            models: { first: ['Main · writer'], fallbacks: ['Main · second'], no_price: false },
            picture_models: { first: [], fallbacks: [], no_price: false },
        },
        { name: 'statements', on: true, models: { first: [], fallbacks: [], no_price: false } },
        { name: 'rule_notes', on: true, models: { first: [], fallbacks: [], no_price: true } },
    ],
    connections: [
        {
            id: 'conn',
            kind: 'anthropic',
            label: 'Main',
            base_url: null,
            key_mask: 'sk…1234',
            supports_json_schema: true,
            status: 'ok',
            last_tested_at: null,
            created_at: '2026-12-01T00:00:00Z',
        },
    ],
    models: [
        { ...model('writer', ['text']), input_price_per_mtok: '0.50' },
        { ...model('second', ['text']), input_price_per_mtok: '0.50', output_price_per_mtok: '2.00' },
        model('embedder', ['embeddings']),
        model('older'),
    ],
    defaults: {
        text: ['second'],
        vision: [],
        decision: [],
        image_generation: [],
        embeddings: ['writer', 'embedder', 'second'],
    },
    task_overrides: { assistant_plan: ['embedder', 'writer'] },
    tasks: [{ name: 'assistant_plan', capability: 'text', label: 'Planning', hint: '' }],
    budget: {
        daily_budget_usd: '1.00',
        daily_limit_usd: '0.5',
        server_limits_day: true,
        monthly_budget_usd: null,
        monthly_request_cap: null,
    },
    usage: { requests: 12, known_cost_usd: '0.041200', calls_without_cost: 1 },
    used_today_usd: '0.009548',
    provider_kinds: [],
    capabilities: ['text', 'embeddings'],
};
const note = 'Books can’t use this model for this, so it skips it. Remove it from this list.';
let root: Root;
let saved: [string, unknown][];

const row = (text: string, within: Element) =>
    [...within.querySelectorAll('div')]
        .filter((div) => div.textContent?.includes(text) && div.querySelector('button'))
        .at(-1)!;
const list = (label: string) => document.querySelector(`select[aria-label="${label}"]`)!.parentElement!;
const offered = (label: string) => [...list(label).querySelectorAll('option')].map((o) => o.value).filter(Boolean);
const modelRow = (id: string) => document.querySelector(`[aria-label="Edit ${id}"]`)!.closest('li')!;
const tick = (label: string) =>
    [...document.querySelectorAll('fieldset label')]
        .find((item) => item.querySelector('span span')?.textContent === label)!
        .querySelector('input')!;
const press = (button: Element | null) => act(async () => (button as HTMLElement).click());

beforeEach(async () => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    saved = [];
    vi.spyOn(globalThis, 'fetch').mockImplementation(async (url, init) => {
        if (init?.method === 'PUT') saved.push([url as string, JSON.parse(init.body as string)]);
        return Response.json(settings);
    });
    root = createRoot(document.body.appendChild(document.createElement('div')));
    await act(async () => root.render(<AiSettingsTab slug="demo" />));
});
afterEach(async () => {
    await act(async () => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('says why no connection can be added, in place of the button and of the words about keys', async () => {
    const adds = () => [...document.querySelectorAll('button')].some((b) => b.textContent?.includes('Add connection'));
    expect(adds()).toBe(true);
    expect(document.body.textContent).toContain('Connect your own provider keys');
    await act(async () => root.render(<AiSettingsTab slug="demo" noNewConnection="Only for practice." />));
    expect(adds()).toBe(false);
    expect(document.body.textContent).not.toContain('Connect your own provider keys');
    expect(document.body.textContent).toContain('Only for practice.');
});

it('says in the card of the models why there is none, in place of advice', async () => {
    const empty = { ...settings, connections: [], models: [], defaults: {}, task_overrides: {} };
    vi.mocked(fetch).mockImplementation(async () => Response.json(empty));
    const models = () =>
        [...document.querySelectorAll('h2')].find((h2) => h2.textContent === 'Models')!.closest('.rounded-xl')!
            .textContent;
    await act(async () =>
        root.render(<AiSettingsTab key="practice" slug="demo" noNewConnection="Only for practice." />),
    );
    expect(models()).toBe('ModelsOnly for practice.');
});

describe('A model whose provider cannot do the work', () => {
    it('is not offered for that work', () => {
        expect(offered('Add a Text model')).toEqual(['writer', 'older']);
        expect(offered('Add a Embeddings model')).toEqual(['older']);
        expect(offered('Override Planning model')).toEqual(['second', 'older']);
    });

    it('has a note in a saved chain', () => {
        const embeddings = list('Add a Embeddings model');
        expect(embeddings.textContent!.split(note)).toHaveLength(3);
        expect(row('writer', embeddings).textContent).toContain(note);
        expect(row('embedder', embeddings).textContent).not.toContain(note);
        expect(list('Add a Text model').textContent).not.toContain(note);
        expect(row('embedder', list('Override Planning model')).textContent).toContain(note);
    });

    it('is not checked for that work', () => {
        const checks = (id: string) =>
            [...modelRow(id).querySelectorAll('button')]
                .map((b) => b.textContent)
                .filter((t) => t?.startsWith('Verify'));
        expect(checks('writer')).toEqual(['Verify text']);
        expect(checks('embedder')).toEqual([]);
        expect(checks('older')).toEqual(['Verify text']);
    });

    it('has a note where the model still declares that work', () => {
        expect(modelRow('embedder').textContent).toContain(
            'Books can’t use this model for: Text. Edit the model to remove it.',
        );
        expect(modelRow('writer').textContent).toContain('Books can’t use this model for: Embeddings.');
        expect(modelRow('older').textContent).not.toContain('Books can’t use');
    });

    it('can only lose the tick for that work', async () => {
        await press(document.querySelector('[aria-label="Edit embedder"]'));
        expect(tick('Text').checked).toBe(true);
        expect(tick('Text').disabled).toBe(false);
        expect(tick('Text').closest('label')!.textContent).toContain('Books can’t use this model for this. Untick it.');
        await press(tick('Text'));
        expect(tick('Text').checked).toBe(false);
        expect(tick('Text').disabled).toBe(true);
        expect(tick('Text').closest('label')!.textContent).toContain('Books can’t use this model for this.');
        expect(tick('Embeddings').disabled).toBe(false);
    });

    it('keeps every tick when the server does not say what the provider can do', async () => {
        await press(document.querySelector('[aria-label="Edit older"]'));
        await press(tick('Text'));
        expect(tick('Text').disabled).toBe(false);
        await press(tick('Text'));
        expect(tick('Text').checked).toBe(true);
    });

    it('leaves the chain with the next change', async () => {
        await press(row('writer', list('Add a Embeddings model')).querySelector('[aria-label="Remove from chain"]'));
        await press(
            row('writer', list('Override Planning model')).querySelector('[aria-label="Move Planning model up"]'),
        );
        expect(saved).toEqual([
            ['/w/demo/ai/defaults/embeddings', { model_ids: ['embedder'] }],
            ['/w/demo/ai/tasks/assistant_plan', { model_ids: ['writer'] }],
        ]);
    });
});

describe('Limits', () => {
    it('shows what was used today and saves the limit for one day', async () => {
        expect(document.body.textContent).toContain('Used today: $0.0095 of $0.50');
        expect(document.body.textContent).toContain('This server allows a business at most 0.50 USD a day.');
        const field = [...document.querySelectorAll('label')].find((label) =>
            label.textContent?.includes('Most money for one day (USD)'),
        )!;
        const input = field.querySelector('input')!;
        expect(input.value).toBe('1.00');
        await act(async () => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, '2.50');
            input.dispatchEvent(new Event('input', { bubbles: true }));
        });
        await press([...document.querySelectorAll('button')].find((b) => b.textContent === 'Save limits')!);
        expect(vi.mocked(fetch).mock.lastCall).toMatchObject([
            '/w/demo/ai',
            {
                method: 'PATCH',
                body: '{"daily_budget_usd":"2.50","monthly_budget_usd":null,"monthly_request_cap":null}',
            },
        ]);
    });

    it('says which models have no price', () => {
        expect(modelRow('older').textContent).toContain('No price yet');
        expect(modelRow('writer').textContent).toContain('No price yet');
        expect(modelRow('second').textContent).toContain('$0.50 in / $2.00 out per 1M tokens');
    });

    it('names the box that has a wrong number of requests', async () => {
        const input = [...document.querySelectorAll('label')]
            .find((label) => label.textContent?.includes('Requests in one month'))!
            .querySelector('input')!;
        await act(async () => {
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(input, '1.5');
            input.dispatchEvent(new Event('input', { bubbles: true }));
        });
        const calls = vi.mocked(fetch).mock.calls.length;
        await press([...document.querySelectorAll('button')].find((b) => b.textContent === 'Save limits')!);
        expect(showToast).toHaveBeenCalledWith('“Requests in one month” must be a whole number, zero or more', {
            icon: 'error',
        });
        expect(vi.mocked(fetch).mock.calls).toHaveLength(calls);
    });

    it('shows what was used this month', () => {
        expect(document.body.textContent).toContain(
            'This month: 12 requests. Known cost: $0.0412. No known cost: 1 call.',
        );
    });
});

describe('What AI may do', () => {
    const control = (id: string) => document.querySelector(`[role="switch"][aria-labelledby="ai-switch-${id}"]`)!;
    const detail = (id: string) => document.getElementById(control(id).getAttribute('aria-describedby')!)!.textContent;

    it('says what each job sends and to which models', () => {
        expect(document.getElementById('ai-switch-chat')!.textContent).toBe('Chat');
        expect(detail('chat')).toContain('To: Main · writer. If that fails: Main · second');
        expect(detail('chat')).toContain('No model is set for pictures.');
        expect(detail('statements')).toContain('No model is set, so Books sends nothing yet.');
        expect(detail('rule_notes')).toContain('The model has no price yet, so Books sends nothing yet.');
    });

    it('saves on flip, takes one change at a time and keeps what was saved', async () => {
        const saving = Promise.withResolvers<Response>();
        vi.mocked(fetch).mockReturnValueOnce(saving.promise);
        await press(control('chat'));
        expect(control('chat').getAttribute('aria-checked')).toBe('false');
        expect(detail('chat')).toBe('Off. Books sends nothing for this job.');
        expect(vi.mocked(fetch).mock.lastCall).toMatchObject([
            '/w/demo/ai/switches/chat',
            { method: 'PUT', body: '{"on":false}' },
        ]);

        const calls = vi.mocked(fetch).mock.calls.length;
        await press(control('statements'));
        expect(control('statements').getAttribute('aria-checked')).toBe('true');
        expect(vi.mocked(fetch).mock.calls).toHaveLength(calls);

        const switches = settings.switches.map((item) => ({ ...item, on: item.name !== 'chat' }));
        await act(async () => saving.resolve(Response.json({ ...settings, switches })));
        expect(control('chat').getAttribute('aria-checked')).toBe('false');
        expect(control('chat').getAttribute('aria-disabled')).toBe('false');
    });

    it('goes back when the change is not saved', async () => {
        for (const failure of [
            () => Promise.resolve(Response.json({ message: 'No access.' }, { status: 403 })),
            () => Promise.reject(new TypeError('offline')),
        ]) {
            vi.mocked(fetch).mockImplementationOnce(failure);
            await press(control('chat'));
            expect(control('chat').getAttribute('aria-checked')).toBe('true');
        }
    });
});
