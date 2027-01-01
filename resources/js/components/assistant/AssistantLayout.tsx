import { router, usePage } from '@inertiajs/react';
import { useCallback, useMemo, useState, type ReactNode } from 'react';
import {
    canManageWorkspace,
    canDraftJournals,
    workspacePath,
    type SharedProps,
    type WorkspaceSummary,
} from '@/types/books';
import { AppErrorBoundary } from '@/components/error/AppErrorBoundary';
import { AssistantNavSlot, Registry, type AssistantSource, type Register } from './api';
import { Assistant } from './Assistant';

/** Pages in SimpleLayout, which has no assistant. */
const SIMPLE_PAGES = new Set(['Account/Show', 'Today/Show', 'Today/Shop']);

export function AssistantLayout({ children }: { children: ReactNode }) {
    const { component, props } = usePage<SharedProps>();
    const { auth, workspace, chat_open: chatOpen } = props;
    if (SIMPLE_PAGES.has(component)) return children;
    if (!chatOpen || !auth?.user || !workspace || !canDraftJournals(workspace.role)) return children;
    const identity = `${auth.user.id}:${workspace.id}:${workspace.slug}`;
    return (
        <Session key={identity} workspace={workspace}>
            {children}
        </Session>
    );
}

function Session({ workspace, children }: { workspace: WorkspaceSummary; children: ReactNode }) {
    const [slot, setSlot] = useState<HTMLDivElement | null>(null);
    const [sources, setSources] = useState<AssistantSource[]>([]);
    const register = useCallback<Register>((source) => {
        setSources((all) => [...all, source]);
        return () => setSources((all) => all.filter((entry) => entry !== source));
    }, []);
    const global = useMemo<AssistantSource>(
        () => ({
            scope: 'global',
            items: [
                {
                    id: 'global:workspace',
                    kind: 'Workspace',
                    label: workspace.name,
                    data: { currency: workspace.functional_currency, timezone: workspace.timezone },
                },
            ],
            commands: [
                {
                    access: 'read',
                    label: 'Open Ledger',
                    run: () => router.visit(workspacePath(workspace.slug, '/transactions')),
                },
                {
                    access: 'read',
                    label: 'New transaction',
                    run: () => router.visit(workspacePath(workspace.slug, '/transactions/create')),
                },
                ...(canManageWorkspace(workspace.role)
                    ? [
                          {
                              access: 'elevated' as const,
                              label: 'Open AI settings',
                              detail: `Owner or admin access · View provider and budget settings for ${workspace.name}. No settings will change.`,
                              run: () => router.visit(workspacePath(workspace.slug, '/settings?tab=ai')),
                          },
                      ]
                    : []),
            ],
        }),
        [workspace],
    );
    return (
        <Registry.Provider value={register}>
            <AssistantNavSlot.Provider value={setSlot}>{children}</AssistantNavSlot.Provider>
            <AppErrorBoundary contextLabel="Assistant">
                <Assistant
                    key={workspace.role}
                    sources={[...sources, global]}
                    slug={workspace.slug}
                    role={workspace.role}
                    slot={slot}
                />
            </AppErrorBoundary>
        </Registry.Provider>
    );
}
