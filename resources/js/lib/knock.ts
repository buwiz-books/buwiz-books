import { WAIT_MS } from '@/lib/askPage';
import { getJsonHeaders, getPersonHeader } from '@/lib/csrf';

/** Longer than one answer of the server, so that only a browser that never answers is cut off. */
const LONGEST_MS = WAIT_MS + 15_000;

let lastHere: Promise<unknown> = Promise.resolve();

/**
 * Runs what changes the address of this phone after everything else that does, in every tab.
 *
 * Decided: adding, checking and leaving wait for each other, because each of them reads the address, asks the server and
 * then changes the address. The price is a press that waits for the check of another tab, and for work that does not end
 * at most 45 seconds. A browser without locks has the order only in one tab.
 */
export async function alone<T>(work: () => Promise<T>): Promise<T> {
    const inTime = async () => {
        let timer: ReturnType<typeof setTimeout> | undefined;
        const late = new Promise<never>((_, stop) => {
            timer = setTimeout(() => stop(new Error('The phone does not answer')), LONGEST_MS);
        });
        try {
            return await Promise.race([work(), late]);
        } finally {
            clearTimeout(timer);
        }
    };
    const { locks } = navigator as { locks?: LockManager };
    if (locks) return await locks.request('books.this_phone', inTime);
    const mine = lastHere.then(inTime);
    lastHere = mine.catch(() => {});
    return mine;
}

/** What this browser can do with a knock. `mark` is how the server names the address that the browser holds. */
export type ThisPhone =
    /** It can get one. */
    | { kind: 'can'; mark: string | null }
    /** An iPhone gets knocks only for an app on its Home Screen. */
    | { kind: 'home_screen_first' }
    | { kind: 'can_not' };

/** `why`: what the server said, in the language of the person. */
export type Added = { kind: 'added' } | { kind: 'not_allowed' } | { kind: 'failed'; why?: string };

/** An iPad says that it is a Mac. */
export const isApplePhone = () =>
    /iPhone|iPad|iPod/.test(navigator.userAgent) ||
    (navigator.userAgent.includes('Macintosh') && navigator.maxTouchPoints > 1);

export async function lookAtThisPhone(): Promise<ThisPhone> {
    // A computer stays at the desk when the person goes home.
    if (!window.matchMedia('(pointer: coarse)').matches) return { kind: 'can_not' };
    if (!('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window))
        return { kind: isApplePhone() ? 'home_screen_first' : 'can_not' };
    try {
        const held = await heldBy(await navigator.serviceWorker.ready);
        return { kind: 'can', mark: held && (await markOf(held.endpoint)) };
    } catch {
        return { kind: 'can_not' };
    }
}

/** The address that this tab last saw the browser hold, because a Sign out waits for nothing. */
let lastSeen: string | undefined;

export const addressOfThisPhone = () => lastSeen;

async function heldBy(worker?: ServiceWorkerRegistration) {
    const held = (await worker?.pushManager.getSubscription()) ?? null;
    lastSeen = held?.endpoint;
    return held;
}

/** What this browser holds for knocks. Without a worker it holds nothing, and `ready` would wait for one. */
export const heldByThisPhone = async () => heldBy(await navigator.serviceWorker.getRegistration());

/** The mark that the server gives to this address: its SHA-256. */
export async function markOf(address: string): Promise<string> {
    const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(address));
    return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function bytesOf(key: string) {
    const text = atob(key.replaceAll('-', '+').replaceAll('_', '/'));
    return Uint8Array.from(text, (letter) => letter.charCodeAt(0));
}

/**
 * Asks the person, then the service of the phone maker, and then the server. Only a press may call it, on a phone that is
 * not on the list.
 *
 * Decided: the address that the browser held is given back first, because nobody knows whether it still rings. The price
 * is a new address after an answer of the server that got lost.
 */
export async function addThisPhone(pushKey: string, userId: string | undefined): Promise<Added> {
    try {
        // Before the wait for another tab, because a browser asks the person only right after the press.
        if ((await Notification.requestPermission()) !== 'granted') return { kind: 'not_allowed' };
        return await alone(() => getAddressFor(pushKey, userId));
    } catch {
        return { kind: 'failed' };
    }
}

async function getAddressFor(pushKey: string, userId: string | undefined): Promise<Added> {
    const worker = await navigator.serviceWorker.ready;
    const held = await heldBy(worker);
    if (held && !(await held.unsubscribe())) return { kind: 'failed' };
    const made = await worker.pushManager.subscribe({
        userVisibleOnly: true,
        applicationServerKey: bytesOf(pushKey),
    });
    const { endpoint, keys } = made.toJSON();
    lastSeen = endpoint;
    const response = await send('POST', '/account/phones', userId, {
        address: endpoint,
        p256dh: keys?.p256dh,
        auth: keys?.auth,
        phone_name: nameOfThisPhone(),
        server_key: pushKey,
        replaces: held?.endpoint,
    });
    if (response.status === 201) return { kind: 'added' };
    const { message } = (await response.json()) as { message?: string };
    return { kind: 'failed', why: response.status === 422 ? message : undefined };
}

/** Whether the phone is off the list. The browser that holds its address gives it back. */
export async function removePhone(id: string, mark: string, userId: string | undefined): Promise<boolean> {
    try {
        return await alone(async () => {
            const response = await send('DELETE', `/account/phones/${id}`, userId);
            // Somebody removed it on another phone.
            if (!response.ok && response.status !== 404) return false;
            await giveBack(async ({ endpoint }) => (await markOf(endpoint)) === mark).catch(() => false);
            return true;
        });
    } catch {
        return false;
    }
}

/** Gives back what the browser holds now, when it is the one. Says whether that is off the phone. */
export async function giveBack(isIt: (held: PushSubscription) => boolean | Promise<boolean>): Promise<boolean> {
    const held = await heldByThisPhone();
    return !held || !(await isIt(held)) || (await held.unsubscribe());
}

/** Gives the address of this phone back after a Sign out. Nobody waits for it, and the next page does it otherwise. */
export const leaveThisPhone = () => alone(() => giveBack(() => true)).catch(() => false);

/** Whether the service of the phone maker took a knock for this phone. */
export async function tryPhone(id: string, userId: string | undefined): Promise<boolean> {
    try {
        const response = await send('POST', `/account/phones/${id}/try`, userId, {});
        return response.ok && ((await response.json()) as { rang?: unknown }).rang === true;
    } catch {
        return false;
    }
}

export function send(method: string, url: string, userId: string | undefined, body?: object): Promise<Response> {
    return fetch(url, {
        method,
        headers: { ...getJsonHeaders(), ...getPersonHeader(userId) },
        body: body && JSON.stringify(body),
        redirect: 'error',
        signal: AbortSignal.timeout(WAIT_MS),
    });
}

function nameOfThisPhone(): string {
    const { userAgent } = navigator;
    if (userAgent.includes('Android')) return 'Android';
    if (!isApplePhone()) return 'Phone';
    return userAgent.includes('iPhone') ? 'iPhone' : 'iPad';
}
