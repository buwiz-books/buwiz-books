import { useEffect, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { isSignedOut } from '@/lib/askPage';
import { getJsonHeaders } from '@/lib/csrf';
import { phoneStorage } from '@/lib/phoneStorage';
import { randomKey } from '@/lib/randomKey';
import type { ActView, Answer, Answers, Blanks, Outcome, Saved, Says, Shown } from '@/types/act';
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
    /** Of a save without an answer: the card comes back locked, with what the same request needs. */
    isLocked: boolean;
    shown: Shown | null;
}

export interface ActOptions {
    url: string;
    action: string;
    blanks: Blanks;
    filledFrom?: string;
    /** The name of this kind of card on the phone. An action with a key of its own keeps nothing. */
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
 *
 * Decided: the phone keeps each card under its own key, because two tabs can each have a card without an answer. The
 * price is an index for each kind of card, and that a page shows one kept card at a time: locked first, then the oldest.
 *
 * Decided: while the answer to a save is missing, the card is locked and offers the same request again, because other
 * blanks under its key would hide what was saved. The price is that another card starts only after `leave`.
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
    /** Nobody changed or pressed anything yet. */
    private isStarting = true;
    /** Only the answer to the newest request counts. */
    private newest = 0;
    private timer: ReturnType<typeof setTimeout> | undefined;
    private show: (view: ActView) => void = () => {};

    constructor(options: ActOptions) {
        this.options = options;
        this.key = options.ownKey ?? `card-${randomKey()}`;
        this.filledFrom = options.filledFrom ?? '';
        this.view = { blanks: options.blanks, busy: false, isLocked: false, canLeave: false, shown: null, says: null };
    }

    /** Whether the phone really keeps this card, so that a page that is left does not lose it. */
    get isKept(): boolean {
        return this.kept() !== null;
    }

    /** Whether nobody typed, pressed or kept anything on this card, so that a newer one may take its place. */
    get isUntouched(): boolean {
        return this.isStarting && !this.view.says && this.picked.length === 0 && !this.isKept;
    }

    /** Brings back what was kept, and looks what became of it. */
    open(show: (view: ActView) => void) {
        this.show = show;
        const cards = this.keys().flatMap((key) => this.kept(key) ?? []);
        const kept = cards.find((card) => card.isLocked) ?? cards.at(0);
        if (kept) this.bringBack(kept);
        if (kept || this.options.ownKey) void this.send('look');
    }

    /** An answer that nobody sees does not count, so the card asks again when it is opened. */
    close() {
        clearTimeout(this.timer);
        this.newest++;
        this.show = () => {};
    }

    change(blanks: Blanks) {
        if (this.view.busy || this.view.isLocked) return;
        this.picked = [...new Set([...this.picked, ...Object.keys(blanks)])];
        const all = { ...this.view.blanks, ...blanks };
        if (this.view.says?.kind === 'changed') this.replace({ blanks: all, says: this.view.says });
        else this.refill({ blanks: all });
        this.isStarting = false;
    }

    /**
     * Decided: a card takes over what the page has now only when it starts and when the person changes a blank, because an
     * answer belongs to exactly the card that was sent. The price is that a card keeps a day that is over until then.
     */
    follow(offered: Offered) {
        this.offered = offered;
        const { blanks, says } = this.view;
        // An untouched card is made again with `renew`.
        if (!this.isStarting || says || this.isUntouched) return;
        const now = asOffered(blanks, offered, this.picked);
        if (Object.keys(now).some((name) => now[name] !== blanks[name])) this.refill({ blanks: now });
    }

    /** An untouched card is always the card that a fresh page would show. Every other card stays. */
    renew({ blanks, filledFrom }: Filling) {
        const now = this.view.blanks;
        const isSame =
            filledFrom === this.filledFrom && Object.keys(blanks).every((name) => blanks[name] === now[name]);
        if (this.isUntouched && !isSame) this.replace({ blanks, filledFrom });
    }

    /** The card of a shop as it is now, or of a new one, with a new key. Nothing stays of the card before it. */
    load({ blanks, filledFrom }: Filling) {
        if (this.view.busy || this.view.isLocked) return;
        if (!this.kept()?.isLocked) this.forget();
        this.refill({ key: `card-${randomKey()}`, blanks, filledFrom, picked: [] });
    }

    /**
     * Decided: a press saves only what the door has shown for exactly these blanks, and else it looks and shows it. The
     * reason is that a person sees the account before they save. The price is a second press for a fast thumb.
     */
    async press() {
        const kind = this.view.says?.kind;
        if (this.view.busy || kind === 'saved' || kind === 'changed') return;
        clearTimeout(this.timer);
        this.isStarting = false;
        // Another tab has the same card, and waits for the answer to its save.
        const kept = this.kept();
        if (kept?.isLocked && !this.view.isLocked) return this.bringBack(kept);
        // A reload before the answer finds the card locked, when this press saves.
        this.keep(this.view.shown !== null);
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
        const key = `card-${randomKey()}`;
        if (isSaveOfTheCard(says)) this.replace({ ...empty, key, picked: [] });
        else this.refill({ key, blanks: { ...this.view.blanks, ...saved.blanks }, filledFrom: saved.filledFrom });
    }

