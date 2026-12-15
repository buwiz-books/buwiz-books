const INCLUDE_CHILDREN_VALUES: Record<string, '0' | '1'> = {
    '1': '1',
    true: '1',
    '0': '0',
    false: '0',
};

/**
 * Mirrors the server's `include_children` parsing (account_activity.rs): the first non-empty
 * value wins and `1`/`true` or `0`/`false` are explicit overrides. Anything else lets the
 * server default apply. The result is normalized to `'1'`/`'0'`.
 */
export function explicitIncludeChildrenParam(pageUrl: string): '0' | '1' | null {
    const query = pageUrl.split('?')[1] ?? '';
    let value: string | undefined;
    for (const pair of query.split('&')) {
        const separator = pair.indexOf('=');
        if (separator === -1) continue;
        const key = pair.slice(0, separator);
        const candidate = pair.slice(separator + 1);
        if (key === 'include_children' && candidate !== '') {
            value = candidate;
            break;
        }
    }
    if (value === undefined || !Object.hasOwn(INCLUDE_CHILDREN_VALUES, value)) return null;
    return INCLUDE_CHILDREN_VALUES[value];
}

export function buildCategoryDetailDateQuery(pageUrl: string, from: string, to: string): Record<string, string> {
    const query: Record<string, string> = { from, to };
    const includeChildren = explicitIncludeChildrenParam(pageUrl);
    if (includeChildren) query.include_children = includeChildren;
    return query;
}
