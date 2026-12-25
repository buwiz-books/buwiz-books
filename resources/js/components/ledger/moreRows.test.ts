import { afterEach, describe, expect, it, vi } from 'vitest';
import { fetchMoreRows } from './moreRows';

function answer(status: number, body: unknown) {
    vi.stubGlobal(
        'fetch',
        vi.fn(async () => new Response(typeof body === 'string' ? body : JSON.stringify(body), { status })),
    );
}

afterEach(() => vi.unstubAllGlobals());

describe('fetchMoreRows', () => {
    const page = { transactions: [{ id: 'payment' }], has_more: true };

    it('returns the next rows', async () => {
        answer(200, page);

        await expect(fetchMoreRows('/more', () => true)).resolves.toEqual(page);
    });

    it('says why there are no rows', async () => {
        answer(500, '<html>');
        await expect(fetchMoreRows('/more', () => true)).rejects.toThrow('Could not load more transactions (500).');

        answer(403, { message: 'You left this workspace.' });
        await expect(fetchMoreRows('/more', () => true)).rejects.toThrow('You left this workspace.');

        answer(200, '<html>');
        await expect(fetchMoreRows('/more', () => true)).rejects.toThrow('Could not load more transactions (200).');
    });

    it('says when the server cannot be reached', async () => {
        vi.stubGlobal('fetch', vi.fn().mockRejectedValue(new TypeError('Failed to fetch')));

        await expect(fetchMoreRows('/more', () => true)).rejects.toThrow(
            'Could not reach the server. Check your connection and try again.',
        );
    });

    it('returns nothing when the list changed before the answer came', async () => {
        for (const status of [200, 500]) {
            answer(status, page);

            await expect(fetchMoreRows('/more', () => false)).resolves.toBeNull();
        }
    });
});
