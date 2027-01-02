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
    expect(renderToStaticMarkup(<Show phones={[]} pushKey={null} />)).toContain('This phone');
    device.isTouch = false;
    expect(renderToStaticMarkup(<Show phones={[]} pushKey={null} />)).not.toContain('This phone');
    expect(renderToStaticMarkup(<Show phones={[]} pushKey={null} />)).toContain('id="language"');
});

it('has the part for knocks only when this server knocks, or a phone is on the list', () => {
    const phone = { id: 'phone-1', name: 'Android', mark: 'a' };
    const show = (phones: (typeof phone)[], pushKey: string | null) =>
        renderToStaticMarkup(<Show phones={phones} pushKey={pushKey} />);
    expect(show([], null)).not.toContain('My phones');
    expect(show([], 'key')).toContain('My phones');
    // An ID stands once on the page, with two phones too.
    const page = show([phone, { ...phone, id: 'phone-2', mark: 'b' }], 'key');
    const ids = [...page.matchAll(/ id="([^"]*)"/g)].map(([, id]) => id);
    expect(ids).toContain('phones');
    expect(new Set(ids).size).toBe(ids.length);
    // Push was turned off, and the phone can still be removed.
    expect(show([phone], null)).toContain('Remove: Android');
});
