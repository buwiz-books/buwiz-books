/** What a person filled in, by the names of the blanks. Everything is text, and only yes or no is a boolean. */
export type Blanks = Record<string, string | boolean>;

/** What the person answered to the questions of the door. */
export interface Answers {
    another_one?: true;
    write_today?: true;
}

export interface NeedsBlank {
    name: string;
    why: string;
}

/** One side of an entry, with the amount as the server worked it out. */
export interface ShownLine {
    account_id: string;
    account: string;
    side: 'debit' | 'credit';
    amount: string;
}

/** What the door shows before a save. A shop has places and no lines. */
export interface Shown {
    currency?: string;
    lines: ShownLine[];
    places?: Array<{ place: string; name: string; is_new: boolean }>;
    /** The shop as it is, for a card of a shop that is there already. */
    shop_now?: { updated_at: string } | null;
    seen_hash: string;
}

export interface Receipt {
    id: string;
    action: string;
    /** The blanks as the server saved them. */
    blanks: Record<string, string | number | boolean | null>;
    records: Array<{ type: string; id: string }>;
    created_at: string;
}

export type Question =
    | { question: 'another_one'; words: string }
    | { question: 'closed_month'; words: string }
    | ({ question: 'look_again'; words: string } & Shown);

/** The answers of the door, as `Answer` in `src/actions/door.rs`. */
export type Answer =
    | ({ answer: 'ready' } & Shown)
    | { answer: 'done'; receipt: Receipt }
    | { answer: 'already_done'; receipt: Receipt }
    | { answer: 'already_taken_back'; receipt: Receipt }
    | { answer: 'needs_blank'; blanks: NeedsBlank[] }
    | ({ answer: 'question' } & Question)
    | { answer: 'refused'; why: string; receipt?: Receipt };

/** What came back for one request. */
export type Outcome =
    | Answer
    /** No answer, or one that does not say whether it was saved. */
    | { answer: 'none' }
    | { answer: 'signed_out' }
    /** The server took nothing: no right, a business that is being moved, or a broken body. */
    | { answer: 'stopped'; why: string | null };

export interface Saved {
    kind: 'saved';
    how: 'done' | 'already_done' | 'already_taken_back' | 'other_values';
    receipt: Receipt;
}

/** What the card says after an answer. */
export type Says =
    | { kind: 'check' }
    | { kind: 'needs_blank'; blanks: NeedsBlank[] }
    | { kind: 'question'; question: Question }
    | { kind: 'refused'; why: string }
    /** Somebody saved this shop after the card was filled. */
    | { kind: 'changed' }
    | { kind: 'no_answer' }
    | { kind: 'signed_out' }
    | { kind: 'stopped'; why: string | null }
    | Saved;

export interface ActView {
    blanks: Blanks;
    /** A press is on its way. */
    busy: boolean;
    /** The answer to a save is missing, so nothing on the card can change. */
    isLocked: boolean;
    /** The same request was sent again and the answer is still missing, so the person may leave the card. */
    canLeave: boolean;
    /** What the door showed for exactly these blanks. */
    shown: Shown | null;
    says: Says | null;
}
