import { afterEach, describe, expect, it, vi } from 'vitest';
import { readQuestion, runnableOperations } from './activity';
import contract from './contract.json';
import { parseOperations } from './operations';

// contract.json is a recorded sample of what the server sends for the demo workspace. tests/assistant_page_contract.rs fails when the server sends something else.
const { listed, released, choices, results } = contract;
const read = {
    thread: crypto.randomUUID(),
    turn: crypto.randomUUID(),
    message: { kind: 'question' as const, question: 'Activity' },
};

function answer(result: unknown) {
    using fetch = vi.spyOn(globalThis, 'fetch');
    const { thread, turn } = read;
    fetch.mockResolvedValueOnce(
        Response.json({ version: 2, thread, turn, invocation: crypto.randomUUID(), elapsed_ms: 5, result }),
    );
    return readQuestion('demo', read, new AbortController().signal);
}

afterEach(() => {
    vi.restoreAllMocks();
});

describe('A recorded sample of what the server sends', () => {
    it('lists every operation, and runs every released one that has a card', () => {
        const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
        const operations = parseOperations(listed);
        expect(operations.map((op) => op.id)).toEqual(listed.operations.map((op) => op.id));
        expect(operations).toHaveLength(13);
        expect(released.operations).toHaveLength(12);
        // Items to review have their own list outside the chat.
        const withCard = released.operations.map((op) => op.id).filter((id) => !id.startsWith('exceptions.'));
        expect(runnableOperations(released, operations)).toEqual(withCard);
        expect(warn).not.toHaveBeenCalled();
    });

    it.each(Object.entries(choices))('answers the choice for %s', async (_, choice) => {
        const reply = await answer(choice);
        const { kind, missing } = choice as { kind: string; missing?: string[] };
        const start = expect.stringMatching(/^(Run an activity first|Open Explore ledger)/);
        if (kind === 'unavailable' || missing?.[0] === 'scope' || missing?.[0] === 'plan')
            expect(reply).toEqual({ error: start, fallback: true });
        else expect(reply).toMatchObject({ pending: { kind: 'choose', missing } });
    });

    it.each(Object.entries(results))('shows %s', async (_, result) => {
        const reply = await answer(result);
        if (result.operation === 'codemode.query') expect(reply).toMatchObject({ queryResult: result });
        else expect(reply).toMatchObject({ readings: [result] });
    });
});
