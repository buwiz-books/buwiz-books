import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { SimpleLayout } from './SimpleLayout';

const page = vi.hoisted(() => ({ props: { locale: 'fil', locale_chosen: true, workspace: null, workspaces: [] } }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({ Head: 'div', Link: 'a', router: {}, usePage: () => page }));

afterEach(() => vi.unstubAllGlobals());

it('gives the page the language of the person, and the next page English again', () => {
    const documentElement = { lang: 'en' };
    vi.stubGlobal('document', { documentElement });

    const view = mount(<SimpleLayout title="Aking account">x</SimpleLayout>);
    expect(documentElement.lang).toBe('fil');

    view.rerender(<p>Overview</p>);
    expect(documentElement.lang).toBe('en');
});
