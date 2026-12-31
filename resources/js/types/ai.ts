export type AiProviderKind = 'openai' | 'openai_compatible' | 'anthropic' | 'gemini' | 'subq' | 'systemone_compatible';
export type AiCapability = 'text' | 'vision' | 'image_generation' | 'decision' | 'embeddings';
export type AiConnectionStatus = 'untested' | 'ok' | 'invalid' | 'unreachable';

export interface AiConnectionItem {
    id: string;
    kind: AiProviderKind;
    label: string;
    base_url: string | null;
    key_mask: string;
    supports_json_schema: boolean;
    status: AiConnectionStatus;
    last_tested_at: string | null;
    created_at: string;
}

export interface AiModelItem {
    id: string;
    connection_id: string;
    model_id: string;
    display_name: string | null;
    capabilities: AiCapability[];
    verified_capabilities: AiCapability[];
    servable_capabilities?: AiCapability[];
    input_price_per_mtok: string | null;
    output_price_per_mtok: string | null;
    image_price: string | null;
    enabled: boolean;
}

export interface AiProviderKindOption {
    kind: AiProviderKind;
    requires_base_url: boolean;
    default_base_url: string | null;
}

export interface AiTaskSpec {
    name: string;
    capability: AiCapability;
    label: string;
    hint: string;
}

export type AiSwitchName = 'chat' | 'statements' | 'bank_categories' | 'rule_notes';

/** The names of the models that are asked first, and of the ones that are asked when those fail. */
export interface AiSwitchModels {
    first: string[];
    fallbacks: string[];
    /** There is no model to ask, because a chosen one has no price. */
    no_price: boolean;
}

export interface AiSwitchItem {
    name: AiSwitchName;
    on: boolean;
    models: AiSwitchModels;
    picture_models?: AiSwitchModels;
}

export interface AiSettingsPayload {
    switches: AiSwitchItem[];
    connections: AiConnectionItem[];
    models: AiModelItem[];
    defaults: Record<AiCapability, string[]>;
    task_overrides: Record<string, string[]>;
    tasks: AiTaskSpec[];
    budget: {
        daily_budget_usd: string;
        /** The limit that holds: the lower of the amount above and the most that the server allows one business. */
        daily_limit_usd: string;
        server_limits_day: boolean;
        monthly_budget_usd: string | null;
        monthly_request_cap: number | null;
    };
    usage: { requests: number; known_cost_usd: string; calls_without_cost: number };
    /** Known costs of today, and estimates for the calls whose cost is not known. */
    used_today_usd: string;
    provider_kinds: AiProviderKindOption[];
    capabilities: AiCapability[];
    verification?: { model_id: string; capability: AiCapability; passed: boolean; error: string | null };
}

export interface AiDiscoveredModel {
    id: string;
    display_name: string | null;
    capability_hints: AiCapability[];
}

export interface AiConnectionTestResult {
    ok: boolean;
    status: AiConnectionStatus;
    error?: string;
    models: AiDiscoveredModel[];
}

export const AI_PROVIDER_LABELS: Record<AiProviderKind, string> = {
    openai: 'OpenAI',
    openai_compatible: 'OpenAI-compatible',
    anthropic: 'Anthropic',
    gemini: 'Google Gemini',
    subq: 'SubQ',
    systemone_compatible: 'System One-compatible',
};

export const AI_SWITCH_META: Record<AiSwitchName, { label: string; sends: string }> = {
    chat: { label: 'Chat', sends: 'Your question, the last chat replies, and anything you attach' },
    statements: { label: 'Reading bank statements', sends: 'Pictures of the statement pages' },
    bank_categories: {
        label: 'Suggesting categories for bank lines',
        sends: 'Date, amount, description, reference, name and your account names',
    },
    rule_notes: { label: 'Notes on rule results', sends: 'Description and reference of the bank line' },
};

export const AI_CAPABILITY_META: Record<AiCapability, { label: string; hint: string; verifiable: boolean }> = {
    text: { label: 'Text', hint: 'Writing and structured answers', verifiable: true },
    vision: { label: 'Vision / OCR', hint: 'Reads statement images and scans', verifiable: true },
    decision: { label: 'Decision', hint: 'Cheap classification, e.g. transaction categories', verifiable: true },
    image_generation: { label: 'Image generation', hint: 'Creates images', verifiable: false },
    embeddings: { label: 'Embeddings', hint: 'Similarity search', verifiable: false },
};

/** The texts of the limits for one day, for the business and for the whole server. */
export const AI_DAY_LIMITS: Record<string, string> = {
    daily_limit: 'The AI has used its money for today. You can type the numbers in the boxes. The AI is back tomorrow.',
    server_limit:
        'The AI on this server has used its money for today. You can type the numbers in the boxes. Try again later.',
    over_daily_limit:
        'This is more than the AI may cost in one day here. An admin can raise the limit or pick a cheaper model. You can type the numbers in the boxes.',
    over_server_limit:
        'This is more than the AI may cost in one day on this server. An admin can pick a cheaper model. You can type the numbers in the boxes.',
};

export const AI_ERROR_MESSAGES: Record<string, string> = {
    unconfigured: 'No AI model is set up for this.',
    turned_off: 'This use of AI is turned off for this workspace.',
    auth: 'The provider rejected the API key.',
    key_unreadable: 'Books can’t read the saved API key of this connection. Enter the key again.',
    unreachable: 'The provider could not be reached.',
    timeout: 'The provider took too long to answer.',
    blocked_url: 'That base URL is not allowed.',
    rate_limited: 'The provider is rate limiting this key.',
    unsupported: 'This provider does not list its models. Add model IDs by hand.',
    schema_invalid: 'The provider answered in an unexpected format.',
    budget: 'The workspace monthly AI limit has been reached.',
    ...AI_DAY_LIMITS,
    no_price: 'This model has no price yet. Add both token prices first.',
    provider: 'The provider returned an error.',
    wrong_answer: 'The model answered, but got the check wrong.',
    truncated: 'The model reached its answer limit before it finished.',
    refused: 'The model declined this request.',
};
