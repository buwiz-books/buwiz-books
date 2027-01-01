import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { AppLayout } from './AppLayout';

const page = vi.hoisted(() => ({ props: { locale: 'en', workspace: { is_practice: false } } }));

vi.mock('@inertiajs/react', () => ({ usePage: () => page }));
vi.mock('@/components/AppSidebar', () => ({ AppSidebar: () => null }));

it.each([
    [false, '3.5rem'],
    [true, '5.5rem'],
])('tells the page how much stands above it, for a practice business: %s', (isPractice, height) => {
    page.props.workspace.is_practice = isPractice;
    const html = renderToStaticMarkup(<AppLayout>Page</AppLayout>);
    expect(html).toContain(`[--above-page:${height}]`);
    expect(html.includes('Practice. Nothing goes out.')).toBe(isPractice);
});
