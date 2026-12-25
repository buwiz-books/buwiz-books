import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import ReviewApprovals from './Approvals';

const staged = vi.hoisted(() => ({ permitted: false }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: 'a',
    usePage: () => ({ url: '/w/demo/review/approvals', props: { workspace: { slug: 'demo', role: 'owner' } } }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('@/components/review/stagedCommit', () => ({ useStagedCommitPermitted: () => staged.permitted }));

afterEach(() => vi.unstubAllGlobals());

it.each([true, false])('links to the Review page only when staged rows can be committed: %s', async (permitted) => {
    staged.permitted = permitted;
    vi.stubGlobal(
        'fetch',
        vi.fn(() => Promise.resolve(Response.json({ proposals: [], item_summaries: [] }))),
    );
    const page = mount(<ReviewApprovals />);
    await vi.waitFor(() => expect(page.text()).toContain('No proposals yet'));
    expect(page.text().includes('Open transaction review')).toBe(permitted);
});
