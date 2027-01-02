import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Act, Filling } from '@/lib/act';
import type { Blanks, Receipt } from '@/types/act';
import TodayShop, { type TodayShopProps } from '@/pages/Today/Shop';
import TodayShow, { type TodayShowProps } from '@/pages/Today/Show';

const page = vi.hoisted(() => ({ act: undefined as Act | undefined, locale: 'en' }));

vi.mock('@inertiajs/react', () => ({
    Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
    router: {},
    usePage: () => ({
        url: '/w/carinderia/today',
        props: {
            locale: page.locale,
            auth: { user: { id: 1 } },
            workspace: { slug: 'carinderia', functional_currency: 'PHP', role: 'owner' },
        },
    }),
}));
vi.mock('@/layouts/SimpleLayout', () => ({ SimpleLayout: ({ children }: { children: ReactNode }) => children }));
// The page is drawn once for each answer, so the card stays the same between two drawings.
vi.mock('@/lib/act', async (load) => {
    const real = await load<typeof import('@/lib/act')>();
    const useCard = (action: string, filling: Filling) => {
        page.act ??= new real.Act({ url: '/w/carinderia/act', action, ...filling });
        return { view: page.act.view, act: page.act };
    };
    return { ...real, useCard };
});

const TODAY: TodayShowProps = {
    canSave: true,
    canClose: true,
    canSetUpShops: true,
    canSay: false,
    evening: null,
    today: '2027-01-18',
    shops: [
        {
            id: 'shop-1',
            name: 'The Carinderia',
            drawer_id: 'drawer-1',
            has_drawer: true,
            has_box: false,
            places: [
                { id: 'drawer-1', name: 'Cash on Hand', takes_money: false, is_wallet: false },
                { id: 'gcash', name: 'GCash', takes_money: true, is_wallet: true },
            ],
        },
    ],
    people: [],
};
const RECEIPT: Receipt = {
    id: 'receipt-1',
    action: 'cost.save',
    blanks: { shop: 'shop-1', day: '2027-01-18', what: 'Ice', amount: '90', paid_from: 'drawer-1' },
    records: [],
    created_at: '2027-01-18T12:00:00Z',
};

beforeEach(() => {
    page.act = undefined;
    page.locale = 'en';
    vi.useFakeTimers();
    vi.stubGlobal('document', { querySelector: () => null, cookie: '' });
});

afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
});

function draw(props: TodayShowProps = TODAY): string {
    return renderToStaticMarkup(<TodayShow {...props} />);
}

async function type(blanks: Blanks, answer: object) {
    draw();
    page.act!.change(blanks);
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify(answer)));
    await page.act!.press();
}

it("the server's amount is shown", async () => {
    await type({ amount: '95', what: 'Ice' }, { answer: 'already_done', receipt: RECEIPT });
    const card = draw();
    expect(card).toContain('₱90.00');
    expect(card).toContain('Ice · Cash on Hand · Monday, January 18, 2027');
    expect(card).toContain('Undo');
    expect(card).not.toContain('₱95');
});

it('a refused save keeps what was typed', async () => {
    await type({ amount: '95', what: 'Ice' }, { answer: 'refused', why: 'This day is after today.' });
    const card = draw();
    expect(card).toContain('This day is after today.');
    expect(card).toContain('value="95"');
    expect(card).toContain('value="Ice"');
    expect(card).toContain('>Save</button>');

    page.locale = 'fil';
    expect(draw()).toContain('Lampas pa sa ngayon ang araw na ito.');
});

it('a blank says what is wrong with it', async () => {
    await type({}, { answer: 'needs_blank', blanks: [{ name: 'amount', why: 'Fill this in.' }] });
    expect(draw()).toMatch(/id="amount"[^>]*aria-invalid="true" aria-describedby="amount-why"/);
    expect(draw()).toMatch(/id="amount-why" role="alert"[^>]*>Fill this in\.</);
});

it('a question takes the place of Save', async () => {
    for (const [question, words, yes] of [
        ['another_one', 'Is this another one?', 'Yes, another one'],
        ['closed_month', 'Write this today?', 'Write it today'],
        ['look_again', 'Look at it, and save again.', 'Save'],
    ]) {
        await type({ amount: '90' }, { answer: 'question', question, words, lines: [], seen_hash: 'hash-2' });
        const card = draw();
        expect(card).toContain(words);
        expect(card).toContain(`>${yes}</button>`);
        expect(card).not.toContain('type="submit"');
    }
});

it('the lines are the ones of the door', async () => {
    const line = { account_id: 'ice', account: 'Ice and Water', side: 'debit', amount: '90.00000000' };
    await type({ amount: '95' }, { answer: 'ready', currency: 'PHP', lines: [line], seen_hash: 'hash-1' });
    expect(draw()).toContain('Ice and Water');
    expect(draw()).toContain('₱90.00');
    expect(draw()).toContain('Is this right? Press again.');
});

it('the only shop and its drawer are picked, and of two shops the person picks', () => {
    draw();
    expect(page.act!.view.blanks).toMatchObject({ shop: 'shop-1', paid_from: 'drawer-1', day: '2027-01-18' });

    page.act = undefined;
    const carwash = {
        id: 'shop-2',
        name: 'The Carwash',
        drawer_id: null,
        has_drawer: false,
        has_box: false,
        places: [{ id: 'bank', name: 'Bank', takes_money: true, is_wallet: false }],
    };
    const two = { ...TODAY, shops: [...TODAY.shops, carwash] };
    expect(draw(two)).toContain('Which shop?');
    expect(draw(two)).not.toContain('Paid from');
    expect(page.act!.view.blanks).toMatchObject({ shop: '', paid_from: '' });
});

it('a person who may not save sees no Save', () => {
    expect(draw({ ...TODAY, canSave: false, canSetUpShops: false })).not.toMatch(/<button|<input/);
    const shop: TodayShopProps = {
        canSave: false,
        canStart: false,
        first: { starts: [], shops: [], people: [] },
        people: [],
        shops: [
            {
                updated_at: '2027-01-18T12:00:00Z',
                shop: 'shop-1',
                name: 'The Carinderia',
                colour: 'amber',
                closes_at: '20:30',
                open_days: '123456',
                drawer: true,
                box_at_home: true,
                gcash: true,
                stays_in_drawer: '2700',
                who_closes: '1',
            },
        ],
    };
    const list = renderToStaticMarkup(<TodayShop {...shop} />);
    expect(list).not.toMatch(/<button|<input/);
    expect(list).toContain('Closes at 20:30 · Mon Tue Wed Thu Fri Sat');

    const card = renderToStaticMarkup(<TodayShop {...shop} canSave />);
    expect(card).toContain('value="2700"');
    expect(card).toContain('>Save</button>');
});

it('an amount is never rounded', async () => {
    for (const [amount, shown] of [
        ['90.55500000', '₱90.555'],
        ['0.00100000', '₱0.001'],
        ['90', '₱90.00'],
    ]) {
        const line = { account_id: 'ice', account: 'Ice', side: 'debit', amount };
        await type({ amount }, { answer: 'ready', currency: 'PHP', lines: [line], seen_hash: 'hash-1' });
        expect(draw()).toContain(`>${shown}<`);
        await type({ amount }, { answer: 'done', receipt: { ...RECEIPT, blanks: { ...RECEIPT.blanks, amount } } });
        expect(draw()).toContain(`>${shown}<`);
        page.act = undefined;
    }
});
