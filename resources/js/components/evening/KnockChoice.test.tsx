import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { MyPhones, type MyPhone } from '@/components/MyPhones';
import { markOf } from '@/lib/knock';
import { KnockChoice, type KnockOffer } from './KnockChoice';
import { brokenIds } from './testEvening';

const page = vi.hoisted(() => ({ locale: 'en', reloads: 0, asks: 0 }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    router: { reload: () => page.reloads++ },
    usePage: () => ({ props: { locale: page.locale, auth: { user: { id: '1' } } } }),
}));

const ADDRESS = 'https://fcm.googleapis.com/fcm/send/jen-android';
/** The key of the server, and an earlier one. */
const [KEY, EARLIER_KEY] = ['AQID', '-_8'];
const OFFER = { key: KEY, shops: ['shop-1'], marks: [] as string[] };
const KNOCK = 'Knock on this phone at closing time.';

/** A phone with a browser that gets knocks, and the server behind it. */
const phone = {
    userAgent: 'Android',
    permission: 'granted',
    address: null as string | null,
    /** The key of the server that the address was made for. */
    key: KEY,
    /** How many addresses its service gave. */
    given: 0,
    givesBack: true,
    status: 201,
    rang: true,
    message: undefined as string | undefined,
    isTouched: true,
    sent: [] as Array<{ method?: string; url: string; body?: Record<string, string> }>,
};

const subscription = () =>
    phone.address && {
        endpoint: phone.address,
        options: { applicationServerKey: Uint8Array.from(phone.key === KEY ? [1, 2, 3] : [251, 255]).buffer },
        toJSON: () => ({ endpoint: phone.address, keys: { p256dh: 'key-1', auth: 'secret-1' } }),
        unsubscribe: () => {
            if (phone.givesBack) phone.address = null;
            return Promise.resolve(phone.givesBack);
        },
    };

function start(features: { push: boolean } = { push: true }) {
    const pushManager = {
        getSubscription: () => Promise.resolve(subscription()),
        subscribe: (options: { userVisibleOnly: boolean; applicationServerKey: Uint8Array }) => {
            expect(options.userVisibleOnly).toBe(true);
            expect([...options.applicationServerKey]).toEqual([1, 2, 3]);
            if (phone.address && phone.key !== KEY)
                return Promise.reject(new DOMException('Another key', 'InvalidStateError'));
            // A browser that holds an address gives the same one again, also when it is dead.
            phone.address ??= `${ADDRESS}-${++phone.given}`;
            phone.key = KEY;
            return Promise.resolve(subscription());
        },
    };
    const notification = { requestPermission: () => Promise.resolve(phone.permission) };
    vi.stubGlobal('navigator', {
        userAgent: phone.userAgent,
        maxTouchPoints: 5,
        serviceWorker: {
            ready: Promise.resolve({ pushManager }),
            getRegistration: () => Promise.resolve({ pushManager }),
        },
    });
    const matchMedia = () => ({ matches: phone.isTouched });
    vi.stubGlobal('window', { matchMedia, ...(features.push && { PushManager: {}, Notification: notification }) });
    vi.stubGlobal('Notification', notification);
    vi.stubGlobal('document', { querySelector: () => null, cookie: '' });
    vi.stubGlobal('fetch', (url: string, init: RequestInit) => {
        expect(new Headers(init.headers).get('X-Books-Person')).toBe('1');
        const body = init.body ? (JSON.parse(init.body as string) as Record<string, string>) : undefined;
        phone.sent.push({ method: init.method, url, body });
        return Promise.resolve(
            new Response(JSON.stringify({ rang: phone.rang, message: phone.message }), { status: phone.status }),
        );
    });
}

type Mounted = ReturnType<typeof mount>;
async function settle(mounted: Mounted) {
    for (let round = 0; round < 8; round++) {
        mounted.text();
        await new Promise((next) => setTimeout(next, 0));
    }
    expect(brokenIds(mounted)).toEqual([]);
    return mounted;
}
const choice = (props: Partial<Parameters<typeof KnockChoice>[0]> = {}) =>
    settle(mount(<KnockChoice offer={OFFER} shop="shop-1" isSaved onPressed={() => page.asks++} {...props} />));
