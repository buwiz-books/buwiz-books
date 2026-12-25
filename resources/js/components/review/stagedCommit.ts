import { useEffect, useSyncExternalStore } from 'react';
import { fetchWorkspaceJson } from '@/components/review/api';
import type { IngestionCompatibilityState } from '@/components/review/BankCommitPanel';

const permittedBySlug = new Map<string, boolean>();
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
    listeners.add(listener);
    return () => {
        listeners.delete(listener);
    };
}

export function rememberStagedCommit(slug: string, permitted: boolean) {
    permittedBySlug.set(slug, permitted);
    listeners.forEach((listener) => listener());
}

/** Whether staged rows can get into the books of this workspace. It is `false` until the server says so. */
export function useStagedCommitPermitted(slug: string): boolean {
    const read = () => permittedBySlug.get(slug) ?? false;
    const permitted = useSyncExternalStore(subscribe, read, read);

    useEffect(() => {
        if (!slug || permittedBySlug.has(slug)) return;
        fetchWorkspaceJson<IngestionCompatibilityState>(slug, '/ingestion/compatibility')
            .then((state) => rememberStagedCommit(slug, state.capabilities.staging_commit_bridge_permitted))
            .catch(() => {
                // The next page that asks tries again.
            });
    }, [slug]);

    return permitted;
}
