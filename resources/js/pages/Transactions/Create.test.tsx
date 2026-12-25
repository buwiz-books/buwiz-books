import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, expect, it, vi } from 'vitest';
import type { JournalDraftLine } from '@/components/transactions/helpers';
import TransactionsCreate from './Create';
import { press } from './recordButtons';

const page = vi.hoisted(() => ({ url: '', post: vi.fn(), showToast: vi.fn() }));

vi.mock('react/jsx-dev-runtime', async (load) => (await import('./recordButtons')).recordButtons(await load()));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast: page.showToast }) }));
vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: () => null,
    router: { post: page.post },
    usePage: () => ({
        url: page.url,
        props: { workspace: { slug: 'acme', functional_currency: 'PHP', role: 'owner', timezone: 'Asia/Manila' } },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));

beforeEach(() => {
    vi.clearAllMocks();
});

function saveDraft(query: string, lines: Array<Partial<JournalDraftLine>> = []) {
    page.url = `/w/acme/transactions/create?${query}`;
    const empty = { description: '', debit: '', credit: '', party_id: '', tax_code_id: '', dimension_id: '' };
    const initialLines = lines.map((line, index) => ({ key: `jl-${index}`, account_id: '', ...empty, ...line }));
    renderToStaticMarkup(<TransactionsCreate initialLines={initialLines} />);
    press('Save Draft');
}

const DEBIT = { account_id: 'rent', debit: '800' };

it.each([
    ['description=Rent&amount=800', [], 'Split 1 has no category. Complete the split.'],
    ['description=Rent', [DEBIT, { credit: '800' }], 'Line 2 has no account. Complete the line.'],
])('does not save a draft with an incomplete split or line (%s)', (query, lines, message) => {
    saveDraft(query, lines);

    expect(page.post).not.toHaveBeenCalled();
    expect(page.showToast).toHaveBeenCalledWith(message, { icon: 'error' });
});

it('saves a draft with complete lines', () => {
    saveDraft('description=Rent', [DEBIT, { account_id: 'cash', credit: '800' }]);

    expect(page.post).toHaveBeenCalledWith(
        '/w/acme/transactions',
        expect.objectContaining({ post: false, description: 'Rent' }),
        expect.anything(),
    );
});
