//! Reads statement images through the workspace's vision model and stores the
//! validated [`StatementExtraction`]. Upload wiring lives in the smart-upload handler.

pub mod benchmark;
pub mod extraction;
pub mod pdf;

use std::io::Cursor;
use std::time::Duration;

use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use laravel::db::{self, Json};
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::time::civil::Date;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use self::extraction::{
    AccountCandidate, ExtractionPage, ExtractionStatus, PROMPT_VERSION, PageInput, PageReading, StatementExtraction,
    TextLineEvidence, assemble_with_text_lines,
};
use self::pdf::{PdfText, normalized_bbox, read_text_layer};
use crate::accounting::reconciliation::FinancialAccountService;
use crate::ai::{Ai, AiError, AiRequest, AiTask, AiTaskName, model_labels};
use crate::events::{StatementExtractionUpdated, now_iso8601};
pub mod bridge;

use crate::jobs::{ExtractStatementJob, NormalizeStatementExtractionJob};
use crate::migration::write_authority::assert_operational_write_allowed;
use crate::models::{AiCapability, WorkspaceRole};
use crate::tenancy::{with_admin_context, with_workspace_context};

pub const STATEMENT_EXTRACTION: AiTask = AiTask {
    name: AiTaskName::StatementExtraction,
    capability: AiCapability::Vision,
};
pub const MAX_IMAGE_BYTES: usize = 15 * 1024 * 1024;
const MAX_SOURCE_PIXELS: u32 = 12_000;
const MAX_PICTURE_PIXELS: u64 = 60_000_000;
const MAX_DECODE_ALLOC: u64 = 512 * 1024 * 1024;
const MAX_DECODED_BYTES: u64 = 200 * 1024 * 1024;
const MAX_EDGE: u32 = 2000;
const DECODE_WAIT: Duration = Duration::from_secs(5);
const MAX_CONCURRENT_DECODES: usize = 2;
// Dense statements can legitimately take most of a minute to emit thousands of structured
// tokens. `send` also caps the whole provider call at twice this value, including its retries.
const PAGE_TIMEOUT: Duration = Duration::from_secs(120);

const SYSTEM_PROMPT: &str = "You read one page of a document for an accounting app. \
First decide what the document is from what is visible on the page, never from its file name. \
Only bank and credit card statements issued by a bank count as statements: a screenshot of an app, \
a dashboard, a benchmark, a chart, a spreadsheet, an invoice or a receipt is not a statement even if \
it shows bank names, account numbers or amounts. statement_score is your probability (0 to 1) that \
the page is part of a real bank or card statement. Copy values exactly as printed: dates as YYYY-MM-DD, \
money as plain decimal strings with a leading minus for withdrawals, debits and charges and no sign for \
deposits and credits; never compute or guess values, use null when a value is not printed on this page. \
account_mask_last4 is the last four digits of the account or card number. For every transaction row \
give bbox as [ymin, xmin, ymax, xmax] on a 0-1000 scale of the page, tightly covering that row only. \
List rows in printed order. If the page is not a statement return an empty lines array.";

static DECODE_SLOTS: Semaphore = Semaphore::const_new(MAX_CONCURRENT_DECODES);

#[derive(Debug, Clone)]
pub struct NormalizedImage {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Decodes an uploaded image under decompression limits, applies its EXIF
/// orientation, downsizes it and re-encodes it as PNG, which drops metadata.
pub fn normalize_image(bytes: &[u8]) -> laravel::Result<NormalizedImage> {
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(laravel::Error::msg("Statement images must be 15 MB or smaller"));
    }
    let unreadable = |_| laravel::Error::msg("The file isn't a readable PNG or JPEG image");
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| laravel::Error::msg("The file isn't a readable PNG or JPEG image"))?;
    if !matches!(reader.format(), Some(ImageFormat::Png | ImageFormat::Jpeg)) {
        return Err(laravel::Error::msg("Statement images must be PNG or JPEG"));
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_PIXELS);
    limits.max_image_height = Some(MAX_SOURCE_PIXELS);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(unreadable)?;
    // The decoder's own limits don't count the picture it hands back.
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > MAX_PICTURE_PIXELS || decoder.total_bytes() > MAX_DECODED_BYTES {
        return Err(laravel::Error::msg(
            "The picture has too many pixels to read; upload a smaller one",
        ));
    }
    let orientation = decoder.orientation().map_err(unreadable)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    image.apply_orientation(orientation);
    if image.width().max(image.height()) > MAX_EDGE {
        image = image.resize(MAX_EDGE, MAX_EDGE, FilterType::Triangle);
    }
    let mut png = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(|_| laravel::Error::msg("Couldn't prepare the statement image"))?;
    Ok(NormalizedImage {
        png,
        width: image.width(),
        height: image.height(),
    })
}

