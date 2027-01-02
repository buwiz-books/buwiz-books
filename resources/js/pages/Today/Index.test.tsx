import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { UndoButton } from '@/components/act/SavedCard';
import {
    server,
    settle,
    startServer,
    stopServer,
    tagsOf,
    tap,
    save,
    look,
    type Reply,
} from '@/components/evening/testEvening';
import { mount } from '@/components/reconciliations/testMount';
import TodayIndex, {
    type AskedQuestion,
    type BusinessLine,
    type HappenedLine,
    type TaughtAnswer,
    type TodayIndexProps,
} from './Index';

const page = vi.hoisted(() => ({ locale: 'en', workspace: null as { slug: string } | null }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Link: 'a',
    router: { reload: () => {}, on: () => () => {} },
    usePage: () => ({
        url: '/today',
        props: { auth: { user: { id: '1' } }, workspace: page.workspace, workspaces: [], locale: page.locale },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: unknown }) => children }));

const business = (slug: string, name: string, sold: string | null, changes: Partial<BusinessLine> = {}) => ({
    name,
    slug,
    currency: 'PHP',
    is_practice: false,
    state: 'saved' as const,
    sold,
    ...changes,
});
const CARWASH = business('carwash', 'Luz Carwash', '4200');
const CARINDERIA = business('carinderia', 'Jen Food', '3850');
const SOFTWARE = business('software', 'The Software', '5000');
const JEN_CLOSED: HappenedLine = {
    receipt_id: 'receipt-1',
    slug: 'carinderia',
    business: 'Jen Food',
    currency: 'PHP',
    action: 'day.close',
    person: 'Jen',
    what: 'the Carinderia',
    account: null,
    amount: null,
    may_undo: true,
};
const ICE: AskedQuestion = {
    id: 'question-1',
    slug: 'carinderia',
    business: 'Jen Food',
    asks: 'cost_word',
    words: 'Where does “:what” belong?',
    blanks: { what: 'Ice' },
    accounts: [{ id: 'food', name: 'Cost of Goods Sold' }],
    asked_at: '2027-01-18T12:41:00Z',
};
const ALL: TodayIndexProps = {
    businesses: [CARWASH, CARINDERIA, SOFTWARE],
    together: { sold: '13050', currency: 'PHP', is_so_far: false },
    happened: [JEN_CLOSED],
    question: ICE,
    questions: 2,
    taught: [],
};
const TAUGHT: TaughtAnswer = {
    receipt_id: 'receipt-9',
    slug: 'carwash',
    business: 'Luz Carwash',
    what: 'Soap',
    account: 'Rent',
};
const OPEN_AGAIN: TodayIndexProps = {
    ...ALL,
    businesses: [CARWASH, { ...CARINDERIA, state: 'open', sold: null }, SOFTWARE],
    together: { sold: '9200', currency: 'PHP', is_so_far: true },
    happened: [],
};
const READY = { answer: 'ready', lines: [], seen_hash: 'hash-1' };
const DONE = {
    answer: 'done',
    receipt: { id: 'receipt-2', action: 'undo', blanks: {}, records: [], created_at: '2027-01-18T12:42:00Z' },
};

const answers = (given: TodayIndexProps | null) => (server.page = given as typeof server.page);

async function open(given: TodayIndexProps = ALL) {
    answers(given);
    const mounted = mount(<TodayIndex {...given} />, () => {});
    await settle(mounted);
    return mounted;
}

beforeEach(() => {
    page.locale = 'en';
    page.workspace = null;
    startServer();
});
afterEach(stopServer);

