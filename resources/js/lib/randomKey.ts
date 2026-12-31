/** A key that nobody else makes. `crypto.randomUUID` is missing on plain http, where a self-hosted workspace can run. */
export function randomKey(): string {
    return crypto.getRandomValues(new Uint32Array(4)).join('-');
}
