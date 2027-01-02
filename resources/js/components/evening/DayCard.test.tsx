import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { VisitOptions } from '@inertiajs/core';
import {
    CARINDERIA,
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
    SAVED,
    settle,
    SOFTWARE,
    server,
    startServer,
    stopServer,
    tap,
    type Mounted,
    type Reply,
} from './testEvening';
import { emptyEvening, NEW_LINE, type Evening } from './Boxes';
import type { Line } from '@/types/act';

const page = vi.hoisted(() => ({
    url: '',
    locale: 'en',
    visit: vi.fn<(url: string, options: VisitOptions) => void>(),
}));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { visit: page.visit },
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
    page.visit.mockReset();
});
afterEach(stopServer);

const isLocked = (mounted: Awaited<ReturnType<typeof open>>) => mounted.find((props) => 'disabled' in props).disabled;
const valueOf = (mounted: Awaited<ReturnType<typeof open>>, id: string) =>
    mounted.find((props) => props.id === id).value;
const keptInTab = () => [...server.tab.keys()];
/** The page asks for its newest values, and gets this evening. */
const comes = async (mounted: Mounted, evening: Evening, ...replies: Reply[]) => {
    server.page = { ...PAGE, evening };
    server.replies.push(...replies);
    await vi.advanceTimersByTimeAsync(86_401_000);
    await settle(mounted);
};
const question = (kind: string, words: string, more = {}) => ({ answer: 'question', question: kind, words, ...more });
const refused = (why: string, more = {}) => ({ answer: 'refused', why, ...more });
const GAP = question('gap', 'The money says 3850 and the other number says 4000: 150 is missing. What happened?');
const OWED = question('owed_before', 'Did Tess owe this from before?', { person: 'tess' });
const CHECK = question('check_numbers', 'Tess owes 100 and can not pay 150. Write at most 100.');
const SAVED_ALREADY = '2027-01-18 is saved already. Nothing was changed.';

it('the sum on the card is the one of the door', async () => {
    const mounted = await openWithCount();
    const text = mounted.text();
    for (const shown of ['₱3,850', 'Cash on Hand₱2,810', 'GCash₱780', 'Dodong₱260']) expect(text).toContain(shown);
    expect(text).not.toContain('Cost of Goods Sold₱1,500Cost');
    expect(server.sent.map(({ save: isSave }) => isSave)).toEqual([false]);
});

it('the card says what the door knows beside the sum', async () => {
    const mounted = await open();
    mounted.change('drawer_now', '3,270');
    await look({
        ...READY,
        it_fits: false,
        gap: '50',
        open_days_before: ['2027-01-16'],
        saved_earlier: [{ what: 'Ice', amount: '90' }],
    });
    for (const shown of ['Gap to the register: ₱50', 'Saved before: Ice ₱90', 'January 16, 2027'])
        expect(mounted.text()).toContain(shown);
    const link = mounted.find((props) => String(props.href).includes('day='));
    expect(link.href).toBe('/w/carinderia/today?shop=shop-1&day=2027-01-16');
});

it('a card that comes back with its sentence, because the day is open again, leaves the focus where it is', async () => {
    const mounted = await open();
    server.page = PAGE;
    await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'drawer_now', why: 'Fill this in.' }] });
    expect(server.focused).toEqual(['drawer_now']);
    await comes(mounted, { ...OPEN, state: 'rest' });
    expect(mounted.text()).toContain('Closed');
    await comes(mounted, { ...OPEN });
    expect(mounted.text()).toContain('Fill this in.');
    expect(server.focused).toEqual(['drawer_now']);
});

