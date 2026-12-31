import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import Login from './Login';

const RESTARTING = 'Books is restarting. Try again in a moment.';

vi.mock('@inertiajs/react', () => ({
    Head: 'div',
    Link: 'a',
    usePage: () => ({ props: { sign_up_open: false } }),
    useForm: (data: object) => ({ data, setData: vi.fn(), errors: { email: RESTARTING }, processing: false }),
}));
vi.mock('@/components/ThemeContext', () => ({ useTheme: () => ({ mode: 'light', cycle: vi.fn() }) }));

it.each([false, true])('says why no code was sent, on the page for the code: %s', (otpSent) => {
    const page = renderToStaticMarkup(<Login otpSent={otpSent} otpEmail="jen@books.test" initialTab="otp" />);
    expect(page.split(RESTARTING)).toHaveLength(2);
});
