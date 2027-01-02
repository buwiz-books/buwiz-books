import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { SimpleMenu } from './SimpleMenu';

const page = vi.hoisted(() => {
    const workspaces = [
        { id: '1', slug: 'carinderia', name: 'Carinderia' },
        { id: '2', slug: 'carwash', name: 'Carwash' },
    ];
    return {
        all: workspaces,
        url: '/account',
        props: {
            auth: { user: { id: '7' } },
            locale: 'en',
            workspace: null as object | null,
            workspaces,
            last_workspace_id: null as string | null,
        },
    };
});

const signOut = vi.hoisted(() => vi.fn());
const signingOut = vi.hoisted(() => ({ is: false }));
vi.mock('@/lib/signOut', () => ({ signOut, useIsSigningOut: () => signingOut.is }));

const device = vi.hoisted(() => ({ isTouch: true }));

vi.mock('@inertiajs/react', () => ({ Link: 'a', router: {}, usePage: () => page }));
vi.mock('@/hooks/useBreakpoint', () => ({ useIsTouch: () => device.isTouch }));

const NOTHING = { waiting: 0, standing: 0 };
const menu = (atHand = NOTHING) => renderToStaticMarkup(<SimpleMenu atHand={atHand} />);
const links = () => [...menu().matchAll(/href="([^"]*)"/g)].map(([, href]) => href);

afterEach(() => {
    device.isTouch = true;
    page.url = '/account';
    page.props.locale = 'en';
    page.props.workspace = null;
    page.props.workspaces = page.all;
    page.props.last_workspace_id = null;
});

it('the_menu_has_one_line_for_the_bookkeeper', () => {
    expect(links().filter((href) => /^\/w\/[^/]*$/.test(href))).toEqual(['/w/carinderia']);
    expect(menu()).toContain('For the bookkeeper');
});

it('opens Today of the business of the page, or of the one for the bookkeeper', () => {
    expect(links()[0]).toBe('/w/carinderia/today');
    page.props.last_workspace_id = '2';
    expect(links()[0]).toBe('/w/carwash/today');
    page.props.workspace = page.all[0];
    expect(links()[0]).toBe('/w/carinderia/today');
});

it('marks Today as the current page only on Today', () => {
    page.props.workspace = page.all[0];
    for (const [url, count] of [
        ['/w/carinderia/today?from=phone', 1],
        ['/w/carinderia/shop', 0],
        ['/account', 0],
    ] as const) {
        page.url = url;
        expect(menu().split('aria-current="page"')).toHaveLength(count + 1);
    }
    page.url = '/w/carinderia/today';
    expect(menu()).toMatch(/href="\/w\/carinderia\/today" aria-current="page"/);
});

it('opens the business that the person opened last', () => {
    page.props.last_workspace_id = '2';
    expect(links()).toContain('/w/carwash');
});

it('names the business it opens when there are several', () => {
    for (const [lastId, name] of [
        [null, 'Carinderia'],
        ['1', 'Carinderia'],
        ['2', 'Carwash'],
        ['left', 'Carinderia'],
    ]) {
        page.props.last_workspace_id = lastId;
        expect(menu()).toContain(`For the bookkeeper: ${name}`);
    }
    page.props.workspaces = page.all.slice(1);
    expect(links()).toContain('/w/carwash');
    expect(menu()).not.toContain('For the bookkeeper:');
});

it('has no line for the bookkeeper without books', () => {
    page.props.workspaces = [];
    expect(links()).toEqual(['/account#language', '/account#phone']);
});

it('has the line for the phone only on a phone or tablet', () => {
    expect(links()).toContain('/account#phone');
    device.isTouch = false;
    expect(links()).toEqual(['/w/carinderia/today', '/today', '/account#language', '/w/carinderia']);
});

it('has the line of all businesses with two or more, or with something to answer or to forget', () => {
    page.url = '/today';
    expect(menu()).toMatch(/href="\/today" aria-current="page"/);
    expect(menu()).toContain('All my businesses');
    page.props.workspaces = page.all.slice(1);
    expect(links()).not.toContain('/today');
    for (const atHand of [
        { waiting: 1, standing: 0 },
        { waiting: 0, standing: 1 },
    ])
        expect(menu(atHand)).toContain('href="/today"');
});

it('signs out the person of the page', () => {
    mount(<SimpleMenu atHand={NOTHING} />).click('Sign out');
    expect(signOut).toHaveBeenCalledWith('7');
    signingOut.is = true;
    expect(menu()).toMatch(/aria-disabled="true"[^>]*>.*One moment…/);
    signingOut.is = false;
});

it('speaks the language of the person', () => {
    page.props.locale = 'fil';
    expect(menu()).toContain('Para sa bookkeeper');
    expect(menu()).toContain('Ngayong araw');
});
