import { createContext, useContext, useLayoutEffect, type RefObject } from 'react';
import type { AppliedView, GuidedAction } from './tokens';

export interface Snapshot {
    kind: string;
    label: string;
    data: Record<string, string>;
}

export interface ContextItem extends Snapshot {
    id: string;
    revision?: symbol;
    hint?: string;
    keep?: boolean;
}

export type AssistantCommand = { label: string; run: () => void } & (
    | { access: 'read' }
    | { access: 'mutation' | 'elevated'; detail: string }
);

export interface DraftEditor {
    revision: symbol;
    Description: string;
    Reference: string;
    apply: (field: 'Description' | 'Reference', value: string) => void;
}

export interface AssistantSource {
    view?: AppliedView;
    shortcut?: { slot: HTMLDivElement; label: string; action: GuidedAction };
    scope: 'global' | 'page';
    scrollRegion?: RefObject<HTMLElement | null>;
    commands?: AssistantCommand[];
    editor?: DraftEditor;
    items?: ContextItem[];
}

export type Register = (source: AssistantSource) => () => void;
export const Registry = createContext<Register | null>(null);
export const AssistantNavSlot = createContext<((slot: HTMLDivElement | null) => void) | null>(null);

/** Register a memoized source for the lifetime of the component. Use namespaced, stable item IDs. */
export function useAssistantSource(source: AssistantSource) {
    const register = useContext(Registry);
    useLayoutEffect(() => register?.(source), [register, source]);
}

export function snapshot({ kind, label, data }: ContextItem): Snapshot {
    return { kind, label, data: { ...data } };
}

export function editableField(item: ContextItem) {
    return item.kind === 'Draft field' && (item.label === 'Description' || item.label === 'Reference');
}

export function changed(item: ContextItem, latest?: ContextItem) {
    return (
        !item.keep &&
        (!latest ||
            item.revision !== latest.revision ||
            JSON.stringify(snapshot(item)) !== JSON.stringify(snapshot(latest)))
    );
}
