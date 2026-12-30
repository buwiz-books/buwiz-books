import { Head, Link, usePage } from '@inertiajs/react';
import {
    AlertTriangle,
    Clock3,
    FileDiff,
    FlaskConical,
    Fingerprint,
    History,
    Info,
    ScanLine,
    X,
    Loader2,
    Plus,
    RefreshCw,
} from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { fetchWorkspaceJson, postWorkspaceJson } from '@/components/review/api';
import { ErrorPanel, Field, JsonDetails, shortHash, stateLabel } from '@/components/review/ingestionUi';
import { diffJson, formatDiffValue, parseAstDraft } from '@/components/rules/ast';
import type { JsonObject } from '@/components/rules/ast';
import { RuleFeedbackProvenancePanel } from '@/components/rules/RuleFeedbackProvenancePanel';
import { DiscardRevisionControl } from '@/components/rules/DiscardRevisionControl';
import { RulesNotActiveNotice } from '@/components/rules/RulesNotActiveNotice';
import type {
    BusinessRule,
    BusinessRuleVersion,
    RuleDetailResponse,
    RuleEvaluationDetail,
    RuleIndexResponse,
    RuleMutationOutcome,
    RuleSimulation,
    RuleSimulationDetailResponse,
    RuleSimulationOutcome,
} from '@/components/rules/types';
import { AppLayout } from '@/layouts/AppLayout';
import { formatMoney } from '@/lib/money';
import type { IngestionItem, JsonValue, SharedProps } from '@/types/books';

import { workspacePath } from '@/types/books';
import {
    astOf as parseCanonicalAst,
    nameOf as ruleName,
    revisionName,
    targetVersion,
    testForVersion,
    conditionText,
    listText,
    button,
    primary,
} from '@/components/rules/presentation';
import { Queue } from '@/components/rules/Queue';
import { Scan } from '@/components/rules/Scan';

interface RulesPageProps {
    can_draft?: boolean;
    can_post?: boolean;
    [key: string]: unknown;
}

interface IngestionItemsResponse {
    items: IngestionItem[];
}

const forbiddenMessage = 'Your current workspace role cannot draft, approve, enable, or simulate business rules.';

function errorMessage(error: unknown): string {
    return error instanceof Error ? error.message : String(error);
}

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

import { StatusBadge, actionSummary } from '@/components/rules/summary';
function outcomeClasses(outcome: string): string {
    if (outcome === 'conflict') {
        return 'border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-900/70 dark:bg-rose-950/40 dark:text-rose-200';
    }
    if (outcome === 'match') {
        return 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900/70 dark:bg-emerald-950/40 dark:text-emerald-200';
    }
    return 'border-slate-200 bg-slate-50 text-slate-700 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-300';
}

function freshnessClasses(freshness: string): string {
    if (freshness === 'fresh') {
        return 'border-emerald-200 bg-emerald-50 text-emerald-800 dark:border-emerald-900/70 dark:bg-emerald-950/40 dark:text-emerald-200';
    }
    if (freshness === 'stale') {
        return 'border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-900/70 dark:bg-amber-950/40 dark:text-amber-200';
    }
    return 'border-rose-200 bg-rose-50 text-rose-800 dark:border-rose-900/70 dark:bg-rose-950/40 dark:text-rose-200';
}

function formatDateTime(value: string | null | undefined): string {
    if (!value) return 'Unavailable';
    const date = new Date(value);
    if (Number.isNaN(date.getTime())) return value;
    return date.toLocaleString();
}

function effectSummary(
    effectValue: JsonValue,
    accounts: RuleIndexResponse['accounts'],
    parties: RuleIndexResponse['parties'],
): string {
    const effect = objectValue(effectValue);
    const family = stringValue(effect?.action_family) ?? 'unknown effect';
    if (family === 'assign_category') {
        const id = stringValue(effect?.target_account_id);
        const account = accounts.find((candidate) => candidate.id === id);
        return `Would assign category ${account ? `${account.account_number} ${account.name}` : (id ?? 'unknown account')}`;
    }
    if (family === 'assign_party') {
        const id = stringValue(effect?.target_party_id);
        const party = parties.find((candidate) => candidate.id === id);
        return `Would assign party ${party?.name ?? id ?? 'unknown party'}`;
    }
    if (family === 'add_tag') {
        return `Would add tags ${listText(arrayValue(effect?.tags).map(scalarText))}`;
    }
    if (family === 'route_review') {
        return `Would route review to ${stateLabel(stringValue(effect?.target_review_state))}`;
    }
    return stateLabel(family);
}

function conflictTargetLabel(
    family: string | null,
    target: JsonValue,
    accounts: RuleIndexResponse['accounts'],
    parties: RuleIndexResponse['parties'],
): string {
    const raw = scalarText(target);
    if (family === 'assign_category') {
        const account = accounts.find((candidate) => candidate.id === raw);
        if (account) return `${account.account_number} ${account.name}`;
    }
    if (family === 'assign_party') {
        const party = parties.find((candidate) => candidate.id === raw);
        if (party) return party.name;
    }
    return raw;
}

function versionStatus(version: BusinessRuleVersion, rule: BusinessRule): string {
    if (rule.current_enabled_version_id === version.id) return 'enabled version';
    if (rule.approved_version_id === version.id) return 'approved version';
    if (rule.revision_version_id === version.id) return `${stateLabel(rule.revision_status ?? 'draft')} revision`;
    return 'immutable version';
}

function isCurrentEnabledVersion(rule: BusinessRule | null | undefined, version: BusinessRuleVersion): boolean {
    return rule?.status === 'enabled' && rule.current_enabled_version_id === version.id;
}

function primaryButton(): string {
    return `inline-flex min-h-10 cursor-pointer items-center justify-center gap-2 rounded-md bg-emerald-800 px-3 py-2 text-sm font-bold text-white hover:bg-emerald-900 focus:ring-2 focus:ring-[#2a9d8f] focus:outline-none disabled:cursor-not-allowed disabled:opacity-55`;
}

function secondaryButton(): string {
    return 'inline-flex min-h-10 cursor-pointer items-center justify-center gap-2 rounded-md border border-slate-300 bg-white px-3 py-2 text-sm font-semibold text-slate-700 hover:bg-slate-50 focus:ring-2 focus:ring-[#2a9d8f] focus:outline-none disabled:cursor-not-allowed disabled:opacity-55 dark:border-slate-700 dark:bg-slate-900 dark:text-slate-200 dark:hover:bg-slate-800';
}

