import { router, usePage } from '@inertiajs/react';
import { useCallback, useMemo, useState, type ReactNode } from 'react';
import { canDraftJournals, workspacePath, type SharedProps, type WorkspaceSummary } from '@/types/books';
import { AppErrorBoundary } from '@/components/error/AppErrorBoundary';
import { Registry, type AssistantSource, type Register } from './api';
import { Assistant } from './Assistant';

export function AssistantLayout({ children }: { children: ReactNode }) {
    const { auth, workspace } = usePage<SharedProps>().props;
    if (!auth?.user || !workspace || !canDraftJournals(workspace.role)) return children;
    const identity = `${auth.user.id}:${workspace.id}:${workspace.slug}`;
    return (
        <Session key={identity} workspace={workspace} identity={identity}>
            {children}
        </Session>
    );
}

function Session({
    workspace,
    identity,
    children,
}: {
    workspace: WorkspaceSummary;
    identity: string;
    children: ReactNode;
}) {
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
                { label: 'Open Ledger', run: () => router.visit(workspacePath(workspace.slug, '/transactions')) },
                {
                    label: 'New transaction',
                    run: () => router.visit(workspacePath(workspace.slug, '/transactions/create')),
                },
            ],
        }),
        [workspace],
    );
    return (
        <Registry.Provider value={register}>
            {children}
            <AppErrorBoundary contextLabel="Assistant">
                <Assistant
                    sources={[...sources, global]}
                    slug={workspace.slug}
                    preference={`books:island:${identity}`}
                />
            </AppErrorBoundary>
        </Registry.Provider>
    );
}
