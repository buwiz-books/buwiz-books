import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import { SimpleMenu } from './SimpleMenu';

const page = vi.hoisted(() => ({
    props: { locale: 'en', workspace: null, workspaces: [{ slug: 'carinderia' }, { slug: 'carwash' }] },
}));

vi.mock('@inertiajs/react', () => ({ Link: 'a', router: {}, usePage: () => page }));

const menu = () => renderToStaticMarkup(<SimpleMenu />);
const links = () => [...menu().matchAll(/href="([^"]*)"/g)].map(([, href]) => href);

afterEach(() => {
    page.props.locale = 'en';
    page.props.workspaces = [{ slug: 'carinderia' }, { slug: 'carwash' }];
});

it('the_menu_has_one_line_for_the_bookkeeper', () => {
    expect(links().filter((href) => href.startsWith('/w/'))).toEqual(['/w/carinderia']);
    expect(menu()).toContain('For the bookkeeper');
});

it('has no line for the bookkeeper without books', () => {
    page.props.workspaces = [];
    expect(links()).toEqual(['/account#language', '/account#phone']);
});

it('speaks the language of the person', () => {
    page.props.locale = 'fil';
    expect(menu()).toContain('Para sa bookkeeper');
});
