import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import type { Line } from '@/types/act';
import { CARINDERIA, look, open, PAGE, READY, save, server, SOFTWARE, startServer, stopServer } from './testEvening';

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

const ids = ['drawer_start', 'drawer_now', 'wallet-gcash', 'i_took', 'stays_for_tomorrow', 'said_total'];
type Mounted = Awaited<ReturnType<typeof open>>;

function has(mounted: Mounted, id: string): boolean {
    try {
        mounted.find((props) => props.id === id);
        return true;
    } catch {
        return false;
    }
}

it.each([
    [
        'a drawer and a box',
        CARINDERIA,
        ['drawer_now', 'wallet-gcash', 'i_took', 'stays_for_tomorrow', 'paid_out.0.what'],
    ],
    [
        'a drawer and no box',
        { ...CARINDERIA, has_box: false },
        ['drawer_now', 'wallet-gcash', 'i_took', 'paid_out.0.what'],
    ],
    ['no drawer', SOFTWARE, ['wallet-gcash']],
])('a shop with %s has only its own boxes', async (_name, shop, boxes) => {
    const mounted = await open({ shops: [shop] });
    expect([...ids, 'paid_out.0.what'].filter((id) => has(mounted, id))).toEqual(boxes);
    const ofMoney = boxes.filter((id) => id !== 'paid_out.0.what');
    for (const id of ofMoney) expect(mounted.find((props) => props.id === id).inputMode).toBe('decimal');
    expect(server.sent).toEqual([]);
});

it('the evening of Jen goes to the door as it was typed', async () => {
    const mounted = await open();
    for (const [id, value] of [
        ['drawer_now', '3,270'],
        ['wallet-gcash', '780'],
        ['i_took', '300'],
        ['paid_out.0.what', 'Market'],
        ['paid_out.0.amount', '1,500'],
    ])
        mounted.change(id, value);
    const add = mounted.find((props) => props['aria-label'] === 'Add: Paid out').onClick as () => void;
    add();
    mounted.change('paid_out.1.what', 'Helper');
    mounted.change('paid_out.1.amount', '500');
    mounted.click('Not paid yet');
    mounted.change('not_paid.0.person', 'Dodong');
    mounted.change('not_paid.0.amount', '260');
    mounted.click('Old debt paid');
    mounted.change('old_debts_paid.0.person', 'Tess');
    mounted.change('old_debts_paid.0.amount', '150');
    mounted.change('stays_for_tomorrow', '2,700');
    await look(READY);
    expect(server.sent).toHaveLength(1);
    expect(server.sent[0]).toMatchObject({ action: 'day.close', save: false });
    expect(server.sent[0].blanks).toEqual({
        shop: 'shop-1',
        day: '2027-01-18',
        drawer_start: '',
        drawer_now: '3,270',
        paid_out: [
            { what: 'Market', amount: '1,500', person: '', from: '' },
            { what: 'Helper', amount: '500', person: '', from: '' },
        ],
        wallet_in: [{ place: 'gcash', amount: '780' }],
        not_paid: [{ person: 'Dodong', amount: '260' }],
        old_debts_paid: [{ person: 'Tess', amount: '150', place: '' }],
        i_took: '300',
        money_in_no_sale: [],
        said_total: '',
        stays_for_tomorrow: '2,700',
    });
});

it('a wallet is a line only while its box holds something', async () => {
    const mounted = await open();
    mounted.change('wallet-gcash', '7');
    mounted.change('wallet-gcash', '78');
    await look(READY);
    mounted.change('wallet-gcash', '');
    await look(READY);
    expect(server.sent.map(({ blanks }) => blanks.wallet_in)).toEqual([[{ place: 'gcash', amount: '78' }], []]);
});

it('the morning is asked only when the door does not know it', async () => {
    const mounted = await open();
    mounted.change('drawer_now', '3,270');
    expect(has(mounted, 'drawer_start')).toBe(false);
    const why = 'Write what was in the drawer in the morning.';
    await look({ answer: 'needs_blank', blanks: [{ name: 'drawer_start', why }] });
    expect(has(mounted, 'drawer_start')).toBe(false);
    await save(mounted, { answer: 'needs_blank', blanks: [{ name: 'drawer_start', why }] });
    expect(mounted.text()).toContain(why);
    mounted.change('drawer_start', '2,700');
    expect(has(mounted, 'drawer_start')).toBe(true);
    await look(READY);
});

it('without a drawer each line names its place', async () => {
    const mounted = await open({ shops: [SOFTWARE] });
    mounted.click('Paid out');
    expect(has(mounted, 'paid_out.0.from')).toBe(true);
    expect(has(mounted, 'paid_out.0.person')).toBe(false);
    mounted.click('Something else');
    expect(mounted.text()).not.toContain('Paid into another place');
    await look(READY);
});

it('a place that is not offered any more is taken out of its line with the next change', async () => {
    const mounted = await open();
    mounted.change('paid_out.0.what', 'Ice');
    (mounted.find((props) => props['aria-label'] === 'More: Paid out').onClick as () => void)();
    mounted.change('paid_out.0.from', 'box');
    const places = CARINDERIA.places.filter(({ id }) => id !== 'box');
    server.page = { ...PAGE, shops: [{ ...CARINDERIA, places }] };
    await look(READY);
    // The page asks again after a minute, because its first request had no answer.
    await vi.advanceTimersByTimeAsync(60_000);
    expect((server.sent[0].blanks.paid_out as Line[])[0].from).toBe('box');
    expect(mounted.find((props) => props.id === 'paid_out.0.from').value).toBe('box');
    mounted.change('paid_out.0.amount', '90');
    await look(READY);
    expect((server.sent[1].blanks.paid_out as Line[])[0]).toEqual({ what: 'Ice', amount: '90', person: '', from: '' });
});
