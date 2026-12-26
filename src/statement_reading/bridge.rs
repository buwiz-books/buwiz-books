use std::collections::{BTreeMap, HashMap, HashSet};

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use unicode_normalization::UnicodeNormalization;

use crate::accounting::money::normalize_currency;
use crate::ingestion::{
    ArtifactKind, EnvelopeIngestionState, IngestionActor, IngestionService, IngestionTargetKind, NewArtifact,
    NewEnvelope, NewItem, RetentionState, ReviewState, SourceChannel, StorageBackend, lock_items_in_canonical_order,
};
use crate::proposals::lock_assignment_advisory_in_canonical_order;
use crate::statement_reading::extraction::{
    ExtractionSource, ExtractionStatus, Severity, StatementExtraction, money_digits, parse_money, valid_bbox,
};

pub const EXTRACTION_BRIDGE_VERSION: &str = "statement-extraction-bridge.v1";
pub const SEMANTIC_INPUT_MODE: &str = "rendered_png";
pub const EXTRACTION_TEXT_NORMALIZER_VERSION: &str = "books.extraction-text-normalizer.v1";
const MAX_EVIDENCE_JSON_BYTES: usize = 1024 * 1024;
const MAX_LINE_PROVENANCE: usize = 500;
const MAX_TEXT_CHARS: usize = 1024;
const EXTRACTION_EVIDENCE_SCHEMA_VERSION: &str = "books.ingestion.extraction_evidence.v3";
const LINE_IDENTITY_ALGORITHM: &str = "books.ingestion.extraction-line-sha256-chain.v2";
const LINE_IDENTITY_DOMAIN: &[u8] = b"books.ingestion.extraction_line_identity.v3|";
const IMPORTED_READ_REASON: &str = "Another read of this file is already imported into a reconciliation";
const LINE_CHAIN_DOMAIN: &[u8] = b"books.ingestion.extraction_line_chain.v3|";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeDisposition {
    Bridged,
    AlreadyBridged,
    Quarantined,
    NotApplicable,
}

#[derive(Debug, Clone, Copy)]
pub struct BridgeOutcome {
    pub disposition: BridgeDisposition,
    pub envelope_id: Option<Uuid>,
}

#[derive(db::FromRow)]
struct ExtractionBridgeRow {
    status: String,
    page_count: i32,
    filename: String,
    content_type: String,
    file_sha256: String,
    file_data: Option<Vec<u8>>,
    source: String,
    model: Option<String>,
    prompt_version: Option<String>,
    result: Option<db::Json<Value>>,
}

#[derive(db::FromRow)]
struct ExtractionPageBridgeRow {
    page_index: i32,
    png: Option<Vec<u8>>,
    width: i32,
    height: i32,
    status: String,
    result: Option<db::Json<Value>>,
    model: Option<String>,
}

#[derive(db::FromRow)]
struct ExistingEnvelopeRow {
    id: Uuid,
    source_channel: String,
    target_kind: String,
    source_key: String,
    ingestion_idempotency_key: String,
    payload_sha256: String,
    normalized_payload_sha256: Option<String>,
    semantic_input_mode: Option<String>,
    prompt_version: Option<String>,
}

struct LinePlan {
    item: NewItem,
    review_reasons: Vec<String>,
}

struct ExtractionEvidenceContext<'a> {
    extraction_row_model: Option<&'a str>,
    extraction_row_source: &'a str,
    extraction_row_prompt_version: Option<&'a str>,
    semantic_input_mode: Option<&'a str>,
    result_sha256: String,
    line_identity_chain_sha256: Option<String>,
}

pub struct StatementExtractionBridge;

