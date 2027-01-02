import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { AppSidebar } from './AppSidebar';

const page = vi.hoisted(() => ({
    url: '/w/acme',
    props: {
        auth: { user: null as object | null },
        workspace: { slug: 'acme', name: 'Acme', role: 'owner' },
        workspaces: [] as object[],
        can_open_migration: false,
        at_hand: undefined as object | undefined,
    },
}));

const signOut = vi.hoisted(() => vi.fn());
const signingOut = vi.hoisted(() => ({ is: false }));

vi.mock('@/lib/signOut', () => ({ signOut, useIsSigningOut: () => signingOut.is }));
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
    page.props.auth.user = null;
});

it('signs out the person of the page', () => {
    page.props.auth.user = { id: '7', name: 'Jen', email: 'jen@example.com' };
    const button = mount(<AppSidebar />).find((props) => props['aria-label'] === 'Sign out' && !!props.onClick);
    (button.onClick as () => void)();
    expect(signOut).toHaveBeenCalledWith('7');
    signingOut.is = true;
    const busy = mount(<AppSidebar />).find((props) => props['aria-label'] === 'One moment…');
    expect(busy['aria-disabled']).toBe(true);
    signingOut.is = false;
});

it('lists the migration page only for a workspace that can open it', () => {
    expect(mount(<AppSidebar />).text()).not.toContain('QB Migration');
    page.props.can_open_migration = true;
    expect(mount(<AppSidebar />).text()).toContain('QB Migration');
});

it('lists Today only for a business with a shop', () => {
    page.props.workspaces = [
        { slug: 'acme', has_shop: false },
        { slug: 'other', has_shop: true },
    ];
    expect(mount(<AppSidebar />).text()).not.toContain('Today');
    page.props.workspaces = [{ slug: 'acme', has_shop: true }];
    const sidebar = mount(<AppSidebar />);
    expect(sidebar.text()).toContain('Today');
    expect(sidebar.find((props) => props.href === '/w/acme/today')).toBeDefined();
    page.props.workspaces = [];
});

it('lists the page of all businesses when it has something for the person', () => {
    const one = [{ slug: 'acme' }];
    for (const [workspaces, atHand, isThere] of [
        [one, { waiting: 0, standing: 0 }, false],
        [one, { waiting: 1, standing: 0 }, true],
        [one, { waiting: 0, standing: 1 }, true],
        [[...one, { slug: 'other' }], { waiting: 0, standing: 0 }, true],
    ] as const) {
        page.props.workspaces = [...workspaces];
        page.props.at_hand = atHand;
        expect(
            mount(<AppSidebar />)
                .text()
                .includes('All my businesses'),
        ).toBe(isThere);
    }
    page.props.workspaces = [];
    page.props.at_hand = undefined;
});
