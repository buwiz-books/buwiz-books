import { useEffect, useId, useRef, useState } from 'react';
import type { PendingChoice } from './activity';
import { startsFromPicker, type Calendar, type TmpOperation } from './operations';
import { candidates, fieldLabel, resolveTag, type Literal, type Tag } from './tokens';
import { PeriodPicker } from './PeriodPicker';
import { TokenOptions } from './TokenOptions';

interface Props {
    slug: string;
    choice: PendingChoice;
    operations: TmpOperation[];
    runnable: string[];
    calendar?: Calendar;
    loading: boolean;
    answer: (value: Tag | string) => void;
    dismiss: () => void;
}

export function QuestionPicker({ slug, choice, operations, runnable, calendar, loading, answer, dismiss }: Props) {
    const id = useId();
    const [query, setQuery] = useState('');
    const [records, setRecords] = useState<Awaited<ReturnType<typeof candidates>>>([]);
    const [error, setError] = useState('');
    const [busy, setBusy] = useState(false);
    const resolving = useRef<AbortController | null>(null);
    const available = operations.filter((op) => runnable.includes(op.id));
    const op = 'operation' in choice ? available.find((o) => o.id === choice.operation) : undefined;
    const name = choice.missing.find((key) => key !== 'period') ?? 'period';
    const field = op?.parameters.find((f) => f.name === name);
    const period = op?.controls[name]?.period;
    const options =
        'operations' in choice
            ? available.filter((o) => startsFromPicker(o) && choice.operations.some((key) => key === o.id))
            : [];
    useEffect(() => () => resolving.current?.abort(), []);
    useEffect(() => {
        if (!op || !field || period) return;
        if (!query && choice.candidates.length) return;
        const controller = new AbortController();
        const timer = setTimeout(() => {
            void candidates({ slug, operation: op.id, field }, query, controller.signal)
                .then((rows) => {
                    if (!controller.signal.aborted) setRecords(rows);
                })
                .catch(() => {
                    if (!controller.signal.aborted) setError('Could not look up records. Try another search.');
                });
        }, 180);
        return () => {
            clearTimeout(timer);
            controller.abort();
        };
    }, [slug, op, field, query, period, choice]);
    async function pick(value: Literal) {
        if (!op || !field || resolving.current) return;
        const controller = new AbortController();
        resolving.current = controller;
        setBusy(true);
        setError('');
        try {
            const tag = await resolveTag({ slug, operation: op.id, field }, value, controller.signal);
            if (!controller.signal.aborted) answer(tag);
        } catch {
            if (!controller.signal.aborted) {
                resolving.current = null;
                setBusy(false);
                setError('Books couldn’t confirm that selection. Choose another value.');
            }
        }
    }
    const rows = !query && choice.candidates.length ? choice.candidates : records;
    return (
        <section className="ba-guided ba-answer" aria-label="Complete activity">
            <div className="flex items-center justify-between">
                <strong>
                    {field ? `Choose ${fieldLabel(field).toLowerCase()}` : 'Which activity should Books check?'}
                </strong>
                <button
                    onClick={() => {
                        resolving.current?.abort();
                        dismiss();
                    }}
                >
                    Dismiss
                </button>
            </div>
            {loading ? (
                <small role="status">Loading choices…</small>
            ) : options.length ? (
                options.map((o) => (
                    <button key={o.id} onClick={() => answer(o.id)}>
                        {o.label}
                    </button>
                ))
            ) : !field || !calendar ? (
                <small role="status">No activity choices available.</small>
            ) : period ? (
                <PeriodPicker
                    calendar={calendar}
                    limits={period}
                    query=""
                    index={-1}
                    reset={() => setError('')}
                    pick={(value) => void pick(value)}
                    busy={busy}
                />
            ) : (
                <>
                    <input
                        type="search"
                        aria-label={`Search ${name}`}
                        placeholder="Search by name or number"
                        value={query}
                        disabled={busy}
                        onChange={(e) => {
                            setRecords([]);
                            setError('');
                            setQuery(e.target.value);
                        }}
                    />
                    <TokenOptions
                        id={id}
                        label={fieldLabel(field)}
                        position={-1}
                        busy={busy}
                        empty={error ? '' : 'Search for a matching record.'}
                        options={rows.map((row) => ({
                            label: row.label,
                            detail: row.detail,
                            select: () => void pick({ id: row.value }),
                        }))}
                    />
                </>
            )}
            {error && (
                <small role="alert" className="ba-invalid">
                    {error}
                </small>
            )}
        </section>
    );
}
