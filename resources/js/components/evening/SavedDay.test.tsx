import { afterEach, beforeEach, expect, it, vi } from 'vitest';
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

it('the Undo of a fix shows the day before it, with its own Undo', async () => {
    const fixed = { ...DAY, numbers: { ...DAY.numbers, sold: '3750' }, receipt_id: 'fix-1' };
    const mounted = await open({ evening: SAVED }, fixed, LOOK_AT_UNDO);
    expect(mounted.text()).toContain('₱3,750');
    await tap(mounted, 'Undo', UNDONE, DAY, LOOK_AT_UNDO);
    await settle(mounted);
    expect(mounted.text()).toContain('₱3,850');
    expect(mounted.text()).not.toContain('Taken back');
    expect(server.sent.filter(({ action }) => action === 'undo').map(({ blanks }) => blanks.receipt)).toEqual([
        'fix-1',
        'fix-1',
        'receipt-1',
    ]);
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
    server.page = { ...PAGE, evening: { ...OPEN, day: '2027-01-19' } };
    await vi.advanceTimersByTimeAsync(60_000);
    expect(mounted.text()).toContain('₱3,850');
    await tap(mounted, 'Go on to January 19, 2027');
    expect(mounted.find((props) => props.id === 'drawer_now').value).toBe('');
    await look({ answer: 'needs_blank', blanks: [] });
    expect(server.sent.at(-1)?.blanks.day).toBe('2027-01-19');
});
