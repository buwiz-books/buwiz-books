import { expect, it } from 'vitest';
import { readMachineJson, requestErrorMessage } from './requestError';

async function shown(request: Promise<Response>) {
    try {
        await readMachineJson(await request);
        return null;
    } catch (error) {
        return requestErrorMessage(error, 'Could not finalize');
    }
}

it("shows the server's reason, or the general text when there is none", async () => {
    const refused = Response.json({ message: 'Period locked: 2026-11-30' }, { status: 422 });
    expect(await shown(Promise.resolve(refused))).toBe('Period locked: 2026-11-30');
    expect(await shown(Promise.resolve(Response.json({ error: 'Not allowed' }, { status: 403 })))).toBe('Not allowed');
    expect(await shown(Promise.resolve(new Response('<h1>Bad gateway</h1>', { status: 502 })))).toBe(
        'Could not finalize',
    );
    expect(await shown(Promise.reject(new TypeError('Failed to fetch')))).toBe('Could not finalize');
});

it('shows the general text when the server failed', async () => {
    const failed = Response.json({ message: 'Server Error' }, { status: 500 });
    expect(await shown(Promise.resolve(failed))).toBe('Could not finalize');
});

it('says to wait when there were too many requests', async () => {
    const limited = Response.json({ message: 'Too Many Attempts.' }, { status: 429 });
    expect(await shown(Promise.resolve(limited))).toBe('Too many requests. Try again in a minute.');
});

it('returns the body of an accepted request', async () => {
    expect(await readMachineJson(Response.json({ matched_count: 2 }))).toEqual({ matched_count: 2 });
});
