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
    Sparkles,
    Square,
    Table2,
    Trash2,
    X,
} from 'lucide-react';
import { useSidebar } from '@/components/SidebarContext';
import { periodLabel } from '@/lib/businessYear';
import { canDraftJournals, canManageWorkspace, workspacePath, type WorkspaceRole } from '@/types/books';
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
import { AiModelMissing, AiTurnedOff } from '@/components/shared/AiNotice';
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
    startsFromPicker,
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
    runnableOperations,
    type QueryPlanDimension,
    type QueryPlanMeasure,
} from './activity';
import { candidates } from './tokens';
import { QuestionPicker } from './QuestionPicker';
import {
    addReply,
    decide,
    ask,
    assistantBadgeSummary,
    canPutBack,
    canRename,
    canSend,
    cancelWorkflowTurn,
    chooseRead,
    chooseSource,
    dropThread,
    enqueue,
    answerChoice,
    enqueueActivity,
    enqueueCardAction,
    finish,
    formDefaults,
    isCommand,
    newThread,
    openThread,
    pickThread,
    previewReply,
    putBack,
    queryReply,
    questionLimit,
    readControl,
    shownError,
    readStatus,
    removeSaved,
    reopenRead,
    replyToRead,
    respond,
    sourceNote,
    spokenProblem,
    spokenProblems,
    spokenReply,
    startWorkflow,
    stop,
    updateThread,
    waitingForSource,
    type FormValues,
    type Thread,
} from './threads';
import { prepareImages, ReadAloud, Voice } from './Media';
import {
    loadVoicePreferences,
    saveVoicePreferences,
    speakFirstLine,
    stopAllSpeech,
    type VoicePreferences,
} from './speech';
import { HoverAttach } from './HoverAttach';
import { Markdown } from './Markdown';
import { PanelOptions } from './PanelOptions';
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

const queryGroups: [QueryPlanDimension, string][] = [
    ['account_type', 'Account type'],
    ['account', 'Account'],
    ['dimension', 'Dimension'],
    ['location', 'Location'],
    ['month', 'Month'],
    ['transaction_type', 'Transaction type'],
    ['currency', 'Currency'],
];
/** Any other group adds accounts that increase on opposite sides, which is the change of no balance. */
const balanceChangeGroups: QueryPlanDimension[] = ['account_type', 'account'];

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

export function Elapsed() {
    const [seconds, setSeconds] = useState(0);
    useEffect(() => {
        const start = Date.now();
        const timer = setInterval(() => setSeconds(Math.floor((Date.now() - start) / 1000)), 1000);
        return () => clearInterval(timer);
    }, []);
    return (
        <span aria-hidden className="tabular-nums">
            {seconds}s
        </span>
    );
}

const monthEndReads = ['reports.profit_and_loss', 'ledger.largest_expense', 'ledger.largest_journal'];

