import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import {
    CARINDERIA,
    CARD_OF_WORDS,
    OPEN,
    DONE,
    look,
    open,
    PAGE,
    READY,
    save,
    say,
    SENTENCE,
    server,
    settle,
    SOFTWARE,
    startServer,
    stopServer,
    tap,
    tagsOf,
    type Mounted,
    type Reply,
} from './testEvening';
import type { Recognition } from '@/components/assistant/speech';
import { emptyEvening } from './Boxes';
import type { Line } from '@/types/act';

const page = vi.hoisted(() => ({ userId: '1', locale: 'en' }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { visit: () => {} },
    usePage: () => ({
        url: '/w/carinderia/today',
        props: {
            locale: page.locale,
            auth: { user: { id: page.userId } },
            workspace: { slug: 'carinderia', functional_currency: 'PHP', timezone: 'Asia/Manila' },
        },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

beforeEach(() => {
    Object.assign(page, { userId: '1', locale: 'en' });
    startServer();
});
afterEach(stopServer);

const openToSay = (props = {}) => open({ canSay: true, ...props });
const has = (mounted: Mounted, id: string) => tagsOf(mounted).some((props) => props.id === id);
const valueOf = (mounted: Mounted, id: string) => mounted.find((props) => props.id === id).value;
const saves = () => server.sent.filter(({ save: isSave }) => isSave);
const saveButton = (mounted: Mounted) => mounted.find(({ type }) => type === 'submit');
const OPEN_90 = {
    ...CARD_OF_WORDS,
    blanks: {
        drawer_now: '3,270',
        paid_out: CARD_OF_WORDS.blanks.paid_out.slice(0, 2),
        wallet_in: CARD_OF_WORDS.blanks.wallet_in,
    },
    open: [{ number: '90', why: 'what', amounts: ['90'], times: null }],
};
const COST = {
    ...CARD_OF_WORDS,
    action: 'cost.save',
    blanks: { what: 'Ice', amount: '90', paid_from: 'drawer', who_got_it: null },
};

it('the_sentence_waits_and_then_the_card_comes', async () => {
    const mounted = await openToSay();
    expect(has(mounted, 'drawer_now')).toBe(false);
    let come: (card: object) => void = () => {};
    await say(mounted, SENTENCE, new Promise<object>((resolve) => (come = resolve)));
    expect(mounted.text()).toContain('One moment…');
    expect(valueOf(mounted, 'say')).toBe(SENTENCE);

    come(CARD_OF_WORDS);
    await settle(mounted);
    expect(mounted.text()).toContain(SENTENCE);
    expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
    expect(valueOf(mounted, 'paid_out.2.what')).toBe('ice');
    expect(valueOf(mounted, 'not_paid.0.person')).toBe('Dodong');
    expect(valueOf(mounted, 'wallet-gcash')).toBe('780');
    expect(server.said).toMatchObject([{ text: SENTENCE, day: '2027-01-18', shop: 'shop-1' }]);

    await look(READY);
    await settle(mounted);
    expect(mounted.text()).toContain('₱3,850');
    expect(saves()).toEqual([]);

    server.page = PAGE;
    await save(mounted, DONE);
    expect(saves()).toHaveLength(1);
    expect(saves()[0].blanks).toMatchObject({ shop: 'shop-1', day: '2027-01-18', i_took: '300' });
    expect(JSON.stringify(server.sent)).not.toContain('Closed. Drawer');
});

it('it_never_saves_by_itself', async () => {
    const mounted = await openToSay();
    await say(mounted, SENTENCE, CARD_OF_WORDS);
    await look(READY);
    server.page = PAGE;
    await vi.advanceTimersByTimeAsync(3_600_000);
    await settle(mounted);
    expect(saves()).toEqual([]);
    expect(server.said).toHaveLength(1);
});

it('an_open_number_closes_save', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Drawer 3,270. Market 1,500, helper 500, 90. GCash 780.', OPEN_90);
    await look();
    expect(mounted.text()).toContain('I heard “90”. Where does it go?');
    expect(saveButton(mounted)['aria-disabled']).toBe(true);
    await save(mounted);
    // A number in a box does not open it, and a reload neither.
    mounted.change('i_took', '300');
    await look();
    const again = await openToSay();
    await look();
    await save(again);
    expect(server.sent).toEqual([]);

    await tap(again, 'Paid out');
    expect(again.text()).not.toContain('Where does it go?');
    again.change('paid_out.2.what', 'ice');
    await look({ ...READY, sold: '3440' });
    await settle(again);
    expect(again.text()).toContain('₱3,440');
    expect(valueOf(again, 'paid_out.2.amount')).toBe('90');
    expect(valueOf(again, 'i_took')).toBe('300');
    expect(saveButton(again)['aria-disabled']).toBe(false);
});

it.each<[string, Reply]>([
    ['nobody reads them', { is_read: false }],
    ['the person does not wait', new Promise<object>(() => {})],
])('words_off_or_ai_away_still_opens_the_card: %s', async (_name, card) => {
    const mounted = await openToSay();
    await say(mounted, SENTENCE, card);
    if (card instanceof Promise) await tap(mounted, 'Fill the boxes yourself.');
    expect(mounted.text()).toContain(SENTENCE);
    expect(valueOf(mounted, 'drawer_now')).toBe('');
    expect(mounted.text()).toContain('Fill the boxes yourself.');
    mounted.change('drawer_now', '3,270');
    await look(READY);
    await settle(mounted);
    expect(mounted.text()).toContain('₱3,850');
});

it('without a model that passed there are only the boxes', async () => {
    const mounted = await open();
    expect(has(mounted, 'say')).toBe(false);
    expect(valueOf(mounted, 'drawer_now')).toBe('');
    expect(mounted.text()).not.toContain('Say it');
});

it('the boxes and the box for the words take each other’s place with a press', async () => {
    const mounted = await openToSay();
    await tap(mounted, 'Fill the boxes yourself.');
    expect(has(mounted, 'say')).toBe(false);
    expect(mounted.text()).not.toContain('What you said');
    await tap(mounted, 'Say it');
    expect(has(mounted, 'drawer_now')).toBe(false);
    await tap(mounted, 'Fill the boxes yourself.');
    mounted.change('drawer_now', '3,270');
    // Nothing that fills the card is offered over a typed number.
    expect(mounted.text()).not.toContain('Say it');
    await look(READY);
});

it('after_midnight_it_is_still_monday', async () => {
    vi.setSystemTime('2027-01-18T12:30:00Z');
    const mounted = await openToSay();
    await say(mounted, SENTENCE, 'lost');
    for (const line of ['Not saved yet.', 'No answer yet. Press again.', 'Your words stay on this phone.'])
        expect(mounted.text()).toContain(line);

    // The app was closed, and it is January 19 at 00:20 in the shop.
    vi.setSystemTime('2027-01-18T16:20:00Z');
    server.tab.clear();
    const tuesday = { ...OPEN, day: '2027-01-19', shop_today: '2027-01-19' };
    server.page = { ...PAGE, canSay: true, today: '2027-01-19', evening: tuesday };
    const later = await openToSay({ today: '2027-01-19', evening: tuesday });
    expect(later.text()).toContain('Monday, January 18, 2027');
    expect(valueOf(later, 'say')).toBe(SENTENCE);
    expect(server.said).toHaveLength(1);

    server.cards.push(CARD_OF_WORDS);
    await save(later);
    expect(server.said[1]).toEqual(server.said[0]);
    expect(server.said[1].day).toBe('2027-01-18');
    expect(server.phone.size).toBe(0);
    await look(READY);
    await save(later, DONE);
    expect(saves()[0].blanks.day).toBe('2027-01-18');
    expect(server.tab.size).toBe(0);
});

it('another_person_on_the_same_phone', async () => {
    const mounted = await openToSay();
    mounted.change('say', SENTENCE);
    expect(server.phone.size).toBe(1);
    server.tab.clear();
    page.userId = '2';
    const other = await openToSay();
    expect(other.text()).not.toContain('Not saved yet.');
    expect(valueOf(other, 'say')).toBe('');
    // The first person comes back to their words.
    page.userId = '1';
    expect(valueOf(await openToSay(), 'say')).toBe(SENTENCE);
});

it('a tab with a card of its own keeps it, and the words of another tab wait', async () => {
    const words = await openToSay();
    words.change('say', SENTENCE);
    server.tab.clear();
    server.tab.set(
        'books.act.1:1:carinderia:day.close:shop-1',
        JSON.stringify({ key: 'card-1', blanks: { ...emptyEvening(OPEN, CARINDERIA).blanks, drawer_now: '1' } }),
    );
    server.replies.push(READY);
    const boxes = await openToSay();
    expect(valueOf(boxes, 'drawer_now')).toBe('1');
    expect(server.phone.size).toBe(1);
});

it('words that are deleted are not kept', async () => {
    const mounted = await openToSay();
    mounted.change('say', SENTENCE);
    mounted.change('say', '');
    expect([server.phone.size, server.tab.size]).toEqual([0, 0]);
    expect(mounted.text()).not.toContain('Not saved yet.');
});

it('the same words go with the same turn, and other words with another one', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Drawer 3,270', 'lost');
    expect(mounted.text()).toContain('No answer yet.');
    server.cards.push('signed out');
    await save(mounted);
    expect(mounted.text()).toContain('You are signed out.');
    server.cards.push(Response.json({ message: 'Choose an open shop.' }, { status: 422 }));
    await save(mounted);
    expect(mounted.text()).toContain('Choose an open shop.');
    await say(mounted, 'Drawer 3,270 and GCash 780', { is_read: false });
    const turns = server.said.map(({ turn_id }) => turn_id);
    expect(new Set(turns.slice(0, 3)).size).toBe(1);
    expect(turns[3]).not.toBe(turns[0]);
    expect(turns[3]).toMatch(/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
});

it('"Say it again" asks first when a number would go, and is a new turn', async () => {
    const mounted = await openToSay();
    await say(mounted, SENTENCE, CARD_OF_WORDS);
    await tap(mounted, 'Say it again');
    expect(mounted.text()).toContain('Your numbers for January 18, 2027 are not saved. Leave them?');
    await tap(mounted, 'Keep');
    expect(valueOf(mounted, 'drawer_now')).toBe('3,270');
    await tap(mounted, 'Say it again');
    await tap(mounted, 'Leave them');
    expect(valueOf(mounted, 'say')).toBe(SENTENCE);
    server.cards.push({ is_read: false });
    await save(mounted);
    expect(server.said[1].turn_id).not.toBe(server.said[0].turn_id);
    await tap(mounted, 'Say it again');
    expect(valueOf(mounted, 'say')).toBe(SENTENCE);
});

it('the card says what was left out, taken back, and who is new', async () => {
    const mounted = await openToSay();
    const card = {
        ...CARD_OF_WORDS,
        blanks: { drawer_now: '3,270', not_paid: [{ person: 'Baby', amount: '100' }] },
        new_people: ['Baby'],
        not_money: ['8'],
        weak: ['isa'],
        taken_back: ['90'],
    };
    await say(mounted, 'Words', card);
    for (const line of ['New person: Baby', 'Left out: 8, isa', 'You took back: 90'])
        expect(mounted.text()).toContain(line);
    mounted.change('not_paid.0.person', 'Dodong');
    expect(mounted.text()).not.toContain('New person');
    await look(READY);
});

/** Each row: the tap, the card before it, and what the blanks have after it. */
const MARKET: Line = { what: 'Market', amount: '1,500', person: '', from: '' };
const WHERE: Array<[string, object, object]> = [
    ['In the drawer now', {}, { drawer_now: '90' }],
    ['Box at Home', {}, { wallet_in: [{ place: 'box', amount: '90' }] }],
    ['GCash', {}, { wallet_in: [{ place: 'gcash', amount: '90' }] }],
    ['Paid out', {}, { paid_out: [{ what: '', amount: '90', person: '', from: '' }] }],
    ['Paid out', { paid_out: [MARKET] }, { paid_out: [MARKET, { what: '', amount: '90', person: '', from: '' }] }],
    ['Not paid yet', {}, { not_paid: [{ person: '', amount: '90' }] }],
    ['Old debt paid', {}, { old_debts_paid: [{ person: '', amount: '90', place: '' }] }],
    ['I took', {}, { i_took: '90' }],
    ['Stays for tomorrow', {}, { stays_for_tomorrow: '90' }],
    ['Money in, no sale', {}, { money_in_no_sale: [{ why: '', amount: '90', person: '', place: '' }] }],
    ['Total by the register', {}, { said_total: '90' }],
    ['It is no money', { i_took: '300' }, { i_took: '300', drawer_now: '' }],
];
it.each(WHERE)('where a number goes: %s', async (label, before, after) => {
    const mounted = await openToSay();
    await say(mounted, 'Words', { ...OPEN_90, blanks: before });
    await tap(mounted, label);
    const kept = [...server.tab.values()].map((card) => JSON.parse(card) as { blanks: object })[0];
    expect(kept.blanks).toMatchObject(after);
    await look(READY);
});

it('a box that holds a number, or that the shop does not have, takes no number of the words', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Words', { ...OPEN_90, blanks: { ...CARD_OF_WORDS.blanks, stays_for_tomorrow: '1' } });
    const offers = (one: Mounted) =>
        tagsOf(one)
            .filter((props) => 'onClick' in props)
            .map(({ children }) => children);
    for (const taken of ['In the drawer now', 'GCash', 'I took', 'Stays for tomorrow'])
        expect(offers(mounted)).not.toContain(taken);
    expect(offers(mounted)).toContain('Box at Home');
    server.tab.clear();

    const software = await openToSay({ shops: [SOFTWARE] });
    await say(software, 'Words', { ...OPEN_90, blanks: {} });
    for (const missing of ['In the drawer now', 'Box at Home', 'I took', 'Stays for tomorrow'])
        expect(offers(software)).not.toContain(missing);
});

it('a number with two readings waits for the one that the person picks or types', async () => {
    const mounted = await openToSay();
    const open = [
        {
            number: '3 x 400',
            why: 'times',
            amounts: ['1,200', '400'],
            times: { count: 3, each: '400', total: '1,200' },
        },
        { number: '90', why: 'what', amounts: [], times: null },
    ];
    await say(mounted, 'Words', { ...CARD_OF_WORDS, blanks: {}, open });
    expect(mounted.text()).toContain('3 times 400 is 1,200?');
    await tap(mounted, 'Paid out');
    expect(mounted.text()).toContain('3 x 400');
    await tap(mounted, '1,200');
    await tap(mounted, 'Paid out');
    expect(valueOf(mounted, 'paid_out.0.amount')).toBe('1,200');
    expect(mounted.text()).toContain('Say first where “90” goes.');
    const field = tagsOf(mounted).find(({ id }) => String(id).endsWith('.90.0'))!.id as string;
    mounted.change(field, '90');
    await tap(mounted, 'I took');
    expect(valueOf(mounted, 'i_took')).toBe('90');
    await look(READY);
});

it('words about one cost fill the card of a cost, and the evening stays open', async () => {
    const mounted = await openToSay();
    await say(mounted, 'Bought ice 90 from the drawer', COST);
    expect(valueOf(mounted, 'amount')).toBe('90');
    expect(valueOf(mounted, 'what')).toBe('Ice');
    expect(valueOf(mounted, 'day')).toBe('2027-01-18');
    expect(valueOf(mounted, 'say')).toBe('');
    expect(mounted.text()).toContain('Bought ice 90 from the drawer');
    await look(READY);
    expect(server.sent[0]).toMatchObject({ action: 'cost.save', save: false });
});

it('a cost that somebody types is not written over', async () => {
    const mounted = await openToSay();
    await tap(mounted, 'Add a cost');
    mounted.change('amount', '40');
    await look(READY);
    await say(mounted, 'Bought ice 90 from the drawer', COST);
    expect(valueOf(mounted, 'amount')).toBe('40');
    expect(valueOf(mounted, 'say')).toBe('Bought ice 90 from the drawer');
    expect(mounted.text()).toContain('Save the cost below first. Then press again.');
});

/** A browser with speech. `hears` is what it understood so far, and `ends` a silence. */
function withSpeech() {
    const sessions: Recognition[] = [];
    class Speech {
        lang?: string;
        start = () => void sessions.push(this as unknown as Recognition);
        stop = () => (this as unknown as Recognition).onend();
        abort = () => (this as unknown as Recognition).onend();
    }
    vi.stubGlobal('window', {
        addEventListener: () => {},
        removeEventListener: () => {},
        location: { hash: '' },
        isSecureContext: true,
        webkitSpeechRecognition: Speech,
    });
    return {
        sessions,
        hears: (...words: string[]) =>
            sessions.at(-1)!.onresult({ results: words.map((transcript) => [{ transcript }]) }),
        ends: () => sessions.at(-1)!.onend(),
    };
}

it('spoken_text_is_never_sent_alone', async () => {
    const speech = withSpeech();
    const mounted = await openToSay();
    mounted.change('say', 'Closed.');
    await tap(mounted, 'Speak');
    expect(speech.sessions[0].lang).toBe('en-PH');
    speech.hears('Drawer 3,270', 'GCash 780');
    expect(valueOf(mounted, 'say')).toBe('Closed. Drawer 3,270 GCash 780');
    speech.ends();
    await vi.advanceTimersByTimeAsync(3_600_000);
    await settle(mounted);
    expect(server.said).toEqual([]);
    expect(speech.sessions).toHaveLength(1);
    expect(mounted.text()).toContain('Speak');

    // The press ends the microphone, and what it hears after that changes nothing.
    await tap(mounted, 'Speak');
    speech.hears('ice 90');
    server.cards.push({ is_read: false });
    await save(mounted);
    speech.hears('ice 90 and more');
    expect(server.said.map(({ text }) => text)).toEqual(['Closed. Drawer 3,270 GCash 780 ice 90']);
    expect(mounted.text()).not.toContain('and more');
});

it('what the person types ends the microphone, and stays', async () => {
    const speech = withSpeech();
    const mounted = await openToSay();
    await tap(mounted, 'Speak');
    speech.hears('Drawer 3,270');
    expect(mounted.text()).toContain('Listening…');
    mounted.change('say', 'Drawer 3,280');
    expect(mounted.text()).not.toContain('Listening…');
    speech.hears('Drawer 3,270 GCash 780');
    expect(valueOf(mounted, 'say')).toBe('Drawer 3,280');
});

it('the microphone listens in the language of the page, and says what is wrong', async () => {
    page.locale = 'fil';
    const speech = withSpeech();
    const mounted = await openToSay();
    await tap(mounted, 'Magsalita');
    expect(speech.sessions[0].lang).toBe('fil-PH');
    speech.sessions[0].onerror({ error: 'not-allowed' });
    expect(mounted.text()).toContain('Naka-block ang mikropono.');
    expect(mounted.text()).toContain('Magsalita');
});

it('home_screen_app_on_iphone_has_no_button', async () => {
    withSpeech();
    vi.stubGlobal('navigator', { standalone: true });
    const line = 'Tap the microphone on your keyboard, or type.';
    const mounted = await openToSay();
    expect(mounted.text()).toContain(line);
    expect(mounted.text()).not.toContain('Speak');
    vi.stubGlobal('navigator', { standalone: false });
    const inBrowser = await openToSay();
    expect(inBrowser.text()).not.toContain(line);
    expect(inBrowser.text()).toContain('Speak');
});

it('the words speak Tagalog too', async () => {
    page.locale = 'fil';
    const mounted = await openToSay();
    await say(mounted, 'Isara na. Kaha 3,270.', { ...OPEN_90, new_people: ['Baby'], not_money: ['8'] });
    for (const english of ['Where does it go', 'Say it again', 'Left out', 'It is no money', 'Say first'])
        expect(mounted.text()).not.toContain(english);
});