export function EvaluationCard({
    evaluation,
    simulation,
    accounts,
    parties,
}: {
    evaluation: RuleEvaluationDetail;
    simulation: Pick<RuleSimulation, 'input_rows_json'>;
    accounts: RuleIndexResponse['accounts'];
    parties: RuleIndexResponse['parties'];
}) {
    const output = objectValue(evaluation.output_json);
    const effects = arrayValue(output?.effects);
    const conflicts = arrayValue(output?.conflicts);
    const missing = arrayValue(output?.missing_inputs).filter(
        (field): field is string => typeof field === 'string' && field.trim() !== '',
    );
    const inputRows = arrayValue(simulation.input_rows_json);
    const snapshotEnvelope = inputRows
        .map((row) => objectValue(row))
        .find((row) => stringValue(row?.ingestion_item_id) === evaluation.ingestion_item_id);
    const snapshot = objectValue(snapshotEnvelope?.row);

    return (
        <article className="min-w-0 rounded-xl border border-slate-200 bg-white p-3 dark:border-slate-800 dark:bg-slate-900">
            <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="min-w-0">
                    <p className="text-sm font-bold wrap-anywhere text-slate-950 dark:text-white">
                        Row {evaluation.row_index + 1}: {evaluation.description}
                    </p>
                    <p className="mt-0.5 text-xs text-slate-500 dark:text-slate-400">
                        {evaluation.transaction_date} · {formatMoney(evaluation.amount, evaluation.currency_code)} ·{' '}
                        {stateLabel(evaluation.direction)} · rule v{evaluation.version_number}
                    </p>
                </div>
                <span
                    className={`rounded-md border px-2 py-0.5 text-[11px] font-semibold ${outcomeClasses(evaluation.outcome)}`}
                >
                    {stateLabel(evaluation.outcome)}
                </span>
            </div>
            <div className="mt-3 grid gap-2 md:grid-cols-2">
                <div className="rounded-lg bg-slate-50 p-2.5 dark:bg-slate-950/60">
                    <p className="text-[10px] font-semibold tracking-wide text-slate-500 uppercase dark:text-slate-400">
                        Immutable input snapshot
                    </p>
                    {snapshot ? (
                        <>
                            <p className="mt-1 text-sm wrap-anywhere text-slate-800 dark:text-slate-100">
                                {stringValue(snapshot.description_normalized) ?? 'Description unavailable in snapshot'}
                            </p>
                            <p className="mt-1 font-mono text-xs text-slate-500 dark:text-slate-400">
                                {stringValue(snapshot.transaction_date) ?? 'date unavailable'} ·{' '}
                                {stringValue(snapshot.amount) ?? 'amount unavailable'}{' '}
                                {stringValue(snapshot.currency_code) ?? ''}
                            </p>
                        </>
                    ) : (
                        <p className="mt-1 text-sm text-amber-800 dark:text-amber-100">
                            Immutable snapshot row unavailable for this ingestion item; live row values are not
                            substituted here.
                        </p>
                    )}
                </div>
                <div className="rounded-lg bg-slate-50 p-2.5 dark:bg-slate-950/60">
                    <p className="text-[10px] font-semibold tracking-wide text-slate-500 uppercase dark:text-slate-400">
                        Rule version
                    </p>
                    <p className="mt-1 font-mono text-xs wrap-anywhere text-slate-700 dark:text-slate-200">
                        {evaluation.canonical_sha256}
                    </p>
                    <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                        matched: {output?.matched === true ? 'true' : 'false'} · outcome is explanatory only
                    </p>
                </div>
            </div>
            {effects.length > 0 && (
                <div className="mt-3 space-y-1.5">
                    {effects.map((effect, index) => (
                        <p
                            key={index}
                            className="rounded-md border border-emerald-200 bg-emerald-50 px-2.5 py-2 text-sm text-emerald-900 dark:border-emerald-900/70 dark:bg-emerald-950/35 dark:text-emerald-100"
                        >
                            {conflicts.length > 0 && stringValue(objectValue(effect)?.action_family) === 'route_review'
                                ? `Conflict resolution would route this row to ${stateLabel(stringValue(objectValue(effect)?.target_review_state))}; no category or party assignment is produced.`
                                : effectSummary(effect, accounts, parties)}
                        </p>
                    ))}
                </div>
            )}
            {conflicts.length > 0 && (
                <div className="mt-3 space-y-2">
                    {conflicts.map((conflictValue, index) => {
                        const conflict = objectValue(conflictValue);
                        return (
                            <div
                                key={index}
                                className="rounded-md border border-rose-200 bg-rose-50 px-2.5 py-2 text-sm text-rose-900 dark:border-rose-900/70 dark:bg-rose-950/35 dark:text-rose-100"
                            >
                                <p className="font-semibold">
                                    Conflict in {stateLabel(stringValue(conflict?.action_family))}
                                </p>
                                <p className="mt-1 text-xs">
                                    Competing targets:{' '}
                                    {arrayValue(conflict?.competing_targets)
                                        .map((target) =>
                                            conflictTargetLabel(
                                                stringValue(conflict?.action_family),
                                                target,
                                                accounts,
                                                parties,
                                            ),
                                        )
                                        .join(' · ')}
                                </p>
                                <p className="mt-1 font-mono text-[11px] wrap-anywhere">
                                    Rule hashes:{' '}
                                    {arrayValue(conflict?.competing_rule_version_hashes)
                                        .map((hash) => shortHash(scalarText(hash), 8))
                                        .join(', ')}
                                </p>
                            </div>
                        );
                    })}
                </div>
            )}
            {missing.length > 0 ? (
                <p className="mt-3 rounded-md bg-amber-50 px-2.5 py-2 text-sm wrap-anywhere text-amber-900 dark:bg-amber-950/35 dark:text-amber-100">
                    Missing inputs: {missing.join(', ').replaceAll('_', ' ')}. This rule could not be evaluated for this
                    row.
                </p>
            ) : (
                evaluation.outcome === 'no_match' && (
                    <p className="mt-3 rounded-md bg-slate-50 px-2.5 py-2 text-sm text-slate-600 dark:bg-slate-950/60 dark:text-slate-300">
                        No match: this rule version’s structured conditions did not match the immutable row snapshot.
                    </p>
                )
            )}
        </article>
    );
}

