import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { AppLayout } from './AppLayout';

const page = vi.hoisted(() => ({
    url: '/w/carinderia',
    props: { locale: 'en', workspace: { is_practice: false }, at_hand: { waiting: 0, standing: 0 } },
}));

vi.mock('@inertiajs/react', () => ({ Link: 'a', usePage: () => page }));
vi.mock('@/components/AppSidebar', () => ({ AppSidebar: () => null }));

it.each([
    [false, 0, '3.5rem'],
    [true, 0, '5.5rem'],
    [false, 1, '6.25rem'],
    [true, 2, '8.25rem'],
])('tells the page how much stands above it, for practice: %s, with %i questions', (isPractice, waiting, height) => {
    page.props.at_hand.waiting = waiting;
    page.props.workspace.is_practice = isPractice;
    const html = renderToStaticMarkup(<AppLayout>Page</AppLayout>);
    expect(html).toContain(`[--above-page:${height}]`);
    expect(html.includes('Practice. Nothing goes out.')).toBe(isPractice);
    expect(html.includes('href="/today"')).toBe(waiting > 0);
});
