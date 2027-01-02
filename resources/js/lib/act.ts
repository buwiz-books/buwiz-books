import { useEffect, useState } from 'react';
import { usePage } from '@inertiajs/react';
import { isSignedOut, nextTurn, WAIT_MS } from '@/lib/askPage';
import { tellSaved } from '@/lib/atHand';
import { getJsonHeaders, getPersonHeader } from '@/lib/csrf';
import { keepFor } from '@/lib/mayKeep';
import { phoneStorage, tabStorage } from '@/lib/phoneStorage';
import { randomKey, turnId } from '@/lib/randomKey';
import type {
    ActView,
    Answer,
    Answers,
    AnswerToWords,
    Blanks,
    CardOfWords,
    DayShown,
    Heard,
    Outcome,
    Saved,
    Says,
    Shown,
    Words,
} from '@/types/act';
import { workspacePath, type SharedProps } from '@/types/books';

/** How long a person stops typing before the card looks. */
export const LOOK_AFTER_MS = 400;

const ANSWERS: Record<Answer['answer'], true> = {
    ready: true,
    shown: true,
    done: true,
    already_done: true,
    already_taken_back: true,
    needs_blank: true,
    question: true,
    refused: true,
};

export interface Filling {
    blanks: Blanks;
    /**
     * The `updated_at` of the shop, or the receipt of the first numbers, that the blanks come from. Empty for new ones and
     * for every other card.
     */
    filledFrom: string;
    /** The saved day under a fix. */
    under?: DayShown;
    /** The words that the card was filled from, or that wait to fill it. */
    words?: Words;
}

export interface Kept extends Filling {
    key: string;
    answers: Answers;
    /** Of a save without an answer: the card comes back locked, with what the same request needs. */
    isLocked: boolean;
    shown: Shown | null;
    /** The boxes that stay on the card, also when they are empty again. */
    boxes?: string[];
    /** What the card began with. */
    begun?: Blanks;
    isByHand?: boolean;
    /** Whether the person would miss something of it, by `isAnythingOn`. Only the card knows which blanks are empty. */
    holdsAnything?: boolean;
    at: number;
}

export interface ActOptions {
    url: string;
    action: string;
    blanks: Blanks;
    filledFrom?: string;
    /** The name of this kind of card in the tab and on the phone. An action with a key of its own keeps nothing. */
    keepAs?: string;
    /** The person that the page was made for: only this person saves the card, and their Sign out ends the keeping. */
    userId?: string;
    /** The only key that the action takes: an Undo has the ID of its receipt. */
    ownKey?: string;
    /** Whether nothing is on the card. A card without it, such as the one of a shop, is never empty. */
    isEmpty?: (blanks: Blanks, begun: Blanks) => boolean;
    /** An action that only shows something asks as soon as it opens, and again with each press. */
    onlyShows?: boolean;
}