impl StatementExtractionBridge {
    /// Must run inside the tenant transaction. The statement extraction row lock serializes
    /// concurrent bridge attempts, so a replay observes the first exactly-once envelope.
    pub async fn bridge(workspace_id: Uuid, extraction_id: Uuid) -> laravel::Result<BridgeOutcome> {
        let extraction_id_for_lock = extraction_id;
        db::query!(
            "SELECT id FROM statement_extractions
             WHERE workspace_id = {workspace_id} AND id = {extraction_id_for_lock}
             FOR UPDATE"
        )
        .statement()
        .await?;

        let extraction: Option<ExtractionBridgeRow> = db::query!(
            "SELECT status, page_count, filename, content_type, file_sha256, file_data, source, model, prompt_version, result
             FROM statement_extractions
             WHERE workspace_id = {workspace_id} AND id = {extraction_id}"
        )
        .select_one_as()
        .await?;
        let Some(extraction) = extraction else {
            return Err(laravel::Error::msg("statement extraction not found"));
        };
        if extraction.status != ExtractionStatus::Completed.as_str() {
            return Ok(BridgeOutcome {
                disposition: BridgeDisposition::NotApplicable,
                envelope_id: None,
            });
        }
        let result_json = extraction
            .result
            .clone()
            .map(|db::Json(result)| result)
            .unwrap_or(Value::Null);
        let parsed_result = serde_json::from_value::<StatementExtraction>(result_json.clone());
        let content_type = extraction.content_type.to_ascii_lowercase();
        let source_channel = match content_type.as_str() {
            "application/pdf" => Some(SourceChannel::PdfStatement),
            "image/png" | "image/jpeg" => Some(SourceChannel::ImageStatement),
            _ => None,
        };
        let source_key = extraction_source_key(extraction_id);
        let idempotency_key = extraction_idempotency_key(extraction_id);
        let payload_sha256 = extraction.file_sha256.clone();
        lock_reads_of_file(workspace_id, &payload_sha256).await?;

        let pages: Vec<ExtractionPageBridgeRow> = db::query!(
            "SELECT page_index, png, width, height, status, result, model
             FROM statement_extraction_pages
             WHERE workspace_id = {workspace_id} AND extraction_id = {extraction_id}
             ORDER BY page_index ASC"
        )
        .select_as()
        .await?;
        // A statement that was removed before it was staged has lost its pages, or has them again without their reading.
        let was_removed = if pages.is_empty() {
            extraction.file_data.is_none()
        } else {
            pages
                .iter()
                .all(|page| page.status == "completed" && page.result.is_none())
        };
        if was_removed {
            return Ok(BridgeOutcome {
                disposition: BridgeDisposition::NotApplicable,
                envelope_id: None,
            });
        }

        let normalized_payload_sha256 = match &parsed_result {
            Ok(result) => {
                normalized_payload_hash(result, &extraction.file_sha256, extraction.prompt_version.as_deref())
            }
            Err(_) => malformed_normalized_payload_hash(
                &result_json,
                &extraction.file_sha256,
                extraction.prompt_version.as_deref(),
            ),
        };

        let semantic_input_mode = match &parsed_result {
            Ok(result) if extraction.source == "vision" && result.source == ExtractionSource::Vision => {
                Some(SEMANTIC_INPUT_MODE)
            }
            _ => None,
        };

        let row_prompt_version = extraction
            .prompt_version
            .as_deref()
            .filter(|version| !version.trim().is_empty());
        let prompt_version = match (&parsed_result, row_prompt_version) {
            (Ok(result), Some(row_version)) => {
                let result_version = result.prompt_version.as_str();
                (!result_version.trim().is_empty() && result_version == row_version).then_some(row_version)
            }
            _ => None,
        };

        let existing: Option<ExistingEnvelopeRow> = db::query!(
            "SELECT id, source_channel, target_kind, source_key, ingestion_idempotency_key,
                    payload_sha256, normalized_payload_sha256, semantic_input_mode, prompt_version
             FROM ingestion_envelopes
             WHERE workspace_id = {workspace_id} AND source_extraction_id = {extraction_id}"
        )
        .select_one_as()
        .await?;
        if let Some(existing) = existing {
            let coherent = Some(existing.source_channel.as_str()) == source_channel.map(SourceChannel::as_str)
                && existing.target_kind == IngestionTargetKind::ReconciliationStatementCandidate.as_str()
                && existing.source_key == source_key
                && existing.ingestion_idempotency_key == idempotency_key
                && existing.payload_sha256 == payload_sha256
                && existing.normalized_payload_sha256.as_deref() == Some(normalized_payload_sha256.as_str())
                && existing.semantic_input_mode.as_deref() == semantic_input_mode
                && existing.prompt_version.as_deref() == prompt_version;
            if !coherent {
                return Err(laravel::Error::msg(format!(
                    "bridge_identity_conflict for extraction {extraction_id}"
                )));
            }
            return Ok(BridgeOutcome {
                disposition: BridgeDisposition::AlreadyBridged,
                envelope_id: Some(existing.id),
            });
        }

        let result = match parsed_result {
            Ok(result) => result,
            Err(error) => {
                let Some(source_channel) = source_channel else {
                    return Err(laravel::Error::msg(format!(
                        "unsupported_statement_content_type:{content_type}"
                    )));
                };
                return quarantine_malformed_extraction(MalformedExtractionInput {
                    workspace_id,
                    extraction_id,
                    extraction: &extraction,
                    result_json: &result_json,
                    pages: &pages,
                    normalized_payload_sha256,
                    source_channel,
                    parse_error: &error,
                })
                .await;
            }
        };

        let mut hard_errors = Vec::new();
        if result.status != ExtractionStatus::Completed {
            hard_errors.push(format!(
                "extraction_result_status_inconsistency:row=completed:result={}",
                result.status.as_str()
            ));
        }
        if extraction.source != "vision" {
            hard_errors.push(format!("unsupported_extraction_source:row={}", extraction.source));
        }
        if result.source != ExtractionSource::Vision {
            hard_errors.push(format!(
                "unsupported_extraction_source:result={}",
                result.source.as_str()
            ));
        }
        let result_prompt_version = Some(result.prompt_version.as_str()).filter(|version| !version.trim().is_empty());
        if row_prompt_version.is_none() {
            hard_errors.push("missing_extraction_row_prompt_provenance".to_string());
        }
        if result_prompt_version.is_none() {
            hard_errors.push("missing_result_prompt_provenance".to_string());
        }
        if let (Some(row), Some(result)) = (row_prompt_version, result_prompt_version)
            && row != result
        {
            hard_errors.push(format!("prompt_provenance_mismatch:row={row}:result={result}"));
        }
        if source_channel.is_none() {
            hard_errors.push(format!("unsupported_statement_content_type:{content_type}"));
        }
        if extraction.page_count < 1 || pages.len() != extraction.page_count as usize {
            hard_errors.push(format!(
                "inconsistent_page_count:recorded={}:stored={}",
                extraction.page_count,
                pages.len()
            ));
        }
        for (offset, page) in pages.iter().enumerate() {
            if page.page_index != offset as i32 {
                hard_errors.push(format!("missing_or_unordered_page_evidence:{}", page.page_index));
            }
            if page.png.as_ref().is_none_or(|png| png.is_empty()) {
                hard_errors.push(format!("missing_rendered_page_png:{}", page.page_index));
            }
            if page.status != "completed" || page.result.is_none() {
                hard_errors.push(format!("unread_or_missing_page_result:{}", page.page_index));
            } else if let Some(db::Json(page_result)) = &page.result
                && serde_json::from_value::<crate::statement_reading::extraction::PageReading>(page_result.clone())
                    .is_err()
            {
                hard_errors.push(format!("malformed_page_result:{}", page.page_index));
            }
            if page.width <= 0 || page.height <= 0 {
                hard_errors.push(format!("invalid_rendered_page_geometry:{}", page.page_index));
            }
        }
        let extraction_row_model = extraction
            .model
            .as_deref()
            .map(str::trim)
            .filter(|model| !model.is_empty());
        let result_model = result.model.as_deref().map(str::trim).filter(|model| !model.is_empty());
        if extraction_row_model.is_none() {
            hard_errors.push("missing_extraction_row_model_provenance".to_string());
        }
        if result_model.is_none() {
            hard_errors.push("missing_result_model_provenance".to_string());
        }
        let mut page_models = std::collections::BTreeSet::new();
        for page in pages
            .iter()
            .filter(|page| page.status == "completed" && page.result.is_some())
        {
            if let Some(model) = page.model.as_deref().map(str::trim).filter(|model| !model.is_empty()) {
                page_models.insert(model.to_string());
            } else {
                hard_errors.push(format!("missing_page_model_provenance:{}", page.page_index));
            }
        }
        if page_models.len() > 1 {
            hard_errors.push("inconsistent_page_model_provenance".to_string());
        }
        if let Some(page_model) = page_models.iter().next()
            && page_models.len() == 1
        {
            if result_model.is_some_and(|model| model != page_model)
                || extraction_row_model.is_some_and(|model| model != page_model)
            {
                hard_errors.push(format!(
                    "model_provenance_mismatch:row={}:result={}:page={page_model}",
                    extraction_row_model.unwrap_or("missing"),
                    result_model.unwrap_or("missing"),
                ));
            }
        } else if extraction_row_model.is_some() && result_model.is_some() && extraction_row_model != result_model {
            hard_errors.push(format!(
                "model_provenance_mismatch:row={}:result={}",
                extraction_row_model.unwrap_or("missing"),
                result_model.unwrap_or("missing"),
            ));
        }
        if result.pages.len() != extraction.page_count as usize {
            hard_errors.push(format!(
                "inconsistent_result_page_count:recorded={}:result={}",
                extraction.page_count,
                result.pages.len()
            ));
        }
        let mut seen_result_pages = vec![false; extraction.page_count.max(0) as usize];
        for page in &result.pages {
            if page.index < 0 || page.index >= extraction.page_count || !page.read {
                hard_errors.push(format!("unread_result_page:{}", page.index));
            } else if seen_result_pages[page.index as usize] {
                hard_errors.push(format!("duplicate_result_page:{}", page.index));
            } else {
                seen_result_pages[page.index as usize] = true;
                if let Some(stored) = pages.iter().find(|stored| stored.page_index == page.index)
                    && (stored.width != page.width || stored.height != page.height)
                {
                    hard_errors.push(format!("result_page_geometry_mismatch:{}", page.index));
                }
            }
        }
        for (index, seen) in seen_result_pages.iter().enumerate() {
            if !seen {
                hard_errors.push(format!("missing_result_page:{index}"));
            }
        }
        if !result.classification.is_statement {
            hard_errors.push("non_statement_extraction".to_string());
        }

        let original_bytes = extraction.file_data.clone();
        let original_upload_sha256 = original_bytes
            .as_ref()
            .filter(|bytes| !bytes.is_empty())
            .map(|bytes| hex::encode(Sha256::digest(bytes)));
        if original_upload_sha256
            .as_deref()
            .is_some_and(|actual| actual != extraction.file_sha256)
        {
            hard_errors.push("original_upload_sha256_mismatch".to_string());
        }

        let currency = result
            .account
            .currency_code
            .as_deref()
            .map(str::trim)
            .filter(|currency| {
                currency.len() == 3 && currency.bytes().all(|byte| byte.is_ascii_uppercase()) && *currency != "XXX"
            })
            .and_then(|currency| normalize_currency(currency).ok());
        if currency.is_none() {
            hard_errors.push("missing_or_unusable_currency".to_string());
        }

        let mut financial_account_id = None;
        if let Some(candidate_id) = result.account.financial_account_id {
            let account_currency: Option<String> = db::query!(
                "SELECT currency_code FROM financial_accounts
                 WHERE workspace_id = {workspace_id} AND id = {candidate_id}"
            )
            .scalar()
            .await?;
            if let Some(account_currency) = account_currency
                && let Some(currency) = currency.as_deref()
            {
                if account_currency == currency {
                    financial_account_id = Some(candidate_id);
                } else {
                    hard_errors.push(format!(
                        "currency_mismatch:extraction={currency}:account={account_currency}"
                    ));
                }
            }
        }

        if financial_account_id.is_none()
            && let Some(currency) = currency.as_deref()
        {
            let workspace_currency: Option<String> =
                db::query!("SELECT functional_currency FROM workspaces WHERE id = {workspace_id}")
                    .scalar()
                    .await?;
            if workspace_currency.as_deref() != Some(currency) {
                hard_errors.push(format!(
                    "currency_mismatch:extraction={currency}:workspace={}",
                    workspace_currency.as_deref().unwrap_or("missing")
                ));
            }
        }

        // The upload card imports a read without its staged lines, so another read of the file repeats them.
        let another_is_imported = is_another_read_imported(workspace_id, extraction_id, &payload_sha256).await?;

        let mut line_plans = Vec::new();
        if hard_errors.is_empty()
            && let Some(currency) = currency.clone()
        {
            let mut global_review_reasons = Vec::new();
            for check in &result.checks {
                if !check.passed {
                    let prefix = match check.severity {
                        Severity::Warning => "extraction_check_warning",
                        Severity::Error => "extraction_check_error",
                    };
                    global_review_reasons.push(format!("{prefix}:{}", check.name));
                }
            }
            if content_type == "application/pdf" {
                global_review_reasons.push("renderer_provenance_incomplete:poppler_version_unrecorded".to_string());
            }
            for (index, line) in result.lines.iter().enumerate() {
                match plan_line(workspace_id, extraction_id, index, line, &currency, &pages) {
                    Ok(mut plan) => {
                        plan.review_reasons.extend(global_review_reasons.iter().cloned());
                        // The evidence of a staged line has no `duplicate_metadata`: a line with it cannot be committed.
                        if another_is_imported {
                            plan.review_reasons.push(IMPORTED_READ_REASON.to_string());
                        }
                        line_plans.push(plan);
                    }
                    Err(reason) => hard_errors.push(format!("line:{index}:{reason}")),
                }
            }
        }

        if source_channel.is_none() {
            return Err(laravel::Error::msg(format!(
                "unsupported_statement_content_type:{content_type}"
            )));
        }

        let correlation_id = str::uuid();
        let actor = IngestionActor::job(correlation_id);
        let mut envelope_input = NewEnvelope::manual(
            workspace_id,
            source_channel.unwrap_or(SourceChannel::PdfStatement),
            IngestionTargetKind::ReconciliationStatementCandidate,
            source_key,
            idempotency_key,
            payload_sha256,
            None,
        );
        envelope_input.financial_account_id = financial_account_id;
        envelope_input.source_extraction_id = Some(extraction_id);
        envelope_input.external_object_id = Some(extraction_id.to_string());
        envelope_input.normalized_payload_sha256 = Some(normalized_payload_sha256);
        envelope_input.filename = Some(extraction.filename.clone());
        envelope_input.content_type = Some(content_type.clone());
        envelope_input.byte_size = original_bytes.as_ref().map(|bytes| bytes.len() as i64);
        envelope_input.extraction_version = Some(EXTRACTION_BRIDGE_VERSION.to_string());
        envelope_input.model_version = result.model.clone();
        envelope_input.normalization_version = Some(EXTRACTION_TEXT_NORMALIZER_VERSION.to_string());
        envelope_input.semantic_input_mode = semantic_input_mode.map(str::to_string);
        envelope_input.prompt_version = prompt_version.map(str::to_string);

        let envelope = IngestionService::create_envelope(envelope_input, actor).await?;

        copy_original_and_page_artifacts(ArtifactCopyInput {
            workspace_id,
            envelope_id: envelope.id,
            content_type: &content_type,
            declared_file_sha256: &extraction.file_sha256,
            original_bytes: original_bytes.as_deref(),
            original_upload_sha256: original_upload_sha256.as_deref(),
            pages: &pages,
            actor,
            hard_errors: &mut hard_errors,
            semantic_input_mode,
        })
        .await?;

        let result_sha256: String = db::query!(
            "SELECT encode(sha256(convert_to((result)::text, 'UTF8')), 'hex')
             FROM statement_extractions
             WHERE workspace_id = {workspace_id} AND id = {extraction_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("statement extraction result digest missing"))?;
        let line_identity_chain_sha256 = if hard_errors.is_empty() {
            let chain = extraction_line_chain_sha256(&result, &line_plans, extraction_id);
            if chain.is_none() {
                hard_errors.push("line_identity_digest_unavailable".to_string());
            }
            chain
        } else {
            None
        };
        let evidence = bounded_extraction_evidence_json(
            &result,
            &pages,
            &hard_errors,
            ExtractionEvidenceContext {
                extraction_row_model: extraction.model.as_deref(),
                extraction_row_source: extraction.source.as_str(),
                extraction_row_prompt_version: extraction.prompt_version.as_deref(),
                semantic_input_mode,
                result_sha256,
                line_identity_chain_sha256,
            },
        );
        let evidence_bytes = serde_json::to_vec(&evidence)?;
        if evidence_bytes.len() <= MAX_EVIDENCE_JSON_BYTES {
            let evidence_artifact = IngestionService::create_artifact(
                NewArtifact {
                    workspace_id,
                    envelope_id: envelope.id,
                    artifact_kind: ArtifactKind::ExtractionEvidence,
                    storage_backend: StorageBackend::PostgresBytea,
                    storage_key: None,
                    data: Some(evidence_bytes.clone()),
                    sha256: hex::encode(Sha256::digest(&evidence_bytes)),
                    content_type: "application/json".to_string(),
                    byte_size: evidence_bytes.len() as i64,
                    page_index: None,
                    renderer_name: None,
                    renderer_version: None,
                    normalized_transform: Some(json!({
                        "coordinate_space": "final_normalized_page_1000",
                        "normalization_version": 1,
                        "semantic_input_mode": semantic_input_mode,
                        "redaction": "provider_prompts_replies_and_secrets_never_included",
                    })),
                    retention_state: RetentionState::Retained,
                    expires_at: None,
                },
                actor,
            )
            .await?;
            let evidence_artifact_id = evidence_artifact.id;
            let envelope_id = envelope.id;
            db::query!(
                "UPDATE ingestion_envelopes
                 SET extraction_evidence_artifact_id = {evidence_artifact_id}
                 WHERE workspace_id = {workspace_id} AND id = {envelope_id}"
            )
            .update()
            .await?;
        } else {
            hard_errors.push("oversized_extraction_evidence_artifact".to_string());
        }

        if !hard_errors.is_empty() {
            let reason = hard_errors.join(";");
            IngestionService::transition_envelope_ingestion_state_with_metadata(
                workspace_id,
                envelope.id,
                EnvelopeIngestionState::Quarantined,
                actor,
                Some(reason.clone()),
                json!({
                    "bridge_version": EXTRACTION_BRIDGE_VERSION,
                    "hard_validation_errors": hard_errors,
                    "line_count": result.lines.len(),
                    "items_materialized": 0,
                }),
            )
            .await?;
            return Ok(BridgeOutcome {
                disposition: BridgeDisposition::Quarantined,
                envelope_id: Some(envelope.id),
            });
        }

        IngestionService::transition_envelope_ingestion_state_with_metadata(
            workspace_id,
            envelope.id,
            EnvelopeIngestionState::Normalizing,
            actor,
            Some("statement extraction normalization started".to_string()),
            json!({"bridge_version": EXTRACTION_BRIDGE_VERSION}),
        )
        .await?;

        for mut plan in line_plans {
            plan.item.envelope_id = envelope.id;
            let review_reasons = plan.review_reasons.clone();
            let item = IngestionService::create_item(plan.item, actor).await?;
            if !review_reasons.is_empty() {
                IngestionService::transition_review_state(
                    workspace_id,
                    item.id,
                    ReviewState::NeedsReview,
                    actor,
                    Some(review_reasons.join(";")),
                )
                .await?;
            }
        }

        IngestionService::transition_envelope_ingestion_state_with_metadata(
            workspace_id,
            envelope.id,
            EnvelopeIngestionState::Normalized,
            actor,
            Some("statement extraction bridge normalized".to_string()),
            json!({
                "bridge_version": EXTRACTION_BRIDGE_VERSION,
                "line_count": result.lines.len(),
                "zero_line_extraction": result.lines.is_empty(),
            }),
        )
        .await?;
        supersede_older_reads(workspace_id, envelope.id, actor).await?;

        Ok(BridgeOutcome {
            disposition: BridgeDisposition::Bridged,
            envelope_id: Some(envelope.id),
        })
    }
}

/// Staging, importing and committing the reads of one file run one after another, so each one sees the others. The caller
/// holds the row of its own read.
pub(crate) async fn lock_reads_of_file(workspace_id: Uuid, file_sha256: &str) -> laravel::Result<()> {
    let lock_key = format!("statement-bridge:{workspace_id}:{file_sha256}");
    db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
        .statement()
        .await?;
    Ok(())
}

/// Whether another read of a file is linked to a reconciliation or has committed lines. Those of a cancelled
/// reconciliation do not count. The caller holds `lock_reads_of_file`.
async fn is_another_read_imported(workspace_id: Uuid, extraction_id: Uuid, file_sha256: &str) -> laravel::Result<bool> {
    let imported = db::query!(
        "SELECT EXISTS (
             SELECT 1 FROM statement_extractions read
             WHERE read.workspace_id = {workspace_id} AND read.file_sha256 = {file_sha256}
               AND read.id <> {extraction_id}
               AND (read.reconciliation_id IS NOT NULL OR EXISTS (
                   SELECT 1 FROM ingestion_items line
                   JOIN reconciliations rec
                     ON rec.workspace_id = line.workspace_id AND rec.id = line.committed_reconciliation_id
                   WHERE line.workspace_id = read.workspace_id AND line.extraction_id = read.id
                     AND line.commit_state = 'statement_line_committed' AND rec.status <> 'cancelled'
               ))
         )"
    )
    .scalar()
    .await?;
    Ok(imported.unwrap_or(false))
}

