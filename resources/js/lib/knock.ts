import { WAIT_MS } from '@/lib/askPage';
import { getJsonHeaders, getPersonHeader } from '@/lib/csrf';

/** What this browser can do with a knock. */
export type ThisPhone =
    /** It can get one. `mark` is how the server names it, when it has an address. */
    | { kind: 'can'; mark: string | null }
    /** An iPhone gets knocks only for an app on its Home Screen. */
    | { kind: 'home_screen_first' }
    | { kind: 'can_not' };

export type Added = { kind: 'added'; mark: string } | { kind: 'not_allowed' } | { kind: 'failed' };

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
        const address = await addressOfThisPhone();
        return { kind: 'can', mark: address ? await markOf(address.endpoint) : null };
    } catch {
        return { kind: 'can_not' };
    }
}

async function addressOfThisPhone() {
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

/** Asks the person, then the service of the phone maker, and then the server. Only a press may call it. */
export async function addThisPhone(key: string, userId: string | undefined): Promise<Added> {
    try {
        if ((await Notification.requestPermission()) !== 'granted') return { kind: 'not_allowed' };
        const { pushManager } = await navigator.serviceWorker.ready;
        const options = { userVisibleOnly: true, applicationServerKey: bytesOf(key) };
        const address = await pushManager.subscribe(options).catch(async (error: DOMException) => {
            // It has an address for an earlier key of this server.
            if (error.name !== 'InvalidStateError') throw error;
            await (await pushManager.getSubscription())?.unsubscribe();
            return await pushManager.subscribe(options);
        });
        const { endpoint, keys } = address.toJSON();
        const response = await send('POST', '/account/phones', userId, {
            address: endpoint,
            p256dh: keys?.p256dh,
            auth: keys?.auth,
            phone_name: nameOfThisPhone(),
        });
        if (response.status !== 201) return { kind: 'failed' };
        return { kind: 'added', mark: await markOf(address.endpoint) };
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
        if (isThisPhone) await (await addressOfThisPhone())?.unsubscribe().catch(() => false);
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
