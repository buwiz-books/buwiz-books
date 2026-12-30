import { Plus, X } from 'lucide-react';
import { MultiCheckboxCombobox } from '@/components/ui/MultiCheckboxCombobox';
import { ValueList } from './ValueList';
import {
    blankPredicate,
    changeJoin,
    changeOperator,
    conditionDepth,
    FIELD_CONFIGS,
    comparison,
    type ConditionDraft,
    type PredicateDraft,
    type Stage,
} from './ast';
import { astOf, field, muted, nameOf } from './presentation';
import type { RuleIndexResponse } from './types';

interface Props {
    node: ConditionDraft;
    data: RuleIndexResponse;
    stage: Stage;
    currency: string;
    ruleId: string | null;
    change: (node: ConditionDraft) => void;
    remove?: () => void;
    depth?: number;
}

const families: Record<string, string> = {
    prior_category: 'assign_category',
    prior_party: 'assign_party',
    prior_tag: 'add_tag',
};
const link =
    'inline-flex cursor-pointer items-center gap-1 rounded py-2 text-sm font-semibold text-emerald-800 hover:underline dark:text-emerald-300';

export function ConditionBuilder(props: Props) {
    const { node, data, stage, change, remove, depth = 1, currency } = props;
    const removeButton = remove && (
        <button
            type="button"
            className="cursor-pointer rounded-lg p-2 hover:bg-rose-100 dark:hover:bg-rose-950/40 hover:text-rose-900 dark:hover:text-rose-300"
            aria-label={`Remove ${'join' in node ? 'group' : 'condition'}`}
            onClick={remove}
        >
            <X size={16} />
        </button>
    );
    if ('join' in node) {
        const update = (children: ConditionDraft[]) => change({ ...node, children });
        const only = node.join === 'not';
        return (
            <div
                className={
                    depth === 1
                        ? ''
                        : 'min-w-0 rounded-lg border-l-2 border-emerald-600 bg-slate-100/70 p-2 sm:p-3 dark:bg-slate-800'
                }
            >
                <div className="mb-2 flex flex-wrap items-center gap-2">
                    <select
                        aria-label="Condition group"
                        className={`${field} font-semibold`}
                        value={node.join}
                        onChange={(e) => {
                            const join = e.target.value as 'all' | 'any' | 'not';
                            change(changeJoin(node, join));
                        }}
                    >
                        <option value="all">All · AND</option>
                        <option value="any">Any · OR</option>
                        <option value="not" disabled={!only && depth + conditionDepth(node) > 8}>
                            Not
                        </option>
                    </select>
                    <span className={`${muted} grow`}>{only ? 'Invert the match' : 'of these conditions'}</span>
                    {removeButton}
                </div>
                <div className="grid min-w-0 gap-2">
                    {node.children.map((child, i) => (
                        <ConditionBuilder
                            key={child.id}
                            {...props}
                            node={child}
                            depth={depth + 1}
                            change={(next) => update(node.children.map((c, j) => (i === j ? next : c)))}
                            remove={
                                node.children.length > 1
                                    ? () => update(node.children.filter((c) => c.id !== child.id))
                                    : undefined
                            }
                        />
                    ))}
                </div>
                {!only && (
                    <div className="mt-1 flex flex-wrap gap-x-4">
                        <button
                            type="button"
                            className={link}
                            onClick={() => update([...node.children, blankPredicate(currency)])}
                        >
                            <Plus size={15} />
                            Condition
                        </button>
                        {depth < 7 && (
                            <button
                                type="button"
                                className={link}
                                onClick={() =>
                                    update([
                                        ...node.children,
                                        { id: crypto.randomUUID(), join: 'any', children: [blankPredicate(currency)] },
                                    ])
                                }
                            >
                                <Plus size={15} />
                                Group
                            </button>
                        )}
                    </div>
                )}
            </div>
        );
    }
    const config = FIELD_CONFIGS[node.field];
    const edit = (patch: Partial<PredicateDraft>) => change({ ...node, ...patch });
    const prior = families[node.field];
    const options =
        node.field === 'financial_account_id'
            ? data.financial_accounts
            : node.field === 'prior_category'
              ? data.accounts
              : node.field === 'prior_party'
                ? data.parties
                : config.options?.map((id) => ({ id, name: id.replaceAll('_', ' ') }));
    const list = node.op === 'in';
    const producers = prior
        ? data.versions.filter((version) => {
              if (
                  version.rule_id === props.ruleId ||
                  !data.rules.some((r) => r.status === 'enabled' && r.current_enabled_version_id === version.id)
              )
                  return false;
              const ast = astOf(version);
              return (
                  ast &&
                  (!ast.stage || ast.stage === 'classify' || (ast.stage === 'enrich' && stage === 'review')) &&
                  Array.isArray(ast.actions) &&
                  ast.actions.some(
                      (action) =>
                          action && typeof action === 'object' && !Array.isArray(action) && action.family === prior,
                  )
              );
          })
        : [];
    return (
        <div className="min-w-0 space-y-2">
            <div className="flex flex-wrap items-start gap-2">
                <select
                    aria-label="Match field"
                    className={`${field} flex-[1_1_135px]`}
                    value={node.field}
                    onChange={(e) => {
                        const key = e.target.value;
                        const next = FIELD_CONFIGS[key];
                        change({
                            ...blankPredicate(currency),
                            id: node.id,
                            field: key,
                            op: next.operators[0],
                            value: next.options?.[0] ?? '',
                        });
                    }}
                >
                    {Object.entries(FIELD_CONFIGS)
                        .filter(([key]) => stage !== 'classify' || !families[key] || key === node.field)
                        .map(([key, option]) => (
                            <option key={key} value={key}>
                                {option.label}
                            </option>
                        ))}
                </select>
                <select
                    aria-label="Comparison"
                    className={`${field} flex-[1_1_113px]`}
                    value={node.op}
                    onChange={(e) => change(changeOperator(node, e.target.value))}
                >
                    {config.operators.map((op) => (
                        <option key={op} value={op}>
                            {comparison(node.field, op)}
                        </option>
                    ))}
                </select>
                {!['is_null', 'is_not_null'].includes(node.op) && (
                    <div className="flex min-w-0 flex-[2_1_145px] flex-wrap gap-1">
                        {node.field === 'amount' && (
                            <input
                                aria-label="Currency"
                                className={`${field} w-16`}
                                maxLength={3}
                                value={node.currency}
                                onChange={(e) => edit({ currency: e.target.value.toUpperCase() })}
                            />
                        )}
                        {list && options && config.type === 'enum' && node.field !== 'currency_code' ? (
                            <MultiCheckboxCombobox
                                ariaLabel="Match values"
                                className="min-w-0 flex-1"
                                options={[
                                    ...options.map(({ id, name }) => ({ value: id, label: name })),
                                    ...node.values
                                        .filter((value) => !options.some((option) => option.id === value))
                                        .map((value) => ({ value, label: value })),
                                ]}
                                values={node.values}
                                onChange={(values) => edit({ values })}
                            />
                        ) : list ? (
                            <ValueList
                                item="value"
                                values={node.values}
                                change={(values) => edit({ values })}
                                type={config.type === 'date' ? 'date' : 'text'}
                                suggestions={config.type === 'uuid' ? options : undefined}
                            />
                        ) : options ? (
                            <select
                                aria-label="Match value"
                                className={`${field} flex-1`}
                                value={node.value}
                                onChange={(e) => edit({ value: e.target.value })}
                            >
                                <option value="">Choose…</option>
                                {options.map((option) => (
                                    <option key={option.id} value={option.id}>
                                        {option.name}
                                    </option>
                                ))}
                                {node.value && !options.some((o) => o.id === node.value) && (
                                    <option value={node.value}>{node.value}</option>
                                )}
                            </select>
                        ) : (
                            <input
                                className={`${field} min-w-20 flex-1`}
                                aria-label="Match value"
                                type={config.type === 'date' ? 'date' : 'text'}
                                value={node.value}
                                onChange={(e) => edit({ value: e.target.value })}
                                placeholder={
                                    node.field === 'content_type'
                                        ? 'application/pdf'
                                        : node.field === 'amount'
                                          ? '-54.20'
                                          : 'Value'
                                }
                            />
                        )}
                        {node.op === 'date_between' && (
                            <input
                                type="date"
                                aria-label="End date"
                                className={field}
                                value={node.valueEnd}
                                onChange={(e) => edit({ valueEnd: e.target.value })}
                            />
                        )}
                    </div>
                )}
                {removeButton}
            </div>
            {node.field === 'amount' && <p className={muted}>Use negative amounts for outflows.</p>}
            {prior && (
                <label className={`${muted} flex flex-wrap items-center gap-2`}>
                    Use result from
                    <select
                        className={`${field} grow`}
                        value={node.producer ?? ''}
                        onChange={(e) => edit({ producer: e.target.value || undefined })}
                    >
                        <option value="">Any earlier rule</option>
                        {node.producer && !producers.some((v) => v.canonical_sha256 === node.producer) && (
                            <option value={node.producer}>Unavailable · choose another rule</option>
                        )}
                        {producers.map((v) => (
                            <option key={v.id} value={v.canonical_sha256}>
                                {nameOf(data.rules.find((r) => r.id === v.rule_id))} · v{v.version_number}
                            </option>
                        ))}
                    </select>
                </label>
            )}
        </div>
    );
}