export function MonthEndCheck({
    runnable,
    busy,
    form,
    enter,
    start,
}: {
    runnable: string[];
    busy: boolean;
    form: Pick<FormValues, 'runYear' | 'runMonth'>;
    enter: (values: Partial<FormValues>) => void;
    start: () => void;
}) {
    if (!monthEndReads.every((id) => runnable.includes(id))) return null;
    return (
        <form
            className="ba-memory-form"
            onSubmit={(e) => {
                e.preventDefault();
                start();
            }}
        >
            <div className="flex flex-wrap items-center gap-1.5">
                <input
                    type="number"
                    className="ba-inline-input w-20"
                    aria-label="Month-end year"
                    min={2000}
                    max={2100}
                    required
                    value={form.runYear}
                    onChange={(e) => enter({ runYear: Number(e.target.value) || '' })}
                />
                <select
                    className="ba-inline-input"
                    aria-label="Month-end month"
                    required
                    value={form.runMonth}
                    onChange={(e) => enter({ runMonth: Number(e.target.value) || '' })}
                >
                    {!form.runMonth && <option value="">Month</option>}
                    {['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'].map(
                        (label, idx) => (
                            <option key={label} value={idx + 1}>
                                {label}
                            </option>
                        ),
                    )}
                </select>
                <button type="submit" className="ba-card-btn ba-primary" disabled={busy}>
                    {busy ? 'Starting…' : 'Run month-end check'}
                </button>
            </div>
        </form>
    );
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
    const reads = catalog.operations.filter((op) => catalog.runnable.includes(op.id) && startsFromPicker(op));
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
                const note = sourceNote(message);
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
                        {note && <small className="ba-note">{note}</small>}
                        {(message.activity || message.request) && (
                            <details className="ba-note">
                                <summary className="cursor-pointer">
                                    Books · {readStatus(message)}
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
                                            {metricTitle(r)} ·{' '}
                                            {r.metrics.map((m) => periodLabel(m.from, m.to)).join(', ')}
                                        </div>
                                    ))}
                                {message.request && message.queryResult && (
                                    <div>
                                        {message.queryResult.measure_label} ·{' '}
                                        {periodLabel(message.queryResult.from, message.queryResult.to)}
                                    </div>
                                )}
                                {message.request && !message.readings && !message.queryResult && (
                                    <span>No verified result.</span>
                                )}
                            </details>
                        )}
                        {message.workflow && <WorkflowChecklist workflow={message.workflow} />}
                        {message.error ? (
                            <p className="text-amber-700 dark:text-amber-300">
                                {message.setup === 'turned_off' ? (
                                    <AiTurnedOff onOpen={navigate}>
                                        {shownError(message, catalog.runnable, false)}
                                    </AiTurnedOff>
                                ) : message.setup ? (
                                    <AiModelMissing model={message.setup} onOpen={navigate} />
                                ) : (
                                    message.error
                                )}
                            </p>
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
                                {message.truncated && (
                                    <p className="ba-note">This answer was cut off. Ask again for the rest.</p>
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
                        {canPutBack(thread, message) ? (
                            <button
                                className="ba-expand"
                                onClick={() => {
                                    update(thread.id, (t) => putBack(t, message));
                                    focus();
                                }}
                            >
                                Put question and attachments back
                            </button>
                        ) : (
                            message.kept && (
                                <small className="ba-note">
                                    Attachments kept. Send or clear your draft to put them back.
                                </small>
                            )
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
                            ) : !reads.length ? (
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
                                reads.map((op) => (
                                    <button
                                        key={op.id}
                                        onClick={() =>
                                            update(thread.id, (t) => chooseRead(t, turn, op, catalog.runnable))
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
    const [wanted, select] = useState<number | string>(1);
    const thread = pickThread(threads, wanted);
    const selected = thread.id;
    const update = useCallback<Update>((id, change) => setThreads((all) => updateThread(all, id, change)), []);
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
    const [runBusy, setRunBusy] = useState(false);
    const lastSlug = useRef(slug);
    const input = useRef<HTMLTextAreaElement>(null);
    const file = useRef<HTMLInputElement>(null);
    const search = useRef<HTMLInputElement>(null);
    const dialog = useRef<HTMLDialogElement>(null);
    const box = useRef<HTMLElement>(null);
    const full = reading === 'full';
    const modal = palette || full;
    const visible = island || modal;
    const expanded = reading !== 'mini';
    const running = threads.filter((t) => t.queue.length && !waitingForApproval(t)).length;
    const ready = threads.filter((t) => t.unread || waitingForApproval(t)).length;
    const bgRunning = backgroundRuns.filter((r) => r.status === 'queued' || r.status === 'running').length;
    const bgReady = backgroundRuns.filter(
        (r) => r.status === 'completed' && !!r.child_thread_id && !seenRuns[r.id],
    ).length;
    const codemodeQueryAvailable = !loadingOperations && runnable.includes('codemode.query');
    const draftJournalAvailable = canDraftJournals(role);
    const [entered, setEntered] = useState<Partial<FormValues>>({});
    const form = { ...formDefaults(calendar), ...entered };
    const enter = (values: Partial<FormValues>) => setEntered((all) => ({ ...all, ...values }));
    const [queryMeasure, setQueryMeasure] = useState<QueryPlanMeasure>('net_activity');
    const [queryGroupBy, setQueryGroupBy] = useState<QueryPlanDimension>('account_type');
    const [queryExcludeReversals, setQueryExcludeReversals] = useState(false);
    const [queryBusy, setQueryBusy] = useState(false);

    const [draftAccountsSlug, setDraftAccountsSlug] = useState<string | null>(null);
    const [draftAccountQuery, setDraftAccountQuery] = useState('');
    const [draftAccounts, setDraftAccounts] = useState<Array<{ value: string; label: string; detail: string }>>([]);
    const [draftKnownAccounts, setDraftKnownAccounts] = useState<
        Record<string, { value: string; label: string; detail: string }>
    >({});
    const [draftDebitAccount, setDraftDebitAccount] = useState('');
    const [draftCreditAccount, setDraftCreditAccount] = useState('');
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
                    setDraftDebitAccount('');
                    setDraftCreditAccount('');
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
        const label = `Draft journal preview · ${form.draftDescription.trim() || 'Untitled'} (${form.draftDate}, ${form.draftAmount})`;
        const controller = new AbortController();
        try {
            const reply = await previewReply(
                slug,
                {
                    entry_date: form.draftDate,
                    description: form.draftDescription.trim(),
                    lines: [
                        { account_id: draftDebitAccount, debit: form.draftAmount.trim(), credit: '0.00' },
                        { account_id: draftCreditAccount, debit: '0.00', credit: form.draftAmount.trim() },
                    ],
                },
                controller.signal,
            );
            update(selected, (t) => addReply(t, label, reply));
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
        const label = `Exploratory query · ${queryMeasure.replace('_', ' ')} by ${queryGroupBy.replace('_', ' ')} (${form.queryFrom} to ${form.queryTo})`;
        const controller = new AbortController();
        try {
            const reply = await queryReply(
                slug,
                {
                    thread: threadRef,
                    turn: turnId,
                    from: form.queryFrom,
                    to: form.queryTo,
                    measure: queryMeasure,
                    groupBy: [queryGroupBy],
                    excludeReversals: queryExcludeReversals,
                },
                controller.signal,
            );
            update(selected, (t) => addReply(t, label, reply, threadRef));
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
    const last = thread.messages.at(-1);
    const lastError = last && shownError(last, runnable, canManageWorkspace(role));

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
        if (value !== 'approval') setPending(undefined);
        if (value === 'live') lastSpokenRef.current = spokenReply(thread)?.key ?? '';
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

    function activate(id: number | string) {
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
        if (active?.workflow?.started) cancelWorkflow(slug, active.workflow);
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
                .catch((err) => setError(err instanceof Error ? err.message : 'Could not delete thread.'));
        }
        const spare = next.current++;
        setThreads((all) => dropThread(all, id, spare));
        if (id === selected) {
            open(null);
            focus();
        }
    }

    async function launchMonthEndRun() {
        if (runBusy || !form.runYear || !form.runMonth) return;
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
                year: form.runYear,
                month: form.runMonth,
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
            const hydrated = hydrateSavedThread(next.current++, detail);
            setThreads((all) => openThread(all, hydrated));
            setReading('expanded');
            activate(serverId);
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
        const spare = next.current++;
        try {
            await deleteSavedThread(slug, serverId);
            setSavedThreads((all) => all.filter((s) => s.id !== serverId));
            setThreads((all) => removeSaved(all, serverId, spare));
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

    /** Returns why the words were not sent, or an empty text. */
    function sendSpoken(words: string): string {
        stopAllSpeech();
        const cleaned = words.trim();
        const problem = spokenProblem(cleaned, { uploading, querying: queryBusy, stale: !!stale });
        if (stale && problem === 'stale') {
            update(selected, (t) => ({ ...t, draft: t.draft.trim() ? t.draft : cleaned }));
            inspect(stale.id);
            open('inspect');
        }
        if (problem) return spokenProblems[problem];
        const ids = { thread: crypto.randomUUID(), turn: crypto.randomUUID() };
        update(selected, (t) => {
            const next = enqueue({ ...t, draft: cleaned }, available, view, ids);
            return { ...next, draft: t.draft };
        });
        if (!expanded) setReading('expanded');
        return '';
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
        update(selected, (t) => ({ ...t, preparing: true }));
        try {
            const images = await prepareImages(files);
            if ([...thread.images, ...images].join('').length > 1_500_000)
                return setError('Images too large. Try fewer or smaller images.');
            update(selected, (t) => ({ ...t, images: [...t.images, ...images] }));
        } catch {
            setError('Choose a readable PNG or JPEG up to 12 MB.');
        } finally {
            setUploading(false);
            update(selected, (t) => ({ ...t, preparing: false }));
        }
    }

    useEffect(() => {
        if (!visible) stopAllSpeech();
    }, [visible]);

    useEffect(() => {
        if (!visible || (!voicePrefs.autoReadAloud && panel !== 'live')) return;
        const reply = replyToRead(thread, lastSpokenRef.current);
        if (!reply) return;
        lastSpokenRef.current = reply.key;
        const handle = speakFirstLine(reply.text, voicePrefs);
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
            if (panel && !(palette && panel === 'commands')) open(null);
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
                    className={panel === 'memory' ? 'ba-current' : ''}
                >
                    <Bookmark />
                </Tool>
                <Tool
                    name="Tasks"
                    onClick={() => open(panel === 'tasks' ? null : 'tasks')}
                    className={panel === 'tasks' ? 'ba-current' : ''}
                >
                    <ListTodo />
                </Tool>
                {codemodeQueryAvailable && (
                    <Tool
                        name="Explore ledger"
                        onClick={() => open(panel === 'query' ? null : 'query')}
                        className={panel === 'query' ? 'ba-current' : ''}
                    >
                        <Table2 />
                    </Tool>
                )}
                {draftJournalAvailable && (
                    <Tool
                        name="Draft journal"
                        onClick={() => open(panel === 'draft' ? null : 'draft')}
                        className={panel === 'draft' ? 'ba-current' : ''}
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
                        <PanelOptions
                            input={search}
                            label={panel === 'commands' ? 'Find a command' : 'Find context'}
                            list={panel === 'commands' ? 'Commands' : 'Context'}
                            placeholder={panel === 'commands' ? 'Find a command' : 'Find context to attach'}
                            filter={filter}
                            options={options}
                            position={position}
                            truncateHints={panel === 'context'}
                            setFilter={(value) => {
                                setFilter(value);
                                setCursor(0);
                            }}
                            setPosition={setCursor}
                            close={
                                <Tool
                                    name="Close list"
                                    onClick={() => {
                                        open(null);
                                        focus();
                                    }}
                                >
                                    <X />
                                </Tool>
                            }
                        >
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
                        </PanelOptions>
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
                                    {canRename(t, savedThreads) && (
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
                                        className="ba-card-btn ba-primary shrink-0"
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
                                                            <span className="ba-task-badge">{mem.kind}</span>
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
                            <MonthEndCheck
                                runnable={runnable}
                                busy={runBusy}
                                form={form}
                                enter={enter}
                                start={() => void launchMonthEndRun()}
                            />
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
                                                            className="ba-card-btn"
                                                            onClick={() => void stopBackgroundRun(run.id)}
                                                        >
                                                            Cancel
                                                        </button>
                                                    )}
                                                    {run.status === 'completed' && run.child_thread_id && (
                                                        <button
                                                            type="button"
                                                            className="ba-card-btn ba-primary"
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
                                            <option value="net_income">Net income</option>
                                            <option
                                                value="balance_change"
                                                disabled={!balanceChangeGroups.includes(queryGroupBy)}
                                            >
                                                Change in balance
                                            </option>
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
                                            {queryGroups.map(([value, label]) => (
                                                <option
                                                    key={value}
                                                    value={value}
                                                    disabled={
                                                        queryMeasure === 'balance_change' &&
                                                        !balanceChangeGroups.includes(value)
                                                    }
                                                >
                                                    {label}
                                                </option>
                                            ))}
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
                                            required
                                            value={form.queryFrom}
                                            onChange={(e) => enter({ queryFrom: e.target.value })}
                                        />
                                    </label>
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">To</span>
                                        <input
                                            type="date"
                                            className="ba-inline-input"
                                            aria-label="Query to date"
                                            required
                                            value={form.queryTo}
                                            onChange={(e) => enter({ queryTo: e.target.value })}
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
                                    className="ba-card-btn ba-primary w-full"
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
                                    Approval gated · nothing posted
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
                                            required
                                            value={form.draftDate}
                                            onChange={(e) => enter({ draftDate: e.target.value })}
                                        />
                                    </label>
                                    <label className="flex flex-col gap-0.5">
                                        <span className="text-[11px] opacity-75">Amount</span>
                                        <input
                                            type="text"
                                            className="ba-inline-input"
                                            aria-label="Draft amount"
                                            placeholder="0.00"
                                            required
                                            value={form.draftAmount}
                                            onChange={(e) => enter({ draftAmount: e.target.value })}
                                        />
                                    </label>
                                </div>
                                <label className="flex flex-col gap-0.5">
                                    <span className="text-[11px] opacity-75">Description</span>
                                    <input
                                        type="text"
                                        className="ba-inline-input"
                                        aria-label="Draft description"
                                        placeholder="Describe this entry"
                                        required
                                        value={form.draftDescription}
                                        onChange={(e) => enter({ draftDescription: e.target.value })}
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
                                            <option value="">Choose an account</option>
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
                                            <option value="">Choose an account</option>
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
                                    className="ba-card-btn ba-primary w-full"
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
                            setError('');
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
            {guided && error && <footer role="alert">{error}</footer>}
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
