import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import FinancialsIndex from './Index';

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: () => null,
    router: {},
    usePage: () => ({ props: { workspace: { slug: 'shop', functional_currency: 'PHP', timezone: 'Asia/Manila' } } }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => undefined }));

function exportButton(from: string, to: string) {
    const html = renderToStaticMarkup(
        <FinancialsIndex auth={{ user: null }} workspace={null} workspaces={[]} from={from} to={to} />,
    );
    return html.split('<button').find((button) => button.includes('Export CSV'));
}

describe('Export CSV', () => {
    it('is off while the start date is after the end date', () => {
        expect(exportButton('2026-01-01', '2026-01-31')).not.toContain('disabled=""');
        expect(exportButton('2026-02-01', '2026-01-31')).toContain('disabled=""');
    });
});