    /**
     * Decided: a locked card has one way out, after a second try without an answer, because a door that keeps failing
     * would hold back every other card. The price is that a card that was saved can be typed again: then the door asks
     * "another one?" for a cost, and refuses the name of a shop.
     */
    leave(empty: Filling) {
        if (this.view.busy || !this.view.canLeave) return;
        this.forget();
        this.replace({ ...empty, key: `card-${randomKey()}`, picked: [] });
    }

    /**
     * Decided: only here the blanks are replaced as a whole, and every answer that is still on its way is ignored from
     * then on, because it belongs to the card before. The price is that the new card looks again.
     */
    private replace(card: Partial<Kept> & { blanks: Blanks; says?: Says }) {
        this.newest++;
        clearTimeout(this.timer);
        this.key = card.key ?? this.key;
        this.answers = card.answers ?? {};
        this.filledFrom = card.filledFrom ?? this.filledFrom;
        this.picked = card.picked ?? this.picked;
        const { isLocked = false, shown = null, says = null } = card;
        this.isStarting = !isLocked;
        const blanks = isLocked ? card.blanks : asOffered(card.blanks, this.offered, this.picked);
        this.set({ blanks, isLocked, canLeave: false, shown, says });
        // Once the phone keeps a card, it keeps what is on the card now. The lock of another tab stays.
        if (this.kept()?.isLocked === false) this.keep(false);
    }

    /** New blanks need a new look, and an answer to a question was about the old ones. */
    private refill(card: Partial<Kept> & { blanks: Blanks }) {
        this.replace(card);
        this.timer = setTimeout(() => void this.send('look'), LOOK_AFTER_MS);
    }

    private async send(why: 'look' | 'press') {
        const mine = ++this.newest;
        const seenHash = why === 'press' ? this.view.shown?.seen_hash : undefined;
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
        if (seenHash !== undefined || this.view.isLocked) this.lock(outcome, seenHash !== undefined);
        this.take(outcome, why === 'press');
    }

    /** Locks the card when the answer to a save is missing, and opens it when it is known what was saved. */
    private lock(outcome: Outcome, isSave: boolean) {
        const isLocked = this.view.isLocked ? !isAfterTheReceipt(outcome, isSave) : outcome.answer === 'none';
        const canLeave = isLocked && (this.view.canLeave || (this.view.isLocked && isSave));
        this.set({ isLocked, canLeave });
        if (this.kept()) this.keep(isLocked);
    }

    /**
     * Decided: a look without a press shows only what is ready or saved, because a number that is half typed is no
     * mistake yet. The price is that a question comes only at the press.
     */
    private take(outcome: Outcome, isPressed: boolean) {
        switch (outcome.answer) {
            case 'ready':
                if (this.view.isLocked) return;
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
                if (isPressed && this.view.isLocked) {
                    this.set({ busy: false, says: { kind: 'no_answer' } });
                } else if (isPressed) {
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

    private bringBack(kept: Kept) {
        this.replace({ ...kept, says: kept.isLocked ? { kind: 'no_answer' } : undefined });
    }

    private set(changes: Partial<ActView>) {
        this.view = { ...this.view, ...changes };
        this.show(this.view);
    }

    private keep(isLocked: boolean) {
        const { keepAs } = this.options;
        if (!keepAs) return;
        const { key, answers, filledFrom, picked } = this;
        const { blanks, shown } = this.view;
        const kept: Kept = { key, blanks, answers, filledFrom, picked, isLocked, shown: isLocked ? shown : null };
        if (!this.keys().includes(key)) phoneStorage.set(keepAs, [...this.keys(), key]);
        // A card that is not in the index would stay on the phone for good.
        if (this.keys().includes(key)) phoneStorage.set(`${keepAs}:${key}`, kept);
    }

    private forget() {
        const { keepAs } = this.options;
        if (!keepAs) return;
        phoneStorage.remove(`${keepAs}:${this.key}`);
        const others = this.keys().filter((key) => key !== this.key);
        if (others.length > 0) phoneStorage.set(keepAs, others);
        else phoneStorage.remove(keepAs);
    }

    /** The cards of this kind on the phone, the oldest first. */
    private keys(): string[] {
        const { keepAs } = this.options;
        return (keepAs && phoneStorage.get<string[]>(keepAs)) || [];
    }

    private kept(key = this.key): Kept | null {
        const { keepAs } = this.options;
        return keepAs ? phoneStorage.get<Kept>(`${keepAs}:${key}`) : null;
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

/**
 * Whether the door gave this answer after it looked for the receipt of the key, so that it is known what was saved. A
 * look does not wait for a save that is still on its way: only the receipt itself counts there.
 */
function isAfterTheReceipt(outcome: Outcome, isSave: boolean): boolean {
    switch (outcome.answer) {
        case 'done':
        case 'already_done':
        case 'already_taken_back':
            return true;
        case 'refused':
            return isSave || outcome.receipt !== undefined;
        case 'question':
            return isSave;
        case 'ready':
        case 'needs_blank':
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
    if (isSignedOut(response)) return { answer: 'signed_out' };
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
