import { useEffect, useState } from 'react';
import { ScanLine } from 'lucide-react';
import { postWorkspaceJson } from '@/components/review/api';
import { AiModelMissing, AiTurnedOff } from '@/components/shared/AiNotice';
import { formatMoney } from '@/lib/money';
import { AI_DAY_LIMITS } from '@/types/ai';
import { button, field, listText, muted, nameOf, surface } from './presentation';
import type { RuleIndexResponse } from './types';

interface Snapshot {
    ingestion_item_id: string;
    item_version: number;
    envelope_version: number;
    row: {
        description_normalized: string;
        reference_normalized: string | null;
        source_channel: string;
        content_type: string | null;
        amount: string;
        currency_code: string;
        transaction_date: string;
    };
    matched: string[];
    missing: Record<string, string[]>;
    effects: {
        action_family: string;
        target_account_id: string | null;
        target_party_id: string | null;
        tags: string[];
        target_review_state: string | null;
    }[];
    conflicts: { family: string; hashes: string[] }[];
}
interface Result {
    skipped: number;
    rules: { draft?: boolean; rule_id?: string; version?: number; hash: string; stage: string }[];
    rows: Snapshot[];
    ai?: { model?: string; note?: { evidence: string; explanation: string }; error?: string };
}
interface Props {
    slug: string;
    data: RuleIndexResponse;
}

function Trace({ snapshot, result, data }: { snapshot: Snapshot; result: Result; data: RuleIndexResponse }) {
    const row = snapshot.row;
    return (
        <div className="grid gap-3 py-3 text-sm wrap-anywhere">
            <div className={muted}>
                {row.transaction_date} · {row.source_channel.replaceAll('_', ' ')} ·{' '}
                {row.content_type ?? 'Unknown format'}
                {row.reference_normalized && <div>Reference: {row.reference_normalized}</div>}
                <div className="text-xs">
                    Item v{snapshot.item_version} · Envelope v{snapshot.envelope_version}
                </div>
            </div>
            {snapshot.conflicts.map((c) => (
                <p key={c.family} className="font-semibold text-amber-800 dark:text-amber-300">
                    Conflicting {c.family.replace('assign_', '')} suggestions withheld. Review required.
                </p>
            ))}
            {!snapshot.matched.length && <p>No matching rules.</p>}
            {snapshot.effects.map((effect) => (
                <div key={effect.action_family} className="font-medium">
                    {effect.target_account_id
                        ? `Category: ${data.accounts.find((a) => a.id === effect.target_account_id)?.name ?? effect.target_account_id}`
                        : effect.target_party_id
                          ? `Party: ${data.parties.find((p) => p.id === effect.target_party_id)?.name ?? effect.target_party_id}`
                          : effect.tags.length
                            ? `Tags: ${listText(effect.tags)}`
                            : `Route: ${effect.target_review_state?.replaceAll('_', ' ')}`}
                </div>
            ))}
            {['classify', 'enrich', 'review'].map((stage) => {
                const rules = result.rules.filter((rule) => rule.stage === stage);
                if (!rules.length) return null;
                return (
                    <div key={stage}>
                        <h4 className="mb-1 text-xs font-bold tracking-wide uppercase">{stage}</h4>
                        {rules.map((rule) => (
                            <div
                                key={rule.draft ? 'draft' : rule.rule_id}
                                className="flex flex-wrap justify-between gap-1 py-1"
                            >
                                <span>
                                    {rule.draft
                                        ? 'This draft'
                                        : `${nameOf(data.rules.find((r) => r.id === rule.rule_id))} · v${rule.version}`}
                                </span>
                                <span
                                    className={
                                        snapshot.matched.includes(rule.hash)
                                            ? 'font-semibold text-emerald-800 dark:text-emerald-300'
                                            : muted
                                    }
                                >
                                    {snapshot.conflicts.some((c) => c.hashes.includes(rule.hash))
                                        ? 'Conflict'
                                        : snapshot.matched.includes(rule.hash)
                                          ? 'Matched'
                                          : snapshot.missing[rule.hash]
                                            ? `Missing: ${snapshot.missing[rule.hash].join(', ').replaceAll('_', ' ')}`
                                            : 'Skipped'}
                                </span>
                            </div>
                        ))}
                    </div>
                );
            })}
        </div>
    );
}

function caption({ row }: Snapshot) {
    return `${row.description_normalized} · ${formatMoney(row.amount, row.currency_code)}`;
}

function SkippedRows({ result }: { result: Result | null }) {
    if (!result?.skipped) return null;
    return (
        <p role="status" className="text-sm text-amber-800 dark:text-amber-300">
            Skipped {result.skipped} recent {result.skipped === 1 ? 'transaction' : 'transactions'} with unsupported
            input. Check the staged data in Review.
        </p>
    );
}

