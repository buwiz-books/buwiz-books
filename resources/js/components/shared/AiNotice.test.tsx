import { usePage } from '@inertiajs/react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { AiModelMissing, AiTurnedOff } from './AiNotice';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: vi.fn(),
}));

function shown(role: string, is_practice = false) {
    const props = { workspace: { slug: 'acme', role, is_practice } };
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

it.each(['owner', 'viewer'])('says in a practice business that there is no AI connection: %s', (role) => {
    const only = 'This business is only for practice. Nothing goes out, so no AI connection can be added.';
    expect(shown(role, true)).toEqual({ text: `${only} Notes are off. ${only}`, links: 0 });
});
