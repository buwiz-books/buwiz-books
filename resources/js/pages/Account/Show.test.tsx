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
    expect(renderToStaticMarkup(<Show />)).toContain('This phone');
    device.isTouch = false;
    expect(renderToStaticMarkup(<Show />)).not.toContain('This phone');
    expect(renderToStaticMarkup(<Show />)).toContain('id="language"');
});