/// A line of a read as it is stored in a reconciliation: the amount has the sign of the account.
pub(crate) struct PrintedLine {
    pub(crate) index: i32,
    pub(crate) transaction_date: Date,
    pub(crate) description: String,
    pub(crate) amount: Decimal,
}

/// A stored line of another read that is the partner of a line.
pub(crate) struct AddedLine {
    pub(crate) reconciliation_id: Uuid,
    /// The description of the stored line, when it is not the one of its partner.
    pub(crate) other_text: Option<String>,
}

/// The lines of a read that another read of its file already added to the account, by their index. `printed` holds all
/// the lines of the read. Those that are not stored yet are paired one to one with the stored lines of the same date and
/// amount: first those with the same text, `target` before other reconciliations, then the others in print order,
/// because two reads can spell one printed line differently. A line without a partner is new. The caller holds
/// `lock_reads_of_file`.
pub(crate) async fn lines_added_by_other_reads(
    workspace_id: Uuid,
    financial_account_id: Uuid,
    extraction_id: Uuid,
    file_sha256: &str,
    mut printed: Vec<PrintedLine>,
    target: Option<Uuid>,
) -> laravel::Result<BTreeMap<i32, AddedLine>> {
    #[derive(db::FromRow)]
    struct StoredLineRow {
        extraction_id: Uuid,
        external_id: Option<String>,
        reconciliation_id: Uuid,
        transaction_date: Date,
        description: String,
        amount: Decimal,
    }

    // A stored line loses its page when the document is removed, so the place comes from the read.
    let stored: Vec<StoredLineRow> = db::query!(
        "SELECT line.extraction_id, line.external_id, line.reconciliation_id, line.transaction_date, line.description,
                line.amount
         FROM statement_extractions read
         JOIN statement_lines line ON line.workspace_id = read.workspace_id AND line.extraction_id = read.id
         JOIN reconciliations rec ON rec.workspace_id = line.workspace_id AND rec.id = line.reconciliation_id
         CROSS JOIN LATERAL (SELECT substring(line.external_id FROM ':line:([0-9]+)$') AS position) place
         WHERE read.workspace_id = {workspace_id} AND read.file_sha256 = {file_sha256}
           AND rec.financial_account_id = {financial_account_id} AND rec.status <> 'cancelled'
         ORDER BY (read.result #>> ARRAY['lines', place.position, 'page'])::int, place.position::int,
                  read.created_at, read.id, line.id"
    )
    .select_as()
    .await?;
    let (own, others): (Vec<_>, Vec<_>) = stored.into_iter().partition(|line| line.extraction_id == extraction_id);
    let own: HashSet<String> = own.into_iter().filter_map(|line| line.external_id).collect();
    let mut open: HashMap<Date, Vec<(String, StoredLineRow)>> = HashMap::new();
    for line in others {
        let text = normalize_extraction_text(&line.description);
        open.entry(line.transaction_date).or_default().push((text, line));
    }

    printed.retain(|line| !own.contains(&format!("extraction:{extraction_id}:line:{}", line.index)));
    printed.sort_by_key(|line| line.index);
    let mut unpaired: Vec<(String, PrintedLine)> = printed
        .into_iter()
        .map(|line| (normalize_extraction_text(&line.description), line))
        .collect();
    let mut added = BTreeMap::new();
    for (same_text, in_target) in [(true, true), (true, false), (false, false)] {
        unpaired.retain(|(text, line)| {
            let Some(candidates) = open.get_mut(&line.transaction_date) else {
                return true;
            };
            let partner = candidates.iter().position(|(stored_text, stored)| {
                stored.amount == line.amount
                    && (!same_text || stored_text == text)
                    && (!in_target || Some(stored.reconciliation_id) == target)
            });
            let Some(partner) = partner else {
                return true;
            };
            let (_, stored) = candidates.remove(partner);
            let partner = AddedLine {
                reconciliation_id: stored.reconciliation_id,
                other_text: (!same_text).then_some(stored.description),
            };
            added.insert(line.index, partner);
            false
        });
    }
    Ok(added)
}

/// A reconciliation that has lines of another read of a file.
#[derive(db::FromRow)]
pub(crate) struct OtherImport {
    account_name: String,
    status: String,
    statement_start_date: Date,
    statement_end_date: Date,
    pub(crate) has_committed_lines: bool,
    has_ignored_lines: bool,
    has_document: bool,
}

impl OtherImport {
    pub(crate) async fn find(
        workspace_id: Uuid,
        reconciliation_id: Uuid,
        file_sha256: &str,
    ) -> laravel::Result<OtherImport> {
        db::query!(
            "SELECT account.name AS account_name, rec.status, rec.statement_start_date, rec.statement_end_date,
                    EXISTS (
                        SELECT 1 FROM ingestion_items item
                        JOIN statement_lines line
                          ON line.workspace_id = item.workspace_id AND line.id = item.committed_statement_line_id
                        WHERE item.workspace_id = rec.workspace_id AND item.commit_state = 'statement_line_committed'
                          AND line.reconciliation_id = rec.id
                    ) AS has_committed_lines,
                    EXISTS (
                        SELECT 1 FROM statement_lines line
                        JOIN statement_extractions read
                          ON read.workspace_id = line.workspace_id AND read.id = line.extraction_id
                        WHERE line.workspace_id = rec.workspace_id AND line.reconciliation_id = rec.id
                          AND line.is_ignored AND read.file_sha256 = {file_sha256}
                    ) AS has_ignored_lines,
                    EXISTS (
                        SELECT 1 FROM reconciliation_statement_documents document
                        WHERE document.workspace_id = rec.workspace_id AND document.reconciliation_id = rec.id
                    ) AS has_document
             FROM reconciliations rec
             JOIN financial_accounts account
               ON account.workspace_id = rec.workspace_id AND account.id = rec.financial_account_id
             WHERE rec.workspace_id = {workspace_id} AND rec.id = {reconciliation_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Reconciliation not found"))
    }

    fn place(&self) -> String {
        format!(
            "{}, {} to {}",
            self.account_name, self.statement_start_date, self.statement_end_date
        )
    }

    /// Why a line is not added a second time.
    pub(crate) fn line_message(&self, other_text: Option<&str>) -> String {
        let place = self.place();
        match other_text {
            None => {
                format!("Another read of this file already added this line to {place}, so it was not added again.")
            }
            Some(text) => format!(
                "Another read of this file already added a line with this date and amount to {place}: \"{text}\". \
                 It was not added again. If this is a different line, open the reconciliation that you are adding \
                 lines to and add it there with Import Statement CSV."
            ),
        }
    }

    /// Why a read is not imported next to this one, and what to do. Each step is one that the reconciliation page has.
    pub(crate) fn message(&self) -> String {
        let imported = format!(
            "This statement was already imported into {}, from another read of the same file.",
            self.place()
        );
        // Lines that were committed from staging cannot be removed with the statement.
        if self.has_committed_lines {
            return format!(
                "{imported} It has lines that were committed from the review list and stay there, \
                 so continue in that reconciliation."
            );
        }
        let reopen = if self.status == "in_progress" {
            ""
        } else {
            "reopen it, "
        };
        // Ignored lines stay when the statement is removed.
        let restore = if self.has_ignored_lines {
            "restore its ignored lines, "
        } else {
            ""
        };
        let remove = if self.has_document {
            "remove the statement with its lines"
        } else {
            "remove its unmatched lines"
        };
        format!(
            "{imported} Open that reconciliation, {reopen}{restore}unmatch its lines, {remove}, \
             then import this one again."
        )
    }
}

/// Sends the open staged lines of the other reads of a file to review, after one read was imported without its staged
/// lines. The content of a staged line cannot change, so its `duplicate_metadata` stays empty.
pub(crate) async fn mark_lines_of_other_reads(
    workspace_id: Uuid,
    imported_read: Uuid,
    file_sha256: &str,
    actor: IngestionActor,
) -> laravel::Result<()> {
    let item_ids = open_lines_of_other_reads(workspace_id, imported_read, file_sha256).await?;
    lock_assignment_advisory_in_canonical_order(workspace_id, &item_ids).await?;
    lock_items_in_canonical_order(workspace_id, item_ids).await?;
    // A line can be committed while this waits for its lock.
    for item_id in open_lines_of_other_reads(workspace_id, imported_read, file_sha256).await? {
        IngestionService::require_review(workspace_id, item_id, actor, IMPORTED_READ_REASON.to_string()).await?;
    }
    Ok(())
}

async fn open_lines_of_other_reads(
    workspace_id: Uuid,
    imported_read: Uuid,
    file_sha256: &str,
) -> laravel::Result<Vec<Uuid>> {
    db::query!(
        "SELECT line.id FROM ingestion_items line
         JOIN statement_extractions read ON read.workspace_id = line.workspace_id AND read.id = line.extraction_id
         WHERE read.workspace_id = {workspace_id} AND read.file_sha256 = {file_sha256} AND read.id <> {imported_read}
           AND line.ingestion_state = 'normalized'
           AND line.commit_state IN ('not_ready', 'ready_to_commit', 'commit_failed')
         ORDER BY line.id"
    )
    .select_as()
    .await
}

/// Keeps the newest read of a file that has lines as the only one staged for review. An older read
/// stays when it is imported into a reconciliation, or when some of its lines are being committed or
/// are committed already.
async fn supersede_older_reads(workspace_id: Uuid, envelope_id: Uuid, actor: IngestionActor) -> laravel::Result<()> {
    #[derive(db::FromRow)]
    struct StagedReadRow {
        id: Uuid,
        has_lines: bool,
        imported: bool,
    }

    // Proposals lock a line before its envelope, so the tokens of the lines come before the envelopes here too.
    let item_ids: Vec<Uuid> = db::query!(
        "SELECT i.id
         FROM ingestion_envelopes envelope
         JOIN ingestion_envelopes staged
           ON staged.workspace_id = envelope.workspace_id
          AND staged.source_channel = envelope.source_channel
          AND staged.payload_sha256 = envelope.payload_sha256
          AND staged.id <> envelope.id
         JOIN ingestion_items i ON i.workspace_id = staged.workspace_id AND i.envelope_id = staged.id
         WHERE envelope.workspace_id = {workspace_id} AND envelope.id = {envelope_id}
           AND staged.ingestion_state = 'normalized'"
    )
    .select_as()
    .await?;
    lock_assignment_advisory_in_canonical_order(workspace_id, &item_ids).await?;

    let staged: Vec<StagedReadRow> = db::query!(
        "SELECT staged.id,
                EXISTS (
                    SELECT 1 FROM ingestion_items i
                    WHERE i.workspace_id = staged.workspace_id AND i.envelope_id = staged.id
                ) AS has_lines,
                e.reconciliation_id IS NOT NULL AS imported
         FROM ingestion_envelopes envelope
         JOIN ingestion_envelopes staged
           ON staged.workspace_id = envelope.workspace_id
          AND staged.source_channel = envelope.source_channel
          AND staged.payload_sha256 = envelope.payload_sha256
         JOIN statement_extractions e
           ON e.workspace_id = staged.workspace_id AND e.id = staged.source_extraction_id
         WHERE envelope.workspace_id = {workspace_id} AND envelope.id = {envelope_id}
           AND staged.ingestion_state = 'normalized'
         ORDER BY e.created_at DESC, e.id DESC
         FOR UPDATE OF staged"
    )
    .select_as()
    .await?;
    let Some(newest) = staged.iter().position(|read| read.has_lines) else {
        return Ok(());
    };
    let newest_id = staged[newest].id;
    for read in staged[newest + 1..].iter().filter(|read| !read.imported) {
        let read_id = read.id;
        let in_commit: Option<bool> = db::query!(
            "SELECT EXISTS (
                 SELECT 1 FROM ingestion_items
                 WHERE workspace_id = {workspace_id} AND envelope_id = {read_id}
                   AND commit_state IN (
                       'commit_in_progress', 'journal_draft_committed', 'journal_post_committed', 'statement_line_committed'
                   )
             )"
        )
        .scalar()
        .await?;
        if in_commit != Some(true) {
            IngestionService::supersede_envelope(
                workspace_id,
                read_id,
                newest_id,
                actor,
                Some("a newer read of the same file is staged".to_string()),
            )
            .await?;
        }
    }
    Ok(())
}

struct ArtifactCopyInput<'a> {
    workspace_id: Uuid,
    envelope_id: Uuid,
    content_type: &'a str,
    declared_file_sha256: &'a str,
    original_bytes: Option<&'a [u8]>,
    original_upload_sha256: Option<&'a str>,
    pages: &'a [ExtractionPageBridgeRow],
    actor: IngestionActor,
    hard_errors: &'a mut Vec<String>,
    semantic_input_mode: Option<&'a str>,
}

async fn copy_original_and_page_artifacts(input: ArtifactCopyInput<'_>) -> laravel::Result<()> {
    if let Some(bytes) = input.original_bytes.filter(|bytes| !bytes.is_empty()) {
        if bytes.len() as i64 <= 15 * 1024 * 1024 {
            IngestionService::create_artifact(
                NewArtifact {
                    workspace_id: input.workspace_id,
                    envelope_id: input.envelope_id,
                    artifact_kind: ArtifactKind::OriginalUpload,
                    storage_backend: StorageBackend::PostgresBytea,
                    storage_key: None,
                    data: Some(bytes.to_vec()),
                    sha256: input
                        .original_upload_sha256
                        .unwrap_or(input.declared_file_sha256)
                        .to_string(),
                    content_type: input.content_type.to_string(),
                    byte_size: bytes.len() as i64,
                    page_index: None,
                    renderer_name: None,
                    renderer_version: None,
                    normalized_transform: Some(json!({
                        "evidence_role": "original_upload",
                        "semantic_input_mode": input.semantic_input_mode,
                        "declared_extraction_file_sha256": input.declared_file_sha256,
                        "sha256_mismatch": input.original_upload_sha256 != Some(input.declared_file_sha256),
                    })),
                    retention_state: RetentionState::Retained,
                    expires_at: None,
                },
                input.actor,
            )
            .await?;
        } else {
            input.hard_errors.push("oversized_original_upload_artifact".to_string());
        }
    } else {
        input.hard_errors.push("missing_original_upload_bytes".to_string());
    }

    for page in input.pages {
        if let Some(png) = page.png.as_ref().filter(|png| !png.is_empty()) {
            if png.len() as i64 <= 15 * 1024 * 1024 {
                let pipeline = if input.content_type == "application/pdf" {
                    json!(["poppler_pdftoppm_cropbox_scale_to_2000", "books_normalize_image_png"])
                } else {
                    json!(["books_normalize_image_decode_exif_resize_png"])
                };
                IngestionService::create_artifact(
                    NewArtifact {
                        workspace_id: input.workspace_id,
                        envelope_id: input.envelope_id,
                        artifact_kind: ArtifactKind::RenderedPage,
                        storage_backend: StorageBackend::PostgresBytea,
                        storage_key: None,
                        data: Some(png.clone()),
                        sha256: hex::encode(Sha256::digest(png)),
                        content_type: "image/png".to_string(),
                        byte_size: png.len() as i64,
                        page_index: Some(page.page_index),
                        renderer_name: Some("books-statement-normalized-png".to_string()),
                        renderer_version: Some("books-statement-normalized-png.v1".to_string()),
                        normalized_transform: Some(json!({
                            "coordinate_space": "final_normalized_page_1000",
                            "normalization_version": 1,
                            "semantic_input_mode": input.semantic_input_mode,
                            "pipeline": pipeline,
                            "width": page.width,
                            "height": page.height,
                            "model": page.model,
                            "rotation": if input.content_type == "application/pdf" { Value::Null } else { json!("exif_applied") },
                            "crop": if input.content_type == "application/pdf" { json!("pdf_cropbox") } else { Value::Null },
                            "perspective": Value::Null,
                            "metadata_dropped": true,
                            "renderer_detail_unrecorded": input.content_type == "application/pdf",
                        })),
                        retention_state: RetentionState::Retained,
                        expires_at: None,
                    },
                    input.actor,
                )
                .await?;
            } else {
                input
                    .hard_errors
                    .push(format!("oversized_rendered_page_artifact:{}", page.page_index));
            }
        } else {
            input
                .hard_errors
                .push(format!("missing_rendered_page_png:{}", page.page_index));
        }
    }
    Ok(())
}

struct MalformedExtractionInput<'a> {
    workspace_id: Uuid,
    extraction_id: Uuid,
    extraction: &'a ExtractionBridgeRow,
    result_json: &'a Value,
    pages: &'a [ExtractionPageBridgeRow],
    normalized_payload_sha256: String,
    source_channel: SourceChannel,
    parse_error: &'a serde_json::Error,
}

