import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import ReferenceIndex from './Index';

const showToast = vi.hoisted(() => vi.fn());

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Head: 'title',
    Link: 'a',
    router: { reload: vi.fn() },
    usePage: () => ({
        props: { workspace: { slug: 'acme', role: 'owner', functional_currency: 'PHP', timezone: 'Asia/Manila' } },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast }) }));
vi.mock('@/components/ui/Modal', () => ({
    Modal: ({ open, children, footer }: { open: boolean; children: ReactNode; footer?: ReactNode }) =>
        open ? [children, footer] : null,
}));

afterEach(() => {
    vi.unstubAllGlobals();
    showToast.mockClear();
});

const actions = [
    ['parties', 'Add Party', { 'party-name': 'Meralco' }, 'Could not create party'],
    ['dimensions', 'Add Dimension', { 'dim-code': 'MKT', 'dim-name': 'Makati' }, 'Could not create dimension'],
    ['exchange-rates', 'Add FX Rate', { 'fx-rate': '58.25' }, 'Could not save exchange rate'],
] as const;

it.each(actions)("shows the server's reason for a refusal in %s", async (tab, open, fields, general) => {
    const fetch = vi.fn();
    vi.stubGlobal('fetch', fetch);
    const page = mount(<ReferenceIndex initialTab={tab} auth={{ user: null }} workspace={null} workspaces={[]} />);
    page.click(open);
    for (const [id, value] of Object.entries(fields)) page.change(id, value);
    const submit = page.find((props) => 'onSubmit' in props).onSubmit as (event: unknown) => void;

    const send = async () => {
        showToast.mockClear();
        submit({ preventDefault: vi.fn() });
        await vi.waitFor(() => expect(showToast).toHaveBeenCalled());
        return showToast.mock.lastCall;
    };
    fetch.mockResolvedValueOnce(Response.json({ message: 'It already exists' }, { status: 422 }));
    expect(await send()).toEqual(['It already exists', { icon: 'error' }]);
    fetch.mockRejectedValueOnce(new TypeError('Failed to fetch'));
    expect(await send()).toEqual([general, { icon: 'error' }]);
});
