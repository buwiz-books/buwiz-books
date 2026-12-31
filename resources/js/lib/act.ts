import { useEffect, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { getJsonHeaders } from '@/lib/csrf';
import { phoneStorage } from '@/lib/phoneStorage';
import { randomKey } from '@/lib/randomKey';
import type { ActView, Answer, Answers, Blanks, Outcome, Saved, Shown } from '@/types/act';
import { workspacePath, type SharedProps } from '@/types/books';

/** How long the phone waits. A later answer counts as none, and the next press asks with the same key. */
export const WAIT_MS = 30_000;
/** How long a person stops typing before the card looks. */
export const LOOK_AFTER_MS = 400;

const ANSWERS: Record<Answer['answer'], true> = {
    ready: true,
    done: true,
    already_done: true,
    already_taken_back: true,
    needs_blank: true,
    question: true,
    refused: true,
};

/** What a card is filled with. */
export interface Filling {
    blanks: Blanks;
    /** The `updated_at` of the shop that the blanks come from. Empty for a new shop and for every other card. */
    filledFrom: string;
}

/** What the page has now. A card that is open longer than that takes it over. */
export interface Offered {
    /** The value of a blank until the person changes it. */
    follows?: Blanks;
    /** The IDs that a choice offers, for the blanks as they are. */
    choices?: (blanks: Blanks) => Record<string, string[]>;
}

interface Kept extends Filling {
    key: string;
    answers: Answers;
    picked: string[];
}

export interface ActOptions {
    url: string;
    action: string;
    blanks: Blanks;
    filledFrom?: string;
    /** Where the phone keeps the key and the numbers. An action with a key of its own keeps nothing. */
    keepAs?: string;
    /** The only key that the action takes: an Undo has the ID of its receipt. */
    ownKey?: string;
}

/**
 * One card in front of the door. Section 6 of `docs/plans/blueprint/steps/step-1.md` has the table of what every answer
 * does with the key, the numbers and the card.
 *
 * Decided: the key and the numbers stay on the phone from the first press until the door shows the receipt of that key,
 * because only then is it known what was saved. The price is that a card that was left open is there again next time.
 */
export class Act {
    view: ActView;
    private readonly options: ActOptions;
    private key: string;
    private answers: Answers = {};
    private filledFrom: string;
    /** The blanks that the person changed. */
    private picked: string[] = [];
    private offered: Offered = {};
    /** A save went out, and the door has not said yet what became of it. */
    private isWaiting = false;
    /** Only the answer to the newest request counts. */
    private newest = 0;
    private timer: ReturnType<typeof setTimeout> | undefined;
    private show: (view: ActView) => void = () => {};

    constructor(options: ActOptions) {
        this.options = options;
        this.key = options.ownKey ?? `card-${randomKey()}`;
        this.filledFrom = options.filledFrom ?? '';
        this.view = { blanks: options.blanks, busy: false, shown: null, says: null };
    }

    /** Brings back what was kept, and looks what became of it. */
    open(show: (view: ActView) => void) {
        this.show = show;
        const kept = this.kept();
        if (kept) {
            this.key = kept.key;
            this.answers = kept.answers;
            this.filledFrom = kept.filledFrom;
            this.picked = kept.picked;
            this.isWaiting = true;
            this.set({ blanks: kept.blanks, says: { kind: 'no_answer' } });
        }
        if (kept || this.options.ownKey) void this.send('look');
    }

    /** An answer that nobody sees does not count, so the card asks again when it is opened. */
    close() {
        clearTimeout(this.timer);
        this.newest++;
        this.show = () => {};
    }

    /** With `filledFrom` the card becomes the one of another shop. */
    change(blanks: Blanks, filledFrom?: string) {
        if (this.view.busy) return;
        this.picked = [...new Set([...this.picked, ...Object.keys(blanks)])];
        const all = { ...this.view.blanks, ...blanks };
        if (this.view.says?.kind === 'changed' && filledFrom === undefined) {
            this.set({ blanks: all });
            return;
        }
        this.filledFrom = filledFrom ?? this.filledFrom;
        this.refill(all);
    }

    /** Takes over what the page has now. */
    follow(offered: Offered) {
        this.offered = offered;
        this.catchUp();
    }

    /** Fills the card with a shop as it is now. Nothing that was typed stays, on the card or on the phone. */
    load({ blanks, filledFrom }: Filling) {
        this.forget();
        this.isWaiting = false;
        this.picked = [];
        this.filledFrom = filledFrom;
        this.refill(blanks);
    }

    /**
     * Decided: a press saves only what the door has shown for exactly these blanks, and else it looks and shows it. The
     * reason is that a person sees the account before they save. The price is a second press for a fast thumb.
     */
    async press() {
        const kind = this.view.says?.kind;
        if (this.view.busy || kind === 'saved' || kind === 'changed') return;
        clearTimeout(this.timer);
        this.keep();
        this.set({ busy: true, says: null });
        await this.send('press');
    }

    /** Yes to the question on the card. */
    async yes() {
        const says = this.view.says;
        if (says?.kind !== 'question') return;
        switch (says.question.question) {
            case 'another_one':
                this.answers = { ...this.answers, another_one: true };
                break;
            case 'closed_month':
                this.answers = { ...this.answers, write_today: true };
                break;
            case 'look_again':
                break;
        }
        await this.press();
    }

    no() {
        this.set({ says: null });
    }

    /**
     * The next card, with a new key. The typed numbers stay when the receipt is not their save, or was taken back: then
     * the card carries `saved` with them, which is what the receipt says about the shop.
     */
    next(empty: Filling, saved: Filling = { blanks: {}, filledFrom: '' }) {
        const says = this.view.says;
        if (says?.kind !== 'saved') return;
        this.key = `card-${randomKey()}`;
        this.answers = {};
        if (isSaveOfTheCard(says)) {
            this.picked = [];
            this.filledFrom = empty.filledFrom;
            this.set({ blanks: empty.blanks, shown: null, says: null });
            this.catchUp();
        } else {
            this.filledFrom = saved.filledFrom;
            this.refill({ ...this.view.blanks, ...saved.blanks });
            this.catchUp();
        }
    }

    /** New blanks need a new look, and an answer to a question was about the old ones. */
    private refill(blanks: Blanks) {
        this.newest++;
        this.answers = {};
        this.set({ blanks, shown: null, says: null });
        clearTimeout(this.timer);
        this.timer = setTimeout(() => void this.send('look'), LOOK_AFTER_MS);
    }

    /**
     * Decided: while the answer to a save is missing, the card keeps what it sent, because other blanks under the same
     * key would hide that it was saved. The price is that a day or a choice that is over goes only with the next answer.
     */
    private catchUp() {
        const { blanks, busy, says } = this.view;
        if (this.isWaiting || busy || says?.kind === 'saved' || says?.kind === 'changed') return;
        const now = asOffered(blanks, this.offered, this.picked);
        if (Object.keys(now).some((name) => now[name] !== blanks[name])) this.refill(now);
    }

    private async send(why: 'look' | 'press') {
        const mine = ++this.newest;
        const seenHash = why === 'press' ? this.view.shown?.seen_hash : undefined;
        this.isWaiting ||= seenHash !== undefined;
        const outcome = await knock(this.options.url, {
            action: this.options.action,
            version: 1,
            repeat_key: this.key,
            save: seenHash !== undefined,
            seen_hash: seenHash ?? null,
            blanks: this.view.blanks,
            answers: this.answers,
        });
        if (mine !== this.newest) return;
        this.isWaiting &&= !isOfTheDoor(outcome);
        this.take(outcome, why === 'press');
        this.catchUp();
    }

    /**
     * Decided: a look without a press shows only what is ready or saved, because a number that is half typed is no
     * mistake yet. The price is that a question comes only at the press.
     */
    private take(outcome: Outcome, isPressed: boolean) {
        switch (outcome.answer) {
            case 'ready':
                if (this.isChanged(outcome)) return this.changed();
                this.set({ busy: false, shown: outcome, says: isPressed ? { kind: 'check' } : this.view.says });
                return;
            case 'done':
            case 'already_done':
            case 'already_taken_back':
                this.saved({ kind: 'saved', how: outcome.answer, receipt: outcome.receipt });
                return;
            case 'refused':
                if (outcome.receipt) {
                    this.saved({ kind: 'saved', how: 'other_values', receipt: outcome.receipt });
                } else if (isPressed) {
                    this.set({ busy: false, shown: null, says: { kind: 'refused', why: outcome.why } });
                }
                return;
            case 'needs_blank':
                if (isPressed) {
                    this.set({ busy: false, shown: null, says: { kind: 'needs_blank', blanks: outcome.blanks } });
                }
                return;
            case 'question':
                if (outcome.question === 'look_again' && this.isChanged(outcome)) return this.changed();
                if (isPressed) {
                    const shown = outcome.question === 'look_again' ? outcome : null;
                    this.set({ busy: false, shown, says: { kind: 'question', question: outcome } });
                }
                return;
            case 'none':
                if (isPressed) this.set({ busy: false, says: { kind: 'no_answer' } });
                return;
            case 'signed_out':
                if (isPressed) this.set({ busy: false, says: { kind: 'signed_out' } });
                return;
            case 'stopped':
                if (isPressed) this.set({ busy: false, says: { kind: 'stopped', why: outcome.why } });
                return;
        }
    }

    /**
     * Decided: a shop that was saved after this card was filled is not saved over, because the old values on the card
     * would undo that save. The price is that the person types again, also when the other save changed nothing.
     */
    private isChanged({ shop_now: now }: Shown): boolean {
        return (now?.updated_at ?? '') !== this.filledFrom;
    }

    private changed() {
        this.set({ busy: false, shown: null, says: { kind: 'changed' } });
    }

    private saved(says: Saved) {
        this.forget();
        this.set({ busy: false, shown: null, says });
    }

    private forget() {
        const { keepAs } = this.options;
        // Another tab can keep a card of its own there.
        if (keepAs && this.kept()?.key === this.key) phoneStorage.remove(keepAs);
    }

    private set(changes: Partial<ActView>) {
        this.view = { ...this.view, ...changes };
        this.show(this.view);
    }

    private keep() {
        const { keepAs } = this.options;
        const { key, answers, filledFrom, picked } = this;
        const kept: Kept = { key, blanks: this.view.blanks, answers, filledFrom, picked };
        if (keepAs) phoneStorage.set(keepAs, kept);
    }

    private kept(): Kept | null {
        const { keepAs } = this.options;
        return keepAs ? phoneStorage.get<Kept>(keepAs) : null;
    }
}

/** The blanks with what the page has now: a blank that the person left alone, and no choice that is gone. */
function asOffered(blanks: Blanks, { follows = {}, choices }: Offered, picked: string[]): Blanks {
    const now = { ...blanks };
    for (const name of Object.keys(follows)) if (!picked.includes(name)) now[name] = follows[name];
    for (const [name, ids] of Object.entries(choices?.(now) ?? {})) {
        if (!ids.includes(String(now[name]))) now[name] = '';
    }
    return now;
}

/** Whether the door itself answered, so that it is known what became of the save. */
function isOfTheDoor({ answer }: Outcome): boolean {
    switch (answer) {
        case 'ready':
        case 'done':
        case 'already_done':
        case 'already_taken_back':
        case 'needs_blank':
        case 'question':
        case 'refused':
            return true;
        case 'none':
        case 'signed_out':
        case 'stopped':
            return false;
    }
}

/** Whether the receipt is the save of the numbers on the card, and still stands. */
function isSaveOfTheCard({ how }: Saved): boolean {
    switch (how) {
        case 'done':
        case 'already_done':
            return true;
        case 'already_taken_back':
        case 'other_values':
            return false;
    }
}

/** Sends one knock. A failure of the server counts as no answer, because it does not say whether something was saved. */
async function knock(url: string, body: object): Promise<Outcome> {
    let response: Response;
    try {
        response = await fetch(url, {
            method: 'POST',
            headers: getJsonHeaders(),
            body: JSON.stringify(body),
            signal: AbortSignal.timeout(WAIT_MS),
        });
    } catch {
        return { answer: 'none' };
    }
    const answer: unknown = await response.json().catch(() => null);
    // The sign-in page of a public network answers 200 too.
    if (response.status === 200) return isAnswer(answer) ? answer : { answer: 'none' };
    if (response.status === 401) return { answer: 'signed_out' };
    if (response.status >= 400 && response.status < 500) {
        return { answer: 'stopped', why: (answer as { message?: string } | null)?.message ?? null };
    }
    return { answer: 'none' };
}

function isAnswer(value: unknown): value is Answer {
    const answer = (value as { answer?: unknown } | null)?.answer;
    return typeof answer === 'string' && Object.hasOwn(ANSWERS, answer);
}

export interface Card {
    view: ActView;
    act: Act;
}

/** The card of an action. The phone keeps it for this person in this business. */
export function useCard(action: string, { blanks, filledFrom }: Filling, offered: Offered): Card {
    const { auth, workspace } = usePage<SharedProps>().props;
    const slug = workspace?.slug ?? '';
    const card = useAct({
        url: workspacePath(slug, '/act'),
        action,
        blanks,
        filledFrom,
        keepAs: `books.act.1:${auth.user?.id}:${slug}:${action}`,
    });
    // After each drawing, because the page can have something new. It changes the card only when something is.
    useEffect(() => card.act.follow(offered));
    return card;
}

/** The Undo of the save with this receipt. */
export function useUndo(receiptId: string): Card {
    const { workspace } = usePage<SharedProps>().props;
    return useAct({
        url: workspacePath(workspace?.slug ?? '', '/act'),
        action: 'undo',
        blanks: { receipt: receiptId },
        ownKey: receiptId,
    });
}

function useAct(options: ActOptions): Card {
    const [act] = useState(() => new Act(options));
    const [view, setView] = useState(act.view);
    useEffect(() => {
        act.open(setView);
        return () => act.close();
    }, [act]);
    return { view, act };
}
