import { WAIT_MS } from '@/lib/askPage';
import { getJsonHeaders, getPersonHeader } from '@/lib/csrf';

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
        const held = await subscriptionOfThisPhone();
        return { kind: 'can', mark: held && (await markOf(held.endpoint)) };
    } catch {
        return { kind: 'can_not' };
    }
}

async function subscriptionOfThisPhone() {
    const worker = await navigator.serviceWorker.ready;
    return await worker.pushManager.getSubscription();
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

/**
 * Asks the person, then the service of the phone maker, and then the server. Only a press may call it, on a phone that is
 * not on the list.
 *
 * Decided: the address that the browser held is given back first, because nobody knows whether it still rings. The price
 * is a new address after an answer of the server that got lost.
 */
export async function addThisPhone(pushKey: string, userId: string | undefined): Promise<Added> {
    try {
        if ((await Notification.requestPermission()) !== 'granted') return { kind: 'not_allowed' };
        const { pushManager } = await navigator.serviceWorker.ready;
        const held = await pushManager.getSubscription();
        if (held && !(await held.unsubscribe())) return { kind: 'failed' };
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
            server_key: pushKey,
            replaces: held?.endpoint,
        });
        if (response.status === 201) return { kind: 'added' };
        const { message } = (await response.json()) as { message?: string };
        return { kind: 'failed', why: response.status === 422 ? message : undefined };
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

/** How long a sign-out waits for the phone. */
const SIGN_OUT_WAIT_MS = 3_000;

/** What this browser holds for knocks. Without a worker it holds nothing, and `ready` would wait for one. */
export async function heldByThisPhone() {
    const worker = await navigator.serviceWorker.getRegistration();
    return (await worker?.pushManager.getSubscription()) ?? null;
}

/** Gives the address of this phone back, and says which one it was, so that the server takes it off the list. */
export async function leaveThisPhone(): Promise<string | undefined> {
    const leave = async () => {
        const held = await heldByThisPhone();
        if (held) address = held.endpoint;
        await held?.unsubscribe();
    };
    let address: string | undefined;
    const late = new Promise((end) => setTimeout(end, SIGN_OUT_WAIT_MS));
    await Promise.race([leave().catch(() => {}), late]);
    return address;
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
