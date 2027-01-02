/** One line of a list, by the names of its blanks. */
export type Line = Record<string, string>;

/** What a person filled in, by the names of the blanks. Everything is text, and only yes or no is a boolean. */
export type Blanks = Record<string, string | boolean | Line[]>;

export interface Answers {
    another_one?: true;
    write_today?: true;
    gap?: string;
    owed_before?: Record<string, boolean>;
}

export interface NeedsBlank {
    name: string;
    why: string;
    /** Everything that `why` says, when it is about lines of a list: the position from 1 on, and the blank of the line. */
    lines?: Array<{ line: number; blank: string; why: string }>;
}

export interface ShownLine {
    account_id: string;
    account: string;
    side: 'debit' | 'credit';
    amount: string;
    /** The part of an evening that it belongs to. */
    part?: string;
    person?: { name: string } | null;
    /** Only when the line is on another day than the card. */
    day?: string;
}

/** What only the closing of a day shows. */
export interface EveningShown {
    sold: string;
    /** Whether the total that the person typed is the sum. Nothing without such a total. */
    it_fits: boolean | null;
    gap: string | null;
    open_days_before: string[];
    /** Costs that the drawer paid before the closing. */
    saved_earlier: Array<{ what: string; amount: string }>;
}

interface NamedOne {
    id: string | null;
    name: string;
}

interface LineOfDay {
    /** What `day.fix` takes for this line. A line that is not saved yet has none. */
    line: string | null;
    why?: string;
    person: NamedOne | null;
    amount: string;
    place?: NamedOne | null;
}

/** The numbers of a saved day, as `DayNumbers` in `src/actions/day_show.rs`. */
export interface DayNumbers {
    sold: string;
    paid_out: string;
    i_took: string;
    drawer_now: string | null;
    stays_for_tomorrow: string | null;
    to_box: string | null;
    said_total: string | null;
    gap: string | null;
    costs: Array<{ line: string | null; what: string; amount: string; person: NamedOne | null; place: NamedOne }>;
    wallet_in: Array<{ place: NamedOne; amount: string }>;
    not_paid: LineOfDay[];
    old_debts_paid: LineOfDay[];
    money_in_no_sale: LineOfDay[];
}

/** What only a fix shows: the day as it is saved and as it will be, and the lines that are taken back. */
export interface FixShown {
    day: string;
    was: DayNumbers;
    will_be: DayNumbers;
    takes_back: ShownLine[];
}

/** What the door shows before a save. A shop has places and no lines. */
export interface Shown extends Partial<EveningShown>, Partial<FixShown> {
    currency?: string;
    lines: ShownLine[];
    places?: Array<{ place: string; name: string; is_new: boolean }>;
    /** The places and the people whose first number is left empty. */
    not_known_yet?: string[];
    /** The shop as it is, for a card of a shop that is there already. */
    shop_now?: { updated_at: string } | null;
    /** The save of the first numbers that stands, for a card of these numbers. */
    start_now?: { receipt: string } | null;
    seen_hash: string;
}

/** One day of a shop, as `day.show` gives it. */
export interface DayShown {
    day: string;
    currency: string;
    state: 'open' | 'saved' | 'rest';
    numbers: DayNumbers | null;
    /** Only of a saved day. */
    saved_at?: string;
    receipt_id?: string;
    /** The drawer that it counted, also when the shop has given it up. */
    drawer_id?: string | null;
}

export interface Receipt {
    id: string;
    action: string;
    blanks: Record<string, string | number | boolean | null>;
    records: Array<{ type: string; id: string }>;
    created_at: string;
}

export type Question =
    | { question: 'another_one'; words: string }
    | { question: 'closed_month'; words: string }
    | ({ question: 'look_again'; words: string } & Shown)
    | { question: 'gap'; words: string }
    | { question: 'owed_before'; words: string; person: string }
    | { question: 'check_numbers'; words: string };

/** A saved day that has to be fixed before the door takes something. */
export interface DayToFix {
    shop: string;
    day: string;
}

