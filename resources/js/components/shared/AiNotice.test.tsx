import { usePage } from '@inertiajs/react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { AiModelMissing, AiTurnedOff } from './AiNotice';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: vi.fn(),
}));

function shown(role: string) {
    const props = { workspace: { slug: 'acme', role } };
    vi.mocked(usePage).mockReturnValue({ props } as unknown as ReturnType<typeof usePage>);
    const html = renderToStaticMarkup(
        <>
            <AiModelMissing /> <AiTurnedOff>Notes are off.</AiTurnedOff>
        </>,
    );
    return { text: html.replace(/<[^>]+>/g, ''), links: html.split('href="/w/acme/settings?tab=ai"').length - 1 };
}

it('leads only people who may change AI settings to them', () => {
    for (const role of ['owner', 'admin'])
        expect(shown(role)).toEqual({
            text: 'Choose a text model in AI settings. Notes are off. Open AI settings',
            links: 2,
        });
    for (const role of ['accountant', 'bookkeeper', 'viewer'])
        expect(shown(role)).toEqual({
            text: 'Ask an admin to set a default text model in AI settings. Notes are off.',
            links: 0,
        });
});
