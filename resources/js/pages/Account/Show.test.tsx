import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import Show from './Show';

const page = vi.hoisted(() => ({
    url: '/account',
    props: { locale: 'en', locale_chosen: true, workspace: null, workspaces: [], auth: { user: { name: 'Jen' } } },
}));
const device = vi.hoisted(() => ({ isTouch: true }));

vi.mock('@inertiajs/react', () => ({ Head: 'div', Link: 'a', router: {}, usePage: () => page }));
vi.mock('@/hooks/useBreakpoint', () => ({ useIsTouch: () => device.isTouch }));

it('has the part for the phone only on a phone or tablet', () => {
    expect(renderToStaticMarkup(<Show phones={[]} knock={null} />)).toContain('This phone');
    device.isTouch = false;
    expect(renderToStaticMarkup(<Show phones={[]} knock={null} />)).not.toContain('This phone');
    expect(renderToStaticMarkup(<Show phones={[]} knock={null} />)).toContain('id="language"');
});

/** The table "When the page offers the knock" of section 14 in `docs/plans/blueprint/steps/step-1.md`. */
it('has the part for knocks only for a person whom a shop asks, or who has a phone', () => {
    const phone = { id: 'phone-1', name: 'Android', mark: 'a' };
    const offer = { key: 'key', shops: ['shop-1'], marks: [] };
    const show = (phones: (typeof phone)[], knock: typeof offer | null) =>
        renderToStaticMarkup(<Show phones={phones} knock={knock} />);
    expect(show([], null)).not.toContain('My phones');
    expect(show([], offer)).toContain('My phones');
    expect(show([phone], null)).toContain('Remove');
    // An ID stands once on the page, with two phones too.
    const page = show([phone, { ...phone, id: 'phone-2', mark: 'b' }], offer);
    const ids = [...page.matchAll(/ id="([^"]*)"/g)].map(([, id]) => id);
    expect(ids).toContain('phones');
    expect(new Set(ids).size).toBe(ids.length);
});
