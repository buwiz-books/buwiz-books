import { usePage } from '@inertiajs/react';
import { isValidElement } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { AssistantLayout } from './AssistantLayout';

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    usePage: vi.fn(),
}));

const workspace = { id: 'w-1', slug: 'manila', role: 'owner' };

function session(
    user: { id: number } | null,
    current: Partial<typeof workspace> | null,
    chatOpen = true,
    component = 'Transactions/Index',
) {
    vi.mocked(usePage).mockReturnValue({
        component,
        props: { auth: { user }, chat_open: chatOpen, workspace: current && { ...workspace, ...current } },
    } as unknown as ReturnType<typeof usePage>);
    const layout = AssistantLayout({ children: 'Page' });
    return isValidElement(layout) ? layout.key : layout;
}

describe('Assistant session', () => {
    it('starts afresh for another user or workspace, and stays through a page visit', () => {
        const first = session({ id: 1 }, {});
        expect(first).not.toBe('Page');
        expect(session({ id: 1 }, {})).toBe(first);
        expect(session({ id: 2 }, {})).not.toBe(first);
        expect(session({ id: 1 }, { id: 'w-2' })).not.toBe(first);
        expect(session({ id: 1 }, { slug: 'cebu' })).not.toBe(first);
    });

    it('leaves the page without an assistant for guests, readers and pages outside a workspace', () => {
        expect(session(null, {})).toBe('Page');
        expect(session({ id: 1 }, null)).toBe('Page');
        expect(session({ id: 1 }, { role: 'viewer' })).toBe('Page');
    });

    it.each(['Account/Show', 'Today/Show', 'Today/Shop'])('leaves the simple page %s without an assistant', (page) => {
        expect(session({ id: 1 }, {}, true, page)).toBe('Page');
    });

    it('leaves the page without an assistant when the server keeps the chat closed', () => {
        expect(session({ id: 1 }, {}, false)).toBe('Page');
    });
});
