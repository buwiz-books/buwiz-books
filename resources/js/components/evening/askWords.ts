import { isSignedOut, WAIT_MS } from '@/lib/askPage';
import { getJsonHeaders, getPersonHeader } from '@/lib/csrf';
import type { AnswerToWords, Blanks, ReadOfWords, Words } from '@/types/act';

type Given = { [blank: string]: string | null | Array<Record<string, string | null>> };
interface Answer extends Partial<ReadOfWords> {
    action?: 'day.close' | 'cost.save';
    blanks?: Given;
}

/** A blank that the words leave open is an empty box. */
function asTyped(blanks: Given): Blanks {
    const line = (given: Record<string, string | null>) =>
        Object.fromEntries(Object.entries(given).map(([blank, value]) => [blank, value ?? '']));
    return Object.fromEntries(
        Object.entries(blanks).map(([blank, value]) => [blank, Array.isArray(value) ? value.map(line) : (value ?? '')]),
    );
}

/** Sends the words for a card. Nothing is saved by it, so the same words can go again. */
export async function askWords(
    url: string,
    userId: string | undefined,
    { turn_id, text }: Words,
    { shop, day }: Blanks,
): Promise<AnswerToWords> {
    let response: Response;
    try {
        response = await fetch(url, {
            method: 'POST',
            headers: { ...getJsonHeaders(), ...getPersonHeader(userId) },
            body: JSON.stringify({ text, day, shop, turn_id }),
            signal: AbortSignal.timeout(WAIT_MS),
        });
    } catch {
        return { kind: 'no_answer' };
    }
    const answer = (await response.json().catch(() => null)) as (Answer & { message?: string }) | null;
    if (isSignedOut(response)) return { kind: 'signed_out' };
    if (response.status >= 400 && response.status < 500) return { kind: 'stopped', why: answer?.message ?? null };
    // The sign-in page of a public network answers 200 too.
    if (!response.ok || typeof answer?.is_read !== 'boolean') return { kind: 'no_answer' };
    const { action = 'day.close', blanks = {}, is_read, new_people = [], open = [] } = answer;
    const { not_money = [], taken_back = [], weak = [] } = answer;
    const read = { is_read, new_people, open, not_money, taken_back, weak };
    return { kind: 'card', card: { action, blanks: asTyped(blanks), read } };
}

/** The words are on the card, and the person fills the boxes. */
export const NOT_READ: ReadOfWords = {
    is_read: false,
    new_people: [],
    open: [],
    not_money: [],
    taken_back: [],
    weak: [],
};