async fn quarantine_malformed_extraction(input: MalformedExtractionInput<'_>) -> laravel::Result<BridgeOutcome> {
    let workspace_id = input.workspace_id;
    let extraction_id = input.extraction_id;
    let extraction = input.extraction;
    let result_json = input.result_json;
    let pages = input.pages;
    let normalized_payload_sha256 = input.normalized_payload_sha256;
    let source_channel = input.source_channel;
    let parse_error = input.parse_error;
    let correlation_id = str::uuid();
    let actor = IngestionActor::job(correlation_id);
    let content_type = extraction.content_type.to_ascii_lowercase();
    let original_bytes = extraction.file_data.clone();
    let original_upload_sha256 = original_bytes
        .as_ref()
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| hex::encode(Sha256::digest(bytes)));
    let mut hard_errors = vec![format!(
        "malformed_extraction_result:{}",
        cap_text(&parse_error.to_string())
    )];
    if original_upload_sha256
        .as_deref()
        .is_some_and(|actual| actual != extraction.file_sha256)
    {
        hard_errors.push("original_upload_sha256_mismatch".to_string());
    }

    let mut envelope_input = NewEnvelope::manual(
        workspace_id,
        source_channel,
        IngestionTargetKind::ReconciliationStatementCandidate,
        extraction_source_key(extraction_id),
        extraction_idempotency_key(extraction_id),
        extraction.file_sha256.clone(),
        None,
    );
    envelope_input.source_extraction_id = Some(extraction_id);
    envelope_input.external_object_id = Some(extraction_id.to_string());
    envelope_input.normalized_payload_sha256 = Some(normalized_payload_sha256);
    envelope_input.filename = Some(extraction.filename.clone());
    envelope_input.content_type = Some(content_type.clone());
    envelope_input.byte_size = original_bytes.as_ref().map(|bytes| bytes.len() as i64);
    envelope_input.extraction_version = Some(EXTRACTION_BRIDGE_VERSION.to_string());
    envelope_input.model_version = None;
    envelope_input.normalization_version = Some(EXTRACTION_TEXT_NORMALIZER_VERSION.to_string());
    envelope_input.semantic_input_mode = None;
    envelope_input.prompt_version = None;

    let envelope = IngestionService::create_envelope(envelope_input, actor).await?;

    copy_original_and_page_artifacts(ArtifactCopyInput {
        workspace_id,
        envelope_id: envelope.id,
        content_type: &content_type,
        declared_file_sha256: &extraction.file_sha256,
        original_bytes: original_bytes.as_deref(),
        original_upload_sha256: original_upload_sha256.as_deref(),
        pages,
        actor,
        hard_errors: &mut hard_errors,
        semantic_input_mode: None,
    })
    .await?;

    let result_bytes = serde_json::to_vec(result_json).unwrap_or_default();
    let line_count = result_json.get("lines").and_then(Value::as_array).map(Vec::len);
    let evidence = json!({
        "schema_version": EXTRACTION_EVIDENCE_SCHEMA_VERSION,
        "status": "malformed",
        "extraction_row_source": extraction.source,
        "extraction_row_prompt_version": extraction.prompt_version,
        "semantic_input_mode": Option::<&str>::None,
        "text_normalization": {
            "version": EXTRACTION_TEXT_NORMALIZER_VERSION,
            "transform": "nfkc_lowercase_control_to_space_collapse_whitespace",
        },
        "evidence_normalization": {
            "coordinate_space": "final_normalized_page_1000",
            "normalization_version": 1,
        },
        "model_present": result_json.get("model").is_some(),
        "prompt_version_present": result_json.get("prompt_version").is_some(),
        "malformed_result": {
            "parse_error": cap_text(&parse_error.to_string()),
            "json_sha256": hex::encode(Sha256::digest(&result_bytes)),
            "json_byte_size": result_bytes.len(),
            "top_level_type": match result_json {
                Value::Object(_) => "object",
                Value::Array(_) => "array",
                Value::String(_) => "string",
                Value::Number(_) => "number",
                Value::Bool(_) => "boolean",
                Value::Null => "null",
            },
            "line_count_if_array": line_count,
        },
        "pages": pages.iter().map(|page| json!({
            "page_index": page.page_index,
            "width": page.width,
            "height": page.height,
            "status": page.status,
            "has_png": page.png.as_ref().is_some_and(|png| !png.is_empty()),
            "png_sha256": page.png.as_ref().map(|png| hex::encode(Sha256::digest(png))),
            "has_page_result": page.result.is_some(),
            "model": page.model,
        })).collect::<Vec<_>>(),
        "hard_validation_errors": hard_errors,
        "omitted": ["malformed_result_json", "provider_prompts", "provider_replies", "secrets"],
    });
    let evidence_bytes = serde_json::to_vec(&evidence)?;
    if evidence_bytes.len() <= MAX_EVIDENCE_JSON_BYTES {
        IngestionService::create_artifact(
            NewArtifact {
                workspace_id,
                envelope_id: envelope.id,
                artifact_kind: ArtifactKind::ExtractionEvidence,
                storage_backend: StorageBackend::PostgresBytea,
                storage_key: None,
                data: Some(evidence_bytes.clone()),
                sha256: hex::encode(Sha256::digest(&evidence_bytes)),
                content_type: "application/json".to_string(),
                byte_size: evidence_bytes.len() as i64,
                page_index: None,
                renderer_name: None,
                renderer_version: None,
                normalized_transform: Some(json!({
                    "coordinate_space": "final_normalized_page_1000",
                    "normalization_version": 1,
                    "semantic_input_mode": Option::<&str>::None,
                    "redaction": "malformed_result_provider_prompts_replies_and_secrets_never_included",
                })),
                retention_state: RetentionState::Retained,
                expires_at: None,
            },
            actor,
        )
        .await?;
    } else {
        hard_errors.push("oversized_extraction_evidence_artifact".to_string());
    }

    let reason = hard_errors.join(";");
    IngestionService::transition_envelope_ingestion_state_with_metadata(
        workspace_id,
        envelope.id,
        EnvelopeIngestionState::Quarantined,
        actor,
        Some(reason),
        json!({
            "bridge_version": EXTRACTION_BRIDGE_VERSION,
            "hard_validation_errors": hard_errors,
            "line_count": line_count,
            "items_materialized": 0,
        }),
    )
    .await?;
    Ok(BridgeOutcome {
        disposition: BridgeDisposition::Quarantined,
        envelope_id: Some(envelope.id),
    })
}