describe('the numbers', () => {
    it('shows each number of the server and its sum', async () => {
        const text = (await open()).text();
        for (const words of ['₱4,200', '₱3,850', '₱5,000', '₱13,050', 'Sold today', 'Jen closed the Carinderia'])
            expect(text).toContain(words);
        expect(server.asked).toEqual(['/today']);
    });

    it('has no sum of its own', async () => {
        const text = (await open({ ...ALL, together: null })).text();
        expect(text).not.toContain('13,050');
        expect(text).not.toMatch(/Sold (today|so far)/);
    });

    it.each([
        ['saved', '3850', ['₱3,850'], ['Still open', '₱0']],
        ['open', null, ['Still open'], ['₱3,850', '₱0']],
        ['open', '700', ['₱700', 'Still open'], ['₱0']],
        ['rest', null, ['We were closed'], ['₱0', 'Still open']],
        ['no_shop', null, ['No shop yet'], ['₱0', 'Still open']],
        ['not_loaded', null, ['Not loaded', 'Load again'], ['₱0', 'Still open']],
    ] as const)('says %s with %s', async (state, sold, says, not) => {
        const text = (await open({ ...ALL, businesses: [{ ...CARINDERIA, state, sold }], together: null })).text();
        for (const words of says) expect(text).toContain(words);
        for (const words of not) expect(text).not.toContain(words);
    });

    it('loads a business again', async () => {
        const mounted = await open({
            ...ALL,
            businesses: [CARWASH, { ...CARINDERIA, state: 'not_loaded', sold: null }],
        });
        answers(ALL);
        await tap(mounted, 'Load again');
        expect(mounted.text()).toContain('₱3,850');
        expect(mounted.text()).not.toContain('Load again');
    });
});

describe('what happened', () => {
    it.each([
        ['day.close', 'Jen closed the Carinderia'],
        ['day.fix', 'Jen fixed the day of the Carinderia'],
        ['day.rest', 'Jen wrote a rest day for the Carinderia'],
        ['start.numbers', 'Jen wrote the first numbers of the Carinderia'],
        ['shop.save', 'Jen saved the shop the Carinderia'],
        ['cost.save', 'Jen saved a cost: the Carinderia'],
        ['question.answer', 'Jen answered: the Carinderia is Rent'],
    ] as const)('has words for %s', async (action, words) => {
        expect((await open({ ...ALL, happened: [{ ...JEN_CLOSED, action, account: 'Rent' }] })).text()).toContain(
            words,
        );
    });

    it('takes a day back at the door of its business', async () => {
        const mounted = await open();
        expect(server.sent).toEqual([]);
        await tap(mounted, 'Undo', READY);
        answers(OPEN_AGAIN);
        await tap(mounted, 'Undo', DONE);
        expect(server.sent.map(({ action, save: isSave, repeat_key: key }) => [action, isSave, key])).toEqual([
            ['undo', false, 'receipt-1'],
            ['undo', true, 'receipt-1'],
        ]);
        expect(mounted.text()).toContain('₱9,200');
        expect(mounted.text()).toContain('Still open');
        expect(mounted.text()).not.toContain('Jen closed');
    });

    it('forgets an answer, and names a business only once', async () => {
        const answer = { ...JEN_CLOSED, action: 'question.answer' as const, what: 'Ice', account: 'Rent' };
        const mounted = await open({ ...ALL, question: null, happened: [answer, { ...JEN_CLOSED, what: 'Jen Food' }] });
        // The number, the answer and the closing.
        expect(mounted.text().split('Jen Food')).toHaveLength(4);
        await tap(mounted, 'Forget', READY);
        expect(server.sent.at(-1)).toMatchObject({ action: 'undo', blanks: { receipt: 'receipt-1' } });
    });

    it('has no button without the right', async () => {
        expect((await open({ ...ALL, happened: [{ ...JEN_CLOSED, may_undo: false }] })).text()).not.toContain('Undo');
    });
});

