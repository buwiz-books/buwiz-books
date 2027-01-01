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
        ['saved here, rested', savedHere, REST_PAGE, [{ ...OPEN_DAY, state: 'rest' }, READY], ['Closed'], ['Sold']],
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
        const why = '2027-01-18 is saved already. Nothing was changed.';
        await look({ answer: 'refused', why, receipt: RECEIPT });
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
    await look({ answer: 'needs_blank', blanks: [] });
    expect(server.sent.at(-1)?.blanks.day).toBe('2027-01-19');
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
        expect(server.focused).toEqual(['Load again']);
        await tap(mounted, 'Load again', DAY, LOOK_AT_UNDO);
        expect(server.focused.slice(1)).toEqual(['Saved at 8:41 pm.']);
        server.page = PAGE;
        await tap(mounted, 'Undo', UNDONE, OPEN_DAY);
        expect(server.focused.slice(2)).toEqual(['Taken back']);
        server.page = { ...PAGE, evening: ON_THE_19TH };
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
        expect(server.focused).toHaveLength(3);
        await tap(mounted, 'Go on to January 19, 2027');
        await tap(mounted, 'Leave them');
        expect(server.focused.at(-1)).toBe('Tuesday, January 19, 2027');
        await look({ answer: 'needs_blank', blanks: [] });
    });
});
