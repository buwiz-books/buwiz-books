import { afterEach, expect, it, vi } from 'vitest';
import { postJson } from './requests';

afterEach(() => vi.unstubAllGlobals());

it('sends the token of the cookie when the page has no meta tag', async () => {
    const fetchMock = vi.fn(async (_url: string, _init: RequestInit) => new Response('{"imported":1}'));
    vi.stubGlobal('fetch', fetchMock);
    vi.stubGlobal('document', { querySelector: () => null, cookie: 'theme=dark; XSRF-TOKEN=abc%3D' });

    const data = await postJson('/w/acme/accounts/import', { rows: [] }, 'Import failed.');

    expect(data).toEqual({ imported: 1 });
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe('/w/acme/accounts/import');
    expect(init).toMatchObject({ method: 'POST', body: '{"rows":[]}', headers: { 'X-XSRF-TOKEN': 'abc=' } });
});

it('shows why the server refused a request', async () => {
    const answers = [new Response('{"message":"Row 9: no name"}', { status: 422 }), new Response('', { status: 500 })];
    vi.stubGlobal('fetch', async () => answers.shift());

    await expect(postJson('/import', {}, 'Import failed.')).rejects.toThrow('Row 9: no name');
    await expect(postJson('/import', {}, 'Import failed.')).rejects.toThrow('Import failed.');
});