const list = (phones: MyPhone[], offer: KnockOffer | null = { ...OFFER, marks: phones.map(({ mark }) => mark) }) =>
    settle(mount(<MyPhones phones={phones} offer={offer} />));

beforeEach(() => {
    Object.assign(page, { locale: 'en', reloads: 0, asks: 0 });
    Object.assign(phone, {
        userAgent: 'Android',
        permission: 'granted',
        address: null,
        key: KEY,
        given: 0,
        givesBack: true,
        status: 201,
        rang: true,
        message: undefined,
        isTouched: true,
        sent: [],
    });
    start();
});
afterEach(() => vi.unstubAllGlobals());

/** The table "When the page offers the knock" of section 14 in `docs/plans/blueprint/steps/step-1.md`. */
it.each([
    ['a saved day of a shop that asks me', {}, true],
    ['a day that is not saved', { isSaved: false }, false],
    ['a server that does not knock, or nobody asks me', { offer: null }, false],
    ['a shop that asks somebody else', { shop: 'shop-2' }, false],
    ['no shop', { shop: undefined }, false],
])('%s', async (_name, props, isThere) => {
    const mounted = await choice(props);
    expect(mounted.text()).toBe(isThere ? KNOCK : '');
    expect(phone.sent).toEqual([]);
});

it('is not in the account of a person whom no shop asks, who still removes a phone there', async () => {
    const mounted = await list([{ id: 'phone-2', name: 'iPad', mark: 'another' }], null);
    expect(mounted.text()).toBe('iPadTry it nowRemove');
    mounted.click('Remove');
    await settle(mounted);
    expect(phone.sent.map(({ url }) => url)).toEqual(['/account/phones/phone-2']);
});

/** A page that adds a phone without the offer of the server would promise a knock that never comes. */
it('is drawn only from the offer of the server', () => {
    const files = import.meta.glob<string>(['/resources/js/**/*.{ts,tsx}', '!/resources/js/**/*.test.*'], {
        query: '?raw',
        import: 'default',
        eager: true,
    });
    const places = Object.entries(files).flatMap(([path, text]) =>
        (text.match(/<KnockButton\b[^]*?\/>|\baddThisPhone\([^)]*\)/g) ?? []).map((use) => [
            path.split('/').at(-1),
            use,
        ]),
    );
    expect(places.length).toBeGreaterThan(2);
    for (const [path, use] of places)
        if (path !== 'knock.ts') expect(use).toMatch(/\boffer=\{offer\}|addThisPhone\(offer\.key,/);
});

it('is not there on a phone that is on my list, and is there when it is on the list of somebody else', async () => {
    phone.address = ADDRESS;
    expect((await choice({ offer: { ...OFFER, marks: [await markOf(ADDRESS)] } })).text()).toBe('');
    expect((await choice()).text()).toBe(KNOCK);
});

it('asks for the newest list when the phones open, because the history of the browser has an older one', async () => {
    await list([]);
    expect(page.reloads).toBe(1);
});

it('is not there on a computer', async () => {
    phone.isTouched = false;
    expect((await choice()).text()).toBe('');
    expect((await list([])).text()).toBe('No phone yet.');
});

it.each([
    ['iPhone', 'Put Books on your Home Screen first. Then it can knock.'],
    ['Android', ''],
])('says on an %s without knocks what to do', async (userAgent, words) => {
    phone.userAgent = userAgent;
    start({ push: false });
    expect((await choice()).text()).toBe(words);
});

it('makes the mark that the server makes', async () => {
    expect(await markOf('abc')).toBe('ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad');
});