export default function RulesIndex() {
    const page = usePage<SharedProps & RulesPageProps>();
    const workspace = page.props.workspace;
    const slug = workspace?.slug ?? '';
    const canDraft = Boolean(page.props.can_draft);
    const canPost = Boolean(page.props.can_post);

    const [indexData, setIndexData] = useState<RuleIndexResponse | null>(null);
    const [indexError, setIndexError] = useState<string | null>(null);
    const [loadingIndex, setLoadingIndex] = useState(true);
    const [selectedRuleId, setSelectedRuleId] = useState<string | null>(null);
    const [detail, setDetail] = useState<RuleDetailResponse | null>(null);
    const [detailError, setDetailError] = useState<string | null>(null);
    const [loadingDetail, setLoadingDetail] = useState(false);
    const [mutationMessage, setMutationMessage] = useState<string | null>(null);
    const [transitioning, setTransitioning] = useState<string | null>(null);
    const [items, setItems] = useState<IngestionItem[]>([]);
    const [itemsError, setItemsError] = useState<string | null>(null);
    const [selectedItemIds, setSelectedItemIds] = useState<string[]>([]);
    const [selectedSimulationVersionIds, setSelectedSimulationVersionIds] = useState<string[]>([]);
    const [simulationKey, setSimulationKey] = useState(() => `rule-simulation-${crypto.randomUUID()}`);
    const [runningSimulation, setRunningSimulation] = useState(false);
    const [simulationError, setSimulationError] = useState<string | null>(null);
    const [simulationDetail, setSimulationDetail] = useState<RuleSimulationDetailResponse | null>(null);

    const loadIndex = useCallback(async () => {
        if (!slug) return;
        setLoadingIndex(true);
        setIndexError(null);
        try {
            const response = await fetchWorkspaceJson<RuleIndexResponse>(slug, '/rules');
            setIndexData(response);
            return response;
        } catch (error) {
            setIndexError(errorMessage(error));
        } finally {
            setLoadingIndex(false);
        }
    }, [slug]);

    const detailRequestRef = useRef(0);
    const simulationRequestRef = useRef(0);

    const loadDetail = useCallback(
        async (ruleId: string) => {
            if (!slug) return;
            const requestId = (detailRequestRef.current += 1);
            simulationRequestRef.current++;
            setLoadingDetail(true);
            setDetail(null);
            setDetailError(null);
            setSimulationDetail(null);
            try {
                const response = await fetchWorkspaceJson<RuleDetailResponse>(
                    slug,
                    `/rules/${encodeURIComponent(ruleId)}`,
                );
                if (detailRequestRef.current === requestId) setDetail(response);
            } catch (error) {
                if (detailRequestRef.current === requestId) {
                    const queryIndex = page.url.indexOf('?');
                    const deepLinkedRuleId =
                        queryIndex >= 0 ? new URLSearchParams(page.url.slice(queryIndex + 1)).get('rule') : null;
                    const message = errorMessage(error);
                    setDetail(null);
                    setDetailError(
                        deepLinkedRuleId === ruleId ? `Deep-linked rule is unavailable: ${message}` : message,
                    );
                }
            } finally {
                if (detailRequestRef.current === requestId) setLoadingDetail(false);
            }
        },
        [page.url, slug],
    );

    const loadSimulation = useCallback(
        async (simulationId: string) => {
            if (!slug) return;
            const requestId = (simulationRequestRef.current += 1);
            try {
                const response = await fetchWorkspaceJson<RuleSimulationDetailResponse>(
                    slug,
                    `/rules/simulations/${encodeURIComponent(simulationId)}`,
                );
                if (simulationRequestRef.current === requestId) setSimulationDetail(response);
            } catch (error) {
                if (simulationRequestRef.current === requestId) setSimulationError(errorMessage(error));
            }
        },
        [slug],
    );

    const requestedRuleId = useMemo(() => {
        const queryIndex = page.url.indexOf('?');
        if (queryIndex < 0) return null;
        return new URLSearchParams(page.url.slice(queryIndex + 1)).get('rule');
    }, [page.url]);
    const appliedRuleQueryRef = useRef<string | null>(null);

    useEffect(() => {
        void loadIndex();
    }, [loadIndex]);

    useEffect(() => {
        if (!requestedRuleId || appliedRuleQueryRef.current === `${page.url}:${requestedRuleId}`) return;
        if (!indexData) return;
        appliedRuleQueryRef.current = `${page.url}:${requestedRuleId}`;
        setSelectedRuleId(requestedRuleId);
    }, [indexData, page.url, requestedRuleId]);

    useEffect(() => {
        if (!slug || !selectedRuleId || !canDraft) return;
        fetchWorkspaceJson<IngestionItemsResponse>(slug, '/ingestion/items?limit=20&for_rule_test=true')
            .then((response) => {
                const normalized = response.items.filter((item) => item.ingestion_state === 'normalized');
                setItems(normalized);
                setSelectedItemIds(normalized.slice(0, 5).map((item) => item.id));
            })
            .catch((error) => setItemsError(errorMessage(error)));
    }, [slug, selectedRuleId, canDraft]);

    useEffect(() => {
        if (selectedRuleId) void loadDetail(selectedRuleId);
    }, [loadDetail, selectedRuleId]);

    const selectedRule = detail?.rule ?? indexData?.rules.find((rule) => rule.id === selectedRuleId) ?? null;
    const selectedVersions = detail?.versions ?? [];
    const subjectVersion = targetVersion(selectedRule, selectedVersions);

    const lastDefaultSimulationVersionId = useRef<string | null>(null);
    useEffect(() => {
        if (!subjectVersion || lastDefaultSimulationVersionId.current === subjectVersion.id) return;
        lastDefaultSimulationVersionId.current = subjectVersion.id;
        setSelectedSimulationVersionIds([subjectVersion.id]);
    }, [subjectVersion]);

    const subjectTest = testForVersion(indexData?.simulation_summaries ?? [], subjectVersion?.id);
    useEffect(() => {
        if (!detail || !subjectVersion) return;
        const simulationId =
            subjectTest?.simulation_id ??
            detail.simulations.find((simulation) =>
                arrayValue(simulation.rule_snapshots_json).some(
                    (snapshot) => objectValue(snapshot)?.rule_version_id === subjectVersion.id,
                ),
            )?.id;
        if (simulationId) void loadSimulation(simulationId);
        else setSimulationDetail(null);
    }, [detail, subjectVersion, subjectTest?.simulation_id, loadSimulation]);

    useEffect(() => {
        setSimulationKey(`rule-simulation-${crypto.randomUUID()}`);
    }, [selectedItemIds, selectedSimulationVersionIds]);

    const versionsByRule = useMemo(() => {
        const map = new Map<string, BusinessRuleVersion[]>();
        for (const version of indexData?.versions ?? []) {
            map.set(version.rule_id, [...(map.get(version.rule_id) ?? []), version]);
        }
        return map;
    }, [indexData]);

    const latestVersionByRule = useMemo(() => {
        const map = new Map<string, BusinessRuleVersion>();
        for (const [ruleId, versions] of versionsByRule) {
            const sorted = [...versions].sort((a, b) => b.version_number - a.version_number);
            if (sorted[0]) map.set(ruleId, sorted[0]);
        }
        return map;
    }, [versionsByRule]);

    const simulationRulesById = useMemo(() => {
        const map = new Map((indexData?.rules ?? []).map((rule) => [rule.id, rule]));
        if (selectedRule) map.set(selectedRule.id, selectedRule);
        return map;
    }, [indexData?.rules, selectedRule]);

    const simulationVersionsById = useMemo(() => {
        const map = new Map<string, BusinessRuleVersion>();
        for (const version of indexData?.versions ?? []) map.set(version.id, version);
        for (const version of selectedVersions) map.set(version.id, version);
        return map;
    }, [indexData?.versions, selectedVersions]);

    const versionIsInert = useCallback(
        (version: BusinessRuleVersion) => !isCurrentEnabledVersion(simulationRulesById.get(version.rule_id), version),
        [simulationRulesById],
    );

    const otherSimulationVersions = useMemo(() => {
        if (!indexData || !selectedRuleId) return { currentEnabled: [], inert: [] };
        const latestVersions = indexData.versions
            .filter(
                (version) =>
                    version.rule_id !== selectedRuleId && latestVersionByRule.get(version.rule_id)?.id === version.id,
            )
            .sort((a, b) => a.rule_id.localeCompare(b.rule_id));
        return {
            currentEnabled: indexData.versions
                .filter((version) => version.rule_id !== selectedRuleId && !versionIsInert(version))
                .sort((a, b) => a.rule_id.localeCompare(b.rule_id)),
            inert: latestVersions.filter(versionIsInert),
        };
    }, [indexData, latestVersionByRule, selectedRuleId, versionIsInert]);

    const selectedInertVersionIds = useMemo(
        () =>
            selectedSimulationVersionIds.filter((versionId) => {
                const version = simulationVersionsById.get(versionId);
                return !version || versionIsInert(version);
            }),
        [selectedSimulationVersionIds, simulationVersionsById, versionIsInert],
    );
    const hasIsolatedInertSelection = selectedInertVersionIds.length > 0;
    const subjectIsCurrentEnabled = subjectVersion ? isCurrentEnabledVersion(selectedRule, subjectVersion) : false;

    const toggleCurrentSimulationVersion = useCallback((version: BusinessRuleVersion, checked: boolean) => {
        setSelectedSimulationVersionIds((current) =>
            checked ? [...new Set([...current, version.id])] : current.filter((id) => id !== version.id),
        );
    }, []);

    const toggleInertSimulationVersion = useCallback((version: BusinessRuleVersion, checked: boolean) => {
        setSelectedSimulationVersionIds((current) =>
            checked ? [version.id] : current.filter((id) => id !== version.id),
        );
    }, []);

    const approvalEvidence = useMemo(() => {
        if (!subjectVersion || !simulationDetail)
            return { usable: false, reason: 'No fresh simulation is loaded for this exact rule version.' };
        const includesVersion = simulationDetail.evaluations.some(
            (evaluation) => evaluation.rule_version_id === subjectVersion.id,
        );
        if (!includesVersion) {
            return { usable: false, reason: 'The loaded simulation does not include this exact pending rule version.' };
        }
        if (simulationDetail.freshness === 'expired') {
            return { usable: false, reason: 'Simulation snapshot is expired; rerun before approval.' };
        }
        if (simulationDetail.freshness === 'stale') {
            return {
                usable: false,
                reason: 'Simulation snapshot is stale because live row or target state changed; rerun before approval.',
            };
        }
        if (simulationDetail.freshness !== 'fresh') {
            return { usable: false, reason: 'Simulation freshness is unavailable; rerun before approval.' };
        }
        return {
            usable: true,
            reason: `Fresh snapshot ${shortHash(simulationDetail.simulation.snapshot_sha256, 12)} covers this exact version.`,
        };
    }, [simulationDetail, subjectVersion]);

    const astForSubject = parseCanonicalAst(subjectVersion);
    const editableAst = astForSubject ? parseAstDraft(astForSubject, workspace?.functional_currency ?? 'PHP') : null;
    const previousVersion = useMemo(() => {
        if (!subjectVersion) return undefined;
        return selectedVersions.find((version) => version.version_number === subjectVersion.version_number - 1);
    }, [selectedVersions, subjectVersion]);
    const versionDiff = useMemo(() => {
        const beforeAst = parseCanonicalAst(previousVersion);
        const afterAst = parseCanonicalAst(subjectVersion);
        if (!beforeAst || !afterAst || !previousVersion || !subjectVersion) return [];
        const before: JsonObject = {
            canonical_ast: beforeAst,
            priority: previousVersion.priority,
            rule_origin: previousVersion.rule_origin,
        };
        const after: JsonObject = {
            canonical_ast: afterAst,
            priority: subjectVersion.priority,
            rule_origin: subjectVersion.rule_origin,
        };
        return diffJson(before, after).slice(0, 80);
    }, [previousVersion, subjectVersion]);

    const transition = async (targetStatus: string, versionId = subjectVersion?.id) => {
        if (!slug || !selectedRule || !versionId) return;
        const requestId = detailRequestRef.current;
        setTransitioning(targetStatus);
        setDetailError(null);
        setMutationMessage(null);
        try {
            const outcome = await postWorkspaceJson<RuleMutationOutcome>(
                slug,
                `/rules/${encodeURIComponent(selectedRule.id)}/transitions`,
                {
                    version_id: versionId,
                    lifecycle_version: selectedRule.lifecycle_version,
                    target_status: targetStatus,
                    reason: null,
                    idempotency_key: `rule-transition-${targetStatus}-${crypto.randomUUID()}`,
                },
                forbiddenMessage,
            );
            await loadIndex();
            if (requestId !== detailRequestRef.current) return;
            setMutationMessage(
                `${stateLabel(outcome.status)} transition recorded for rule version ${outcome.version_number}.`,
            );
            await loadDetail(selectedRule.id);
        } catch (error) {
            if (requestId === detailRequestRef.current) setDetailError(errorMessage(error));
        } finally {
            setTransitioning(null);
        }
    };

    const runSimulation = async () => {
        if (!slug || selectedSimulationVersionIds.length === 0 || selectedItemIds.length === 0) return;
        const requestId = detailRequestRef.current;
        setRunningSimulation(true);
        setSimulationError(null);
        setMutationMessage(null);
        try {
            const outcome = await postWorkspaceJson<RuleSimulationOutcome>(
                slug,
                '/rules/simulations',
                {
                    rule_version_ids: selectedSimulationVersionIds,
                    ingestion_item_ids: selectedItemIds,
                    expires_in_seconds: 3600,
                    idempotency_key: simulationKey,
                },
                forbiddenMessage,
            );
            const refreshed = await loadIndex();
            if (requestId !== detailRequestRef.current) return;
            setMutationMessage(
                `${outcome.idempotent_replay ? 'Replayed stored simulation' : 'Created simulation'} with ${outcome.evaluation_count} exact evaluations; no effects were applied.`,
            );
            setSimulationKey(`rule-simulation-${crypto.randomUUID()}`);
            const nextTest = testForVersion(refreshed?.simulation_summaries ?? [], subjectVersion?.id);
            if (
                nextTest?.simulation_id !== outcome.simulation_id ||
                subjectTest?.simulation_id === outcome.simulation_id
            )
                await loadSimulation(outcome.simulation_id);
        } catch (error) {
            if (requestId === detailRequestRef.current) setSimulationError(errorMessage(error));
        } finally {
            setRunningSimulation(false);
        }
    };

    const canEditCurrent =
        Boolean(selectedRule && subjectVersion && editableAst) &&
        ['draft', 'suggested', 'rejected', 'approved', 'enabled', 'disabled'].includes(selectedRule?.status ?? '') &&
        !['pending_approval', 'approved', 'enabled'].includes(selectedRule?.revision_status ?? '');
    const effectiveLifecycleStatus = selectedRule?.revision_status ?? selectedRule?.status ?? '';
    const approvalBlocked = !approvalEvidence.usable;

    const [scan, setScan] = useState(false);
    const [tab, setTab] = useState('Review');
    const dialog = useRef<HTMLDialogElement>(null);
    const base = workspacePath(slug, '/rules');
    useEffect(() => {
        const panel = dialog.current;
        if (!panel) return;
        if (selectedRuleId || scan) panel.showModal();
        else panel.close();
    }, [selectedRuleId, scan]);
    const close = () => {
        detailRequestRef.current++;
        simulationRequestRef.current++;
        setSelectedRuleId(null);
        setDetail(null);
        setDetailError(null);
        setSimulationError(null);
        setScan(false);
        setTab('Review');
        setMutationMessage(null);
        lastDefaultSimulationVersionId.current = null;
    };
    return (
        <AppLayout>
            <Head title="Rules" />
            <div className="mx-auto w-full max-w-[1500px] p-3 text-slate-950 sm:p-6 xl:p-8 dark:text-slate-100">
                <header className="mb-5 flex flex-wrap items-center justify-between gap-3">
                    <h1 className="mr-auto text-2xl font-bold tracking-tight">Rules</h1>
                    <div className="flex flex-wrap gap-2">
                        <button
                            className={button}
                            aria-label="Refresh rules"
                            disabled={loadingIndex}
                            onClick={() => void loadIndex()}
                        >
                            <RefreshCw size={16} className={loadingIndex ? 'animate-spin' : ''} />
                        </button>
                        {canDraft && (
                            <>
                                <button className={button} disabled={!indexData} onClick={() => setScan(true)}>
                                    <ScanLine size={17} /> AI scan
                                </button>
                                <Link className={primary} href={`${base}/new`}>
                                    <Plus size={17} />
                                    New rule
                                </Link>
                            </>
                        )}
                    </div>
                </header>
                <div className="mb-5">
                    <RulesNotActiveNotice>
                        You can write, test and enable rules, but this version does not apply them to imported
                        transactions.
                    </RulesNotActiveNotice>
                </div>
                {indexError && <ErrorPanel title="Could not load rules" message={indexError} />}
                {!indexData && loadingIndex && <p role="status">Loading rules…</p>}
                {indexData && (
                    <Queue
                        data={indexData}
                        canDraft={canDraft}
                        canPost={canPost}
                        open={(id, view) => {
                            setSelectedRuleId(id);
                            setTab(view);
                        }}
                    />
                )}
                <dialog
                    ref={dialog}
                    aria-label={scan ? 'AI scan' : 'Rule details'}
                    className="fixed inset-y-0 left-auto m-0 h-dvh max-h-none w-full max-w-3xl overflow-hidden bg-slate-50 text-slate-950 shadow-xl backdrop:bg-slate-950/30 dark:border-l dark:border-slate-700 dark:backdrop:bg-black/60 dark:bg-slate-950 dark:text-white"
                    onCancel={(e) => {
                        e.preventDefault();
                        close();
                    }}
                    onClick={(e) => {
                        if (e.target === dialog.current) close();
                    }}
                >
                    <div className="flex h-full flex-col">
                        <div className="flex items-center gap-2 border-b border-slate-200 bg-white p-3 dark:border-slate-700 dark:bg-slate-900">
                            {scan ? (
                                <h2 className="pl-2 font-bold">AI scan</h2>
                            ) : (
                                <div className="flex min-w-0 flex-wrap gap-1">
                                    {['Review', 'Test', 'Versions', 'History'].map((view) => (
                                        <button
                                            key={view}
                                            aria-pressed={tab === view}
                                            className="cursor-pointer rounded-lg px-2 py-2 text-sm font-medium hover:underline aria-pressed:bg-emerald-100 aria-pressed:text-emerald-900 dark:aria-pressed:bg-emerald-950 dark:aria-pressed:text-emerald-200"
                                            onClick={() => setTab(view)}
                                        >
                                            {view}
                                        </button>
                                    ))}
                                </div>
                            )}
                            <button aria-label="Close" className={`${button} ml-auto`} onClick={close}>
                                <X size={17} />
                            </button>
                        </div>
                        <div key={tab} className="min-h-0 space-y-3 overflow-y-auto overscroll-contain p-3 sm:p-5">
                            {mutationMessage && (
                                <p role="status" className="text-sm font-medium">
                                    {mutationMessage}
                                </p>
                            )}
                            {scan && indexData && <Scan slug={slug} data={indexData} />}
                            {selectedRuleId && (
                                <>
                                    {detailError && (
                                        <ErrorPanel title="Rule action or detail failed" message={detailError} />
                                    )}
                                    {loadingDetail ? (
                                        <div className="rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                                            <Loader2 className="h-5 w-5 animate-spin text-[#2a9d8f]" />
                                        </div>
                                    ) : !selectedRule || !detail ? null : (
                                        <>
                                            {tab === 'Review' && (
                                                <section className="min-w-0 rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                                                    <div className="flex flex-wrap items-start justify-between gap-3">
                                                        <div className="min-w-0">
                                                            <div className="flex flex-wrap items-center gap-2">
                                                                <h2 className="text-lg font-bold wrap-anywhere text-slate-950 dark:text-white">
                                                                    {ruleName(selectedRule)}
                                                                </h2>
                                                                <StatusBadge status={selectedRule.status} />
                                                                {selectedRule.revision_status && (
                                                                    <StatusBadge
                                                                        status={`${selectedRule.revision_status}_revision`}
                                                                    />
                                                                )}
                                                                {indexData && astForSubject && (
                                                                    <p className="mt-3 text-sm wrap-anywhere">
                                                                        <strong className="capitalize">
                                                                            {stringValue(astForSubject.stage) ??
                                                                                'classify'}
                                                                        </strong>{' '}
                                                                        ·{' '}
                                                                        {conditionText(
                                                                            astForSubject.condition,
                                                                            indexData,
                                                                        )}
                                                                    </p>
                                                                )}{' '}
                                                            </div>
                                                            <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">
                                                                {subjectVersion
                                                                    ? actionSummary(
                                                                          subjectVersion,
                                                                          indexData?.accounts ?? [],
                                                                          indexData?.parties ?? [],
                                                                      )
                                                                    : 'No version disclosed'}
                                                            </p>
                                                        </div>
                                                        <div className="flex flex-wrap gap-2">
                                                            {canDraft && effectiveLifecycleStatus === 'learned' && (
                                                                <button
                                                                    type="button"
                                                                    disabled={transitioning !== null}
                                                                    onClick={() => void transition('suggested')}
                                                                    className={primaryButton()}
                                                                >
                                                                    {transitioning === 'suggested' && (
                                                                        <Loader2 className="h-4 w-4 animate-spin" />
                                                                    )}
                                                                    Mark suggested
                                                                </button>
                                                            )}
                                                            {canDraft && effectiveLifecycleStatus === 'suggested' && (
                                                                <button
                                                                    type="button"
                                                                    disabled={transitioning !== null}
                                                                    onClick={() => void transition('draft')}
                                                                    className={primaryButton()}
                                                                >
                                                                    {transitioning === 'draft' && (
                                                                        <Loader2 className="h-4 w-4 animate-spin" />
                                                                    )}
                                                                    Move to draft
                                                                </button>
                                                            )}
                                                            {canDraft && effectiveLifecycleStatus === 'rejected' && (
                                                                <button
                                                                    type="button"
                                                                    disabled={transitioning !== null}
                                                                    onClick={() => void transition('draft')}
                                                                    className={secondaryButton()}
                                                                >
                                                                    Return to draft
                                                                </button>
                                                            )}
                                                            {canPost &&
                                                                ['learned', 'suggested', 'draft'].includes(
                                                                    effectiveLifecycleStatus,
                                                                ) && (
                                                                    <button
                                                                        type="button"
                                                                        disabled={transitioning !== null}
                                                                        onClick={() => void transition('rejected')}
                                                                        className={secondaryButton()}
                                                                        title="Rejection requires approval/post capability even for untriaged learned candidates."
                                                                    >
                                                                        Reject candidate
                                                                    </button>
                                                                )}
                                                            {canDraft && canEditCurrent && (
                                                                <Link
                                                                    href={`${base}/${selectedRule.id}/edit`}
                                                                    className={secondaryButton()}
                                                                >
                                                                    <FileDiff size={16} /> Edit rule
                                                                </Link>
                                                            )}
                                                            {canPost && effectiveLifecycleStatus === 'draft' && (
                                                                <button
                                                                    type="button"
                                                                    disabled={transitioning !== null}
                                                                    onClick={() => void transition('pending_approval')}
                                                                    className={primaryButton()}
                                                                >
                                                                    {transitioning === 'pending_approval' && (
                                                                        <Loader2 className="h-4 w-4 animate-spin" />
                                                                    )}{' '}
                                                                    Submit for approval
                                                                </button>
                                                            )}
                                                            {canPost &&
                                                                effectiveLifecycleStatus === 'pending_approval' && (
                                                                    <>
                                                                        <button
                                                                            type="button"
                                                                            disabled={
                                                                                transitioning !== null ||
                                                                                approvalBlocked
                                                                            }
                                                                            onClick={() => void transition('approved')}
                                                                            className={primaryButton()}
                                                                            title={approvalEvidence.reason}
                                                                        >
                                                                            {transitioning === 'approved' && (
                                                                                <Loader2 className="h-4 w-4 animate-spin" />
                                                                            )}{' '}
                                                                            Approve rule
                                                                        </button>
                                                                        <button
                                                                            type="button"
                                                                            disabled={transitioning !== null}
                                                                            onClick={() => void transition('rejected')}
                                                                            className={secondaryButton()}
                                                                        >
                                                                            Reject
                                                                        </button>
                                                                    </>
                                                                )}
                                                            {canPost && effectiveLifecycleStatus === 'approved' && (
                                                                <button
                                                                    type="button"
                                                                    disabled={transitioning !== null}
                                                                    onClick={() => void transition('enabled')}
                                                                    className={primaryButton()}
                                                                >
                                                                    {transitioning === 'enabled' && (
                                                                        <Loader2 className="h-4 w-4 animate-spin" />
                                                                    )}{' '}
                                                                    Enable rule
                                                                </button>
                                                            )}
                                                            {canPost && selectedRule.revision_status === 'approved' && (
                                                                <DiscardRevisionControl
                                                                    key={selectedRule.revision_version_id}
                                                                    disabled={transitioning !== null}
                                                                    buttonClass={secondaryButton()}
                                                                    onDiscard={() => void transition('rejected')}
                                                                />
                                                            )}
                                                            {canPost && selectedRule.current_enabled_version_id && (
                                                                <button
                                                                    type="button"
                                                                    disabled={transitioning !== null}
                                                                    onClick={() =>
                                                                        void transition(
                                                                            'disabled',
                                                                            selectedRule.current_enabled_version_id ??
                                                                                undefined,
                                                                        )
                                                                    }
                                                                    className={secondaryButton()}
                                                                >
                                                                    Disable rule
                                                                </button>
                                                            )}
                                                            {canPost && effectiveLifecycleStatus === 'disabled' && (
                                                                <button
                                                                    type="button"
                                                                    disabled={transitioning !== null}
                                                                    onClick={() => void transition('enabled')}
                                                                    className={primaryButton()}
                                                                >
                                                                    Enable rule
                                                                </button>
                                                            )}
                                                        </div>
                                                    </div>
                                                    <div className="mt-4 grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
                                                        <Field label="Origin / provenance">
                                                            {stateLabel(selectedRule.rule_origin)} ·{' '}
                                                            {selectedRule.creation_actor_type}
                                                            {selectedRule.agent_provenance
                                                                ? ' · agent-generated'
                                                                : ' · manual workspace rule'}
                                                        </Field>
                                                        <Field label="Lifecycle version">
                                                            {selectedRule.lifecycle_version}
                                                        </Field>
                                                        <Field label="Priority">
                                                            {subjectVersion?.priority ?? selectedRule.priority}
                                                        </Field>
                                                        {revisionName(selectedRule, subjectVersion) !==
                                                            ruleName(selectedRule) && (
                                                            <Field label="Name once enabled">
                                                                {revisionName(selectedRule, subjectVersion)}
                                                            </Field>
                                                        )}
                                                        <Field label="Updated">
                                                            {formatDateTime(selectedRule.updated_at)}
                                                        </Field>
                                                    </div>
                                                    {effectiveLifecycleStatus === 'pending_approval' && (
                                                        <div className="mt-3 rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-900/70 dark:bg-amber-950/35 dark:text-amber-100">
                                                            <div className="flex items-start gap-2">
                                                                <Info className="mt-0.5 h-4 w-4 shrink-0" />
                                                                <p>
                                                                    {approvalEvidence.reason} Approval does not enable
                                                                    this rule.
                                                                </p>
                                                            </div>
                                                        </div>
                                                    )}{' '}
                                                </section>
                                            )}
                                            {tab === 'Versions' && (
                                                <section className="min-w-0 rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                                                    <div className="flex flex-wrap items-start justify-between gap-3">
                                                        <div>
                                                            <h3 className="text-base font-bold text-slate-950 dark:text-white">
                                                                Immutable version and exact diff
                                                            </h3>
                                                            <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">
                                                                Edits create new immutable versions. Canonical hashes
                                                                identify the exact evaluated AST; priority and origin
                                                                are version metadata included in the diff below.
                                                            </p>
                                                        </div>
                                                        {subjectVersion && (
                                                            <StatusBadge
                                                                status={versionStatus(subjectVersion, selectedRule)}
                                                            />
                                                        )}
                                                    </div>
                                                    {subjectVersion && (
                                                        <div className="mt-4 grid gap-3 lg:grid-cols-2">
                                                            <div className="min-w-0 rounded-lg bg-slate-50 p-3 dark:bg-slate-950/50">
                                                                <Field
                                                                    label={`Current subject version v${subjectVersion.version_number}`}
                                                                    mono
                                                                >
                                                                    {subjectVersion.canonical_sha256}
                                                                </Field>
                                                                <div className="mt-2 grid gap-2 sm:grid-cols-3">
                                                                    <Field label="Schema">
                                                                        {subjectVersion.schema_version}
                                                                    </Field>
                                                                    <Field label="Evaluator">
                                                                        {subjectVersion.evaluator_version}
                                                                    </Field>
                                                                    <Field label="Normalizer">
                                                                        {subjectVersion.normalizer_version}
                                                                    </Field>
                                                                </div>
                                                            </div>
                                                            <div className="min-w-0 rounded-lg bg-slate-50 p-3 dark:bg-slate-950/50">
                                                                <Field label="Previous immutable version" mono>
                                                                    {previousVersion
                                                                        ? `v${previousVersion.version_number} · ${shortHash(previousVersion.canonical_sha256, 18)}`
                                                                        : 'No previous version'}
                                                                </Field>
                                                                <p className="mt-2 text-sm text-slate-600 dark:text-slate-300">
                                                                    {versionDiff.length > 0
                                                                        ? `${versionDiff.length} exact JSON differences from previous version.`
                                                                        : 'No AST or version-metadata differences, or no previous version to compare.'}
                                                                </p>
                                                            </div>
                                                        </div>
                                                    )}
                                                    {versionDiff.length > 0 && (
                                                        <div className="mt-3 overflow-hidden rounded-lg border border-slate-200 dark:border-slate-800">
                                                            <div className="max-h-72 overflow-auto">
                                                                <table className="w-full min-w-[620px] border-collapse text-left text-xs">
                                                                    <thead className="bg-slate-50 text-slate-600 dark:bg-slate-950 dark:text-slate-300">
                                                                        <tr>
                                                                            <th className="px-2 py-2 font-semibold">
                                                                                JSON path
                                                                            </th>
                                                                            <th className="px-2 py-2 font-semibold">
                                                                                Before
                                                                            </th>
                                                                            <th className="px-2 py-2 font-semibold">
                                                                                After
                                                                            </th>
                                                                        </tr>
                                                                    </thead>
                                                                    <tbody className="divide-y divide-slate-200 dark:divide-slate-800">
                                                                        {versionDiff.map((entry) => (
                                                                            <tr key={entry.path}>
                                                                                <td className="px-2 py-2 font-mono wrap-anywhere text-slate-700 dark:text-slate-200">
                                                                                    {entry.path}
                                                                                </td>
                                                                                <td className="px-2 py-2 font-mono wrap-anywhere text-rose-700 dark:text-rose-300">
                                                                                    {formatDiffValue(entry.before)}
                                                                                </td>
                                                                                <td className="px-2 py-2 font-mono wrap-anywhere text-emerald-700 dark:text-emerald-300">
                                                                                    {formatDiffValue(entry.after)}
                                                                                </td>
                                                                            </tr>
                                                                        ))}
                                                                    </tbody>
                                                                </table>
                                                            </div>
                                                        </div>
                                                    )}
                                                    {astForSubject && (
                                                        <div className="mt-3">
                                                            <JsonDetails
                                                                label="Canonical AST (read-only audit view)"
                                                                value={astForSubject}
                                                            />
                                                        </div>
                                                    )}
                                                    {!editableAst && subjectVersion && (
                                                        <p className="mt-3 rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-900/70 dark:bg-amber-950/35 dark:text-amber-100">
                                                            This version contains conditions that cannot be edited
                                                            here.{' '}
                                                        </p>
                                                    )}
                                                </section>
                                            )}
                                            {tab === 'Test' && (
                                                <section className="min-w-0 rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                                                    <div className="flex flex-wrap items-start justify-between gap-3">
                                                        <div>
                                                            <h3 className="flex items-center gap-2 text-base font-bold text-slate-950 dark:text-white">
                                                                <FlaskConical className="h-4 w-4 text-[#2a9d8f]" /> Test
                                                                rule
                                                            </h3>
                                                            <p className="mt-1 max-w-3xl text-sm text-slate-600 dark:text-slate-300">
                                                                Test against selected transactions without changing the
                                                                books. When testing one chained rule, Books includes
                                                                enabled earlier stages.
                                                            </p>
                                                        </div>
                                                        <button
                                                            type="button"
                                                            onClick={() => void runSimulation()}
                                                            disabled={
                                                                !canDraft ||
                                                                runningSimulation ||
                                                                selectedItemIds.length === 0 ||
                                                                selectedSimulationVersionIds.length === 0
                                                            }
                                                            className={primaryButton()}
                                                        >
                                                            {runningSimulation && (
                                                                <Loader2 className="h-4 w-4 animate-spin" />
                                                            )}{' '}
                                                            Run test
                                                        </button>
                                                    </div>
                                                    {simulationError && (
                                                        <div className="mt-3">
                                                            <ErrorPanel
                                                                title="Simulation failed"
                                                                message={simulationError}
                                                            />
                                                        </div>
                                                    )}
                                                    {itemsError && (
                                                        <div className="mt-3">
                                                            <ErrorPanel
                                                                title="Review rows could not be loaded"
                                                                message={itemsError}
                                                            />
                                                        </div>
                                                    )}

                                                    <div className="mt-4 grid gap-4 xl:grid-cols-2">
                                                        <div className="min-w-0 rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                                                            <h4 className="text-sm font-bold text-slate-900 dark:text-slate-100">
                                                                Rule versions to evaluate
                                                            </h4>
                                                            <div className="mt-2 max-h-56 space-y-2 overflow-y-auto pr-1">
                                                                {subjectVersion && (
                                                                    <label className="flex items-start gap-2 rounded-md bg-slate-50 p-2 text-sm dark:bg-slate-950/50">
                                                                        <input
                                                                            type="checkbox"
                                                                            checked={selectedSimulationVersionIds.includes(
                                                                                subjectVersion.id,
                                                                            )}
                                                                            onChange={(event) =>
                                                                                subjectIsCurrentEnabled
                                                                                    ? toggleCurrentSimulationVersion(
                                                                                          subjectVersion,
                                                                                          event.target.checked,
                                                                                      )
                                                                                    : toggleInertSimulationVersion(
                                                                                          subjectVersion,
                                                                                          event.target.checked,
                                                                                      )
                                                                            }
                                                                            disabled={
                                                                                subjectIsCurrentEnabled &&
                                                                                hasIsolatedInertSelection
                                                                            }
                                                                            className="mt-1 h-4 w-4 rounded border-slate-300 text-[#2a9d8f] focus:ring-[#2a9d8f] disabled:cursor-not-allowed disabled:opacity-50"
                                                                        />
                                                                        <span className="min-w-0">
                                                                            <span className="font-semibold">
                                                                                This rule v
                                                                                {subjectVersion.version_number}
                                                                            </span>
                                                                            <span
                                                                                className={`mt-1 inline-flex rounded-md border px-1.5 py-0.5 text-[10px] font-bold ${
                                                                                    subjectIsCurrentEnabled
                                                                                        ? 'border-emerald-200 bg-emerald-50 text-emerald-700 dark:border-emerald-900/70 dark:bg-emerald-950/35 dark:text-emerald-300'
                                                                                        : 'border-amber-200 bg-amber-50 text-amber-800 dark:border-amber-900/70 dark:bg-amber-950/35 dark:text-amber-200'
                                                                                }`}
                                                                            >
                                                                                {subjectIsCurrentEnabled
                                                                                    ? 'Enabled'
                                                                                    : 'Preview only'}
                                                                            </span>
                                                                        </span>
                                                                    </label>
                                                                )}
                                                                <details>
                                                                    <summary className="cursor-pointer py-2 text-sm font-medium">
                                                                        Change test selection (
                                                                        {selectedSimulationVersionIds.length})
                                                                    </summary>

                                                                    <div className="space-y-2 border-t border-slate-200 pt-3 dark:border-slate-800">
                                                                        <div>
                                                                            <p className="text-xs font-bold tracking-wide text-slate-600 uppercase dark:text-slate-300">
                                                                                Enabled rules
                                                                            </p>
                                                                            <p className="mt-0.5 text-xs text-slate-500 dark:text-slate-400">
                                                                                Choose multiple enabled rules to test
                                                                                them together.
                                                                            </p>
                                                                        </div>
                                                                        {otherSimulationVersions.currentEnabled
                                                                            .length === 0 ? (
                                                                            <p className="rounded-md bg-slate-50 px-2 py-2 text-xs text-slate-500 dark:bg-slate-950/50 dark:text-slate-400">
                                                                                No other enabled versions.
                                                                            </p>
                                                                        ) : (
                                                                            otherSimulationVersions.currentEnabled.map(
                                                                                (version) => {
                                                                                    const rule =
                                                                                        simulationRulesById.get(
                                                                                            version.rule_id,
                                                                                        );
                                                                                    return (
                                                                                        <label
                                                                                            key={version.id}
                                                                                            className="flex items-start gap-2 rounded-md bg-slate-50 p-2 text-sm dark:bg-slate-950/50"
                                                                                        >
                                                                                            <input
                                                                                                type="checkbox"
                                                                                                checked={selectedSimulationVersionIds.includes(
                                                                                                    version.id,
                                                                                                )}
                                                                                                onChange={(event) =>
                                                                                                    toggleCurrentSimulationVersion(
                                                                                                        version,
                                                                                                        event.target
                                                                                                            .checked,
                                                                                                    )
                                                                                                }
                                                                                                disabled={
                                                                                                    hasIsolatedInertSelection
                                                                                                }
                                                                                                className="mt-1 h-4 w-4 rounded border-slate-300 text-[#2a9d8f] focus:ring-[#2a9d8f] disabled:cursor-not-allowed disabled:opacity-50"
                                                                                            />
                                                                                            <span className="min-w-0">
                                                                                                <span className="font-semibold">
                                                                                                    {ruleName(rule)} v
                                                                                                    {
                                                                                                        version.version_number
                                                                                                    }
                                                                                                </span>
                                                                                                <span className="ml-1 rounded-md border border-emerald-200 bg-emerald-50 px-1.5 py-0.5 text-[10px] font-bold text-emerald-700 dark:border-emerald-900/70 dark:bg-emerald-950/35 dark:text-emerald-300">
                                                                                                    current enabled
                                                                                                </span>
                                                                                                <span className="block text-[11px] text-slate-500 dark:text-slate-400">
                                                                                                    priority{' '}
                                                                                                    {version.priority} ·
                                                                                                    hash{' '}
                                                                                                    {shortHash(
                                                                                                        version.canonical_sha256,
                                                                                                        10,
                                                                                                    )}
                                                                                                </span>
                                                                                            </span>
                                                                                        </label>
                                                                                    );
                                                                                },
                                                                            )
                                                                        )}
                                                                    </div>

                                                                    <div className="space-y-2 border-t border-slate-200 pt-3 dark:border-slate-800">
                                                                        <div>
                                                                            <p className="text-xs font-bold tracking-wide text-amber-700 uppercase dark:text-amber-300">
                                                                                Other previews
                                                                            </p>
                                                                            <p className="mt-0.5 text-xs text-slate-500 dark:text-slate-400">
                                                                                Choose one candidate instead of the
                                                                                current selection.
                                                                            </p>
                                                                        </div>
                                                                        {otherSimulationVersions.inert.length === 0 ? (
                                                                            <p className="rounded-md bg-amber-50 px-2 py-2 text-xs text-amber-800 dark:bg-amber-950/30 dark:text-amber-200">
                                                                                No other drafts or older versions.
                                                                            </p>
                                                                        ) : (
                                                                            otherSimulationVersions.inert.map(
                                                                                (version) => {
                                                                                    const rule =
                                                                                        simulationRulesById.get(
                                                                                            version.rule_id,
                                                                                        );
                                                                                    const nonCurrentEnabledRule =
                                                                                        rule?.status === 'enabled';
                                                                                    return (
                                                                                        <label
                                                                                            key={version.id}
                                                                                            className="flex items-start gap-2 rounded-md border border-amber-200 bg-amber-50 p-2 text-sm dark:border-amber-900/60 dark:bg-amber-950/20"
                                                                                        >
                                                                                            <input
                                                                                                type="checkbox"
                                                                                                checked={selectedSimulationVersionIds.includes(
                                                                                                    version.id,
                                                                                                )}
                                                                                                onChange={(event) =>
                                                                                                    toggleInertSimulationVersion(
                                                                                                        version,
                                                                                                        event.target
                                                                                                            .checked,
                                                                                                    )
                                                                                                }
                                                                                                className="mt-1 h-4 w-4 rounded border-amber-300 text-amber-600 focus:ring-amber-500"
                                                                                            />
                                                                                            <span className="min-w-0">
                                                                                                <span className="font-semibold">
                                                                                                    {ruleName(rule)} v
                                                                                                    {
                                                                                                        version.version_number
                                                                                                    }
                                                                                                </span>
                                                                                                <span className="ml-1 rounded-md border border-amber-300 bg-white px-1.5 py-0.5 text-[10px] font-bold text-amber-800 dark:border-amber-800 dark:bg-amber-950/50 dark:text-amber-200">
                                                                                                    Preview
                                                                                                </span>
                                                                                                <span className="block text-[11px] text-amber-800 dark:text-amber-200">
                                                                                                    {nonCurrentEnabledRule
                                                                                                        ? 'Older version'
                                                                                                        : stateLabel(
                                                                                                              rule?.status ??
                                                                                                                  'unknown',
                                                                                                          )}
                                                                                                </span>
                                                                                                <span className="block text-[11px] text-slate-500 dark:text-slate-400">
                                                                                                    priority{' '}
                                                                                                    {version.priority} ·
                                                                                                    hash{' '}
                                                                                                    {shortHash(
                                                                                                        version.canonical_sha256,
                                                                                                        10,
                                                                                                    )}
                                                                                                </span>
                                                                                            </span>
                                                                                        </label>
                                                                                    );
                                                                                },
                                                                            )
                                                                        )}
                                                                        {hasIsolatedInertSelection && (
                                                                            <p className="rounded-md border border-amber-300 bg-amber-100 px-2 py-2 text-xs font-semibold text-amber-900 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-100">
                                                                                Clear the preview selection to combine
                                                                                enabled versions.
                                                                            </p>
                                                                        )}
                                                                    </div>
                                                                </details>
                                                            </div>
                                                        </div>
                                                        <div className="min-w-0 rounded-lg border border-slate-200 p-3 dark:border-slate-800">
                                                            <h4 className="text-sm font-bold text-slate-900 dark:text-slate-100">
                                                                Transactions
                                                            </h4>
                                                            <div className="mt-2 max-h-56 space-y-2 overflow-y-auto pr-1">
                                                                {items.length === 0 ? (
                                                                    <p className="rounded-md bg-slate-50 px-2 py-3 text-sm text-slate-500 dark:bg-slate-950/50 dark:text-slate-400">
                                                                        There are no transactions to test with. Upload a
                                                                        statement under Reconciliations first.
                                                                    </p>
                                                                ) : (
                                                                    items.map((item) => (
                                                                        <label
                                                                            key={item.id}
                                                                            className="flex items-start gap-2 rounded-md bg-slate-50 p-2 text-sm dark:bg-slate-950/50"
                                                                        >
                                                                            <input
                                                                                type="checkbox"
                                                                                checked={selectedItemIds.includes(
                                                                                    item.id,
                                                                                )}
                                                                                onChange={(event) =>
                                                                                    setSelectedItemIds((current) =>
                                                                                        event.target.checked
                                                                                            ? [
                                                                                                  ...new Set([
                                                                                                      ...current,
                                                                                                      item.id,
                                                                                                  ]),
                                                                                              ]
                                                                                            : current.filter(
                                                                                                  (id) =>
                                                                                                      id !== item.id,
                                                                                              ),
                                                                                    )
                                                                                }
                                                                                className="mt-1 h-4 w-4 rounded border-slate-300 text-[#2a9d8f] focus:ring-[#2a9d8f]"
                                                                            />
                                                                            <span className="min-w-0 flex-1">
                                                                                <span className="block truncate font-semibold text-slate-800 dark:text-slate-100">
                                                                                    {item.description}
                                                                                </span>
                                                                                <span className="block text-[11px] text-slate-500 dark:text-slate-400">
                                                                                    {item.transaction_date} ·{' '}
                                                                                    {formatMoney(
                                                                                        item.amount,
                                                                                        item.currency_code,
                                                                                    )}{' '}
                                                                                    · row v{item.version}
                                                                                </span>
                                                                            </span>
                                                                        </label>
                                                                    ))
                                                                )}
                                                            </div>
                                                            <p className="mt-2 text-xs text-slate-500 dark:text-slate-400">
                                                                Up to 20 recent transactions.
                                                            </p>
                                                        </div>
                                                    </div>

                                                    {simulationDetail ? (
                                                        <div className="mt-4 space-y-3">
                                                            <div
                                                                className={`rounded-xl border px-3 py-3 ${freshnessClasses(simulationDetail.freshness)}`}
                                                            >
                                                                <div className="flex flex-wrap items-center justify-between gap-2">
                                                                    <div className="flex flex-wrap items-center gap-2 font-semibold">
                                                                        <Fingerprint className="h-4 w-4" /> Snapshot{' '}
                                                                        {shortHash(
                                                                            simulationDetail.simulation.snapshot_sha256,
                                                                            16,
                                                                        )}{' '}
                                                                        · {stateLabel(simulationDetail.freshness)}
                                                                        {simulationDetail.simulation.inert_preview && (
                                                                            <span className="rounded-md border border-amber-300 bg-amber-100 px-2 py-0.5 text-[11px] font-bold text-amber-900 dark:border-amber-800 dark:bg-amber-950/50 dark:text-amber-100">
                                                                                Preview
                                                                            </span>
                                                                        )}
                                                                    </div>
                                                                    <div className="text-xs">
                                                                        expires{' '}
                                                                        {formatDateTime(
                                                                            simulationDetail.simulation.expires_at,
                                                                        )}{' '}
                                                                        · created{' '}
                                                                        {formatDateTime(
                                                                            simulationDetail.simulation.created_at,
                                                                        )}
                                                                    </div>
                                                                </div>
                                                                {simulationDetail.simulation.inert_preview && (
                                                                    <p className="mt-2 rounded-md border border-amber-300 bg-amber-100 px-2.5 py-2 text-sm font-semibold text-amber-950 dark:border-amber-800 dark:bg-amber-950/40 dark:text-amber-100">
                                                                        Preview only. This version is not active.
                                                                    </p>
                                                                )}
                                                                <p className="mt-1 text-sm">
                                                                    {simulationDetail.freshness === 'fresh'
                                                                        ? 'The immutable item, target, rule, evaluator, timezone, and currency snapshots still match live state.'
                                                                        : simulationDetail.freshness === 'stale'
                                                                          ? 'Live row or target state diverged from this immutable snapshot. Rerun before relying on or approving from it.'
                                                                          : 'This snapshot expired. Rerun before relying on or approving from it.'}
                                                                </p>
                                                            </div>
                                                            <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-5">
                                                                <Field label="Snapshot hash" mono>
                                                                    {simulationDetail.simulation.snapshot_sha256}
                                                                </Field>
                                                                <Field label="Schema / evaluator / normalizer">
                                                                    {simulationDetail.simulation.schema_version} /{' '}
                                                                    {simulationDetail.simulation.evaluator_version} /{' '}
                                                                    {simulationDetail.simulation.normalizer_version}
                                                                </Field>
                                                                <Field label="Timezone">
                                                                    {simulationDetail.simulation.workspace_timezone}
                                                                </Field>
                                                                <Field label="Currency">
                                                                    {simulationDetail.simulation.workspace_currency}
                                                                </Field>
                                                                <Field label="Evaluations">
                                                                    {simulationDetail.evaluations.length}
                                                                </Field>
                                                            </div>
                                                            <div className="rounded-lg border border-slate-200 bg-slate-50 px-3 py-2 text-sm text-slate-700 dark:border-slate-800 dark:bg-slate-950/50 dark:text-slate-200">
                                                                Conflict resolution: workspace-origin rules outrank
                                                                imported/template origins; more specific
                                                                account/source/direction/reference and narrower
                                                                amount/date ranges win. Equal specificity uses higher
                                                                numeric priority. If no strict winner exists, assignment
                                                                is suppressed as a conflict instead of guessing.
                                                            </div>
                                                            <div className="grid gap-3">
                                                                {simulationDetail.evaluations.map((evaluation) => (
                                                                    <EvaluationCard
                                                                        key={evaluation.id}
                                                                        evaluation={evaluation}
                                                                        simulation={simulationDetail.simulation}
                                                                        accounts={indexData?.accounts ?? []}
                                                                        parties={indexData?.parties ?? []}
                                                                    />
                                                                ))}
                                                            </div>
                                                        </div>
                                                    ) : (
                                                        <div className="mt-4 rounded-xl border border-dashed border-slate-300 px-4 py-8 text-center dark:border-slate-700">
                                                            <Clock3 className="mx-auto h-7 w-7 text-slate-300 dark:text-slate-600" />
                                                            <p className="mt-2 text-sm font-semibold text-slate-800 dark:text-slate-100">
                                                                No test selected
                                                            </p>
                                                            <p className="mt-1 text-sm text-slate-500 dark:text-slate-400">
                                                                Run an exact simulation before submitting or approving
                                                                this rule.
                                                            </p>
                                                        </div>
                                                    )}
                                                </section>
                                            )}
                                            {tab === 'History' && (
                                                <>
                                                    {' '}
                                                    <section className="min-w-0 rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                                                        <h3 className="flex items-center gap-2 text-base font-bold text-slate-950 dark:text-white">
                                                            <Fingerprint className="h-4 w-4 text-[#2a9d8f]" />{' '}
                                                            Correction-feedback provenance
                                                        </h3>
                                                        <p className="mt-1 text-sm text-slate-600 dark:text-slate-300">
                                                            Positive correction evidence is immutable audit provenance.
                                                            It does not make this candidate authoritative.
                                                        </p>
                                                        <div className="mt-4">
                                                            <RuleFeedbackProvenancePanel
                                                                slug={slug}
                                                                rows={detail.feedback_provenance}
                                                                provenanceSummary={detail.rule.provenance_summary}
                                                                accounts={indexData?.accounts ?? []}
                                                                parties={indexData?.parties ?? []}
                                                                financialAccounts={indexData?.financial_accounts ?? []}
                                                            />
                                                        </div>
                                                    </section>
                                                    <section className="grid min-w-0 gap-4 xl:grid-cols-2">
                                                        <div className="min-w-0 rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                                                            <h3 className="flex items-center gap-2 text-base font-bold text-slate-950 dark:text-white">
                                                                <History className="h-4 w-4 text-[#2a9d8f]" /> Version
                                                                history
                                                            </h3>
                                                            <div className="mt-3 space-y-2">
                                                                {detail.versions.map((version) => (
                                                                    <div
                                                                        key={version.id}
                                                                        className="rounded-lg border border-slate-200 bg-slate-50 p-3 dark:border-slate-800 dark:bg-slate-950/50"
                                                                    >
                                                                        <div className="flex flex-wrap items-center justify-between gap-2">
                                                                            <p className="text-sm font-bold text-slate-900 dark:text-slate-100">
                                                                                Version {version.version_number}
                                                                            </p>
                                                                            <StatusBadge
                                                                                status={versionStatus(
                                                                                    version,
                                                                                    detail.rule,
                                                                                )}
                                                                            />
                                                                        </div>
                                                                        <p className="mt-1 font-mono text-[11px] wrap-anywhere text-slate-500 dark:text-slate-400">
                                                                            {version.canonical_sha256}
                                                                        </p>
                                                                        <p className="mt-1 text-xs text-slate-500 dark:text-slate-400">
                                                                            {formatDateTime(version.created_at)} · actor{' '}
                                                                            {version.actor_type} · priority{' '}
                                                                            {version.priority}
                                                                        </p>
                                                                    </div>
                                                                ))}
                                                            </div>
                                                        </div>
                                                        <div className="min-w-0 rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
                                                            <h3 className="text-base font-bold text-slate-950 dark:text-white">
                                                                Audit and provenance
                                                            </h3>
                                                            <div className="mt-3 max-h-96 space-y-2 overflow-y-auto pr-1">
                                                                {detail.events.map((event) => (
                                                                    <div
                                                                        key={event.id}
                                                                        className="rounded-lg bg-slate-50 p-2.5 text-sm dark:bg-slate-950/50"
                                                                    >
                                                                        <p className="font-semibold text-slate-800 dark:text-slate-100">
                                                                            {stateLabel(event.event_type)}
                                                                        </p>
                                                                        <p className="mt-0.5 text-xs text-slate-500 dark:text-slate-400">
                                                                            {formatDateTime(event.created_at)} · actor{' '}
                                                                            {event.actor_type}
                                                                            {event.previous_status || event.next_status
                                                                                ? ` · ${stateLabel(event.previous_status)} → ${stateLabel(event.next_status)}`
                                                                                : ''}
                                                                        </p>
                                                                    </div>
                                                                ))}
                                                            </div>
                                                            <div className="mt-3">
                                                                <JsonDetails
                                                                    label="Rule provenance metadata"
                                                                    value={detail.rule.provenance_summary}
                                                                />
                                                            </div>
                                                            {detail.rule.agent_provenance && (
                                                                <div className="mt-3 rounded-md border border-amber-200 bg-amber-50 px-3 py-2 text-sm text-amber-900 dark:border-amber-900/70 dark:bg-amber-950/35 dark:text-amber-100">
                                                                    <div className="flex items-start gap-2">
                                                                        <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0" />
                                                                        Agent provenance is present. This rule remains
                                                                        non-authoritative until explicit human approval
                                                                        and enablement.
                                                                    </div>
                                                                </div>
                                                            )}
                                                        </div>
                                                    </section>
                                                </>
                                            )}
                                        </>
                                    )}
                                </>
                            )}
                        </div>
                    </div>
                </dialog>
            </div>
        </AppLayout>
    );
}