/**
 * One card in front of the door. Section 6 of `docs/plans/blueprint/steps/step-1.md` has the table of what every answer
 * does with the key, the numbers and the card.
 *
 * Decided: a tab keeps its own card, and the phone keeps only a save without an answer, because two tabs that share a
 * typed card change it under each other. The price is that the typed numbers of a tab that is closed are gone.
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
    private begun: Blanks;
    /** Somebody typed or pressed on it, or it was kept. */
    private isTouched = false;
    /** The person began it by a press: a button that opens it, or the end of the card before. */
    private isBegun = false;
    /** Only the answer to the newest request counts. */
    private newest = 0;
    /** Nobody sees this card any more, and another one can hold what is kept of it. */
    private isGone = false;
    private boxes = new Set<string>();
    private timer: ReturnType<typeof setTimeout> | undefined;
    private show: (view: ActView) => void = () => {};

    constructor(options: ActOptions) {
        this.options = options;
        this.key = options.ownKey ?? `card-${randomKey()}`;
        this.filledFrom = options.filledFrom ?? '';
        this.begun = options.blanks;
        this.view = {
            blanks: options.blanks,
            isByHand: false,
            busy: false,
            isLocked: false,
            canLeave: false,
            shown: null,
            says: null,
        };
    }

    /** Whether the tab or the phone really holds this card, so that a page that is left does not lose it. */
    get isKept(): boolean {
        return this.inTab()?.key === this.key || this.onPhone().some(({ key }) => key === this.key);
    }

    /**
     * Whether the door asked this card for the blank, or the blank held something on it. A blank of a line is
     * `list.position.blank`.
     *
     * Decided: such a box stays for the life of the card, because a box that goes while a person types takes the focus and
     * the keyboard with it. The price is an empty box that is not needed.
     */
    hasBox(name: string): boolean {
        return this.boxes.has(name);
    }

    /** The closing of a day, its fix and "We were closed" are the cards of an evening. */
    private get isOfTheEvening(): boolean {
        return ['day.close', 'day.fix', 'day.rest'].includes(this.options.action);
    }

    /** Whether the last answer of the door for exactly this content was "done", and nobody took that save back. */
    get isSaved(): boolean {
        const { says } = this.view;
        return says?.kind === 'saved' && isSaveOfTheCard(says);
    }

    /** Whether nobody was on this card since it began, so that the page may draw it again under no finger. */
    get isUntouched(): boolean {
        return !this.isTouched && !this.view.says;
    }

    get holdsAnything(): boolean {
        return isAnythingOn({ ...this.view, begun: this.begun }, this.options.isEmpty);
    }

    /** Whether the person is on this card, also while nothing is on it. */
    get isInWork(): boolean {
        return this.isBegun || !this.isUntouched;
    }

    begin() {
        this.isBegun = true;
        this.show({ ...this.view });
    }

    open(show: (view: ActView) => void) {
        this.show = show;
        this.isGone = false;
        const kept = this.firstKept();
        if (kept) this.bringBack(kept);
        else if (this.options.onlyShows) void this.press();
        else if (this.options.ownKey) void this.send('look');
    }

    /** An answer that nobody sees does not count, so the card asks again when it is opened. */
    close() {
        this.isGone = true;
        clearTimeout(this.timer);
        this.newest++;
        this.show = () => {};
    }

    /**
     * Decided: a choice that is not offered any more stays on the card until the person takes another one, and the door
     * says what is wrong with it, because an empty choice would say that the person named nobody. The price is a refusal.
     */
    change(blanks: Partial<Blanks>) {
        if (this.view.busy || this.view.isLocked) return;
        const isThere = (entry: [string, unknown]): entry is [string, Blanks[string]] => entry[1] !== undefined;
        const all = Object.fromEntries(Object.entries({ ...this.view.blanks, ...blanks }).filter(isThere));
        if (this.view.says?.kind === 'changed') this.replace({ blanks: all, says: this.view.says });
        else this.refill({ blanks: all });
        this.isTouched = true;
        this.keepInTab();
    }

    /**
     * The person takes the boxes, or the box for the words.
     *
     * Decided: the card keeps which one it is, and nothing else changes it, because a box that goes while a number in it is
     * cleared takes the focus with it. The choice is for one day: `replace` ends it with that day. The price is one tap to
     * get back to the words.
     */
    takeBoxes(isByHand: boolean) {
        this.set({ isByHand });
        this.keepInTab();
    }

    /**
     * Decided: only an untouched card follows the business, and is always the card that a fresh page would show. A card
     * that was typed on or kept belongs to its own day. The price is that a person who means another day changes it.
     */
    renew({ blanks, filledFrom }: Filling) {
        const now = this.view.blanks;
        const isSame =
            filledFrom === this.filledFrom &&
            Object.keys(blanks).every((name) => JSON.stringify(blanks[name]) === JSON.stringify(now[name]));
        if (!this.isUntouched || isSame) return;
        const wasByHand = this.view.isByHand;
        this.replace({ blanks, filledFrom, begun: blanks });
        if (wasByHand) this.keepInTab();
    }

    /** An empty card that nobody is on. It does not look. */
    clear({ blanks, filledFrom }: Filling) {
        if (this.view.busy || this.view.isLocked) return;
        this.forget();
        this.replace({ key: `card-${randomKey()}`, blanks, filledFrom });
        if (this.view.isByHand) this.keepInTab();
    }

    /** The card of a shop as it is now, or of a new one, with a new key. Nothing stays of the card before it. */
    load({ blanks, filledFrom, under, words }: Filling) {
        if (this.isGone || this.view.busy || this.view.isLocked) return;
        this.forget();
        const begun = words ? this.begun : blanks;
        this.refill({ key: `card-${randomKey()}`, blanks, filledFrom, under, words, begun });
        if (words) this.touch();
        else if (this.view.isByHand) this.keepInTab();
    }

    /**
     * The person says or types what was on this day. Other words are a turn of their own.
     *
     * Decided: the words are a part of the card, because then they keep its day, and go and stay with it. The price is that
     * the card of a cost takes them along when they name only a cost.
     */
    say(text: string) {
        const { busy, isLocked } = this.view;
        if (busy || isLocked) return;
        this.set({ words: text === '' ? undefined : { turn_id: turnId(), text }, says: null });
        this.touch();
        this.isTouched = text !== '';
    }

    /**
     * Asks for the card of the words. `take` puts it where it belongs, or says why it can not.
     *
     * Decided: only `take` changes the page, and only while the person still waits, because an answer that somebody gave up
     * must change nothing, on no card. The price is that a late answer is lost, and the same words go again.
     */
    async read(
        ask: (words: Words, blanks: Blanks) => Promise<AnswerToWords>,
        take: (card: CardOfWords, words: Words, blanks: Blanks) => Says | null,
    ) {
        const { words, blanks, busy } = this.view;
        if (!words || words.read || busy) return;
        const mine = ++this.newest;
        this.set({ busy: true, says: null });
        const answer = await ask(words, blanks);
        if (mine !== this.newest) return;
        this.set({ busy: false });
        const says = answer.kind === 'card' ? take(answer.card, words, blanks) : answer;
        if (says) this.set({ says });
    }

    /** The person does not wait for the card any more, and its answer counts no more. */
    stopReading() {
        if (!this.view.words || this.view.words.read) return;
        this.newest++;
        this.set({ busy: false });
    }

    /** The person says where a number of the words goes: on this card, or on the next one. */
    answerNumber(name: string, blanks: Partial<Blanks>, next?: Blanks) {
        const { words, busy, isLocked } = this.view;
        if (!words?.read || busy || isLocked) return;
        const { open, waiting = [] } = words.read;
        const read = {
            ...words.read,
            open: open.filter((one) => one.name !== name),
            waiting: next ? [...waiting, next] : waiting,
        };
        this.refill({ blanks: { ...this.view.blanks, ...blanks } as Blanks, words: { ...words, read } });
        this.touch();
    }

    private touch() {
        this.isTouched = true;
        this.keep(false);
    }

    /**
     * Decided: a card with a number that waits for the person asks nothing at the door, because a sum without that number
     * is not the day. The price is that the sum comes after the last answer.
     */
    private get hasOpenNumber(): boolean {
        return (this.view.words?.read?.open ?? []).length > 0;
    }

    /**
     * Decided: a press saves only what the door has shown for exactly these blanks, and else it looks and shows it. The
     * reason is that a person sees the account before they save. The price is a second press for a fast thumb.
     */
    async press() {
        const kind = this.view.says?.kind;
        if (this.view.busy || this.hasOpenNumber || kind === 'saved' || kind === 'changed') return;
        clearTimeout(this.timer);
        this.isTouched = true;
        // A reload before the answer finds the card locked, when this press saves.
        this.keep(this.view.shown !== null);
        this.set({ busy: true, says: null });
        await this.send('press');
    }

    /**
     * Looks again when the page knows something newer, and shows no sum until the door has answered. With `isTelling` the
     * card says it when the door refuses.
     */
    look(isTelling = false) {
        const { busy, isLocked, says } = this.view;
        if (busy || isLocked || says?.kind === 'saved') return;
        clearTimeout(this.timer);
        this.set({ shown: null, says: says?.kind === 'check' ? null : says });
        this.lookByItself(isTelling);
    }

    /**
     * Decided: a card with nothing on it looks only at a press, because a sum of nothing is not what the person put in and
     * the next press would save it. The price is a second press for an evening that is zero.
     */
    private lookByItself(isTelling = false) {
        // "We were closed" begins with a choice, so the door has something to show.
        const isNothing = this.options.action !== 'day.rest' && this.options.isEmpty?.(this.view.blanks, this.begun);
        if (!this.view.isLocked && (isNothing || this.hasOpenNumber)) return;
        void this.send(isTelling ? 'telling look' : 'look');
    }

    /** `words` is what the person writes about a gap. */
    async yes(words = '') {
        const says = this.view.says;
        if (says?.kind !== 'question') return;
        switch (says.question.question) {
            case 'another_one':
                this.answers = { ...this.answers, another_one: true };
                break;
            case 'closed_month':
                this.answers = { ...this.answers, write_today: true };
                break;
            case 'gap':
                this.answers = { ...this.answers, gap: words };
                break;
            case 'owed_before':
                this.answerOwed(says.question.person, true);
                break;
            case 'look_again':
                break;
            case 'check_numbers':
                this.set({ says: null });
                return;
        }
        await this.press();
    }

    private answerOwed(person: string, isOwed: boolean) {
        this.answers = { ...this.answers, owed_before: { ...this.answers.owed_before, [person]: isOwed } };
    }

    /**
     * Decided: No to "another one?" ends the card of a cost, because the person says that this cost is there already. The
     * price is that a slip of the thumb types it again. An evening stays, because the cost is only one line of it.
     */
    no(empty: Filling) {
        const says = this.view.says;
        if (says?.kind !== 'question') return;
        switch (says.question.question) {
            case 'another_one':
                if (this.isOfTheEvening) {
                    this.set({ says: null });
                    return;
                }
                this.end();
                this.start(empty);
                return;
            case 'owed_before':
                this.answerOwed(says.question.person, false);
                void this.press();
                return;
            case 'closed_month':
            case 'gap':
            case 'check_numbers':
            case 'look_again':
                this.set({ says: null });
                return;
        }
    }

    /**
     * The next card, with a new key. The typed numbers stay when the receipt is not their save, or was taken back: then
     * the card carries `saved` with them, which is what the receipt says about the shop.
     */
    next(empty: Filling, saved: Filling = { blanks: {}, filledFrom: '' }) {
        const says = this.view.says;
        if (this.isGone || says?.kind !== 'saved') return;
        if (this.isSaved) return this.start(empty);
        this.forget();
        const typed = { ...this.view.blanks, ...saved.blanks };
        const { words } = this.view;
        const begun = empty.blanks;
        this.refill({ key: `card-${randomKey()}`, blanks: typed, filledFrom: saved.filledFrom, words, begun });
        this.isTouched = true;
        this.keepInTab();
    }

    /** The save of this card does not stand any more, so what is on the card is not saved. */
    takeBack() {
        const { says } = this.view;
        if (says?.kind !== 'saved') return;
        this.set({ says: { ...says, how: 'already_taken_back', why: undefined } });
        this.keepBesideTheReceipt();
    }

    /**
     * Decided: an evening beside a receipt that is not its save stays kept, with a new key, because its numbers are saved
     * nowhere. The price is that a reload shows the boxes again and not the receipt.
     *
     * Decided: a fix ends with every receipt, because the day then shows what stands. The price is that changes that were
     * taken back are typed again.
     */
    private keepBesideTheReceipt() {
        if (!this.isOfTheEvening || this.options.action === 'day.fix' || this.isSaved || !this.holdsAnything) return;
        this.forget();
        this.key = `card-${randomKey()}`;
        this.answers = {};
        this.keepInTab();
    }

    /**
     * Decided: a locked card has one way out, after a second try without an answer, because a door that keeps failing
     * would hold back every other card. The price is that a card that was saved can be typed again: then the door asks
     * "another one?" for a cost, and refuses the name of a shop.
     */
    leave(empty: Filling) {
        if (this.view.busy || !this.view.canLeave) return;
        this.end();
        this.start(empty);
    }

    /** Whether another card comes after this saved one. */
    get hasNext(): boolean {
        const kept = this.isSaved && this.firstKept();
        return kept ? isKeptForSomething(kept) : false;
    }

    /**
     * This card is over, and what waits behind it is the next one.
     *
     * Decided: the next card is kept as soon as this one ends, because each cost is saved alone and a page that closes
     * between two of them would lose the second. The price is that it comes back before any other cost.
     */
    private end() {
        const { keepAs, userId } = this.options;
        const { words } = this.view;
        this.forget();
        const [blanks, ...waiting] = words?.read?.waiting ?? [];
        if (!keepAs || !words?.read || !blanks) return;
        const read = { ...words.read, waiting: [] };
        this.view = { ...this.view, words: { ...words, read } };
        const key = `card-${randomKey()}`;
        const next: Kept = {
            key,
            blanks,
            words: { ...words, read: { ...read, waiting } },
            answers: {},
            filledFrom: '',
            isLocked: false,
            shown: null,
            holdsAnything: true,
            at: Date.now(),
        };
        // The tab can hold a card of its own behind a save without an answer.
        if (this.inTab()) keepFor(userId, phoneStorage, `${keepAs}:${key}`, next);
        else keepFor(userId, tabStorage, keepAs, next);
    }

    private start(empty: Filling) {
        this.isBegun = true;
        const kept = this.firstKept();
        if (kept) this.bringBack(kept);
        else this.replace({ ...empty, key: `card-${randomKey()}`, isByHand: false });
    }

    /**
     * Decided: only here the blanks are replaced as a whole, and every answer that is still on its way is ignored from
     * then on, because it belongs to the card before. The price is that the new card looks again.
     */
    private replace(card: Partial<Kept> & { blanks: Blanks; says?: Says }) {
        this.newest++;
        clearTimeout(this.timer);
        if (card.key !== undefined) this.boxes = new Set(card.boxes);
        this.key = card.key ?? this.key;
        this.answers = card.answers ?? {};
        this.filledFrom = card.filledFrom ?? this.filledFrom;
        this.begun = card.begun ?? (card.key === undefined ? this.begun : card.blanks);
        this.isTouched = false;
        const { blanks, isLocked = false, shown = null, says = null } = card;
        // Another day begins with the box for the words, however the card gets there.
        const isByHand = card.isByHand ?? (this.view.isByHand && blanks.day === this.view.blanks.day);
        const under = card.key === undefined ? this.view.under : card.under;
        const words = card.key === undefined ? (card.words ?? this.view.words) : card.words;
        this.set({ blanks, isByHand, isLocked, canLeave: false, shown, says, under, words });
    }

    /** New blanks need a new look, and an answer to a question was about the old ones. */
    private refill(card: Partial<Kept> & { blanks: Blanks }) {
        this.replace(card);
        this.timer = setTimeout(() => this.lookByItself(), LOOK_AFTER_MS);
    }

    private async send(why: 'look' | 'telling look' | 'press') {
        const mine = ++this.newest;
        const turn = nextTurn();
        const seenHash = why === 'press' ? this.view.shown?.seen_hash : undefined;
        const outcome = await knock(this.options, {
            action: this.options.action,
            version: 1,
            repeat_key: this.key,
            save: seenHash !== undefined,
            seen_hash: seenHash ?? null,
            blanks: this.view.blanks,
            answers: this.answers,
        });
        // Also when this card is gone by now, because the save is there.
        if (seenHash !== undefined || 'receipt' in outcome) tellSaved();
        if (mine !== this.newest) return;
        // The answer can open the card, and what it says depends on the card that asked.
        const wasLocked = this.view.isLocked;
        const receipt = standing(outcome, this.options.action);
        const state = outcome.answer === 'shown' ? outcome.state : undefined;
        if (receipt !== undefined) this.set({ heard: { day: this.view.blanks.day, state, receipt, turn } });
        if (seenHash !== undefined || wasLocked) this.lock(outcome, seenHash !== undefined);
        if (why !== 'press' && !wasLocked && this.takeBesideASentence(outcome, why === 'telling look')) return;
        this.take(outcome, why === 'press', wasLocked);
    }

    /**
     * What a look that got no sum does with the sentence on the card. Says whether that was all.
     *
     * Decided: what a card says is from the newest answer of the door. So another no takes the place of an older sentence,
     * and a missing blank or a question only takes the older one away, because both would move the focus without a press.
     * The price is that the person reads these two at the next press.
     */
    private takeBesideASentence(outcome: Outcome, isTelling: boolean): boolean {
        const { says } = this.view;
        switch (outcome.answer) {
            case 'refused':
                if (outcome.receipt || (!says && !isTelling)) return false;
                this.set({ shown: null, says: refusedBy(outcome) });
                return true;
            case 'needs_blank':
                if (says?.kind === 'needs_blank' && isSame(says.blanks, outcome.blanks)) return true;
                this.set({ shown: null, says: null });
                return true;
            case 'question':
                if (outcome.question === 'look_again') return false;
                if (says?.kind === 'question' && isSame(says.question, outcome)) return true;
                this.set({ shown: null, says: null });
                return true;
            case 'ready':
            case 'shown':
            case 'done':
            case 'already_done':
            case 'already_taken_back':
            case 'none':
            case 'signed_out':
            case 'stopped':
                return false;
        }
    }

    private lock(outcome: Outcome, isSave: boolean) {
        const isLocked = this.view.isLocked ? !isAfterTheReceipt(outcome, isSave) : outcome.answer === 'none';
        const canLeave = isLocked && (this.view.canLeave || (this.view.isLocked && isSave));
        this.set({ isLocked, canLeave });
        if (isSave) this.keep(isLocked);
    }

    /**
     * Decided: a look without a press shows only what is ready or saved, because a number that is half typed is no
     * mistake yet. The price is that a question comes only at the press.
     *
     * Decided: a card that was locked opens with every receipt of what stands, and says what the door said, because then
     * the person knows what became of their save. The price is that the numbers on it go for the saved ones.
     */
    private take(outcome: Outcome, isPressed: boolean, wasLocked: boolean) {
        switch (outcome.answer) {
            case 'ready':
                if (wasLocked) return;
                if (this.isChanged(outcome)) return this.changed();
                this.set({ busy: false, shown: outcome, says: isPressed ? { kind: 'check' } : null });
                return;
            case 'shown':
                this.set({ busy: false, day: outcome });
                return;
            case 'done':
            case 'already_done':
            case 'already_taken_back':
                this.saved({ kind: 'saved', how: outcome.answer, receipt: outcome.receipt, isPressed });
                return;
            case 'refused':
                // What a person put on a card of the evening stays until a press.
                if (outcome.receipt && this.isOfTheEvening && !isPressed && !wasLocked) {
                    this.set({ shown: null, says: null });
                } else if (outcome.receipt) {
                    const { receipt, why } = outcome;
                    this.saved({ kind: 'saved', how: 'other_values', receipt, why, isPressed });
                } else if (isPressed) {
                    this.set({ busy: false, shown: null, says: refusedBy(outcome) });
                }
                return;
            case 'needs_blank':
                if (isPressed && wasLocked) {
                    this.set({ busy: false, says: { kind: 'no_answer' } });
                } else if (isPressed) {
                    this.set({ busy: false, shown: null, says: { kind: 'needs_blank', blanks: outcome.blanks } });
                    this.keepInTab();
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
    private isChanged({ shop_now: shop, start_now: start }: Shown): boolean {
        return (shop?.updated_at ?? start?.receipt ?? '') !== this.filledFrom;
    }

    private changed() {
        this.set({ busy: false, shown: null, says: { kind: 'changed' } });
    }

    private saved(says: Saved) {
        if (isSaveOfTheCard(says)) this.end();
        else this.forget();
        this.set({ busy: false, shown: null, says });
        this.keepBesideTheReceipt();
    }

    private bringBack(kept: Kept) {
        this.replace({
            ...kept,
            begun: kept.begun ?? this.options.blanks,
            isByHand: kept.isByHand ?? false,
            says: kept.isLocked ? { kind: 'no_answer' } : undefined,
        });
        this.isTouched = kept.isLocked || this.holdsAnything;
        this.lookByItself();
    }

    private set(changes: Partial<ActView>) {
        this.view = { ...this.view, ...changes };
        const { blanks, says } = this.view;
        const asked =
            says?.kind === 'needs_blank'
                ? says.blanks.flatMap(({ name, lines = [] }) => [
                      name,
                      ...lines.map(({ line, blank }) => `${name}.${line - 1}.${blank}`),
                  ])
                : [];
        for (const name of [...asked, ...filledBlanks(blanks)]) this.boxes.add(name);
        this.show(this.view);
    }

    /**
     * In the tab as it is, and on the phone only while it is locked or has words without a card.
     *
     * Decided: words are on the phone from the first letter, because a phone closes the page of an app without asking. The
     * price is that a second tab of the same person shows them too, when it has no card of its own.
     */
    private keep(isLocked: boolean) {
        const card = this.keepInTab(isLocked);
        const { keepAs, userId } = this.options;
        if (!keepAs) return;
        const name = `${keepAs}:${this.key}`;
        const isUnsent = isWaitingForItsCard(card.words);
        if (!isLocked && !isUnsent) phoneStorage.remove(name);
        else if (isUnsent || !phoneStorage.get(name)) keepFor(userId, phoneStorage, name, card);
    }

    private keepInTab(isLocked = false): Kept {
        const { keepAs } = this.options;
        const { key, answers, filledFrom } = this;
        const { blanks, isByHand, shown, under, words } = this.view;
        const card: Kept = {
            key,
            blanks,
            under,
            words,
            answers,
            filledFrom,
            isLocked,
            shown: isLocked ? shown : null,
            boxes: [...this.boxes],
            begun: this.begun,
            isByHand,
            holdsAnything: this.holdsAnything,
            at: Date.now(),
        };
        // While a locked card of another tab is shown, the card of this tab waits.
        const isWaiting = (this.inTab()?.key ?? key) !== key;
        // An empty card is kept only for the boxes that stay on it, and for the choice of the boxes.
        const filled = filledBlanks(blanks);
        const isWorthIt = isKeptForSomething(card) || isByHand || card.boxes?.some((name) => !filled.includes(name));
        // Without the newest numbers a reload would bring back older ones.
        if (keepAs && !isWaiting && !(isWorthIt && tabStorage.set(keepAs, card))) tabStorage.remove(keepAs);
        return card;
    }

    /** Nothing of this card is kept for a page that opens later. */
    forget() {
        const { keepAs } = this.options;
        if (!keepAs) return;
        phoneStorage.remove(`${keepAs}:${this.key}`);
        if (this.inTab()?.key === this.key) tabStorage.remove(keepAs);
    }

    /** A save without an answer comes before the card of this tab, because it may be saved already. Words come after it. */
    private firstKept(): Kept | null {
        const onPhone = this.onPhone();
        return onPhone.find(({ isLocked }) => isLocked) ?? this.inTab() ?? onPhone.at(0) ?? null;
    }

    private inTab(): Kept | null {
        const { keepAs } = this.options;
        return keepAs ? tabStorage.get<Kept>(keepAs) : null;
    }

    /** The locked cards of this kind and those with words, the oldest first. */
    private onPhone(): Kept[] {
        const { keepAs } = this.options;
        if (!keepAs) return [];
        const cards = phoneStorage.names(`${keepAs}:`).flatMap((name) => phoneStorage.get<Kept>(name) ?? []);
        return cards.sort((one, other) => one.at - other.at);
    }
}

const refusedBy = ({ why, fix_day: fixDay }: Extract<Outcome, { answer: 'refused' }>): Says => ({
    kind: 'refused',
    why,
    fixDay,
});

/** An empty card of a cost is exactly what it began with: it has a day, and often a shop and its drawer. */
export const isAsItBegan = (blanks: Blanks, begun: Blanks) => isSame(blanks, begun);

/**
 * Whether the person would miss something of a card: words, or a blank that is not empty.
 *
 * Decided: only this says whether a card is free, for the words that want it, for what is kept and for what a reload
 * brings back, because a number that was typed and deleted leaves nothing behind. The price is that another day or another
 * place on a cost counts as something.
 */
export function isAnythingOn(
    { blanks, words, begun }: Pick<Kept, 'blanks' | 'words' | 'begun'>,
    isEmpty?: ActOptions['isEmpty'],
): boolean {
    return words !== undefined || !isEmpty?.(blanks, begun ?? {});
}

/** Whether a kept card holds something, or a save without an answer. One of an older page does not say it, and counts. */
const isKeptForSomething = ({ isLocked, holdsAnything }: Kept) => isLocked || holdsAnything !== false;

/**
 * Whether this phone holds something of this person that is not saved, in whatever business: a card of any kind, its
 * words, a cost that waits, or a save without an answer. Only the tab itself knows what is typed in another tab.
 */
export function isAnythingUnsaved(userId: string | undefined): boolean {
    return [phoneStorage, tabStorage].some((storage) =>
        storage.names(cardsOf(userId)).some((name) => {
            const kept = storage.get<Kept>(name);
            return kept !== null && isKeptForSomething(kept);
        }),
    );
}

/** Said or typed, and not on a card yet. */
const isWaitingForItsCard = (words: Words | undefined) => words !== undefined && !words.read;

const isSame = (one: unknown, other: unknown) => JSON.stringify(one) === JSON.stringify(other);

/** The names of the blanks that hold something, also those in the lines of a list. */
export function filledBlanks(blanks: Blanks): string[] {
    return Object.entries(blanks).flatMap(([name, value]) => {
        if (!Array.isArray(value)) return value === '' ? [] : [name];
        return value.flatMap((line, at) => filledBlanks(line).map((blank) => `${name}.${at}.${blank}`));
    });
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
        case 'shown':
        case 'needs_blank':
        case 'none':
        case 'signed_out':
        case 'stopped':
            return false;
    }
}

/**
 * The save that stands for what the card is about, or null for none. Nothing when the answer does not say it: under a fix
 * there is always a saved day, and the answer does not name its save.
 */
function standing(outcome: Outcome, action: string): Heard['receipt'] | undefined {
    switch (outcome.answer) {
        case 'done':
        case 'already_done':
            return outcome.receipt;
        case 'already_taken_back':
        case 'ready':
        case 'question':
            return action === 'day.fix' ? undefined : null;
        case 'refused':
            return outcome.receipt;
        case 'shown':
            return outcome.receipt_id ? { id: outcome.receipt_id, action: 'day.close' } : null;
        case 'needs_blank':
        case 'none':
        case 'signed_out':
        case 'stopped':
            return undefined;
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
async function knock({ url, userId }: ActOptions, body: object): Promise<Outcome> {
    let response: Response;
    try {
        response = await fetch(url, {
            method: 'POST',
            headers: { ...getJsonHeaders(), ...getPersonHeader(userId) },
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

export function cardsOf(userId: string | undefined): string {
    return `books.act.1:${userId}:`;
}

function keptAs(userId: string | undefined, slug: string, action: string, of?: string): string {
    return `${cardsOf(userId)}${slug}:${action}${of ? `:${of}` : ''}`;
}

/** Whether the tab or the phone holds a card of this kind with something on it, or a locked one. */
export function isAnyKept(userId: string | undefined, slug: string, action: string, of: string): boolean {
    const keepAs = keptAs(userId, slug, action, of);
    const inTab = tabStorage.get<Kept>(keepAs);
    return (inTab !== null && isKeptForSomething(inTab)) || phoneStorage.names(`${keepAs}:`).length > 0;
}

/** `of` is what the card is about, when each has a card of its own: an evening is kept for its shop. */
export function useCard(
    action: string,
    { blanks, filledFrom }: Filling,
    of?: string,
    isEmpty?: ActOptions['isEmpty'],
): Card {
    const { auth, workspace } = usePage<SharedProps>().props;
    const slug = workspace?.slug ?? '';
    return useAct({
        url: workspacePath(slug, '/act'),
        action,
        blanks,
        filledFrom,
        keepAs: keptAs(auth.user?.id, slug, action, of),
        isEmpty,
        userId: auth.user?.id,
    });
}

/** A day of a shop as the door has it now. A press asks again. */
export function useDay(shop: string, day: string): Card {
    const { auth, workspace } = usePage<SharedProps>().props;
    return useAct({
        url: workspacePath(workspace?.slug ?? '', '/act'),
        action: 'day.show',
        blanks: { shop, day },
        onlyShows: true,
        userId: auth.user?.id,
    });
}

/** `business` is the one of the receipt, on a page that shows more than one. */
export function useUndo(receiptId: string, business?: string): Card {
    const { auth, workspace } = usePage<SharedProps>().props;
    return useAct({
        url: workspacePath(business ?? workspace?.slug ?? '', '/act'),
        action: 'undo',
        blanks: { receipt: receiptId },
        ownKey: receiptId,
        userId: auth.user?.id,
    });
}

/**
 * The answer to a question of this business.
 *
 * Decided: nothing of it is kept, because the page brings the question again until it is answered. The price is that two
 * choices are made again after a reload.
 */
export function useAnswer(question: string, business: string): Card {
    const { auth } = usePage<SharedProps>().props;
    return useAct({
        url: workspacePath(business, '/act'),
        action: 'question.answer',
        blanks: { question, account: '', holds: 'always' },
        isEmpty: ({ account }) => account === '',
        userId: auth.user?.id,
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
