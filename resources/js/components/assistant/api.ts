import { createContext, useContext, useLayoutEffect } from 'react';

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
    scope: 'global' | 'page';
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

export type TmpSurface = 'sql' | 'service' | 'workflow' | 'ui';
export type TmpEffect = 'read_only' | 'draft_write' | 'staged_write' | 'destructive';
export type TmpRisk = 'low' | 'medium' | 'high';
export type TmpApproval = 'not_required' | 'recommended' | 'required';

export interface TmpParameter {
    name: string;
    description: string;
    kind: string;
    required: boolean;
    resolver?: string;
    default?: string;
    values?: string[];
}

export interface TmpOperation {
    id: string;
    label: string;
    slash: string;
    description: string;
    surface: TmpSurface;
    intent: string[];
    parameters: TmpParameter[];
    effect: TmpEffect;
    risk: TmpRisk;
    approval: TmpApproval;
    metric_version: number;
    verified: boolean;
    enabled: boolean;
}

export function parseOperations(payload: unknown): TmpOperation[] {
    if (!payload || typeof payload !== 'object') return [];
    const record = payload as { version?: unknown; operations?: unknown };
    if (record.version !== 1 || !Array.isArray(record.operations)) return [];
    return record.operations.filter((item): item is TmpOperation => {
        if (!item || typeof item !== 'object') return false;
        const op = item as Partial<TmpOperation>;
        return (
            typeof op.id === 'string' &&
            typeof op.label === 'string' &&
            typeof op.slash === 'string' &&
            op.slash.startsWith('/') &&
            typeof op.description === 'string' &&
            Array.isArray(op.parameters) &&
            op.verified === true &&
            op.enabled === true
        );
    });
}

export function formatOperationHint(op: TmpOperation): string {
    const gate = op.approval === 'required' || op.effect !== 'read_only' ? 'Approval required' : 'Operation';
    return `${op.slash} · ${gate}`;
}

export function operationDraft(op: TmpOperation, currentDraft: string): string {
    const trimmed = currentDraft.trim();
    if (!trimmed || trimmed.startsWith('/')) return `${op.slash} `;
    return `${op.slash} ${trimmed}`;
}

export function changed(item: ContextItem, latest?: ContextItem) {
    return (
        !item.keep &&
        (!latest ||
            item.revision !== latest.revision ||
            JSON.stringify(snapshot(item)) !== JSON.stringify(snapshot(latest)))
    );
}
