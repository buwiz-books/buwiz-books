import { useEffect, useEffectEvent, useId, useLayoutEffect, useRef, useState, type RefObject } from 'react';
import { ChevronUp, Plus, X } from 'lucide-react';
import type { Calendar, Field, TmpOperation } from './operations';
import { PeriodPicker } from './PeriodPicker';
import { TokenOptions, type PickerOption } from './TokenOptions';
import {
    actionState,
    appliedValues,
    candidates,
    editAction,
    fieldLabel,
    maxActions,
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

function preview(operation: string, tags: Tag[]) {
    const value = (name: string) => tags.find((t) => t.name === name);
    const dates = value('period')
        ?.ranges?.map(({ from, to }) => {
            if (from === to) return from;
            const next = new Date(to);
            next.setUTCDate(next.getUTCDate() + 1);
            if (from.endsWith('-01') && from.slice(0, 7) === to.slice(0, 7) && next.getUTCDate() === 1)
                return new Date(from).toLocaleDateString('en', { month: 'short', year: 'numeric', timeZone: 'UTC' });
            return `${from} – ${to}`;
        })
        .join(', ');
    if (operation === 'ledger.account_activity')
        return [value('account')?.label, dates, value('status')?.value === 'draft' ? 'Draft' : 'Posted'].join(' · ');
    if (operation === 'accounts.category_activity')
        return [
            value('category')?.label,
            dates,
            'Posted',
            value('include_children')?.value === false ? 'This category only' : 'Includes children',
        ].join(' · ');
    return tags.map((t) => t.label).join(' · ');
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
    const actions = draft?.actions ?? [];
    const current = draft?.active ?? 0;
    const checks = actions.map((action) => actionState(action, operations, view));
    const fallbackLabel = loading ? 'Loading…' : 'Unavailable';
    const { op, tags, states } = checks.at(current) ?? { op: undefined, tags: [], states: [] };
    const guidedOperations = operations.filter((item) => item.id !== 'codemode.query');
    const guidedRunnable = runnable.filter(
        (id) =>
            id !== 'codemode.query' &&
            !operations.some((item) => item.id === id && item.parameters.some((p) => p.kind === 'view')),
    );
    const direct = checks.every(({ op }) => op && guidedRunnable.includes(op.id) && !op.requires_approval);
    const [search, setSearch] = useState(draft ? '' : initialQuery);
    const [editing, setEditing] = useState<{ field: Field; tag?: Tag }>();
    const [index, setIndex] = useState(0);
    const [error, setError] = useState('');
    const [busy, setBusy] = useState(false);
    const [review, setReview] = useState(!!draft?.review);
    const [pending, setPending] = useState(false);
    const [matches, setMatches] = useState<Awaited<ReturnType<typeof candidates>>>([]);
    const request = useRef<AbortController | null>(null);
    const tray = useRef<HTMLDivElement>(null);
    const active = editing?.field;
    const remaining = states.filter((s) => !s.full);
    const missing = states.filter((s) => s.invalid);
    const canReview = !!op && checks.every((c) => c.valid) && !attached && !loading && !busy && !editing && !search;
    const canAdd = !!draft && actions.length < maxActions;
    const adding = !draft || (!active && search.startsWith('!'));
    const query = (active || !draft ? search : search.slice(1)).trim();
    const open = adding || !!active || !!search;
    const choosingValue = adding ? undefined : pickerField(remaining, query, active);
    const lookup = choosingValue && op?.controls[choosingValue.name]?.control === 'search' ? choosingValue : undefined;
    const focus = () => input.current?.focus();
    const editButton = useRef<HTMLButtonElement>(null);
    useLayoutEffect(() => {
        if (review) editButton.current?.focus();
        else input.current?.focus();
    }, [review, input]);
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
        if (!draft) return;
        change(
            editAction(
                draft,
                tags.filter((t) => t !== tag),
            ),
        );
        reset();
    }
    function removeAction() {
        const rest = actions.filter((_, i) => i !== current);
        change(rest.length ? { actions: rest, active: Math.min(current, rest.length - 1) } : undefined);
        reset();
    }
    function activate(i: number) {
        change({ actions, active: i });
        reset();
    }
    async function pick(field: Field, value: Literal) {
        if (!op || !draft || busy) return;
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
            change(editAction(draft, items));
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
    if (adding) {
        options = actionOptions(guidedOperations, guidedRunnable, query, view?.page, (o) => {
            change({ actions: [...actions, { operation: o.id, tags: [] }], active: actions.length });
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
        const values = appliedValues(view);
        for (const { field } of remaining) {
            const value = values[field.name];
            if (value === undefined || !Number.isFinite(rank(fieldLabel(field), query))) continue;
            const detail =
                typeof value === 'object' && 'mode' in value && value.mode === 'ranges'
                    ? `${value.ranges[0].from} – ${value.ranges[0].to}`
                    : typeof value === 'object'
                      ? `Current ${field.name}`
                      : String(value);
            options.push({
                label: `Use ${fieldLabel(field).toLowerCase()} from page`,
                detail,
                select: () => void pick(field, value),
            });
        }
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
              : !remaining.length && !adding
                ? 'All fields filled'
                : 'No matches';
    function hint() {
        if (attached) return 'Remove attachments first';
        if (loading) return 'Loading actions…';
        if (review) return direct ? 'Read only · No AI' : 'Preview only · Nothing will run';
        if (busy) return 'Resolving…';
        if (adding) return draft ? 'Add action' : 'Guided chat';
        if (!op) return 'Unavailable';
        if (missing.length) return `Needs ${missing.map((s) => fieldLabel(s.field)).join(', ')}`;
        const invalid = checks.findIndex((c) => !c.valid);
        if (invalid >= 0) return `Check action ${invalid + 1}`;
        return direct ? '' : 'Preview only';
    }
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
                            label={choosingValue ? fieldLabel(choosingValue) : adding ? 'Actions' : 'Fields'}
                            options={options}
                            position={position}
                            busy={busy}
                            empty={error ? '' : loadingOptions ? 'Searching…' : noResults}
                        />
                    )}
                </div>
            )}
            {draft && !choosingValue && !review && (
                <div key={`${current}:${actions.length}`} className="ba-strip ba-tokens" aria-label="Action and values">
                    {checks.length > 1 &&
                        checks.map((check, i) => {
                            const label = `${i + 1}. ${check.op?.label ?? fallbackLabel}${check.valid || loading ? '' : ' · Incomplete'}`;
                            return (
                                <button
                                    key={i}
                                    disabled={busy}
                                    aria-pressed={current === i}
                                    title={label}
                                    aria-label={label}
                                    className={check.valid || loading ? '' : 'ba-invalid'}
                                    onClick={() => activate(i)}
                                >
                                    {i + 1}
                                </button>
                            );
                        })}
                    <button
                        disabled={busy}
                        onClick={removeAction}
                        aria-label={`Remove action ${current + 1} and values`}
                    >
                        {op?.label ?? fallbackLabel} <X size={14} />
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
            {review && (
                <div className="ba-tray">
                    {checks.map(({ op, tags }, i) => (
                        <div className="ba-strip" key={i}>
                            <button onClick={() => activate(i)} aria-label={`Edit action ${i + 1}`}>
                                {i + 1}. {op?.label ?? fallbackLabel}
                            </button>
                            <span>{preview(actions[i].operation, tags)}</span>
                            {op && !guidedRunnable.includes(op.id) && (
                                <small>
                                    {op.requires_approval
                                        ? 'Approval required'
                                        : op.parameters.some((p) => p.kind === 'view')
                                          ? 'Run from a verified card'
                                          : 'Preview only'}
                                </small>
                            )}
                        </div>
                    ))}
                </div>
            )}
            {error && (
                <div className="ba-invalid" role="alert">
                    {error}
                </div>
            )}
            {!review && (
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
                                : adding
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
                            if (draft && !active && next && !next.startsWith('$') && !(canAdd && next.startsWith('!')))
                                next = `$${next}`;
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
                                else removeAction();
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
            )}
            {choosingValue ? (
                <div className="ba-controls justify-between">
                    <small role="status">{busy ? 'Resolving…' : fieldLabel(choosingValue)}</small>
                    <button onClick={cancel}>Cancel</button>
                </div>
            ) : (
                <div className="ba-controls">
                    {!review && !adding && op && remaining.length > 0 && (
                        <button disabled={busy} onClick={() => reset('$')}>
                            $ Values <ChevronUp size={14} />
                        </button>
                    )}
                    {!review && !open && canAdd && (
                        <button
                            disabled={busy}
                            onClick={() => reset('!')}
                            aria-label="Add action"
                            title="Add action (!)"
                        >
                            <Plus size={15} /> Action
                        </button>
                    )}
                    <small role="status">{hint()}</small>
                    {draft && review ? (
                        <>
                            <button ref={editButton} onClick={() => activate(current)}>
                                Edit
                            </button>
                            {direct && (
                                <button
                                    className="ba-apply"
                                    disabled={!canReview}
                                    onClick={() => run(draft, checks.map((c) => c.op?.label).join(' · '))}
                                >
                                    Run{actions.length > 1 ? ` ${actions.length}` : ''}
                                </button>
                            )}
                        </>
                    ) : (
                        draft && (
                            <button className="ba-apply" disabled={!canReview} onClick={() => setReview(true)}>
                                Review{actions.length > 1 ? ` ${actions.length}` : ''}
                            </button>
                        )
                    )}
                </div>
            )}
        </div>
    );
}