fn plan_line(
    workspace_id: Uuid,
    extraction_id: Uuid,
    index: usize,
    line: &crate::statement_reading::extraction::ExtractedLine,
    currency: &str,
    pages: &[ExtractionPageBridgeRow],
) -> Result<LinePlan, String> {
    if line.page < 0 || !pages.iter().any(|page| page.page_index == line.page) {
        return Err(format!("page_out_of_range:{}", line.page));
    }
    let amount = parse_money(&line.amount).ok_or_else(|| "invalid_amount".to_string())?;
    if amount == Decimal::from(0) {
        return Err("zero_amount".to_string());
    }
    if money_fractional_digits(&line.amount).is_none_or(|digits| digits > 8) {
        return Err("amount_exceeds_scale_8".to_string());
    }
    if amount.abs() >= Decimal::from(1_000_000_000_000_i64) {
        return Err("amount_exceeds_precision_20_8".to_string());
    }
    if !line.confidence.is_finite() || !(0.0..=1.0).contains(&line.confidence) {
        return Err("invalid_confidence".to_string());
    }
    let direction = if amount > Decimal::from(0) {
        crate::ingestion::ItemDirection::Inflow
    } else {
        crate::ingestion::ItemDirection::Outflow
    };
    let description = line.description.clone();
    if description.trim().is_empty() {
        return Err("empty_description".to_string());
    }
    let description_normalized = normalize_extraction_text(&description);
    if description_normalized.is_empty() {
        return Err("empty_normalized_description".to_string());
    }
    let bbox = match line.bbox {
        Some(raw) if valid_bbox(&raw).is_some() => Some(json!(raw)),
        Some(_) => return Err("malformed_bbox".to_string()),
        None => None,
    };

    let mut review_reasons = Vec::new();
    if line.confidence < 0.5 {
        review_reasons.push("low_confidence".to_string());
    }
    if !line.flags.is_empty() {
        review_reasons.push(format!("line_flags:{}", line.flags.join(",")));
    }
    if bbox.is_none() {
        review_reasons.push("missing_bbox_evidence".to_string());
    }

    let reference = line.reference.clone();
    let reference_normalized = reference.as_deref().map(normalize_extraction_text);
    let confidence = format!("{:.3}", line.confidence)
        .parse::<Decimal>()
        .map_err(|_| "invalid_confidence_scale".to_string())?;
    let raw_payload = json!({
        "schema_version": "books.ingestion.extraction_line.v1",
        "extraction_id": extraction_id,
        "line_index": index,
        "transaction_date": line.transaction_date.to_string(),
        "description": cap_text(&line.description),
        "description_truncated": line.description.chars().count() > MAX_TEXT_CHARS,
        "reference": line.reference.as_deref().map(cap_text),
        "reference_truncated": line.reference.as_deref().is_some_and(|reference| reference.chars().count() > MAX_TEXT_CHARS),
        "amount": line.amount,
        "running_balance": line.running_balance,
        "confidence": line.confidence,
        "page": line.page,
        "bbox": line.bbox,
        "flags": line.flags,
        "coordinate_space": "final_normalized_page_1000",
        "text_normalization_version": EXTRACTION_TEXT_NORMALIZER_VERSION,
        "semantic_input_mode": SEMANTIC_INPUT_MODE,
    });
    if serde_json::to_vec(&raw_payload)
        .map_err(|_| "oversized_raw_payload".to_string())?
        .len()
        > 64 * 1024
    {
        return Err("oversized_row_payload".to_string());
    }

    Ok(LinePlan {
        item: NewItem {
            workspace_id,
            envelope_id: Uuid::nil(),
            row_index: index as i32,
            external_line_id: Some(format!("extraction:{extraction_id}:line:{index}")),
            transaction_date: line.transaction_date,
            description,
            description_normalized,
            reference,
            reference_normalized,
            strong_reference: None,
            amount,
            currency_code: currency.to_string(),
            direction,
            payee_name: None,
            payee_normalized: None,
            confidence: Some(confidence),
            extraction_id: Some(extraction_id),
            page: Some(line.page),
            bbox,
            duplicate_metadata: json!({}),
            raw_payload: Some(raw_payload),
        },
        review_reasons,
    })
}