describe('the table of the evening', () => {
    it.each<[string, Reply[], string, 'open' | 'locked' | 'gone', 'kept' | 'dropped']>([
        ['done', [DONE, DAY], 'Saved at 8:41 pm.', 'gone', 'dropped'],
        ['already done', [{ ...DONE, answer: 'already_done' }, DAY], 'Saved at 8:41 pm.', 'gone', 'dropped'],
        [
            'already taken back',
            [
                { ...DONE, answer: 'already_taken_back' },
                { ...DAY, state: 'open', numbers: null, receipt_id: undefined },
            ],
            'Not closed yet',
            'gone',
            'kept',
        ],
        ['saved with another card', [refused(SAVED_ALREADY, { receipt: RECEIPT }), DAY], SAVED_ALREADY, 'gone', 'kept'],
        [
            'needs a blank',
            [{ answer: 'needs_blank', blanks: [{ name: 'paid_out', why: 'Line 2, amount: Fill this in.' }] }],
            'Line 2, amount: Fill this in.',
            'open',
            'kept',
        ],
        ['another one?', [question('another_one', 'Is this another one?')], 'Is this another one?', 'open', 'kept'],
        ['a closed month', [question('closed_month', 'Write this today?')], 'Write this today?', 'open', 'kept'],
        [
            'look again',
            [{ ...READY, ...question('look_again', 'Look at it, and save again.'), sold: '3950' }],
            '₱3,950',
            'open',
            'kept',
        ],
        ['a gap', [GAP], GAP.words, 'open', 'kept'],
        ['an old debt', [OWED], OWED.words, 'open', 'kept'],
        ['numbers that can not be', [CHECK], CHECK.words, 'open', 'kept'],
        ['refused', [refused('This day is after today.')], 'This day is after today.', 'open', 'kept'],
        [
            'refused with a day to fix',
            [refused('This day is saved.', { fix_day: { shop: 'shop-1', day: '2027-01-18' } })],
            'This day is saved.',
            'open',
            'kept',
        ],
        ['no answer', ['lost'], 'No answer yet. Save again.', 'locked', 'kept'],
        ['the server failed', [new Response('{}', { status: 500 })], 'No answer yet. Save again.', 'locked', 'kept'],
        ['signed out', ['signed out'], 'You are signed out. Your numbers are kept.', 'open', 'kept'],
        [
            'no right',
            [new Response('{"message":"You may not close a day."}', { status: 403 })],
            'You may not close a day.',
            'open',
            'kept',
        ],
    ])('%s', async (name, replies, shows, card, key) => {
        const mounted = await openWithCount();
        await save(mounted, ...replies);
        await settle(mounted);
        expect(mounted.text()).toContain(shows);
        // The saved day has it, and a sentence that names a day to fix.
        const hasFix = ['done', 'already done', 'saved with another card', 'refused with a day to fix'].includes(name);
        expect(mounted.text().includes('Fix the day')).toBe(hasFix);

        const ofTheCard = server.sent.filter(({ action }) => action === 'day.close');
        expect(new Set(ofTheCard.map((request) => request.repeat_key)).size).toBe(1);
        expect(ofTheCard.map((request) => [request.save, request.seen_hash])).toEqual([
            [false, null],
            [true, 'hash-1'],
        ]);
        if (card === 'gone') expect(() => valueOf(mounted, 'drawer_now')).toThrow();
        else expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
        if (card !== 'gone') expect(isLocked(mounted)).toBe(card === 'locked');
        expect(keptInTab()).toEqual(key === 'kept' ? ['books.act.1:1:carinderia:day.close:shop-1'] : []);
        expect(server.phone.size).toBe(card === 'locked' ? 1 : 0);
    });

    it.each<[string, object, string, object]>([
        ['another one?', question('another_one', 'Another?'), 'Yes, another one', { another_one: true }],
        ['a closed month', question('closed_month', 'Today?'), 'Write it today', { write_today: true }],
        ['an old debt', OWED, 'Yes', { owed_before: { tess: true } }],
        ['no old debt', OWED, 'No', { owed_before: { tess: false } }],
    ])('the answer to a question goes with the next look and the save: %s', async (_name, asked, label, answers) => {
        const mounted = await openWithCount();
        await save(mounted, asked);
        await tap(mounted, label, { ...READY, seen_hash: 'hash-2' });
        expect(mounted.text()).toContain('Is this right? Press again.');
        await save(mounted, DONE, DAY);
        expect(server.sent.slice(2, 4)).toMatchObject([
            { save: false, answers },
            { save: true, seen_hash: 'hash-2', answers },
        ]);
    });

    it('a gap needs words, and keeps the answers before it', async () => {
        const mounted = await openWithCount();
        await save(mounted, OWED);
        await tap(mounted, 'Yes', GAP);
        await tap(mounted, 'Go on');
        expect(server.sent).toHaveLength(3);
        mounted.change('gap', 'I gave too much change');
        await tap(mounted, 'Go on', READY);
        expect(server.sent[3].answers).toEqual({ owed_before: { tess: true }, gap: 'I gave too much change' });
    });

    it.each([
        ['another one?', question('another_one', 'Another?'), 'No'],
        ['a closed month', question('closed_month', 'Today?'), 'No'],
        ['a gap', GAP, 'Back to the numbers'],
        ['numbers that can not be', CHECK, 'Back to the numbers'],
    ])('the way back from a question keeps the evening: %s', async (_name, asked, label) => {
        const mounted = await openWithCount();
        await save(mounted, asked);
        await tap(mounted, label);
        expect(mounted.text()).not.toContain(asked.words);
        expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
        expect(keptInTab()).toHaveLength(1);
        expect(server.sent).toHaveLength(2);
    });
});

it('a locked evening sends the same request again, also after a reload', async () => {
    const first = await openWithCount();
    await save(first, 'lost');
    const again = await open({}, READY);
    expect(again.text()).toContain('No answer yet. Save again.');
    expect(isLocked(again)).toBe(true);
    await save(again, DONE, DAY);
    expect(server.sent[3]).toEqual(server.sent[1]);
    expect(again.text()).toContain('Saved at 8:41 pm.');
    expect(server.phone.size).toBe(0);
});

it('each shop and each day of the address has an evening of its own', async () => {
    await openWithCount();
    page.url = '/w/carinderia/today?shop=shop-1&day=2027-01-16';
    const earlier = await open({ evening: { ...OPEN, day: '2027-01-16' } });
    expect(valueOf(earlier, 'drawer_now')).toBe('');
    expect(server.asked.at(-1)).toBe('/w/carinderia/today?shop=shop-1&day=2027-01-16');
    page.url = '/w/carinderia/today';
    const today = await open({}, READY);
    expect(valueOf(today, 'drawer_now')).toBe('3,270');
});

