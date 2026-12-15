import { useEffect, useEffectEvent, useId, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { Check, ChevronUp, X } from 'lucide-react';
import type { Calendar, Field, TmpOperation } from './operations';
import { PeriodPicker } from './PeriodPicker';
import { TokenOptions, type PickerOption } from './TokenOptions';
import {
    candidates,
    fieldLabel,
    fieldState,
    pickerField,
    rank,
    resolveTag,
    type AppliedView,
    type GuidedDraft,
    type Literal,
    type Tag,
} from './tokens';

interface Props {
    slug: string;
    input: RefObject<HTMLTextAreaElement | null>;
    calendar?: Calendar;
    operations: TmpOperation[];
    runnable: string[];
    attached: boolean;
    run: (draft: GuidedDraft, label: string) => void;
    view?: AppliedView;
    draft?: GuidedDraft;
    initialQuery: string;
    change: (draft?: GuidedDraft) => void;
    exit: () => void;
    loading: boolean;
}

function message(error: unknown) {
    return error instanceof Error && error.name === 'Error' ? error.message : 'Lookup unavailable. Try again.';
}
function actionOptions(
    operations: TmpOperation[],
    runnable: string[],
    query: string,
    page: AppliedView['page'] | undefined,
    select: (op: TmpOperation) => void,
) {
    const scope = page === 'category' ? 'accounts' : page === 'financials' ? 'reports' : page;
    return operations
        .map((op) => ({
            label: op.label,
            detail: op.requires_approval ? 'Approval required' : runnable.includes(op.id) ? 'Read only' : 'Preview',
            select: () => select(op),
            local: op.id.split('.')[0] === scope,
            score: Math.min(rank(op.label, query), rank(op.slash.slice(1), query)),
        }))
        .filter((o) => Number.isFinite(o.score))
        .sort((a, b) => a.score - b.score || Number(b.local) - Number(a.local));
}

export function Guided({
    slug,
    input,
    calendar,
    operations,
    runnable,
    attached,
    run,
    view,
    draft,
    initialQuery,
    change,
    exit,
    loading,
}: Props) {
    const listId = useId();
    const op = operations.find((o) => o.id === draft?.operation);
    const direct = !!op && runnable.includes(op.id);
    const tags =
        draft?.tags.filter(
            (t) =>
                typeof t.value !== 'object' || !('page' in t.value) || JSON.stringify(t.value) === JSON.stringify(view),
        ) ?? [];
    const [search, setSearch] = useState(draft ? '' : initialQuery);
    const [editing, setEditing] = useState<{ field: Field; tag?: Tag }>();
    const [index, setIndex] = useState(0);
    const [error, setError] = useState('');
    const [busy, setBusy] = useState(false);
    const [review, setReview] = useState(false);
    const [pending, setPending] = useState(false);
    const [matches, setMatches] = useState<Awaited<ReturnType<typeof candidates>>>([]);
    const request = useRef<AbortController | null>(null);
    const tray = useRef<HTMLDivElement>(null);
    const active = editing?.field;
    const states = op ? fieldState(op, tags) : [];
    const remaining = states.filter((s) => !s.full);
    const missing = states.filter((s) => s.invalid);
    const canReview = !!op && !missing.length && !busy && !editing && !search;
    const query = (active || !draft ? search : search.slice(1)).trim();
    const open = !draft || !!active || !!search;
    const choosingValue = pickerField(remaining, query, active);
    const lookup = choosingValue && op?.controls[choosingValue.name].control === 'search' ? choosingValue : undefined;
    const focus = () => input.current?.focus();
    function reset(next = '', edit?: typeof editing) {
        setEditing(edit);
        setSearch(next);
        setIndex(0);
        setError('');
        setReview(false);
        setPending(false);
        focus();
    }
    function cancel() {
        request.current?.abort();
        setBusy(false);
        if (!draft) {
            exit();
            return;
        }
        reset();
    }
    function remove(tag: Tag) {
        if (!op) return;
        change({ operation: op.id, tags: tags.filter((t) => t !== tag) });
        reset();
    }
    async function pick(field: Field, value: Literal) {
        if (!op || busy) return;
        const controller = new AbortController();
        request.current = controller;
        setPending(false);
        setBusy(true);
        setError('');
        focus();
        try {
            const next = await resolveTag({ slug, field, operation: op.id }, value, controller.signal);
            if (controller.signal.aborted) return;
            const items = editing?.tag ? tags.map((t) => (t === editing.tag ? next : t)) : [...tags, next];
            change({ operation: op.id, tags: items });
            reset();
        } catch (e) {
            if (!controller.signal.aborted) setError(message(e));
        } finally {
            if (!controller.signal.aborted) setBusy(false);
        }
    }
    const [waiting, setWaiting] = useState(false);
    useLayoutEffect(() => {
        focus();
        const entry = input.current;
        entry?.setSelectionRange(entry.value.length, entry.value.length);
        return () => request.current?.abort();
    }, [input]);
    useLayoutEffect(() => {
        setMatches([]);
        setWaiting(!!lookup);
        if (!op || !lookup) return;
        const controller = new AbortController();
        const timer = setTimeout(() => {
            candidates({ slug, field: lookup, operation: op.id }, query, controller.signal)
                .then((rows) => {
                    if (controller.signal.aborted) return;
                    setMatches(rows);
                })
                .catch((e) => {
                    if (!controller.signal.aborted) setError(message(e));
                })
                .finally(() => {
                    if (!controller.signal.aborted) setWaiting(false);
                });
        }, 100);
        return () => {
            clearTimeout(timer);
            controller.abort();
        };
    }, [op, lookup, query, slug]);

    let options: PickerOption[] = [];
    if (!draft) {
        options = actionOptions(operations, runnable, query, view?.page, (o) => {
            change({ operation: o.id, tags: [] });
            reset();
        });
    } else if (!choosingValue) {
        options = remaining
            .map(({ field, counter, invalid, control }) => ({
                label: fieldLabel(field),
                score: rank(fieldLabel(field), query),
                invalid,
                detail: `${field.required ? 'Required' : 'Optional'} · ${control.repeatable ? 'Multiple' : 'Single'} · ${counter}`,
                select: () => reset('', { field }),
            }))
            .filter((o) => Number.isFinite(o.score))
            .sort((a, b) => a.score - b.score);
    } else if (active && (active.kind === 'enum' || active.kind === 'boolean')) {
        const values = active.kind === 'enum' ? active.values : [true, false];
        options = values
            .map((v) => ({
                label: typeof v === 'boolean' ? (v ? 'Yes' : 'No') : v,
                detail: fieldLabel(active),
                select: () => void pick(active, v),
            }))
            .filter((o) => Number.isFinite(rank(o.label, query)));
    } else if (active?.kind === 'view' && view) {
        options = [{ label: `Current ${view.page}`, detail: 'Applied filters', select: () => void pick(active, view) }];
    }
    if (lookup)
        options.push(
            ...matches.map((r) => ({
                label: r.label,
                detail: r.detail,
                select: () => void pick(lookup, { id: r.value }),
            })),
        );
    const position = options.length ? index % options.length : 0;
    const loadingOptions = loading || waiting;
    const choose = useEffectEvent(() => {
        if (pending && !loadingOptions) {
            setPending(false);
            if (!lookup || options.length === 1) {
                options[position]?.select();
            }
        }
    });
    useEffect(() => {
        choose();
    }, [pending, loadingOptions]);
    useLayoutEffect(() => {
        tray.current?.querySelector('[aria-selected=true]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    }, [index, search, options.length, editing]);

    const period = editing?.tag?.value;
    const limits = active && op?.controls[active.name]?.period;
    const noResults =
        active?.kind === 'view'
            ? 'No applied view on this page'
            : !operations.length
              ? 'Operations unavailable'
              : !remaining.length && draft
                ? 'All fields filled'
                : 'No matches';
    return (
        <div
            className="ba-guided"
            onKeyDown={(e) => {
                if (e.key === 'Escape') {
                    e.preventDefault();
                    e.stopPropagation();
                    cancel();
                }
            }}
        >
            {open && (
                <div className="ba-tray" ref={tray}>
                    {limits && calendar && active ? (
                        <PeriodPicker
                            limits={limits}
                            calendar={calendar}
                            query={query}
                            index={index}
                            busy={busy}
                            initial={typeof period === 'object' && 'mode' in period ? period : undefined}
                            reset={() => reset('', editing)}
                            pick={(p) => void pick(active, p)}
                        />
                    ) : (
                        <TokenOptions
                            id={listId}
                            label={choosingValue ? fieldLabel(choosingValue) : op ? 'Fields' : 'Actions'}
                            options={options}
                            position={position}
                            busy={busy}
                            empty={error ? '' : loadingOptions ? 'Searching…' : noResults}
                        />
                    )}
                </div>
            )}
            {draft && !choosingValue && (
                <div className="ba-strip ba-tokens" aria-label="Action and values">
                    <button
                        disabled={busy}
                        onClick={() => {
                            change();
                            reset();
                        }}
                        aria-label="Remove action and values"
                    >
                        {op?.label ?? 'Unavailable'} <X size={14} />
                    </button>
                    {op &&
                        tags.map((tag, i) => {
                            const field = op.parameters.find((p) => p.name === tag.name);
                            if (!field) return null;
                            return (
                                <span className="ba-token" key={i}>
                                    <button disabled={busy} onClick={() => reset('', { field, tag })}>
                                        {fieldLabel(field)}: {tag.label}
                                    </button>
                                    <button
                                        disabled={busy}
                                        aria-label={`Remove ${fieldLabel(field)}`}
                                        onClick={() => remove(tag)}
                                    >
                                        <X size={14} />
                                    </button>
                                </span>
                            );
                        })}
                </div>
            )}
            {review && op && (
                <div className="ba-strip" role="status">
                    {direct
                        ? attached
                            ? 'Remove attachments before running a Books read.'
                            : op.id === 'ledger.account_activity'
                              ? `Ledger · ${tags.find((t) => t.name === 'status')?.label ?? 'posted'} · No AI`
                              : `Posted · ${tags.find((t) => t.name === 'include_children')?.value === false ? 'This category only' : 'Includes children'} · No AI`
                        : `${op.requires_approval ? 'Approval required. ' : ''}Preview only. Nothing will run or be sent to AI.`}
                </div>
            )}
            {error && (
                <div className="ba-invalid" role="alert">
                    {error}
                </div>
            )}
            <div className="ba-entry">
                {!draft && <strong aria-hidden="true">!</strong>}
                <textarea
                    ref={input}
                    rows={1}
                    wrap="off"
                    aria-label="Guided chat"
                    aria-autocomplete="list"
                    readOnly={busy}
                    aria-controls={open && !limits ? listId : undefined}
                    aria-activedescendant={options.length && open ? `${listId}-${position}` : undefined}
                    placeholder={
                        busy
                            ? 'Resolving…'
                            : !draft
                              ? 'Find an action…'
                              : active
                                ? 'Filter…'
                                : remaining.length
                                  ? 'Type $ to find a field or value…'
                                  : 'All fields filled'
                    }
                    value={search}
                    onChange={(e) => {
                        let next = e.target.value.replaceAll('\n', '');
                        if (draft && !active && next && !next.startsWith('$')) next = `$${next}`;
                        setSearch(next);
                        setIndex(0);
                        setError('');
                        setPending(false);
                        setReview(false);
                    }}
                    onKeyDown={(e) => {
                        if (e.nativeEvent.isComposing || busy) return;
                        if (e.key === 'Backspace' && !search) {
                            e.preventDefault();
                            if (!draft) exit();
                            else if (active) reset();
                            else if (tags.length) remove(tags[tags.length - 1]);
                            else {
                                change();
                                reset();
                            }
                        }
                        if (e.key === 'Enter') {
                            e.preventDefault();
                            if (!open) {
                                if (canReview) setReview(true);
                                else reset('$');
                                return;
                            }
                            if (limits) {
                                tray.current
                                    ?.querySelector<HTMLButtonElement>('[aria-selected=true],.ba-apply')
                                    ?.click();
                                return;
                            }
                            if (options.length) options[position].select();
                            else if (loadingOptions) setPending(true);
                        }
                        if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
                            e.preventDefault();
                            const count = tray.current?.querySelectorAll('[data-picker-choice]').length ?? 0;
                            if (count) setIndex((index + count + (e.key === 'ArrowUp' ? 1 : -1)) % count);
                        }
                    }}
                />
                {!choosingValue && (
                    <button
                        aria-label={open && draft ? 'Close picker' : 'Exit guided chat'}
                        onClick={open && draft ? cancel : exit}
                    >
                        <X size={16} />
                    </button>
                )}
            </div>
            {choosingValue ? (
                <div className="ba-controls justify-between">
                    <small role="status">{busy ? 'Resolving…' : fieldLabel(choosingValue)}</small>
                    <button onClick={cancel}>Cancel</button>
                </div>
            ) : (
                <div className="ba-controls">
                    {op && remaining.length > 0 && (
                        <button disabled={busy} onClick={() => reset('$')}>
                            $ Values <ChevronUp size={14} />
                        </button>
                    )}
                    <small role="status">
                        {busy
                            ? 'Resolving…'
                            : !draft
                              ? 'Guided chat'
                              : !op
                                ? 'Unavailable'
                                : missing.length
                                  ? `Needs ${missing.map((s) => fieldLabel(s.field)).join(', ')}`
                                  : direct
                                    ? 'Read only'
                                    : 'Preview only'}
                    </small>
                    {draft && review && direct && op ? (
                        <>
                            <button onClick={() => setReview(false)}>Edit</button>
                            <button
                                className="ba-apply"
                                disabled={!canReview || attached}
                                onClick={() => run(draft, op.label)}
                            >
                                Run
                            </button>
                        </>
                    ) : (
                        draft && (
                            <button className="ba-apply" disabled={!canReview} onClick={() => setReview(!review)}>
                                {review && <Check size={14} />} Review
                            </button>
                        )
                    )}
                </div>
            )}
        </div>
    );
}