fn push_identity_text(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(&(value.len() as u32).to_be_bytes());
    bytes.extend_from_slice(value.as_bytes());
}

fn push_identity_bool(bytes: &mut Vec<u8>, value: bool) {
    bytes.push(u8::from(value));
}

fn push_identity_i32(bytes: &mut Vec<u8>, value: i32) {
    bytes.extend_from_slice(&value.to_be_bytes());
}

fn push_identity_optional_i32(bytes: &mut Vec<u8>, value: Option<i32>) {
    push_identity_bool(bytes, value.is_some());
    if let Some(value) = value {
        push_identity_i32(bytes, value);
    }
}

fn push_identity_f64(bytes: &mut Vec<u8>, value: f64) {
    bytes.extend_from_slice(&value.to_bits().to_be_bytes());
}

fn push_identity_hash_text(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(&Sha256::digest(value.as_bytes()));
}

fn push_identity_optional_hash_text(bytes: &mut Vec<u8>, value: Option<&str>) {
    push_identity_bool(bytes, value.is_some());
    if let Some(value) = value {
        push_identity_hash_text(bytes, value);
    }
}

fn push_identity_decimal_text(bytes: &mut Vec<u8>, value: Option<&Decimal>) {
    push_identity_bool(bytes, value.is_some());
    if let Some(value) = value {
        push_identity_text(bytes, &value.normalized().to_string());
    }
}

