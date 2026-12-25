// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AiCapability, AiModelItem, AiSettingsPayload } from '@/types/ai';
import { AiSettingsTab } from './AiSettingsTab';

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
    models: [model('writer', ['text']), model('second', ['text']), model('embedder', ['embeddings']), model('older')],
    defaults: {
        text: ['second'],
        vision: [],
        decision: [],
        image_generation: [],
        embeddings: ['writer', 'embedder', 'second'],
    },
    task_overrides: { assistant_plan: ['embedder', 'writer'] },
    tasks: [{ name: 'assistant_plan', capability: 'text', label: 'Planning', hint: '' }],
    budget: { monthly_budget_usd: null, monthly_request_cap: null },
    provider_kinds: [],
    capabilities: ['text', 'embeddings'],
};
const note = 'Its provider can’t do this work, so Books skips it. Remove it from this list.';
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
            'Its provider can’t do this work: Text. Edit the model to remove it.',
        );
        expect(modelRow('writer').textContent).toContain('Its provider can’t do this work: Embeddings.');
        expect(modelRow('older').textContent).not.toContain('Its provider');
    });

    it('can only lose the tick for that work', async () => {
        await press(document.querySelector('[aria-label="Edit embedder"]'));
        expect(tick('Text').checked).toBe(true);
        expect(tick('Text').disabled).toBe(false);
        expect(tick('Text').closest('label')!.textContent).toContain('Its provider can’t do this work. Untick it.');
        await press(tick('Text'));
        expect(tick('Text').checked).toBe(false);
        expect(tick('Text').disabled).toBe(true);
        expect(tick('Text').closest('label')!.textContent).toContain('Its provider can’t do this work.');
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
