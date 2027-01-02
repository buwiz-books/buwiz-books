import { readdirSync, readFileSync } from 'node:fs';
import type { ReactElement } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { storageOf } from '@/lib/testStorage';
import VerifyEmail from '@/pages/Auth/VerifyEmail';
import CreateWorkspace from '@/pages/Workspaces/Create';
import { AppSidebar } from './AppSidebar';
import { SimpleMenu } from './SimpleMenu';

const page = vi.hoisted(() => ({
    url: '/account',
    props: {
        auth: { user: { id: '7', name: 'Jen', email: 'jen@example.com' } },
        locale: 'en',
        workspace: null,
        workspaces: [],
        can_create_workspace: false,
    },
}));
const signOut = vi.hoisted(() => vi.fn());

vi.mock('@/lib/signOut', () => ({ signOut }));
vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
    useContext: () => null,
}));
vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: 'a',
    router: {},
    useForm: (data: object) => ({ data, errors: {}, setData: () => {}, reset: () => {} }),
    usePage: () => page,
}));
vi.mock('@/components/OrganizationSwitcher', () => ({ OrganizationSwitcher: 'div' }));
vi.mock('@/components/review/stagedCommit', () => ({ useStagedCommitPermitted: () => true }));
vi.mock('@/components/SidebarContext', () => ({ useSidebar: () => ({ collapsed: false, toggle: () => {} }) }));
vi.mock('@/components/ThemeContext', () => ({ useTheme: () => ({ mode: 'light', cycle: () => {} }) }));
vi.mock('@/hooks/useBreakpoint', () => ({ useIsCompactNav: () => false, useIsTouch: () => true }));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: 'div' }));

let phone: Map<string, string>;
beforeEach(() => {
    signOut.mockReset();
    phone = new Map();
    vi.stubGlobal(
        'localStorage',
        storageOf(() => phone),
    );
    vi.stubGlobal('document', { activeElement: null });
});
afterEach(() => vi.unstubAllGlobals());

const PLACES: Array<[string, ReactElement]> = [
    ['the menu', <SimpleMenu atHand={{ waiting: 0, standing: 0 }} />],
    ['the sidebar', <AppSidebar />],
    ['a person without a business', <CreateWorkspace countryCodes={[]} />],
    ['an email that is not confirmed', <VerifyEmail email="jen@example.com" codeSent={false} />],
];
const KEPT: Array<[string, object]> = [
    ['words', { blanks: {}, words: { turn_id: 'turn-1', text: 'Drawer 3,270' } }],
    ['a number', { blanks: { drawer_now: '3,270' } }],
    ['a save without an answer', { blanks: {}, isLocked: true }],
];

it.each(PLACES)('a sign-out asks about what is not saved: %s', (_name, place) => {
    const open = () => mount(place as ReactElement<Record<string, unknown>>);
    const press = (mounted: ReturnType<typeof open>) =>
        (
            mounted.find(
                ({ onClick, children, 'aria-label': label }) =>
                    Boolean(onClick) && (label === 'Sign out' || [children].flat().includes('Sign out')),
            ).onClick as () => void
        )();
    press(open());
    expect(signOut).toHaveBeenCalledExactlyOnceWith('7');

    for (const [what, card] of KEPT) {
        signOut.mockReset();
        phone = new Map([['books.act.1:7:carinderia:day.close:shop-1:card-1', JSON.stringify(card)]]);
        const mounted = open();
        press(mounted);
        expect(mounted.text(), what).toContain('Something is not saved yet. It goes from this phone. Sign out?');
        expect(signOut).not.toHaveBeenCalled();
        mounted.click('Keep');
        expect(mounted.text()).not.toContain('Something is not saved yet.');
        press(mounted);
        press(mounted);
        expect(signOut).toHaveBeenCalledExactlyOnceWith('7');
    }
});

it('nothing else signs out', () => {
    const root = 'resources/js';
    const files = readdirSync(root, { recursive: true, encoding: 'utf8' }).filter((name) =>
        /(?<!\.test)\.tsx?$/.test(name),
    );
    const filesWith = (words: RegExp) =>
        files.filter((name) => words.test(readFileSync(`${root}/${name}`, 'utf8'))).sort();
    expect(filesWith(/from '@\/lib\/signOut'/)).toEqual(['components/SignOut.tsx']);
    expect(filesWith(/['"`]\/logout/)).toEqual(['lib/signOut.ts']);
});