pub fn page_schema() -> Value {
    let text = json!({ "type": ["string", "null"] });
    json!({
        "type": "object",
        "properties": {
            "document_type": {
                "type": "string",
                "enum": ["bank_statement", "credit_card_statement", "screenshot", "table_or_chart", "invoice", "receipt", "other"]
            },
            "is_statement": { "type": "boolean" },
            "statement_score": { "type": "number" },
            "institution_name": text,
            "account_name": text,
            "account_mask_last4": text,
            "currency_code": text,
            "period_start": text,
            "period_end": text,
            "opening_balance": text,
            "closing_balance": text,
            "total_credits": text,
            "total_debits": text,
            "lines": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "transaction_date": text,
                        "description": text,
                        "reference": text,
                        "amount": text,
                        "running_balance": text,
                        "confidence": { "type": ["number", "null"] },
                        "bbox": { "type": ["array", "null"], "items": { "type": "integer" } }
                    },
                    "required": ["transaction_date", "description", "reference", "amount", "running_balance", "confidence", "bbox"],
                    "additionalProperties": false
                }
            }
        },
        "required": [
            "document_type", "is_statement", "statement_score", "institution_name", "account_name",
            "account_mask_last4", "currency_code", "period_start", "period_end", "opening_balance",
            "closing_balance", "total_credits", "total_debits", "lines"
        ],
        "additionalProperties": false
    })
}

pub(crate) fn page_request(page: &NormalizedImage, index: i32, page_count: i32) -> AiRequest {
    AiRequest::new(SYSTEM_PROMPT)
        .text(format!("Page {} of {page_count}.", index + 1))
        .image("image/png", page.png.clone())
        .schema("statement_page", page_schema())
        .max_tokens(8000)
        .timeout(PAGE_TIMEOUT)
}

fn pdf_text_evidence(text: PdfText) -> Vec<TextLineEvidence> {
    text.pages
        .into_iter()
        .flat_map(|page| {
            let index = page.index;
            let width = page.width_points;
            let height = page.height_points;
            page.lines.into_iter().filter_map(move |line| {
                normalized_bbox(line.bbox_points, width, height).map(|bbox| TextLineEvidence {
                    page: index,
                    bbox,
                    text: line.text,
                })
            })
        })
        .collect()
}

#[derive(db::FromRow)]
struct PageRow {
    page_index: i32,
    png: Option<Vec<u8>>,
    width: i32,
    height: i32,
    status: String,
    result: Option<Json<PageReading>>,
    model: Option<String>,
}

fn consistent_completed_page_model(pages: &[PageRow]) -> Option<String> {
    let mut models = pages
        .iter()
        .filter(|page| page.status == "completed")
        .map(|page| page.model.as_deref());
    let first = models.next()??;
    if models.all(|model| model == Some(first)) {
        Some(first.to_string())
    } else {
        None
    }
}

fn first_page_rejected(pages: &[PageRow]) -> bool {
    pages
        .first()
        .and_then(|page| page.result.as_ref())
        .is_some_and(|Json(reading)| !reading.is_statement)
}

#[derive(db::FromRow)]
struct ExtractionRow {
    status: String,
    page_count: i32,
    uploaded_by: Option<i64>,
    content_type: String,
    file_data: Option<Vec<u8>>,
    result: Option<Json<StatementExtraction>>,
}

#[derive(db::FromRow)]
struct ClosingRow {
    financial_account_id: Uuid,
    statement_end_date: Date,
    statement_ending_balance: Decimal,
}

#[derive(Debug, thiserror::Error)]
#[error("transient AI provider error: {0}")]
struct TransientProviderError(AiError);

fn retryable_provider_error(error: &AiError) -> bool {
    matches!(error, AiError::Timeout | AiError::Unreachable | AiError::RateLimited)
        || matches!(error, AiError::Provider(status) if *status >= 500)
}

pub struct StatementReading;

pub struct StatementExtractionStart {
    pub extraction_id: Uuid,
    pub reused: bool,
}

/// Decodes an uploaded picture away from the request threads, a few at a time.
async fn decode_in_turn(bytes: Vec<u8>) -> laravel::Result<NormalizedImage> {
    let Ok(Ok(slot)) = tokio::time::timeout(DECODE_WAIT, DECODE_SLOTS.acquire()).await else {
        return Err(laravel::Error::msg(
            "Picture preparation is busy; retry the upload in a few seconds",
        ));
    };
    // The decode keeps its slot until it ends, also when the request is gone before that.
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        normalize_image(&bytes)
    })
    .await?
}

