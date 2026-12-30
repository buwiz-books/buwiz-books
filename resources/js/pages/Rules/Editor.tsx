import { Head, Link, router, usePage } from '@inertiajs/react';
import { ArrowLeft, ArrowRight } from 'lucide-react';
import { useEffect, useState } from 'react';
import { fetchWorkspaceJson, postWorkspaceJson } from '@/components/review/api';
import {
    blankRuleDraft,
    buildAst,
    parseAstDraft,
    type RuleActionDraft,
    type RuleEditorDraft,
    type Stage,
} from '@/components/rules/ast';
import { ConditionBuilder } from '@/components/rules/ConditionBuilder';
import { ValueList } from '@/components/rules/ValueList';
import { LivePreview } from '@/components/rules/Scan';
import {
    astOf,
    button,
    field,
    muted,
    primary,
    revisionName,
    surface,
    targetVersion,
} from '@/components/rules/presentation';
import type { RuleIndexResponse, RuleDetailResponse, RuleMutationOutcome } from '@/components/rules/types';
import { AppLayout } from '@/layouts/AppLayout';
import { workspacePath, type SharedProps } from '@/types/books';

const stages = ['classify', 'enrich', 'review'] as const;
const label = 'grid min-w-0 gap-1.5 text-sm font-medium';
const section = 'grid min-w-0 gap-4 border-b border-slate-200 p-4 sm:p-6 dark:border-slate-700';

function Suggestions({
    data,
    actions,
    stage,
    change,
}: {
    data: RuleIndexResponse;
    actions: RuleActionDraft;
    stage: Stage;
    change: (actions: RuleActionDraft) => void;
}) {
    const update = (patch: Partial<RuleActionDraft>) => change({ ...actions, ...patch });
    return (
        <div className="grid gap-3">
            {(stage === 'classify' || actions.assignCategory) && (
                <label className={label}>
                    Category
                    <select
                        className={field}
                        value={actions.categoryAccountId}
                        onChange={(e) =>
                            update({ assignCategory: !!e.target.value, categoryAccountId: e.target.value })
                        }
                    >
                        <option value="">No suggestion</option>
                        {data.accounts
                            .filter((a) => a.is_active)
                            .map((a) => (
                                <option key={a.id} value={a.id}>
                                    {a.account_number} · {a.name}
                                </option>
                            ))}
                    </select>
                </label>
            )}
            {(stage === 'classify' || actions.assignParty) && (
                <label className={label}>
                    Party
                    <select
                        className={field}
                        value={actions.partyId}
                        onChange={(e) => update({ assignParty: !!e.target.value, partyId: e.target.value })}
                    >
                        <option value="">No suggestion</option>
                        {data.parties
                            .filter((p) => p.is_active)
                            .map((p) => (
                                <option key={p.id} value={p.id}>
                                    {p.name}
                                </option>
                            ))}
                    </select>
                </label>
            )}
            {(stage !== 'review' || actions.tags.some((tag) => tag.trim())) && (
                <fieldset className={label}>
                    <legend className="mb-1.5">Tags</legend>
                    <ValueList item="tag" values={actions.tags} change={(tags) => update({ tags })} />
                </fieldset>
            )}
            <label className={label}>
                Review status
                <select
                    className={field}
                    value={actions.routeReview ? actions.reviewRoute : ''}
                    onChange={(e) => update({ routeReview: !!e.target.value, reviewRoute: e.target.value })}
                >
                    <option value="">No suggestion</option>
                    <option value="needs_review">Needs review</option>
                    <option value="unreviewed">Unreviewed</option>
                    <option value="ready">Ready</option>
                </select>
            </label>
        </div>
    );
}

