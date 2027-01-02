import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Evening } from './Boxes';
import {
    DAY,
    DONE,
    look,
    open,
    openWithCount,
    OPEN,
    PAGE,
    READY,
    RECEIPT,
    save,
    settle,
    SAVED,
    server,
    SOFTWARE,
    startServer,
    stopServer,
    tap,
    type Mounted,
    type Reply,
} from './testEvening';

const page = vi.hoisted(() => ({ url: '', locale: 'en' }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: {},
    usePage: () => ({
        url: page.url,
        props: {
            locale: page.locale,
            auth: { user: { id: '1' } },
            workspace: { slug: 'carinderia', functional_currency: 'PHP', timezone: 'Asia/Manila' },
        },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

beforeEach(() => {
    page.url = '/w/carinderia/today';
    page.locale = 'en';
    startServer();
});
afterEach(stopServer);

const UNDONE = { answer: 'done', receipt: { ...RECEIPT, id: 'receipt-2', action: 'undo' } };
const OPEN_DAY = { ...DAY, state: 'open', numbers: null, saved_at: undefined, receipt_id: undefined };
const LOOK_AT_UNDO = { answer: 'ready', lines: [], seen_hash: 'undo-1' };

it('says when, how much, what stays, what goes to the box and what the invoice says', async () => {
    const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
    for (const words of [
        'Saved at 8:41 pm.',
        'Sold',
        '₱3,850',
        'Leave ₱2,700 in the drawer.',
        'Put ₱570 in the box at home.',
        'One invoice for all small sales of today: ₱3,850.',
        'Undo',
    ])
        expect(mounted.text()).toContain(words);
    expect(server.sent.map(({ action, save: isSave }) => [action, isSave])).toEqual([
        ['day.show', false],
        ['undo', false],
    ]);

    page.locale = 'fil';
    const tagalog = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
    expect(tagalog.text()).toContain('Mag-iwan ng ₱2,700 sa kaha.');
});

it.each([
    ['nothing goes to the box', { to_box: '0' }, '3850', 'Put'],
    ['the shop has no drawer', { to_box: null, stays_for_tomorrow: null }, '3850', 'Leave'],
    ['the country has no rule', {}, null, 'One invoice'],
])('leaves out a line when %s', async (_name, numbers, one_invoice, words) => {
    const day = { ...DAY, numbers: { ...DAY.numbers, ...numbers } };
    const mounted = await open({ evening: { ...SAVED, one_invoice } }, day, LOOK_AT_UNDO);
    expect(mounted.text()).toContain('₱3,850');
    expect(mounted.text()).not.toContain(words);
});

it('a person who may not close sees the day and no button', async () => {
    const may = { canSave: false, canClose: false, canSetUpShops: false };
    const mounted = await open({ ...may, evening: SAVED }, DAY);
    expect(mounted.text()).toContain('₱3,850');
    expect(() => mounted.find((props) => 'onClick' in props)).toThrow();

    const before = await open({ ...may, evening: OPEN });
    expect(before.text()).toContain('Not closed yet');
    expect(() => before.find((props) => 'onClick' in props || 'onSubmit' in props)).toThrow();
});

it('after Save the page asks for the invoice line', async () => {
    const mounted = await openWithCount();
    server.page = { ...PAGE, evening: SAVED };
    await save(mounted, DONE, DAY, LOOK_AT_UNDO);
    await settle(mounted);
    expect(mounted.text()).toContain('One invoice for all small sales of today: ₱3,850.');
});

it('an Undo says so, and then the typed numbers are there again under a new key', async () => {
    const mounted = await openWithCount();
    await save(mounted, DONE, DAY, LOOK_AT_UNDO);
    server.page = PAGE;
    await tap(mounted, 'Undo', UNDONE, OPEN_DAY);
    await settle(mounted);
    expect(mounted.text()).toContain('Taken back');
    expect(mounted.text()).not.toContain('Leave ₱2,700');
    await tap(mounted, 'Close the day');
    expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('3,270');
    await look(READY);
    const closings = server.sent.filter(({ action }) => action === 'day.close');
    expect(new Set(closings.map((request) => request.repeat_key)).size).toBe(2);
});

describe('the Undo of a fix', () => {
    const FIXED = { ...DAY, numbers: { ...DAY.numbers, sold: '3750' }, receipt_id: 'fix-1' };
    const FIXED_PAGE = { ...SAVED, one_invoice: '3750', receipt_id: 'fix-1' };
    const INVOICE = 'One invoice for all small sales of today: ';

    it('shows the day before it, with its own Undo and its own invoice line', async () => {
        const mounted = await open({ evening: FIXED_PAGE }, FIXED, LOOK_AT_UNDO);
        expect(mounted.text()).toContain(`${INVOICE}₱3,750`);
        // The page still has the amount of the fix.
        server.page = { ...PAGE, evening: FIXED_PAGE };
        // It is another save than the one of the card, so the card reads once more.
        await tap(mounted, 'Undo', UNDONE, DAY, DAY, LOOK_AT_UNDO, LOOK_AT_UNDO);
        expect(mounted.text()).toContain('Sold₱3,850');
        expect(mounted.text()).not.toContain(INVOICE);
        expect(mounted.text()).not.toContain('Taken back');
        server.page = { ...PAGE, evening: SAVED };
        await vi.advanceTimersByTimeAsync(86_401_000);
        expect(mounted.text()).toContain(`${INVOICE}₱3,850`);
        expect(server.sent.filter(({ action }) => action === 'undo').map(({ blanks }) => blanks.receipt)).toEqual([
            'fix-1',
            'fix-1',
            'receipt-1',
            'receipt-1',
        ]);
    });
});

const SAVED_ALREADY = {
    answer: 'refused',
    why: '2027-01-18 is saved already. Nothing was changed.',
    receipt: RECEIPT,
};
const READY_TO_REST = { answer: 'ready', lines: [], seen_hash: 'hash-1' };
const RESTED = { answer: 'done', receipt: { ...RECEIPT, action: 'day.rest' } };
const NOTE = 'January 18, 2027 is saved already.';
const ON_THE_19TH: Evening = { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' };

describe('the table of a day that changes on another phone', () => {
    const FIXED = { ...DAY, numbers: { ...DAY.numbers, sold: '3950' }, receipt_id: 'fix-2' };
    const FIXED_PAGE = { ...SAVED, one_invoice: '3950', receipt_id: 'fix-2' };
    const REST_PAGE: Evening = { ...OPEN, state: 'rest' };
    const arrives = async (mounted: Mounted, evening: Evening, ...replies: Reply[]) => {
        server.page = { ...PAGE, evening };
        server.replies.push(...replies);
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
    };
    const savedHere = async () => {
        const mounted = await openWithCount();
        await save(mounted, DONE, DAY, LOOK_AT_UNDO);
        return mounted;
    };
    const takenBack = async () => {
        const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        server.page = PAGE;
        await tap(mounted, 'Undo', UNDONE, OPEN_DAY);
        return mounted;
    };
    const saved = () => open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
    const pressed = async () => {
        const mounted = await open();
        await save(mounted, { answer: 'needs_blank', blanks: [] });
        return mounted;
    };
    const rest = () => open({ evening: REST_PAGE });
    const reopened = async () => {
        const mounted = await rest();
        mounted.click('We were open');
        return mounted;
    };

    it.each<[string, () => Promise<Mounted>, Evening, Reply[], string[], string[]]>([
        ['saved, the same', saved, SAVED, [], ['Sold₱3,850'], ['One moment']],
        ['saved, fixed', saved, FIXED_PAGE, [FIXED, LOOK_AT_UNDO], ['Sold₱3,950', 'today: ₱3,950'], ['₱3,850']],
        [
            'saved here, fixed',
            savedHere,
            FIXED_PAGE,
            [FIXED, LOOK_AT_UNDO],
            ['Sold₱3,950', 'today: ₱3,950'],
            ['₱3,850'],
        ],
        ['saved, taken back', saved, OPEN, [], ['In the drawer now'], ['Sold']],
        [
            'saved here, taken back',
            savedHere,
            OPEN,
            [OPEN_DAY, READY],
            ['In the drawer now'],
            ['Saved at', 'Load again'],
        ],
        ['saved, rested', saved, REST_PAGE, [], ['Closed', 'We were open'], ['Sold']],
        ['saved here, rested', savedHere, REST_PAGE, [{ ...OPEN_DAY, state: 'rest' }], ['Closed'], ['Sold']],
        ['saved, not read', saved, FIXED_PAGE, ['lost'], ['No answer yet.', 'Load again'], ['Sold', 'Undo']],
        ['taken back, saved', takenBack, FIXED_PAGE, [FIXED, LOOK_AT_UNDO], ['Sold₱3,950'], ['Taken back']],
        ['open and empty, saved', () => open(), SAVED, [DAY, LOOK_AT_UNDO], ['Sold₱3,850'], ['In the drawer now']],
        ['open, pressed and empty, saved', pressed, SAVED, [DAY, LOOK_AT_UNDO], ['Sold₱3,850'], ['In the drawer now']],
        ['open and empty, rested', () => open(), REST_PAGE, [], ['Closed'], ['In the drawer now']],
        ['a rest day, saved', rest, SAVED, [DAY, LOOK_AT_UNDO], ['Sold₱3,850'], ['We were open']],
        ['a rest day with open boxes, the same', reopened, REST_PAGE, [], ['In the drawer now'], ['We were open']],
        ['a rest day with open boxes, saved', reopened, SAVED, [DAY, LOOK_AT_UNDO], ['Sold₱3,850'], ['We were open']],
        [
            'typed, saved',
            openWithCount,
            SAVED,
            [SAVED_ALREADY],
            ['January 18, 2027 is saved already. Nothing was changed.', 'Load again', 'In the drawer now'],
            ['Saved at'],
        ],
    ])('%s', async (_name, show, evening, replies, has, hasNot) => {
        const mounted = await show();
        await arrives(mounted, evening, ...replies);
        await look();
        for (const words of has) expect(mounted.text()).toContain(words);
        for (const words of hasNot) expect(mounted.text()).not.toContain(words);
    });

    it.each<[string, Reply, boolean]>([
        ['ready', READY, true],
        ['a question', { answer: 'question', question: 'gap', words: 'What happened?' }, false],
        ['no answer', 'lost', false],
    ])('typed, saved, and then open again: the note goes, and the card looks before a sum: %s', async (...row) => {
        const [, reply, hasSum] = row;
        const mounted = await openWithCount();
        await arrives(mounted, SAVED, SAVED_ALREADY);
        expect(mounted.text()).toContain(NOTE);
        expect(mounted.text()).not.toContain('Sold');
        const sent = server.sent.length;
        await arrives(mounted, OPEN, reply);
        expect(server.sent.slice(sent)).toMatchObject([{ action: 'day.close', save: false }]);
        expect(mounted.text()).not.toContain(NOTE);
        expect(mounted.text().includes('Sold₱3,850')).toBe(hasSum);
    });

    it.each<[string, Reply]>([
        ['ready', READY],
        ['a question', { answer: 'question', question: 'gap', words: 'What happened?' }],
    ])('an answer of the door that is newer than the page takes the note away: %s', async (_name, reply) => {
        const mounted = await openWithCount();
        await arrives(mounted, SAVED, SAVED_ALREADY);
        server.page = null;
        mounted.change('drawer_now', '3,280');
        await look(reply);
        expect(mounted.text()).not.toContain(NOTE);
    });

    it('"We were closed" that was refused for a cost has no such sentence after the look is ready', async () => {
        const mounted = await open();
        await tap(mounted, 'We were closed');
        mounted.change('how_often-every_week', '');
        const why = 'Ice 90 is saved for 2027-01-18, so it is not a rest day.';
        await save(mounted, { answer: 'refused', why });
        expect(mounted.text()).toContain('Ice');
        await arrives(mounted, REST_PAGE, READY_TO_REST);
        expect(mounted.text()).toContain('How often?');
        expect(mounted.text()).not.toContain('Ice');
        expect(mounted.text()).toContain('Save');
    });

    it.each<[string, Reply]>([
        ['the day is read', OPEN_DAY],
        ['the day is not read', 'lost'],
    ])('"is saved already" goes with the Undo of that save: %s', async (_name, reply) => {
        const mounted = await openWithCount();
        server.page = { ...PAGE, evening: SAVED };
        await save(mounted, SAVED_ALREADY, DAY, LOOK_AT_UNDO);
        expect(mounted.text()).toContain('is saved already.');
        server.page = PAGE;
        await tap(mounted, 'Undo', UNDONE, reply);
        expect(mounted.text()).not.toContain('is saved already.');
    });

    it('"is saved already" goes when the day that is read is not saved', async () => {
        const mounted = await open();
        await tap(mounted, 'We were closed');
        await look(READY_TO_REST);
        await save(mounted, SAVED_ALREADY, OPEN_DAY);
        expect(mounted.text()).not.toContain('is saved already.');
        expect(mounted.text()).toContain('Not closed yet');
    });

    const UNKNOWN: Evening = {
        ...OPEN,
        state: 'unknown',
        why: 'Someone is changing this day. Load it again.',
    };

    it.each<[string, () => Promise<Mounted>, string[], string[]]>([
        ['typed', openWithCount, ['In the drawer now', 'Sold₱3,850', 'Save'], ['is saved already', 'Load again']],
        ['the boxes, empty', () => open(), ['In the drawer now', 'Save'], ['Saved at', 'Load again']],
        ['a saved day', saved, ['Sold₱3,850', 'today: ₱3,850', 'Undo'], ['No answer yet']],
        ['a rest day', rest, ['Closed', 'We were open'], ['In the drawer now', 'Saved at']],
    ])('the page does not know the state of the day, and the card stays: %s', async (_name, show, has, hasNot) => {
        const mounted = await show();
        const sent = server.sent.length;
        await arrives(mounted, UNKNOWN);
        for (const words of has) expect(mounted.text()).toContain(words);
        for (const words of hasNot) expect(mounted.text()).not.toContain(words);
        expect(server.sent).toHaveLength(sent);
        const asked = server.asked.length;
        await vi.advanceTimersByTimeAsync(60_000);
        expect(server.asked).toHaveLength(asked + 1);
    });

    it('"Load again" stays with the numbers when the state is unknown by then', async () => {
        const mounted = await openWithCount();
        await arrives(mounted, SAVED, SAVED_ALREADY);
        server.page = { ...PAGE, evening: UNKNOWN };
        await tap(mounted, 'Load again');
        await tap(mounted, 'Leave them');
        expect(mounted.text()).toContain('No answer yet. Try again.');
        expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('3,270');
    });

    it.each<[string, Reply[], string]>([
        ['saved', [DAY, LOOK_AT_UNDO], 'Sold₱3,850'],
        ['open', [OPEN_DAY], 'In the drawer now'],
        ['a rest day', [{ ...OPEN_DAY, state: 'rest' }], 'We were open'],
        ['not shown', [{ answer: 'refused', why: UNKNOWN.why }], 'Someone is changing this day. Load it again.'],
    ])('a page that begins without the state asks the door: %s', async (_name, replies, words) => {
        const mounted = await open({ evening: UNKNOWN }, ...replies);
        await settle(mounted);
        expect(mounted.text()).toContain(words);
        if (words !== 'Sold₱3,850') expect(mounted.text()).not.toContain('Saved at');
    });

    it('a page that begins without the state keeps the numbers of the tab and their Save', async () => {
        await openWithCount();
        const mounted = await open({ evening: UNKNOWN }, READY);
        expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('3,270');
        expect(mounted.text()).toContain('Save');
        expect(mounted.text()).not.toContain('is saved already');
    });

    it('a day that is saved after the shop has a new day keeps its invoice line', async () => {
        const mounted = await openWithCount();
        await arrives(mounted, ON_THE_19TH);
        await save(mounted, DONE, DAY, LOOK_AT_UNDO);
        await settle(mounted);
        expect(mounted.text()).toContain('One invoice for all small sales of January 18, 2027: ₱3,850.');
    });

    it('"Load again" on numbers of an earlier day shows that saved day', async () => {
        await openWithCount();
        server.page = { ...PAGE, evening: ON_THE_19TH };
        server.days['2027-01-18'] = SAVED;
        const mounted = await open({ evening: ON_THE_19TH }, SAVED_ALREADY);
        expect(mounted.text()).toContain(NOTE);
        await tap(mounted, 'Load again');
        await tap(mounted, 'Leave them', DAY, LOOK_AT_UNDO);
        await settle(mounted);
        expect(mounted.text()).toContain('Sold₱3,850');
        expect(mounted.text()).toContain('January 18, 2027');
        expect(mounted.text()).not.toContain('In the drawer now');
    });

    it('Undo is sent for the save that the card shows', async () => {
        const mounted = await saved();
        await arrives(mounted, FIXED_PAGE, FIXED, LOOK_AT_UNDO);
        await tap(mounted, 'Undo', { answer: 'refused', why: 'Not now.' });
        expect(server.sent.at(-1)).toMatchObject({ action: 'undo', save: true, blanks: { receipt: 'fix-2' } });
    });

    it('an Undo that is on its way gets its answer first', async () => {
        const mounted = await saved();
        await tap(mounted, 'Undo', 'lost');
        await arrives(mounted, OPEN);
        expect(mounted.text()).toContain('No answer yet. Press Undo again.');
        await tap(mounted, 'Undo', UNDONE, OPEN_DAY);
        expect(mounted.text()).toContain('Taken back');
    });

    it('typed numbers stay until the person leaves them', async () => {
        const mounted = await openWithCount();
        await arrives(mounted, SAVED);
        const asked = 'Your numbers for January 18, 2027 are not saved. Leave them?';
        await tap(mounted, 'Load again');
        expect(mounted.text()).toContain(asked);
        mounted.click('Keep');
        expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('3,270');
        await tap(mounted, 'Load again');
        await tap(mounted, 'Leave them', DAY, LOOK_AT_UNDO);
        expect(mounted.text()).toContain('Sold₱3,850');
        await look();
        expect(mounted.text()).not.toContain('is saved already');
    });

    it('a look that finds the saved day keeps the typed numbers too', async () => {
        const mounted = await open();
        server.page = { ...PAGE, evening: SAVED };
        mounted.change('drawer_now', '3,270');
        const why = '2027-01-18 is saved already. Nothing was changed.';
        await look({ answer: 'refused', why, receipt: RECEIPT });
        await settle(mounted);
        expect(mounted.text()).toContain('January 18, 2027 is saved already.');
        expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('3,270');
        expect(server.tab.size).toBe(1);
    });
});

/** The two cards of an evening, each with something on it that is not saved. */
const CARDS = [
    {
        action: 'day.close',
        fill: openWithCount,
        start: () => open(),
        shows: 'In the drawer now',
        question: 'Your numbers for January 18, 2027 are not saved. Leave them?',
        leave: 'Leave them',
        done: [DONE, DAY, LOOK_AT_UNDO] as Reply[],
        result: 'Saved at 8:41 pm.',
        savedAs: SAVED,
    },
    {
        action: 'day.rest',
        fill: async () => {
            const mounted = await open();
            await tap(mounted, 'We were closed');
            mounted.change('how_often-every_week', '');
            await look(READY_TO_REST);
            return mounted;
        },
        start: async () => {
            const mounted = await open();
            await tap(mounted, 'We were closed');
            await look(READY_TO_REST);
            return mounted;
        },
        shows: 'How often?',
        question: 'Your choice for January 18, 2027 is not saved. Leave it?',
        leave: 'Leave it',
        done: [RESTED] as Reply[],
        result: 'Closed',
        savedAs: { ...OPEN, state: 'rest' } as Evening,
    },
];

describe.each(CARDS)('the card in work, by the same rows for both cards: $action', (card) => {
    const REST_PAGE: Evening = { ...OPEN, state: 'rest' };
    const arrives = async (mounted: Mounted, evening: Evening, ...replies: Reply[]) => {
        server.page = { ...PAGE, evening };
        server.replies.push(...replies);
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
    };
    const WORDS_ABOUT_THE_DAY = ['Saved at', 'is saved already', 'Not closed yet', 'We were open', 'Go on to'];

    it.each<[string, Evening]>([
        ['saved', SAVED],
        ['rested', REST_PAGE],
        ['open', OPEN],
        ['another day of the shop', ON_THE_19TH],
    ])('locked, and the page learns: %s', async (_name, evening) => {
        const mounted = await card.fill();
        await save(mounted, 'lost');
        await arrives(mounted, evening);
        expect(mounted.text()).toContain(card.shows);
        expect(mounted.text()).toContain('Save again');
        for (const words of WORDS_ABOUT_THE_DAY) expect(mounted.text()).not.toContain(words);
        await save(mounted, 'lost');
        expect(mounted.text()).toContain('Leave this one');
        expect(mounted.text()).toContain(card.shows);
    });

    it('locked, also after a reload', async () => {
        await save(await card.fill(), 'lost');
        const mounted = await open({ evening: card.savedAs }, 'lost');
        expect(mounted.text()).toContain(card.shows);
        expect(mounted.text()).toContain('Save again');
        for (const words of WORDS_ABOUT_THE_DAY) expect(mounted.text()).not.toContain(words);
    });

    it.each<[string, Evening]>([
        ['saved', SAVED],
        ['rested', REST_PAGE],
    ])('a save on its way, and the page learns: %s', async (_name, evening) => {
        const mounted = await card.fill();
        await save(mounted, new Promise(() => {}));
        server.page = { ...PAGE, evening };
        await vi.advanceTimersByTimeAsync(20_000);
        await vi.advanceTimersByTimeAsync(60_000);
        await settle(mounted);
        expect(server.asked.length).toBeGreaterThan(1);
        expect(mounted.text()).toContain(card.shows);
        for (const words of WORDS_ABOUT_THE_DAY) expect(mounted.text()).not.toContain(words);
    });

    it('filled, and saved elsewhere: it stays with the note, which goes when the day is open again', async () => {
        const mounted = await card.fill();
        await arrives(mounted, SAVED, SAVED_ALREADY);
        expect(mounted.text()).toContain(NOTE);
        expect(mounted.text()).toContain(card.shows);
        const hasSave = () => mounted.text().includes('Save');
        expect(hasSave()).toBe(false);
        const sent = server.sent.length;
        // Enter in a field sends the form too.
        await save(mounted);
        expect(server.sent).toHaveLength(sent);
        await arrives(mounted, OPEN, READY);
        expect(hasSave()).toBe(true);
        expect(server.sent.slice(sent)).toMatchObject([{ action: card.action, save: false }]);
        expect(mounted.text()).not.toContain(NOTE);
        expect(mounted.text()).toContain(card.shows);
    });

    it('filled, and a look finds the saved day: it stays with the note', async () => {
        const mounted = await card.fill();
        server.page = { ...PAGE, evening: SAVED };
        if (card.action === 'day.close') mounted.change('drawer_now', '3,280');
        else mounted.change('how_often-every_week', '');
        await look(SAVED_ALREADY);
        await settle(mounted);
        expect(mounted.text()).toContain(NOTE);
        expect(mounted.text()).toContain(card.shows);
    });

    it('filled, and "Load again" asks before the saved day', async () => {
        const mounted = await card.fill();
        await arrives(mounted, SAVED, SAVED_ALREADY);
        await tap(mounted, 'Load again');
        expect(mounted.text()).toContain(card.question);
        await tap(mounted, 'Keep');
        expect(mounted.text()).toContain(card.shows);
        await tap(mounted, 'Load again');
        await tap(mounted, card.leave, DAY, LOOK_AT_UNDO);
        expect(mounted.text()).toContain('Sold₱3,850');
        expect(server.focused.at(-1)).toBe('Monday, January 18, 2027');
        await look();
    });

    it('filled, and rested elsewhere: it stays', async () => {
        const mounted = await card.fill();
        await arrives(mounted, REST_PAGE, READY);
        expect(mounted.text()).toContain(card.shows);
    });

    it('filled, and the shop has a new day: "Go on" asks', async () => {
        const mounted = await card.fill();
        await arrives(mounted, ON_THE_19TH);
        await tap(mounted, 'Go on to January 19, 2027');
        expect(mounted.text()).toContain(card.question);
        await tap(mounted, card.leave);
        expect(mounted.text()).toContain('January 19, 2027');
        expect(mounted.text()).not.toContain('January 18, 2027');
        await look();
    });

    it.each<[string, Evening, Reply[], string]>([
        ['saved', SAVED, [DAY, LOOK_AT_UNDO], 'Sold₱3,850'],
        ['rested', REST_PAGE, [], 'We were open'],
    ])('with nothing on it, and the page learns: %s', async (_name, evening, replies, words) => {
        const mounted = await card.start();
        await arrives(mounted, evening, ...replies);
        await look();
        expect(mounted.text()).toContain(words);
        expect(mounted.text()).not.toContain(card.shows);
    });

    it('a save asks the page about its day, and the focus goes to the result', async () => {
        const mounted = await card.fill();
        server.page = { ...PAGE, evening: card.savedAs };
        const asked = server.asked.length;
        await save(mounted, ...card.done);
        expect(mounted.text()).toContain(card.result);
        expect(server.asked.slice(asked)).toEqual(['/w/carinderia/today?shop=shop-1&day=2027-01-18']);
        expect(server.focused.at(-1)).toBe('Monday, January 18, 2027');
    });

    it('a look that finds its save after a reload does the same without the focus', async () => {
        await save(await card.fill(), 'lost');
        server.page = { ...PAGE, evening: card.savedAs };
        const [done, ...after] = card.done;
        const mounted = await open({}, { ...(done as object), answer: 'already_done' }, ...after);
        await settle(mounted);
        expect(mounted.text()).toContain(card.result);
        expect(mounted.text()).not.toContain(card.shows);
        expect(server.focused).toEqual([]);
    });
});

describe('a rest day that was saved here', () => {
    const rested = async () => {
        const mounted = await open();
        await tap(mounted, 'We were closed');
        await look(READY_TO_REST);
        await save(mounted, RESTED);
        return mounted;
    };
    const arrives = async (mounted: Mounted, evening: Evening, ...replies: Reply[]) => {
        server.page = { ...PAGE, evening };
        server.replies.push(...replies);
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
    };

    it.each([true, false])(
        '"We were open" at once: the boxes stay, with an answer of the page: %s',
        async (hasPage) => {
            const mounted = await open();
            await tap(mounted, 'We were closed');
            await look(READY_TO_REST);
            server.page = hasPage ? { ...PAGE, evening: { ...OPEN, state: 'rest' } } : null;
            await save(mounted, RESTED);
            mounted.click('We were open');
            await arrives(mounted, { ...OPEN, state: 'rest' });
            expect(mounted.text()).toContain('In the drawer now');
            expect(mounted.text()).not.toContain('We were open');
        },
    );

    it.each<[string, Evening, Reply[], string]>([
        ['the same', { ...OPEN, state: 'rest' }, [], 'We were open'],
        ['saved', SAVED, [DAY, LOOK_AT_UNDO], 'Sold₱3,850'],
        ['open', OPEN, [], 'In the drawer now'],
    ])('the page now says: %s', async (_name, evening, replies, words) => {
        const mounted = await rested();
        await arrives(mounted, evening, ...replies);
        expect(mounted.text()).toContain(words);
        expect(mounted.text()).not.toContain('How often?');
        await look();
    });
});

it('the invoice line names the day, unless it is the day that the shop has now', async () => {
    for (const [locale, now, then] of [
        ['en', 'small sales of today: ₱3,850.', 'small sales of January 18, 2027: ₱3,850.'],
        ['fil', 'benta ngayon: ₱3,850.', 'benta noong Enero 18, 2027: ₱3,850.'],
    ]) {
        page.locale = locale;
        const today = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        expect(today.text()).toContain(now);
        server.page = { ...PAGE, evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' } };
        await vi.advanceTimersByTimeAsync(60_000);
        expect(today.text()).toContain(then);
        server.page = null;
        const ofTheAddress = await open({ evening: { ...SAVED, shop_today: '2027-01-19' } }, DAY, LOOK_AT_UNDO);
        expect(ofTheAddress.text()).toContain(then);
        expect(ofTheAddress.text()).not.toContain(now);
    }
});

describe('an Undo whose day is not read', () => {
    const CHANGING = { answer: 'refused', why: 'Someone is changing this day. Load it again.' };
    it.each<[string, Reply, boolean, string]>([
        ['the day has no answer', 'lost', true, 'No answer yet.'],
        ['the day is refused', CHANGING, true, 'No answer yet.'],
        ['the page has no answer', OPEN_DAY, false, 'No answer yet.'],
        ['the person is signed out', 'signed out', true, 'You are signed out.'],
    ])('says so and reads again: %s', async (_name, reply, hasPage, words) => {
        const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        server.page = hasPage ? PAGE : null;
        await tap(mounted, 'Undo', UNDONE, reply);
        expect(mounted.text()).toContain(words);
        expect(mounted.text()).toContain('Load again');
        for (const unread of ['Taken back', 'Sold', 'One invoice', 'Close the day', 'In the drawer now'])
            expect(mounted.text()).not.toContain(unread);
        server.page = PAGE;
        await tap(mounted, 'Load again', OPEN_DAY);
        expect(mounted.text()).toContain('Taken back');
        expect(mounted.text()).not.toContain(words);
    });
});

it('no number stays as the one of the day when the page knows a newer save and the door gives no answer', async () => {
    const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
    server.page = null;
    await tap(mounted, 'Undo', UNDONE, DAY, LOOK_AT_UNDO);
    expect(mounted.text()).toContain('Sold');
    expect(mounted.text()).toContain('No answer yet.');

    // Another request brings the newest values.
    server.page = { ...PAGE, evening: { ...SAVED, receipt_id: 'receipt-9' } };
    server.replies.push('lost');
    await vi.advanceTimersByTimeAsync(60_000);
    await settle(mounted);
    expect(mounted.text()).not.toContain('Sold');
    expect(mounted.text()).toContain('No answer yet. Try again.');
    await tap(mounted, 'Load again', { ...DAY, receipt_id: 'receipt-9' }, LOOK_AT_UNDO);
    expect(mounted.text()).toContain('Sold');
    expect(mounted.text()).not.toContain('No answer yet.');
});

describe('a press waits for an answer of the page that takes 8 seconds', () => {
    const comesLate = async (mounted: Mounted) => {
        await vi.advanceTimersByTimeAsync(8_000);
        await settle(mounted);
    };

    it('"Go on" arrives', async () => {
        const mounted = await open({ evening: { ...SAVED, shop_today: '2027-01-19' } }, DAY, LOOK_AT_UNDO);
        server.page = { ...PAGE, evening: ON_THE_19TH };
        server.pageAfter = 8_000;
        await tap(mounted, 'Go on to January 19, 2027');
        expect(mounted.text()).toContain('One moment…');
        await comesLate(mounted);
        expect(mounted.text()).toContain('Tuesday, January 19, 2027');
        expect(mounted.text()).not.toContain('No answer yet.');
    });

    it('an Undo that was done shows the day', async () => {
        const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        server.page = PAGE;
        server.pageAfter = 8_000;
        await tap(mounted, 'Undo', UNDONE, OPEN_DAY);
        await comesLate(mounted);
        expect(mounted.text()).toContain('Taken back');
        expect(mounted.text()).not.toContain('No answer yet.');
    });

    it('a Save shows the invoice line', async () => {
        const mounted = await openWithCount();
        server.page = { ...PAGE, evening: SAVED };
        server.pageAfter = 8_000;
        await save(mounted, DONE, DAY, LOOK_AT_UNDO);
        await comesLate(mounted);
        expect(mounted.text()).toContain('One invoice for all small sales of today: ₱3,850.');
    });

    it('what the page asks by itself does not wait so long', async () => {
        const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        server.page = { ...PAGE, evening: { ...SAVED, one_invoice: '3950' } };
        server.pageAfter = 8_000;
        await vi.advanceTimersByTimeAsync(60_000);
        await comesLate(mounted);
        expect(mounted.text()).toContain('₱3,850');
        expect(mounted.text()).not.toContain('₱3,950');
    });
});

describe('"not saved" is said only of what the door did not save', () => {
    const goesOn = async (mounted: Mounted) => {
        server.page = { ...PAGE, evening: ON_THE_19TH };
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
        await tap(mounted, 'Go on to January 19, 2027');
    };
    const saves = async (...replies: Reply[]) => savesAs(SAVED, ...replies);
    const savesAs = async (evening: Evening, ...replies: Reply[]) => {
        const mounted = await openWithCount();
        server.page = { ...PAGE, evening };
        server.days['2027-01-18'] = SAVED;
        await save(mounted, ...replies);
        return mounted;
    };
    const undoes = async (receipt_id: string, ...replies: Reply[]) => {
        const mounted = await savesAs({ ...SAVED, receipt_id }, DONE, { ...DAY, receipt_id }, LOOK_AT_UNDO);
        await tap(mounted, 'Undo', UNDONE, ...replies);
        return mounted;
    };
    const OTHER = { answer: 'refused', why: 'It was saved before, with other values.', receipt: RECEIPT };

    it.each<[string, () => Promise<Mounted>, boolean]>([
        ['saved, and the day is not read', () => saves(DONE, 'lost'), false],
        ['saved already, and the day is not read', () => saves({ ...DONE, answer: 'already_done' }, 'lost'), false],
        ['saved, and the day is read', () => saves(DONE, DAY, LOOK_AT_UNDO), false],
        ['saved before with other values', () => saves(OTHER, 'lost'), true],
        ['saved and taken back before', () => saves({ ...DONE, answer: 'already_taken_back' }, 'lost'), true],
        ['taken back, and the day is not read', () => undoes('receipt-1', 'lost'), true],
        ['taken back, and the day is read', () => undoes('receipt-1', OPEN_DAY), true],
        ['the Undo of a fix, and the day is not read', () => undoes('fix-2', 'lost'), false],
    ])('"Go on" asks by the last answer of the door: %s', async (_name, show, isAsked) => {
        const mounted = await show();
        await goesOn(mounted);
        expect(mounted.text().includes('are not saved. Leave them?')).toBe(isAsked);
        if (isAsked) return;
        expect(mounted.text()).toContain('January 19, 2027');
        expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('');
        await look();
    });
});

it('an Undo that is refused says why, and the day stays', async () => {
    const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
    await tap(mounted, 'Undo', { answer: 'refused', why: 'A later day is saved. Take the days back first.' });
    expect(mounted.text()).toContain('A later day is saved. Take the days back first.');
    expect(mounted.text()).toContain('Leave ₱2,700 in the drawer.');
});

it.each([
    ['no answer', 'lost' as const, 'No answer yet. Try again.'],
    [
        'a day that changes',
        { answer: 'refused', why: 'Someone is changing this day. Load it again.' },
        'Someone is changing this day.',
    ],
])('a day that can not be read has a button to ask again: %s', async (_name, reply, words) => {
    const mounted = await open({ evening: SAVED }, reply);
    expect(mounted.text()).toContain(words);
    await tap(mounted, 'Load again', DAY, LOOK_AT_UNDO);
    await settle(mounted);
    expect(mounted.text()).toContain('Saved at 8:41 pm.');
});

it('when the day of the shop has ended, the saved day leads to the new one', async () => {
    const mounted = await openWithCount();
    await save(mounted, DONE, DAY, LOOK_AT_UNDO);
    server.page = { ...PAGE, evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' } };
    await vi.advanceTimersByTimeAsync(60_000);
    expect(mounted.text()).toContain('₱3,850');
    await tap(mounted, 'Go on to January 19, 2027');
    expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('');
    mounted.change('drawer_now', '90');
    await look(READY);
    expect(server.sent.at(-1)?.blanks.day).toBe('2027-01-19');
});

describe('what was asked for later is the newer word about the day', () => {
    const FIX = { ...RECEIPT, id: 'fix-2', action: 'day.fix' };

    it.each<[string, Evening, Reply[], string, string]>([
        ['saved', OPEN, [DAY, LOOK_AT_UNDO], 'Sold₱3,850', 'In the drawer now'],
        ['open', { ...OPEN, state: 'rest' }, [OPEN_DAY], 'In the drawer now', 'Closed'],
    ])('the door said %s, and the page that was asked before answers after it', async (...row) => {
        const [, evening, replies, words, older] = row;
        const mounted = await open({ evening: SAVED }, 'lost');
        server.page = { ...PAGE, evening };
        server.pageAfter = 3_000;
        await vi.advanceTimersByTimeAsync(60_000);
        await tap(mounted, 'Load again', ...replies);
        await vi.advanceTimersByTimeAsync(3_000);
        await settle(mounted);
        expect(mounted.text()).toContain(words);
        expect(mounted.text()).not.toContain(older);
    });

    it('a save that another phone took back while "Go on" waits has its numbers again', async () => {
        let come: (answer: object) => void = () => {};
        const mounted = await openWithCount();
        server.page = { ...PAGE, evening: SAVED };
        await save(mounted, DONE, DAY, new Promise<object>((resolve) => (come = resolve)));
        server.page = { ...PAGE, evening: ON_THE_19TH };
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
        server.pageAfter = 3_000;
        await tap(mounted, 'Go on to January 19, 2027');
        server.replies.push(OPEN_DAY);
        come({ ...UNDONE, answer: 'already_done' });
        await settle(mounted);
        await vi.advanceTimersByTimeAsync(3_000);
        await settle(mounted);
        expect(mounted.text()).toContain('January 18, 2027');
        expect([...server.tab.values()].join()).toContain('3,270');
    });

    it('the look of "We were closed" names a fix, and the saved day is read again', async () => {
        const come: Array<(answer: object) => void> = [];
        const late = () => new Promise<object>((resolve) => void come.push(resolve));
        const shops = [SOFTWARE];
        const mounted = await open({ shops });
        server.page = { ...PAGE, shops, evening: SAVED };
        await save(mounted, { ...READY, sold: '0', lines: [] });
        await save(mounted, late());
        await tap(mounted, 'We were closed');
        server.replies.push(DAY, LOOK_AT_UNDO);
        come[0](DONE);
        await settle(mounted);
        expect(mounted.text()).toContain('Sold₱3,850');
        await look(late());
        server.replies.push({ ...DAY, numbers: { ...DAY.numbers, sold: '3950' }, receipt_id: 'fix-2' }, LOOK_AT_UNDO);
        come[1]({ answer: 'refused', why: 'It is saved.', receipt: FIX });
        await settle(mounted);
        expect(mounted.text()).toContain('Sold₱3,950');
    });
});

describe('only a press moves the focus', () => {
    const FIXED = { ...DAY, receipt_id: 'fix-2' };

    it('a load and a day that is read in the background leave it where it is', async () => {
        const mounted = await open({ evening: SAVED }, DAY, LOOK_AT_UNDO);
        mounted.click('Add a cost');
        server.page = { ...PAGE, evening: { ...SAVED, receipt_id: 'fix-2' } };
        server.replies.push(FIXED, LOOK_AT_UNDO);
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
        expect(server.sent.at(-1)?.blanks).toEqual({ receipt: 'fix-2' });
        expect(server.focused).toEqual([]);
    });

    it('a kept evening that was saved leaves it too', async () => {
        const first = await openWithCount();
        await save(first, 'lost');
        const mounted = await open({}, { ...DONE, answer: 'already_done' }, DAY, LOOK_AT_UNDO);
        await settle(mounted);
        expect(mounted.text()).toContain('Saved at 8:41 pm.');
        expect(server.focused).toEqual([]);
    });

    it('Save, Undo, "Load again" and "Go on" lead to their result', async () => {
        const mounted = await openWithCount();
        server.page = { ...PAGE, evening: SAVED };
        await save(mounted, DONE, 'lost');
        // Its result has no number yet, so the focus goes to the day on the card.
        expect(server.focused).toEqual(['Monday, January 18, 2027']);
        await tap(mounted, 'Load again', DAY, LOOK_AT_UNDO);
        expect(server.focused.slice(1)).toEqual(['Monday, January 18, 2027']);
        server.page = PAGE;
        await tap(mounted, 'Undo', UNDONE, OPEN_DAY);
        expect(server.focused.slice(2)).toEqual(['Monday, January 18, 2027']);
        server.page = { ...PAGE, evening: ON_THE_19TH };
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
        expect(server.focused).toHaveLength(3);
        await tap(mounted, 'Go on to January 19, 2027');
        await tap(mounted, 'Leave them');
        expect(server.focused.at(-1)).toBe('Tuesday, January 19, 2027');
    });
});
