/** Shown instead of the browser's own words when a request gets no answer. */
export const NO_CONNECTION = 'Could not reach the server. Check your connection and try again.';

/** For the `catch` of a request: throws `NO_CONNECTION` in place of the browser's own words. */
export function noConnection(): never {
    throw new Error(NO_CONNECTION);
}