impl StatementReading {
    /// Prepares an uploaded picture for a read. Returns `None`, without decoding it, when the
    /// workspace has no vision model.
    pub async fn prepare_image(workspace_id: Uuid, bytes: Vec<u8>) -> laravel::Result<Option<NormalizedImage>> {
        if !Ai::for_workspace(workspace_id, None)
            .has_candidate(STATEMENT_EXTRACTION)
            .await?
        {
            return Ok(None);
        }
        decode_in_turn(bytes).await.map(Some)
    }

    /// Stores the uploaded pages and queues the read. Returns `None` when the
    /// workspace has no vision model, so callers keep the manual flow.
    pub async fn start(
        workspace_id: Uuid,
        user_id: i64,
        filename: &str,
        content_type: &str,
        pages: Vec<NormalizedImage>,
    ) -> laravel::Result<Option<Uuid>> {
        Self::start_with_file(workspace_id, user_id, filename, content_type, pages, None).await
    }

    /// Same as [`Self::start`], while retaining the original document for a later commit.
    pub async fn start_with_file(
        workspace_id: Uuid,
        user_id: i64,
        filename: &str,
        content_type: &str,
        pages: Vec<NormalizedImage>,
        file_data: Option<Vec<u8>>,
    ) -> laravel::Result<Option<Uuid>> {
        Self::start_with_file_outcome(workspace_id, user_id, filename, content_type, pages, file_data, false)
            .await
            .map(|outcome| outcome.map(|outcome| outcome.extraction_id))
    }

