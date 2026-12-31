import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { AddToHomeScreen } from './AddToHomeScreen';

const page = vi.hoisted(() => ({ props: { locale: 'en' } }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({ usePage: () => page }));

afterEach(() => vi.unstubAllGlobals());

it.each([
    ['en', 'No Share button? Tap ••• first.'],
    ['fil', 'Walang Share? Pindutin muna ang •••.'],
])('says where Share is on a newer iPhone: %s', (locale, text) => {
    page.props.locale = locale;
    vi.stubGlobal('window', { matchMedia: () => ({ matches: false }) });
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X)' });
    expect(mount(<AddToHomeScreen />).text()).toContain(text);
});