describe('the button "Fix the day" opens the day in the business of the receipt', () => {
    const fix_day = { shop: 'shop-1', day: '2027-01-18' };
    const REFUSED = {
        answer: 'refused',
        why: 'This cost is counted in a saved day. Fix the day to change it.',
        fix_day,
    };
    const hrefs = (mounted: ReturnType<typeof mount>) => tagsOf(mounted).flatMap(({ href }) => (href ? [href] : []));
    const dayOf = (slug: string) => `/w/${slug}/today?shop=shop-1&day=2027-01-18#fix`;

    it('on the page of all businesses', async () => {
        const mounted = await open({ ...ALL, happened: [{ ...JEN_CLOSED, action: 'cost.save', what: 'Ice' }] });
        await tap(mounted, 'Undo', READY);
        await tap(mounted, 'Undo', REFUSED);
        expect(mounted.text()).toContain('Fix the day to change it.');
        expect(hrefs(mounted)).toContain(dayOf('carinderia'));
        expect(hrefs(mounted)).not.toContainEqual(expect.stringContaining('/w//'));
    });

    it.each<[string, string | undefined, string | undefined, string[]]>([
        ['of one business, with its receipt', 'carinderia', undefined, [dayOf('carinderia')]],
        ['of one business, with the receipt of another one', 'carwash', 'carinderia', [dayOf('carinderia')]],
        ['without a business, with a receipt of one', undefined, 'carinderia', [dayOf('carinderia')]],
        ['without a business, with a receipt that names none', undefined, undefined, []],
    ])('on a page %s', async (_name, slug, business, links) => {
        page.workspace = slug ? { slug } : null;
        server.replies.push(READY);
        const mounted = mount(<UndoButton receiptId="receipt-1" business={business} onUndone={() => {}} />, () => {});
        await settle(mounted);
        await tap(mounted, 'Undo', REFUSED);
        expect(mounted.text()).toContain('Fix the day to change it.');
        expect(hrefs(mounted)).toEqual(links);
    });
});

it('forgets an answer that holds always at the door of its business, and asks it again', async () => {
    const mounted = await open({ ...ALL, happened: [], question: null, questions: 0, taught: [TAUGHT] });
    expect(mounted.text()).toContain('Soap → Rent');
    await tap(mounted, 'Forget', READY);
    const soap = { ...ICE, slug: 'carwash', business: 'Luz Carwash', blanks: { what: 'Soap' } };
    answers({ ...ALL, happened: [], question: soap, questions: 1 });
    await tap(mounted, 'Undo', DONE);
    expect(server.sent.at(-1)).toMatchObject({ action: 'undo', save: true, blanks: { receipt: 'receipt-9' } });
    expect(mounted.text()).not.toContain('Soap → Rent');
    expect(mounted.text()).toContain('Where does “Soap” belong?');
});

describe('one question at a time', () => {
    it('asks one, and the next one after its answer', async () => {
        const mounted = await open();
        expect(mounted.text()).toContain('Where does “Ice” belong?');
        expect(mounted.text()).toContain('1 more after this');
        mounted.change('account', 'food');
        await look(READY);
        const soap = { ...ICE, id: 'question-2', slug: 'carwash', business: 'Luz Carwash', blanks: { what: 'Soap' } };
        answers({ ...ALL, question: soap, questions: 1 });
        await save(mounted, DONE);
        expect(server.sent.at(-1)).toMatchObject({
            action: 'question.answer',
            save: true,
            seen_hash: 'hash-1',
            blanks: { question: 'question-1', account: 'food', holds: 'always' },
        });
        expect(mounted.text()).toContain('Where does “Soap” belong?');
        expect(mounted.text()).not.toContain('more after this');
        expect(mounted.find((props) => props.id === 'account').value).toBe('');
    });

    it('asks the same question again as a new card', async () => {
        const mounted = await open({ ...ALL, questions: 1 });
        mounted.change('account', 'food');
        await look(READY);
        answers({ ...ALL, question: { ...ICE, asked_at: '2027-01-18T12:50:00Z' }, questions: 1 });
        await save(mounted, DONE);
        expect(mounted.find((props) => props.id === 'account').value).toBe('');
    });

    it('goes on when somebody else answered', async () => {
        const mounted = await open();
        mounted.change('account', 'food');
        await look(READY);
        answers({ ...ALL, question: null, questions: 0 });
        await save(mounted, { answer: 'refused', why: 'This question is answered already.' });
        expect(mounted.text()).not.toContain('belong?');
    });

    it('only says that receipts do not fit', async () => {
        const words = 'Some saves do not fit the books.';
        const mounted = await open({ ...ALL, question: { ...ICE, asks: 'receipts', words, blanks: {} }, questions: 1 });
        expect(mounted.text()).toContain(words);
        expect(mounted.text()).not.toContain('Save');
        expect(mounted.find((props) => props.href === '/w/carinderia')).toBeTruthy();
    });
});

