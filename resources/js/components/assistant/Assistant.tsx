import {
    useCallback,
    useEffect,
    useEffectEvent,
    useLayoutEffect,
    useMemo,
    useRef,
    useState,
    type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import {
    ArrowUp,
    AtSign,
    AudioLines,
    Bookmark,
    Check,
    ChevronDown,
    ChevronsUpDown,
    Command,
    Layers,
    ListTodo,
    LoaderCircle,
    Maximize2,
    Mic,
    Minimize2,
    MousePointer2,
    Paperclip,
    Pencil,
    Plus,
    ReceiptText,
    Search,
    Sparkles,
    Square,
    Table2,
    Trash2,
    X,
} from 'lucide-react';
import { useSidebar } from '@/components/SidebarContext';
import { canDraftJournals, workspacePath, type WorkspaceRole } from '@/types/books';
import { BooksCard, RememberCard, ReviewCard, WorkflowChecklist } from './Cards';
import {
    approveMemory,
    cancelBackgroundRun,
    deleteMemory,
    deleteSavedThread,
    dismissMemoryProposal,
    hydrateSavedThread,
    listBackgroundRuns,
    listMemories,
    listSavedThreads,
    proposeMemory,
    renameSavedThread,
    showSavedThread,
    startBackgroundRun,
    updateMemory,
    type BackgroundRun,
    type MemoryProposal,
    type SavedMemory,
    type SavedThreadSummary,
} from './persistence';
import { draftApproval } from './catalog';
import {
    changed,
    editableField,
    type AssistantCommand,
    type DraftEditor,
    type AssistantSource,
    type ContextItem,
} from './api';
import {
    calendarSchema,
    formatOperationHint,
    operationDraft,
    parseOperations,
    type Calendar,
    type TmpOperation,
} from './operations';
import { Guided } from './Guided';
import {
    cancelQuestion,
    cancelWorkflow,
    cardForMetric,
    expiredReview,
    metricTitle,
    previewDraftJournal,
    runExploratoryQuery,
    runnableOperations,
    type QueryPlanDimension,
    type QueryPlanMeasure,
} from './activity';
import { candidates } from './tokens';
import { QuestionPicker } from './QuestionPicker';
import {
    decide,
    ask,
    assistantBadgeSummary,
    canSend,
    cancelWorkflowTurn,
    chooseRead,
    chooseSource,
    enqueue,
    answerChoice,
    enqueueActivity,
    enqueueCardAction,
    finish,
    isCommand,
    newThread,
    questionLimit,
    readControl,
    reopenRead,
    respond,
    startWorkflow,
    stop,
    waitingForSource,
    type Thread,
} from './threads';
import { prepareImage, ReadAloud, Voice } from './Media';
import {
    loadVoicePreferences,
    saveVoicePreferences,
    speakFirstLine,
    stopAllSpeech,
    type VoicePreferences,
} from './speech';
import { HoverAttach } from './HoverAttach';
import { Markdown } from './Markdown';
import './assistant.css';

type Panel =
    | 'approval'
    | 'commands'
    | 'context'
    | 'inspect'
    | 'threads'
    | 'memory'
    | 'tasks'
    | 'query'
    | 'draft'
    | 'dictate'
    | 'live'
    | null;
type Update = (id: number, change: (thread: Thread) => Thread) => void;

function waitingForApproval(thread: Thread) {
    const turn = thread.queue[0];
    return !!turn?.review && !turn.response;
}

function Worker({ thread, slug, update }: { thread: Thread; slug: string; update: Update }) {
    const turn = thread.queue[0];
    const run = useEffectEvent(async (signal: AbortSignal) => {
        const result = await ask(slug, thread, signal).catch((error) => ({
            error: 'Connection lost. Try again.',
            retryable: !turn.review && error instanceof TypeError && !!(turn.activity || turn.request),
        }));
        if (!signal.aborted) update(thread.id, (t) => finish(t, turn, result));
    });
    useEffect(() => {
        if (!turn || turn.pending || waitingForSource(turn) || (turn.workflow && !turn.workflow.started)) return;
        if (turn.review && !turn.response) {
            const remaining = Date.parse(turn.review.expires_at) - Date.now();
            const timer = setTimeout(
                () => update(thread.id, (t) => finish(t, turn, { error: expiredReview })),
                remaining,
            );
            return () => clearTimeout(timer);
        }
        const controller = new AbortController();
        void run(controller.signal);
        return () => controller.abort();
    }, [turn, thread.id, update]);
    return null;
}

function Elapsed() {
    const [seconds, setSeconds] = useState(0);
    useEffect(() => {
        const start = Date.now();
        const timer = setInterval(() => setSeconds(Math.floor((Date.now() - start) / 1000)), 1000);
        return () => clearInterval(timer);
    }, []);
    return <span className="tabular-nums">{seconds}s</span>;
}

function Tool({
    name,
    children,
    onClick,
    disabled,
    className = '',
}: {
    name: string;
    children: ReactNode;
    onClick: () => void;
    disabled?: boolean;
    className?: string;
}) {
    return (
        <button
            type="button"
            title={name}
            aria-label={name}
            disabled={disabled}
            onClick={onClick}
            className={`ba-tool ${className}`}
        >
            {children}
        </button>
    );
}

function title(t: Thread) {
    return t.customTitle ?? t.messages[0]?.question ?? t.queue[0]?.question ?? `New thread`;
}

function Conversation({
    thread,
    slug,
    navigate,
    update,
    editor,
    catalog,
    composing,
    focus,
    voicePrefs,
}: {
    thread: Thread;
    slug: string;
    navigate: () => void;
    update: Update;
    editor?: DraftEditor;
    composing: boolean;
    focus: () => void;
    catalog: { operations: TmpOperation[]; runnable: string[]; calendar?: Calendar; loading: boolean };
    voicePrefs: VoicePreferences;
}) {
    const scroll = useRef<HTMLDivElement>(null);
    const [cancellingTurn, setCancellingTurn] = useState<string | null>(null);
    useLayoutEffect(() => {
        const log = scroll.current;
        if (!log) return;
        const review = log.querySelector('.ba-review');
        if (review) log.scrollTop += review.getBoundingClientRect().top - log.getBoundingClientRect().top - 8;
        else log.scrollTop = log.scrollHeight;
    }, [thread.id, thread.messages, thread.queue]);
    return (
        <div ref={scroll} className="ba-history" role="log" aria-label="Conversation">
            {!thread.messages.length && !thread.queue.length && (
                <div className="m-auto max-w-sm py-8 text-center">
                    <Sparkles className="mx-auto mb-3 text-violet-500" />
                    <h2 className="mb-1 text-lg font-semibold">What would you like to check?</h2>
                    <p>Use @ to choose what to share. Books asks before changing a draft and can’t post entries.</p>
                </div>
            )}
            {thread.messages.map((message, index) => {
                const control = !composing && readControl(thread, message, catalog.runnable);
                return (
                    <div key={index}>
                        <div className="ba-question">
                            {message.question}
                            <small className="block">
                                {[
                                    ...message.context.map((c) => c.label),
                                    ...(message.imageCount ? [`${message.imageCount} image(s)`] : []),
                                ].join(' · ')}
                            </small>
                        </div>
                        {message.source?.kind === 'attachment' && (
                            <small className="ba-note">Attachment only · Not verified by Books</small>
                        )}
                        {(message.activity || message.request) && (
                            <details className="ba-note">
                                <summary className="cursor-pointer">
                                    Books ·{' '}
                                    {message.error
                                        ? 'Not completed'
                                        : message.decision && !message.readings
                                          ? 'Denied'
                                          : message.decision
                                            ? 'Approved · Verified'
                                            : 'Verified'}
                                    {message.elapsed !== undefined ? ` · ${message.elapsed} ms` : ''}
                                </summary>
                                {message.activity?.draft.actions.map((action, i) => (
                                    <div key={i}>
                                        {i + 1}.{' '}
                                        {action.tags
                                            .map((t) => `${t.name.replaceAll('_', ' ')}: ${t.label}`)
                                            .join(' · ')}
                                    </div>
                                ))}
                                {message.request &&
                                    message.readings?.map((r) => (
                                        <div key={r.scope}>
                                            {metricTitle(r)} · {r.metrics.map((m) => `${m.from} – ${m.to}`).join(', ')}
                                        </div>
                                    ))}
                                {message.request && !message.readings && <span>No verified result.</span>}
                            </details>
                        )}
                        {message.workflow && <WorkflowChecklist workflow={message.workflow} />}
                        {message.error ? (
                            <p className="text-amber-700 dark:text-amber-300">{message.error}</p>
                        ) : message.queryResult ? (
                            <BooksCard
                                card={{ type: 'QueryResult', result: message.queryResult }}
                                source={{ slug, navigate }}
                                decide={() => {}}
                            />
                        ) : message.draftPreview ? (
                            <BooksCard
                                card={{ type: 'ApprovalPreview', preview: message.draftPreview }}
                                source={{ slug, navigate }}
                                decide={() => {}}
                            />
                        ) : message.readings ? (
                            message.readings.map((result, i) => (
                                <div key={result.scope} className="space-y-1">
                                    {message.readings!.length > 1 && <small>Action {i + 1}</small>}
                                    <BooksCard
                                        card={cardForMetric(result)}
                                        source={{ slug, navigate }}
                                        runnable={catalog.runnable}
                                        actionsDisabled={thread.queue.length > 0}
                                        onAction={(target, action) =>
                                            update(thread.id, (t) => enqueueCardAction(t, target, action))
                                        }
                                        decide={() => {}}
                                    />
                                </div>
                            ))
                        ) : message.workflow ? null : (
                            <div className="space-y-2">
                                {message.text && <Markdown text={message.text} slug={slug} navigate={navigate} />}
                                {message.decision ? (
                                    <p className="ba-note" role="status">
                                        {message.decision}
                                    </p>
                                ) : (
                                    message.card && (
                                        <BooksCard
                                            card={message.card}
                                            snapshots={message.context}
                                            approval={draftApproval(
                                                message.card,
                                                message.context,
                                                message.revisions,
                                                editor,
                                            )}
                                            decide={(result, answer) =>
                                                update(thread.id, (t) => decide(t, index, result, answer))
                                            }
                                        />
                                    )
                                )}
                                <div className="flex flex-wrap items-center gap-3 text-xs text-slate-500 dark:text-slate-400">
                                    {message.model}
                                    {message.text && <ReadAloud text={message.text} voicePrefs={voicePrefs} />}
                                </div>
                            </div>
                        )}
                        {control && (
                            <button
                                className="ba-expand"
                                onClick={() => {
                                    const turn = crypto.randomUUID();
                                    update(thread.id, (t) => reopenRead(t, message, catalog.runnable, turn));
                                    focus();
                                }}
                            >
                                {control}
                            </button>
                        )}
                    </div>
                );
            })}
            {thread.queue.map((turn, index) => (
                <div key={turn.request?.turn ?? index}>
                    <div className="ba-question">
                        {turn.question}
                        <small className="block">
                            {index ? (
                                'Queued'
                            ) : turn.review ? (
                                turn.response ? (
                                    'Confirming decision…'
                                ) : (
                                    'Waiting for approval'
                                )
                            ) : turn.workflow ? (
                                turn.workflow.started ? (
                                    <>
                                        Running plan · <Elapsed />
                                    </>
                                ) : (
                                    'Plan ready'
                                )
                            ) : turn.pending || waitingForSource(turn) ? (
                                'Waiting for your choice'
                            ) : turn.activity || turn.request ? (
                                <>
                                    Reading Books · <Elapsed />
                                </>
                            ) : (
                                'Working…'
                            )}
                        </small>
                    </div>
                    {index === 0 && turn.workflow && (
                        <WorkflowChecklist
                            workflow={{
                                status: turn.workflow.started ? 'running' : 'pending',
                                steps: turn.workflow.steps.map((step, i) => ({
                                    index: i,
                                    operation: step.operation,
                                    label: step.label,
                                    detail: step.detail,
                                    status: turn.workflow?.started ? 'running' : 'pending',
                                })),
                            }}
                            cancelling={cancellingTurn === turn.workflow.turn}
                            onStart={
                                !turn.workflow.started
                                    ? () => update(thread.id, (t) => startWorkflow(t, turn))
                                    : undefined
                            }
                            onCancel={() => {
                                if (turn.workflow?.started) {
                                    setCancellingTurn(turn.workflow.turn);
                                    cancelWorkflow(slug, turn.workflow);
                                } else {
                                    update(thread.id, (t) => cancelWorkflowTurn(t, turn));
                                }
                            }}
                        />
                    )}
                    {index === 0 && waitingForSource(turn) && (
                        <section className="ba-guided ba-answer" aria-label="Choose a source">
                            <div className="flex items-center justify-between">
                                <strong>
                                    {turn.source?.kind === 'books'
                                        ? 'Which activity should Books check?'
                                        : 'Which source should I use?'}
                                </strong>
                                <button
                                    onClick={() => update(thread.id, (t) => finish(t, turn, { error: 'Dismissed' }))}
                                >
                                    Dismiss
                                </button>
                            </div>
                            {turn.source?.kind === 'choose' && (
                                <small>Need both? Ask about the attachment and Books separately.</small>
                            )}
                            {turn.source?.kind === 'choose' && (
                                <button
                                    className="text-left"
                                    onClick={() => update(thread.id, (t) => chooseSource(t, turn, 'attachment'))}
                                >
                                    <Paperclip size={16} aria-hidden />
                                    <span>
                                        Read attachment only
                                        <small className="block">Send to AI without checking Books.</small>
                                    </span>
                                </button>
                            )}
                            {catalog.loading ? (
                                <small role="status">Loading activities…</small>
                            ) : !catalog.runnable.length ? (
                                <small>Books activity isn’t available here.</small>
                            ) : turn.source?.kind === 'choose' ? (
                                <button
                                    className="text-left"
                                    onClick={() => update(thread.id, (t) => chooseSource(t, turn, 'books'))}
                                >
                                    <Layers size={16} aria-hidden />
                                    <span>
                                        Check Books
                                        <small className="block">Choose activity and dates. No attachment sent.</small>
                                    </span>
                                </button>
                            ) : (
                                catalog.operations
                                    .filter((op) => catalog.runnable.includes(op.id) && op.id !== 'codemode.query')
                                    .map((op) => (
                                        <button
                                            key={op.id}
                                            onClick={() =>
                                                update(thread.id, (t) => chooseRead(t, turn, op.id, catalog.runnable))
                                            }
                                        >
                                            {op.label}
                                        </button>
                                    ))
                            )}
                        </section>
                    )}
                    {turn.review && !turn.response && (
                        <ReviewCard
                            review={turn.review}
                            respond={(response) => update(thread.id, (t) => respond(t, turn, response))}
                            dismiss={() => {
                                const request = turn.request ?? turn.activity;
                                if (request) cancelQuestion(slug, request);
                                update(thread.id, (t) => finish(t, turn, { error: 'Dismissed without approval.' }));
                            }}
                        />
                    )}
                    {turn.pending && turn.request && (
                        <QuestionPicker
                            key={'draft' in turn.pending ? turn.pending.draft : turn.request.turn}
                            {...catalog}
                            slug={slug}
                            choice={turn.pending}
                            answer={(value) => update(thread.id, (t) => answerChoice(t, turn, value))}
                            dismiss={() => {
                                if (turn.request) cancelQuestion(slug, turn.request, turn.pending);
                                update(thread.id, (t) => finish(t, turn, { error: 'Dismissed' }));
                            }}
                        />
                    )}
                </div>
            ))}
        </div>
    );
}

interface Props {
    sources: AssistantSource[];
    slug: string;
    role: WorkspaceRole;
    slot: HTMLDivElement | null;
}

export function Assistant({ sources, slug, role, slot }: Props) {
    const { collapsed } = useSidebar();
    const available = useMemo(() => {
        const items = new Map<string, ContextItem>();
        for (const { items: entries, editor } of sources) {
            for (const item of entries ?? []) {
                items.set(item.id, editableField(item) ? { ...item, revision: editor?.revision } : item);
            }
        }
        return items;
    }, [sources]);
    const [threads, setThreads] = useState(() => [newThread(1)]);
    const next = useRef(2);
    const [selected, select] = useState(1);
    const thread = threads.find((t) => t.id === selected)!;
    const update = useCallback<Update>(
        (id, change) => setThreads((all) => all.map((t) => (t.id === id ? change(t) : t))),
        [],
    );
    const editor = sources.find((s) => s.editor)?.editor;
    const [pending, setPending] = useState<AssistantCommand>();
    const [operations, setOperations] = useState<TmpOperation[]>([]);
    const [runnable, setRunnable] = useState<string[]>([]);
    const [calendar, setCalendar] = useState<Calendar>();
    const [loadingOperations, setLoadingOperations] = useState(false);
    const guided = thread.draft.trimStart().startsWith('!');
    const view = sources.find((s) => s.view)?.view;
    const shortcut = sources.find((s) => s.shortcut)?.shortcut;
    const [island, setIsland] = useState(false);
    const launcher = useRef<HTMLButtonElement>(null);
    const previousFocus = useRef<HTMLElement | null>(null);
    const [palette, setPalette] = useState(false);
    const [reading, setReading] = useState<'mini' | 'expanded' | 'full'>('mini');
    const [panel, setPanel] = useState<Panel>(null);
    const [inspected, inspect] = useState('');
    const [filter, setFilter] = useState('');
    const [cursor, setCursor] = useState(0);
    const [picking, setPicking] = useState(false);
    const [error, setError] = useState('');
    const [uploading, setUploading] = useState(false);
    const [savedThreads, setSavedThreads] = useState<SavedThreadSummary[]>([]);
    const [renamingId, setRenamingId] = useState<string | null>(null);
    const [renameDraft, setRenameDraft] = useState('');
    const [memories, setMemories] = useState<SavedMemory[]>([]);
    const [pendingMemory, setPendingMemory] = useState<MemoryProposal | null>(null);
    const [memoryKey, setMemoryKey] = useState('');
    const [memoryValue, setMemoryValue] = useState('');
    const [memoryKind, setMemoryKind] = useState<'preference' | 'note'>('preference');
    const [memoryBusy, setMemoryBusy] = useState(false);
    const [editingMemoryId, setEditingMemoryId] = useState<string | null>(null);
    const [editingMemoryValue, setEditingMemoryValue] = useState('');
    const [backgroundRuns, setBackgroundRuns] = useState<BackgroundRun[]>([]);
    const [seenRuns, setSeenRuns] = useState<Record<string, boolean>>({});
    const [runYear, setRunYear] = useState(2026);
    const [runMonth, setRunMonth] = useState(12);
    const [runBusy, setRunBusy] = useState(false);
    const lastSlug = useRef(slug);
    const input = useRef<HTMLTextAreaElement>(null);
    const file = useRef<HTMLInputElement>(null);
    const search = useRef<HTMLInputElement>(null);
    const dialog = useRef<HTMLDialogElement>(null);
    const box = useRef<HTMLElement>(null);
    const full = reading === 'full';
    const scrollRegion = sources.find((source) => source.scrollRegion)?.scrollRegion;
    const [tooShort, setTooShort] = useState(false);
    const modal = palette || full || (island && tooShort && !picking);
    const visible = island || modal;
    const expanded = reading !== 'mini';
    const running = threads.filter((t) => t.queue.length && !waitingForApproval(t)).length;
    const ready = threads.filter((t) => t.unread || waitingForApproval(t)).length;
    const bgRunning = backgroundRuns.filter((r) => r.status === 'queued' || r.status === 'running').length;
    const bgReady = backgroundRuns.filter(
        (r) => r.status === 'completed' && !!r.child_thread_id && !seenRuns[r.id],
    ).length;
    const monthEndAvailable =
        !loadingOperations &&
        ['reports.profit_and_loss', 'ledger.largest_expense', 'ledger.largest_journal'].every((op) =>
            runnable.includes(op),
        );
    const codemodeQueryAvailable = !loadingOperations && runnable.includes('codemode.query');
    const draftJournalAvailable = canDraftJournals(role);
    const [queryMeasure, setQueryMeasure] = useState<QueryPlanMeasure>('total_debit');
    const [queryGroupBy, setQueryGroupBy] = useState<QueryPlanDimension>('account_type');
    const [queryFrom, setQueryFrom] = useState('2026-12-01');
    const [queryTo, setQueryTo] = useState('2026-12-31');
    const [queryExcludeReversals, setQueryExcludeReversals] = useState(true);
    const [queryBusy, setQueryBusy] = useState(false);

    const [draftAccountsSlug, setDraftAccountsSlug] = useState<string | null>(null);
    const [draftAccountQuery, setDraftAccountQuery] = useState('');
    const [draftAccounts, setDraftAccounts] = useState<Array<{ value: string; label: string; detail: string }>>([]);
    const [draftKnownAccounts, setDraftKnownAccounts] = useState<
        Record<string, { value: string; label: string; detail: string }>
    >({});
    const [draftDate, setDraftDate] = useState('2026-12-20');
    const [draftDescription, setDraftDescription] = useState('Accrue December office utilities');
    const [draftDebitAccount, setDraftDebitAccount] = useState('');
    const [draftCreditAccount, setDraftCreditAccount] = useState('');
    const [draftAmount, setDraftAmount] = useState('1250.50');
    const [draftBusy, setDraftBusy] = useState(false);

    useEffect(() => {
        if (panel !== 'draft') return;
        const controller = new AbortController();
        const slugChanged = draftAccountsSlug !== slug;
        const query = slugChanged ? '' : draftAccountQuery.trim();
        if (slugChanged) setDraftAccountQuery('');
        void candidates(
            {
                slug,
                operation: 'ledger.account_activity',
                field: {
                    name: 'account',
                    description: 'Account',
                    kind: 'account',
                    resolver: 'books:accounts',
                    required: true,
                },
            },
            query,
            controller.signal,
        )
            .then((items) => {
                if (controller.signal.aborted) return;
                const active = items.filter((item) => !item.detail.split(' · ').includes('Inactive'));
                setDraftAccountsSlug(slug);
                setDraftAccounts(active);
                setDraftKnownAccounts((prev) => {
                    const next = slugChanged ? {} : { ...prev };
                    for (const item of active) next[item.value] = item;
                    return next;
                });
                if (slugChanged) {
                    setDraftDebitAccount(active[0]?.value ?? '');
                    setDraftCreditAccount(active[1]?.value ?? '');
                } else {
                    setDraftDebitAccount((prev) => prev || (active[0]?.value ?? ''));
                    setDraftCreditAccount((prev) => prev || (active[1]?.value ?? ''));
                }
            })
            .catch(() => {});
        return () => controller.abort();
    }, [panel, slug, draftAccountsSlug, draftAccountQuery]);

    const draftAccountOptions = useMemo(() => {
        const seen = new Set<string>();
        const list: Array<{ value: string; label: string; detail: string }> = [];
        for (const id of [draftDebitAccount, draftCreditAccount]) {
            const known = id ? draftKnownAccounts[id] : undefined;
            if (known && !seen.has(known.value)) {
                seen.add(known.value);
                list.push(known);
            }
        }
        for (const item of draftAccounts) {
            if (!seen.has(item.value)) {
                seen.add(item.value);
                list.push(item);
            }
        }
        return list;
    }, [draftAccounts, draftKnownAccounts, draftDebitAccount, draftCreditAccount]);

    async function submitDraftJournalPreview() {
        if (draftBusy || thread.queue.length > 0 || !draftDebitAccount || !draftCreditAccount) return;
        setDraftBusy(true);
        const threadRef = thread.reference ?? crypto.randomUUID();
        const label = `Draft journal preview · ${draftDescription.trim() || 'Untitled'} (${draftDate}, ${draftAmount})`;
        const controller = new AbortController();
        try {
            const outcome = await previewDraftJournal(
                slug,
                {
                    entry_date: draftDate,
                    description: draftDescription.trim(),
                    lines: [
                        { account_id: draftDebitAccount, debit: draftAmount.trim(), credit: '0.00' },
                        { account_id: draftCreditAccount, debit: '0.00', credit: draftAmount.trim() },
                    ],
                },
                controller.signal,
            );
            update(selected, (t) => ({
                ...t,
                reference: threadRef,
                messages: [
                    ...t.messages,
                    {
                        question: label,
                        context: [],
                        imageCount: 0,
                        draftPreview: outcome.preview,
                        error: outcome.error,
                    },
                ],
                unread: false,
            }));
            open(null);
            if (!expanded) setReading('expanded');
        } finally {
            setDraftBusy(false);
        }
    }

    async function submitExploratoryQuery() {
        if (queryBusy || thread.queue.length > 0 || !codemodeQueryAvailable) return;
        setQueryBusy(true);
        const threadRef = thread.reference ?? crypto.randomUUID();
        const turnId = crypto.randomUUID();
        const label = `Exploratory query · ${queryMeasure.replace('_', ' ')} by ${queryGroupBy.replace('_', ' ')} (${queryFrom} to ${queryTo})`;
        const controller = new AbortController();
        try {
            const outcome = await runExploratoryQuery(
                slug,
                {
                    thread: threadRef,
                    turn: turnId,
                    from: queryFrom,
                    to: queryTo,
                    measure: queryMeasure,
                    groupBy: [queryGroupBy],
                    excludeReversals: queryExcludeReversals,
                },
                controller.signal,
            );
            update(selected, (t) => ({
                ...t,
                reference: threadRef,
                messages: [
                    ...t.messages,
                    {
                        question: label,
                        context: [],
                        imageCount: 0,
                        queryResult: outcome.queryResult,
                        elapsed: outcome.elapsed,
                        error: outcome.error,
                    },
                ],
                unread: false,
            }));
            open(null);
            if (!expanded) setReading('expanded');
        } finally {
            setQueryBusy(false);
        }
    }
    const totalRunning = running + bgRunning;
    const totalReady = ready + bgReady;
    const navbarBadge = assistantBadgeSummary(totalRunning, totalReady);
    const busy = thread.queue.length > 0;
    const stale = thread.items.find((item) => changed(item, available.get(item.id)));
    const picked = thread.items.find((item) => item.id === inspected);
    const latest = available.get(inspected);
    const lastError = thread.messages.at(-1)?.error;

    useLayoutEffect(() => {
        if (!expanded) input.current?.scrollTo(0, 0);
    }, [expanded, selected]);

    const refreshSavedThreads = useCallback(async () => {
        try {
            setSavedThreads(await listSavedThreads(slug));
        } catch {
            // Keep local thread list usable if server history is temporarily unavailable.
        }
    }, [slug]);

    const refreshMemories = useCallback(async () => {
        try {
            const data = await listMemories(slug);
            setMemories(data.memories);
        } catch {
            // Non-blocking: panel still renders any current state.
        }
    }, [slug]);

    const refreshBackgroundRuns = useCallback(async () => {
        try {
            setBackgroundRuns(await listBackgroundRuns(slug));
        } catch {
            // Keep current list if server is temporarily unreachable.
        }
    }, [slug]);

    // Isolate thread, memory, and background task state across workspace switches.
    useEffect(() => {
        if (lastSlug.current !== slug) {
            lastSlug.current = slug;
            const fresh = newThread(next.current++);
            setThreads([fresh]);
            select(fresh.id);
            setSavedThreads([]);
            setMemories([]);
            setBackgroundRuns([]);
            setSeenRuns({});
            setPendingMemory(null);
            setRenamingId(null);
            setEditingMemoryId(null);
            setPanel(null);
        }
        void refreshSavedThreads();
        void refreshMemories();
        void refreshBackgroundRuns();
    }, [slug, refreshSavedThreads, refreshMemories, refreshBackgroundRuns]);

    useEffect(() => {
        if (panel === 'threads') void refreshSavedThreads();
        if (panel === 'memory') void refreshMemories();
        if (panel === 'tasks') {
            void refreshBackgroundRuns();
            void refreshSavedThreads();
        }
    }, [panel, refreshSavedThreads, refreshMemories, refreshBackgroundRuns]);

    // Poll while any background run is queued or running so status updates survive navigation.
    useEffect(() => {
        if (bgRunning === 0) return;
        const timer = window.setInterval(() => {
            void refreshBackgroundRuns();
        }, 3000);
        return () => window.clearInterval(timer);
    }, [bgRunning, refreshBackgroundRuns]);

    function open(value: Panel) {
        setTooShort(false);
        if (value !== 'approval') setPending(undefined);
        setPanel(value);
        setFilter('');
        setCursor(0);
        setError('');
        setPicking(false);
    }

    function captureFocus() {
        const active = document.activeElement;
        if (box.current?.contains(active)) return;
        if (active instanceof HTMLElement && active !== document.body && active !== document.documentElement) {
            previousFocus.current = active;
        } else {
            previousFocus.current = null;
        }
    }

    function close() {
        const wasVisible = island || palette;
        dialog.current?.close();
        setIsland(false);
        setPalette(false);
        setReading('mini');
        open(null);
        if (wasVisible) {
            requestAnimationFrame(() => {
                const target = previousFocus.current;
                previousFocus.current = null;
                if (target && target.isConnected) target.focus();
                else launcher.current?.focus();
            });
        }
    }

    function commands() {
        captureFocus();
        setPalette(true);
        setReading('mini');
        open('commands');
    }

    function focus() {
        requestAnimationFrame(() => input.current?.focus());
    }

    function activate(id: number) {
        select(id);
        open(null);
        focus();
    }

    function addThread() {
        const id = next.current++;
        setThreads((all) => [...all, newThread(id)]);
        activate(id);
    }

    function stopThread(t: Thread) {
        stopAllSpeech();
        const active = t.queue[0];
        if (active?.workflow) {
            if (active.workflow.started) cancelWorkflow(slug, active.workflow);
            update(t.id, (curr) => ({ ...cancelWorkflowTurn(curr, active), queue: [] }));
            return;
        }
        const request = active?.request ?? active?.activity;
        if (request) cancelQuestion(slug, request, active.pending);
        update(t.id, stop);
    }
    function removeThread(id: number) {
        const removed = threads.find((t) => t.id === id);
        if (removed) stopThread(removed);
        if (removed?.reference) {
            const refId = removed.reference;
            void deleteSavedThread(slug, refId)
                .then(() => setSavedThreads((all) => all.filter((s) => s.id !== refId)))
                .catch(() => {});
        }
        const others = threads.filter((t) => t.id !== id);
        if (!others.length) others.push(newThread(next.current++));
        setThreads(others);
        if (id === selected) activate(others[0].id);
    }

    async function launchMonthEndRun() {
        if (runBusy || !monthEndAvailable) return;
        setRunBusy(true);
        setError('');
        try {
            let latestSaved = savedThreads;
            if (!latestSaved.some((st) => st.id === thread.reference)) {
                try {
                    latestSaved = await listSavedThreads(slug);
                    setSavedThreads(latestSaved);
                } catch {
                    // Fall back to cached savedThreads if refresh fails.
                }
            }
            const parentSaved = latestSaved.some((st) => st.id === thread.reference) ? thread.reference : null;
            const created = await startBackgroundRun(slug, {
                kind: 'month_end_check',
                year: runYear,
                month: runMonth,
                parent_thread_id: parentSaved,
            });
            setBackgroundRuns((all) => [created, ...all.filter((r) => r.id !== created.id)]);
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Failed to start background task');
        } finally {
            setRunBusy(false);
        }
    }

    async function stopBackgroundRun(runId: string) {
        try {
            const updated = await cancelBackgroundRun(slug, runId);
            setBackgroundRuns((all) => all.map((r) => (r.id === updated.id ? updated : r)));
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Failed to cancel background task');
        }
    }

    async function openChildThreadFromRun(run: BackgroundRun) {
        if (!run.child_thread_id) return;
        setSeenRuns((prev) => ({ ...prev, [run.id]: true }));
        await openSavedThread(run.child_thread_id);
        void refreshSavedThreads();
    }

    async function openSavedThread(serverId: string) {
        const existing = threads.find((t) => t.reference === serverId);
        if (existing) {
            activate(existing.id);
            return;
        }
        try {
            const detail = await showSavedThread(slug, serverId);
            const id = next.current++;
            const hydrated = hydrateSavedThread(id, detail);
            setThreads((all) => [...all, hydrated]);
            setReading('expanded');
            activate(id);
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Could not load saved thread.');
        }
    }

    async function saveThreadRename(serverId: string) {
        const trimmed = renameDraft.trim();
        if (!trimmed) return;
        try {
            const updated = await renameSavedThread(slug, serverId, trimmed);
            setSavedThreads((all) => all.map((s) => (s.id === serverId ? updated : s)));
            setThreads((all) => all.map((t) => (t.reference === serverId ? { ...t, customTitle: updated.title } : t)));
            setRenamingId(null);
            setRenameDraft('');
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Could not rename thread.');
        }
    }

    async function removeSavedThread(serverId: string) {
        try {
            await deleteSavedThread(slug, serverId);
            setSavedThreads((all) => all.filter((s) => s.id !== serverId));
            const local = threads.find((t) => t.reference === serverId);
            if (local) {
                const others = threads.filter((t) => t.id !== local.id);
                if (!others.length) others.push(newThread(next.current++));
                setThreads(others);
                if (local.id === selected) select(others[0].id);
            }
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Could not delete thread.');
        }
    }

    async function submitMemoryProposal() {
        const key = memoryKey.trim();
        const value = memoryValue.trim();
        if (!key || !value) return;
        setMemoryBusy(true);
        setError('');
        try {
            const proposal = await proposeMemory(slug, key, value, memoryKind);
            setPendingMemory(proposal);
            setMemoryKey('');
            setMemoryValue('');
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Could not propose memory.');
        } finally {
            setMemoryBusy(false);
        }
    }

    async function confirmMemoryProposal() {
        if (!pendingMemory) return;
        setMemoryBusy(true);
        setError('');
        try {
            const saved = await approveMemory(slug, pendingMemory.proposal_id, pendingMemory.nonce);
            setMemories((all) => [saved, ...all.filter((m) => m.id !== saved.id)]);
            setPendingMemory(null);
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Could not save memory.');
        } finally {
            setMemoryBusy(false);
        }
    }

    async function cancelMemoryProposal() {
        if (!pendingMemory) return;
        const id = pendingMemory.proposal_id;
        setPendingMemory(null);
        try {
            await dismissMemoryProposal(slug, id);
        } catch {
            // Best-effort server discard; nothing was persisted.
        }
    }

    async function saveMemoryEdit(memoryId: string) {
        const trimmed = editingMemoryValue.trim();
        if (!trimmed) return;
        setMemoryBusy(true);
        setError('');
        try {
            const updated = await updateMemory(slug, memoryId, trimmed);
            setMemories((all) => all.map((m) => (m.id === memoryId ? updated : m)));
            setEditingMemoryId(null);
            setEditingMemoryValue('');
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Could not update memory.');
        } finally {
            setMemoryBusy(false);
        }
    }

    async function removeMemory(memoryId: string) {
        setMemoryBusy(true);
        setError('');
        try {
            await deleteMemory(slug, memoryId);
            setMemories((all) => all.filter((m) => m.id !== memoryId));
        } catch (err) {
            setError(err instanceof Error ? err.message : 'Could not delete memory.');
        } finally {
            setMemoryBusy(false);
        }
    }

    function attach(item: ContextItem) {
        if (!modal) setIsland(true);
        open(null);
        if (thread.items.some((entry) => entry.id === item.id)) {
            inspect(item.id);
            open('inspect');
        } else if (thread.items.length >= 12) {
            setError('Attach up to 12 items at a time.');
        } else {
            update(selected, (t) => ({ ...t, items: [...t.items, { ...item, data: { ...item.data } }] }));
            focus();
        }
    }

    function replace(id: string, item?: ContextItem) {
        update(selected, (t) => ({
            ...t,
            items: t.items.flatMap((entry) => (entry.id !== id ? [entry] : item ? [item] : [])),
        }));
        open(null);
    }

    const [voicePrefs, setVoicePrefs] = useState<VoicePreferences>(() => loadVoicePreferences());
    const lastSpokenRef = useRef<string>('');

    function updateVoicePrefs(nextPrefs: VoicePreferences) {
        setVoicePrefs(nextPrefs);
        saveVoicePreferences(nextPrefs);
    }

    function sendSpoken(words: string): boolean {
        stopAllSpeech();
        const cleaned = words.trim();
        if (!cleaned || isCommand(cleaned) || uploading || queryBusy) return false;
        if (stale) {
            update(selected, (t) => ({ ...t, draft: t.draft.trim() ? t.draft : cleaned }));
            inspect(stale.id);
            open('inspect');
            return false;
        }
        if (!canSend(cleaned)) return false;
        const ids = { thread: crypto.randomUUID(), turn: crypto.randomUUID() };
        update(selected, (t) => {
            const next = enqueue({ ...t, draft: cleaned }, available, view, ids);
            return { ...next, draft: t.draft };
        });
        if (!expanded) setReading('expanded');
        return true;
    }

    function send() {
        stopAllSpeech();
        if (isCommand(thread.draft)) return;
        if (stale) {
            inspect(stale.id);
            open('inspect');
            return;
        }
        if (!canSend(thread.draft) || uploading || queryBusy) return;
        const ids = { thread: crypto.randomUUID(), turn: crypto.randomUUID() };
        update(selected, (t) => enqueue(t, available, view, ids));
        if (!expanded) setReading('expanded');
        open(null);
        focus();
    }

    async function upload(files: File[]) {
        if (!files.length || uploading) return;
        open(null);
        if (files.length + thread.images.length > 4) return setError('Attach up to four images.');
        setUploading(true);
        try {
            const images = await Promise.all(files.map(prepareImage));
            if ([...thread.images, ...images].join('').length > 1_500_000)
                return setError('Images too large. Try fewer or smaller images.');
            update(selected, (t) => ({ ...t, images: [...t.images, ...images] }));
        } catch {
            setError('Choose a readable PNG or JPEG up to 12 MB.');
        } finally {
            setUploading(false);
        }
    }

    useEffect(() => {
        if (!visible) stopAllSpeech();
    }, [visible]);

    useEffect(() => {
        if (!visible || (!voicePrefs.autoReadAloud && panel !== 'live')) return;
        const last = thread.messages[thread.messages.length - 1];
        if (!last || last.error || thread.queue.length > 0) return;
        const reading = last.readings?.[0];
        const firstMetric = reading?.metrics[0];
        let readingSummary = '';
        if (reading) {
            const title = metricTitle(reading);
            if (firstMetric && 'net' in firstMetric && firstMetric.net) {
                readingSummary = `${title}: ${reading.currency} ${firstMetric.net}`;
            } else if (firstMetric && 'delta' in firstMetric && firstMetric.delta) {
                readingSummary = `${title}: ${reading.currency} ${firstMetric.delta}`;
            } else if (firstMetric && 'total' in firstMetric && firstMetric.total) {
                readingSummary = `${title}: ${reading.currency} ${firstMetric.total}`;
            } else if (firstMetric && 'amount' in firstMetric && firstMetric.amount) {
                readingSummary = `${title}: ${reading.currency} ${firstMetric.amount}`;
            } else if (
                firstMetric &&
                'items' in firstMetric &&
                Array.isArray(firstMetric.items) &&
                firstMetric.items[0]
            ) {
                const top = firstMetric.items[0] as { label?: string; amount?: string };
                readingSummary =
                    top.label && top.amount ? `${title}: ${top.label} (${reading.currency} ${top.amount})` : title;
            } else {
                readingSummary = title;
            }
        }
        const spokenSource = last.text?.trim() || readingSummary;
        if (!spokenSource) return;
        const key = `${thread.id}:${thread.messages.length}:${spokenSource}`;
        if (lastSpokenRef.current === key) return;
        lastSpokenRef.current = key;
        const handle = speakFirstLine(spokenSource, voicePrefs);
        return () => handle.stop();
    }, [visible, voicePrefs, panel, thread.id, thread.messages, thread.queue.length]);

    useEffect(() => {
        if (visible && expanded && thread.unread) update(selected, (t) => ({ ...t, unread: false }));
    }, [visible, expanded, thread.unread, selected, update]);

    useLayoutEffect(() => {
        const element = dialog.current;
        if (!element) return;
        if (!element.open || element.matches(':modal') !== modal) {
            const focused = document.activeElement;
            element.close();
            if (modal) element.showModal();
            else element.show();
            if (focused instanceof HTMLElement && element.contains(focused)) focused.focus();
        }
        if (panel === 'context' || panel === 'commands') search.current?.focus();
    }, [visible, modal, panel, palette]);

    useLayoutEffect(() => {
        setTooShort(false);
    }, [scrollRegion]);

    useEffect(() => {
        if (!tooShort) return;
        const retryInline = () => setTooShort(false);
        window.addEventListener('resize', retryInline);
        return () => window.removeEventListener('resize', retryInline);
    }, [tooShort]);

    useLayoutEffect(() => {
        const root = document.documentElement;
        const assistant = box.current;
        if (modal || !visible || !assistant) return;
        const rows = scrollRegion?.current;
        const measure = () => {
            const clearance = Math.ceil(window.innerHeight - assistant.getBoundingClientRect().top) + 8;
            root.style.setProperty('--assistant-space', `${clearance}px`);
            // Keep at least one mobile transaction visible, or switch to a dismissible dialog.
            if (rows && rows.clientHeight < 96) setTooShort(true);
        };
        let frame = 0;
        const resize = new ResizeObserver(() => {
            cancelAnimationFrame(frame);
            frame = requestAnimationFrame(measure);
        });
        measure();
        resize.observe(assistant);
        if (rows) resize.observe(rows);
        window.addEventListener('resize', measure);
        return () => {
            cancelAnimationFrame(frame);
            window.removeEventListener('resize', measure);
            resize.disconnect();
            root.style.removeProperty('--assistant-space');
        };
    }, [visible, modal, scrollRegion]);

    const keyDown = useEffectEvent((event: KeyboardEvent) => {
        if (event.key === 'Escape' && event.target instanceof Element && event.target.closest('.ba-guided')) return;
        if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'k') {
            event.preventDefault();
            event.stopPropagation();
            if (palette) close();
            else commands();
        } else if (event.key === 'Escape' && (modal || picking || box.current?.contains(event.target as Node))) {
            event.preventDefault();
            event.stopPropagation();
            if (panel && !tooShort && !(palette && panel === 'commands')) open(null);
            else close();
        }
    });
    const pick = useEffectEvent((event: MouseEvent) => {
        if (modal || !(event.target instanceof Element)) return;
        const target = event.target.closest<HTMLElement>('[data-assistant]');
        const item = available.get(target?.dataset.assistant ?? '');
        if (item && (event.metaKey || event.ctrlKey || picking)) {
            event.preventDefault();
            event.stopPropagation();
            if (event.type === 'click') attach(item);
        }
    });
    useEffect(() => {
        const key = (event: KeyboardEvent) => keyDown(event);
        const click = (event: MouseEvent) => pick(event);
        window.addEventListener('keydown', key, true);
        window.addEventListener('mousedown', click, true);
        window.addEventListener('click', click, true);
        return () => {
            window.removeEventListener('keydown', key, true);
            window.removeEventListener('mousedown', click, true);
            window.removeEventListener('click', click, true);
        };
    }, []);
    useLayoutEffect(() => {
        setOperations([]);
        setRunnable([]);
        setCalendar(undefined);
        if (!visible) return;
        setLoadingOperations(true);
        const controller = new AbortController();
        const catalog = (suffix: string) =>
            fetch(workspacePath(slug, `/assistant/operations${suffix}`), {
                headers: { Accept: 'application/json' },
                cache: 'no-store',
                signal: controller.signal,
            }).then((response) => (response.ok ? response.json() : null));
        Promise.all([catalog(''), catalog('?version=2').catch(() => null)])
            .then(([payload, release]) => {
                if (!controller.signal.aborted) {
                    const clock = calendarSchema.safeParse(payload?.calendar);
                    if (clock.success) {
                        setCalendar(clock.data);
                        const previews = parseOperations(payload);
                        setOperations(previews);
                        setRunnable(runnableOperations(release, previews));
                    }
                }
            })
            .catch(() => {
                if (!controller.signal.aborted) setOperations([]);
            })
            .finally(() => {
                if (!controller.signal.aborted) setLoadingOperations(false);
            });
        return () => controller.abort();
    }, [slug, role, visible]);

    useEffect(() => {
        document.body.classList.toggle('ba-picking', picking);
        return () => document.body.classList.remove('ba-picking');
    }, [picking]);

    const options = (
        panel === 'context'
            ? Array.from(available.values(), (item) => ({
                  label: item.label,
                  hint: `${item.kind} · ${item.hint ?? Object.values(item.data).join(' · ')}`,
                  run: () => attach(item),
              }))
            : [
                  ...sources.flatMap((source) =>
                      (source.commands ?? []).map((command) => ({
                          label: command.label,
                          hint:
                              command.access === 'read'
                                  ? source.scope === 'page'
                                      ? 'This page'
                                      : 'Workspace'
                                  : 'Approval required',
                          run: () => {
                              if (command.access !== 'read') {
                                  setPending(command);
                                  open('approval');
                                  return;
                              }
                              close();
                              requestAnimationFrame(() => command.run());
                          },
                      })),
                  ),
                  { label: 'Attach context', hint: '@', run: () => open('context') },
                  { label: 'New thread', hint: 'Assistant', run: addThread },
                  { label: 'Switch thread', hint: 'Assistant', run: () => open('threads') },
                  { label: 'Memory & preferences', hint: 'Assistant', run: () => open('memory') },
                  { label: 'Dictate a message', hint: 'Voice', run: () => open('dictate') },
                  { label: 'Live voice', hint: 'Voice', run: () => open('live') },
                  ...operations.map((op) => ({
                      label: op.label,
                      hint: formatOperationHint(op),
                      run: () => {
                          setPalette(false);
                          setIsland(true);
                          open(null);
                          update(selected, (current) => ({
                              ...current,
                              guided: undefined,
                              draft: operationDraft(op, current.draft, operations),
                          }));
                          focus();
                      },
                  })),
              ]
    ).filter((option) => `${option.label} ${option.hint}`.toLowerCase().includes(filter.toLowerCase()));
    const position = Math.min(cursor, Math.max(0, options.length - 1));
    const status = waitingForApproval(thread) ? (
        'Waiting for approval'
    ) : thread.queue[0] && (thread.queue[0].pending || waitingForSource(thread.queue[0])) ? (
        'Waiting for your choice'
    ) : busy ? (
        <>
            <LoaderCircle className="motion-safe:animate-spin" size={14} />
            Working <Elapsed key={thread.messages.length} />
            {thread.queue.length > 1 && ` · ${thread.queue.length - 1} queued`}
        </>
    ) : thread.unread && !lastError ? (
        'Reply ready'
    ) : (
        lastError || (running ? `${running} running` : ready ? `${ready} ready` : '')
    );

    const content = (
        <section
            ref={box}
            className={`ba-box ${full ? 'ba-full' : ''}`}
            aria-label="Books assistant"
            onDragOver={(e) => e.preventDefault()}
            onDrop={(e) => {
                e.preventDefault();
                void upload(Array.from(e.dataTransfer.files));
            }}
        >
            <header className="flex items-center gap-0.5">
                <button
                    className="ba-title"
                    onClick={() => open(panel === 'threads' ? null : 'threads')}
                    title="Threads"
                >
                    <Layers size={15} />
                    <span className="truncate">{title(thread)}</span>
                    <ChevronDown size={13} />
                </button>
                <Tool name="New thread" onClick={addThread}>
                    <Plus />
                </Tool>
                <Tool
                    name="Memory"
                    onClick={() => open(panel === 'memory' ? null : 'memory')}
                    className={panel === 'memory' ? 'ba-on' : ''}
                >
                    <Bookmark />
                </Tool>
                <Tool
                    name="Tasks"
                    onClick={() => open(panel === 'tasks' ? null : 'tasks')}
                    className={panel === 'tasks' ? 'ba-on' : ''}
                >
                    <ListTodo />
                </Tool>
                {codemodeQueryAvailable && (
                    <Tool
                        name="Explore ledger"
                        onClick={() => open(panel === 'query' ? null : 'query')}
                        className={panel === 'query' ? 'ba-on' : ''}
                    >
                        <Table2 />
                    </Tool>
                )}
                {draftJournalAvailable && (
                    <Tool
                        name="Draft journal"
                        onClick={() => open(panel === 'draft' ? null : 'draft')}
                        className={panel === 'draft' ? 'ba-on' : ''}
                    >
                        <ReceiptText />
                    </Tool>
                )}
                <div className="ml-auto" />
                {busy && (
                    <Tool name="Stop this thread and its queue" onClick={() => stopThread(thread)}>
                        <Square fill="currentColor" />
                    </Tool>
                )}
                {!full && (
                    <button
                        className="ba-expand"
                        onClick={() => {
                            open(null);
                            setReading(expanded ? 'mini' : 'expanded');
                        }}
                    >
                        <ChevronsUpDown size={15} />
                        {expanded ? 'Collapse' : thread.unread && !lastError ? 'Reply ready' : 'Expand'}
                    </button>
                )}
                {expanded && (
                    <Tool
                        name={full ? 'Exit full screen' : 'Full screen'}
                        onClick={() => {
                            open(null);
                            setReading(full ? 'expanded' : 'full');
                        }}
                    >
                        {full ? <Minimize2 /> : <Maximize2 />}
                    </Tool>
                )}
                <Tool name="Close assistant" onClick={close}>
                    <X />
                </Tool>
            </header>
            {expanded && (
                <Conversation
                    catalog={{ operations, runnable, calendar, loading: loadingOperations }}
                    key={thread.id}
                    thread={thread}
                    voicePrefs={voicePrefs}
                    slug={slug}
                    navigate={close}
                    update={update}
                    editor={editor}
                    composing={uploading || !!panel || picking}
                    focus={focus}
                />
            )}
            {panel && (
                <div className="ba-panel">
                    {panel === 'approval' &&
                        pending &&
                        pending.access !== 'read' &&
                        (sources.some((source) => source.commands?.includes(pending)) ? (
                            <BooksCard
                                card={{ type: 'Approval' }}
                                approval={{ title: pending.label + '?', detail: pending.detail, run: pending.run }}
                                decide={close}
                            />
                        ) : (
                            <button className="ba-row" onClick={close}>
                                Command unavailable. Close
                            </button>
                        ))}
                    {(panel === 'commands' || panel === 'context') && (
                        <>
                            <div className="flex items-center gap-2 px-2">
                                <Search size={16} />
                                <input
                                    ref={search}
                                    className="min-w-0 flex-1 py-2 outline-none"
                                    aria-label={panel === 'commands' ? 'Find a command' : 'Find context'}
                                    placeholder={panel === 'commands' ? 'Find a command' : 'Find context to attach'}
                                    value={filter}
                                    onChange={(e) => {
                                        setFilter(e.target.value);
                                        setCursor(0);
                                    }}
                                    onKeyDown={(e) => {
                                        if (e.nativeEvent.isComposing) return;
                                        if (e.key === 'Enter') options[position]?.run();
                                        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                                            e.preventDefault();
                                            const next =
                                                (position + (e.key === 'ArrowDown' ? 1 : -1) + options.length) %
                                                (options.length || 1);
                                            setCursor(next);
                                            document
                                                .getElementById(`ba-option-${next}`)
                                                ?.scrollIntoView({ block: 'nearest' });
                                        }
                                    }}
                                />
                                <Tool
                                    name="Close list"
                                    onClick={() => {
                                        open(null);
                                        focus();
                                    }}
                                >
                                    <X />
                                </Tool>
                            </div>
                            {panel === 'context' && sources.some((s) => s.scope === 'page' && s.items?.length) && (
                                <button
                                    className="ba-row"
                                    onClick={() => {
                                        close();
                                        setIsland(true);
                                        setPicking(true);
                                    }}
                                >
                                    <MousePointer2 size={15} />
                                    Select context on page
                                </button>
                            )}
                            <div className="max-h-[29dvh] overflow-auto">
                                {options.map((option, i) => (
                                    <button
                                        className={`ba-row ${position === i ? 'ba-current' : ''}`}
                                        key={i}
                                        id={`ba-option-${i}`}
                                        onClick={option.run}
                                    >
                                        <span className="truncate">{option.label}</span>
                                        <small
                                            className={`ml-auto max-w-[50%] ${panel === 'context' ? 'truncate' : 'text-right'}`}
                                        >
                                            {option.hint}
                                        </small>
                                    </button>
                                ))}
                                {!options.length && <p className="p-2">No matches</p>}
                            </div>
                        </>
                    )}
                    {panel === 'threads' && (
                        <div className="ba-panel-stack">
                            {threads.map((t) => (
                                <div key={t.id} className="flex items-center">
                                    <button className="ba-row min-w-0 flex-1" onClick={() => activate(t.id)}>
                                        {selected === t.id && <Check size={14} />}
                                        <span className="truncate">{title(t)}</span>
                                        <small className="ml-auto shrink-0">
                                            {waitingForApproval(t)
                                                ? 'Waiting for approval'
                                                : t.queue.length
                                                  ? 'Working'
                                                  : t.messages.at(-1)?.error
                                                    ? 'Stopped or failed'
                                                    : t.unread
                                                      ? 'Reply ready'
                                                      : `#${t.id}`}
                                        </small>
                                    </button>
                                    {t.reference && (
                                        <Tool
                                            name={`Rename thread ${title(t)}`}
                                            onClick={() => {
                                                setRenamingId(t.reference ?? null);
                                                setRenameDraft(title(t));
                                            }}
                                        >
                                            <Pencil />
                                        </Tool>
                                    )}
                                    {t.queue.length ? (
                                        <Tool name={`Stop thread ${t.id}`} onClick={() => stopThread(t)}>
                                            <Square />
                                        </Tool>
                                    ) : (
                                        <Tool name={`Delete thread ${t.id}`} onClick={() => removeThread(t.id)}>
                                            <Trash2 />
                                        </Tool>
                                    )}
                                </div>
                            ))}
                            {savedThreads.length > 0 && (
                                <div className="ba-saved-section" aria-label="Saved threads">
                                    <small className="ba-section-label">Saved threads</small>
                                    {savedThreads.map((st) => (
                                        <div key={st.id} className="flex items-center gap-1">
                                            {renamingId === st.id ? (
                                                <form
                                                    className="flex min-w-0 flex-1 items-center gap-1 px-1.5 py-1"
                                                    onSubmit={(e) => {
                                                        e.preventDefault();
                                                        void saveThreadRename(st.id);
                                                    }}
                                                >
                                                    <input
                                                        className="ba-inline-input min-w-0 flex-1"
                                                        aria-label="Thread title"
                                                        value={renameDraft}
                                                        maxLength={120}
                                                        onChange={(e) => setRenameDraft(e.target.value)}
                                                        autoFocus
                                                    />
                                                    <button type="submit" className="ba-card-btn">
                                                        Save
                                                    </button>
                                                    <button
                                                        type="button"
                                                        className="ba-card-btn"
                                                        onClick={() => setRenamingId(null)}
                                                    >
                                                        Cancel
                                                    </button>
                                                </form>
                                            ) : (
                                                <>
                                                    <button
                                                        className="ba-row min-w-0 flex-1"
                                                        onClick={() => void openSavedThread(st.id)}
                                                    >
                                                        {thread.reference === st.id && <Check size={14} />}
                                                        <span className="truncate">{st.title}</span>
                                                        <small className="ml-auto shrink-0">Saved</small>
                                                    </button>
                                                    <Tool
                                                        name={`Rename ${st.title}`}
                                                        onClick={() => {
                                                            setRenamingId(st.id);
                                                            setRenameDraft(st.title);
                                                        }}
                                                    >
                                                        <Pencil />
                                                    </Tool>
                                                    <Tool
                                                        name={`Delete ${st.title}`}
                                                        onClick={() => void removeSavedThread(st.id)}
                                                    >
                                                        <Trash2 />
                                                    </Tool>
                                                </>
                                            )}
                                        </div>
                                    ))}
                                </div>
                            )}
                        </div>
                    )}
                    {panel === 'memory' && (
                        <div className="ba-memory-panel space-y-3 p-2" aria-label="Memory panel">
                            <div className="flex items-center justify-between gap-2">
                                <strong>Memory &amp; preferences</strong>
                                <Tool name="Close memory" onClick={() => open(null)}>
                                    <X />
                                </Tool>
                            </div>
                            {pendingMemory && (
                                <RememberCard
                                    proposal={pendingMemory}
                                    saving={memoryBusy}
                                    onApprove={() => void confirmMemoryProposal()}
                                    onDismiss={() => void cancelMemoryProposal()}
                                />
                            )}
                            <form
                                className="ba-memory-form"
                                onSubmit={(e) => {
                                    e.preventDefault();
                                    void submitMemoryProposal();
                                }}
                            >
                                <div className="flex flex-wrap gap-1.5">
                                    <input
                                        className="ba-inline-input min-w-0 flex-1"
                                        placeholder="Preference key (e.g. reporting_period)"
                                        aria-label="Memory key"
                                        value={memoryKey}
                                        maxLength={80}
                                        onChange={(e) => setMemoryKey(e.target.value)}
                                    />
                                    <select
                                        className="ba-inline-input"
                                        aria-label="Memory kind"
                                        value={memoryKind}
                                        onChange={(e) =>
                                            setMemoryKind(e.target.value === 'note' ? 'note' : 'preference')
                                        }
                                    >
                                        <option value="preference">Preference</option>
                                        <option value="note">Note</option>
                                    </select>
                                </div>
                                <div className="flex gap-1.5">
                                    <input
                                        className="ba-inline-input min-w-0 flex-1"
                                        placeholder="Value (requires your approval to save)"
                                        aria-label="Memory value"
                                        value={memoryValue}
                                        maxLength={500}
                                        onChange={(e) => setMemoryValue(e.target.value)}
                                    />
                                    <button
                                        type="submit"
                                        className="ba-primary shrink-0"
                                        disabled={memoryBusy || !memoryKey.trim() || !memoryValue.trim()}
                                    >
                                        Propose
                                    </button>
                                </div>
                            </form>
                            {memories.length === 0 ? (
                                <p className="text-xs opacity-70">
                                    No saved memories yet. Nothing is learned silently — propose a preference and
                                    approve it above.
                                </p>
                            ) : (
                                <ul className="ba-memory-list space-y-1.5">
                                    {memories.map((mem) => (
                                        <li key={mem.id} className="ba-memory-item">
                                            {editingMemoryId === mem.id ? (
                                                <form
                                                    className="flex min-w-0 flex-1 items-center gap-1"
                                                    onSubmit={(e) => {
                                                        e.preventDefault();
                                                        void saveMemoryEdit(mem.id);
                                                    }}
                                                >
                                                    <input
                                                        className="ba-inline-input min-w-0 flex-1"
                                                        aria-label={`Edit ${mem.key}`}
                                                        value={editingMemoryValue}
                                                        maxLength={500}
                                                        onChange={(e) => setEditingMemoryValue(e.target.value)}
                                                        autoFocus
                                                    />
                                                    <button type="submit" className="ba-card-btn" disabled={memoryBusy}>
                                                        Save
                                                    </button>
                                                    <button
                                                        type="button"
                                                        className="ba-card-btn"
                                                        onClick={() => setEditingMemoryId(null)}
                                                    >
                                                        Cancel
                                                    </button>
                                                </form>
                                            ) : (
                                                <>
                                                    <div className="min-w-0 flex-1">
                                                        <div className="flex items-center gap-1.5">
                                                            <code className="truncate text-xs font-medium">
                                                                {mem.key}
                                                            </code>
                                                            <span className="ba-pill">{mem.kind}</span>
                                                        </div>
                                                        <p className="truncate text-xs opacity-80">{mem.value}</p>
                                                    </div>
                                                    <Tool
                                                        name={`Edit ${mem.key}`}
                                                        onClick={() => {
                                                            setEditingMemoryId(mem.id);
                                                            setEditingMemoryValue(mem.value);
                                                        }}
                                                    >
                                                        <Pencil />
                                                    </Tool>
                                                    <Tool
                                                        name={`Delete ${mem.key}`}
                                                        onClick={() => void removeMemory(mem.id)}
                                                    >
                                                        <Trash2 />
                                                    </Tool>
                                                </>
                                            )}
                                        </li>
                                    ))}
                                </ul>
                            )}
                        </div>
                    )}
                    {panel === 'tasks' && (
                        <div className="ba-tasks-panel space-y-3 p-2" aria-label="Tasks panel">
                            <div className="flex items-center justify-between gap-2">
                                <strong>Background tasks</strong>
                                <Tool name="Close tasks" onClick={() => open(null)}>
                                    <X />
                                </Tool>
                            </div>
                            <form
                                className="ba-memory-form"
                                onSubmit={(e) => {
                                    e.preventDefault();
                                    void launchMonthEndRun();
                                }}
                            >
                                <div className="flex flex-wrap items-center gap-1.5">
                                    <input
                                        type="number"
                                        className="ba-inline-input w-20"
                                        aria-label="Month-end year"
                                        min={2000}
                                        max={2100}
                                        value={runYear}
                                        onChange={(e) => setRunYear(Number(e.target.value) || 2026)}
                                    />
                                    <select
                                        className="ba-inline-input"
                                        aria-label="Month-end month"
                                        value={runMonth}
                                        onChange={(e) => setRunMonth(Number(e.target.value) || 12)}
                                    >
                                        {[
                                            'Jan',
                                            'Feb',
                                            'Mar',
                                            'Apr',
                                            'May',
                                            'Jun',
                                            'Jul',
                                            'Aug',
                                            'Sep',
                                            'Oct',
                                            'Nov',
                                            'Dec',
                                        ].map((label, idx) => (
                                            <option key={label} value={idx + 1}>
                                                {label}
                                            </option>
                                        ))}
                                    </select>
                                    <button
                                        type="submit"
                                        className="ba-action ba-action-primary"
                                        disabled={runBusy || !monthEndAvailable}
                                    >
                                        {runBusy ? 'Starting…' : 'Run month-end check'}
                                    </button>
                                </div>
                                {!loadingOperations && !monthEndAvailable && (
                                    <p className="mt-1 text-xs opacity-70">
                                        Month-end background checks require the local activity pilot.
                                    </p>
                                )}
                            </form>
                            {backgroundRuns.length === 0 ? (
                                <p className="text-xs opacity-70">
                                    No background tasks yet. Long read-only workflows run on the queue and open their
                                    results in a linked child thread.
                                </p>
                            ) : (
                                <ul className="space-y-2">
                                    {backgroundRuns.map((run) => {
                                        const doneCount = run.steps.filter((s) => s.status === 'done').length;
                                        const active = run.status === 'queued' || run.status === 'running';
                                        return (
                                            <li key={run.id} className="ba-task-item">
                                                <div className="flex items-center justify-between gap-2">
                                                    <strong className="truncate text-xs">{run.title}</strong>
                                                    <span className={`ba-task-badge ba-task-${run.status}`}>
                                                        {run.status}
                                                    </span>
                                                </div>
                                                <div className="text-xs opacity-75">
                                                    {doneCount}/{run.steps.length} steps done
                                                    {run.parent_thread_id ? ' · linked to parent thread' : ''}
                                                    {run.error ? ` · ${run.error}` : ''}
                                                </div>
                                                <div className="flex flex-wrap gap-1.5 pt-1">
                                                    {active && (
                                                        <button
                                                            type="button"
                                                            className="ba-action"
                                                            onClick={() => void stopBackgroundRun(run.id)}
                                                        >
                                                            Cancel
                                                        </button>
                                                    )}
                                                    {run.status === 'completed' && run.child_thread_id && (
                                                        <button
                                                            type="button"
                                                            className="ba-action ba-action-primary"
                                                            onClick={() => void openChildThreadFromRun(run)}
                                                        >
                                                            Open child thread
                                                        </button>
                                                    )}
                                                </div>
                                            </li>
                                        );
                                    })}
                                </ul>
                            )}
                        </div>
                    )}
                    {panel === 'inspect' && picked && (
                        <div className="space-y-2 p-2">
                            <div className="flex items-center justify-between gap-2">
                                <strong>{picked.label}</strong>
                                <Tool name="Close snapshot" onClick={() => open(null)}>
                                    <X />
                                </Tool>
                            </div>
                            <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1">
                                {Object.entries(picked.data).map(([key, value]) => (
                                    <div className="contents" key={key}>
                                        <dt className="capitalize opacity-70">{key.replaceAll('_', ' ')}</dt>
                                        <dd>
                                            {value || 'Blank'}
                                            {latest && latest.data[key] !== value && (
                                                <b> → {latest.data[key] || 'Blank'}</b>
                                            )}
                                        </dd>
                                    </div>
                                ))}
                            </dl>
                            {changed(picked, latest) && (
                                <p>
                                    {!latest
                                        ? 'Not on this page. Keep this snapshot or remove it.'
                                        : picked.revision !== latest.revision
                                          ? 'Draft changed. Use latest to allow edits, or keep this snapshot for reference only.'
                                          : 'Values changed. Choose which to send.'}
                                </p>
                            )}
                            <div className="flex flex-wrap gap-3 font-semibold">
                                {!picked.keep && (
                                    <button onClick={() => replace(picked.id, { ...picked, keep: true })}>
                                        Keep snapshot
                                    </button>
                                )}
                                {latest && <button onClick={() => replace(picked.id, latest)}>Use latest</button>}
                                <button onClick={() => replace(picked.id)}>Remove</button>
                            </div>
                        </div>
                    )}
                    {panel === 'query' && codemodeQueryAvailable && (
                        <div className="space-y-2 p-2 text-xs">
                            <div className="flex items-center justify-between gap-2">
                                <span className="font-semibold">Exploratory posted-ledger query</span>
                                <span className="rounded-full bg-amber-100 px-2 py-0.5 text-[10px] font-semibold text-amber-900 dark:bg-amber-900/40 dark:text-amber-200">
                                    Read-only
                                </span>
                            </div>
                            <form
                                className="space-y-2"
                                onSubmit={(e) => {
                                    e.preventDefault();
                                    void submitExploratoryQuery();
                                }}
                            >
                                <div className="grid grid-cols-2 gap-1.5">
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">Measure</span>
                                        <select
                                            className="ba-inline-input"
                                            aria-label="Query measure"
                                            value={queryMeasure}
                                            onChange={(e) => setQueryMeasure(e.target.value as QueryPlanMeasure)}
                                        >
                                            <option value="total_debit">Total debits</option>
                                            <option value="total_credit">Total credits</option>
                                            <option value="net_activity">Net activity</option>
                                            <option value="line_count">Line count</option>
                                            <option value="journal_count">Journal count</option>
                                        </select>
                                    </label>
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">Group by</span>
                                        <select
                                            className="ba-inline-input"
                                            aria-label="Query group by"
                                            value={queryGroupBy}
                                            onChange={(e) => setQueryGroupBy(e.target.value as QueryPlanDimension)}
                                        >
                                            <option value="account_type">Account type</option>
                                            <option value="account">Account</option>
                                            <option value="dimension">Dimension</option>
                                            <option value="location">Location</option>
                                            <option value="month">Month</option>
                                            <option value="transaction_type">Transaction type</option>
                                            <option value="currency">Currency</option>
                                        </select>
                                    </label>
                                </div>
                                <div className="grid grid-cols-2 gap-1.5">
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">From</span>
                                        <input
                                            type="date"
                                            className="ba-inline-input"
                                            aria-label="Query from date"
                                            value={queryFrom}
                                            onChange={(e) => setQueryFrom(e.target.value)}
                                        />
                                    </label>
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">To</span>
                                        <input
                                            type="date"
                                            className="ba-inline-input"
                                            aria-label="Query to date"
                                            value={queryTo}
                                            onChange={(e) => setQueryTo(e.target.value)}
                                        />
                                    </label>
                                </div>
                                <label className="flex items-center gap-1.5 text-[11px]">
                                    <input
                                        type="checkbox"
                                        checked={queryExcludeReversals}
                                        onChange={(e) => setQueryExcludeReversals(e.target.checked)}
                                    />
                                    Exclude reversals (posted entries only)
                                </label>
                                <button
                                    type="submit"
                                    className="ba-action ba-action-primary w-full"
                                    disabled={queryBusy || busy}
                                >
                                    {queryBusy ? 'Running query…' : 'Run exploratory query'}
                                </button>
                            </form>
                        </div>
                    )}
                    {panel === 'draft' && draftJournalAvailable && (
                        <div className="space-y-2 p-2 text-xs">
                            <div className="flex items-center justify-between gap-2">
                                <span className="font-semibold">Draft journal preview</span>
                                <span className="rounded-full bg-amber-100 px-2 py-0.5 text-[10px] font-semibold text-amber-900 dark:bg-amber-900/40 dark:text-amber-200">
                                    Approval gated · ₱0 posted
                                </span>
                            </div>
                            <form
                                className="space-y-2"
                                onSubmit={(e) => {
                                    e.preventDefault();
                                    void submitDraftJournalPreview();
                                }}
                            >
                                <div className="grid grid-cols-2 gap-1.5">
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">Entry date</span>
                                        <input
                                            type="date"
                                            className="ba-inline-input"
                                            aria-label="Draft entry date"
                                            value={draftDate}
                                            onChange={(e) => setDraftDate(e.target.value)}
                                        />
                                    </label>
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">Amount</span>
                                        <input
                                            type="text"
                                            className="ba-inline-input"
                                            aria-label="Draft amount"
                                            value={draftAmount}
                                            onChange={(e) => setDraftAmount(e.target.value)}
                                        />
                                    </label>
                                </div>
                                <label className="flex flex-col gap-0.5">
                                    <span className="text-[11px] opacity-75">Description</span>
                                    <input
                                        type="text"
                                        className="ba-inline-input"
                                        aria-label="Draft description"
                                        value={draftDescription}
                                        onChange={(e) => setDraftDescription(e.target.value)}
                                    />
                                </label>
                                <label className="flex flex-col gap-0.5">
                                    <span className="text-[11px] opacity-75">Filter active accounts</span>
                                    <input
                                        type="search"
                                        className="ba-inline-input"
                                        aria-label="Filter draft accounts"
                                        placeholder="Search active accounts by name or code…"
                                        value={draftAccountQuery}
                                        onChange={(e) => setDraftAccountQuery(e.target.value)}
                                        onKeyDown={(e) => {
                                            if (e.key === 'Enter') e.preventDefault();
                                        }}
                                    />
                                </label>
                                <div className="grid grid-cols-2 gap-1.5">
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">Debit account</span>
                                        <select
                                            className="ba-inline-input"
                                            aria-label="Draft debit account"
                                            value={draftDebitAccount}
                                            onChange={(e) => setDraftDebitAccount(e.target.value)}
                                        >
                                            {draftAccountOptions.map((a) => (
                                                <option key={a.value} value={a.value}>
                                                    {a.label}
                                                </option>
                                            ))}
                                        </select>
                                    </label>
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">Credit account</span>
                                        <select
                                            className="ba-inline-input"
                                            aria-label="Draft credit account"
                                            value={draftCreditAccount}
                                            onChange={(e) => setDraftCreditAccount(e.target.value)}
                                        >
                                            {draftAccountOptions.map((a) => (
                                                <option key={a.value} value={a.value}>
                                                    {a.label}
                                                </option>
                                            ))}
                                        </select>
                                    </label>
                                </div>
                                <button
                                    type="submit"
                                    className="ba-action ba-action-primary w-full"
                                    disabled={draftBusy || busy || !draftDebitAccount || !draftCreditAccount}
                                >
                                    {draftBusy ? 'Validating preview…' : 'Preview draft journal'}
                                </button>
                            </form>
                        </div>
                    )}
                    {(panel === 'dictate' || panel === 'live') && (
                        <Voice
                            key={panel}
                            live={panel === 'live'}
                            voicePrefs={voicePrefs}
                            onVoicePrefsChange={updateVoicePrefs}
                            autoSend={sendSpoken}
                            close={() => open(null)}
                            accept={(words) => {
                                update(selected, (t) => ({ ...t, draft: `${t.draft} ${words}`.trim() }));
                                open(null);
                                focus();
                            }}
                        />
                    )}
                </div>
            )}
            {(!!thread.items.length || !!thread.images.length) && (
                <div className="ba-chips">
                    {thread.items.map((item) => (
                        <div key={item.id} className="ba-chip">
                            <button
                                className="min-w-0 text-left"
                                onClick={() => {
                                    inspect(item.id);
                                    open('inspect');
                                }}
                            >
                                <small className="block">
                                    {changed(item, available.get(item.id))
                                        ? 'Review change'
                                        : item.keep
                                          ? 'Snapshot'
                                          : item.kind}
                                </small>
                                <span className="block truncate font-semibold">{item.label}</span>
                            </button>
                            <Tool name={`Remove ${item.label}`} onClick={() => replace(item.id)}>
                                <X />
                            </Tool>
                        </div>
                    ))}
                    {thread.images.map((src, i) => (
                        <div key={i} className="ba-chip">
                            <img src={src} className="size-10 rounded object-contain" alt={`Attachment ${i + 1}`} />
                            <Tool
                                name={`Remove image ${i + 1}`}
                                onClick={() =>
                                    update(selected, (t) => ({ ...t, images: t.images.filter((_, n) => n !== i) }))
                                }
                            >
                                <X />
                            </Tool>
                        </div>
                    ))}
                </div>
            )}
            {picking && (
                <button className="ba-row" onClick={() => setPicking(false)}>
                    Select a highlighted item · Cancel <X size={14} />
                </button>
            )}
            {guided ? (
                !panel && (
                    <Guided
                        key={`${slug}:${role}:${thread.id}`}
                        slug={slug}
                        input={input}
                        calendar={calendar}
                        operations={operations}
                        runnable={runnable}
                        attached={!!(thread.items.length || thread.images.length || uploading)}
                        run={(draft, label) => {
                            if (queryBusy) return;
                            const reference = thread.reference ?? crypto.randomUUID();
                            const turn = crypto.randomUUID();
                            update(selected, (t) => enqueueActivity(t, draft, label, reference, turn));
                            if (!expanded) setReading('expanded');
                            focus();
                        }}
                        view={view}
                        loading={loadingOperations}
                        draft={thread.guided}
                        initialQuery={thread.draft.trimStart().slice(1)}
                        change={(draft) => update(selected, (t) => ({ ...t, draft: '!', guided: draft }))}
                        exit={() => {
                            update(selected, (t) => ({ ...t, draft: '', guided: undefined }));
                            focus();
                        }}
                    />
                )
            ) : (
                <>
                    <div className={`ba-compose ${expanded ? 'ba-compose-expanded' : ''}`}>
                        <Tool name="Attach context" onClick={() => open(panel === 'context' ? null : 'context')}>
                            <AtSign />
                        </Tool>
                        <Tool name="Attach images" disabled={uploading} onClick={() => file.current?.click()}>
                            <Paperclip />
                        </Tool>
                        <input
                            type="file"
                            ref={file}
                            hidden
                            multiple
                            accept="image/jpeg,image/png"
                            onChange={(e) => {
                                void upload(Array.from(e.target.files ?? []));
                                e.target.value = '';
                            }}
                        />
                        <textarea
                            key={thread.id}
                            ref={input}
                            rows={expanded ? 2 : 1}
                            wrap={expanded ? 'soft' : 'off'}
                            aria-invalid={thread.draft.length > questionLimit}
                            aria-label="Ask Books"
                            placeholder={busy ? 'Queue a follow-up…' : 'Ask Books or type ! to guide…'}
                            value={thread.draft}
                            onChange={(e) => {
                                const draft = e.target.value;
                                update(selected, (t) => ({ ...t, draft }));
                                if (panel) open(null);
                            }}
                            onKeyDown={(e) => {
                                if (e.nativeEvent.isComposing) return;
                                if (e.key === 'Enter' && (!expanded || !e.shiftKey)) {
                                    e.preventDefault();
                                    if (!e.shiftKey) send();
                                }
                                if (e.key === '@' && !thread.draft) {
                                    e.preventDefault();
                                    open('context');
                                }
                            }}
                        />
                        <Tool name="Command palette · ⌘/Ctrl K" onClick={commands}>
                            <Command />
                        </Tool>
                        <Tool name="Dictate a message" className="ba-speech" onClick={() => open('dictate')}>
                            <Mic />
                        </Tool>
                        <Tool name="Live voice" className="ba-speech ba-voice" onClick={() => open('live')}>
                            <AudioLines />
                        </Tool>
                        <Tool
                            name={stale ? 'Review changed context' : busy ? 'Queue question' : 'Send question'}
                            className="ba-send"
                            disabled={!canSend(thread.draft) || uploading}
                            onClick={send}
                        >
                            <ArrowUp />
                        </Tool>
                    </div>
                    <footer className="flex items-center justify-between gap-2" role="status">
                        <span className="flex flex-wrap items-center gap-1">
                            {error ||
                                (isCommand(thread.draft) && 'Preview only. Remove the slash command to ask AI.') ||
                                (thread.draft.length > questionLimit
                                    ? 'Shorten your question to 4,000 characters.'
                                    : uploading
                                      ? 'Preparing images…'
                                      : stale
                                        ? 'Review changed context before sending'
                                        : status ||
                                          (!expanded &&
                                              thread.draft.includes('\n') &&
                                              `${thread.draft.split('\n').length} lines · Expand to review`) ||
                                          (thread.items.length
                                              ? `${thread.items.length} attached · tap to inspect`
                                              : expanded
                                                ? 'Draft changes require approval · Last 4 AI replies shared'
                                                : '⌘/Ctrl-click to attach · @ to browse'))}
                        </span>
                        {threads.length > 1 && (
                            <button className="shrink-0" onClick={() => open('threads')}>
                                {running} running · {ready} ready
                            </button>
                        )}
                        {threads.length === 1 && (
                            <button className="shrink-0" onClick={commands}>
                                ⌘/Ctrl K
                            </button>
                        )}
                    </footer>
                </>
            )}
        </section>
    );

    return (
        <>
            {shortcut &&
                createPortal(
                    <button
                        type="button"
                        className="inline-flex min-h-7 cursor-pointer items-center gap-1 text-xs font-semibold text-violet-700 hover:underline dark:text-violet-300"
                        onClick={() => {
                            captureFocus();
                            const guided = { actions: [shortcut.action], active: 0, review: true };
                            const id = next.current++;
                            setThreads((all) => [...all, { ...newThread(id), draft: '!', guided }]);
                            activate(id);
                            setIsland(true);
                            setReading('mini');
                        }}
                    >
                        <Sparkles size={13} aria-hidden /> {shortcut.label}
                    </button>,
                    shortcut.slot,
                )}
            {slot &&
                createPortal(
                    <button
                        ref={launcher}
                        type="button"
                        aria-label="Books assistant"
                        aria-expanded={visible}
                        title={visible ? 'Close Books assistant' : 'Open Books assistant'}
                        className="relative flex size-11 cursor-pointer items-center justify-center rounded-lg text-violet-700 transition-colors hover:bg-violet-50 focus-visible:outline-2 focus-visible:outline-violet-600 aria-expanded:bg-violet-100 dark:text-violet-300 dark:hover:bg-violet-950 dark:aria-expanded:bg-violet-900"
                        onClick={() => {
                            if (visible) return close();
                            captureFocus();
                            setIsland(true);
                            if (thread.messages.length || busy) setReading('expanded');
                            focus();
                        }}
                    >
                        <Sparkles aria-hidden size={20} />
                        {navbarBadge && (
                            <span
                                role="status"
                                className={`absolute top-0.5 right-0.5 inline-flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-[10px] leading-none font-semibold text-white tabular-nums ${
                                    navbarBadge.state === 'running'
                                        ? 'animate-pulse bg-violet-600 dark:bg-violet-500'
                                        : 'bg-teal-600 dark:bg-teal-500'
                                }`}
                            >
                                <span aria-hidden>{navbarBadge.count}</span>
                                <span className="sr-only">{navbarBadge.label}</span>
                            </span>
                        )}
                    </button>,
                    slot,
                )}
            {!modal && !picking && <HoverAttach available={available} attach={attach} />}
            {threads.map((t) => (
                <Worker key={t.id} thread={t} slug={slug} update={update} />
            ))}
            {visible && (
                <dialog
                    ref={dialog}
                    className={
                        modal ? `ba-dialog ${full ? 'ba-screen' : ''}` : `ba-island ${collapsed ? 'ba-narrow' : ''}`
                    }
                    aria-label="Books assistant"
                    onCancel={(e) => {
                        e.preventDefault();
                        close();
                    }}
                    onClick={(e) => {
                        if (e.target === e.currentTarget) close();
                    }}
                >
                    {content}
                </dialog>
            )}
        </>
    );
}
