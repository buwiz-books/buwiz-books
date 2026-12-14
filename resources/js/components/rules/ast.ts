import type { JsonValue } from '@/types/books';

export type JsonObject = { [key: string]: JsonValue };

export interface PredicateDraft {
    id: string;
    producer?: string;
    field: string;
    op: string;
    value: string;
    values: string[];
    valueEnd: string;
    currency: string;
}

export interface RuleActionDraft {
    assignCategory: boolean;
    categoryAccountId: string;
    assignParty: boolean;
    partyId: string;
    tags: string[];
    routeReview: boolean;
    reviewRoute: string;
}

export type Stage = 'classify' | 'enrich' | 'review';
export type ConditionDraft = PredicateDraft | GroupDraft;
export interface GroupDraft {
    id: string;
    join: 'all' | 'any' | 'not';
    children: ConditionDraft[];
}

export function changeJoin(group: GroupDraft, join: GroupDraft['join']): GroupDraft {
    if (join === group.join) return group;
    if (join === 'not') return { ...group, join, children: [{ ...group, id: crypto.randomUUID() }] };
    const inner = group.children[0];
    if (group.join === 'not' && inner && 'join' in inner && inner.join === join)
        return { ...group, join, children: inner.children };
    return { ...group, join };
}

export function conditionDepth(node: ConditionDraft): number {
    return 'join' in node ? 1 + Math.max(0, ...node.children.map(conditionDepth)) : 1;
}

export interface RuleEditorDraft {
    name: string;
    priority: string;
    stage: Stage;
    condition: ConditionDraft;
    actions: RuleActionDraft;
}

export interface JsonDiffEntry {
    path: string;
    before: JsonValue | undefined;
    after: JsonValue | undefined;
}

export const FIELD_CONFIGS: Record<
    string,
    {
        label: string;
        type: 'text' | 'amount' | 'date' | 'uuid' | 'enum';
        operators: string[];
        options?: string[];
        nullable?: boolean;
    }
> = {
    prior_category: { label: 'Previous category', type: 'uuid', operators: ['eq', 'ne', 'in'] },
    prior_party: { label: 'Previous party', type: 'uuid', operators: ['eq', 'ne', 'in'] },
    prior_tag: { label: 'Previous tag', type: 'text', operators: ['eq', 'ne', 'in'] },
    content_type: {
        label: 'Document MIME type',
        type: 'text',
        operators: ['eq', 'ne', 'in', 'starts_with', 'ends_with', 'contains_token'],
    },
    source_connection_id: { label: 'Source connection ID', type: 'uuid', operators: ['eq', 'ne', 'in'] },
    direction: { label: 'Direction', type: 'enum', operators: ['eq', 'ne', 'in'], options: ['inflow', 'outflow'] },
    amount: { label: 'Exact amount', type: 'amount', operators: ['eq', 'ne', 'in', 'lt', 'lte', 'gt', 'gte'] },
    currency_code: {
        label: 'Currency',
        type: 'enum',
        operators: ['eq', 'ne', 'in'],
        options: ['PHP', 'USD', 'EUR'],
    },
    transaction_date: {
        label: 'Transaction date',
        type: 'date',
        operators: ['eq', 'ne', 'in', 'lt', 'lte', 'gt', 'gte', 'date_between'],
    },
    description_normalized: {
        label: 'Description',
        type: 'text',
        operators: ['eq', 'ne', 'in', 'contains_token', 'starts_with', 'ends_with'],
    },
    reference_normalized: {
        label: 'Reference',
        type: 'text',
        operators: ['eq', 'ne', 'in', 'contains_token', 'starts_with', 'ends_with', 'is_null', 'is_not_null'],
        nullable: true,
    },
    strong_reference: {
        label: 'Strong reference',
        type: 'text',
        operators: ['eq', 'ne', 'in', 'contains_token', 'starts_with', 'ends_with', 'is_null', 'is_not_null'],
        nullable: true,
    },
    source_channel: {
        label: 'Source channel',
        type: 'enum',
        operators: ['eq', 'ne', 'in'],
        options: ['manual_csv', 'pdf_statement', 'image_statement', 'api', 'email', 'webhook', 'connector'],
    },
    target_kind: {
        label: 'Target kind',
        type: 'enum',
        operators: ['eq', 'ne', 'in'],
        options: ['ledger_transaction_candidate', 'reconciliation_statement_candidate'],
    },
    financial_account_id: {
        label: 'Financial account',
        type: 'uuid',
        operators: ['eq', 'ne', 'in', 'is_null', 'is_not_null'],
        nullable: true,
    },
};

