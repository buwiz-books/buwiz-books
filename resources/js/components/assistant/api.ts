import { createContext, useContext, useLayoutEffect } from 'react';
import { TOO_MANY_REQUESTS } from '@/lib/requestError';
import { AI_DAY_IS_USED } from '@/types/ai';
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

/** The text for a refusal that has the same cause on every assistant route. */
export function refusal({ status, headers }: Response) {
    if (status === 401 || (status === 403 && headers.get('X-CSRF-Error') === 'token-mismatch'))
        return 'You are signed out. Sign in again.';
    if (status === 429) return TOO_MANY_REQUESTS;
}

export const aiFailed = 'The AI provider could not answer. Try again.';

/** The text for an AI error class that the server sends, or nothing for a class this page does not know. */
export function aiRefusal(error: string, model: 'text' | 'vision' = 'text') {
    const texts: Record<string, string> = {
        unconfigured: `Ask an admin to set a default ${model} model in AI settings.`,
        turned_off: 'AI chat is turned off for this workspace.',
        budget: 'The workspace AI budget is exhausted.',
        daily_limit: AI_DAY_IS_USED,
        server_limit: AI_DAY_IS_USED,
        no_price: 'No AI model has a price yet. Ask an admin to add the prices in AI settings.',
        auth: 'Ask an admin to check the AI connection.',
        key_unreadable: 'Books can’t read the saved AI key. Ask an owner or admin to enter it again in AI settings.',
        rate_limited: 'The AI provider is busy. Try again shortly.',
        truncated: 'The AI model stopped before the answer was complete. Ask for a shorter answer.',
        refused: 'The AI model declined this request. Try asking it in another way.',
        timeout: aiFailed,
        unreachable: aiFailed,
        blocked_url: aiFailed,
        schema_invalid: aiFailed,
        unsupported: aiFailed,
        provider: aiFailed,
    };
    return texts[error];
}

/** What is missing in the AI settings, for the people who may change them. */
export type AiSetup = 'turned_off' | 'text' | 'vision';

export function aiSetup(error: string, model: 'text' | 'vision' = 'text'): AiSetup | undefined {
    if (error === 'turned_off') return error;
    return error === 'unconfigured' ? model : undefined;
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