export function LivePreview({ slug, data, request, hint }: Props & { request: string | null; hint?: string }) {
    const [result, setResult] = useState<Result | null>(null);
    const [error, setError] = useState('');
    useEffect(() => {
        setResult(null);
        setError('');
        if (!request) return;
        let active = true;
        const timer = setTimeout(() => {
            postWorkspaceJson<Result>(slug, '/rules/scans', JSON.parse(request), 'You cannot test rules.')
                .then((response) => {
                    if (active) setResult(response);
                })
                .catch((e: Error) => {
                    if (active) setError(e.message);
                });
        }, 400);
        return () => {
            active = false;
            clearTimeout(timer);
        };
    }, [request, slug]);
    const draft = result?.rules.find((rule) => rule.draft);
    const matches = result?.rows.filter((s) => draft && s.matched.includes(draft.hash)).length;
    return (
        <aside
            className={`${surface} self-start p-4 xl:sticky xl:top-6 xl:max-h-[calc(100vh-3rem)] xl:overflow-y-auto`}
        >
            <h2 className="font-bold">Live preview</h2>
            <p className={`${muted} my-2`} aria-live="polite">
                {hint ||
                    error ||
                    (!result
                        ? 'Checking recent transactions…'
                        : !result.rows.length
                          ? result.skipped
                              ? 'No recent transactions could be checked.'
                              : 'Stage a transaction to see matches here.'
                          : `${matches} of ${result.rows.length} recent transactions match this draft.`)}
            </p>
            <SkippedRows result={result} />
            {result?.rows.map((snapshot) => (
                <details
                    key={snapshot.ingestion_item_id}
                    className="border-t border-slate-200 py-3 text-sm dark:border-slate-700"
                >
                    <summary className="cursor-pointer wrap-anywhere">
                        {caption(snapshot)}{' '}
                        <span className="block pt-1 font-semibold">
                            {draft && snapshot.matched.includes(draft.hash) ? 'Matches' : 'No match'}
                            {snapshot.conflicts.length > 0 ? ' · Conflict' : ''}
                        </span>
                    </summary>
                    <Trace result={result} data={data} snapshot={snapshot} />
                </details>
            ))}
            <p className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                Includes enabled rules. No AI calls or saved tests.
            </p>
        </aside>
    );
}

export function Scan({ slug, data }: Props) {
    const [result, setResult] = useState<Result | null>(null);
    const [selected, setSelected] = useState('');
    const [explained, setExplained] = useState<Result | null>(null);
    const [error, setError] = useState('');
    const [busy, setBusy] = useState(false);
    useEffect(() => {
        postWorkspaceJson<Result>(slug, '/rules/scans', {}, 'You cannot scan transactions.')
            .then((response) => {
                setResult(response);
                setSelected(response.rows[0]?.ingestion_item_id ?? '');
            })
            .catch((e: Error) => setError(e.message));
    }, [slug]);
    const snapshot = explained?.rows[0] ?? result?.rows.find((s) => s.ingestion_item_id === selected);
    const ai = explained?.ai;
    async function explain() {
        setBusy(true);
        setError('');
        setExplained(null);
        try {
            setExplained(
                await postWorkspaceJson<Result>(
                    slug,
                    '/rules/scans',
                    { item_id: selected, explain: true },
                    'You cannot scan transactions.',
                ),
            );
        } catch (e) {
            setError((e as Error).message);
        } finally {
            setBusy(false);
        }
    }
    return (
        <div className={`${surface} p-4`}>
            {error && <p role="alert">{error}</p>}
            {!error && !result && <p>Loading recent transactions…</p>}
            <SkippedRows result={result} />
            {result && !snapshot && !result.skipped && <p>Stage a transaction in Review to scan it here.</p>}
            {result && snapshot && (
                <>
                    <label className="grid gap-2 font-semibold">
                        Recent transactions
                        <select
                            className={`${field} w-full`}
                            value={selected}
                            disabled={busy}
                            onChange={(e) => {
                                setSelected(e.target.value);
                                setExplained(null);
                                setError('');
                            }}
                        >
                            {result.rows.map((s) => (
                                <option key={s.ingestion_item_id} value={s.ingestion_item_id}>
                                    {caption(s)}
                                </option>
                            ))}
                        </select>
                    </label>
                    <Trace result={explained ?? result} data={data} snapshot={snapshot} />
                    <div className="grid gap-3 border-t border-slate-200 pt-4 dark:border-slate-700">
                        <p className={muted}>
                            Send this description, reference and rule outcome to your workspace AI for an explanation.
                            No changes to the books.
                        </p>
                        <button type="button" disabled={busy} className={button} onClick={() => void explain()}>
                            <ScanLine size={17} />
                            {busy ? 'Scanning…' : 'Explain with AI'}
                        </button>
                        <div aria-live="polite" className="text-sm">
                            {ai?.note && (
                                <>
                                    <p className="mb-1 font-semibold">AI suggestion · {ai.model}</p>
                                    <q>{ai.note.evidence}</q>
                                    <p>{ai.note.explanation}</p>
                                </>
                            )}
                            {ai?.error && (
                                <p>
                                    {ai.error === 'unconfigured' ? (
                                        <AiModelMissing />
                                    ) : ai.error === 'turned_off' ? (
                                        <AiTurnedOff>
                                            AI notes are turned off for this workspace. The rule result above still
                                            applies.
                                        </AiTurnedOff>
                                    ) : ai.error === 'no_price' ? (
                                        'No AI model has a price yet. Ask an admin to add the prices in AI settings. The rule result above still applies.'
                                    ) : AI_DAY_LIMITS[ai.error] ? (
                                        `${AI_DAY_LIMITS[ai.error]} The rule result above still applies.`
                                    ) : (
                                        `AI explanation unavailable (${ai.error.replaceAll('_', ' ')}). The rule result above still applies.`
                                    )}
                                </p>
                            )}
                        </div>
                    </div>
                </>
            )}
        </div>
    );
}
