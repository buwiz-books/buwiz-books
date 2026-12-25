import { z } from 'zod';
import { getJsonHeaders } from '@/lib/csrf';
import { workspacePath } from '@/types/books';
import { refusal } from './api';
import type { Thread } from './threads';

const savedThreadSummarySchema = z.object({
    id: z.string().min(1),
    title: z.string(),
    created_at: z.string(),
    updated_at: z.string(),
    expires_at: z.string(),
});

const savedTurnSummarySchema = z.object({
    id: z.string().min(1),
    invocation_id: z.string().nullable().optional(),
    question: z.string(),
    operation: z.string().nullable().optional(),
    result_kind: z.string().nullable().optional(),
    tokens: z.record(z.string(), z.unknown()).default({}),
    scope_ref: z.string().nullable().optional(),
    scope_expires_at: z.string().nullable().optional(),
    scope_expired: z.boolean().default(false),
    elapsed_ms: z.number().nullable().optional(),
    created_at: z.string(),
});

const savedThreadDetailSchema = z.object({
    thread: savedThreadSummarySchema,
    turns: z.array(savedTurnSummarySchema),
});

const savedMemorySchema = z.object({
    id: z.string().min(1),
    key: z.string(),
    value: z.string(),
    kind: z.string(),
    created_at: z.string(),
    updated_at: z.string(),
});

const memoryProposalSchema = z.object({
    proposal_id: z.string().min(1),
    nonce: z.string().min(1),
    key: z.string(),
    value: z.string(),
    kind: z.string(),
    expires_in_secs: z.number(),
});

const memoryPreferencesSchema = z.object({
    resolver: z.string(),
    authoritative: z.boolean(),
    preferences: z.array(z.object({ key: z.string(), value: z.string() })),
});

export type SavedThreadSummary = z.infer<typeof savedThreadSummarySchema>;
export type SavedTurnSummary = z.infer<typeof savedTurnSummarySchema>;
export type SavedThreadDetail = z.infer<typeof savedThreadDetailSchema>;
export type SavedMemory = z.infer<typeof savedMemorySchema>;
export type MemoryProposal = z.infer<typeof memoryProposalSchema>;
export type MemoryPreferencesSnapshot = z.infer<typeof memoryPreferencesSchema>;

async function requestJson(url: string, init?: RequestInit): Promise<unknown> {
    const response = await fetch(url, {
        ...init,
        headers: getJsonHeaders(),
        credentials: 'same-origin',
    });
    if (!response.ok) {
        const body = await response.json().catch(() => null);
        const reason =
            body && typeof body === 'object' && 'message' in body && typeof body.message === 'string'
                ? body.message
                : `Request failed (${response.status})`;
        throw Object.assign(new Error(refusal(response) ?? reason), { status: response.status });
    }
    return response.json();
}

export async function listSavedThreads(slug: string): Promise<SavedThreadSummary[]> {
    const data = await requestJson(workspacePath(slug, '/assistant/threads'));
    return z.object({ threads: z.array(savedThreadSummarySchema) }).parse(data).threads;
}

export async function showSavedThread(slug: string, threadId: string): Promise<SavedThreadDetail> {
    const data = await requestJson(workspacePath(slug, `/assistant/threads/${encodeURIComponent(threadId)}`));
    return savedThreadDetailSchema.parse(data);
}

export async function renameSavedThread(slug: string, threadId: string, title: string): Promise<SavedThreadSummary> {
    const data = await requestJson(workspacePath(slug, `/assistant/threads/${encodeURIComponent(threadId)}`), {
        method: 'PATCH',
        body: JSON.stringify({ title }),
    });
    return z.object({ thread: savedThreadSummarySchema }).parse(data).thread;
}

/** False when the server has no such thread: chat and attachment threads are never saved there. */
export async function deleteSavedThread(slug: string, threadId: string): Promise<boolean> {
    try {
        const data = await requestJson(workspacePath(slug, `/assistant/threads/${encodeURIComponent(threadId)}`), {
            method: 'DELETE',
        });
        return z.object({ deleted: z.boolean() }).parse(data).deleted;
    } catch (error) {
        if (error instanceof Error && 'status' in error && error.status === 404) return false;
        throw new Error('Could not delete the saved thread. Try again.', { cause: error });
    }
}

export function hydrateSavedThread(localId: number, detail: SavedThreadDetail): Thread {
    return {
        id: localId,
        reference: detail.thread.id,
        customTitle: detail.thread.title,
        draft: '',
        items: [],
        images: [],
        queue: [],
        unread: false,
        messages: detail.turns.map((turn) => {
            const label = turn.operation ? `\`${turn.operation}\`` : 'Saved turn';
            const note = turn.scope_expired
                ? `${label} — scope expired. Ask again or re-run via Guided Chat to refresh verified Books figures.`
                : `${label} — saved metadata only (verified Books answer bodies are never cached).`;
            return {
                question: turn.question,
                context: [],
                imageCount: 0,
                text: note,
                elapsed: turn.elapsed_ms ?? undefined,
            };
        }),
    };
}

export async function listMemories(
    slug: string,
): Promise<{ memories: SavedMemory[]; preferences: MemoryPreferencesSnapshot }> {
    const data = await requestJson(workspacePath(slug, '/assistant/memories'));
    return z
        .object({
            memories: z.array(savedMemorySchema),
            preferences: memoryPreferencesSchema,
        })
        .parse(data);
}