describe('the table of the day that changes', () => {
    const REST = { answer: 'done', receipt: { ...RECEIPT, action: 'day.rest' } };
    const LOOK = { answer: 'ready', lines: [], seen_hash: 'hash-1' };
    const UNDONE = { answer: 'done', receipt: { ...RECEIPT, id: 'receipt-2', action: 'undo' } };
    const OPEN_DAY = { ...DAY, state: 'open', numbers: null, receipt_id: undefined };
    const FIXED = { ...DAY, receipt_id: 'fix-1' };
    const undo = async (day: object, ...after: Reply[]) => {
        const mounted = await open({ evening: SAVED }, day, LOOK);
        server.page = PAGE;
        await tap(mounted, 'Undo', UNDONE, ...after);
        return mounted;
    };
    const viewer = { canSave: false, canClose: false, canSetUpShops: false };

    const FOLLOWS = ['open', 'open, for a rest day', 'a person who may only look', 'the card of a rest day'];

    /** What is shown, the button of that state and the action that it leads to. */
    const states: Array<[string, () => ReturnType<typeof open>, string | null, string | null]> = [
        ['open', () => open(), null, 'day.close'],
        ['open, for a rest day', () => open(), 'We were closed', 'day.rest'],
        ['typed', openWithCount, null, 'day.close'],
        ['saved', () => open({ evening: SAVED }, DAY, LOOK), null, null],
        ['a rest day', () => open({ evening: { ...OPEN, state: 'rest' } }), 'We were open', 'day.close'],
        [
            'a rest day that was saved here',
            async () => {
                const mounted = await open();
                await tap(mounted, 'We were closed');
                await look(LOOK);
                await save(mounted, REST);
                return mounted;
            },
            'We were open',
            'day.close',
        ],
        [
            'the card of a rest day',
            async () => {
                const mounted = await open();
                await tap(mounted, 'We were closed');
                await look(LOOK);
                return mounted;
            },
            'We were open',
            'day.close',
        ],
        ['taken back', () => undo(DAY, OPEN_DAY), 'Close the day', 'day.close'],
        ['after the Undo of a fix', () => undo(FIXED, DAY, LOOK), null, null],
        ['a person who may only look', () => open({ ...viewer }), null, null],
        [
            'a rest day for who may only look',
            () => open({ ...viewer, evening: { ...OPEN, state: 'rest' } }),
            null,
            null,
        ],
        ['a saved day for who may only look', () => open({ ...viewer, evening: SAVED }, DAY), null, null],
    ];
    const rows = states.flatMap(([name, ...state]) => [
        [name, false, ...state] as const,
        // These go to the new day by themselves.
        ...(FOLLOWS.includes(name) ? [] : [[name, true, ...state] as const]),
    ]);
    const moveOn = async (mounted: Awaited<ReturnType<typeof open>>) => {
        server.page = { ...PAGE, evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' } };
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
    };
    const GO_ON = 'Go on to January 19, 2027';
    const ASKED = 'Your numbers for January 18, 2027 are not saved. Leave them?';

    it.each(rows)('%s, moved on: %s', async (_name, hasMoved, show, button, action) => {
        const mounted = await show();
        if (hasMoved) await moveOn(mounted);
        expect(mounted.text()).toContain('January 18, 2027');
        expect(mounted.text().includes(GO_ON)).toBe(hasMoved);

        if (button) await tap(mounted, button);
        if (action === 'day.close') mounted.change('drawer_now', '3,270');
        if (action) {
            await look(READY);
            expect(server.sent.at(-1)).toMatchObject({ action, blanks: { day: '2027-01-18' } });
        }
        expect(mounted.text()).toContain('January 18, 2027');
        if (!hasMoved) return;

        const sent = server.sent.length;
        await tap(mounted, GO_ON);
        if (action === 'day.close') {
            expect(mounted.text()).toContain(ASKED);
            await tap(mounted, 'Leave them');
        }
        for (const old of ['January 18, 2027', 'Taken back', 'Saved at', GO_ON])
            expect(mounted.text()).not.toContain(old);
        expect(mounted.text()).toContain('January 19, 2027');
        if (mounted.text().includes('You can look here.')) {
            expect(mounted.text()).toContain('Not closed yet');
            return;
        }
        expect(valueOf(mounted, 'drawer_now')).toBe('');
        mounted.change('drawer_now', '90');
        await look(READY);
        expect(server.sent.slice(sent).map(({ blanks }) => blanks.day)).toEqual(['2027-01-19']);
    });

    it.each<[string, () => ReturnType<typeof open>]>([
        ['nothing was pressed', () => open()],
        [
            'Save was pressed',
            async () => {
                const mounted = await open();
                await save(mounted, { answer: 'needs_blank', blanks: [] });
                return mounted;
            },
        ],
        [
            'a number was cleared',
            async () => {
                const mounted = await openWithCount();
                mounted.change('drawer_now', '');
                await look();
                return mounted;
            },
        ],
        [
            '"We were closed" was opened, and refused',
            async () => {
                const mounted = await open();
                await tap(mounted, 'We were closed');
                await save(mounted, refused('Ice is saved for this day, so it is not a rest day.'));
                return mounted;
            },
        ],
        ['the person may only look', () => open({ ...viewer })],
    ])('an open evening without a number follows the day of its shop: %s', async (_name, show) => {
        const mounted = await show();
        await moveOn(mounted);
        await look();
        expect(mounted.text()).toContain('January 19, 2027');
        expect(mounted.text()).not.toContain('January 18, 2027');
        expect(mounted.text()).not.toContain(GO_ON);
        if (mounted.text().includes('You can look here.')) return;
        mounted.change('drawer_now', '90');
        await look(READY);
        expect(server.sent.at(-1)?.blanks).toMatchObject({ day: '2027-01-19', drawer_now: '90' });
    });

    it('an evening stays on its day while a number is typed again', async () => {
        const mounted = await openWithCount();
        await moveOn(mounted);
        mounted.change('drawer_now', '');
        expect(mounted.text()).toContain('January 18, 2027');
        expect(mounted.text()).toContain(GO_ON);
        mounted.change('drawer_now', '3,280');
        await look(READY);
        expect(server.sent.at(-1)?.blanks.day).toBe('2027-01-18');
    });

    it.each<[string, () => ReturnType<typeof open>]>([
        ['typed', openWithCount],
        [
            'taken back',
            async () => {
                const mounted = await openWithCount();
                await save(mounted, DONE, DAY, LOOK);
                server.page = PAGE;
                await tap(mounted, 'Undo', UNDONE, OPEN_DAY);
                return mounted;
            },
        ],
    ])('"Go on" asks before it leaves numbers that are not saved: %s', async (_name, show) => {
        const mounted = await show();
        await moveOn(mounted);
        await tap(mounted, GO_ON);
        expect(mounted.text()).toContain(ASKED);

        mounted.click('Keep');
        expect(mounted.text()).toContain('January 18, 2027');
        expect(server.focused.at(-1)).toBe(GO_ON);
        expect(mounted.text()).not.toContain(ASKED);

        await tap(mounted, GO_ON);
        await tap(mounted, 'Leave them');
        expect(valueOf(mounted, 'drawer_now')).toBe('');
        expect(mounted.text()).not.toContain('January 18, 2027');
        expect(keptInTab()).toEqual([]);
        await look();
    });

    it('a kept evening comes back on its own day', async () => {
        await openWithCount();
        const again = await open({ evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' } }, READY);
        expect(again.text()).toContain('January 18, 2027');
        expect(valueOf(again, 'drawer_now')).toBe('3,270');
        expect(again.text()).toContain(GO_ON);
    });

    it('a kept evening without a number comes back on the day of the shop', async () => {
        const first = await openWithCount();
        first.change('drawer_now', '');
        const again = await open({ evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' } });
        expect(again.text()).not.toContain('January 18, 2027');
        again.change('drawer_now', '90');
        await look(READY);
        expect(server.sent.at(-1)?.blanks.day).toBe('2027-01-19');
    });

    it.each<[string, Evening]>([
        ['the same day', OPEN],
        ['a later day', { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' }],
    ])('a refused "We were closed" for only this day is not there after a reload on %s', async (_name, evening) => {
        const first = await open();
        await tap(first, 'We were closed');
        await save(first, refused('Ice is saved for this day, so it is not a rest day.'));
        expect(first.text()).toContain('Ice is saved');
        expect(keptInTab()).toEqual([]);

        const sent = server.sent.length;
        const again = await open({ evening });
        await look();
        expect(server.sent).toHaveLength(sent);
        expect(valueOf(again, 'drawer_now')).toBe('');
        expect(again.text()).not.toContain('How often?');
        expect(again.text()).toContain(evening.day === OPEN.day ? 'January 18, 2027' : 'January 19, 2027');
        expect(again.text()).not.toContain(GO_ON);
    });

    it.each<[string, Evening, string, string]>([
        ['an open day', OPEN, 'It is a rest day already.', 'Closed'],
        ['a rest day', { ...OPEN, state: 'rest' }, 'Closed', 'Save'],
    ])('a locked "We were closed" comes back, and is refused on %s', async (_name, evening, has, hasNot) => {
        const first = await open();
        await tap(first, 'We were closed');
        await look(READY);
        await save(first, 'lost');
        server.page = { ...PAGE, evening };
        const again = await open({ evening }, 'lost');
        expect(again.text()).toContain('Save again');
        await save(again, refused('It is a rest day already.'));
        expect(again.text()).toContain(has);
        expect(again.text()).not.toContain(hasNot);
    });

    it('"We were closed" for every week comes back on its own day, and stays while the choice changes', async () => {
        const first = await open();
        await tap(first, 'We were closed');
        first.change('how_often-every_week', '');
        await look(READY);
        const again = await open({ evening: { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' } }, READY);
        expect(again.text()).toContain('January 18, 2027');
        expect(again.text()).toContain(GO_ON);
        again.change('how_often-once', '');
        expect(again.text()).toContain('How often?');
        expect(again.text()).toContain('January 18, 2027');
        await look(READY);
        expect(server.sent.at(-1)?.blanks).toMatchObject({ day: '2027-01-18', how_often: 'once' });
        expect(keptInTab()).toEqual([]);
    });

    it('the address of a day that the door does not take shows no evening for an empty kept card', async () => {
        page.url = '/w/carinderia/today?shop=shop-1&day=2027-01-18';
        const why = 'Write what was in the drawer in the morning.';
        await save(await open(), { answer: 'needs_blank', blanks: [{ name: 'drawer_start', why }] });
        expect(keptInTab()).toHaveLength(1);
        server.page = { ...PAGE, today: '2027-01-19' };
        server.refused = ['2027-01-18'];
        const again = await open({ today: '2027-01-19', evening: null });
        expect(again.text()).not.toContain('In the drawer now');
    });

    it('"Go on" without an answer leaves nothing, and says so', async () => {
        const mounted = await openWithCount();
        await moveOn(mounted);
        server.page = null;
        await tap(mounted, GO_ON);
        await tap(mounted, 'Leave them');
        expect(mounted.text()).toContain('No answer yet. Try again.');
        expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
        expect(mounted.text()).toContain(GO_ON);
    });

    it('from the address of another day, "Go on" leads to the address of the shop', async () => {
        page.url = '/w/carinderia/today?shop=shop-1&day=2027-01-16';
        const mounted = await open({ evening: { ...OPEN, day: '2027-01-16' } });
        await tap(mounted, 'Go on to January 18, 2027');
        expect(page.visit).toHaveBeenCalledWith('/w/carinderia/today?shop=shop-1', expect.anything());
    });

    it.each<[string, () => ReturnType<typeof open>]>([
        ['saved', () => open({ evening: SAVED }, DAY, LOOK)],
        ['typed', openWithCount],
    ])(
        'every request names the shop and the day of the card, and a cost begins with the day of the shop: %s',
        async (_n, show) => {
            const mounted = await show();
            await moveOn(mounted);
            server.page = { ...server.page, today: '2027-01-19' };
            await vi.advanceTimersByTimeAsync(86_401_000);
            await settle(mounted);
            expect(new Set(server.asked)).toEqual(new Set(['/w/carinderia/today?shop=shop-1&day=2027-01-18']));
            mounted.click('Add a cost');
            expect(valueOf(mounted, 'day')).toBe('2027-01-19');
        },
    );

    it('a locked evening has no way to another day', async () => {
        const mounted = await openWithCount();
        await save(mounted, 'lost');
        await moveOn(mounted);
        expect(mounted.text()).not.toContain(GO_ON);
    });
});

it.each<[string, (mounted: Awaited<ReturnType<typeof open>>) => Promise<void>]>([
    ['a press on Save', (mounted) => save(mounted, { answer: 'needs_blank', blanks: [] })],
    [
        'a number that is typed and cleared',
        async (mounted) => {
            mounted.change('drawer_now', '3');
            mounted.change('drawer_now', '');
            await look();
        },
    ],
    ['a line without anything in it', async (mounted) => tap(mounted, 'Not paid yet').then(() => look())],
])('an empty evening offers "We were closed" after %s, also after a reload', async (_name, touch) => {
    const mounted = await open();
    await touch(mounted);
    expect(mounted.text()).toContain('We were closed');
    const again = await open();
    expect(again.text()).toContain('We were closed');
    again.change('drawer_now', '3');
    expect(again.text()).not.toContain('We were closed');

    again.change('drawer_now', '');
    const saved = await open({ evening: SAVED }, DAY, {
        answer: 'ready',
        lines: [],
        seen_hash: 'undo-1',
    });
    expect(saved.text()).toContain('Saved at 8:41 pm.');
});

describe('a card is emptied only when what replaces it is there', () => {
    const GO_ON = 'Go on to January 19, 2027';
    const ON_THE_19TH = { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' };
    const NO_ANSWER = 'No answer yet. Try again.';
    const byRequest = {
        show: async () => {
            const mounted = await openWithCount();
            await comes(mounted, ON_THE_19TH);
            return mounted;
        },
        button: GO_ON,
        again: () => open({}, READY),
    };
    const byVisit = {
        show: async () => {
            page.url = '/w/carinderia/today?shop=shop-1&day=2027-01-18';
            return byRequest.show();
        },
        button: GO_ON,
        again: () => open({}, READY),
    };
    const loadAgain = {
        show: async () => {
            const mounted = await openWithCount();
            await comes(mounted, SAVED, refused(SAVED_ALREADY, { receipt: RECEIPT }));
            return mounted;
        },
        button: 'Load again',
        again: () => open({ evening: SAVED }, refused(SAVED_ALREADY, { receipt: RECEIPT })),
    };
    const OF_SHOP = { component: 'Today/Show', props: { evening: ON_THE_19TH } } as never;
    const noPage = () => (server.page = null);
    const answers = (how: (options: VisitOptions) => unknown) => () =>
        page.visit.mockImplementation((_url, options) => void how(options));

    it.each<[string, typeof byRequest, () => unknown, string]>([
        ['"Go on" by a request', byRequest, noPage, NO_ANSWER],
        ['"Go on" by a visit, no network', byVisit, answers((to) => to.onNetworkError?.(new Error())), NO_ANSWER],
        [
            'a visit, the server fails',
            byVisit,
            answers((to) => to.onHttpException?.({ status: 500 } as never)),
            NO_ANSWER,
        ],
        [
            'a visit, signed out',
            byVisit,
            answers((to) => to.onHttpException?.({ status: 401 } as never)),
            'You are signed out. Your numbers are kept.',
        ],
        [
            'a visit that leads to the sign-in page',
            byVisit,
            answers((to) => to.onSuccess?.({ component: 'auth/Login', props: {} } as never)),
            NO_ANSWER,
        ],
        ['a visit that is stopped', byVisit, answers((to) => to.onFinish?.({} as never)), NO_ANSWER],
        ['"Load again"', loadAgain, noPage, NO_ANSWER],
    ])('it does not arrive, and the numbers stay, also after a reload: %s', async (_name, way, fails, words) => {
        const mounted = await way.show();
        fails();
        await tap(mounted, way.button);
        await tap(mounted, 'Leave them');
        expect(mounted.text()).toContain(words);
        expect(mounted.text()).toContain(way.button);
        expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
        expect(valueOf(await way.again(), 'drawer_now')).toBe('3,270');
    });

    it.each<[string, typeof byRequest, () => unknown, Reply[]]>([
        ['"Go on" by a request', byRequest, () => {}, []],
        ['"Go on" by a visit', byVisit, answers((to) => to.onSuccess?.(OF_SHOP)), []],
        ['"Load again"', loadAgain, () => {}, [DAY, { answer: 'ready', lines: [], seen_hash: 'undo-1' }]],
    ])('it arrives, and nothing of the card is kept: %s', async (_name, way, arrives, replies) => {
        const mounted = await way.show();
        arrives();
        await tap(mounted, way.button);
        expect(keptInTab()).toHaveLength(1);
        await tap(mounted, 'Leave them', ...replies);
        expect(keptInTab()).toEqual([]);
        expect(mounted.text()).not.toContain(NO_ANSWER);
    });

    it.each<[string, Evening]>([
        ['open again', OPEN],
        ['a rest day', { ...OPEN, state: 'rest' }],
    ])('"Load again" leads to the saved day, and the card stays when it is %s', async (_name, evening) => {
        const mounted = await loadAgain.show();
        server.page = { ...PAGE, evening };
        await tap(mounted, 'Load again');
        await tap(mounted, 'Leave them', READY);
        expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
        expect(keptInTab()).toHaveLength(1);
        expect(mounted.text()).not.toContain('is saved already');
        expect(mounted.text()).not.toContain(NO_ANSWER);
        expect(server.sent.at(-1)).toMatchObject({ action: 'day.close', save: false });
        expect(mounted.text()).toContain('Sold₱3,850');
    });

    it('"Go on" leads to the day of the shop, and the card stays when that is another one by now', async () => {
        const mounted = await byRequest.show();
        server.page = { ...PAGE, evening: { ...OPEN, day: '2027-01-20', shop_today: '2027-01-20' } };
        await tap(mounted, GO_ON);
        await tap(mounted, 'Leave them');
        expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
        await settle(mounted);
        await tap(mounted, 'Go on to January 20, 2027');
        await tap(mounted, 'Leave them');
        expect(mounted.text()).toContain('Wednesday, January 20, 2027');
        expect(keptInTab()).toEqual([]);
    });

    it('"Go on" asks about the numbers behind a rest day that was saved here', async () => {
        await openWithCount();
        const shop = 'books.act.1:1:carinderia:day.rest:shop-1';
        const locked = {
            key: 'rest-key-1',
            blanks: { shop: 'shop-1', day: '2027-01-18', how_often: 'once' },
            answers: {},
            filledFrom: '',
            isLocked: true,
            shown: { ...READY, lines: [] },
            at: 1,
        };
        server.phone.set(`${shop}:rest-key-1`, JSON.stringify(locked));
        const rested = { ...DONE, receipt: { ...RECEIPT, action: 'day.rest', blanks: locked.blanks } };
        const mounted = await open({}, READY, rested);
        await comes(mounted, { ...ON_THE_19TH });
        expect(mounted.text()).toContain('Closed');
        await tap(mounted, GO_ON);
        expect(mounted.text()).toContain('Your numbers for January 18, 2027 are not saved. Leave them?');
        await tap(mounted, 'Keep');
        expect(keptInTab()).toEqual(['books.act.1:1:carinderia:day.close:shop-1']);
    });

    it('a number that is typed while the page is on its way stays', async () => {
        const mounted = await byVisit.show();
        await tap(mounted, GO_ON);
        await tap(mounted, 'Leave them');
        expect(keptInTab()).toHaveLength(1);
        mounted.change('drawer_now', '3,280');
        page.visit.mock.calls[0][1].onSuccess?.(OF_SHOP);
        await look(READY);
        expect(keptInTab()).toHaveLength(1);
        expect(valueOf(mounted, 'drawer_now')).toBe('3,280');
    });

    it('another shop has a card of its own, so the numbers of the first one stay', async () => {
        const shops = [...PAGE.shops, { ...PAGE.shops[0], id: 'shop-2', name: 'Night Food' }];
        await openWithCount();
        const other = await open({ shops, evening: { ...OPEN, shop: 'shop-2' } });
        expect(valueOf(other, 'drawer_now')).toBe('');
        expect(valueOf(await open({ shops }, READY), 'drawer_now')).toBe('3,270');
    });
});

describe('the door does not take the day of the card any more', () => {
    const GO_ON = 'Go on to January 19, 2027';
    const ON_THE_19TH = { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' };
    const WHY = 'This is before the first day of the shop, 2027-01-19.';
    const moves = () => {
        server.page = { ...PAGE, today: '2027-01-19', evening: ON_THE_19TH };
        server.refused = ['2027-01-18'];
    };
    const ofTheDay = () => (page.url = '/w/carinderia/today?shop=shop-1&day=2027-01-18');

    it.each<[string, () => Promise<Mounted>]>([
        [
            'the page asks again',
            async () => {
                const mounted = await openWithCount();
                moves();
                server.replies.push(refused(WHY));
                await vi.advanceTimersByTimeAsync(60_000);
                return mounted;
            },
        ],
        [
            'the page loads again',
            async () => {
                await openWithCount();
                moves();
                return open({ today: '2027-01-19', evening: ON_THE_19TH }, refused(WHY), refused(WHY));
            },
        ],
        [
            'the page loads again on the address of the day',
            async () => {
                ofTheDay();
                await openWithCount();
                moves();
                return open({ today: '2027-01-19', evening: null }, refused(WHY), refused(WHY));
            },
        ],
    ])('the numbers stay with the sentence of the door, and nothing is asked again: %s', async (_name, show) => {
        const mounted = await show();
        await settle(mounted);
        expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
        expect(mounted.text()).toContain('Monday, January 18, 2027');
        expect(mounted.text()).toContain(WHY);
        expect(mounted.text()).toContain('Add a cost');
        expect(keptInTab()).toHaveLength(1);
        server.replies.length = 0;
        const [asked, sent] = [server.asked.length, server.sent.length];
        await vi.advanceTimersByTimeAsync(50_000);
        await settle(mounted);
        expect([server.asked.length, server.sent.length]).toEqual([asked, sent]);
        expect(server.asked.at(-1)).toBe('/w/carinderia/today?shop=shop-1&day=2027-01-18');

        await tap(mounted, GO_ON);
        await tap(mounted, 'Leave them');
        if (page.url.includes('day=')) {
            expect(page.visit.mock.calls[0][0]).toBe('/w/carinderia/today?shop=shop-1');
            return;
        }
        expect(mounted.text()).toContain('Tuesday, January 19, 2027');
        expect(keptInTab()).toEqual([]);
    });

    it.each([false, true])('a locked card keeps its two ways, on the address of the day: %s', async (isOfTheDay) => {
        if (isOfTheDay) ofTheDay();
        await save(await openWithCount(), 'lost');
        moves();
        const mounted = await open({ today: '2027-01-19', evening: isOfTheDay ? null : ON_THE_19TH }, 'lost');
        expect(mounted.text()).toContain('Save again');
        await save(mounted, 'lost');
        expect(mounted.text()).toContain('Leave this one');
        await save(mounted, refused(WHY));
        expect(mounted.text()).toContain(WHY);
        expect(mounted.text()).toContain(GO_ON);
        expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
    });

    it('an evening without a number follows the day of its shop', async () => {
        const mounted = await open();
        moves();
        await vi.advanceTimersByTimeAsync(60_000);
        await settle(mounted);
        expect(mounted.text()).toContain('Tuesday, January 19, 2027');
        expect(server.asked.slice(-2).map((url) => url.slice(-10))).toEqual(['2027-01-18', '2027-01-19']);
    });

    it('the address of such a day shows no evening when nothing is kept for it', async () => {
        ofTheDay();
        moves();
        const mounted = await open({ today: '2027-01-19', evening: null });
        expect(mounted.text()).not.toContain('In the drawer now');
        expect(server.sent).toEqual([]);
    });
});

describe('an evening with nothing on it has no sum', () => {
    const ZERO = { ...READY, sold: '0', lines: [] };
    const ON_THE_19TH = { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' };
    const shops = [SOFTWARE];
    const typed = async () => {
        const mounted = await open({ shops });
        mounted.change('wallet-gcash', '780');
        await look(READY);
        return mounted;
    };
    const arrives = async (mounted: Mounted, evening: Evening, ...replies: Reply[]) => {
        server.page = { ...PAGE, shops, evening };
        server.replies.push(...replies);
        await vi.advanceTimersByTimeAsync(86_401_000);
        await settle(mounted);
    };

    it.each<[string, () => Promise<Mounted>]>([
        ['it opens', () => open({ shops })],
        [
            'the number is cleared',
            async () => {
                const mounted = await typed();
                mounted.change('wallet-gcash', '');
                return mounted;
            },
        ],
        [
            'it comes back from the tab',
            async () => {
                (await typed()).change('wallet-gcash', '');
                return open({ shops });
            },
        ],
        [
            '"Go on"',
            async () => {
                const mounted = await typed();
                await arrives(mounted, ON_THE_19TH);
                await tap(mounted, 'Go on to January 19, 2027');
                await tap(mounted, 'Leave them');
                return mounted;
            },
        ],
        [
            '"Load again", and then the day is open again',
            async () => {
                const mounted = await typed();
                await arrives(mounted, SAVED, refused(SAVED_ALREADY, { receipt: RECEIPT }));
                await tap(mounted, 'Load again');
                await tap(mounted, 'Leave them', DAY, { ...READY, lines: [] });
                await arrives(mounted, OPEN);
                return mounted;
            },
        ],
    ])('no look is sent for it, and the first press on Save only looks: %s', async (_name, show) => {
        const mounted = await show();
        const sent = server.sent.length;
        await look();
        await settle(mounted);
        expect(server.sent).toHaveLength(sent);
        expect(mounted.text()).not.toContain('Sold');
        await save(mounted, ZERO);
        expect(server.sent.at(-1)).toMatchObject({ action: 'day.close', save: false });
        expect(mounted.text()).toContain('Sold₱0');
        expect(mounted.text()).toContain('Is this right? Press again.');
        await save(mounted, DONE, DAY, { ...READY, lines: [] });
        expect(server.sent.filter(({ save }) => save)).toHaveLength(1);
    });

    it('the sum of such a press goes when the day changed since', async () => {
        const mounted = await open({ shops });
        await save(mounted, ZERO);
        await arrives(mounted, { ...OPEN, state: 'rest' });
        await tap(mounted, 'We were open');
        await arrives(mounted, OPEN);
        expect(mounted.text()).not.toContain('Sold');
    });
});

describe('a card that the person types on while another one gets its answer', () => {
    const REST = { ...RECEIPT, action: 'day.rest', blanks: { ...RECEIPT.blanks, how_often: 'once' } };
    const rested = async () => {
        const mounted = await open();
        await tap(mounted, 'We were closed');
        await look({ ...READY, lines: [] });
        server.page = { ...PAGE, evening: { ...OPEN, state: 'rest' } };
        server.pageAfter = 8_000;
        await save(mounted, { answer: 'done', receipt: REST });
        return mounted;
    };
    const typesACost = (mounted: Mounted) => {
        mounted.click('Add a cost');
        mounted.enter('amount');
        mounted.change('amount', '90');
    };

    it('the answer of the page after "We were closed" leaves the focus and the digits', async () => {
        const mounted = await rested();
        expect(server.focused).toEqual(['Monday, January 18, 2027']);
        typesACost(mounted);
        await look({ ...READY, lines: [] });
        const field = server.active();
        await vi.advanceTimersByTimeAsync(8_000);
        await settle(mounted);
        expect(server.focused).toHaveLength(1);
        expect(server.active()).toBe(field);
        expect(valueOf(mounted, 'amount')).toBe('90');
    });

    it.each<[string, object]>([
        ['saved', DONE],
        ['a question', GAP],
        ['a blank', { answer: 'needs_blank', blanks: [{ name: 'i_took', why: 'Fill this in.' }] }],
    ])('the answer to a Save leaves the focus too: %s', async (_name, answer) => {
        const mounted = await openWithCount();
        let come: (answer: object) => void = () => {};
        await save(mounted, new Promise<object>((resolve) => (come = resolve)));
        typesACost(mounted);
        const field = server.active();
        server.replies.push(...(answer === DONE ? [DAY, { ...READY, lines: [] }] : []));
        come(answer);
        await settle(mounted);
        expect(server.focused).toEqual([]);
        expect(server.active()).toBe(field);
        expect(valueOf(mounted, 'amount')).toBe('90');
    });

    it('a cost on a rest day opens the day, and its Undo asks the page again', async () => {
        const COST = { ...RECEIPT, action: 'cost.save', blanks: { amount: '90', what: 'Ice', day: '2027-01-18' } };
        const LOOK = { ...READY, lines: [] };
        const mounted = await open({ evening: { ...OPEN, state: 'rest' } });
        expect(mounted.text()).toContain('Closed');
        typesACost(mounted);
        await look(LOOK);
        server.page = PAGE;
        const form = mounted.find((props) => props['aria-label'] === 'Add a cost' && 'onSubmit' in props);
        server.replies.push({ answer: 'done', receipt: COST }, LOOK);
        (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
        await settle(mounted);
        expect(mounted.text()).toContain('In the drawer now');
        expect(mounted.text()).not.toContain('Closed');
        server.page = { ...PAGE, evening: { ...OPEN, state: 'rest' } };
        const asked = server.asked.length;
        await tap(mounted, 'Undo', { answer: 'done', receipt: { ...COST, action: 'undo' } });
        expect(server.asked.slice(asked)).toEqual(['/w/carinderia/today?shop=shop-1&day=2027-01-18']);
        expect(mounted.text()).toContain('Closed');
        expect(mounted.text()).toContain('Taken back');
    });
});

describe('the sentence of the door stands at the box that it is about', () => {
    const places = [...CARINDERIA.places, { id: 'maya', name: 'Maya', takes_money: true, is_wallet: true }];
    const shop = { ...CARINDERIA, places };
    const WHY = 'Write an amount, such as 1,500 or 90.50.';
    const wallet = (place: string, amount: string) => ({ place, amount });
    it.each<[string, string, Line[], Array<[number, string]>, string[]]>([
        ['one wallet', 'wallet_in', [wallet('gcash', 'x')], [[1, 'amount']], ['wallet-gcash']],
        [
            'two wallets, the second',
            'wallet_in',
            [wallet('gcash', '780'), wallet('maya', 'x')],
            [[2, 'amount']],
            ['wallet-maya'],
        ],
        [
            'another place beside a wallet',
            'wallet_in',
            [wallet('gcash', '780'), wallet('box', 'x')],
            [[2, 'amount']],
            ['wallet_in.1.amount'],
        ],
        [
            'a wallet and another place',
            'wallet_in',
            [wallet('box', 'x'), wallet('gcash', 'x')],
            [
                [1, 'amount'],
                [2, 'amount'],
            ],
            ['wallet-gcash', 'wallet_in.0.amount'],
        ],
        ['another place, not chosen', 'wallet_in', [wallet('', '90')], [[1, 'place']], ['wallet_in.0.place']],
        [
            'paid out, after an empty line',
            'paid_out',
            [NEW_LINE.paid_out, { ...NEW_LINE.paid_out, what: 'Ice', amount: 'x' }],
            [[2, 'amount']],
            ['paid_out.1.amount'],
        ],
        [
            'paid out, a field that was not there',
            'paid_out',
            [{ ...NEW_LINE.paid_out, what: 'Ice', amount: '90' }],
            [[1, 'from']],
            ['paid_out.0.from'],
        ],
        ['not paid yet', 'not_paid', [{ person: '', amount: '9' }], [[1, 'person']], ['not_paid.0.person']],
        [
            'an old debt',
            'old_debts_paid',
            [{ person: 'Tess', amount: 'x', place: '' }],
            [[1, 'amount']],
            ['old_debts_paid.0.amount'],
        ],
        [
            'money in, no sale',
            'money_in_no_sale',
            [{ why: '', amount: '9', person: '', place: '' }],
            [[1, 'why']],
            ['money_in_no_sale.0.why'],
        ],
    ])('%s', async (_name, list, lines, needs, boxes) => {
        const { blanks } = emptyEvening(OPEN, shop);
        const kept = { key: 'card-1', answers: {}, filledFrom: '', isLocked: false, shown: null, at: 1 };
        server.tab.set(
            'books.act.1:1:carinderia:day.close:shop-1',
            JSON.stringify({ ...kept, blanks: { ...blanks, [list]: lines } }),
        );
        const why = needs.map(([line, blank]) => `Line ${line}, ${blank}: ${WHY}`).join(' ');
        const answer = {
            answer: 'needs_blank',
            blanks: [{ name: list, why, lines: needs.map(([line, blank]) => ({ line, blank, why: WHY })) }],
        };
        const mounted = await open({ shops: [shop] }, answer);
        await save(mounted, answer);
        expect(mounted.text()).not.toContain('Line ');
        expect(mounted.text().split(WHY)).toHaveLength(boxes.length + 1);
        for (const id of boxes) {
            const box = mounted.find((props) => props.id === id);
            expect(box).toMatchObject({ 'aria-invalid': true, 'aria-describedby': `${id}-why` });
            expect(mounted.find((props) => props.id === `${id}-why`).role).toBe('alert');
        }
        const wrong = server.focused.at(-1);
        expect(wrong).toBe(boxes[0]);
        expect(() =>
            mounted.find((props) => props['aria-invalid'] === true && !boxes.includes(String(props.id))),
        ).toThrow();
    });

    it('a sentence about the whole list stays whole, with the list', async () => {
        const mounted = await openWithCount();
        const why = "Line 1 has no blank 'from'. Line 2, amount: Fill this in.";
        await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'paid_out', why }] });
        expect(mounted.text()).toContain(why);
        expect(server.focused.at(-1)).toBe('paid_out.0.what');
    });
});

it('of two shops the address names one', async () => {
    const shops = [...PAGE.shops, { ...PAGE.shops[0], id: 'shop-2', name: 'Night Food' }];
    const mounted = await open({ shops, evening: null });
    expect(() => valueOf(mounted, 'drawer_now')).toThrow();
    expect(mounted.find((props) => String(props.href).endsWith('/today?shop=shop-2'))['aria-current']).toBeUndefined();
});

describe('we were closed', () => {
    const REST = { ...RECEIPT, action: 'day.rest', blanks: { ...RECEIPT.blanks, how_often: 'once' } };
    const SHOWN = { answer: 'ready', lines: [], seen_hash: 'hash-1' };

    it('is one look and one Save, and the boxes are one tap away', async () => {
        const mounted = await open();
        await tap(mounted, 'We were closed');
        expect(mounted.text()).toContain('Every Monday');
        await look(SHOWN);
        await save(mounted, { answer: 'done', receipt: REST });
        expect(server.sent.map(({ action, save: isSave, blanks }) => [action, isSave, blanks.how_often])).toEqual([
            ['day.rest', false, 'once'],
            ['day.rest', true, 'once'],
        ]);
        expect(mounted.text()).toContain('Closed');
        mounted.click('We were open');
        expect(valueOf(mounted, 'drawer_now')).toBe('');
        await look();
        expect(mounted.text()).not.toContain('Sold');
    });

    it.each([false, true])(
        'on a rest day it takes "We were open" back, after a press on Save: %s',
        async (isPressed) => {
            const shops = [SOFTWARE];
            const mounted = await open({ shops, evening: { ...OPEN, state: 'rest' } });
            server.page = { ...PAGE, shops, evening: { ...OPEN, state: 'rest' } };
            await tap(mounted, 'We were open');
            if (isPressed) await save(mounted, { ...READY, sold: '0', lines: [] });
            expect(mounted.text().includes('Sold₱0')).toBe(isPressed);
            const sent = server.sent.length;
            await tap(mounted, 'We were closed');
            await look();
            expect(mounted.text()).toContain('Closed');
            expect(mounted.text()).not.toContain('How often?');
            expect(mounted.text()).not.toContain('Save');
            expect(server.focused.at(-1)).toBe('Monday, January 18, 2027');
            expect(server.sent).toHaveLength(sent);

            // The sum of that press does not come back with the boxes.
            await tap(mounted, 'We were open');
            expect(mounted.text()).toContain('GCash');
            expect(mounted.text()).not.toContain('Sold');
        },
    );

    it('every week is only for who may change the shop', async () => {
        const mounted = await open({ canSetUpShops: false });
        await tap(mounted, 'We were closed');
        expect(mounted.text()).not.toContain('Every Monday');
        await look(SHOWN);
        expect(server.sent[0].blanks.how_often).toBe('once');
    });

    it.each([true, false])('a day that is saved already is shown, after a press: %s', async (isPressed) => {
        const mounted = await open();
        await tap(mounted, 'We were closed');
        const why = '2027-01-18 is saved, so it is not a rest day.';
        if (isPressed) await save(mounted, refused(why, { receipt: RECEIPT }), DAY);
        else await look(refused(why, { receipt: RECEIPT }), DAY);
        await settle(mounted);
        // The sentence answers a press. After a look the saved day says it all.
        expect(mounted.text().includes(why)).toBe(isPressed);
        expect(mounted.text()).toContain('₱3,850');
    });

    it('a rest day opens with its boxes closed', async () => {
        const mounted = await open({ evening: { ...OPEN, state: 'rest' } });
        expect(mounted.text()).toContain('Closed');
        expect(() => valueOf(mounted, 'drawer_now')).toThrow();
        mounted.click('We were open');
        expect(valueOf(mounted, 'drawer_now')).toBe('');
    });
});

it('under an evening a cost is one button, and a kept cost opens by itself', async () => {
    const mounted = await open();
    expect(() => valueOf(mounted, 'amount')).toThrow();
    await tap(mounted, 'Add a cost');
    mounted.change('amount', '90');
    await look({ answer: 'needs_blank', blanks: [] });
    const again = await open({}, { answer: 'needs_blank', blanks: [] });
    expect(valueOf(again, 'amount')).toBe('90');
});

describe('"Add a cost" is open while its card is in work', () => {
    const COST_RECEIPT = { ...RECEIPT, action: 'cost.save', blanks: { amount: '90', what: 'Ice', day: '2027-01-18' } };
    const COST_READY = { ...READY, lines: [] };
    const typed = async () => {
        const mounted = await open();
        await tap(mounted, 'Add a cost');
        mounted.change('amount', '90');
        await look(COST_READY);
        return mounted;
    };
    const reloaded = async () => {
        await typed();
        return open({}, COST_READY);
    };
    const isOpenAndEmpty = (mounted: Mounted) => {
        expect(valueOf(mounted, 'amount')).toBe('');
        expect(() => mounted.click('Add a cost')).toThrow();
    };
    const submitCost = async (mounted: Mounted, ...replies: Reply[]) => {
        server.replies.push(...replies);
        const form = mounted.find((props) => props['aria-label'] === 'Add a cost' && 'onSubmit' in props);
        (form.onSubmit as (event: object) => void)({ preventDefault: () => {} });
        await settle(mounted);
    };

    it.each([
        ['typed here', typed],
        ['back from a reload', reloaded],
    ])('after "Add a cost" on a saved cost, and after "Leave it", an empty card is there: %s', async (_name, show) => {
        const mounted = await show();
        await submitCost(mounted, { answer: 'done', receipt: COST_RECEIPT }, COST_READY);
        expect(mounted.text()).toContain('Saved');
        server.page = PAGE;
        await tap(mounted, 'Add a cost');
        isOpenAndEmpty(mounted);
        mounted.change('amount', '95');
        await look(COST_READY);
        await submitCost(mounted, 'lost');
        const locked = show === reloaded ? await open({}, 'lost') : mounted;
        await submitCost(locked, 'lost');
        await tap(locked, 'Leave this one');
        await tap(locked, 'Leave it');
        isOpenAndEmpty(locked);
    });
});
