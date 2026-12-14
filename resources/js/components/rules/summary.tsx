import type { BusinessRuleVersion, RuleIndexResponse } from './types';
import type { JsonValue } from '@/types/books';
import { astOf as parseCanonicalAst } from './presentation';
import type { JsonObject } from './ast';
import { shortHash, stateLabel } from '@/components/review/ingestionUi';
function objectValue(value: JsonValue | undefined): JsonObject | null {
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as JsonObject) : null;
}

function arrayValue(value: JsonValue | undefined): JsonValue[] {
    return Array.isArray(value) ? value : [];
}

function scalarText(value: JsonValue): string {
    if (typeof value === 'string') return value;
    if (typeof value === 'number' || typeof value === 'boolean') return String(value);
    return JSON.stringify(value);
}

function stringValue(value: JsonValue | undefined): string | null {
    return typeof value === 'string' ? value : null;
}

function statusClasses(status: string): string {
    if (status === 'enabled' || status === 'approved') {
        return 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900/70 dark:bg-emerald-950/40 dark:text-emerald-200';
    }
    if (status === 'rejected' || status === 'superseded') {
        return 'border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-900/70 dark:bg-rose-950/40 dark:text-rose-200';
    }
    if (status === 'pending_approval' || status === 'disabled' || status === 'suggested' || status === 'learned') {
        return 'border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-900/70 dark:bg-amber-950/40 dark:text-amber-200';
    }
    return 'border-sky-200 bg-sky-50 text-sky-800 dark:border-sky-900/70 dark:bg-sky-950/40 dark:text-sky-200';
}

export function StatusBadge({ status }: { status: string }) {
    return (
        <span
            className={`inline-flex max-w-full rounded-md border px-2 py-0.5 text-[11px] font-semibold whitespace-nowrap ${statusClasses(status)}`}
        >
            {stateLabel(status)}
        </span>
    );
}
export function actionSummary(
    version: BusinessRuleVersion | undefined,
    accounts: RuleIndexResponse['accounts'],
    parties: RuleIndexResponse['parties'],
): string {
    const ast = objectValue(parseCanonicalAst(version));
    const actions = arrayValue(ast?.actions);
    if (actions.length === 0) return 'No actions disclosed';
    return actions
        .map((raw) => {
            const action = objectValue(raw);
            const family = stringValue(action?.family) ?? 'unknown';
            if (family === 'assign_category') {
                const id = stringValue(action?.target_account_id);
                const account = accounts.find((candidate) => candidate.id === id);
                return `category ${account ? `${account.account_number} ${account.name}` : shortHash(id, 8)}`;
            }
            if (family === 'assign_party') {
                const id = stringValue(action?.target_party_id);
                const party = parties.find((candidate) => candidate.id === id);
                return `party ${party?.name ?? shortHash(id, 8)}`;
            }
            if (family === 'add_tag')
                return `tags ${arrayValue(action?.tags)
                    .map((tag) => scalarText(tag))
                    .join(', ')}`;
            if (family === 'route_review') return `route ${stateLabel(stringValue(action?.target_review_state))}`;
            return stateLabel(family);
        })
        .join(' · ');
}