export async function proposeMemory(
    slug: string,
    key: string,
    value: string,
    kind: 'preference' | 'note' = 'preference',
): Promise<MemoryProposal> {
    const data = await requestJson(workspacePath(slug, '/assistant/memories/propose'), {
        method: 'POST',
        body: JSON.stringify({ key, value, kind }),
    });
    return z.object({ proposal: memoryProposalSchema }).parse(data).proposal;
}

export async function approveMemory(slug: string, proposalId: string, nonce: string): Promise<SavedMemory> {
    const data = await requestJson(workspacePath(slug, '/assistant/memories/approve'), {
        method: 'POST',
        body: JSON.stringify({ proposal_id: proposalId, nonce }),
    });
    return z.object({ memory: savedMemorySchema }).parse(data).memory;
}

export async function dismissMemoryProposal(slug: string, proposalId: string): Promise<boolean> {
    const data = await requestJson(workspacePath(slug, '/assistant/memories/dismiss'), {
        method: 'POST',
        body: JSON.stringify({ proposal_id: proposalId }),
    });
    return z.object({ dismissed: z.boolean() }).parse(data).dismissed;
}

export async function updateMemory(slug: string, memoryId: string, value: string): Promise<SavedMemory> {
    const data = await requestJson(workspacePath(slug, `/assistant/memories/${encodeURIComponent(memoryId)}`), {
        method: 'PATCH',
        body: JSON.stringify({ value }),
    });
    return z.object({ memory: savedMemorySchema }).parse(data).memory;
}

export async function deleteMemory(slug: string, memoryId: string): Promise<boolean> {
    const data = await requestJson(workspacePath(slug, `/assistant/memories/${encodeURIComponent(memoryId)}`), {
        method: 'DELETE',
    });
    return z.object({ deleted: z.boolean() }).parse(data).deleted;
}

const backgroundRunStepSchema = z.object({
    index: z.number(),
    label: z.string(),
    operation: z.string(),
    status: z.enum(['pending', 'running', 'done', 'failed', 'cancelled', 'skipped']),
    elapsed_ms: z.number().optional(),
    reason: z.string().optional(),
});

const backgroundRunSchema = z.object({
    id: z.string().min(1),
    parent_thread_id: z.string().nullable().optional(),
    parent_turn_id: z.string().nullable().optional(),
    child_thread_id: z.string().nullable().optional(),
    kind: z.string(),
    title: z.string(),
    status: z.enum(['queued', 'running', 'completed', 'failed', 'cancelled']),
    params: z.record(z.string(), z.unknown()).default({}),
    steps: z.array(backgroundRunStepSchema).default([]),
    error: z.string().nullable().optional(),
    attempt_count: z.number().default(0),
    max_attempts: z.number().default(3),
    cancel_requested_at: z.string().nullable().optional(),
    started_at: z.string().nullable().optional(),
    finished_at: z.string().nullable().optional(),
    created_at: z.string(),
    updated_at: z.string(),
});

export type BackgroundRunStep = z.infer<typeof backgroundRunStepSchema>;
export type BackgroundRun = z.infer<typeof backgroundRunSchema>;

export async function listBackgroundRuns(slug: string): Promise<BackgroundRun[]> {
    const data = await requestJson(workspacePath(slug, '/assistant/runs'));
    return z.object({ runs: z.array(backgroundRunSchema) }).parse(data).runs;
}

export async function startBackgroundRun(
    slug: string,
    input: {
        kind: 'month_end_check';
        year: number;
        month: number;
        parent_thread_id?: string | null;
        parent_turn_id?: string | null;
    },
): Promise<BackgroundRun> {
    const data = await requestJson(workspacePath(slug, '/assistant/runs'), {
        method: 'POST',
        body: JSON.stringify(input),
    });
    return z.object({ run: backgroundRunSchema }).parse(data).run;
}

export async function cancelBackgroundRun(slug: string, runId: string): Promise<BackgroundRun> {
    const data = await requestJson(workspacePath(slug, `/assistant/runs/${encodeURIComponent(runId)}/cancel`), {
        method: 'POST',
    });
    return z.object({ run: backgroundRunSchema }).parse(data).run;
}

export const exceptionItemSchema = z.object({
    id: z.string().min(1),
    source_id: z.string().min(1),
    label: z.string(),
    detail: z.string(),
    date: z.string().nullable().optional(),
    amount: z.string().nullable().optional(),
    review_path: z.string().min(1),
});

export const exceptionGroupSchema = z.object({
    source_id: z.string().min(1),
    review_path: z.string().min(1),
    item_count: z.number().int().nonnegative(),
    items: z.array(exceptionItemSchema),
});

export const exceptionReportSchema = z.object({
    operation: z.enum([
        'exceptions.statement_lines',
        'exceptions.duplicates',
        'exceptions.staged_missing',
        'exceptions.stale_proposals',
    ]),
    title: z.string(),
    total_count: z.number().int().nonnegative(),
    truncated: z.boolean(),
    groups: z.array(exceptionGroupSchema),
});

export const exceptionsOverviewSchema = z.object({
    total_count: z.number().int().nonnegative(),
    reports: z.array(exceptionReportSchema),
});

export type ExceptionItem = z.infer<typeof exceptionItemSchema>;
export type ExceptionGroup = z.infer<typeof exceptionGroupSchema>;
export type ExceptionReport = z.infer<typeof exceptionReportSchema>;
export type ExceptionsOverview = z.infer<typeof exceptionsOverviewSchema>;

export async function fetchExceptionsOverview(slug: string): Promise<ExceptionsOverview> {
    const data = await requestJson(workspacePath(slug, '/assistant/exceptions'));
    return exceptionsOverviewSchema.parse(data);
}