/** The table "What a press leads to". */
it.each([
    ['no address', {}, 'This phone knocks at closing time.', 1],
    ['an address that is on no list of mine', { address: ADDRESS }, 'This phone knocks at closing time.', 1],
    ['an address of an earlier key', { address: ADDRESS, key: EARLIER_KEY }, 'This phone knocks at closing time.', 1],
    [
        'an old address that the browser keeps',
        { address: ADDRESS, givesBack: false },
        `${KNOCK}This phone was not added. Try again.`,
        0,
    ],
    [
        'the person says no',
        { permission: 'denied' },
        `${KNOCK}This phone does not let Books knock. Allow notifications in its settings.`,
        0,
    ],
    ['the server refuses', { status: 422 }, `${KNOCK}This phone was not added. Try again.`, 1],
    ['the server fails', { status: 500, message: 'Server Error' }, `${KNOCK}This phone was not added. Try again.`, 1],
    [
        'the list is full',
        { status: 422, message: 'You have 10 phones already. Remove one in your account first.' },
        `${KNOCK}You have 10 phones already. Remove one in your account first.`,
        1,
    ],
])('a press: %s', async (_name, state, words, requests) => {
    Object.assign(phone, state);
    const old = phone.address;
    const mounted = await choice();
    mounted.click(KNOCK);
    mounted.click('One moment…');
    await settle(mounted);
    expect(mounted.text()).toBe(words);
    // The page asks for the newest list after every answer.
    expect(page.asks).toBe(1);
    expect(phone.sent).toHaveLength(requests);
    if (requests)
        expect(phone.sent[0]).toEqual({
            method: 'POST',
            url: '/account/phones',
            // Always a fresh one, and the server hears which one is gone.
            body: {
                address: `${ADDRESS}-1`,
                ...(old && { replaces: old }),
                p256dh: 'key-1',
                auth: 'secret-1',
                phone_name: 'Android',
                server_key: KEY,
            },
        });
});

it('has a fresh address after its service took the old one away', async () => {
    const press = async (marks: string[]) => {
        const mounted = await choice({ offer: { ...OFFER, marks } });
        mounted.click(KNOCK);
        await settle(mounted);
        return phone.sent.at(-1)?.body;
    };
    const first = await press([]);
    expect((await choice({ offer: { ...OFFER, marks: [await markOf(`${ADDRESS}-1`)] } })).text()).toBe('');
    // The service said 410, so the server has no phone any more, and the browser still holds the address.
    const second = await press([]);
    expect([first?.address, second?.address]).toEqual([`${ADDRESS}-1`, `${ADDRESS}-2`]);
    expect(second?.replaces).toBe(first?.address);
});

it('speaks Tagalog', async () => {
    page.locale = 'fil';
    expect((await choice()).text()).toBe('Kumatok sa phone na ito sa oras ng pagsasara.');
});

it('lists my phones, tries one and removes this one with its address', async () => {
    phone.address = ADDRESS;
    const phones = [
        { id: 'phone-1', name: 'Android', mark: await markOf(ADDRESS) },
        { id: 'phone-2', name: 'iPad', mark: 'another' },
    ];
    const mounted = await list(phones);
    expect(mounted.text()).toBe('AndroidThis phoneTry it nowRemoveiPadTry it nowRemove');

    Object.assign(phone, { status: 200 });
    for (const [rang, words] of [
        [true, 'It knocks now.'],
        [false, 'This phone does not answer.'],
    ] as const) {
        phone.rang = rang;
        mounted.click('Try it now');
        await settle(mounted);
        expect(mounted.text()).toContain(words);
    }
    phone.status = 500;
    mounted.click('Remove');
    await settle(mounted);
    expect(mounted.text()).toContain('This phone was not removed. Try again.');
    expect(phone.address).toBe(ADDRESS);
    phone.status = 200;
    mounted.click('Remove');
    await settle(mounted);
    expect(phone.address).toBeNull();
    expect(phone.sent.map(({ method, url }) => `${method} ${url}`)).toEqual([
        'POST /account/phones/phone-1/try',
        'POST /account/phones/phone-1/try',
        'DELETE /account/phones/phone-1',
        'DELETE /account/phones/phone-1',
    ]);
    expect(page.reloads).toBe(5);
});

it('keeps the address that another tab got after the list was shown', async () => {
    phone.address = ADDRESS;
    phone.status = 200;
    const mounted = await list([{ id: 'phone-1', name: 'Android', mark: await markOf(ADDRESS) }]);
    phone.address = `${ADDRESS}-new`;
    mounted.click('Remove');
    await settle(mounted);
    expect(phone.address).toBe(`${ADDRESS}-new`);
});

it('keeps the address of this phone when another one is removed', async () => {
    phone.address = ADDRESS;
    phone.status = 200;
    const mounted = await list([{ id: 'phone-2', name: 'iPad', mark: 'another' }]);
    expect(mounted.text()).toBe(`iPadTry it nowRemove${KNOCK}`);
    mounted.click('Remove');
    await settle(mounted);
    expect(phone.address).toBe(ADDRESS);
});