it('speaks Tagalog', async () => {
    page.locale = 'fil';
    const text = (await open()).text();
    for (const words of ['Benta ngayon', 'Isinara ni Jen ang the Carinderia', 'Saan kabilang ang “Ice”?'])
        expect(text).toContain(words);
});

/**
 * A seeded walk over the page. After every step the page shows each number and the sum exactly as the newest answer of the
 * server has them, at most one question, and no Undo without the right.
 */
it.each(Array.from({ length: 20 }, (_, seed) => seed + 1))('keeps what the server says, walk %i', async (seed) => {
    let state = seed * 7919;
    const pick = <T,>(from: readonly T[]): T => from[(state = (state * 48271) % 2147483647) % from.length];
    const some = (): TodayIndexProps => {
        const businesses = [CARWASH, CARINDERIA, SOFTWARE].map((one) => {
            const now = pick(['saved', 'open', 'rest', 'no_shop', 'not_loaded'] as const);
            return { ...one, state: now, sold: now === 'saved' ? one.sold : null };
        });
        return {
            businesses,
            together: pick([null, ALL.together, OPEN_AGAIN.together]),
            happened: pick([[], [JEN_CLOSED], [{ ...JEN_CLOSED, may_undo: false }]]),
            question: pick([null, ICE, { ...ICE, id: 'question-2', blanks: { what: 'Soap' } }]),
            questions: 1,
            taught: pick([[], [TAUGHT], [TAUGHT, { ...TAUGHT, receipt_id: 'receipt-10', what: 'Gas' }]]),
        };
    };
    let now = some();
    const mounted = await open(now);
    const replies: Reply[] = [DONE, { answer: 'refused', why: 'No.' }, 'lost', 'signed out'];
    const steps: string[] = [];
    for (let step = 0; step < 25; step++) {
        const text = () => mounted.text();
        const action = pick(['undo', 'forget', 'answer', 'offline'] as const);
        const next = some();
        steps.push(action);
        if (action === 'undo' && text().includes('Undo')) {
            // The first press opens the Undo of a line, and the second one saves it.
            await tap(mounted, 'Undo', READY);
            const reply = pick(replies);
            if (reply === DONE) answers((now = { ...next, happened: [] }));
            await tap(mounted, 'Undo', reply);
            if (reply !== DONE) {
                // The line stays open. A new page closes it.
                answers((now = { ...now, happened: [] }));
                await vi.advanceTimersByTimeAsync(86_401_000);
                await settle(mounted);
            }
        } else if (action === 'forget' && now.taught.length > 0) {
            await tap(mounted, 'Forget', READY);
            expect(server.sent.at(-1)?.blanks).toEqual({ receipt: now.taught[0].receipt_id });
            // A new page closes the line.
            answers((now = { ...now, happened: [], taught: [] }));
            await vi.advanceTimersByTimeAsync(86_401_000);
            await settle(mounted);
        } else if (action === 'answer' && text().includes('belong?')) {
            mounted.change('account', 'food');
            await look(READY);
            answers((now = { ...next, question: null, questions: 0 }));
            await save(mounted, pick([DONE, { answer: 'refused', why: 'This question is answered already.' }]));
        } else if (action === 'offline') {
            answers(null);
            await vi.advanceTimersByTimeAsync(86_401_000);
            await settle(mounted);
            answers((now = next));
            await vi.advanceTimersByTimeAsync(61_000);
            await settle(mounted);
        }
        for (const { sold, name } of now.businesses) {
            expect(text(), steps.join(' ')).toContain(name);
            if (sold) expect(text()).toContain(`₱${Number(sold).toLocaleString('en')}`);
        }
        expect(text()).not.toMatch(/₱0(?!\d)/);
        expect(text().includes('13,050')).toBe(now.together?.sold === '13050');
        expect(text().includes('9,200')).toBe(now.together?.sold === '9200');
        expect(text().split('Forget').length - 1).toBe(now.taught.length);
        for (const { what, account } of now.taught) expect(text()).toContain(`${what} → ${account}`);
        expect(text().split('belong?').length - 1).toBe(now.question ? 1 : 0);
        expect(text().includes('Undo')).toBe(now.happened.some(({ may_undo: may }) => may));
    }
});
