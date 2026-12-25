import { FIELD_CONFIGS, comparison, type JsonObject } from './ast';
import type { BusinessRule, BusinessRuleVersion, RuleIndexResponse, RuleSimulationSummary } from './types';
import type { JsonValue } from '@/types/books';

export const field =
    'min-w-0 max-w-full rounded-lg bg-white dark:bg-slate-900 border border-slate-300 dark:border-slate-700 px-3 py-2 text-sm font-normal focus:outline-2 focus:outline-emerald-600';
export const button = `${field} cursor-pointer inline-flex items-center justify-center gap-2 font-medium hover:bg-slate-50 dark:hover:bg-slate-800 disabled:opacity-50`;
export const primary =
    'inline-flex min-h-10 items-center justify-center gap-2 rounded-lg bg-emerald-800 px-4 text-sm font-semibold text-white hover:bg-emerald-900 disabled:opacity-50 cursor-pointer';
export const muted = 'text-sm text-slate-600 dark:text-slate-400';
export const surface = 'min-w-0 rounded-xl border border-slate-200 bg-white dark:border-slate-700 dark:bg-slate-900';

export function targetVersion(rule: BusinessRule | null, versions: BusinessRuleVersion[]) {
    if (!rule) return undefined;
    const id = rule.revision_version_id ?? rule.approved_version_id ?? rule.current_enabled_version_id;
    return versions.find((v) => v.id === id) ?? versions[0];
}

export function testForVersion<T extends Pick<RuleSimulationSummary, 'rule_version_id'>>(
    summaries: T[],
    versionId?: string,
) {
    return summaries.find((summary) => summary.rule_version_id === versionId);
}

export const groups = [
    { title: 'Awaiting approval', states: ['pending_approval'] },
    { title: 'Approved · not enabled', states: ['approved'] },
    { title: 'Suggestions to evaluate', states: ['learned', 'suggested'] },
    { title: 'In progress', states: ['draft'] },
    { title: 'Rejected', states: ['rejected'] },
    { title: 'Enabled', states: ['enabled'] },
    { title: 'Disabled', states: ['disabled'] },
    { title: 'Superseded', states: ['superseded'] },
];

export function inQueue(rule: Pick<BusinessRule, 'status' | 'revision_status'>, status: string) {
    if (!status) return true;
    if (status === 'enabled' || status === 'disabled') return rule.status === status;
    return (rule.revision_status ?? rule.status) === status;
}

/** The name that an open revision gives to its rule once it is enabled. A version from before it kept one has none. */
export function revisionName(rule: BusinessRule, version?: BusinessRuleVersion) {
    return nameOf({ ...rule, provenance_summary: version?.provenance_summary ?? rule.provenance_summary });
}

export function nameOf(rule?: BusinessRule) {
    const summary = rule?.provenance_summary;
    return summary && typeof summary === 'object' && !Array.isArray(summary) && typeof summary.name === 'string'
        ? summary.name
        : `Rule ${rule?.id.slice(0, 8) ?? ''}`;
}

export function astOf(version?: BusinessRuleVersion): JsonObject | null {
    if (!version) return null;
    try {
        return JSON.parse(version.canonical_ast_json) as JsonObject;
    } catch {
        return null;
    }
}

export function listText(values: string[]): string {
    return values.map((value) => (/[",]/.test(value) ? JSON.stringify(value) : value)).join(', ');
}

export function conditionText(node: JsonValue | undefined, data: RuleIndexResponse): string {
    if (!node || typeof node !== 'object' || Array.isArray(node)) return '';
    if (node.not) return `NOT (${conditionText(node.not, data)})`;
    for (const join of ['all', 'any']) {
        const list = node[join];
        if (Array.isArray(list)) {
            const result = list.map((child) => conditionText(child, data)).join(join === 'all' ? ' AND ' : ' OR ');
            return list.length > 1 ? `(${result})` : result;
        }
    }
    if (typeof node.field !== 'string' || typeof node.op !== 'string') return '';
    const key = node.field;
    const value = node.value;
    const options =
        key === 'prior_category'
            ? data.accounts
            : key === 'prior_party'
              ? data.parties
              : key === 'financial_account_id'
                ? data.financial_accounts
                : [];
    const show = (v: JsonValue) =>
        options.find((item) => item.id === v)?.name ?? (typeof v === 'string' ? v : JSON.stringify(v));
    const label = Array.isArray(value)
        ? listText(value.map(show))
        : value && typeof value === 'object'
          ? `${show(value.start)} – ${show(value.end)}`
          : value != null
            ? show(value)
            : '';
    const producer = node.producer && data.versions.find((v) => v.canonical_sha256 === node.producer);
    return [
        FIELD_CONFIGS[key]?.label ?? key,
        producer ? `from ${nameOf(data.rules.find((r) => r.id === producer.rule_id))} v${producer.version_number}` : '',
        comparison(key, node.op),
        typeof node.currency === 'string' ? node.currency : '',
        label,
    ]
        .filter(Boolean)
        .join(' ');
}