export const OPERATOR_LABELS: Record<string, string> = {
    eq: 'equals',
    ne: 'does not equal',
    in: 'is one of',
    lt: 'is less than',
    lte: 'is at most',
    gt: 'is more than',
    gte: 'is at least',
    date_between: 'is between',
    contains_token: 'contains token',
    starts_with: 'starts with',
    ends_with: 'ends with',
    is_null: 'is empty',
    is_not_null: 'is not empty',
};

const dateLabels: Record<string, string> = {
    lt: 'is before',
    lte: 'is on or before',
    gt: 'is after',
    gte: 'is on or after',
};

export function comparison(field: string, op: string) {
    if (field === 'transaction_date' && dateLabels[op]) return dateLabels[op];
    return OPERATOR_LABELS[op];
}

const UUID_RE = /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/;
const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;
const DECIMAL_RE = /^-?\d+(\.\d+)?$/;

export function blankActions(): RuleActionDraft {
    return {
        assignCategory: false,
        categoryAccountId: '',
        assignParty: false,
        partyId: '',
        tags: [],
        routeReview: false,
        reviewRoute: 'needs_review',
    };
}

export function blankPredicate(currency = 'PHP'): PredicateDraft {
    return {
        id: crypto.randomUUID(),
        field: 'direction',
        op: 'eq',
        value: 'outflow',
        values: [],
        valueEnd: '',
        currency,
    };
}

export function blankRuleDraft(currency = 'PHP'): RuleEditorDraft {
    return {
        name: '',
        priority: '0',
        stage: 'classify',
        condition: { id: crypto.randomUUID(), join: 'all', children: [blankPredicate(currency)] },
        actions: blankActions(),
    };
}

export function predicateOperators(field: string): string[] {
    return FIELD_CONFIGS[field]?.operators ?? ['eq'];
}

export function changeOperator(row: PredicateDraft, op: string): PredicateDraft {
    if (op === 'in' && row.op !== 'in' && row.value !== row.values[0]) {
        const tail = row.values.slice(1);
        const values = row.value ? [row.value, ...tail.filter((v) => v !== row.value)] : tail;
        return { ...row, op, values };
    }
    if (row.op === 'in' && op !== 'in') return { ...row, op, value: row.values[0] ?? '' };
    return { ...row, op };
}

function validateScalar(field: string, op: string, value: string): string | null {
    const config = FIELD_CONFIGS[field];
    if (!config) return `Unsupported field ${field}.`;
    if (!value.trim()) return `${config.label} requires a value.`;
    if (config.type === 'amount' && !DECIMAL_RE.test(value.trim())) {
        return 'Amount must be an exact decimal string such as -54.20; no currency symbols or exponent notation.';
    }
    if (config.type === 'date' && !DATE_RE.test(value.trim())) return 'Date must use YYYY-MM-DD.';
    if (config.type === 'uuid' && !UUID_RE.test(value.trim())) return `${config.label} requires a valid ID.`;
    if (op === 'contains_token' && /\s/.test(value.trim()))
        return 'Contains token requires exactly one token without whitespace.';
    return null;
}

function buildCondition(node: ConditionDraft): { ast?: JsonObject; error?: string } {
    if ('join' in node) {
        if (!node.children.length) return { error: 'Add a condition to each group.' };
        const children: JsonObject[] = [];
        for (const child of node.children) {
            const built = buildCondition(child);
            if (!built.ast) return built;
            children.push(built.ast);
        }
        return { ast: node.join === 'not' ? { not: children[0] } : { [node.join]: children } };
    }
    const row = node;
    const result = buildPredicate(row);
    if (row.producer && result.ast) result.ast.producer = row.producer;
    return result;
}

