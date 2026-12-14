import { createContext, useContext, useLayoutEffect } from 'react';

export interface Snapshot {
    kind: string;
    label: string;
    data: Record<string, string>;
}

export interface ContextItem extends Snapshot {
    id: string;
    hint?: string;
    keep?: boolean;
}

export interface AssistantCommand {
    label: string;
    run: () => void;
}

export interface AssistantSource {
    scope: 'global' | 'page';
    commands?: AssistantCommand[];
    items?: ContextItem[];
}

export type Register = (source: AssistantSource) => () => void;
export const Registry = createContext<Register | null>(null);

/** Register a memoized source for the lifetime of the component. Use namespaced, stable item IDs. */
export function useAssistantSource(source: AssistantSource) {
    const register = useContext(Registry);
    useLayoutEffect(() => register?.(source), [register, source]);
}

export function snapshot({ kind, label, data }: ContextItem): Snapshot {
    return { kind, label, data: { ...data } };
}

export function changed(item: ContextItem, latest?: ContextItem) {
    return !item.keep && (!latest || JSON.stringify(snapshot(item)) !== JSON.stringify(snapshot(latest)));
}
