import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import { SimpleMenu } from './SimpleMenu';

const page = vi.hoisted(() => {
    const workspaces = [
        { id: '1', slug: 'carinderia', name: 'Carinderia' },
        { id: '2', slug: 'carwash', name: 'Carwash' },
    ];
    return {
        all: workspaces,
        props: { locale: 'en', workspace: null, workspaces, last_workspace_id: null as string | null },
    };
});

const device = vi.hoisted(() => ({ isTouch: true }));

vi.mock('@inertiajs/react', () => ({ Link: 'a', router: {}, usePage: () => page }));
vi.mock('@/hooks/useBreakpoint', () => ({ useIsTouch: () => device.isTouch }));

const menu = () => renderToStaticMarkup(<SimpleMenu />);
const links = () => [...menu().matchAll(/href="([^"]*)"/g)].map(([, href]) => href);

afterEach(() => {
    device.isTouch = true;
    page.props.locale = 'en';
    page.props.workspaces = page.all;
    page.props.last_workspace_id = null;
});

it('the_menu_has_one_line_for_the_bookkeeper', () => {
    expect(links().filter((href) => href.startsWith('/w/'))).toEqual(['/w/carinderia']);
    expect(menu()).toContain('For the bookkeeper');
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
    expect(links()).toEqual(['/account#language', '/w/carinderia']);
});

it('speaks the language of the person', () => {
    page.props.locale = 'fil';
    expect(menu()).toContain('Para sa bookkeeper');
});
