import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { brokenIds } from '@/components/evening/testEvening';
import { tellSaved } from '@/lib/atHand';
import { SimpleLayout } from './SimpleLayout';

const page = vi.hoisted(() => ({
    url: '/w/carinderia/today?from=phone#top',
    patch: vi.fn<(url: string, data: object) => void>(),
    props: {
        auth: { user: { id: '7' } },
        locale: 'fil',
        locale_chosen: true,
        workspace: null,
        workspaces: [],
        at_hand: null as { waiting: number; standing: number } | null,
    },
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({ Head: 'div', Link: 'a', router: { patch: page.patch }, usePage: () => page }));
vi.mock('@/hooks/useBreakpoint', () => ({ useIsTouch: () => true }));

afterEach(() => {
    page.props.locale_chosen = true;
    page.props.locale = 'fil';
    page.props.at_hand = null;
    page.url = '/w/carinderia/today?from=phone#top';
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

describe('the way to a question that waits', () => {
    const listens = { addEventListener: () => {}, removeEventListener: () => {} };
    const settle = () => new Promise((done) => setTimeout(done, 0));
    let waiting: number | null = 0;

    async function open(given: number) {
        waiting = given;
        page.props.locale = 'en';
        page.props.at_hand = { waiting: given, standing: 0 };
        vi.stubGlobal('document', { documentElement: { lang: 'en' }, visibilityState: 'visible', ...listens });
        vi.stubGlobal('window', listens);
        vi.stubGlobal('fetch', async (url: string) => {
            expect(url).toBe('/today/at-hand');
            if (waiting === null) throw new TypeError('Failed to fetch');
            return new Response(JSON.stringify({ waiting, standing: 0 }));
        });
        const view = mount(<SimpleLayout title="Today">x</SimpleLayout>);
        await settle();
        return view;
    }

    it('comes with a save, stays without internet, and goes with the answer', async () => {
        const view = await open(0);
        expect(view.text()).not.toContain('for you');
        for (const [now, line] of [
            [1, '1 question for you'],
            [2, '2 questions for you'],
            [null, '2 questions for you'],
            [0, null],
        ] as const) {
            waiting = now;
            tellSaved();
            await settle();
            expect(brokenIds(view)).toEqual([]);
            if (line) expect(view.text()).toContain(line);
            else expect(view.text()).not.toContain('for you');
        }
    });

    it('follows the next visit', async () => {
        const view = await open(1);
        page.props.at_hand = { waiting: 0, standing: 0 };
        view.rerender(<SimpleLayout title="Today">x</SimpleLayout>);
        expect(view.text()).not.toContain('for you');
    });

    it('is not on the page that asks', async () => {
        page.url = '/today';
        expect((await open(1)).text()).not.toContain('for you');
    });
});
