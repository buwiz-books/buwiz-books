import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import DashboardIndex from './Index';

const { page, strip } = vi.hoisted(() => ({ page: { chat_open: true }, strip: vi.fn(() => null) }));

vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: 'a',
    usePage: () => ({
        props: { ...page, workspace: { slug: 'acme', role: 'owner', functional_currency: 'PHP' }, workspaces: [] },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => ({ hasPendingUpdate: false }) }));
vi.mock('@/components/assistant/api', () => ({ useAssistantSource: () => undefined }));
vi.mock('@/components/assistant/ExceptionsStrip', () => ({ ExceptionsStrip: strip }));

it('asks for the items to review with the chat open and closed', () => {
    for (const open of [true, false]) {
        page.chat_open = open;
        renderToStaticMarkup(<DashboardIndex {...({} as Parameters<typeof DashboardIndex>[0])} />);
        expect(strip).toHaveBeenLastCalledWith({ slug: 'acme', enabled: true }, undefined);
    }
});