function buildPredicate(row: PredicateDraft): { ast?: JsonObject; error?: string } {
    const config = FIELD_CONFIGS[row.field];
    if (!config) return { error: `Unsupported field ${row.field}.` };
    if (!config.operators.includes(row.op))
        return { error: `${OPERATOR_LABELS[row.op] ?? row.op} is not valid for ${config.label}.` };
    if (row.op === 'is_null' || row.op === 'is_not_null') {
        if (!config.nullable) return { error: `${config.label} is never empty in canonical rows.` };
        return { ast: { field: row.field, op: row.op } };
    }
    if (row.op === 'date_between') {
        if (!DATE_RE.test(row.value) || !DATE_RE.test(row.valueEnd)) {
            return { error: 'Date between requires start and end dates in YYYY-MM-DD format.' };
        }
        if (row.value > row.valueEnd) return { error: 'Date between start must be on or before the end date.' };
        return {
            ast: {
                field: row.field,
                op: row.op,
                value: { start: row.value, end: row.valueEnd },
            },
        };
    }
    if (row.op === 'in') {
        const values = row.values.map((value) => value.trim()).filter(Boolean);
        if (values.length === 0) return { error: `Add at least one value for ${config.label}.` };
        for (const value of values) {
            const error = validateScalar(row.field, row.op, value);
            if (error) return { error };
        }
        const predicate: JsonObject = { field: row.field, op: row.op, value: values };
        if (row.field === 'amount') predicate.currency = row.currency;
        return { ast: predicate };
    }
    const error = validateScalar(row.field, row.op, row.value);
    if (error) return { error };
    const predicate: JsonObject = { field: row.field, op: row.op, value: row.value.trim() };
    if (row.field === 'amount') {
        if (!/^[A-Z]{3}$/.test(row.currency))
            return { error: 'Amount predicates require a three-letter currency code.' };
        predicate.currency = row.currency;
    }
    return { ast: predicate };
}

export function buildAst(draft: RuleEditorDraft): { ast?: JsonObject; error?: string } {
    if (draft.stage !== 'classify' && (draft.actions.assignCategory || draft.actions.assignParty))
        return { error: 'Clear category and party suggestions or use Classify.' };
    const tags = draft.actions.tags.map((tag) => tag.trim()).filter(Boolean);
    if (draft.stage === 'review' && tags.length) return { error: 'Clear tags or use an earlier stage.' };
    const condition = buildCondition(draft.condition);
    if (!condition.ast) return condition;

    const actions: JsonObject[] = [];
    if (draft.actions.assignCategory) {
        if (!UUID_RE.test(draft.actions.categoryAccountId))
            return { error: 'Choose an existing active category account.' };
        actions.push({ family: 'assign_category', target_account_id: draft.actions.categoryAccountId });
    }
    if (draft.actions.assignParty) {
        if (!UUID_RE.test(draft.actions.partyId)) return { error: 'Choose an existing active party.' };
        actions.push({ family: 'assign_party', target_party_id: draft.actions.partyId });
    }
    if (tags.length) actions.push({ family: 'add_tag', tags });
    if (draft.actions.routeReview) {
        actions.push({ family: 'route_review', target_review_state: draft.actions.reviewRoute });
    }
    if (actions.length === 0) return { error: 'Choose at least one supported action.' };

    return {
        ast: {
            schema_version: 1,
            evaluator_version: 1,
            normalizer_version: 1,
            condition: condition.ast,
            ...(draft.stage === 'classify' ? {} : { stage: draft.stage }),
            actions,
        },
    };
}

function scalarText(value: JsonValue): string {
    if (typeof value === 'string') return value;
    if (typeof value === 'number' || typeof value === 'boolean') return String(value);
    return JSON.stringify(value);
}

function parsePredicateValue(predicate: JsonObject, op: string): Pick<PredicateDraft, 'value' | 'values' | 'valueEnd'> {
    const value = predicate.value;
    if (op === 'date_between' && value && typeof value === 'object' && !Array.isArray(value)) {
        return {
            value: typeof value.start === 'string' ? value.start : '',
            values: [],
            valueEnd: typeof value.end === 'string' ? value.end : '',
        };
    }
    if (Array.isArray(value)) return { value: '', values: value.map(scalarText), valueEnd: '' };
    return { value: value === null || value === undefined ? '' : scalarText(value), values: [], valueEnd: '' };
}