    /// Same as [`Self::start_with_file`], while reporting byte-identical reuse and
    /// optionally forcing a fresh read of the same original document.
    pub async fn start_with_file_outcome(
        workspace_id: Uuid,
        user_id: i64,
        filename: &str,
        content_type: &str,
        pages: Vec<NormalizedImage>,
        file_data: Option<Vec<u8>>,
        force_re_read: bool,
    ) -> laravel::Result<Option<StatementExtractionStart>> {
        if pages.is_empty()
            || !Ai::for_workspace(workspace_id, None)
                .has_candidate(STATEMENT_EXTRACTION)
                .await?
        {
            return Ok(None);
        }
        let file_sha256 = if let Some(bytes) = file_data.as_ref() {
            hex::encode(Sha256::digest(bytes))
        } else {
            let mut hasher = Sha256::new();
            for page in &pages {
                hasher.update(&page.png);
            }
            hex::encode(hasher.finalize())
        };

        let models = with_admin_context(async move || {
            model_labels(workspace_id, STATEMENT_EXTRACTION.name, STATEMENT_EXTRACTION.capability).await
        })
        .await?
        .unwrap_or_default();

        let id = str::uuid();
        let filename = filename.to_string();
        let content_type = content_type.to_string();
        let page_count = pages.len() as i32;
        let prompt_version = PROMPT_VERSION;
        let initial_result = Json(StatementExtraction::processing(
            pages
                .iter()
                .enumerate()
                .map(|(index, page)| ExtractionPage {
                    index: index as i32,
                    width: page.width as i32,
                    height: page.height as i32,
                    read: false,
                })
                .collect(),
        ));
        let reused = with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
            assert_operational_write_allowed(workspace_id).await?;
            // Uploads of the same file take turns, so the second one finds the read that the first one starts.
            let lock_key = format!("statement-upload:{workspace_id}:{file_sha256}");
            db::query!("SELECT pg_advisory_xact_lock(hashtextextended({lock_key}, 0))")
                .statement()
                .await?;
            if !force_re_read
                && let Some(reused_id) = Self::reusable_read(workspace_id, &file_sha256).await?
            {
                if let Some(bytes) = file_data {
                    db::query!(
                        "UPDATE statement_extractions
                         SET file_data = {bytes}, updated_at = now()
                         WHERE workspace_id = {workspace_id} AND id = {reused_id} AND file_data IS NULL"
                    )
                    .update()
                    .await?;
                }
                Self::store_missing_pages(workspace_id, reused_id, pages).await?;
                return Ok(Some(reused_id));
            }
            db::query!(
                "INSERT INTO statement_extractions
                     (id, workspace_id, uploaded_by, file_sha256, filename, content_type, file_data, page_count, prompt_version, result)
                 VALUES ({id}, {workspace_id}, {user_id}, {file_sha256}, {filename}, {content_type}, {file_data}, {page_count}, {prompt_version}, {initial_result})"
            )
            .insert()
            .await?;
            for (index, page) in (0..).zip(pages) {
                Self::insert_page(workspace_id, id, index, page, "pending").await?;
            }
            Self::copy_paid_pages(workspace_id, id, &file_sha256, models, force_re_read).await?;
            Ok(None)
        })
        .await?;
        if let Some(extraction_id) = reused {
            return Ok(Some(StatementExtractionStart {
                extraction_id,
                reused: true,
            }));
        }

        ExtractStatementJob {
            workspace_id,
            extraction_id: id,
        }
        .dispatch()
        .await?;
        Ok(Some(StatementExtractionStart {
            extraction_id: id,
            reused: false,
        }))
    }

    /// Gives a new read the pages that earlier reads of the same file finished before a limit for one day
    /// stopped them, so the new read goes on from the first page that nobody has read. A forced read goes on only
    /// from reads that started after the last finished one: somebody wants that result read again.
    /// An import needs all pages from one model, so the pages are those of the model of `models`, the chain of the
    /// new read, that finished pages last, and most of them when that read has pages of more than one model. The
    /// new read asks only that model. A page whose reply that model cut off stays failed: it would be paid for and
    /// cut off again. The label is compared as in `Ai::chain`, so pages under the old name of a model stay behind.
    async fn copy_paid_pages(
        workspace_id: Uuid,
        extraction_id: Uuid,
        file_sha256: &str,
        models: Vec<String>,
        force_re_read: bool,
    ) -> laravel::Result<()> {
        let prompt_version = PROMPT_VERSION;
        let (day_limits, models) = (Json(AiError::DAY_LIMITS), Json(models));
        db::query!(
            "WITH earlier_pages AS (
                 SELECT earlier.page_index, earlier.status, earlier.result, earlier.model, stopped.created_at AS started_at,
                        COUNT(*) FILTER (WHERE earlier.status = 'completed')
                            OVER (PARTITION BY stopped.id, earlier.model) AS finished
                 FROM statement_extraction_pages earlier
                 INNER JOIN statement_extractions stopped
                     ON stopped.workspace_id = earlier.workspace_id AND stopped.id = earlier.extraction_id
                 WHERE stopped.workspace_id = {workspace_id} AND stopped.file_sha256 = {file_sha256}
                   AND stopped.prompt_version = {prompt_version}
                   AND stopped.status = 'failed' AND {day_limits}::jsonb @> to_jsonb(stopped.error)
                   AND stopped.expires_at > now()
                   AND (earlier.status = 'completed' OR (earlier.status = 'failed' AND earlier.model IS NOT NULL))
                   AND NOT ({force_re_read} AND EXISTS (
                       SELECT 1 FROM statement_extractions finished
                       WHERE finished.workspace_id = {workspace_id} AND finished.file_sha256 = {file_sha256}
                         AND finished.status IN ('completed', 'rejected')
                         AND finished.created_at >= stopped.created_at
                   ))
             ), chosen AS (
                 SELECT chain.model
                 FROM jsonb_array_elements_text({models}::jsonb) WITH ORDINALITY AS chain (model, place)
                 LEFT JOIN earlier_pages ON earlier_pages.model = chain.model AND earlier_pages.status = 'completed'
                 ORDER BY earlier_pages.started_at DESC NULLS LAST, earlier_pages.finished DESC, chain.place
                 LIMIT 1
             )
             UPDATE statement_extraction_pages page
             SET status = paid.status, result = paid.result, model = paid.model, updated_at = now()
             FROM (
                 SELECT DISTINCT ON (earlier_pages.page_index) earlier_pages.*
                 FROM earlier_pages
                 INNER JOIN chosen ON chosen.model = earlier_pages.model
                 ORDER BY earlier_pages.page_index, earlier_pages.status, earlier_pages.started_at DESC
             ) paid
             WHERE page.workspace_id = {workspace_id} AND page.extraction_id = {extraction_id}
               AND page.page_index = paid.page_index"
        )
        .update()
        .await?;
        Ok(())
    }

    /// A finished read whose statement was removed gets its pictures again from the new upload.
    async fn store_missing_pages(
        workspace_id: Uuid,
        extraction_id: Uuid,
        pages: Vec<NormalizedImage>,
    ) -> laravel::Result<()> {
        let has_no_pages: Option<bool> = db::query!(
            "SELECT NOT EXISTS (
                 SELECT 1 FROM statement_extraction_pages page
                 WHERE page.workspace_id = read.workspace_id AND page.extraction_id = read.id
             )
             FROM statement_extractions read
             WHERE read.workspace_id = {workspace_id} AND read.id = {extraction_id} AND read.status = 'completed'
             FOR UPDATE OF read"
        )
        .scalar()
        .await?;
        if has_no_pages == Some(true) {
            for (index, page) in (0..).zip(pages) {
                Self::insert_page(workspace_id, extraction_id, index, page, "completed").await?;
            }
        }
        Ok(())
    }

    async fn insert_page(
        workspace_id: Uuid,
        extraction_id: Uuid,
        page_index: i32,
        page: NormalizedImage,
        status: &str,
    ) -> laravel::Result<()> {
        let id = str::uuid();
        let NormalizedImage { png, width, height } = page;
        let (width, height) = (width as i32, height as i32);
        db::query!(
            "INSERT INTO statement_extraction_pages
                 (id, workspace_id, extraction_id, page_index, png, width, height, status)
             VALUES ({id}, {workspace_id}, {extraction_id}, {page_index}, {png}, {width}, {height}, {status})"
        )
        .insert()
        .await?;
        Ok(())
    }

    /// An unfinished read is reused for one hour; after that a new upload starts a new read.
    /// A finished read without lines is reused only when there is no other.
    async fn reusable_read(workspace_id: Uuid, file_sha256: &str) -> laravel::Result<Option<Uuid>> {
        let prompt_version = PROMPT_VERSION;
        db::query!(
            "SELECT id FROM statement_extractions
             WHERE workspace_id = {workspace_id} AND file_sha256 = {file_sha256}
               AND prompt_version = {prompt_version}
               AND (status = 'completed' OR (status = 'processing' AND created_at > now() - interval '1 hour'))
               AND expires_at > now()
             ORDER BY (status = 'completed' AND COALESCE(result -> 'lines', '[]'::jsonb) = '[]'::jsonb), created_at DESC
             LIMIT 1"
        )
        .scalar()
        .await
    }

    /// Reads every pending page, then validates and stores the result. Pages
    /// already read are skipped, so a retried job resumes where it stopped.
    pub async fn run(workspace_id: Uuid, extraction_id: Uuid) -> laravel::Result<StatementExtraction> {
        let Some(extraction) = Self::load(workspace_id, extraction_id).await? else {
            return Err(laravel::Error::msg("Statement extraction not found"));
        };
        if extraction.status != ExtractionStatus::Processing.as_str()
            && let Some(Json(result)) = extraction.result
        {
            return Ok(result);
        }
        let mut pages = Self::pages(workspace_id, extraction_id).await?;
        let mut model_so_far = pages
            .iter()
            .find(|page| page.status == "completed")
            .and_then(|page| page.model.clone());
        let mut day_limit: Option<AiError> = None;

        let already_rejected = first_page_rejected(&pages);
        // Whether the next answer replaces the pages that another model finished.
        let mut starts_again = false;
        let mut started_again = false;
        let mut next = 0;
        while !already_rejected && next < pages.len() {
            let page = &mut pages[next];
            next += 1;
            if page.status != "pending" {
                continue;
            }
            let image = NormalizedImage {
                png: page.png.clone().unwrap_or_default(),
                width: page.width as u32,
                height: page.height as u32,
            };
            let request = page_request(&image, page.page_index, extraction.page_count);
            let ai = Ai::for_workspace(workspace_id, extraction.uploaded_by).staying_with(model_so_far.clone());
            match ai.json::<PageReading>(STATEMENT_EXTRACTION, &request).await? {
                Ok(outcome) => {
                    if std::mem::take(&mut starts_again) {
                        Self::replace_with_unread_pages(workspace_id, extraction_id).await?;
                        day_limit = None;
                    }
                    let outcome_model = outcome.model_label;
                    let not_statement = !outcome.value.is_statement;
                    Self::store_page(
                        workspace_id,
                        extraction_id,
                        page.page_index,
                        "completed",
                        Some(&outcome.value),
                        Some(&outcome_model),
                    )
                    .await?;
                    page.status = "completed".to_string();
                    page.result = Some(Json(outcome.value));
                    model_so_far.get_or_insert_with(|| outcome_model.clone());
                    page.model = Some(outcome_model);
                    if page.page_index == 0 && not_statement {
                        break;
                    }
                }
                Err(error) if retryable_provider_error(&error) => {
                    return Err(laravel::Error::new(500, TransientProviderError(error)));
                }
                // Decided: a statement read stays with the model of its finished pages while that model only has to
                // wait for the next day, because an import needs all pages from one model. When one request is more
                // than a whole day, or the budget of the month is used up, waiting for the next day does not help,
                // so the read starts again from the first page with the next model that fits. The price: the
                // finished pages are read and paid for again. The same when the chain no longer has that model.
                Err(
                    AiError::OverDailyLimit | AiError::OverServerLimit | AiError::Budget | AiError::Unconfigured(_),
                ) if model_so_far.is_some() && !started_again => {
                    model_so_far = None;
                    starts_again = true;
                    started_again = true;
                    next = 0;
                    for page in &mut pages {
                        page.status = "pending".to_string();
                        page.result = None;
                        page.model = None;
                    }
                }
                // The page stays unread. A read that starts later takes over the finished pages and reads this one.
                Err(error) if error.is_day_limit() || ai.day_limit().is_some() => {
                    day_limit.get_or_insert_with(|| ai.day_limit().cloned().unwrap_or(error));
                    if starts_again {
                        break;
                    }
                }
                Err(
                    error @ (AiError::Unconfigured(_)
                    | AiError::TurnedOff
                    | AiError::Budget
                    | AiError::RequestCap
                    | AiError::NoPrice
                    | AiError::Auth
                    | AiError::KeyUnreadable),
                ) => {
                    if day_limit.is_some() {
                        break;
                    }
                    let failed = StatementExtraction::failed(format!("{error}. Enter the statement details manually."));
                    Self::finish(workspace_id, extraction_id, &failed, Some(error.class())).await?;
                    return Ok(failed);
                }
                Err(error) => {
                    if std::mem::take(&mut starts_again) {
                        Self::replace_with_unread_pages(workspace_id, extraction_id).await?;
                        day_limit = None;
                    }
                    let cut_off_by = ai.cut_off_model().filter(|_| error == AiError::Truncated);
                    Self::store_page(workspace_id, extraction_id, page.page_index, "failed", None, cut_off_by).await?;
                    page.status = format!("failed:{}", error.class());
                }
            }
        }

        if let Some(error) = day_limit {
            let failed = StatementExtraction::failed(format!("{error}. Enter the statement details manually."));
            Self::finish(workspace_id, extraction_id, &failed, Some(error.class())).await?;
            return Ok(failed);
        }

        let completed_page_model = consistent_completed_page_model(&pages);
        let rejected = first_page_rejected(&pages);
        let inputs: Vec<PageInput> = pages
            .into_iter()
            .filter(|page| !rejected || page.page_index == 0)
            .map(|page| PageInput {
                index: page.page_index,
                width: page.width,
                height: page.height,
                reading: page.result.map(|Json(reading)| reading),
            })
            .collect();

        let text_lines = if extraction.content_type == "application/pdf" {
            match extraction.file_data.as_deref() {
                Some(bytes) => match read_text_layer(bytes).await {
                    Ok(text) => pdf_text_evidence(text),
                    // The text layer only adds evidence to pages that are already read and paid for.
                    Err(error) => {
                        tracing::warn!(%extraction_id, %error, "statement text layer could not be read");
                        Vec::new()
                    }
                },
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };

        let accounts = with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            FinancialAccountService::list(workspace_id).await
        })
        .await?;
        let closings = Self::completed_closings(workspace_id).await?;
        let previous_closing = |account_id: Uuid, start: Date| {
            closings
                .iter()
                .find(|closing| closing.financial_account_id == account_id && closing.statement_end_date <= start)
                .map(|closing| closing.statement_ending_balance.clone())
        };
        let accounts: Vec<AccountCandidate> = accounts.iter().map(AccountCandidate::from).collect();
        let mut result = assemble_with_text_lines(&inputs, &accounts, previous_closing, &text_lines);
        result.model = completed_page_model;
        Self::finish(workspace_id, extraction_id, &result, None).await?;
        Ok(result)
    }

    /// Removes expired transient artifacts. Uncommitted noncompleted extractions are deleted;
    /// committed or fully bridged rows remain for metadata provenance while their heavyweight
    /// bytes are removed only after no unresolved bridge needs them. Impossible completed rows
    /// with unsupported content keep metadata but lose heavyweight bytes because they can never
    /// enter the supported bridge recovery lane. A read that a limit for one day stopped is kept longer for its
    /// page results, but its file and pictures go after 24 hours.
    pub async fn purge_expired() -> laravel::Result<()> {
        with_admin_context(|| async {
            let day_limits = Json(AiError::DAY_LIMITS);
            db::query!(
                "UPDATE statement_extraction_pages page
                 SET png = NULL, updated_at = now()
                 FROM statement_extractions stopped
                 WHERE stopped.workspace_id = page.workspace_id AND stopped.id = page.extraction_id
                   AND stopped.status = 'failed' AND {day_limits}::jsonb @> to_jsonb(stopped.error)
                   AND stopped.created_at <= now() - interval '24 hours'
                   AND page.png IS NOT NULL"
            )
            .update()
            .await?;
            let day_limits = Json(AiError::DAY_LIMITS);
            db::query!(
                "UPDATE statement_extractions
                 SET file_data = NULL, updated_at = now()
                 WHERE status = 'failed' AND {day_limits}::jsonb @> to_jsonb(error)
                   AND created_at <= now() - interval '24 hours'
                   AND file_data IS NOT NULL"
            )
            .update()
            .await?;
            db::query!(
                "DELETE FROM statement_extraction_pages
                 WHERE (workspace_id, extraction_id) IN (
                     SELECT workspace_id, id FROM statement_extractions e
                     WHERE expires_at <= now()
                       AND (
                           (
                               (
                                   reconciliation_id IS NOT NULL
                                   OR EXISTS (
                                       SELECT 1 FROM ingestion_envelopes i
                                       WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                                   )
                               )
                               AND NOT EXISTS (
                                   SELECT 1 FROM ingestion_envelopes i
                                   WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                                     AND i.ingestion_state IN ('received', 'normalizing', 'failed', 'quarantined')
                               )
                               AND NOT (
                                   e.status = 'completed'
                                   AND lower(e.content_type) IN ('application/pdf', 'image/png', 'image/jpeg')
                                   AND NOT EXISTS (
                                       SELECT 1 FROM ingestion_envelopes i
                                       WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                                   )
                               )
                           )
                           OR (
                               e.status = 'completed'
                               AND lower(e.content_type) NOT IN ('application/pdf', 'image/png', 'image/jpeg')
                               AND NOT EXISTS (
                                   SELECT 1 FROM ingestion_envelopes i
                                   WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                               )
                           )
                       )
                 )"
            )
            .delete()
            .await?;
            db::query!(
                "UPDATE statement_extractions e
                 SET file_data = NULL, updated_at = now()
                 WHERE expires_at <= now() AND file_data IS NOT NULL
                   AND (
                       (
                           (
                               reconciliation_id IS NOT NULL
                               OR EXISTS (
                                   SELECT 1 FROM ingestion_envelopes i
                                   WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                               )
                           )
                           AND NOT EXISTS (
                               SELECT 1 FROM ingestion_envelopes i
                               WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                                 AND i.ingestion_state IN ('received', 'normalizing', 'failed', 'quarantined')
                           )
                           AND NOT (
                               e.status = 'completed'
                               AND lower(e.content_type) IN ('application/pdf', 'image/png', 'image/jpeg')
                               AND NOT EXISTS (
                                   SELECT 1 FROM ingestion_envelopes i
                                   WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                               )
                           )
                       )
                       OR (
                           e.status = 'completed'
                           AND lower(e.content_type) NOT IN ('application/pdf', 'image/png', 'image/jpeg')
                           AND NOT EXISTS (
                               SELECT 1 FROM ingestion_envelopes i
                               WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                           )
                       )
                   )"
            )
            .update()
            .await?;
            db::query!(
                "DELETE FROM statement_extractions e
                 WHERE expires_at <= now() AND reconciliation_id IS NULL
                   AND status <> 'completed'
                   AND NOT EXISTS (
                       SELECT 1 FROM ingestion_envelopes i
                       WHERE i.workspace_id = e.workspace_id AND i.source_extraction_id = e.id
                   )"
            )
            .delete()
            .await?;
            Ok(())
        })
        .await
    }

    /// Marks an extraction the job gave up on as failed, so the upload falls
    /// back to the manual flow and a re-upload starts a fresh read.
    pub async fn abandon(workspace_id: Uuid, extraction_id: Uuid, error: &laravel::Error) -> laravel::Result<()> {
        let still_processing = Self::load(workspace_id, extraction_id)
            .await?
            .is_some_and(|row| row.status == ExtractionStatus::Processing.as_str());
        if !still_processing {
            return Ok(());
        }
        tracing::warn!(%extraction_id, %error, "statement extraction failed");
        let transient = error.downcast_ref::<TransientProviderError>().map(|error| &error.0);
        let (reason, error_class) = match transient {
            Some(AiError::Timeout) => (
                "The vision provider timed out before the statement could be read. Retry the upload, or enter the statement details manually."
                    .to_string(),
                "timeout",
            ),
            Some(AiError::RateLimited) => (
                "The vision provider is rate-limited. Retry the upload, or enter the statement details manually.".to_string(),
                "rate_limited",
            ),
            Some(_) => (
                "The vision provider was unavailable before the statement could be read. Retry the upload, or enter the statement details manually."
                    .to_string(),
                "provider_unavailable",
            ),
            None => (
                "The statement couldn't be read. Enter the statement details manually.".to_string(),
                "job_failed",
            ),
        };
        let failed = StatementExtraction::failed(reason);
        Self::finish(workspace_id, extraction_id, &failed, Some(error_class)).await
    }

    pub async fn find(
        workspace_id: Uuid,
        extraction_id: Uuid,
    ) -> laravel::Result<Option<(ExtractionStatus, Option<StatementExtraction>)>> {
        let Some(row) = Self::load(workspace_id, extraction_id).await? else {
            return Ok(None);
        };
        let status = match row.status.as_str() {
            "completed" => ExtractionStatus::Completed,
            "rejected" => ExtractionStatus::Rejected,
            "failed" => ExtractionStatus::Failed,
            _ => ExtractionStatus::Processing,
        };
        Ok(Some((status, row.result.map(|Json(result)| result))))
    }

    async fn load(workspace_id: Uuid, extraction_id: Uuid) -> laravel::Result<Option<ExtractionRow>> {
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            db::query!(
                "SELECT status, page_count, uploaded_by, content_type, file_data, result
                 FROM statement_extractions
                 WHERE workspace_id = {workspace_id} AND id = {extraction_id}"
            )
            .select_one_as()
            .await
        })
        .await
    }

    async fn pages(workspace_id: Uuid, extraction_id: Uuid) -> laravel::Result<Vec<PageRow>> {
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            db::query!(
                "SELECT page_index, png, width, height, status, result, model
                 FROM statement_extraction_pages
                 WHERE workspace_id = {workspace_id} AND extraction_id = {extraction_id}
                 ORDER BY page_index ASC"
            )
            .select_as()
            .await
        })
        .await
    }

    /// Puts unread pages with the same pictures in the place of the pages of a read. The model of a saved page never
    /// changes, so the pages are new ones.
    async fn replace_with_unread_pages(workspace_id: Uuid, extraction_id: Uuid) -> laravel::Result<()> {
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            let pages: Vec<PageRow> = db::query!(
                "DELETE FROM statement_extraction_pages
                 WHERE workspace_id = {workspace_id} AND extraction_id = {extraction_id}
                 RETURNING page_index, png, width, height, status, result, model"
            )
            .select_as()
            .await?;
            for page in pages {
                let picture = NormalizedImage {
                    png: page.png.unwrap_or_default(),
                    width: page.width as u32,
                    height: page.height as u32,
                };
                Self::insert_page(workspace_id, extraction_id, page.page_index, picture, "pending").await?;
            }
            Ok(())
        })
        .await
    }

    /// The model of a failed page is the one that cut off its reply.
    async fn store_page(
        workspace_id: Uuid,
        extraction_id: Uuid,
        page_index: i32,
        status: &str,
        reading: Option<&PageReading>,
        model: Option<&str>,
    ) -> laravel::Result<()> {
        let status = status.to_string();
        let result = reading.map(|reading| Json(reading.clone()));
        let model = model.map(str::to_string);
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            db::query!(
                "UPDATE statement_extraction_pages
                 SET status = {status}, result = {result}, model = {model}, updated_at = now()
                 WHERE workspace_id = {workspace_id} AND extraction_id = {extraction_id} AND page_index = {page_index}"
            )
            .update()
            .await?;
            Ok(())
        })
        .await
    }

    async fn finish(
        workspace_id: Uuid,
        extraction_id: Uuid,
        result: &StatementExtraction,
        error: Option<&str>,
    ) -> laravel::Result<()> {
        let status = result.status.as_str().to_string();
        let model = result.model.clone();
        // The pages of a read that a limit for one day stopped wait for the next upload of the file.
        let goes_on_later = error.is_some_and(|error| AiError::DAY_LIMITS.contains(&error));
        let error = error.map(str::to_string);
        let stored = Json(result.clone());
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            db::query!(
                "UPDATE statement_extractions
                 SET status = {status}, model = {model}, result = {stored}, error = {error}, updated_at = now(),
                     expires_at = CASE WHEN {goes_on_later} THEN now() + interval '7 days' ELSE expires_at END
                 WHERE workspace_id = {workspace_id} AND id = {extraction_id}"
            )
            .update()
            .await?;
            Ok(())
        })
        .await?;
        StatementExtractionUpdated {
            workspace_id,
            extraction_id,
            status: result.status.as_str().to_string(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;
        if result.status == ExtractionStatus::Completed {
            NormalizeStatementExtractionJob {
                workspace_id,
                extraction_id,
            }
            .dispatch()
            .await?;
        }
        Ok(())
    }

    /// The closing balances of every completed reconciliation, newest first.
    async fn completed_closings(workspace_id: Uuid) -> laravel::Result<Vec<ClosingRow>> {
        with_workspace_context(workspace_id, None, WorkspaceRole::Owner, async move |_ctx| {
            db::query!(
                "SELECT financial_account_id, statement_end_date, statement_ending_balance
                 FROM reconciliations
                 WHERE workspace_id = {workspace_id} AND status = 'completed'
                 ORDER BY statement_end_date DESC, completed_at DESC"
            )
            .select_as()
            .await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_decodes_take_turns() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut picture = Vec::new();
            DynamicImage::new_rgb8(20, 10)
                .write_to(&mut Cursor::new(&mut picture), ImageFormat::Png)
                .unwrap();
            let slots = DECODE_SLOTS
                .acquire_many(MAX_CONCURRENT_DECODES as u32)
                .await
                .expect("every slot");
            let error = decode_in_turn(picture.clone())
                .await
                .expect_err("a picture must wait while every slot is taken");
            assert!(error.to_string().contains("busy"));
            drop(slots);
            let image = decode_in_turn(picture).await.expect("a free slot");
            assert_eq!((image.width, image.height), (20, 10));
            assert_eq!(DECODE_SLOTS.available_permits(), MAX_CONCURRENT_DECODES);
        });
    }
}
