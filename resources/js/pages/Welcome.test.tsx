import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, expect, it, vi } from 'vitest';
import Welcome from './Welcome';

const page = vi.hoisted(() => ({ props: { auth: { user: null as object | null }, sign_up_open: true } }));

vi.mock('@inertiajs/react', () => ({ Head: () => null, Link: 'a', usePage: () => page }));
vi.mock('@/components/ThemeContext', () => ({ useTheme: () => ({ resolved: 'light', setMode: vi.fn() }) }));

beforeEach(() => {
    page.props = { auth: { user: null }, sign_up_open: true };
});

it('offers an account while sign up is open', () => {
    const html = renderToStaticMarkup(<Welcome />);

    expect(html).toContain('href="/register"');
    expect(html).toContain('Create an account');
});

it('offers only sign in while sign up is closed', () => {
    page.props.sign_up_open = false;
    const html = renderToStaticMarkup(<Welcome />);

    expect(html).not.toContain('href="/register"');
    expect(html).toContain('Sign in');
});

it('takes a signed-in person to their books', () => {
    page.props.auth.user = { id: 1 };
    const html = renderToStaticMarkup(<Welcome />);

    expect(html).not.toContain('href="/register"');
    expect(html).not.toContain('Sign in');
    expect(html).toContain('Open Buwiz Books');
});

it('marks linking as coming soon wherever it is offered', () => {
    const html = renderToStaticMarkup(<Welcome />);

    expect(html.match(/Coming soon/g)).toHaveLength(2);
});