fn push_identity_bbox(bytes: &mut Vec<u8>, bbox: Option<[i32; 4]>) {
    push_identity_bool(bytes, bbox.is_some());
    if let Some(bbox) = bbox {
        for coordinate in bbox {
            push_identity_i32(bytes, coordinate);
        }
    }
}

fn push_identity_bbox_json(bytes: &mut Vec<u8>, bbox: Option<&Value>) -> Result<(), String> {
    let Some(value) = bbox else {
        push_identity_bool(bytes, false);
        return Ok(());
    };
    if value.is_null() {
        push_identity_bool(bytes, false);
        return Ok(());
    }
    let coordinates = value.as_array().ok_or_else(|| "malformed_bbox_identity".to_string())?;
    if coordinates.len() != 4 {
        return Err("malformed_bbox_identity".to_string());
    }
    push_identity_bool(bytes, true);
    for coordinate in coordinates {
        let coordinate = coordinate
            .as_i64()
            .and_then(|coordinate| i32::try_from(coordinate).ok())
            .ok_or_else(|| "malformed_bbox_identity".to_string())?;
        push_identity_i32(bytes, coordinate);
    }
    Ok(())
}

fn push_identity_flags(bytes: &mut Vec<u8>, flags: &[String]) {
    push_identity_i32(bytes, flags.len() as i32);
    for flag in flags {
        push_identity_hash_text(bytes, flag);
    }
}

fn push_identity_flags_json(bytes: &mut Vec<u8>, value: &Value) -> Result<(), String> {
    let flags = value.as_array().ok_or_else(|| "malformed_flags_identity".to_string())?;
    push_identity_i32(bytes, flags.len() as i32);
    for flag in flags {
        let flag = flag.as_str().ok_or_else(|| "malformed_flags_identity".to_string())?;
        push_identity_hash_text(bytes, flag);
    }
    Ok(())
}

fn payload_field<'a>(payload: &'a Value, key: &str) -> Result<&'a Value, String> {
    payload
        .get(key)
        .ok_or_else(|| format!("missing_raw_payload_identity_field:{key}"))
}

fn payload_text<'a>(payload: &'a Value, key: &str) -> Result<&'a str, String> {
    payload_field(payload, key)?
        .as_str()
        .ok_or_else(|| format!("malformed_raw_payload_identity_field:{key}"))
}

fn payload_optional_text<'a>(payload: &'a Value, key: &str) -> Result<Option<&'a str>, String> {
    let value = payload_field(payload, key)?;
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .map(Some)
        .ok_or_else(|| format!("malformed_raw_payload_identity_field:{key}"))
}

fn payload_i32(payload: &Value, key: &str) -> Result<i32, String> {
    payload_field(payload, key)?
        .as_i64()
        .and_then(|value| i32::try_from(value).ok())
        .ok_or_else(|| format!("malformed_raw_payload_identity_field:{key}"))
}

fn payload_f64(payload: &Value, key: &str) -> Result<f64, String> {
    payload_field(payload, key)?
        .as_f64()
        .ok_or_else(|| format!("malformed_raw_payload_identity_field:{key}"))
}

fn payload_bool(payload: &Value, key: &str) -> Result<bool, String> {
    payload_field(payload, key)?
        .as_bool()
        .ok_or_else(|| format!("malformed_raw_payload_identity_field:{key}"))
}

fn extraction_line_identity_bytes(
    index: usize,
    line: &crate::statement_reading::extraction::ExtractedLine,
    item: &NewItem,
    extraction_id: Uuid,
) -> Result<Vec<u8>, String> {
    let raw_payload = item
        .raw_payload
        .as_ref()
        .ok_or_else(|| "missing_raw_payload_identity".to_string())?;
    if item.row_index != index as i32 {
        return Err("line_identity_row_index_mismatch".to_string());
    }
    let mut bytes = LINE_IDENTITY_DOMAIN.to_vec();
    push_identity_text(&mut bytes, &extraction_id.to_string());
    push_identity_text(
        &mut bytes,
        &item
            .extraction_id
            .ok_or_else(|| "missing_item_extraction_identity".to_string())?
            .to_string(),
    );
    push_identity_i32(&mut bytes, index as i32);
    push_identity_text(
        &mut bytes,
        item.external_line_id
            .as_deref()
            .ok_or_else(|| "missing_external_line_identity".to_string())?,
    );
    push_identity_text(&mut bytes, &line.transaction_date.to_string());
    push_identity_hash_text(&mut bytes, &line.amount);
    push_identity_text(&mut bytes, &item.transaction_date.to_string());
    push_identity_text(&mut bytes, &item.amount.normalized().to_string());
    push_identity_text(&mut bytes, &item.currency_code);
    push_identity_text(&mut bytes, item.direction.as_str());
    push_identity_hash_text(&mut bytes, &line.description);
    push_identity_hash_text(&mut bytes, &item.description);
    push_identity_hash_text(&mut bytes, &item.description_normalized);
    push_identity_optional_hash_text(&mut bytes, line.reference.as_deref());
    push_identity_optional_hash_text(&mut bytes, item.reference.as_deref());
    push_identity_optional_hash_text(&mut bytes, item.reference_normalized.as_deref());
    push_identity_optional_hash_text(&mut bytes, item.strong_reference.as_deref());
    push_identity_optional_hash_text(&mut bytes, line.running_balance.as_deref());
    push_identity_optional_hash_text(&mut bytes, payload_optional_text(raw_payload, "running_balance")?);
    push_identity_f64(&mut bytes, line.confidence);
    push_identity_decimal_text(&mut bytes, item.confidence.as_ref());
    push_identity_f64(&mut bytes, payload_f64(raw_payload, "confidence")?);
    push_identity_i32(&mut bytes, line.page);
    push_identity_optional_i32(&mut bytes, item.page);
    push_identity_i32(&mut bytes, payload_i32(raw_payload, "page")?);
    push_identity_bbox(&mut bytes, line.bbox);
    push_identity_bbox_json(&mut bytes, item.bbox.as_ref())?;
    push_identity_bbox_json(&mut bytes, Some(payload_field(raw_payload, "bbox")?))?;
    push_identity_flags(&mut bytes, &line.flags);
    push_identity_flags_json(&mut bytes, payload_field(raw_payload, "flags")?)?;
    push_identity_text(&mut bytes, payload_text(raw_payload, "schema_version")?);
    push_identity_text(&mut bytes, payload_text(raw_payload, "extraction_id")?);
    push_identity_i32(&mut bytes, payload_i32(raw_payload, "line_index")?);
    push_identity_text(&mut bytes, payload_text(raw_payload, "transaction_date")?);
    push_identity_hash_text(&mut bytes, payload_text(raw_payload, "amount")?);
    push_identity_hash_text(&mut bytes, payload_text(raw_payload, "description")?);
    push_identity_bool(&mut bytes, payload_bool(raw_payload, "description_truncated")?);
    push_identity_optional_hash_text(&mut bytes, payload_optional_text(raw_payload, "reference")?);
    push_identity_bool(&mut bytes, payload_bool(raw_payload, "reference_truncated")?);
    push_identity_text(&mut bytes, payload_text(raw_payload, "coordinate_space")?);
    push_identity_text(&mut bytes, payload_text(raw_payload, "text_normalization_version")?);
    push_identity_text(&mut bytes, payload_text(raw_payload, "semantic_input_mode")?);
    Ok(bytes)
}

