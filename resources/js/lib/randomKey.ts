/** A key that nobody else makes. `crypto.randomUUID` is missing on plain http, where a self-hosted workspace can run. */
export function randomKey(): string {
    return crypto.getRandomValues(new Uint32Array(4)).join('-');
}

/** A turn of somebody who speaks, in the form of an ID of the server. */
export function turnId(): string {
    const hex = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, '0'));
    return hex.join('').replace(/^(.{8})(.{4})(.{4})(.{4})/, '$1-$2-$3-$4-');
}
