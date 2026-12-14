import { Search, X, ChevronRight } from 'lucide-react';
import { useState } from 'react';
import {
    astOf,
    button,
    conditionText,
    field,
    groups,
    inQueue,
    muted,
    nameOf,
    surface,
    targetVersion,
} from './presentation';
import { actionSummary, StatusBadge } from './summary';
import type { RuleIndexResponse } from './types';

const tabs = [
    ['', 'All rules'],
    ['pending_approval', 'Pending'],
    ['draft', 'Drafts'],
    ['enabled', 'Enabled'],
    ['disabled', 'Disabled'],
];
const steps: Record<string, string> = {
    pending_approval: 'Review',
    approved: 'Enable',
    draft: 'Test',
    rejected: 'Revise',
};

interface Props {
    data: RuleIndexResponse;
    canDraft: boolean;
    canPost: boolean;
    open: (id: string, tab: string) => void;
}

export function Queue({ data, canDraft, canPost, open }: Props) {
    const [query, setQuery] = useState('');
    const [status, setStatus] = useState('');
    const [stage, setStage] = useState('');
    const [test, setTest] = useState('');
    const [sort, setSort] = useState('Updated');
    function clear() {
        setQuery('');
        setStatus('');
        setStage('');
        setTest('');
    }
    const rows = data.rules
        .map((rule) => {
            const version = targetVersion(
                rule,
                data.versions.filter((v) => v.rule_id === rule.id),
            );
            const ast = astOf(version);
            const summary = data.simulation_summaries.find(
                (s) => s.rule_id === rule.id && s.rule_version_id === version?.id,
            );
            return {
                rule,
                version,
                summary,
                stage: typeof ast?.stage === 'string' ? ast.stage : 'classify',
                condition: conditionText(ast?.condition, data),
                name: nameOf(rule),
                action: actionSummary(version, data.accounts, data.parties),
                state: rule.revision_status ?? rule.status,
            };
        })
        .filter(
            (row) =>
                (!stage || row.stage === stage) &&
                (!test || test === (row.summary ? (row.summary.conflict_count ? 'conflict' : 'tested') : 'untested')) &&
                [row.name, row.action, row.condition, row.state, row.rule.rule_origin]
                    .join(' ')
                    .toLowerCase()
                    .includes(query.trim().toLowerCase()),
        );
    const visible = rows.filter((row) => inQueue(row.rule, status));
    if (sort === 'Name') visible.sort((a, b) => a.name.localeCompare(b.name));
    if (sort === 'Priority') visible.sort((a, b) => (b.version?.priority ?? 0) - (a.version?.priority ?? 0));
    return (
        <div className={`${surface} overflow-hidden`}>
            <div className="flex flex-wrap gap-x-4 border-b border-slate-200 px-4 dark:border-slate-700">
                {tabs.map(([key, title]) => (
                    <button
                        key={key}
                        className="flex cursor-pointer items-center gap-1.5 border-b-2 border-transparent py-3 text-sm font-medium text-slate-600 hover:text-emerald-700 aria-pressed:border-emerald-700 aria-pressed:text-emerald-800 dark:text-slate-300 dark:aria-pressed:border-emerald-400 dark:aria-pressed:text-emerald-300"
                        aria-pressed={key === status}
                        onClick={() => setStatus(key)}
                    >
                        {title}
                        <span className="rounded-md bg-slate-100 px-1.5 py-0.5 text-xs tabular-nums dark:bg-slate-800">
                            {rows.filter((row) => inQueue(row.rule, key)).length}
                        </span>
                    </button>
                ))}
            </div>
            <div className="flex flex-wrap items-center gap-2 p-3 sm:p-4">
                <label className="relative min-w-0 flex-[1_1_15rem]">
                    <Search size={17} className="absolute top-3 left-3 text-slate-500" />
                    <input
                        type="search"
                        aria-label="Search rules"
                        placeholder="Search rules or suggestions"
                        className={`${field} w-full pl-9`}
                        value={query}
                        onChange={(e) => setQuery(e.target.value)}
                    />
                </label>
                <select aria-label="Stage" className={field} value={stage} onChange={(e) => setStage(e.target.value)}>
                    <option value="">All stages</option>
                    <option value="classify">Classify</option>
                    <option value="enrich">Enrich</option>
                    <option value="review">Review</option>
                </select>
                <select
                    aria-label="Test results"
                    className={field}
                    value={test}
                    onChange={(e) => setTest(e.target.value)}
                >
                    <option value="">All tests</option>
                    <option value="untested">Not tested</option>
                    <option value="tested">No conflicts</option>
                    <option value="conflict">Conflicts</option>
                </select>
                <select
                    aria-label="Sort within groups"
                    className={field}
                    value={sort}
                    onChange={(e) => setSort(e.target.value)}
                >
                    {['Updated', 'Name', 'Priority'].map((key) => (
                        <option key={key} value={key}>
                            Sort: {key}
                        </option>
                    ))}
                </select>
                {(query || stage || status || test) && (
                    <button className={button} onClick={clear}>
                        <X size={14} />
                        Clear
                    </button>
                )}
            </div>
            {!visible.length ? (
                <div className="border-t border-slate-200 px-4 py-16 text-center dark:border-slate-700">
                    <h2 className="font-semibold">{data.rules.length ? 'No matching rules' : 'No rules yet'}</h2>
                    <p className={`${muted} mt-2`}>
                        {data.rules.length
                            ? 'Clear a filter or try another search.'
                            : canDraft
                              ? 'Choose New rule to suggest how to handle recurring transactions.'
                              : 'Workspace rules will appear here.'}
                    </p>
                </div>
            ) : (
                <table className="w-full table-fixed text-left text-sm" aria-label="Rules">
                    <thead className="hidden text-xs font-medium text-slate-600 md:table-header-group dark:text-slate-400">
                        <tr>
                            <th className="w-[33%] px-4 py-3">Rule</th>
                            <th className="w-[21%] p-2">Suggestion</th>
                            <th className="w-[18%] p-2">Status</th>
                            <th className="p-2">Test matches</th>
                            <th className="p-2">Next step</th>
                        </tr>
                    </thead>
                    {groups.map((group) => {
                        const items = visible.filter((row) => group.states.includes(row.state));
                        if (!items.length) return null;
                        return (
                            <tbody key={group.title} className="block md:table-row-group">
                                <tr className="block md:table-row">
                                    <th
                                        scope="rowgroup"
                                        colSpan={5}
                                        className="block border-y border-slate-200 bg-slate-50 px-4 py-2 text-xs font-semibold md:table-cell dark:border-slate-700 dark:bg-slate-800"
                                    >
                                        {group.title}{' '}
                                        <span className="ml-1 text-slate-500 dark:text-slate-400">{items.length}</span>
                                    </th>
                                </tr>
                                {items.map(
                                    ({ rule, version, summary, name, condition, action, state, stage: runAt }) => {
                                        const step =
                                            !canDraft || (!canPost && state === 'approved')
                                                ? 'View'
                                                : (steps[state] ?? 'Inspect');
                                        return (
                                            <tr
                                                key={rule.id}
                                                className="grid cursor-pointer grid-cols-[minmax(0,1fr)_auto] items-center gap-2 border-b border-slate-100 p-3 wrap-anywhere last:border-0 hover:bg-emerald-50/50 md:table-row dark:border-slate-800 dark:hover:bg-slate-800/70"
                                                onClick={() => open(rule.id, 'Review')}
                                            >
                                                <td className="col-span-2 md:p-4">
                                                    <button className="cursor-pointer text-left font-semibold hover:underline">
                                                        {name}
                                                    </button>
                                                    <p className={`${muted} mt-1 line-clamp-2`}>
                                                        <span className="capitalize">{runAt}</span> · {condition}
                                                    </p>
                                                    {sort === 'Priority' && (
                                                        <p className={muted}>Priority {version?.priority}</p>
                                                    )}
                                                </td>
                                                <td className="col-span-2 first-letter:uppercase md:p-2">{action}</td>
                                                <td className="md:p-2">
                                                    <StatusBadge status={state} />
                                                    {rule.revision_status && (
                                                        <p className="mt-1 text-xs">
                                                            Revision · original {rule.status}
                                                        </p>
                                                    )}
                                                </td>
                                                <td className={`${muted} md:p-2`}>
                                                    {summary ? (
                                                        <button
                                                            className="cursor-pointer text-left tabular-nums hover:underline"
                                                            onClick={(e) => {
                                                                e.stopPropagation();
                                                                open(rule.id, 'Test');
                                                            }}
                                                        >
                                                            {summary.match_count} of {summary.evaluation_count}
                                                            <progress
                                                                className="mt-1 block h-1 w-14 accent-emerald-700"
                                                                value={summary.match_count}
                                                                max={summary.evaluation_count}
                                                            />
                                                            {!!summary.conflict_count && (
                                                                <span className="text-amber-800 dark:text-amber-300">
                                                                    Conflicts: {summary.conflict_count}
                                                                </span>
                                                            )}
                                                        </button>
                                                    ) : (
                                                        'Not tested'
                                                    )}
                                                </td>
                                                <td className="col-span-2 md:p-2">
                                                    <button
                                                        className="flex cursor-pointer items-center gap-1 py-2 font-semibold text-emerald-800 hover:underline dark:text-emerald-300"
                                                        onClick={(e) => {
                                                            e.stopPropagation();
                                                            open(rule.id, step === 'Test' ? 'Test' : 'Review');
                                                        }}
                                                    >
                                                        {step}
                                                        <ChevronRight size={15} />
                                                    </button>
                                                </td>
                                            </tr>
                                        );
                                    },
                                )}
                            </tbody>
                        );
                    })}
                </table>
            )}
        </div>
    );
}
