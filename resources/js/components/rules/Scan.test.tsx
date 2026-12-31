// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { Scan } from './Scan';
import type { RuleIndexResponse } from './types';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => ({ props: { workspace: { slug: 'demo', role: 'bookkeeper' } } }),
}));

const row = {
    ingestion_item_id: 'item',
    item_version: 1,
    envelope_version: 1,
    row: {
        description_normalized: 'hilltop fuel',
        reference_normalized: 'ref-1',
        amount: '-54.20',
        currency_code: 'PHP',
        transaction_date: '2026-12-01',
        source_channel: 'manual_csv',
        content_type: 'text/csv',
    },
    matched: [],
    effects: [],
    conflicts: [],
};
let root: Root;

beforeEach(() => {
    vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
    root = createRoot(document.body.appendChild(document.createElement('div')));
});
afterEach(async () => {
    await act(async () => root.unmount());
    document.body.replaceChildren();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

it('shows every answer of the AI in the size of the text around it', async () => {
    const note = { evidence: 'hilltop', explanation: 'No rule names this seller.' };
    for (const [ai, text] of [
        [{ error: 'turned_off' }, 'AI notes are turned off for this workspace.'],
        [{ error: 'unconfigured' }, 'Ask an admin to set a default text model in AI settings.'],
        [
            { error: 'no_price' },
            'No AI model has a price yet. Ask an admin to add the prices in AI settings. The rule result above still applies.',
        ],
        [
            { error: 'daily_limit' },
            'The AI has used its money for today. The AI is back tomorrow. The rule result above still applies.',
        ],
        [{ error: 'server_limit' }, 'The AI on this server has used its money for today.'],
        [{ error: 'over_daily_limit' }, 'This is more than the AI may cost in one day here.'],
        [{ error: 'rate_limited' }, 'AI explanation unavailable (rate limited).'],
        [{ note, model: 'writer' }, 'No rule names this seller.'],
    ] as const) {
        vi.spyOn(globalThis, 'fetch').mockImplementation(async (_, init) => {
            const { explain } = JSON.parse(init?.body as string);
            return Response.json({ rows: [row], rules: [], skipped: 0, ...(explain && { ai }) });
        });
        const data = { rules: [], versions: [] } as unknown as RuleIndexResponse;
        await act(async () => root.render(<Scan key={text} slug="demo" data={data} />));
        await act(async () => document.querySelector('button')!.click());
        const answer = document.querySelector('[aria-live="polite"]')!;
        expect(answer.textContent).toContain(text);
        expect(answer.className).toBe('text-sm');
    }
});
