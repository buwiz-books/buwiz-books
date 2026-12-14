export function explicitIncludeChildrenParam(pageUrl: string): '0' | '1' | null {
    const query = pageUrl.split('?')[1] ?? '';
    const value = new URLSearchParams(query).get('include_children');
    return value === '0' || value === '1' ? value : null;
}

export function buildCategoryDetailDateQuery(pageUrl: string, from: string, to: string): Record<string, string> {
    const query: Record<string, string> = { from, to };
    const includeChildren = explicitIncludeChildrenParam(pageUrl);
    if (includeChildren) query.include_children = includeChildren;
    return query;
}
