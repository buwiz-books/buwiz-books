import { WAIT_MS } from '@/lib/askPage';
import { getJsonHeaders, getPersonHeader } from '@/lib/csrf';

/** What this browser can do with a knock. */
export type ThisPhone =
    /** It can get one. */
    | { kind: 'can'; address: PhoneAddress | null }
    /** An iPhone gets knocks only for an app on its Home Screen. */
    | { kind: 'home_screen_first' }
    | { kind: 'can_not' };

/** The address that the browser holds: how the server names it, and the key of the server that it was made for. */
export interface PhoneAddress {
    mark: string;
    key: string | null;
}

/**
 * Whether a knock of this server reaches the address and asks this person. The server takes an address off the list when
 * it does not ring any more.
 */
export const isListed = (address: PhoneAddress | null, pushKey: string, marks: string[]) =>
    address !== null && address.key === pushKey && marks.includes(address.mark);

export type Added = { kind: 'added' } | { kind: 'not_allowed' } | { kind: 'failed' };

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
        const held = await subscriptionOfThisPhone();
        return { kind: 'can', address: held && (await addressOf(held)) };
    } catch {
        return { kind: 'can_not' };
    }
}

async function subscriptionOfThisPhone() {
    const worker = await navigator.serviceWorker.ready;
    return await worker.pushManager.getSubscription();
}

async function addressOf({ endpoint, options }: PushSubscription): Promise<PhoneAddress> {
    const key = options.applicationServerKey;
    return { mark: await markOf(endpoint), key: key && textOf(new Uint8Array(key)) };
}

/** The mark that the server gives to this address: its SHA-256. */
export async function markOf(address: string): Promise<string> {
    const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(address));
    return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function bytesOf(key: string) {
    const text = atob(key.replaceAll('-', '+').replaceAll('_', '/'));
    return Uint8Array.from(text, (letter) => letter.charCodeAt(0));
}

const textOf = (bytes: Uint8Array) =>
    btoa(String.fromCharCode(...bytes))
        .replaceAll('+', '-')
        .replaceAll('/', '_')
        .replace(/=+$/, '');

/**
 * Asks the person, then the service of the phone maker, and then the server. Only a press may call it.
 *
 * Decided: an address that is not on the list of this person is given back first, because nobody knows whether it still
 * rings. The price is a new address after an answer of the server that got lost.
 */
export async function addThisPhone(pushKey: string, marks: string[], userId: string | undefined): Promise<Added> {
    try {
        if ((await Notification.requestPermission()) !== 'granted') return { kind: 'not_allowed' };
        const { pushManager } = await navigator.serviceWorker.ready;
        const held = await pushManager.getSubscription();
        const isOld = held !== null && !isListed(await addressOf(held), pushKey, marks);
        if (isOld && !(await held.unsubscribe())) return { kind: 'failed' };
        const made = await pushManager.subscribe({
            userVisibleOnly: true,
            applicationServerKey: bytesOf(pushKey),
        });
        const { endpoint, keys } = made.toJSON();
        const response = await send('POST', '/account/phones', userId, {
            address: endpoint,
            p256dh: keys?.p256dh,
            auth: keys?.auth,
            phone_name: nameOfThisPhone(),
            replaces: isOld ? held.endpoint : undefined,
        });
        if (response.status !== 201) return { kind: 'failed' };
        return { kind: 'added' };
    } catch {
        return { kind: 'failed' };
    }
}

/** Whether the phone is off the list. This phone also gives its address back. */
export async function removePhone(id: string, isThisPhone: boolean, userId: string | undefined): Promise<boolean> {
    try {
        const response = await send('DELETE', `/account/phones/${id}`, userId);
        // Somebody removed it on another phone.
        if (!response.ok && response.status !== 404) return false;
        if (isThisPhone) await (await subscriptionOfThisPhone())?.unsubscribe().catch(() => false);
        return true;
    } catch {
        return false;
    }
}

/** Whether the service of the phone maker took a knock for this phone. */
export async function tryPhone(id: string, userId: string | undefined): Promise<boolean> {
    try {
        const response = await send('POST', `/account/phones/${id}/try`, userId, {});
        return response.ok && ((await response.json()) as { rang?: unknown }).rang === true;
    } catch {
        return false;
    }
}

function send(method: string, url: string, userId: string | undefined, body?: object): Promise<Response> {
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
