import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { AppSidebar } from './AppSidebar';

const page = vi.hoisted(() => ({
    url: '/w/acme',
    props: {
        auth: { user: null },
        workspace: { slug: 'acme', name: 'Acme', role: 'owner' },
        workspaces: [],
        can_open_migration: false,
    },
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
    useContext: () => null,
}));
vi.mock('@inertiajs/react', () => ({ Link: 'a', router: {}, usePage: () => page }));
vi.mock('@/components/OrganizationSwitcher', () => ({ OrganizationSwitcher: 'div' }));
vi.mock('@/components/review/stagedCommit', () => ({ useStagedCommitPermitted: () => true }));
vi.mock('@/components/SidebarContext', () => ({ useSidebar: () => ({ collapsed: false, toggle: vi.fn() }) }));
vi.mock('@/components/ThemeContext', () => ({ useTheme: () => ({ mode: 'light', cycle: vi.fn() }) }));
vi.mock('@/hooks/useBreakpoint', () => ({ useIsCompactNav: () => false }));

afterEach(() => {
    page.props.can_open_migration = false;
});

it('lists the migration page only for a workspace that can open it', () => {
    expect(mount(<AppSidebar />).text()).not.toContain('QB Migration');
    page.props.can_open_migration = true;
    expect(mount(<AppSidebar />).text()).toContain('QB Migration');
});