/** The answers of the door, as `Answer` in `src/actions/door.rs`. */
export type Answer =
    | ({ answer: 'ready' } & Shown)
    | ({ answer: 'shown' } & DayShown)
    | { answer: 'done'; receipt: Receipt }
    | { answer: 'already_done'; receipt: Receipt }
    | { answer: 'already_taken_back'; receipt: Receipt }
    | { answer: 'needs_blank'; blanks: NeedsBlank[] }
    | ({ answer: 'question' } & Question)
    | { answer: 'refused'; why: string; receipt?: Receipt; fix_day?: DayToFix };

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
    /** The person pressed for this answer, so the focus goes to it. */
    isPressed?: boolean;
    /** What the door says when something else is saved already. */
    why?: string;
}

export type Says =
    | { kind: 'check' }
    | { kind: 'needs_blank'; blanks: NeedsBlank[] }
    | { kind: 'question'; question: Question }
    /** `fixDay` is the saved day that has to be fixed instead. */
    | { kind: 'refused'; why: string; fixDay?: DayToFix }
    /** Somebody saved this shop, or its first numbers, after the card was filled. */
    | { kind: 'changed' }
    | { kind: 'no_answer' }
    | { kind: 'signed_out' }
    | { kind: 'stopped'; why: string | null }
    | Saved;

/** What the server read in the words, as `src/http/handlers/words.rs` gives it. */
export interface ReadOfWords {
    /** Without it the boxes are empty: no model is there, or nobody could read the words. */
    is_read: boolean;
    new_people: string[];
    /** The numbers that wait for the person. */
    open: OpenNumber[];
    not_money: string[];
    taken_back: string[];
    /** Words for "one" that are most likely no number. */
    weak: string[];
    /** The costs that come after this one, each on a card of its own. */
    waiting?: Blanks[];
}

export interface OpenNumber {
    /** Its name in this text. It stays while other numbers get their answer, and a text can have a number twice. */
    name: string;
    /** As the sentence has it. */
    number: string;
    amounts: string[];
    times: { count: number; each: string; total: string } | null;
    /** What is clear about it. With two people or two places the person picks one. */
    known: {
        goes_to: string | null;
        what: string | null;
        /** The ID of each, or the name of somebody new. */
        people: string[];
        places: string[];
    };
}

/** What the person said or typed about the day on the card. */
export interface Words {
    /** Made once for each text, so that the same text costs one call. */
    turn_id: string;
    text: string;
    /** Nothing until there is an answer. */
    read?: ReadOfWords;
}

/** The card for some words: which one it is, and its blanks. */
export interface CardOfWords {
    action: 'day.close' | 'cost.save';
    blanks: Blanks;
    read: ReadOfWords;
}

export type AnswerToWords =
    | { kind: 'card'; card: CardOfWords }
    | Extract<Says, { kind: 'no_answer' | 'signed_out' | 'stopped' }>;

export interface ActView {
    blanks: Blanks;
    /** The person fills the boxes of an evening, and not the box for the words. */
    isByHand: boolean;
    busy: boolean;
    /** The answer to a save is missing, so nothing on the card can change. */
    isLocked: boolean;
    /** The same request was sent again and the answer is still missing, so the person may leave the card. */
    canLeave: boolean;
    /** What the door showed for exactly these blanks. */
    shown: Shown | null;
    /** The day that a card of `day.show` asked for. */
    day?: DayShown;
    says: Says | null;
    /** The saved day under a fix, as it was when the person opened the fix. */
    under?: DayShown;
    words?: Words;
    /** What is saved for the day of the card, by the last answer of the door that says so, and its turn. */
    heard?: Heard;
}

/** What the door said of a day, and in which turn it was asked. `state` is there when the door was asked for the day itself. */
export interface Heard {
    day: unknown;
    state?: DayShown['state'];
    receipt: Pick<Receipt, 'id' | 'action'> | null;
    turn: number;
}
