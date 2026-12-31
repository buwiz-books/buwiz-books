import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { useWorkspaceRealtime } from './useWorkspaceRealtime';

const { reload, page } = vi.hoisted(() => ({
    reload: vi.fn(),
    page: { props: { workspace: { id: '1' }, realtime: null } },
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({ router: { reload }, usePage: () => page }));

function Page() {
    useWorkspaceRealtime();
    return null;
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal('window', new EventTarget());
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

it('tells the server that a live update reloads the page, not the person', () => {
    mount(<Page />);
    const detail = { workspaceId: '1', event: 'journal.posted' };
    window.dispatchEvent(new CustomEvent('books:workspace-event', { detail }));
    vi.runAllTimers();
    expect(reload).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ headers: { 'X-Live-Update': 'true' } }));
});