fn extraction_line_chain_sha256(
    result: &StatementExtraction,
    line_plans: &[LinePlan],
    extraction_id: Uuid,
) -> Option<String> {
    if result.lines.len() != line_plans.len() || result.lines.len() > i32::MAX as usize {
        return None;
    }
    let mut seed = LINE_CHAIN_DOMAIN.to_vec();
    seed.extend_from_slice(&(result.lines.len() as i32).to_be_bytes());
    let mut chain = Sha256::digest(seed).to_vec();
    for ((index, line), plan) in result.lines.iter().enumerate().zip(line_plans.iter()) {
        let identity = extraction_line_identity_bytes(index, line, &plan.item, extraction_id).ok()?;
        let line_hash = Sha256::digest(identity);
        chain.extend_from_slice(&line_hash);
        chain = Sha256::digest(chain).to_vec();
    }
    Some(hex::encode(chain))
}

fn bounded_extraction_evidence_json(
    result: &StatementExtraction,
    pages: &[ExtractionPageBridgeRow],
    hard_errors: &[String],
    context: ExtractionEvidenceContext<'_>,
) -> Value {
    let mut evidence = extraction_evidence_json(result, pages, hard_errors, context);
    let mut omissions = Vec::new();
    if serde_json::to_vec(&evidence)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
        > MAX_EVIDENCE_JSON_BYTES
    {
        omissions.push("line_provenance");
        if let Some(object) = evidence.as_object_mut() {
            object.insert("line_provenance".to_string(), json!([]));
            object.insert("line_provenance_truncated".to_string(), json!(true));
        }
    }
    if serde_json::to_vec(&evidence)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
        > MAX_EVIDENCE_JSON_BYTES
    {
        omissions.push("check_details");
        if let Some(checks) = evidence.get_mut("checks").and_then(Value::as_array_mut) {
            for check in checks {
                if let Some(object) = check.as_object_mut() {
                    object.insert("detail".to_string(), Value::Null);
                }
            }
        }
    }
    if serde_json::to_vec(&evidence)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
        > MAX_EVIDENCE_JSON_BYTES
    {
        omissions.push("checks_after_100");
        if let Some(checks) = evidence.get_mut("checks").and_then(Value::as_array_mut) {
            checks.truncate(100);
        }
    }
    if serde_json::to_vec(&evidence)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX)
        > MAX_EVIDENCE_JSON_BYTES
    {
        omissions.push("reasons_after_100");
        if let Some(reasons) = evidence.get_mut("reasons").and_then(Value::as_array_mut) {
            reasons.truncate(100);
        }
    }
    if let Some(object) = evidence.as_object_mut() {
        object.insert("bounded_omissions".to_string(), json!(omissions));
    }
    evidence
}

fn extraction_evidence_json(
    result: &StatementExtraction,
    pages: &[ExtractionPageBridgeRow],
    hard_errors: &[String],
    context: ExtractionEvidenceContext<'_>,
) -> Value {
    let truncated = result.lines.len() > MAX_LINE_PROVENANCE;
    let line_provenance: Vec<Value> = result
        .lines
        .iter()
        .take(MAX_LINE_PROVENANCE)
        .enumerate()
        .map(|(index, line)| {
            json!({
                "line_index": index,
                "page": line.page,
                "bbox": line.bbox,
                "confidence": line.confidence,
                "flags": line.flags,
                "amount_sha256": hex::encode(Sha256::digest(line.amount.as_bytes())),
                "description_sha256": hex::encode(Sha256::digest(line.description.as_bytes())),
                "reference_sha256": line.reference.as_ref().map(|reference| hex::encode(Sha256::digest(reference.as_bytes()))),
            })
        })
        .collect();
    json!({
        "schema_version": EXTRACTION_EVIDENCE_SCHEMA_VERSION,
        "status": result.status,
        "confidence": result.confidence,
        "classification": result.classification,
        "account": {
            "institution_name": result.account.institution_name.as_deref().map(cap_text),
            "account_name": result.account.account_name.as_deref().map(cap_text),
            "account_mask_last4": result.account.account_mask_last4,
            "currency_code": result.account.currency_code,
            "financial_account_id": result.account.financial_account_id,
            "financial_account_name": result.account.financial_account_name.as_deref().map(cap_text),
        },
        "period": result.period,
        "balances": result.balances,
        "model": result.model,
        "extraction_row_model": context.extraction_row_model,
        "extraction_row_source": context.extraction_row_source,
        "source": result.source,
        "extraction_row_prompt_version": context.extraction_row_prompt_version,
        "prompt_version": result.prompt_version,
        "semantic_input_mode": context.semantic_input_mode,
        "text_normalization": {
            "version": EXTRACTION_TEXT_NORMALIZER_VERSION,
            "transform": "nfkc_lowercase_control_to_space_collapse_whitespace",
        },
        "evidence_normalization": {
            "coordinate_space": "final_normalized_page_1000",
            "normalization_version": 1,
        },
        "pages": pages.iter().map(|page| json!({
            "page_index": page.page_index,
            "width": page.width,
            "height": page.height,
            "status": page.status,
            "has_png": page.png.as_ref().is_some_and(|png| !png.is_empty()),
            "png_sha256": page.png.as_ref().map(|png| hex::encode(Sha256::digest(png))),
            "has_page_result": page.result.is_some(),
            "model": page.model,
        })).collect::<Vec<_>>(),
        "result_pages": result.pages,
        "result_sha256": context.result_sha256,
        "checks": result.checks.iter().map(|check| json!({
            "name": cap_text(&check.name),
            "passed": check.passed,
            "severity": check.severity,
            "detail": check.detail.as_deref().map(cap_text),
        })).collect::<Vec<_>>(),
        "reasons": result.reasons.iter().map(|reason| cap_text(reason)).collect::<Vec<_>>(),
        "line_count": result.lines.len(),
        "line_identity_algorithm": LINE_IDENTITY_ALGORITHM,
        "line_identity_chain_sha256": context.line_identity_chain_sha256.as_deref(),
        "line_provenance": line_provenance,
        "line_provenance_truncated": truncated,
        "hard_validation_errors": hard_errors,
        "omitted": if truncated {
            json!(["provider_prompts", "provider_replies", "secrets", "line_provenance_after_500"])
        } else {
            json!(["provider_prompts", "provider_replies", "secrets"])
        },
        "redaction_limits": {
            "text_field_max_chars": MAX_TEXT_CHARS,
            "line_provenance_max_entries": MAX_LINE_PROVENANCE,
        },
    })
}

fn normalize_extraction_text(raw: &str) -> String {
    raw.nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .nfkc()
        .map(|character| if character.is_control() { ' ' } else { character })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn malformed_normalized_payload_hash(
    result_json: &Value,
    file_sha256: &str,
    row_prompt_version: Option<&str>,
) -> String {
    let manifest = json!({
        "schema_version": "books.ingestion.extraction_bridge_payload.v1",
        "file_sha256": file_sha256,
        "extraction_row_prompt_version": row_prompt_version,
        "text_normalization_version": EXTRACTION_TEXT_NORMALIZER_VERSION,
        "malformed_result_json": result_json,
    });
    hex::encode(Sha256::digest(serde_json::to_vec(&manifest).unwrap_or_default()))
}

fn normalized_payload_hash(
    result: &StatementExtraction,
    file_sha256: &str,
    row_prompt_version: Option<&str>,
) -> String {
    // Only immutable extraction identity is replay-safe: rendered page byte rows are transient
    // evidence and may be purged after the retained ingestion artifacts are written.
    let manifest = json!({
        "schema_version": "books.ingestion.extraction_bridge_payload.v1",
        "file_sha256": file_sha256,
        "extraction_row_prompt_version": row_prompt_version,
        "text_normalization_version": EXTRACTION_TEXT_NORMALIZER_VERSION,
        "result": result,
    });
    hex::encode(Sha256::digest(serde_json::to_vec(&manifest).unwrap_or_default()))
}

fn money_fractional_digits(raw: &str) -> Option<usize> {
    let (digits, _) = money_digits(raw)?;
    Some(digits.split_once('.').map_or(0, |(_, fraction)| fraction.len()))
}

fn extraction_source_key(extraction_id: Uuid) -> String {
    format!("statement-extraction:{extraction_id}")
}

fn extraction_idempotency_key(extraction_id: Uuid) -> String {
    format!("normalize-statement-extraction:{extraction_id}")
}

fn cap_text(value: &str) -> String {
    value.chars().take(MAX_TEXT_CHARS).collect()
}
