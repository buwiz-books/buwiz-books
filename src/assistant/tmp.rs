//! Tool Mapping Protocol (TMP) registry for the Books workspace assistant.
//!
//! Defines the typed, fail-closed operation catalog shared by guided chat and
//! the agent adapter. Draft, disabled, unknown, or unapproved high-risk
//! operations can never be invoked.

use std::collections::HashSet;
use std::fmt;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::models::WorkspaceRole;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Surface {
    Sql,
    Service,
    Workflow,
    Ui,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    View,
    Account,
    Category,
    Period,
    Journal,
    Party,
    Department,
    Location,
    Report,
    Reconciliation,
    Proposal,
    Rule,
    File,
    Snapshot,
    Memory,
    Enum,
    String,
    Number,
    Boolean,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    ReadOnly,
    DraftWrite,
    StagedWrite,
    Destructive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approval {
    NotRequired,
    Recommended,
    Required,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputMode {
    MetricCard,
    ComparisonCard,
    BreakdownCard,
    RankingCard,
    ExceptionsCard,
    JournalList,
    JsonProjection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    ParityTest,
    HumanReview,
    InvariantTest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationPolicy {
    DraftJournals,
    PostJournals,
    Reconcile,
    ManageSettings,
    ManageCoa,
    ManageMigration,
}

impl OperationPolicy {
    pub fn allows(self, role: WorkspaceRole) -> bool {
        match self {
            Self::DraftJournals => role.can_draft_journals(),
            Self::PostJournals => role.can_post_journals(),
            Self::Reconcile => role.can_reconcile(),
            Self::ManageSettings => role.can_manage_settings(),
            Self::ManageCoa => role.can_manage_coa(),
            Self::ManageMigration => role.can_manage_migration(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownResolver {
    ViewCurrent,
    BooksAccounts,
    BooksCategories,
    BooksPeriods,
    BooksJournals,
    BooksReference,
    BooksReports,
    BooksReconciliations,
    BooksProposals,
    BooksRules,
    AttachmentFiles,
    AttachmentSnapshots,
    MemoryPreferences,
}

impl KnownResolver {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ViewCurrent => "view:current",
            Self::BooksAccounts => "books:accounts",
            Self::BooksCategories => "books:categories",
            Self::BooksPeriods => "books:periods",
            Self::BooksJournals => "books:journals",
            Self::BooksReference => "books:reference",
            Self::BooksReports => "books:reports",
            Self::BooksReconciliations => "books:reconciliations",
            Self::BooksProposals => "books:proposals",
            Self::BooksRules => "books:rules",
            Self::AttachmentFiles => "attachment:files",
            Self::AttachmentSnapshots => "attachment:snapshots",
            Self::MemoryPreferences => "memory:preferences",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "view:current" => Some(Self::ViewCurrent),
            "books:accounts" => Some(Self::BooksAccounts),
            "books:categories" => Some(Self::BooksCategories),
            "books:periods" => Some(Self::BooksPeriods),
            "books:journals" => Some(Self::BooksJournals),
            "books:reference" => Some(Self::BooksReference),
            "books:reports" => Some(Self::BooksReports),
            "books:reconciliations" => Some(Self::BooksReconciliations),
            "books:proposals" => Some(Self::BooksProposals),
            "books:rules" => Some(Self::BooksRules),
            "attachment:files" => Some(Self::AttachmentFiles),
            "attachment:snapshots" => Some(Self::AttachmentSnapshots),
            "memory:preferences" => Some(Self::MemoryPreferences),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub description: String,
    pub kind: TokenKind,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolver: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_days: Option<u32>,
    pub max_refs: u32,
    pub max_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputPolicyConfig {
    pub mode: OutputMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<OutputMode>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    pub label: String,
    pub slash: String,
    pub description: String,
    pub surface: Surface,
    pub intent: Vec<String>,
    pub parameters: Vec<Parameter>,
    pub policy: OperationPolicy,
    pub effect: Effect,
    pub risk: Risk,
    pub approval: Approval,
    pub limits: Limits,
    pub output_policy: OutputPolicyConfig,
    pub metric_version: u32,
    pub preview_only: bool,
    pub verified: bool,
    pub enabled: bool,
    pub evidence: Vec<EvidenceKind>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InvocationGate {
    Denied,
    ApprovalRequired,
    Allowed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryError {
    NotMapped(String),
    UnverifiedDraft(String),
    Disabled(String),
    UnknownResolver(String),
    Validation(String),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotMapped(id) => write!(f, "operation not mapped: {id}"),
            Self::UnverifiedDraft(id) => write!(f, "draft operation cannot be invoked: {id}"),
            Self::Disabled(id) => write!(f, "operation is disabled: {id}"),
            Self::UnknownResolver(name) => write!(f, "unknown resolver: {name}"),
            Self::Validation(msg) => write!(f, "invalid TMP registry: {msg}"),
        }
    }
}

impl std::error::Error for RegistryError {}

pub fn needs_approval(op: &Operation) -> bool {
    op.approval == Approval::Required || op.effect != Effect::ReadOnly || op.risk == Risk::High
}

pub fn check_invocation_gate(op: &Operation, role: WorkspaceRole) -> InvocationGate {
    if op.surface == Surface::Ui
        || op.preview_only
        || !op.verified
        || !op.enabled
        || op.evidence.is_empty()
        || !op.policy.allows(role)
        || op.effect != Effect::ReadOnly
    {
        InvocationGate::Denied
    } else if needs_approval(op) {
        InvocationGate::ApprovalRequired
    } else {
        InvocationGate::Allowed
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registry {
    operations: Vec<Operation>,
}

impl Registry {
    pub fn new(operations: Vec<Operation>) -> Result<Self, RegistryError> {
        let mut seen_ids = HashSet::new();
        let mut seen_slashes = HashSet::new();

        for op in &operations {
            validate_operation(op)?;
            if !seen_ids.insert(op.id.as_str()) {
                return Err(RegistryError::Validation(format!("duplicate operation id '{}'", op.id)));
            }
            if !seen_slashes.insert(op.slash.as_str()) {
                return Err(RegistryError::Validation(format!(
                    "duplicate slash command '{}'",
                    op.slash
                )));
            }
        }

        Ok(Self { operations })
    }

    pub fn all(&self) -> &[Operation] {
        &self.operations
    }

    pub fn get(&self, id: &str) -> Option<&Operation> {
        self.operations.iter().find(|op| op.id == id)
    }

    pub fn invokable(&self, id: &str) -> Result<&Operation, RegistryError> {
        let op = self.get(id).ok_or_else(|| RegistryError::NotMapped(id.to_string()))?;
        if op.effect != Effect::ReadOnly {
            return Err(RegistryError::Disabled(op.id.clone()));
        }
        if !op.verified {
            return Err(RegistryError::UnverifiedDraft(op.id.clone()));
        }
        if !op.enabled {
            return Err(RegistryError::Disabled(op.id.clone()));
        }
        Ok(op)
    }

    pub fn permitted_for_role(&self, role: WorkspaceRole) -> Vec<&Operation> {
        self.operations
            .iter()
            .filter(|op| op.verified && op.enabled && op.policy.allows(role))
            .collect()
    }

    pub fn previews_for_role(&self, role: WorkspaceRole) -> impl Iterator<Item = &Operation> {
        self.operations
            .iter()
            .filter(move |op| op.preview_only && op.policy.allows(role))
    }
}

fn is_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase() && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn is_operation_id(value: &str) -> bool {
    let Some((namespace, name)) = value.split_once('.') else {
        return false;
    };
    !name.contains('.') && is_identifier(namespace) && is_identifier(name)
}

fn is_slash_command(value: &str) -> bool {
    value.strip_prefix('/').is_some_and(is_identifier)
}

fn validate_operation(op: &Operation) -> Result<(), RegistryError> {
    if !is_operation_id(&op.id) {
        return Err(RegistryError::Validation(format!("invalid operation id '{}'", op.id)));
    }
    if op.label.trim().is_empty() || op.description.trim().is_empty() {
        return Err(RegistryError::Validation(format!(
            "operation '{}' requires a label and description",
            op.id
        )));
    }
    if !is_slash_command(&op.slash) {
        return Err(RegistryError::Validation(format!(
            "operation '{}' has invalid slash command '{}'",
            op.id, op.slash
        )));
    }
    if op.intent.is_empty() || op.intent.iter().any(|phrase| phrase.trim().is_empty()) {
        return Err(RegistryError::Validation(format!(
            "operation '{}' must declare at least one non-empty intent phrase",
            op.id
        )));
    }
    // Unsaved editor changes are client-only; P6 write authorization is separate from consent.
    if op.surface == Surface::Ui {
        return Err(RegistryError::Validation(
            "UI actions belong to the local editor".into(),
        ));
    }
    if op.effect != Effect::ReadOnly
        && (op.enabled
            || op.preview_only
            || op.verified
            || !op.evidence.is_empty()
            || op.risk != Risk::High
            || op.approval != Approval::Required)
    {
        return Err(RegistryError::Validation(format!(
            "write '{}' must remain disabled, unpublished and approval-required until P6",
            op.id
        )));
    }
    if op.preview_only && (op.enabled || op.verified || !op.evidence.is_empty()) {
        return Err(RegistryError::Validation(format!(
            "preview '{}' cannot be enabled or claim verification evidence",
            op.id
        )));
    }
    if op.verified && op.evidence.is_empty() {
        return Err(RegistryError::Validation(format!(
            "verified operation '{}' must record evidence",
            op.id
        )));
    }
    if op.risk == Risk::High && op.approval == Approval::NotRequired {
        return Err(RegistryError::Validation(format!(
            "operation '{}' with effect {:?} and risk {:?} must require approval",
            op.id, op.effect, op.risk
        )));
    }
    if op.limits.max_bytes == 0 || op.metric_version == 0 {
        return Err(RegistryError::Validation(format!(
            "operation '{}' must set positive max_bytes and metric_version",
            op.id
        )));
    }

    let mut seen_params = HashSet::new();
    for param in &op.parameters {
        if !is_identifier(&param.name) {
            return Err(RegistryError::Validation(format!(
                "operation '{}' has invalid parameter name '{}'",
                op.id, param.name
            )));
        }
        if !seen_params.insert(param.name.as_str()) {
            return Err(RegistryError::Validation(format!(
                "operation '{}' has duplicate parameter '{}'",
                op.id, param.name
            )));
        }
        if let Some(ref resolver) = param.resolver
            && KnownResolver::parse(resolver).is_none()
        {
            return Err(RegistryError::UnknownResolver(resolver.clone()));
        }
        if param.kind == TokenKind::Enum && param.values.is_empty() {
            return Err(RegistryError::Validation(format!(
                "enum parameter '{}.{}' must declare allowed values",
                op.id, param.name
            )));
        }
    }

    Ok(())
}

const PILOT_LIMITS: Limits = Limits {
    max_days: Some(366),
    max_refs: 10,
    max_bytes: 32_768,
};

fn param(
    name: &str,
    description: &str,
    kind: TokenKind,
    required: bool,
    resolver: Option<KnownResolver>,
    default: Option<&str>,
) -> Parameter {
    Parameter {
        name: name.to_string(),
        description: description.to_string(),
        kind,
        required,
        resolver: resolver.map(|r| r.as_str().to_string()),
        default: default.map(str::to_string),
        values: Vec::new(),
    }
}

fn enum_param(name: &str, description: &str, values: &[&str], default: &str) -> Parameter {
    Parameter {
        name: name.to_string(),
        description: description.to_string(),
        kind: TokenKind::Enum,
        required: false,
        resolver: None,
        default: Some(default.to_string()),
        values: values.iter().map(|v| (*v).to_string()).collect(),
    }
}

fn disabled_write(
    id: &str,
    slash: &str,
    label: &str,
    intent: &str,
    target: Parameter,
    policy: OperationPolicy,
    effect: Effect,
) -> Operation {
    Operation {
        id: id.into(),
        label: label.into(),
        slash: slash.into(),
        description: format!("{label} in the human review workflow. Unavailable to the assistant."),
        surface: Surface::Service,
        intent: vec![intent.into()],
        parameters: vec![target],
        policy,
        effect,
        risk: Risk::High,
        approval: Approval::Required,
        limits: Limits {
            max_days: None,
            max_refs: 1,
            max_bytes: 4096,
        },
        output_policy: OutputPolicyConfig {
            mode: OutputMode::JsonProjection,
            evidence: None,
        },
        metric_version: 1,
        preview_only: false,
        verified: false,
        enabled: false,
        evidence: vec![],
    }
}

fn build_books_registry() -> Registry {
    let journal = param(
        "journal",
        "Saved draft journal",
        TokenKind::Journal,
        true,
        Some(KnownResolver::BooksJournals),
        None,
    );
    let proposal = param(
        "proposal",
        "Staged proposal",
        TokenKind::Proposal,
        true,
        Some(KnownResolver::BooksProposals),
        None,
    );
    let operations = vec![
        Operation {
            id: "ledger.account_activity".to_string(),
            label: "Account activity".to_string(),
            slash: "/activity".to_string(),
            description: "Total inflows, outflows, net change and balances for an account in a period.".to_string(),
            surface: Surface::Service,
            intent: vec![
                "total transactions".to_string(),
                "account activity".to_string(),
                "how much in".to_string(),
                "cash in bank".to_string(),
            ],
            parameters: vec![
                param(
                    "account",
                    "Workspace account to summarize",
                    TokenKind::Account,
                    true,
                    Some(KnownResolver::BooksAccounts),
                    Some("@view"),
                ),
                param(
                    "period",
                    "Inclusive date range",
                    TokenKind::Period,
                    true,
                    Some(KnownResolver::BooksPeriods),
                    Some("@view"),
                ),
                enum_param("status", "Journal status filter", &["posted", "draft"], "posted"),
            ],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::MetricCard,
                evidence: Some(OutputMode::JournalList),
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "accounts.category_activity".to_string(),
            label: "Category activity".to_string(),
            slash: "/category".to_string(),
            description: "Signed summary and distinct journal count for a category and its children.".to_string(),
            surface: Surface::Service,
            intent: vec![
                "category total".to_string(),
                "category activity".to_string(),
                "what drove this category".to_string(),
            ],
            parameters: vec![
                param(
                    "category",
                    "Account category to summarize",
                    TokenKind::Category,
                    true,
                    Some(KnownResolver::BooksCategories),
                    Some("@view"),
                ),
                param(
                    "period",
                    "Inclusive date range",
                    TokenKind::Period,
                    true,
                    Some(KnownResolver::BooksPeriods),
                    Some("@view"),
                ),
                param(
                    "include_children",
                    "Include descendant categories",
                    TokenKind::Boolean,
                    false,
                    None,
                    Some("true"),
                ),
            ],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::MetricCard,
                evidence: Some(OutputMode::JournalList),
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "reports.profit_and_loss".to_string(),
            label: "Profit & Loss".to_string(),
            slash: "/earnings".to_string(),
            description: "Posted revenue, expenses and net income for a period.".to_string(),
            surface: Surface::Service,
            intent: vec![
                "total earnings".to_string(),
                "net income".to_string(),
                "profit and loss".to_string(),
            ],
            parameters: vec![param(
                "period",
                "Inclusive date range",
                TokenKind::Period,
                true,
                Some(KnownResolver::BooksPeriods),
                Some("@view"),
            )],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::MetricCard,
                evidence: Some(OutputMode::JournalList),
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "ledger.largest_expense".to_string(),
            label: "Largest expense".to_string(),
            slash: "/largest".to_string(),
            description: "Highest posted expense transactions in a period, preserving ties.".to_string(),
            surface: Surface::Service,
            intent: vec![
                "largest expense".to_string(),
                "most expensive transaction".to_string(),
                "biggest spend".to_string(),
            ],
            parameters: vec![param(
                "period",
                "Inclusive date range",
                TokenKind::Period,
                true,
                Some(KnownResolver::BooksPeriods),
                Some("@view"),
            )],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::RankingCard,
                evidence: Some(OutputMode::JournalList),
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "ledger.largest_journal".to_string(),
            label: "Largest journal".to_string(),
            slash: "/topjournal".to_string(),
            description: "Highest posted journal entries in a period, preserving ties.".to_string(),
            surface: Surface::Service,
            intent: vec![
                "largest journal".to_string(),
                "largest transaction".to_string(),
                "biggest journal".to_string(),
                "biggest entry".to_string(),
            ],
            parameters: vec![param(
                "period",
                "Inclusive date range",
                TokenKind::Period,
                true,
                Some(KnownResolver::BooksPeriods),
                Some("@view"),
            )],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::RankingCard,
                evidence: Some(OutputMode::JournalList),
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "exceptions.statement_lines".to_string(),
            label: "Unmatched statement lines".to_string(),
            slash: "/unmatched".to_string(),
            description: "List unmatched statement lines on open reconciliations grouped by reconciliation with full server counts.".to_string(),
            surface: Surface::Sql,
            intent: vec![
                "unmatched statement lines".to_string(),
                "statement exceptions".to_string(),
                "open reconciliation lines".to_string(),
            ],
            parameters: vec![],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::ExceptionsCard,
                evidence: None,
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "exceptions.duplicates".to_string(),
            label: "Duplicate staged items".to_string(),
            slash: "/duplicates".to_string(),
            description: "List active staged ingestion rows with duplicate hashes or metadata grouped by envelope with full server counts.".to_string(),
            surface: Surface::Sql,
            intent: vec![
                "duplicate staged items".to_string(),
                "duplicate ingestion rows".to_string(),
                "potential duplicates".to_string(),
            ],
            parameters: vec![],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::ExceptionsCard,
                evidence: None,
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "exceptions.staged_missing".to_string(),
            label: "Staged items missing details".to_string(),
            slash: "/staged".to_string(),
            description: "List active staged ingestion rows missing account assignments or review grouped by envelope with full server counts.".to_string(),
            surface: Surface::Sql,
            intent: vec![
                "staged items missing".to_string(),
                "unassigned staged items".to_string(),
                "needs review staged".to_string(),
            ],
            parameters: vec![],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::ExceptionsCard,
                evidence: None,
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "exceptions.stale_proposals".to_string(),
            label: "Stale or expired proposals".to_string(),
            slash: "/proposals".to_string(),
            description: "List stale, expired, failed, or overdue pending-review proposals with full server counts.".to_string(),
            surface: Surface::Sql,
            intent: vec![
                "stale proposals".to_string(),
                "expired proposals".to_string(),
                "failed proposals".to_string(),
            ],
            parameters: vec![],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::ExceptionsCard,
                evidence: None,
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "analysis.compare".to_string(),
            label: "Compare periods".to_string(),
            slash: "/compare".to_string(),
            description: "Compare the active or last verified scope against the equal prior period.".to_string(),
            surface: Surface::Workflow,
            intent: vec![
                "compare periods".to_string(),
                "why is that lower".to_string(),
                "why lower".to_string(),
                "why did that change".to_string(),
            ],
            parameters: vec![param(
                "scope",
                "Active view or prior verified scope",
                TokenKind::View,
                true,
                Some(KnownResolver::ViewCurrent),
                Some("@view"),
            )],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::ComparisonCard,
                evidence: Some(OutputMode::JournalList),
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "analysis.breakdown".to_string(),
            label: "Break down scope".to_string(),
            slash: "/breakdown".to_string(),
            description: "Show the largest verified contributors and remainder for the current scope.".to_string(),
            surface: Surface::Workflow,
            intent: vec![
                "break down".to_string(),
                "top contributors".to_string(),
                "show breakdown".to_string(),
            ],
            parameters: vec![param(
                "scope",
                "Active view or prior verified scope",
                TokenKind::View,
                true,
                Some(KnownResolver::ViewCurrent),
                Some("@view"),
            )],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::BreakdownCard,
                evidence: Some(OutputMode::JournalList),
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "exceptions.summary".to_string(),
            label: "Review exceptions".to_string(),
            slash: "/exceptions".to_string(),
            description: "Summarize unresolved statement lines, duplicates, missing inputs and stale proposals."
                .to_string(),
            surface: Surface::Service,
            intent: vec![
                "what needs review".to_string(),
                "exceptions".to_string(),
                "reconciliation gaps".to_string(),
            ],
            parameters: vec![param(
                "period",
                "Optional period focus",
                TokenKind::Period,
                false,
                Some(KnownResolver::BooksPeriods),
                Some("@view"),
            )],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::ExceptionsCard,
                evidence: None,
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "migration.blockers".to_string(),
            label: "Migration blockers".to_string(),
            slash: "/migration".to_string(),
            description: "Inspect authorized migration batch counts, evidence freshness and missing mappings."
                .to_string(),
            surface: Surface::Service,
            intent: vec!["what blocks migration".to_string(), "migration readiness".to_string()],
            parameters: vec![],
            policy: OperationPolicy::ManageMigration,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::ExceptionsCard,
                evidence: None,
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        Operation {
            id: "codemode.query".to_string(),
            label: "Exploratory ledger query".to_string(),
            slash: "/query".to_string(),
            description: "Run a bounded, read-only typed query plan over posted ledger lines grouped by account, type, dimension, location, month, transaction type, or currency."
                .to_string(),
            surface: Surface::Sql,
            intent: vec![
                "group posted expenses by department and month".to_string(),
                "exploratory ledger query".to_string(),
            ],
            parameters: vec![
                param(
                    "period",
                    "Date range (max 366 days)",
                    TokenKind::Period,
                    true,
                    Some(KnownResolver::BooksPeriods),
                    Some("@view"),
                ),
                param("plan", "Typed JSON query plan", TokenKind::String, true, None, None),
            ],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::JsonProjection,
                evidence: None,
            },
            metric_version: 1,
            preview_only: true,
            verified: false,
            enabled: false,
            evidence: vec![],
        },
        disabled_write(
            "journals.create_draft",
            "/create_draft",
            "Create draft journal",
            "create draft journal",
            journal.clone(),
            OperationPolicy::DraftJournals,
            Effect::DraftWrite,
        ),
        disabled_write(
            "journals.update_draft",
            "/update_draft",
            "Update draft journal",
            "edit draft journal",
            journal.clone(),
            OperationPolicy::DraftJournals,
            Effect::DraftWrite,
        ),
        disabled_write(
            "journals.delete_draft",
            "/delete_draft",
            "Delete draft journal",
            "delete journal draft",
            journal,
            OperationPolicy::DraftJournals,
            Effect::Destructive,
        ),
        disabled_write(
            "proposals.approve",
            "/approve_proposal",
            "Approve proposal",
            "approve this proposal",
            proposal.clone(),
            OperationPolicy::PostJournals,
            Effect::StagedWrite,
        ),
        disabled_write(
            "proposals.reject",
            "/reject_proposal",
            "Reject proposal",
            "reject this proposal",
            proposal,
            OperationPolicy::PostJournals,
            Effect::StagedWrite,
        ),
    ];

    Registry::new(operations).expect("static Books TMP registry must satisfy all invariants")
}

pub fn books_registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(build_books_registry)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_op() -> Operation {
        Operation {
            id: "ledger.sample".to_string(),
            label: "Sample".to_string(),
            slash: "/sample".to_string(),
            description: "Sample read operation.".to_string(),
            surface: Surface::Service,
            intent: vec!["sample".to_string()],
            parameters: vec![param(
                "account",
                "Account",
                TokenKind::Account,
                true,
                Some(KnownResolver::BooksAccounts),
                None,
            )],
            policy: OperationPolicy::DraftJournals,
            effect: Effect::ReadOnly,
            risk: Risk::Low,
            approval: Approval::NotRequired,
            limits: PILOT_LIMITS,
            output_policy: OutputPolicyConfig {
                mode: OutputMode::MetricCard,
                evidence: None,
            },
            metric_version: 1,
            preview_only: false,
            verified: true,
            enabled: true,
            evidence: vec![EvidenceKind::InvariantTest],
        }
    }

    #[test]
    fn static_previews_are_never_invokable_even_with_approval() {
        let registry = books_registry();
        assert_eq!(registry.previews_for_role(WorkspaceRole::Owner).count(), 14);
        assert!(registry.permitted_for_role(WorkspaceRole::Owner).is_empty());
        for op in registry.previews_for_role(WorkspaceRole::Owner) {
            assert!(op.preview_only && !op.verified && !op.enabled && op.evidence.is_empty());
            assert_eq!(op.effect, Effect::ReadOnly);
            assert!(registry.invokable(&op.id).is_err());
            assert_eq!(check_invocation_gate(op, WorkspaceRole::Owner), InvocationGate::Denied);
        }
    }

    #[test]
    fn writes_are_reserved_not_previewable_or_promotable_by_metadata() {
        let registry = books_registry();
        for (id, effect, policy) in [
            (
                "journals.create_draft",
                Effect::DraftWrite,
                OperationPolicy::DraftJournals,
            ),
            (
                "journals.update_draft",
                Effect::DraftWrite,
                OperationPolicy::DraftJournals,
            ),
            (
                "journals.delete_draft",
                Effect::Destructive,
                OperationPolicy::DraftJournals,
            ),
            ("proposals.approve", Effect::StagedWrite, OperationPolicy::PostJournals),
            ("proposals.reject", Effect::StagedWrite, OperationPolicy::PostJournals),
        ] {
            let op = registry.get(id).unwrap();
            assert_eq!((op.effect, op.policy), (effect, policy));
            assert_eq!((op.risk, op.approval), (Risk::High, Approval::Required));
            assert!(!op.enabled && !op.preview_only && !op.verified && op.evidence.is_empty());
            assert_eq!(registry.invokable(id), Err(RegistryError::Disabled(id.into())));
            for altered in [
                Operation {
                    preview_only: true,
                    ..op.clone()
                },
                Operation {
                    enabled: true,
                    ..op.clone()
                },
                Operation {
                    approval: Approval::Recommended,
                    ..op.clone()
                },
                Operation {
                    enabled: true,
                    verified: true,
                    evidence: vec![EvidenceKind::HumanReview],
                    ..op.clone()
                },
            ] {
                assert_eq!(
                    check_invocation_gate(&altered, WorkspaceRole::Owner),
                    InvocationGate::Denied
                );
                assert!(matches!(
                    Registry::new(vec![altered]),
                    Err(RegistryError::Validation(_))
                ));
            }
        }
    }

    #[test]
    fn local_editor_actions_cannot_become_server_operations() {
        let editor = Operation {
            surface: Surface::Ui,
            ..sample_op()
        };
        assert_eq!(
            check_invocation_gate(&editor, WorkspaceRole::Owner),
            InvocationGate::Denied
        );
        assert!(matches!(Registry::new(vec![editor]), Err(RegistryError::Validation(_))));
        assert!(books_registry().all().iter().all(|op| op.surface != Surface::Ui));
    }

    #[test]
    fn previews_cannot_claim_readiness_or_evidence() {
        let mut preview = books_registry().all()[0].clone();
        preview.enabled = true;
        assert!(Registry::new(vec![preview.clone()]).is_err());
        preview.enabled = false;
        preview.evidence.push(EvidenceKind::ParityTest);
        assert!(Registry::new(vec![preview]).is_err());
    }

    #[test]
    fn invariant_unknown_operation_fails_closed() {
        let registry = books_registry();
        assert_eq!(
            registry.invokable("sql.drop_everything"),
            Err(RegistryError::NotMapped("sql.drop_everything".to_string()))
        );
    }

    #[test]
    fn invariant_draft_operation_is_never_invokable() {
        let mut draft = sample_op();
        draft.verified = false;
        draft.evidence.clear();

        let registry = Registry::new(vec![draft.clone()]).expect("drafts can be stored");
        assert!(registry.previews_for_role(WorkspaceRole::Owner).next().is_none());
        assert_eq!(
            registry.invokable(&draft.id),
            Err(RegistryError::UnverifiedDraft(draft.id.clone()))
        );
        assert_eq!(
            check_invocation_gate(&draft, WorkspaceRole::Owner),
            InvocationGate::Denied
        );
        assert!(registry.permitted_for_role(WorkspaceRole::Owner).is_empty());
    }

    #[test]
    fn invariant_disabled_operation_is_never_invokable() {
        let mut disabled = sample_op();
        disabled.enabled = false;

        let registry = Registry::new(vec![disabled.clone()]).expect("disabled ops can be stored");
        assert!(registry.previews_for_role(WorkspaceRole::Owner).next().is_none());
        assert_eq!(
            registry.invokable(&disabled.id),
            Err(RegistryError::Disabled(disabled.id.clone()))
        );
        assert_eq!(
            check_invocation_gate(&disabled, WorkspaceRole::Owner),
            InvocationGate::Denied
        );
        assert!(registry.permitted_for_role(WorkspaceRole::Owner).is_empty());
    }

    #[test]
    fn invariant_unknown_resolver_fails_closed() {
        let mut bad = sample_op();
        bad.parameters[0].resolver = Some("shell:exec".to_string());
        assert_eq!(
            Registry::new(vec![bad]),
            Err(RegistryError::UnknownResolver("shell:exec".to_string()))
        );
    }

    #[test]
    fn invariant_high_risk_and_write_operations_require_approval() {
        let mut high_risk = sample_op();
        high_risk.risk = Risk::High;
        high_risk.approval = Approval::Required;
        assert!(needs_approval(&high_risk));
        assert_eq!(
            check_invocation_gate(&high_risk, WorkspaceRole::Owner),
            InvocationGate::ApprovalRequired
        );
        assert_eq!(
            check_invocation_gate(&high_risk, WorkspaceRole::Viewer),
            InvocationGate::Denied
        );

        let mut recommended_high = sample_op();
        recommended_high.risk = Risk::High;
        recommended_high.approval = Approval::Recommended;
        assert!(needs_approval(&recommended_high));
        assert_eq!(
            check_invocation_gate(&recommended_high, WorkspaceRole::Owner),
            InvocationGate::ApprovalRequired
        );

        let mut unguarded_write = sample_op();
        unguarded_write.effect = Effect::StagedWrite;
        unguarded_write.approval = Approval::NotRequired;
        assert!(needs_approval(&unguarded_write));
        assert_eq!(
            check_invocation_gate(&unguarded_write, WorkspaceRole::Owner),
            InvocationGate::Denied
        );
        assert!(matches!(
            Registry::new(vec![unguarded_write]),
            Err(RegistryError::Validation(_))
        ));
    }

    #[test]
    fn invariant_duplicate_ids_and_slashes_are_rejected() {
        let a = sample_op();
        let mut b = sample_op();
        b.slash = "/other".to_string();
        assert!(matches!(
            Registry::new(vec![a.clone(), b]),
            Err(RegistryError::Validation(_))
        ));

        let mut c = sample_op();
        c.id = "ledger.other".to_string();
        assert!(matches!(Registry::new(vec![a, c]), Err(RegistryError::Validation(_))));
    }

    #[test]
    fn invariant_verified_flag_roundtrips_through_json_without_elevation() {
        let mut draft = sample_op();
        draft.verified = false;
        draft.evidence.clear();

        let json = serde_json::to_string(&draft).expect("serialize");
        let parsed: Operation = serde_json::from_str(&json).expect("deserialize");
        assert!(!parsed.verified);
    }

    #[test]
    fn invariant_role_filtering_is_deterministic_and_excludes_viewer() {
        let registry = books_registry();
        assert!(registry.previews_for_role(WorkspaceRole::Viewer).next().is_none());

        let bookkeeper_ops: Vec<&str> = registry
            .previews_for_role(WorkspaceRole::Bookkeeper)
            .map(|op| op.id.as_str())
            .collect();
        let accountant_ops: Vec<&str> = registry
            .previews_for_role(WorkspaceRole::Accountant)
            .map(|op| op.id.as_str())
            .collect();

        assert!(bookkeeper_ops.contains(&"ledger.account_activity"));
        assert!(!bookkeeper_ops.contains(&"migration.blockers"));
        assert!(accountant_ops.contains(&"migration.blockers"));
        assert_eq!(
            accountant_ops,
            registry
                .previews_for_role(WorkspaceRole::Accountant)
                .map(|op| op.id.as_str())
                .collect::<Vec<_>>()
        );
    }
}
