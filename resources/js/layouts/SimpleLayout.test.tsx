import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { SimpleLayout } from './SimpleLayout';

const page = vi.hoisted(() => ({
    url: '/w/carinderia/today?from=phone#top',
    patch: vi.fn<(url: string, data: object) => void>(),
    props: { locale: 'fil', locale_chosen: true, workspace: null, workspaces: [] },
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({ Head: 'div', Link: 'a', router: { patch: page.patch }, usePage: () => page }));
vi.mock('@/hooks/useBreakpoint', () => ({ useIsTouch: () => true }));

afterEach(() => {
    page.props.locale_chosen = true;
    vi.unstubAllGlobals();
});

it('the question for the language sends the page that the person is on', () => {
    vi.stubGlobal('document', { documentElement: { lang: 'en' } });
    page.props.locale_chosen = false;
    const view = mount(<SimpleLayout title="Today">x</SimpleLayout>);
    view.click('Tagalog');
    expect(page.patch.mock.calls[0].slice(0, 2)).toEqual([
        '/account/language',
        { locale: 'fil', back: '/w/carinderia/today?from=phone' },
    ]);
});

it('gives the page the language of the person, and the next page English again', () => {
    const documentElement = { lang: 'en' };
    vi.stubGlobal('document', { documentElement });

    const view = mount(<SimpleLayout title="Aking account">x</SimpleLayout>);
    expect(documentElement.lang).toBe('fil');

    view.rerender(<p>Overview</p>);
    expect(documentElement.lang).toBe('en');
});

it('opens the menu under the header, which stays on the screen', () => {
    vi.stubGlobal('document', { documentElement: { lang: 'en' } });
    const view = mount(<SimpleLayout title="Aking account">x</SimpleLayout>);
    const panel = () => view.find((props) => props.id === 'simple-menu');
    expect(panel().hidden).toBe(true);

    (view.find((props) => props['aria-controls'] === 'simple-menu').onClick as () => void)();
    expect(panel().hidden).toBe(false);
    for (const name of ['absolute', 'top-full', 'overflow-y-auto']) expect(panel().className).toContain(name);

    const header = view.find((props) => String(props.className).startsWith('sticky top-0'));
    expect(renderToStaticMarkup(<header>{header.children as ReactNode}</header>)).toContain('id="simple-menu"');
});
