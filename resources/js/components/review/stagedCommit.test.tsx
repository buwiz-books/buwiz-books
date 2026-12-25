import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { AppSidebar } from '@/components/AppSidebar';
import ReviewTransactions from '@/pages/Review/Transactions';
import { rememberStagedCommit } from './stagedCommit';

const { page } = vi.hoisted(() => ({
    page: {
        url: '/w/demo/review/transactions',
        props: { auth: { user: null }, workspace: { slug: 'demo', name: 'Demo', role: 'owner' }, workspaces: [] },
    },
}));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: () => page,
    Head: () => null,
}));
vi.mock('@/hooks/useBreakpoint', async (original) => ({
    ...(await original<typeof import('@/hooks/useBreakpoint')>()),
    useIsCompactNav: () => false,
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: React.ReactNode }) => children }));

const reviewLink = 'href="/w/demo/review/transactions"';

describe('the Review page while staged rows cannot be committed', () => {
    beforeEach(() => rememberStagedCommit('demo', false));

    it('is not in the navigation', () => {
        const html = renderToStaticMarkup(<AppSidebar />);
        expect(html).toContain('Reconciliations');
        expect(html).not.toContain(reviewLink);
    });

    it('offers no upload and counts no rows that wait', () => {
        const html = renderToStaticMarkup(<ReviewTransactions can_upload />);
        expect(html).toContain('Rows in read window');
        expect(html).not.toContain('Manual CSV upload');
        expect(html).not.toContain('Rows awaiting review');
    });
});

describe('the Review page while staged rows can be committed', () => {
    beforeEach(() => rememberStagedCommit('demo', true));

    it('is in the navigation, with the upload and the count', () => {
        expect(renderToStaticMarkup(<AppSidebar />)).toContain(reviewLink);
        const html = renderToStaticMarkup(<ReviewTransactions can_upload />);
        expect(html).toContain('Manual CSV upload');
        expect(html).toContain('Rows awaiting review');
    });
});