function parseCondition(raw: JsonValue, fallbackCurrency: string): ConditionDraft | null {
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
    for (const join of ['all', 'any', 'not'] as const) {
        if (!(join in raw)) continue;
        const list = join === 'not' ? [raw.not] : raw[join];
        if (!Array.isArray(list) || !list.length) return null;
        const children: ConditionDraft[] = [];
        for (const child of list) {
            const parsed = parseCondition(child, fallbackCurrency);
            if (!parsed) return null;
            children.push(parsed);
        }
        return { id: crypto.randomUUID(), join, children };
    }
    const predicate = raw as JsonObject;
    if (typeof predicate.field !== 'string' || typeof predicate.op !== 'string') return null;
    const config = FIELD_CONFIGS[predicate.field];
    if (!config?.operators.includes(predicate.op)) return null;
    if ((predicate.op === 'in') !== Array.isArray(predicate.value)) return null;
    return {
        id: crypto.randomUUID(),
        producer: typeof predicate.producer === 'string' ? predicate.producer : undefined,
        field: predicate.field,
        op: predicate.op,
        ...parsePredicateValue(predicate, predicate.op),
        currency: typeof predicate.currency === 'string' ? predicate.currency : fallbackCurrency,
    };
}

export function parseAstDraft(astValue: JsonValue, fallbackCurrency = 'PHP'): RuleEditorDraft | null {
    if (!astValue || typeof astValue !== 'object' || Array.isArray(astValue)) return null;
    const ast = astValue as JsonObject;
    const condition = parseCondition(ast.condition, fallbackCurrency);
    if (!condition) return null;
    const stage = ast.stage ?? 'classify';
    if (stage !== 'classify' && stage !== 'enrich' && stage !== 'review') return null;

    const rawActions = ast.actions;
    if (!Array.isArray(rawActions)) return null;
    const actions = blankActions();
    for (const raw of rawActions) {
        if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
        const action = raw as JsonObject;
        if (action.family === 'assign_category' && typeof action.target_account_id === 'string') {
            actions.assignCategory = true;
            actions.categoryAccountId = action.target_account_id;
        } else if (action.family === 'assign_party' && typeof action.target_party_id === 'string') {
            actions.assignParty = true;
            actions.partyId = action.target_party_id;
        } else if (action.family === 'add_tag' && Array.isArray(action.tags)) {
            actions.tags.push(...action.tags.map(scalarText));
        } else if (action.family === 'route_review' && typeof action.target_review_state === 'string') {
            actions.routeReview = true;
            actions.reviewRoute = action.target_review_state;
        } else {
            return null;
        }
    }

    return {
        name: '',
        priority: '0',
        stage,
        condition,
        actions,
    };
}

function displayJson(value: JsonValue | undefined): string {
    return value === undefined ? '∅' : JSON.stringify(value);
}

function stableStringify(value: JsonValue | undefined): string {
    if (Array.isArray(value)) return `[${value.map((item) => stableStringify(item)).join(',')}]`;
    if (value && typeof value === 'object') {
        const object = value as JsonObject;
        return `{${Object.keys(object)
            .sort()
            .map((key) => `${JSON.stringify(key)}:${stableStringify(object[key])}`)
            .join(',')}}`;
    }
    return JSON.stringify(value);
}

export function diffJson(
    before: JsonValue,
    after: JsonValue,
    path = '$',
    output: JsonDiffEntry[] = [],
): JsonDiffEntry[] {
    if (stableStringify(before) === stableStringify(after)) return output;
    const beforeObject = before && typeof before === 'object' && !Array.isArray(before) ? (before as JsonObject) : null;
    const afterObject = after && typeof after === 'object' && !Array.isArray(after) ? (after as JsonObject) : null;
    if (beforeObject && afterObject) {
        const keys = [...new Set([...Object.keys(beforeObject), ...Object.keys(afterObject)])].sort();
        for (const key of keys) diffJson(beforeObject[key], afterObject[key], `${path}.${key}`, output);
        return output;
    }
    if (Array.isArray(before) && Array.isArray(after)) {
        const length = Math.max(before.length, after.length);
        for (let index = 0; index < length; index += 1)
            diffJson(before[index], after[index], `${path}[${index}]`, output);
        return output;
    }
    output.push({ path, before, after });
    return output;
}

export function formatDiffValue(value: JsonValue | undefined): string {
    const rendered = displayJson(value);
    return rendered.length > 180 ? `${rendered.slice(0, 177)}…` : rendered;
}