export default function Editor() {
    const { workspace, rule_id: id } = usePage<SharedProps & { rule_id: string | null }>().props;
    const slug = workspace?.slug ?? '';
    const currency = workspace?.functional_currency ?? 'PHP';
    const base = workspacePath(slug, '/rules');
    const [data, setData] = useState<RuleIndexResponse | null>(null);
    const [error, setError] = useState('');
    const [saving, setSaving] = useState(false);
    const [key, setKey] = useState(() => crypto.randomUUID());
    const [draft, setDraft] = useState<RuleEditorDraft>(() => blankRuleDraft(currency));
    const [baseVersionId, setBaseVersionId] = useState<string | null>(null);
    const title = id ? 'Edit rule' : 'New rule';
    useEffect(() => {
        let active = true;
        async function load() {
            const index = await fetchWorkspaceJson<RuleIndexResponse>(slug, '/rules');
            if (id) {
                const detail = await fetchWorkspaceJson<RuleDetailResponse>(slug, `/rules/${id}`);
                const version = targetVersion(detail.rule, detail.versions);
                const parsed = parseAstDraft(astOf(version), currency);
                if (!parsed || !version) throw new Error('This version cannot be edited here.');
                if (!('join' in parsed.condition))
                    parsed.condition = { id: crypto.randomUUID(), join: 'all', children: [parsed.condition] };
                if (active) {
                    setBaseVersionId(version.id);
                    setDraft({
                        ...parsed,
                        name: revisionName(detail.rule, version),
                        priority: String(version.priority),
                    });
                }
            }
            if (active) setData(index);
        }
        load().catch((e: Error) => {
            if (active) setError(e.message);
        });
        return () => {
            active = false;
        };
    }, [slug, id, currency]);
    function update(patch: Partial<RuleEditorDraft>) {
        setError('');
        setKey(crypto.randomUUID());
        setDraft({ ...draft, ...patch });
    }
    const priority = Number(draft.priority);
    const built = buildAst(draft);
    const hint =
        !draft.priority.trim() || !Number.isInteger(priority) || Math.abs(priority) > 1000000
            ? 'Enter a whole priority from −1,000,000 to 1,000,000.'
            : built.error;
    const request = hint ? null : JSON.stringify({ draft: { rule_id: id, ast: built.ast, priority } });
    async function save() {
        if (saving) return;
        if (!draft.name.trim()) return setError('Give this rule a name.');
        if (hint) return setError(hint);
        setSaving(true);
        try {
            const outcome = await postWorkspaceJson<RuleMutationOutcome>(
                slug,
                id ? `/rules/${id}/revisions` : '/rules',
                {
                    ast: built.ast,
                    priority,
                    name: draft.name.trim(),
                    ...(id && { base_version_id: baseVersionId }),
                    idempotency_key: `rule-editor-${key}`,
                },
                'You cannot draft rules.',
            );
            router.visit(`${base}?rule=${outcome.rule_id}`);
        } catch (e) {
            setError((e as Error).message);
            setSaving(false);
        }
    }
    return (
        <AppLayout>
            <Head title={title} />
            <div className="mx-auto max-w-6xl p-3 text-slate-950 sm:p-7 dark:text-slate-100">
                <Link className={`${muted} inline-flex items-center gap-1 hover:underline`} href={base}>
                    <ArrowLeft size={16} />
                    Rules
                </Link>
                <h1 className="my-4 text-2xl font-bold tracking-tight">{title}</h1>
                {!data ? (
                    <p role="status">{error || 'Loading rule options…'}</p>
                ) : (
                    <div className="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_20rem]">
                        <form
                            className={surface}
                            onSubmit={(e) => {
                                e.preventDefault();
                                void save();
                            }}
                        >
                            <fieldset disabled={saving} className="min-w-0">
                                <div className={section}>
                                    <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_7rem]">
                                        <label className={label}>
                                            Rule name
                                            <input
                                                className={field}
                                                placeholder="e.g. Meralco bills"
                                                required
                                                value={draft.name}
                                                onChange={(e) => update({ name: e.target.value })}
                                            />
                                        </label>
                                        <label className={label}>
                                            Priority
                                            <input
                                                className={field}
                                                type="number"
                                                min={-1000000}
                                                max={1000000}
                                                required
                                                value={draft.priority}
                                                onChange={(e) => update({ priority: e.target.value })}
                                            />
                                        </label>
                                    </div>
                                    <fieldset className="min-w-0">
                                        <legend className="mb-2 text-sm font-medium">Run at stage</legend>
                                        <div className="flex items-center gap-1 sm:gap-2">
                                            {stages.map((stage, i) => (
                                                <div key={stage} className="flex flex-1 items-center gap-1 sm:gap-2">
                                                    {i > 0 && <ArrowRight size={15} className="hidden sm:block" />}
                                                    <button
                                                        type="button"
                                                        aria-pressed={stage === draft.stage}
                                                        className={`${button} grow px-1 capitalize aria-pressed:border-emerald-700 aria-pressed:bg-emerald-50 aria-pressed:text-emerald-900 dark:aria-pressed:bg-emerald-950 dark:aria-pressed:text-emerald-200`}
                                                        onClick={() => update({ stage })}
                                                    >
                                                        {stage}
                                                    </button>
                                                </div>
                                            ))}
                                        </div>
                                        <p className={`${muted} mt-2`}>
                                            {draft.stage === 'classify'
                                                ? 'Match the transaction and its source.'
                                                : draft.stage === 'enrich'
                                                  ? 'Use earlier suggestions to add tags or route for review.'
                                                  : 'Route for review using the transaction and earlier suggestions.'}
                                        </p>
                                    </fieldset>
                                </div>
                                <div className={section}>
                                    <h2 className="font-bold">When</h2>
                                    <ConditionBuilder
                                        node={draft.condition}
                                        data={data}
                                        currency={currency}
                                        ruleId={id}
                                        stage={draft.stage}
                                        change={(condition) => update({ condition })}
                                    />
                                </div>
                                <div className={section}>
                                    <h2 className="font-bold">Then suggest</h2>
                                    <Suggestions
                                        data={data}
                                        stage={draft.stage}
                                        actions={draft.actions}
                                        change={(actions) => update({ actions })}
                                    />
                                </div>
                            </fieldset>
                            <div className="sticky bottom-0 z-10 rounded-b-xl border-t border-slate-200 bg-white p-3 sm:p-4 dark:border-slate-700 dark:bg-slate-900">
                                {error && (
                                    <p role="alert" className="mb-2 text-sm text-red-700 dark:text-red-300">
                                        {error}
                                    </p>
                                )}
                                <div className="flex flex-wrap items-center justify-end gap-3">
                                    <span className={`${muted} mr-auto`}>Requires approval before use.</span>
                                    <Link href={base} className="text-sm hover:underline">
                                        Cancel
                                    </Link>
                                    <button className={primary} disabled={saving}>
                                        {saving ? 'Saving…' : id ? 'Save revision' : 'Save draft'}
                                    </button>
                                </div>
                            </div>
                        </form>
                        <LivePreview slug={slug} data={data} request={request} hint={hint} />
                    </div>
                )}
            </div>
        </AppLayout>
    );
}
