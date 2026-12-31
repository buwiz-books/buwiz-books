use app::accounting::{CreateReconciliationInput, ReconciliationService};
use app::ingestion::compatibility::{CompatibilityMode, CompatibilityService};
use app::ingestion::reconciliation_commit::{StagedReconciliationCommitInput, StagedReconciliationCommitService};
use app::ingestion::uploads::purge_unconfirmed_statements;
use app::ingestion::{CommitState, IngestionActor, IngestionService, ReviewState};
use app::jobs::{ExtractStatementJob, NormalizeStatementExtractionJob};
use app::models::{User, WorkspaceRole, encrypt_api_key, mask_api_key};
use app::statement_reading::extraction::{
    AccountCandidate, Confidence, ExtractionStatus, PROMPT_VERSION, PageInput, PageReading, StatementExtraction,
    TextLineEvidence, assemble, assemble_with_text_lines, parse_money, valid_bbox,
};
use app::statement_reading::{StatementReading, normalize_image};
use app::tenancy::{with_admin_context, with_workspace_context};
use base64::{Engine as _, engine::general_purpose};
use image::{GrayImage, ImageFormat, RgbImage};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::http::client::{self, Request};
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::queue;
use laravel::str::{self, Uuid};
use laravel::testing::{InteractsWithDatabase, MakesHttpRequests};
use laravel::time::civil::Date;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[path = "support/external_database.rs"]
mod external_database;
use external_database::finish_once_waited_for;
use external_database::raw_postgres::PgConnection;

#[path = "support/migration_state.rs"]
mod migration_state;
use migration_state::set_migration_state;

const FAKE_KEY: &str = "sk-test-0123456789abcdefWXYZ";

fn november_page() -> Value {
    json!({
        "document_type": "bank_statement",
        "is_statement": true,
        "statement_score": 0.97,
        "institution_name": "Bank of the Philippine Islands",
        "account_name": "BPI Corporate Checking",
        "account_mask_last4": "4821",
        "currency_code": "PHP",
        "period_start": "2026-11-01",
        "period_end": "2026-11-30",
        "opening_balance": "100,000.00",
        "closing_balance": "103,749.50",
        "total_credits": "5,000.00",
        "total_debits": "1,250.50",
        "lines": [
            line("2026-11-03", "Client deposit", "5000.00", "105000.00", [300, 40, 330, 960]),
            line("2026-11-12", "MERALCO BILLS PAYMENT", "-1250.50", "103749.50", [340, 40, 370, 960]),
        ],
    })
}

fn line(date: &str, description: &str, amount: &str, balance: &str, bbox: [i32; 4]) -> Value {
    json!({
        "transaction_date": date,
        "description": description,
        "reference": null,
        "amount": amount,
        "running_balance": balance,
        "confidence": 0.95,
        "bbox": bbox,
    })
}

/// What a model sees in the benchmark screenshot: reconciliation figures and
/// a bank account name, but no statement.
fn benchmark_screenshot(document_type: &str, is_statement: bool, score: f64) -> Value {
    json!({
        "document_type": document_type,
        "is_statement": is_statement,
        "statement_score": score,
        "institution_name": null,
        "account_name": null,
        "account_mask_last4": null,
        "currency_code": null,
        "period_start": null,
        "period_end": null,
        "opening_balance": null,
        "closing_balance": null,
        "total_credits": null,
        "total_debits": null,
        "lines": [],
    })
}

fn page(index: i32, reading: Value) -> PageInput {
    PageInput {
        index,
        width: 1700,
        height: 2200,
        reading: Some(serde_json::from_value::<PageReading>(reading).unwrap()),
    }
}

fn bpi_account() -> AccountCandidate {
    AccountCandidate {
        id: str::uuid(),
        name: "BPI Corporate Checking".into(),
        account_mask: Some("****4821".into()),
        currency_code: "PHP".into(),
        is_active: true,
    }
}

fn read(pages: &[PageInput], accounts: &[AccountCandidate]) -> StatementExtraction {
    assemble(pages, accounts, |_, _| None)
}

#[test]
fn a_balanced_statement_with_a_matched_account_is_high_confidence() {
    let account = bpi_account();
    let result = read(&[page(0, november_page())], std::slice::from_ref(&account));

    assert_eq!(result.status, ExtractionStatus::Completed);
    assert_eq!(result.confidence, Confidence::High);
    assert_eq!(result.account.financial_account_id, Some(account.id));
    assert_eq!(dec(result.balances.closing.as_deref().unwrap()), dec("103749.50"));
    assert_eq!(result.lines.len(), 2);
    assert_eq!(dec(&result.lines[1].amount), dec("-1250.50"));
    assert_eq!(result.lines[0].bbox, Some([300, 40, 330, 960]));
    assert!(result.checks.iter().all(|check| check.passed), "{:?}", result.checks);
}

#[test]
fn the_benchmark_screenshot_is_rejected_whatever_the_model_claims() {
    let honest = read(
        &[page(0, benchmark_screenshot("screenshot", false, 0.05))],
        &[bpi_account()],
    );
    assert_eq!(honest.status, ExtractionStatus::Rejected);
    assert!(honest.reasons[0].contains("screenshot"));

    let unsure = read(
        &[page(0, benchmark_screenshot("bank_statement", true, 0.4))],
        &[bpi_account()],
    );
    assert_eq!(unsure.status, ExtractionStatus::Rejected);

    // Even a confident "statement" verdict is rejected when nothing on the page is statement-shaped.
    let fooled = read(
        &[page(0, benchmark_screenshot("bank_statement", true, 0.92))],
        &[bpi_account()],
    );
    assert_eq!(fooled.status, ExtractionStatus::Rejected);
    assert!(fooled.lines.is_empty());
    assert_eq!(fooled.account.financial_account_id, None);
}

#[test]
fn a_card_statement_balances_as_the_amount_owed() {
    let mut card = november_page();
    card["document_type"] = json!("credit_card_statement");
    card["opening_balance"] = json!("20,000.00");
    card["closing_balance"] = json!("16,500.00");
    card["total_credits"] = json!("5,000.00");
    card["total_debits"] = json!("1,500.00");
    card["lines"] = json!([
        line(
            "2026-11-03",
            "SHELL MAKATI",
            "-1500.00",
            "21500.00",
            [300, 40, 330, 960]
        ),
        line(
            "2026-11-20",
            "PAYMENT - THANK YOU",
            "5000.00",
            "16500.00",
            [340, 40, 370, 960]
        ),
    ]);
    let result = read(&[page(0, card)], &[bpi_account()]);

    assert!(result.checks.iter().all(|check| check.passed), "{:?}", result.checks);
    assert_eq!(result.confidence, Confidence::High);
}

#[test]
fn ambiguous_text_layer_rows_do_not_snap_or_change_line_values() {
    let mut reading = november_page();
    reading["lines"][0]["bbox"] = json!(null);
    let evidence = [
        TextLineEvidence {
            page: 0,
            bbox: [300, 40, 330, 500],
            text: "2026-11-03 Client deposit 5,000.00".to_string(),
        },
        TextLineEvidence {
            page: 0,
            bbox: [340, 40, 370, 500],
            text: "2026-11-03 Client deposit 5,000.00".to_string(),
        },
    ];
    let result = assemble_with_text_lines(&[page(0, reading)], &[bpi_account()], |_, _| None, &evidence);

    assert_eq!(result.lines[0].bbox, None);
    assert!(result.lines[0].flags.contains(&"bbox_invalid".to_string()));
    assert_eq!(result.lines[0].transaction_date.to_string(), "2026-11-03");
    assert_eq!(result.lines[0].description, "Client deposit");
    assert_eq!(result.lines[0].amount, "5000.00");
}

#[test]
fn an_account_in_another_currency_is_not_matched() {
    let mut account = bpi_account();
    account.currency_code = "USD".into();
    let result = read(&[page(0, november_page())], &[account]);

    assert_eq!(result.account.financial_account_id, None);
    assert_eq!(result.confidence, Confidence::Medium);
}

fn read_currency(printed: &[Option<&str>]) -> StatementExtraction {
    let pages: Vec<PageInput> = (0..)
        .zip(printed)
        .map(|(index, printed)| {
            let mut reading = november_page();
            reading["currency_code"] = json!(printed);
            page(index, reading)
        })
        .collect();
    read(&pages, &[bpi_account()])
}

#[test]
fn a_currency_is_read_from_its_code_or_from_a_sign_that_only_it_has() {
    for (printed, code) in [
        (" php ", "PHP"),
        ("PHP (₱)", "PHP"),
        ("USD $", "USD"),
        ("US$", "USD"),
        ("Php", "PHP"),
        ("TRY", "TRY"),
        ("₱", "PHP"),
        ("€", "EUR"),
    ] {
        let result = read_currency(&[Some(printed)]);
        assert_eq!(result.account.currency_code.as_deref(), Some(code), "{printed}");
        assert!(result.check("currency_code").is_none(), "{printed}");
        assert_eq!(
            result.account.financial_account_id.is_some(),
            code == "PHP",
            "{printed}"
        );
    }
}

#[test]
fn an_unclear_currency_is_left_to_the_person() {
    for printed in [
        "$",
        "AUS$",
        "US Dollar",
        "Philippine Peso",
        "XXX",
        "PHP / USD",
        "€ / ₱",
        "$ / ₱",
        "PHP / $",
        "₱ / USD",
        "USD / £",
        "HK$ / USD",
        "A$ / US$",
        "TRY / USD",
        "Usd / PHP",
        "Philippine Peso / USD",
        "PHP - Philippine Peso",
        "PHP - US Dollar",
        "USD (US Dollar) or Euro",
        "USD (₱)",
        "ALL ACCOUNTS",
    ] {
        let result = read_currency(&[Some(printed)]);
        assert_eq!(result.account.currency_code, None, "{printed}");
        assert_eq!(result.account.financial_account_id, None, "{printed}");
        assert_eq!(result.confidence, Confidence::Medium, "{printed}");
        assert!(result.has_failed_error_check(), "{printed}");
        assert!(
            result
                .reasons
                .iter()
                .any(|reason| reason.contains(&format!("“{printed}”")))
        );
    }
    let nothing_printed = read_currency(&[None]);
    assert!(nothing_printed.check("currency_code").is_none());
}

#[test]
fn the_first_page_that_prints_a_currency_decides() {
    let result = read_currency(&[None, Some("₱"), Some("USD")]);
    assert_eq!(result.account.currency_code.as_deref(), Some("PHP"));

    let result = read_currency(&[Some("$"), Some("PHP")]);
    assert_eq!(result.account.currency_code, None);
    assert!(result.check("currency_code").is_some());
}

#[test]
fn a_balance_that_does_not_add_up_drops_to_medium() {
    let mut reading = november_page();
    reading["closing_balance"] = json!("103,750.50");
    let result = read(&[page(0, reading)], &[bpi_account()]);

    assert_eq!(result.confidence, Confidence::Medium);
    let check = result.check("balance_equation").unwrap();
    assert!(!check.passed);
    assert!(check.detail.as_deref().unwrap().contains("103749.50"));
}

#[test]
fn a_broken_running_balance_flags_the_line() {
    let mut reading = november_page();
    reading["lines"][1]["running_balance"] = json!("103,700.00");
    let result = read(&[page(0, reading)], &[bpi_account()]);

    assert!(!result.check("running_balance").unwrap().passed);
    assert!(result.lines[1].flags.contains(&"running_balance_mismatch".to_string()));
    assert!(result.lines[1].confidence <= 0.5);
}

#[test]
fn bad_boxes_are_dropped_and_flagged() {
    let mut reading = november_page();
    reading["lines"][0]["bbox"] = json!([330, 40, 300, 960]);
    reading["lines"][1]["bbox"] = json!([0, 0, 1200, 960]);
    let result = read(&[page(0, reading)], &[bpi_account()]);

    assert!(result.lines.iter().all(|line| line.bbox.is_none()));
    assert!(
        result
            .lines
            .iter()
            .all(|line| line.flags.contains(&"bbox_invalid".to_string()))
    );
    assert_eq!(result.confidence, Confidence::Low);
    assert_eq!(valid_bbox(&[300, 40, 330, 960]), Some([300, 40, 330, 960]));
    assert_eq!(valid_bbox(&[300, 40, 330]), None);
}

fn november_page_with_a_zero_row() -> Value {
    let mut reading = november_page();
    reading["lines"].as_array_mut().unwrap().insert(
        1,
        line("2026-11-05", "Interest", "0.00", "105000.00", [335, 40, 339, 960]),
    );
    reading
}

#[test]
fn a_row_with_a_zero_amount_is_left_out_with_a_warning() {
    let result = read(&[page(0, november_page_with_a_zero_row())], &[bpi_account()]);

    let descriptions: Vec<&str> = result.lines.iter().map(|line| line.description.as_str()).collect();
    assert_eq!(descriptions, ["Client deposit", "MERALCO BILLS PAYMENT"]);
    let check = result.check("zero_amount_lines").expect("zero amount check");
    assert!(!check.passed);
    assert!(check.detail.as_deref().unwrap().starts_with("1 line(s)"));
    assert!(result.check("lines_readable").unwrap().passed);

    let without = read(&[page(0, november_page())], &[bpi_account()]);
    assert!(without.check("zero_amount_lines").unwrap().passed);
}

#[test]
fn unmatched_accounts_and_unread_pages_stay_below_high() {
    let unmatched = read(&[page(0, november_page())], &[]);
    assert_eq!(unmatched.confidence, Confidence::Medium);
    assert_eq!(unmatched.account.financial_account_id, None);

    let missing = PageInput {
        index: 1,
        width: 1700,
        height: 2200,
        reading: None,
    };
    let partial = read(&[page(0, november_page()), missing], &[bpi_account()]);
    assert_eq!(partial.confidence, Confidence::Medium);
    assert!(!partial.check("pages_complete").unwrap().passed);
}

#[test]
fn an_implausible_period_is_rejected() {
    let mut reading = november_page();
    reading["period_start"] = json!("2026-01-01");
    let result = read(&[page(0, reading)], &[bpi_account()]);
    assert_eq!(result.status, ExtractionStatus::Rejected);
}

#[test]
fn opening_balance_must_continue_the_last_reconciliation() {
    let previous_closing = |_, start: Date| {
        assert_eq!(start.to_string(), "2026-11-01");
        Some(Decimal::from(99_000_i64))
    };
    let result = assemble(&[page(0, november_page())], &[bpi_account()], previous_closing);
    assert!(!result.check("opening_continuity").unwrap().passed);

    let mut without_period = november_page();
    without_period["period_start"] = json!(null);
    let result = assemble(&[page(0, without_period)], &[bpi_account()], previous_closing);
    assert!(result.period.derived_from_lines);
    assert!(result.check("opening_continuity").is_none());
}

#[test]
fn money_is_parsed_exactly() {
    assert_eq!(parse_money("₱954,520.00"), Some(dec("954520")));
    assert_eq!(parse_money("(1,250.50)"), Some(dec("-1250.5")));
    assert_eq!(parse_money("1,250.50 DR"), Some(dec("-1250.5")));
    assert_eq!(parse_money("0.1"), Some(dec("0.1")));
    assert!(parse_money("1.2.3").is_none());
    assert!(parse_money("n/a").is_none());
    assert_eq!(parse_money("₱-1,250.50"), Some(dec("-1250.5")));
    assert_eq!(parse_money("-₱1,250.50"), Some(dec("-1250.5")));
    assert_eq!(parse_money("PHP 1,000.00"), Some(dec("1000")));
    assert_eq!(parse_money("1,250.50 CR"), Some(dec("1250.5")));
    assert_eq!(parse_money("$125.00"), Some(dec("125")));
    assert_eq!(parse_money("US$-125.00"), Some(dec("-125")));
    assert_eq!(parse_money("-125.00 DR"), Some(dec("-125")));
    assert_eq!(parse_money("−$125.00"), Some(dec("-125")));
    assert_eq!(parse_money("–1,250.50"), Some(dec("-1250.5")));
    assert!(parse_money("1e3").is_none());
    assert!(parse_money("12-34").is_none());
    assert!(parse_money("1,000.00 USD").is_none());
}

#[test]
fn commas_in_money_only_group_digits() {
    for (raw, value) in [
        ("1,234", "1234"),
        ("1,234.56", "1234.56"),
        ("1,234,567.89", "1234567.89"),
        ("1,23,456.00", "123456"),
        ("1 234.56", "1234.56"),
    ] {
        assert_eq!(parse_money(raw), Some(dec(value)), "{raw}");
    }
    for raw in [
        "250,00",
        "-250,00",
        "1,23",
        "1.234,56",
        "1 234,56",
        "1,234,56",
        "1,2,345",
        "1234,567",
        "1,234.56,7",
        "1,234,",
    ] {
        assert_eq!(parse_money(raw), None, "{raw}");
    }
}

#[test]
fn a_statement_with_decimal_commas_keeps_no_amount_from_them() {
    let mut reading = november_page();
    reading["opening_balance"] = json!("100.000,00");
    reading["lines"][0]["amount"] = json!("5000,00");
    let result = read(&[page(0, reading)], &[bpi_account()]);

    assert_eq!(result.balances.opening, None);
    assert_eq!(result.lines.len(), 1);
    assert!(!result.check("balance_equation").unwrap().passed);
    assert!(!result.check("lines_readable").unwrap().passed);
}

#[test]
fn a_comma_after_an_amount_in_the_text_layer_still_corroborates_it() {
    let evidence = [
        ([300, 40, 330, 960], "2026-11-03 Client deposit 5,000.00, received"),
        ([340, 40, 370, 960], "2026-11-12 MERALCO BILLS PAYMENT -1,250.50"),
    ]
    .map(|(bbox, text)| TextLineEvidence {
        page: 0,
        bbox,
        text: text.to_string(),
    });
    let result = assemble_with_text_lines(&[page(0, november_page())], &[bpi_account()], |_, _| None, &evidence);

    assert!(result.check("text_layer_evidence").unwrap().passed);
}

fn dec(raw: &str) -> Decimal {
    raw.parse().unwrap()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    RgbImage::new(width, height)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn base64_bytes(raw: &str) -> Vec<u8> {
    general_purpose::STANDARD.decode(raw).unwrap()
}

#[test]
fn images_are_normalized_and_bounded() {
    let normalized = normalize_image(&png(3000, 1500)).unwrap();
    assert_eq!((normalized.width, normalized.height), (2000, 1000));
    assert!(normalize_image(b"not an image").is_err());
    assert!(normalize_image(b"GIF89a....").is_err());
}

/// A PNG that states its size but carries no pixels, so only the size limits can refuse it before the decode does.
fn png_without_pixels(width: u32, height: u32, bit_depth: u8, color_type: u8) -> Vec<u8> {
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend([bit_depth, color_type, 0, 0, 0]);
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in [(b"IHDR", header.as_slice()), (b"IDAT", &[]), (b"IEND", &[])] {
        let chunk = [kind.as_slice(), data].concat();
        bytes.extend((data.len() as u32).to_be_bytes());
        bytes.extend(&chunk);
        bytes.extend(crc32(&chunk).to_be_bytes());
    }
    bytes
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| (crc >> 1) ^ (0xEDB8_8320 * (crc & 1)))
    })
}

#[test]
fn pictures_over_the_pixel_or_memory_limit_are_refused_before_the_decode() {
    const GRAY: u8 = 0;
    const RGBA: u8 = 6;
    for (width, height, bit_depth, color_type, too_large) in [
        (12_000, 12_000, 16, RGBA, true),
        (5_120, 5_121, 16, RGBA, true),
        (5_120, 5_120, 16, RGBA, false),
        (12_000, 5_001, 8, GRAY, true),
        (12_000, 5_000, 8, GRAY, false),
    ] {
        let error = normalize_image(&png_without_pixels(width, height, bit_depth, color_type)).unwrap_err();
        assert_eq!(
            error.to_string().contains("too many pixels"),
            too_large,
            "{width} x {height} at {bit_depth} bits: {error}"
        );
    }

    let mut largest = Vec::new();
    GrayImage::new(12_000, 5_000)
        .write_to(&mut std::io::Cursor::new(&mut largest), ImageFormat::Png)
        .unwrap();
    let normalized = normalize_image(&largest).unwrap();
    assert_eq!((normalized.width, normalized.height), (2000, 833));
}

fn openai_reply(content: &str) -> Value {
    json!({
        "choices": [{ "message": { "role": "assistant", "content": content } }],
        "usage": { "prompt_tokens": 1200, "completion_tokens": 300 },
    })
}

async fn workspace(app: &Application, slug: &str) -> laravel::Result<Uuid> {
    let pw = Password::from("Statements!2026");
    let email = format!("{slug}@example.com");
    let owner: User = create!(User {
        name: "Statement Reader",
        email: &email,
        email_verified_at: laravel::now(),
        password: &pw,
    })
    .await?;
    let resp = app
        .post("/workspaces")
        .acting_as(&owner)
        .json(json!({
            "name": format!("{slug} books"),
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila"
        }))
        .await;
    resp.assert_status(201);
    Ok(resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap())
}

async fn connection(
    ws_id: Uuid,
    kind: &str,
    base_url: Option<&str>,
    supports_json_schema: bool,
) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let encrypted = encrypt_api_key(FAKE_KEY)?;
    let mask = mask_api_key(FAKE_KEY);
    let kind = kind.to_string();
    let base_url = base_url.map(str::to_string);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_connections
                 (id, workspace_id, kind, label, base_url, api_key_encrypted, key_mask, supports_json_schema)
             VALUES ({id}, {ws_id}, {kind}, {kind}, {base_url}, {encrypted}, {mask}, {supports_json_schema})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn model(ws_id: Uuid, connection_id: Uuid, model_id: &str, capabilities: Value) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let model_id = model_id.to_string();
    let capabilities = capabilities.to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_models
                 (id, workspace_id, connection_id, model_id, capabilities, input_price_per_mtok, output_price_per_mtok)
             VALUES ({id}, {ws_id}, {connection_id}, {model_id}, {capabilities}::jsonb, 0.5, 2)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

async fn set_default(ws_id: Uuid, capability: &str, model_ids: &[Uuid]) -> laravel::Result<()> {
    let id = str::uuid();
    let capability = capability.to_string();
    let model_ids = serde_json::to_string(model_ids).unwrap();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO ai_capability_defaults (id, workspace_id, capability, model_ids)
             VALUES ({id}, {ws_id}, {capability}, {model_ids}::jsonb)
             ON CONFLICT (workspace_id, capability) DO UPDATE SET model_ids = EXCLUDED.model_ids"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn reading_a_statement_image_can_use_subq_savant_as_the_vision_model(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-subq-savant").await?;
    let conn = connection(ws_id, "subq", None, true).await?;
    let vision = model(ws_id, conn, "subq-savant-1.4", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let q = queue::fake();
    let http = client::fake()
        .with(
            "api.subq.ai/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();

    let image = normalize_image(&png(800, 1000))?;
    let id = StatementReading::start(ws_id, owner, "synthetic-bpi-statement.png", "image/png", vec![image])
        .await?
        .expect("vision is configured");
    q.assert_pushed::<ExtractStatementJob>();

    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed);
    assert_eq!(result.lines.len(), 2);
    assert_eq!(result.model.as_deref(), Some("subq · subq-savant-1.4"));
    http.assert_sent(|request: &Request| {
        let body = request.data();
        request.url() == "https://api.subq.ai/v1/chat/completions"
            && body["model"] == "subq-savant-1.4"
            && body["max_tokens"] == 8000
            && body.get("max_completion_tokens").is_none()
            && body.get("temperature").is_none()
            && body["response_format"]["json_schema"]["name"] == "statement_page"
    });
    Ok(())
}

#[laravel::test]
async fn reading_a_statement_image_stores_a_validated_extraction(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-vision").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let q = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();

    let image = normalize_image(&png(800, 1000))?;
    let id = StatementReading::start(
        ws_id,
        owner,
        "Screenshot 2026-12-06.png",
        "image/png",
        vec![image.clone()],
    )
    .await?
    .expect("vision is configured");
    q.assert_pushed::<ExtractStatementJob>();

    let again = StatementReading::start(ws_id, owner, "other-name.png", "image/png", vec![image]).await?;
    assert_eq!(again, Some(id), "the same file reuses its extraction");

    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed);
    assert_eq!(
        result.confidence,
        Confidence::Medium,
        "no financial account to match yet"
    );
    assert_eq!(result.lines.len(), 2);
    assert_eq!(result.model.as_deref(), Some("openai · gpt-4.1-mini"));
    q.assert_pushed::<NormalizeStatementExtractionJob>();
    http.assert_sent(|request: &Request| {
        let body = request.data();
        body["response_format"]["json_schema"]["name"] == "statement_page"
            && !body.to_string().contains("Screenshot 2026-12-06")
    });

    let (status, stored) = StatementReading::find(ws_id, id).await?.unwrap();
    assert_eq!(status, ExtractionStatus::Completed);
    assert_eq!(stored.unwrap().lines.len(), 2);

    // A finished extraction is not read again.
    StatementReading::run(ws_id, id).await?;
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn extraction_reuse_requires_the_same_original_file_bytes(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-reuse-identity").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();

    let first = base64_bytes(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAADXRFWHRDb21tZW50AGZpcnN0Qp7m9QAAAABJRU5ErkJggg==",
    );
    let second = base64_bytes(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAADnRFWHRDb21tZW50AHNlY29uZI4XPKUAAAAASUVORK5CYII=",
    );
    assert_ne!(first, second);
    let first_page = normalize_image(&first)?;
    let second_page = normalize_image(&second)?;
    assert_eq!(
        first_page.png, second_page.png,
        "the fixture differs only in original PNG metadata"
    );

    let first_id = StatementReading::start_with_file(
        ws_id,
        owner,
        "first.png",
        "image/png",
        vec![first_page.clone()],
        Some(first.clone()),
    )
    .await?
    .expect("vision is configured");
    let exact_retry = StatementReading::start_with_file(
        ws_id,
        owner,
        "renamed-copy.png",
        "image/png",
        vec![first_page],
        Some(first),
    )
    .await?;
    assert_eq!(
        exact_retry,
        Some(first_id),
        "the exact same original bytes still dedupe"
    );

    let second_id =
        StatementReading::start_with_file(ws_id, owner, "second.png", "image/png", vec![second_page], Some(second))
            .await?
            .expect("vision is configured");
    assert_ne!(
        second_id, first_id,
        "a distinct original file must not inherit another upload's filename, bytes, or extraction"
    );

    Ok(())
}

#[laravel::test]
async fn extraction_reuse_requires_the_current_prompt_version(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-reuse-prompt").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();

    let bytes = base64_bytes(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAADXRFWHRDb21tZW50AGZpcnN0Qp7m9QAAAABJRU5ErkJggg==",
    );
    let page = normalize_image(&bytes)?;
    let first_id = StatementReading::start_with_file(
        ws_id,
        owner,
        "first.png",
        "image/png",
        vec![page.clone()],
        Some(bytes.clone()),
    )
    .await?
    .expect("vision is configured");

    with_admin_context(async move || {
        db::query!("ALTER TABLE statement_extractions DISABLE TRIGGER statement_extractions_terminal_immutability")
            .statement()
            .await?;
        let updated = db::query!(
            "UPDATE statement_extractions
             SET prompt_version = 'statement-v0'
             WHERE workspace_id = {ws_id} AND id = {first_id}"
        )
        .update()
        .await;
        db::query!("ALTER TABLE statement_extractions ENABLE TRIGGER statement_extractions_terminal_immutability")
            .statement()
            .await?;
        updated?;
        Ok(())
    })
    .await?;

    let second_id = StatementReading::start_with_file(ws_id, owner, "copy.png", "image/png", vec![page], Some(bytes))
        .await?
        .expect("stale prompt output must not be reused");
    assert_ne!(second_id, first_id);
    queue.assert_pushed_times::<ExtractStatementJob>(2);

    let prompt_version: String = with_admin_context(async move || {
        db::query!(
            "SELECT prompt_version FROM statement_extractions
             WHERE workspace_id = {ws_id} AND id = {second_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing prompt version"))
    })
    .await?;
    assert_eq!(prompt_version, PROMPT_VERSION);

    Ok(())
}

#[laravel::test]
async fn an_unrelated_screenshot_is_rejected_after_one_page(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-reject").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&benchmark_screenshot("screenshot", false, 0.03).to_string()),
        )
        .prevent_stray_requests();

    let pages = vec![normalize_image(&png(800, 600))?, normalize_image(&png(800, 601))?];
    let id = StatementReading::start(ws_id, owner, "bpi-statement-nov.png", "image/png", pages)
        .await?
        .unwrap();
    let result = StatementReading::run(ws_id, id).await?;

    assert_eq!(result.status, ExtractionStatus::Rejected);
    assert!(result.lines.is_empty());
    http.assert_sent_count(1);
    Ok(())
}

#[derive(db::FromRow)]
struct PageStatusRow {
    page_index: i32,
    status: String,
}

async fn page_statuses(ws_id: Uuid, extraction_id: Uuid) -> laravel::Result<Vec<(i32, String)>> {
    let rows: Vec<PageStatusRow> = with_admin_context(async move || {
        db::query!(
            "SELECT page_index, status FROM statement_extraction_pages
             WHERE workspace_id = {ws_id} AND extraction_id = {extraction_id}
             ORDER BY page_index ASC"
        )
        .select_as()
        .await
    })
    .await?;
    Ok(rows.into_iter().map(|row| (row.page_index, row.status)).collect())
}

#[laravel::test]
async fn a_transient_provider_timeout_is_retried_and_resumes_completed_pages(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-timeout-retry").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(openai_reply(&november_page().to_string()))
                .push(408)
                .push(openai_reply(&november_page().to_string())),
        )
        .prevent_stray_requests();

    let pages = vec![normalize_image(&png(800, 600))?, normalize_image(&png(800, 601))?];
    let id = StatementReading::start(ws_id, owner, "two-page.png", "image/png", pages)
        .await?
        .unwrap();

    let first = StatementReading::run(ws_id, id).await;
    assert!(
        first.is_err(),
        "the timeout should bubble up for the queued job to retry"
    );
    assert_eq!(
        page_statuses(ws_id, id).await?,
        vec![(0, "completed".into()), (1, "pending".into())]
    );
    let (status, _) = StatementReading::find(ws_id, id).await?.unwrap();
    assert_eq!(status, ExtractionStatus::Processing);

    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed);
    assert!(result.pages.iter().all(|page| page.read));
    http.assert_sent_count(3);
    Ok(())
}

#[laravel::test]
async fn a_retried_read_stops_when_its_first_page_is_not_a_statement(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-reject-retry").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();

    let pages = vec![normalize_image(&png(800, 600))?, normalize_image(&png(800, 601))?];
    let id = StatementReading::start(ws_id, owner, "two-page.png", "image/png", pages)
        .await?
        .unwrap();
    let first_page = db::Json(benchmark_screenshot("screenshot", false, 0.03));
    with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "UPDATE statement_extraction_pages
             SET status = 'completed', result = {first_page}, model = 'openai · gpt-4.1-mini', updated_at = now()
             WHERE workspace_id = {ws_id} AND extraction_id = {id} AND page_index = 0"
        )
        .update()
        .await
    })
    .await?;

    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Rejected);
    http.assert_sent_count(0);
    Ok(())
}

#[laravel::test]
async fn completed_pages_preserve_model_provenance_across_finish_retry(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-model-retry").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let http = client::fake().prevent_stray_requests();

    let id = StatementReading::start(
        ws_id,
        owner,
        "one-page.png",
        "image/png",
        vec![normalize_image(&png(800, 600))?],
    )
    .await?
    .unwrap();
    let page_result = db::Json(november_page());
    let page_model = "openai · gpt-4.1-mini";
    with_workspace_context(ws_id, None, WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "UPDATE statement_extraction_pages
             SET status = 'completed', result = {page_result}, model = {page_model}, updated_at = now()
             WHERE workspace_id = {ws_id} AND extraction_id = {id} AND page_index = 0"
        )
        .update()
        .await
    })
    .await?;

    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed);
    assert_eq!(result.model.as_deref(), Some(page_model));
    http.assert_sent_count(0);
    Ok(())
}

#[laravel::test]
async fn a_transient_provider_5xx_is_retried_after_internal_retries(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-5xx-retry").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(500)
                .push(500)
                .push(500)
                .push(openai_reply(&november_page().to_string())),
        )
        .prevent_stray_requests();

    let id = StatementReading::start(
        ws_id,
        owner,
        "one-page.png",
        "image/png",
        vec![normalize_image(&png(800, 600))?],
    )
    .await?
    .unwrap();
    let first = StatementReading::run(ws_id, id).await;
    assert!(
        first.is_err(),
        "an exhausted 5xx provider call should bubble up for job retry"
    );
    assert_eq!(page_statuses(ws_id, id).await?, vec![(0, "pending".into())]);

    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed);
    http.assert_sent_count(4);
    Ok(())
}

#[laravel::test]
async fn final_provider_timeout_failure_is_explicit_and_manual(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-timeout-exhausted").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let _http = client::fake()
        .with("api.openai.com/v1/chat/completions", 408)
        .prevent_stray_requests();

    let id = StatementReading::start(
        ws_id,
        owner,
        "timeout.png",
        "image/png",
        vec![normalize_image(&png(800, 600))?],
    )
    .await?
    .unwrap();
    let error = StatementReading::run(ws_id, id).await.expect_err("timeout error");
    StatementReading::abandon(ws_id, id, &error).await?;

    let (status, result) = StatementReading::find(ws_id, id).await?.unwrap();
    assert_eq!(status, ExtractionStatus::Failed);
    let result = result.unwrap();
    assert!(
        result
            .reasons
            .iter()
            .any(|reason| reason.contains("vision provider timed out")),
        "unexpected reasons: {:?}",
        result.reasons
    );
    let stored_error: Option<String> = with_admin_context(async move || {
        db::query!("SELECT error FROM statement_extractions WHERE workspace_id = {ws_id} AND id = {id}")
            .scalar()
            .await
    })
    .await?;
    assert_eq!(stored_error.as_deref(), Some("timeout"));
    Ok(())
}

#[laravel::test]
async fn a_non_transient_provider_error_does_not_bubble_for_job_retry(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-nontransient").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", 400)
        .prevent_stray_requests();

    let id = StatementReading::start(
        ws_id,
        owner,
        "bad.png",
        "image/png",
        vec![normalize_image(&png(800, 600))?],
    )
    .await?
    .unwrap();
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Failed);
    assert_eq!(page_statuses(ws_id, id).await?, vec![(0, "failed".into())]);
    // OpenAI-compatible structured output retries once without native schema support after a 400.
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn without_a_vision_model_nothing_is_read(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-off").await?;
    let owner = owner_id(ws_id).await?;
    let q = queue::fake();
    let _http = client::fake().prevent_stray_requests();

    let image = normalize_image(&png(400, 400))?;
    assert_eq!(
        StatementReading::start(ws_id, owner, "s.png", "image/png", vec![image]).await?,
        None
    );
    q.assert_not_pushed::<ExtractStatementJob>();
    Ok(())
}

#[laravel::test]
async fn a_picture_is_decoded_only_for_a_workspace_with_a_vision_model(app: Application) -> laravel::Result<()> {
    let without = workspace(&app, "statement-picture-off").await?;
    let undecodable = b"not an image".to_vec();
    assert!(
        StatementReading::prepare_image(without, undecodable.clone())
            .await?
            .is_none()
    );

    let ws_id = workspace(&app, "statement-picture-on").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    assert!(StatementReading::prepare_image(ws_id, undecodable).await.is_err());
    let image = StatementReading::prepare_image(ws_id, png(3000, 1500))
        .await?
        .expect("vision is configured");
    assert_eq!((image.width, image.height), (2000, 1000));
    Ok(())
}

#[laravel::test]
async fn an_upload_says_why_its_picture_cannot_be_read(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let slug = "statement-large-picture";
    let ws_id = workspace(&app, slug).await?;
    let owner = User::find_or_fail(owner_id(ws_id).await? as u64).await?;
    let probe = async || {
        app.post(format!("/w/{slug}/reconciliations/smart-upload"))
            .acting_as(&owner)
            .json(json!({
                "filename": "bpi-november.png",
                "content_type": "image/png",
                "data_base64": general_purpose::STANDARD.encode(png_without_pixels(10_000, 7_000, 8, 2)),
                "commit": false,
            }))
            .await
    };

    let by_hand = probe().await;
    assert_eq!(by_hand.status(), 200, "body: {}", by_hand.text());
    assert_eq!(by_hand.json()["extraction_id"], Value::Null);

    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let refused = probe().await;
    assert_eq!(refused.status(), 422, "body: {}", refused.text());
    assert!(
        refused.text().contains("The picture has too many pixels to read"),
        "body: {}",
        refused.text()
    );
    queue.assert_not_pushed::<ExtractStatementJob>();
    Ok(())
}

#[laravel::test]
async fn an_upload_starts_no_read_while_a_migration_freezes_the_books(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    for (slug, mode) in [
        ("statement-trial", "migration_trial"),
        ("statement-cutover", "cutover_frozen"),
    ] {
        let (ws_id, owner) = configured_reader(&app, slug).await?;
        let owner = User::find_or_fail(owner as u64).await?;
        set_migration_state(ws_id, mode, None).await?;

        let refused = app
            .post(format!("/w/{slug}/reconciliations/smart-upload"))
            .acting_as(&owner)
            .json(json!({
                "filename": "bpi-november.png",
                "content_type": "image/png",
                "data_base64": general_purpose::STANDARD.encode(png(400, 500)),
                "commit": false,
            }))
            .await;
        assert_eq!(refused.status(), 409, "{mode}: {}", refused.text());
    }
    queue.assert_not_pushed::<ExtractStatementJob>();
    Ok(())
}

/// The trial can begin after the upload passed its first check.
#[laravel::test]
async fn a_read_is_not_saved_while_a_migration_freezes_the_books(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (ws_id, owner) = configured_reader(&app, "statement-late-trial").await?;
    set_migration_state(ws_id, "migration_trial", None).await?;

    let refused = StatementReading::start(
        ws_id,
        owner,
        "bpi-november.png",
        "image/png",
        vec![normalize_image(&png(400, 500))?],
    )
    .await
    .expect_err("the books are frozen");

    assert_eq!(refused.status(), 409);
    let reads: Option<i64> =
        db::query!("SELECT COUNT(*)::bigint FROM statement_extractions WHERE workspace_id = {ws_id}")
            .scalar()
            .await?;
    assert_eq!(reads, Some(0));
    queue.assert_not_pushed::<ExtractStatementJob>();
    Ok(())
}

#[laravel::test]
async fn a_spent_budget_fails_without_reading(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-budget").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let http = client::fake().prevent_stray_requests();
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_monthly_request_cap = 0 WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await?;

    let id = StatementReading::start(
        ws_id,
        owner,
        "s.png",
        "image/png",
        vec![normalize_image(&png(400, 400))?],
    )
    .await?
    .unwrap();
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Failed);
    assert_eq!(result.confidence, Confidence::None);
    http.assert_sent_count(0);
    Ok(())
}

async fn set_daily_limit(ws_id: Uuid, usd: &str) -> laravel::Result<()> {
    let usd = usd.to_string();
    with_admin_context(async move || {
        db::query!("UPDATE workspaces SET ai_daily_budget_usd = {usd}::numeric WHERE id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await
}

async fn start_pages(ws_id: Uuid, owner: i64, count: u32) -> laravel::Result<Uuid> {
    start_pages_of(ws_id, owner, count, (800, 600)).await
}

async fn start_pages_of(ws_id: Uuid, owner: i64, count: u32, (width, height): (u32, u32)) -> laravel::Result<Uuid> {
    let pages: laravel::Result<Vec<_>> = (0..count)
        .map(|page| normalize_image(&png(width, height + page)))
        .collect();
    let started = StatementReading::start_with_file_outcome(
        ws_id,
        owner,
        "pages.png",
        "image/png",
        pages?,
        Some(png(800, 600)),
        false,
    )
    .await?;
    Ok(started.expect("vision is configured").extraction_id)
}

async fn start_two_pages(ws_id: Uuid, owner: i64) -> laravel::Result<Uuid> {
    start_pages(ws_id, owner, 2).await
}

/// Lowers the limit of the day when the next call ends, until `keep_daily_limit`.
async fn lower_daily_limit_after_a_call(usd: &str) -> laravel::Result<()> {
    let usd = usd.to_string();
    with_admin_context(async move || {
        db::query!("SELECT set_config('books.lower_limit', {usd}, true)")
            .statement()
            .await?;
        db::query!(
            "CREATE FUNCTION a_call_ends() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 UPDATE workspaces SET ai_daily_budget_usd = current_setting('books.lower_limit')::numeric
                 WHERE id = NEW.workspace_id;
                 RETURN NEW;
             END $$"
        )
        .statement()
        .await?;
        db::query!(
            "CREATE TRIGGER a_call_ends AFTER UPDATE ON ai_invocations
             FOR EACH ROW WHEN (OLD.status = 'reserved' AND NEW.status <> 'reserved') EXECUTE FUNCTION a_call_ends()"
        )
        .statement()
        .await?;
        Ok(())
    })
    .await
}

async fn keep_daily_limit() -> laravel::Result<()> {
    with_admin_context(async || {
        db::query!("DROP FUNCTION a_call_ends() CASCADE").statement().await?;
        Ok(())
    })
    .await
}

/// Another AI job of the workspace used this money, so many days ago.
async fn has_used(ws_id: Uuid, usd: &str, days: i32) -> laravel::Result<()> {
    let usd = usd.to_string();
    with_admin_context(async move || {
        db::query!("DELETE FROM ai_invocations WHERE workspace_id = {ws_id} AND task = 'earlier'")
            .delete()
            .await?;
        db::query!(
            "INSERT INTO ai_invocations (id, workspace_id, task, capability, status, cost_usd, created_at)
             VALUES (gen_random_uuid(), {ws_id}, 'earlier', 'text', 'ok', {usd}::numeric,
                     now() - {days} * INTERVAL '1 day')"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await
}

/// With 12 for a million tokens in, a page is estimated at about 0.32 for the check of all pages and held at about 0.33.
async fn set_input_price(ws_id: Uuid, usd: &str) -> laravel::Result<()> {
    let usd = usd.to_string();
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = {usd}::numeric WHERE workspace_id = {ws_id}")
            .update()
            .await?;
        Ok(())
    })
    .await
}

async fn read_error(ws_id: Uuid, id: Uuid) -> laravel::Result<Option<String>> {
    with_admin_context(async move || {
        db::query!("SELECT error FROM statement_extractions WHERE workspace_id = {ws_id} AND id = {id}")
            .scalar()
            .await
    })
    .await
}

async fn calls_of_reads(ws_id: Uuid) -> laravel::Result<Option<i64>> {
    with_admin_context(async move || {
        db::query!("SELECT COUNT(*) FROM ai_invocations WHERE workspace_id = {ws_id} AND task <> 'earlier'")
            .scalar()
            .await
    })
    .await
}

#[laravel::test]
async fn a_file_that_costs_more_than_a_whole_day_is_not_read(app: Application) -> laravel::Result<()> {
    let server = "This file has too many pages for what the AI may cost in one day on this server.";
    let own = "This file has too many pages for what the AI may cost in one day here. An admin can raise the limit";
    for (name, limit, used, pages, reason) in [
        ("server", "1", "0", 10, server),
        ("server-used", "1", "0.9", 10, server),
        ("own", "0.5", "0", 2, own),
    ] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-long-{name}")).await?;
        set_input_price(ws_id, "12").await?;
        set_daily_limit(ws_id, limit).await?;
        has_used(ws_id, used, 0).await?;
        let _queue = queue::fake();
        let http = client::fake().prevent_stray_requests();
        for _ in 0..2 {
            let id = start_pages(ws_id, owner, pages).await?;
            let result = StatementReading::run(ws_id, id).await?;
            assert_eq!(result.status, ExtractionStatus::Failed, "{name}");
            assert!(result.reasons[0].starts_with(reason), "{name}: {:?}", result.reasons);
            assert_eq!(read_error(ws_id, id).await?.as_deref(), Some("too_many_pages"));
        }
        http.assert_nothing_sent();
        assert_eq!(calls_of_reads(ws_id).await?, Some(0));
    }
    Ok(())
}

#[laravel::test]
async fn a_file_is_checked_with_typical_answers_and_the_size_of_its_pictures(app: Application) -> laravel::Result<()> {
    let page = november_page();
    // At 25,000 tokens for each picture, ten pages would not fit the day of 1.00.
    for (kind, model_name, pages) in [("openai", "gpt-4.1", 6), ("anthropic", "claude-haiku-4-5", 10)] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-typical-{kind}")).await?;
        let conn = connection(ws_id, kind, None, true).await?;
        let reader = model(ws_id, conn, model_name, json!(["vision"])).await?;
        set_default(ws_id, "vision", &[reader]).await?;
        with_admin_context(async move || {
            db::query!("UPDATE ai_models SET input_price_per_mtok = 3, output_price_per_mtok = 15 WHERE id = {reader}")
                .update()
                .await
        })
        .await?;
        let _queue = queue::fake();
        let http = client::fake()
            .with("api.openai.com/v1/chat/completions", openai_reply(&page.to_string()))
            .with("api.anthropic.com/v1/messages", anthropic_reply(2_300, 300))
            .prevent_stray_requests();
        let id = start_pages(ws_id, owner, pages).await?;
        let result = StatementReading::run(ws_id, id).await?;
        assert_eq!(
            result.status,
            ExtractionStatus::Completed,
            "{kind}: {:?}",
            result.reasons
        );
        http.assert_sent_count(pages as usize);
    }
    Ok(())
}

/// A page that a model of Anthropic reads.
fn anthropic_reply(input_tokens: i32, output_tokens: i32) -> Value {
    json!({
        "content": [{ "type": "tool_use", "name": "emit_result", "input": november_page() }],
        "stop_reason": "tool_use",
        "usage": { "input_tokens": input_tokens, "output_tokens": output_tokens },
    })
}

/// At 5 in and 25 out for a million tokens.
async fn read_by_anthropic(ws_id: Uuid, model_name: &str) -> laravel::Result<()> {
    let conn = connection(ws_id, "anthropic", None, true).await?;
    let reader = model(ws_id, conn, model_name, json!(["vision"])).await?;
    set_default(ws_id, "vision", &[reader]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 5, output_price_per_mtok = 25 WHERE id = {reader}")
            .update()
            .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_file_that_starts_can_be_finished_when_each_page_costs_what_is_typical(
    app: Application,
) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-last-page").await?;
    read_by_anthropic(ws_id, "claude-haiku-4-5").await?;
    let _queue = queue::fake();
    let http = client::fake()
        .with("api.anthropic.com/v1/messages", anthropic_reply(5_100, 2_000))
        .prevent_stray_requests();
    // A page costs 0.08 and one request reserves 0.33, so 11 pages are too many for 1.00.
    for pages in [12, 11] {
        let id = start_pages_of(ws_id, owner, pages, (1_545, 1_980)).await?;
        let result = StatementReading::run(ws_id, id).await?;
        assert_eq!(result.status, ExtractionStatus::Failed, "{pages}");
        assert_eq!(read_error(ws_id, id).await?.as_deref(), Some("too_many_pages"));
    }
    http.assert_nothing_sent();

    // With 0.10 used, nine pages fit a whole day and not what is left of this one.
    has_used(ws_id, "0.1", 0).await?;
    let id = start_pages_of(ws_id, owner, 9, (1_545, 1_980)).await?;
    StatementReading::run(ws_id, id).await?;
    assert_eq!(read_error(ws_id, id).await?.as_deref(), Some("daily_limit"));
    http.assert_nothing_sent();

    has_used(ws_id, "0", 0).await?;
    let id = start_pages_of(ws_id, owner, 9, (1_545, 1_980)).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed, "{:?}", result.reasons);
    let pages = page_statuses(ws_id, id).await?;
    assert_eq!(pages.len(), 9);
    assert!(pages.iter().all(|(_, status)| status == "completed"), "{pages:?}");
    http.assert_sent_count(9);
    Ok(())
}

#[laravel::test]
async fn a_model_that_thinks_first_needs_room_for_that_on_each_page(app: Application) -> laravel::Result<()> {
    for (model_name, status, sent) in [
        ("claude-haiku-4-5", ExtractionStatus::Completed, 8),
        ("claude-sonnet-5-5", ExtractionStatus::Failed, 0),
    ] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-{model_name}")).await?;
        read_by_anthropic(ws_id, model_name).await?;
        let _queue = queue::fake();
        let http = client::fake()
            .with("api.anthropic.com/v1/messages", anthropic_reply(1_700, 2_000))
            .prevent_stray_requests();
        let id = start_pages(ws_id, owner, 8).await?;
        let result = StatementReading::run(ws_id, id).await?;
        assert_eq!(result.status, status, "{model_name}: {:?}", result.reasons);
        http.assert_sent_count(sent);
    }
    Ok(())
}

#[laravel::test]
async fn a_file_near_the_edge_starts_and_stops_at_a_later_page(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-near-edge").await?;
    set_input_price(ws_id, "12").await?;
    set_daily_limit(ws_id, "0.65").await?;
    let mut page = openai_reply(&november_page().to_string());
    page["usage"] = json!({ "prompt_tokens": 26_600, "completion_tokens": 8_000 });
    let _queue = queue::fake();
    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", page)
        .prevent_stray_requests();
    let id = start_two_pages(ws_id, owner).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Failed);
    assert_eq!(read_error(ws_id, id).await?.as_deref(), Some("daily_limit"));
    http.assert_sent_count(1);
    Ok(())
}

#[laravel::test]
async fn a_file_that_does_not_fit_what_is_left_today_is_read_another_day(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-left-today").await?;
    set_input_price(ws_id, "12").await?;
    has_used(ws_id, "0.5", 0).await?;
    let _queue = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let id = start_two_pages(ws_id, owner).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Failed);
    assert!(result.reasons[0].starts_with("The AI has used its money for today."));
    assert_eq!(read_error(ws_id, id).await?.as_deref(), Some("daily_limit"));
    http.assert_nothing_sent();
    assert_eq!(calls_of_reads(ws_id).await?, Some(0));

    has_used(ws_id, "0.5", 1).await?;
    let id = start_two_pages(ws_id, owner).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed);
    http.assert_sent_count(2);
    Ok(())
}

#[laravel::test]
async fn a_long_file_is_read_by_a_free_model_and_by_the_first_model_that_has_room(
    app: Application,
) -> laravel::Result<()> {
    for free in [true, false] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-long-free-{free}")).await?;
        if free {
            has_used(ws_id, "1", 0).await?;
            with_admin_context(async move || {
                db::query!(
                    "UPDATE ai_models SET input_price_per_mtok = 0, output_price_per_mtok = 0 WHERE workspace_id = {ws_id}"
                )
                .update()
                .await
            })
            .await?;
        } else {
            set_input_price(ws_id, "5000").await?;
            let conn = connection(ws_id, "openai", None, true).await?;
            let cheap = model(ws_id, conn, "gpt-4.1", json!(["vision"])).await?;
            with_admin_context(async move || {
                db::query!(
                    "UPDATE ai_capability_defaults SET model_ids = model_ids || jsonb_build_array({cheap}::text)
                     WHERE workspace_id = {ws_id}"
                )
                .update()
                .await
            })
            .await?;
        }
        let _queue = queue::fake();
        let http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                openai_reply(&november_page().to_string()),
            )
            .prevent_stray_requests();
        let id = start_pages(ws_id, owner, 10).await?;
        let result = StatementReading::run(ws_id, id).await?;
        assert_eq!(result.status, ExtractionStatus::Completed, "{:?}", result.reasons);
        http.assert_sent_count(10);
    }
    Ok(())
}

/// How often each model was asked or refused.
async fn calls_by_model(ws_id: Uuid) -> laravel::Result<Vec<(String, i64)>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT model_name, COUNT(*) FROM ai_invocations
             WHERE workspace_id = {ws_id} AND task <> 'earlier' GROUP BY model_name ORDER BY model_name"
        )
        .select_as()
        .await
    })
    .await
}

#[laravel::test]
async fn the_pages_of_a_file_go_to_the_first_model_that_all_of_them_fit(app: Application) -> laravel::Result<()> {
    let mut page = openai_reply(&november_page().to_string());
    page["usage"] = json!({ "prompt_tokens": 26_600, "completion_tokens": 8_000 });
    let busy = || client::response().status(429);
    for (name, pages, stops, asked) in [
        ("cheaper", 10, false, vec![("gpt-4.1-nano", 10)]),
        ("again", 10, true, vec![("gpt-4.1", 1), ("gpt-4.1-nano", 11)]),
        ("dearer", 2, false, vec![("gpt-4.1", 2)]),
        ("one-page", 1, false, vec![("gpt-4.1", 1)]),
    ] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-first-fit-{name}")).await?;
        let conn = connection(ws_id, "openai", None, true).await?;
        let dear = model(ws_id, conn, "gpt-4.1", json!(["vision"])).await?;
        let cheap = model(ws_id, conn, "gpt-4.1-nano", json!(["vision"])).await?;
        set_default(ws_id, "vision", &[dear, cheap]).await?;
        // A page costs about 0.19 on the first model and 0.02 on the second one, as expected.
        with_admin_context(async move || {
            db::query!("UPDATE ai_models SET input_price_per_mtok = 6.9 WHERE id = {dear}")
                .update()
                .await
        })
        .await?;
        let _queue = queue::fake();
        let mut replies = client::sequence().push(page.clone());
        if stops {
            // Both models are busy at the second page.
            for _ in 0..6 {
                replies = replies.push(busy());
            }
        }
        for _ in 1..pages {
            replies = replies.push(page.clone());
        }
        let http = client::fake()
            .with("api.openai.com/v1/chat/completions", replies)
            .prevent_stray_requests();
        let id = start_pages(ws_id, owner, pages).await?;
        if stops {
            assert!(StatementReading::run(ws_id, id).await.is_err());
        }
        let result = StatementReading::run(ws_id, id).await?;
        assert_eq!(
            result.status,
            ExtractionStatus::Completed,
            "{name}: {:?}",
            result.reasons
        );
        http.assert_sent_count(pages as usize + if stops { 6 } else { 0 });
        let calls = calls_by_model(ws_id).await?;
        let calls: Vec<_> = calls.iter().map(|(model, count)| (model.as_str(), *count)).collect();
        assert_eq!(calls, asked, "{name}");
    }
    Ok(())
}

#[laravel::test]
async fn a_read_goes_on_with_the_models_that_were_moved_back_when_its_model_is_gone(
    app: Application,
) -> laravel::Result<()> {
    let page = openai_reply(&november_page().to_string());
    for (way, stop, dear_pages, cheap_calls) in [
        ("deleted", None, 4, 2),
        ("switched-off", None, 4, 2),
        ("out-of-the-chain", None, 4, 2),
        ("no-price", None, 4, 2),
        ("refused-key", Some((401, 1)), 4, 3),
        ("busy", Some((429, 3)), 1, 6),
    ] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-gone-{way}")).await?;
        let conn = connection(ws_id, "openai", None, true).await?;
        let dear = model(ws_id, conn, "gpt-4.1", json!(["vision"])).await?;
        let conn = connection(ws_id, "openai", None, true).await?;
        let cheap = model(ws_id, conn, "gpt-4.1-nano", json!(["vision"])).await?;
        set_default(ws_id, "vision", &[dear, cheap]).await?;
        // A page costs about 0.19 on the first model, as expected, so six pages fit only the second one.
        with_admin_context(async move || {
            db::query!("UPDATE ai_models SET input_price_per_mtok = 6.9 WHERE id = {dear}")
                .update()
                .await?;
            db::query!("SELECT set_config('books.way', {way}, true)")
                .statement()
                .await?;
            db::query!(
                "CREATE FUNCTION the_second_page_ends() RETURNS trigger LANGUAGE plpgsql AS $$
                 DECLARE way text := current_setting('books.way');
                 BEGIN
                     IF (SELECT COUNT(*) FROM ai_invocations
                         WHERE workspace_id = NEW.workspace_id AND status = 'ok') <> 2 THEN
                         RETURN NEW;
                     END IF;
                     IF way = 'deleted' THEN
                         DELETE FROM ai_models WHERE id = NEW.model_id;
                     ELSIF way = 'switched-off' THEN
                         UPDATE ai_models SET enabled = false WHERE id = NEW.model_id;
                     ELSIF way = 'no-price' THEN
                         UPDATE ai_models SET input_price_per_mtok = NULL, output_price_per_mtok = NULL
                         WHERE id = NEW.model_id;
                     ELSIF way = 'out-of-the-chain' THEN
                         UPDATE ai_capability_defaults SET model_ids = model_ids - NEW.model_id::text
                         WHERE workspace_id = NEW.workspace_id;
                     END IF;
                     RETURN NEW;
                 END $$"
            )
            .statement()
            .await?;
            db::query!(
                "CREATE TRIGGER the_second_page_ends AFTER UPDATE OF status ON ai_invocations
                 FOR EACH ROW EXECUTE FUNCTION the_second_page_ends()"
            )
            .statement()
            .await?;
            Ok(())
        })
        .await?;
        let _queue = queue::fake();
        let mut replies = client::sequence().push(page.clone()).push(page.clone());
        let (status, failures) = stop.unwrap_or_default();
        for _ in 0..failures {
            replies = replies.push(status);
        }
        for _ in 2..6 {
            replies = replies.push(page.clone());
        }
        let http = client::fake()
            .with("api.openai.com/v1/chat/completions", replies)
            .prevent_stray_requests();
        let id = start_pages(ws_id, owner, 6).await?;
        let result = StatementReading::run(ws_id, id).await?;
        assert_eq!(
            result.status,
            ExtractionStatus::Completed,
            "{way}: {:?}",
            result.reasons
        );
        http.assert_sent_count(6 + failures);
        assert_eq!(
            calls_by_model(ws_id).await?,
            [
                ("gpt-4.1".to_string(), dear_pages),
                ("gpt-4.1-nano".to_string(), cheap_calls)
            ],
            "{way}"
        );
        with_admin_context(async || {
            db::query!("DROP FUNCTION the_second_page_ends() CASCADE")
                .statement()
                .await?;
            Ok(())
        })
        .await?;
    }
    Ok(())
}

#[laravel::test]
async fn a_model_whose_key_was_refused_is_not_counted_on_for_a_whole_file(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-invalid-key").await?;
    let paid = connection(ws_id, "openai", None, true).await?;
    let paid = model(ws_id, paid, "gpt-4.1", json!(["vision"])).await?;
    let invalid = connection(ws_id, "openai", None, true).await?;
    let free = model(ws_id, invalid, "gpt-4.1-nano", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[paid, free]).await?;
    // A page costs about 0.22 on the paid model, as expected.
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 8 WHERE id = {paid}")
            .update()
            .await?;
        db::query!("UPDATE ai_models SET input_price_per_mtok = 0, output_price_per_mtok = 0 WHERE id = {free}")
            .update()
            .await?;
        db::query!("UPDATE ai_connections SET status = 'invalid' WHERE id = {invalid}")
            .update()
            .await
    })
    .await?;
    let page = openai_reply(&november_page().to_string());
    let _queue = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(page.clone())
                .push(429)
                .push(429)
                .push(429)
                .push(429)
                .push(429)
                .push(429)
                .push(page.clone())
                .push(page.clone())
                .push(page),
        )
        .prevent_stray_requests();
    // A read that starts with its first page is refused.
    has_used(ws_id, "0.5", 0).await?;
    let id = start_pages(ws_id, owner, 4).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Failed);
    assert_eq!(read_error(ws_id, id).await?.as_deref(), Some("daily_limit"));
    http.assert_nothing_sent();

    has_used(ws_id, "0", 0).await?;
    // Both models are busy at the second page, so the job tries again with three pages left.
    let id = start_pages(ws_id, owner, 4).await?;
    assert!(StatementReading::run(ws_id, id).await.is_err());
    has_used(ws_id, "0.5", 0).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed, "{:?}", result.reasons);
    http.assert_sent_count(10);
    assert_eq!(
        calls_by_model(ws_id).await?,
        [("gpt-4.1".to_string(), 5), ("gpt-4.1-nano".to_string(), 1)]
    );
    Ok(())
}

#[laravel::test]
async fn a_later_model_stays_the_fallback_of_the_first_one_that_fits(app: Application) -> laravel::Result<()> {
    for dear_first in [true, false] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-fit-fallback-{dear_first}")).await?;
        let conn = connection(ws_id, "openai", None, true).await?;
        let dear = model(ws_id, conn, "gpt-4.1", json!(["vision"])).await?;
        let cheap = model(ws_id, conn, "gpt-4.1-nano", json!(["vision"])).await?;
        let last = model(ws_id, conn, "gpt-4o", json!(["vision"])).await?;
        // The model that cannot pay for the file is asked last, wherever it stands.
        let chain = if dear_first {
            [dear, cheap, last]
        } else {
            [cheap, dear, last]
        };
        set_default(ws_id, "vision", &chain).await?;
        with_admin_context(async move || {
            db::query!("UPDATE ai_models SET input_price_per_mtok = 5000 WHERE id = {dear}")
                .update()
                .await
        })
        .await?;
        let page = openai_reply(&november_page().to_string());
        let mut declined = openai_reply("");
        declined["choices"][0]["message"]["refusal"] = json!("No");
        let _queue = queue::fake();
        let _http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                client::sequence().push(declined).push(page.clone()).push(page),
            )
            .prevent_stray_requests();
        let id = start_two_pages(ws_id, owner).await?;
        let result = StatementReading::run(ws_id, id).await?;
        assert_eq!(result.status, ExtractionStatus::Completed, "{:?}", result.reasons);
        assert_eq!(
            calls_by_model(ws_id).await?,
            [("gpt-4.1-nano".to_string(), 2), ("gpt-4o".to_string(), 1)]
        );
    }
    Ok(())
}

#[laravel::test]
async fn a_long_file_starts_when_a_later_model_has_room_for_all_its_pages(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-later-model").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let paid = model(ws_id, conn, "gpt-4.1", json!(["vision"])).await?;
    let free = model(ws_id, conn, "gpt-4.1-nano", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[paid, free]).await?;
    // A page costs about 0.19 on the first model, as expected.
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 6.9 WHERE id = {paid}")
            .update()
            .await?;
        db::query!("UPDATE ai_models SET input_price_per_mtok = 0, output_price_per_mtok = 0 WHERE id = {free}")
            .update()
            .await
    })
    .await?;
    let mut page = openai_reply(&november_page().to_string());
    page["usage"] = json!({ "prompt_tokens": 26_600, "completion_tokens": 8_000 });
    let _queue = queue::fake();
    let http = client::fake()
        .with("api.openai.com/v1/chat/completions", page)
        .prevent_stray_requests();
    let id = start_pages(ws_id, owner, 10).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed, "{:?}", result.reasons);
    http.assert_sent_count(10);
    assert_eq!(calls_by_model(ws_id).await?, [("gpt-4.1-nano".to_string(), 10)]);

    has_used(ws_id, "0.9", 0).await?;
    // Without the free model no day can finish the file. With a cheaper one that has no room left, another day can.
    let mut reasons = Vec::new();
    for chain in [vec![paid], vec![paid, free]] {
        set_default(ws_id, "vision", &chain).await?;
        with_admin_context(async move || {
            db::query!("UPDATE ai_models SET input_price_per_mtok = 0.5, output_price_per_mtok = 2 WHERE id = {free}")
                .update()
                .await
        })
        .await?;
        let started = StatementReading::start_with_file_outcome(
            ws_id,
            owner,
            "pages.png",
            "image/png",
            (0..10)
                .map(|page| normalize_image(&png(800, 600 + page)))
                .collect::<laravel::Result<Vec<_>>>()?,
            Some(png(800, 600)),
            true,
        )
        .await?
        .expect("vision is configured");
        StatementReading::run(ws_id, started.extraction_id).await?;
        reasons.push(read_error(ws_id, started.extraction_id).await?.unwrap_or_default());
    }
    assert_eq!(reasons, ["too_many_pages", "daily_limit"]);
    http.assert_sent_count(10);
    Ok(())
}

#[laravel::test]
async fn a_read_that_goes_on_after_its_first_page_needs_room_only_for_the_next_page(
    app: Application,
) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-goes-on").await?;
    set_input_price(ws_id, "11").await?;
    let page = openai_reply(&november_page().to_string());
    let _queue = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(page.clone())
                .push(429)
                .push(429)
                .push(429)
                .push(page.clone())
                .push(page),
        )
        .prevent_stray_requests();
    let id = start_pages(ws_id, owner, 3).await?;
    assert!(StatementReading::run(ws_id, id).await.is_err());
    has_used(ws_id, "0.5", 0).await?;
    let result = StatementReading::run(ws_id, id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed, "{:?}", result.reasons);
    http.assert_sent_count(6);
    Ok(())
}

#[laravel::test]
async fn a_read_that_a_day_limit_refuses_fails_and_starts_from_the_first_page_again(
    app: Application,
) -> laravel::Result<()> {
    let mut cut_off = openai_reply("{");
    cut_off["choices"][0]["finish_reason"] = json!("length");
    let page = openai_reply(&november_page().to_string());
    let used = "The AI has used its money for today.";
    // A page is estimated at a little more than 0.029, and at 0.045 with twice the room for the answer. A reply
    // costs 0.0012.
    for (request, limit, first_reply, reason) in [
        ("next-page", "0.03", page.clone(), used),
        ("repair", "0.03", openai_reply("no JSON"), used),
        (
            "larger",
            "0.04",
            cut_off,
            "This is more than the AI may cost in one day here.",
        ),
    ] {
        let (ws_id, owner) = configured_reader(&app, &format!("statement-limit-{request}")).await?;
        let _queue = queue::fake();
        let http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                client::sequence()
                    .push(first_reply)
                    .push(page.clone())
                    .push(page.clone()),
            )
            .prevent_stray_requests();
        lower_daily_limit_after_a_call(limit).await?;
        let stopped = start_two_pages(ws_id, owner).await?;
        let result = StatementReading::run(ws_id, stopped).await?;
        http.assert_sent_count(1);
        assert_eq!(result.status, ExtractionStatus::Failed, "{request}");
        assert!(result.reasons[0].starts_with(reason), "{request}: {:?}", result.reasons);

        keep_daily_limit().await?;
        set_daily_limit(ws_id, "1").await?;
        let read = start_two_pages(ws_id, owner).await?;
        assert_ne!(read, stopped);
        let pages = page_statuses(ws_id, read).await?;
        assert!(
            pages.iter().all(|(_, status)| status == "pending"),
            "{request}: {pages:?}"
        );
        let result = StatementReading::run(ws_id, read).await?;
        http.assert_sent_count(3);
        assert_eq!(result.status, ExtractionStatus::Completed, "{request}");

        assert_eq!(start_two_pages(ws_id, owner).await?, read);
    }
    Ok(())
}

#[laravel::test]
async fn a_page_that_another_model_answers_after_a_day_limit_is_what_that_answer_makes_it(
    app: Application,
) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-limit-answer").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let paid = model(ws_id, conn, "gpt-4.1", json!(["vision"])).await?;
    let free = model(ws_id, conn, "gpt-4.1-nano", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[paid, free]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 0, output_price_per_mtok = 0 WHERE id = {free}")
            .update()
            .await
    })
    .await?;
    let page = openai_reply(&november_page().to_string());
    let unusable = openai_reply("no JSON");
    let _queue = queue::fake();
    let http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(page.clone())
                .push(unusable.clone())
                .push(unusable)
                .push(page),
        )
        .prevent_stray_requests();
    // After the first page, the paid model does not fit the day any more.
    lower_daily_limit_after_a_call("0.03").await?;
    let id = start_pages(ws_id, owner, 3).await?;
    let result = StatementReading::run(ws_id, id).await?;
    http.assert_sent_count(4);
    let pages = page_statuses(ws_id, id).await?;
    let pages: Vec<_> = pages.iter().map(|(_, status)| status.as_str()).collect();
    assert_eq!(pages, ["completed", "failed", "completed"]);
    assert_eq!(result.status, ExtractionStatus::Completed, "{:?}", result.reasons);
    assert!(!result.check("pages_complete").unwrap().passed);

    let calls: Vec<(String, String)> = with_admin_context(async move || {
        db::query!(
            "SELECT model_name, COALESCE(error_class, 'none') FROM ai_invocations
             WHERE workspace_id = {ws_id} ORDER BY 1, 2"
        )
        .select_as()
        .await
    })
    .await?;
    let calls: Vec<_> = calls
        .iter()
        .map(|(model, error)| (model.as_str(), error.as_str()))
        .collect();
    assert_eq!(
        calls,
        [
            ("gpt-4.1", "daily_limit"),
            ("gpt-4.1", "daily_limit"),
            ("gpt-4.1", "none"),
            ("gpt-4.1-nano", "none"),
            ("gpt-4.1-nano", "schema_invalid"),
            ("gpt-4.1-nano", "schema_invalid"),
        ]
    );
    Ok(())
}

#[laravel::test]
async fn a_busy_provider_is_tried_again_when_the_fallback_does_not_fit_the_day(
    app: Application,
) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-busy-provider").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let first = model(ws_id, conn, "gpt-4.1", json!(["vision"])).await?;
    let costly = model(ws_id, conn, "gpt-4.1-nano", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[first, costly]).await?;
    with_admin_context(async move || {
        db::query!("UPDATE ai_models SET input_price_per_mtok = 5000 WHERE id = {costly}")
            .update()
            .await
    })
    .await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with("api.openai.com/v1/chat/completions", 503)
        .prevent_stray_requests();
    let id = start_two_pages(ws_id, owner).await?;
    let error = StatementReading::run(ws_id, id).await.unwrap_err();
    assert!(error.to_string().contains("503"), "{error}");
    let pages = page_statuses(ws_id, id).await?;
    assert!(pages.iter().all(|(_, status)| status == "pending"), "{pages:?}");
    Ok(())
}

#[laravel::test]
async fn a_read_the_job_gave_up_on_fails_and_is_not_reused(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-abandon").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _q = queue::fake();
    let _http = client::fake().prevent_stray_requests();

    let image = normalize_image(&png(400, 400))?;
    let id = StatementReading::start(ws_id, owner, "s.png", "image/png", vec![image.clone()])
        .await?
        .unwrap();
    StatementReading::abandon(ws_id, id, &laravel::Error::msg("job timed out")).await?;

    let (status, stored) = StatementReading::find(ws_id, id).await?.unwrap();
    assert_eq!(status, ExtractionStatus::Failed);
    assert_eq!(stored.unwrap().confidence, Confidence::None);
    let retry = StatementReading::start(ws_id, owner, "s.png", "image/png", vec![image]).await?;
    assert!(
        retry.is_some_and(|retry| retry != id),
        "a re-upload starts a fresh read"
    );
    Ok(())
}

#[derive(db::FromRow)]
struct OwnerRow {
    user_id: i64,
}

async fn owner_id(ws_id: Uuid) -> laravel::Result<i64> {
    let row: Option<OwnerRow> = with_admin_context(async move || {
        db::query!("SELECT user_id FROM workspace_members WHERE workspace_id = {ws_id} LIMIT 1")
            .select_one_as()
            .await
    })
    .await?;
    Ok(row.expect("workspace owner").user_id)
}

async fn create_financial_account(ws_id: Uuid, owner: i64) -> laravel::Result<Uuid> {
    use app::accounting::{CreateFinancialAccountInput, FinancialAccountService};
    use app::models::WorkspaceRole;
    use app::tenancy::with_workspace_context;

    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        let bank_acct_id: Uuid =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = '10200' LIMIT 1")
                .scalar()
                .await?
                .expect("10200 bank account");
        let fa = FinancialAccountService::create(
            ws_id,
            CreateFinancialAccountInput {
                account_id: bank_acct_id,
                name: "BPI Corporate Checking".to_string(),
                institution_name: Some("Bank of the Philippine Islands".to_string()),
                account_mask: Some("****4821".to_string()),
                account_kind: "bank".to_string(),
                currency_code: Some("PHP".to_string()),
            },
        )
        .await?;
        Ok(fa.id)
    })
    .await
}

async fn completed_reconciliation(
    ws_id: Uuid,
    fa_id: Uuid,
    start: &str,
    end: &str,
    closing: &str,
) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let start: Date = start.parse()?;
    let end: Date = end.parse()?;
    let closing = dec(closing);
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO reconciliations
                 (id, workspace_id, financial_account_id, statement_start_date, statement_end_date,
                  statement_ending_balance, status)
             VALUES ({id}, {ws_id}, {fa_id}, {start}, {end}, {closing}, 'completed')"
        )
        .insert()
        .await
    })
    .await?;
    Ok(id)
}

#[laravel::test]
async fn an_opening_balance_continues_the_reconciliation_before_the_statement(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-gap-month").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let fa_id = create_financial_account(ws_id, owner).await?;
    let _queue = queue::fake();
    let mut october = november_page();
    october["period_start"] = json!("2026-10-01");
    october["period_end"] = json!("2026-10-31");
    october["lines"][0]["transaction_date"] = json!("2026-10-03");
    october["lines"][1]["transaction_date"] = json!("2026-10-12");
    let _http = client::fake()
        .with("api.openai.com/v1/chat/completions", openai_reply(&october.to_string()))
        .prevent_stray_requests();
    let september = completed_reconciliation(ws_id, fa_id, "2026-09-01", "2026-09-30", "100000.00").await?;
    completed_reconciliation(ws_id, fa_id, "2026-11-01", "2026-11-30", "50000.00").await?;

    let read_october = async |height: u32| -> laravel::Result<StatementExtraction> {
        let image = normalize_image(&png(800, height))?;
        let id = StatementReading::start(ws_id, owner, "bpi-october.png", "image/png", vec![image])
            .await?
            .expect("vision is configured");
        StatementReading::run(ws_id, id).await
    };
    let result = read_october(600).await?;
    assert_eq!(result.account.financial_account_id, Some(fa_id));
    assert!(result.check("opening_continuity").expect("continuity check").passed);

    with_admin_context(async move || {
        db::query!(
            "UPDATE reconciliations SET status = 'in_progress' WHERE workspace_id = {ws_id} AND id = {september}"
        )
        .update()
        .await
    })
    .await?;
    let result = read_october(601).await?;
    assert!(
        result.check("opening_continuity").is_none(),
        "a later reconciliation says nothing about an earlier statement"
    );
    Ok(())
}

#[laravel::test]
async fn an_opening_balance_continues_a_statement_that_ends_on_its_first_day(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-shared-day").await?;
    let fa_id = create_financial_account(ws_id, owner).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    completed_reconciliation(ws_id, fa_id, "2026-09-01", "2026-10-01", "90000.00").await?;
    completed_reconciliation(ws_id, fa_id, "2026-10-01", "2026-11-01", "100000.00").await?;

    let id = upload(ws_id, owner, &png(400, 500), false).await?;
    let result = StatementReading::run(ws_id, id).await?;
    let continuity = result.check("opening_continuity").expect("continuity check");
    assert!(continuity.passed, "{:?}", continuity.detail);
    Ok(())
}

async fn completed_contract_extraction(ws_id: Uuid, owner: i64, fa_id: Uuid) -> laravel::Result<Uuid> {
    completed_contract_extraction_with(ws_id, owner, fa_id, |_| {}).await
}

async fn completed_contract_extraction_with(
    ws_id: Uuid,
    owner: i64,
    fa_id: Uuid,
    change: impl FnOnce(&mut StatementExtraction),
) -> laravel::Result<Uuid> {
    let original = png(400, 500);
    let normalized = normalize_image(&original)?;
    let extraction_id = StatementReading::start_with_file(
        ws_id,
        owner,
        "bpi-november.png",
        "image/png",
        vec![normalized],
        Some(original),
    )
    .await?
    .expect("vision is configured");
    let mut completed = read(
        &[page(0, november_page())],
        &[AccountCandidate {
            id: fa_id,
            name: "BPI Corporate Checking".into(),
            account_mask: Some("****4821".into()),
            currency_code: "PHP".into(),
            is_active: true,
        }],
    );
    assert_eq!(completed.status, ExtractionStatus::Completed);
    change(&mut completed);
    let stored_result = db::Json(completed);
    with_admin_context(async move || {
        db::query!(
            "UPDATE statement_extractions
             SET status = 'completed', result = {stored_result}, updated_at = now()
             WHERE workspace_id = {ws_id} AND id = {extraction_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;
    Ok(extraction_id)
}

#[laravel::test]
async fn a_statement_with_a_zero_amount_row_commits_and_stages_its_other_rows(app: Application) -> laravel::Result<()> {
    let slug = "statement-zero-row";
    let ws_id = workspace(&app, slug).await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    create_financial_account(ws_id, owner).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page_with_a_zero_row().to_string()),
        )
        .prevent_stray_requests();

    let original = png(400, 500);
    let extraction_id = StatementReading::start_with_file(
        ws_id,
        owner,
        "bpi-november.png",
        "image/png",
        vec![normalize_image(&original)?],
        Some(original),
    )
    .await?
    .expect("vision is configured");
    let result = StatementReading::run(ws_id, extraction_id).await?;
    assert_eq!(result.status, ExtractionStatus::Completed);

    let commit = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({ "extraction_id": extraction_id, "commit": true, "auto_match": false }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());
    app.assert_database_count("statement_lines", 2).await;

    NormalizeStatementExtractionJob {
        workspace_id: ws_id,
        extraction_id,
    }
    .handle()
    .await?;
    let staged = staged_reads(ws_id).await?;
    assert_eq!(staged.len(), 1);
    assert_eq!(staged[0].ingestion_state, "normalized");
    assert_eq!(staged[0].open_lines, 2);
    Ok(())
}

#[derive(db::FromRow)]
struct StagedReadRow {
    extraction_id: Uuid,
    ingestion_state: String,
    open_lines: i64,
}

/// The staged reads of a workspace, with the number of their lines that are still open for review.
async fn staged_reads(ws_id: Uuid) -> laravel::Result<Vec<StagedReadRow>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT e.source_extraction_id AS extraction_id, e.ingestion_state,
                    COUNT(i.id) FILTER (WHERE i.ingestion_state = 'normalized') AS open_lines
             FROM ingestion_envelopes e
             LEFT JOIN ingestion_items i ON i.workspace_id = e.workspace_id AND i.envelope_id = e.id
             WHERE e.workspace_id = {ws_id}
             GROUP BY e.id"
        )
        .select_as()
        .await
    })
    .await
}

#[derive(db::FromRow)]
struct ContractLineRow {
    bbox: Option<Value>,
    page: Option<i32>,
    confidence: Option<Decimal>,
    extraction_id: Option<Uuid>,
}

#[laravel::test]
async fn smart_upload_exposes_extraction_poll_and_idempotent_commit(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-contract").await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let fa_id = create_financial_account(ws_id, owner).await?;
    let png_b64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

    let probe = app
        .post("/w/statement-contract/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "filename": "bpi-november.png",
            "content_type": "image/png",
            "data_base64": png_b64,
            "commit": false,
        }))
        .await;
    assert_eq!(probe.status(), 200, "body: {}", probe.text());
    let probe_body: Value = probe.json();
    let extraction_id: Uuid = probe_body["extraction_id"]
        .as_str()
        .expect("extraction_id")
        .parse()
        .unwrap();
    assert_eq!(probe_body["extraction"]["status"], "processing");
    assert_eq!(probe_body["extraction"]["pages"][0]["index"], 0);
    assert_eq!(probe_body["extraction_reused"], false);
    queue.assert_pushed_times::<ExtractStatementJob>(1);

    let repeat_probe = app
        .post("/w/statement-contract/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "filename": "renamed-copy.png",
            "content_type": "image/png",
            "data_base64": png_b64,
            "commit": false,
        }))
        .await;
    assert_eq!(repeat_probe.status(), 200, "body: {}", repeat_probe.text());
    let repeat_body: Value = repeat_probe.json();
    assert_eq!(repeat_body["extraction_id"], extraction_id.to_string());
    assert_eq!(repeat_body["extraction_reused"], true);
    queue.assert_pushed_times::<ExtractStatementJob>(1);

    let forced_probe = app
        .post("/w/statement-contract/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "filename": "fresh-read.png",
            "content_type": "image/png",
            "data_base64": png_b64,
            "commit": false,
            "force_re_read": true,
        }))
        .await;
    assert_eq!(forced_probe.status(), 200, "body: {}", forced_probe.text());
    let forced_body: Value = forced_probe.json();
    let forced_extraction_id: Uuid = forced_body["extraction_id"]
        .as_str()
        .expect("forced extraction_id")
        .parse()
        .unwrap();
    assert_ne!(forced_extraction_id, extraction_id);
    assert_eq!(forced_body["extraction_reused"], false);
    queue.assert_pushed_times::<ExtractStatementJob>(2);

    let poll = app
        .get(format!(
            "/w/statement-contract/reconciliations/extractions/{extraction_id}"
        ))
        .acting_as(&owner_user)
        .await;
    assert_eq!(poll.status(), 200, "body: {}", poll.text());
    let poll_body: Value = poll.json();
    assert_eq!(poll_body["extraction_id"], extraction_id.to_string());
    assert_eq!(poll_body["status"], "processing");
    assert_eq!(poll_body["extraction"]["status"], "processing");

    let early_commit = app
        .post("/w/statement-contract/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }))
        .await;
    assert_eq!(early_commit.status(), 409, "body: {}", early_commit.text());

    let completed = read(
        &[page(0, november_page())],
        &[AccountCandidate {
            id: fa_id,
            name: "BPI Corporate Checking".into(),
            account_mask: Some("****4821".into()),
            currency_code: "PHP".into(),
            is_active: true,
        }],
    );
    assert_eq!(completed.status, ExtractionStatus::Completed);
    let stored_result = db::Json(completed);
    with_admin_context(async move || {
        db::query!(
            "UPDATE statement_extractions
             SET status = 'completed', result = {stored_result}, updated_at = now()
             WHERE workspace_id = {ws_id} AND id = {extraction_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;

    let commit = app
        .post("/w/statement-contract/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());
    let commit_body: Value = commit.json();
    assert_eq!(commit_body["created"], true);
    assert_eq!(commit_body["extraction_id"], extraction_id.to_string());
    assert_eq!(commit_body["extraction"]["lines"].as_array().unwrap().len(), 2);
    let rec_id: Uuid = commit_body["reconciliation_id"].as_str().unwrap().parse().unwrap();

    let line_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM statement_lines WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing count"))
    })
    .await?;
    assert_eq!(line_count, 2);
    let stored_line: ContractLineRow = with_admin_context(async move || {
        db::query!(
            "SELECT bbox, page, confidence, extraction_id FROM statement_lines
             WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}
             ORDER BY transaction_date LIMIT 1"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing statement line"))
    })
    .await?;
    assert_eq!(stored_line.bbox, Some(json!([300, 40, 330, 960])));
    assert_eq!(stored_line.page, Some(0));
    assert_eq!(stored_line.extraction_id, Some(extraction_id));
    assert!(stored_line.confidence.is_some());

    let page_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM reconciliation_statement_pages
             WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing page count"))
    })
    .await?;
    assert_eq!(page_count, 1);

    let repeat = app
        .post("/w/statement-contract/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }))
        .await;
    assert_eq!(repeat.status(), 200, "body: {}", repeat.text());
    let repeat_body: Value = repeat.json();
    assert_eq!(repeat_body["reconciliation_id"], rec_id.to_string());
    assert_eq!(repeat_body["created"], false);
    let repeat_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM statement_lines WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing count"))
    })
    .await?;
    assert_eq!(repeat_count, 2, "repeat extraction commit must not duplicate lines");

    let final_poll = app
        .get(format!(
            "/w/statement-contract/reconciliations/extractions/{extraction_id}"
        ))
        .acting_as(&owner_user)
        .await;
    assert_eq!(final_poll.status(), 200);
    let final_body: Value = final_poll.json();
    assert_eq!(final_body["status"], "completed");
    assert_eq!(final_body["reconciliation_id"], rec_id.to_string());
    assert_eq!(final_body["extraction"]["status"], "completed");

    Ok(())
}

#[laravel::test]
async fn overlapping_same_extraction_commit_requests_are_idempotent(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-concurrent-commit").await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let _queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let fa_id = create_financial_account(ws_id, owner).await?;
    let extraction_id = completed_contract_extraction(ws_id, owner, fa_id).await?;

    let first = app
        .post("/w/statement-concurrent-commit/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }));
    let second = app
        .post("/w/statement-concurrent-commit/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }));
    let (first, second) = tokio::join!(first, second);

    assert_eq!(first.status(), 200, "first body: {}", first.text());
    assert_eq!(second.status(), 200, "second body: {}", second.text());
    let first_body: Value = first.json();
    let second_body: Value = second.json();
    assert_eq!(first_body["reconciliation_id"], second_body["reconciliation_id"]);
    assert_eq!(
        [
            first_body["created"].as_bool().unwrap(),
            second_body["created"].as_bool().unwrap()
        ]
        .into_iter()
        .filter(|created| *created)
        .count(),
        1,
        "one commit must win and the serialized follower must reuse its reconciliation"
    );
    let rec_id: Uuid = first_body["reconciliation_id"].as_str().unwrap().parse().unwrap();
    let line_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM statement_lines WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing count"))
    })
    .await?;
    assert_eq!(
        line_count, 2,
        "overlapping same-extraction commit requests must not duplicate lines"
    );

    Ok(())
}

#[laravel::test]
async fn extraction_commit_locks_the_reconciliation_before_rejecting_existing_statement_lines(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-lock-race").await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let _queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let fa_id = create_financial_account(ws_id, owner).await?;
    let extraction_id = completed_contract_extraction(ws_id, owner, fa_id).await?;
    let rec = with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::create(
            ws_id,
            CreateReconciliationInput {
                financial_account_id: fa_id,
                statement_start_date: Date::new(2026, 11, 1).unwrap(),
                statement_end_date: Date::new(2026, 11, 30).unwrap(),
                beginning_balance: Some(Decimal::from(100_000)),
                statement_ending_balance: Decimal::from(103_749),
            },
        )
        .await
    })
    .await?;

    let rec_id = rec.id;
    with_admin_context(async move || {
        db::query!("CREATE EXTENSION IF NOT EXISTS pgrowlocks")
            .statement()
            .await?;
        Ok(())
    })
    .await?;

    let line_id = str::uuid();
    let transaction_date = Date::new(2026, 11, 4).unwrap();
    let description = "Manual existing line".to_string();
    let amount = Decimal::from(100);
    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "INSERT INTO statement_lines (
                 id, workspace_id, reconciliation_id, transaction_date, description,
                 reference, amount, external_id, is_ignored
             )
             VALUES (
                 {line_id}, {ws_id}, {rec_id}, {transaction_date}, {description},
                 NULL, {amount}, 'manual-existing-line', FALSE
             )"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let commit = app
        .post("/w/statement-lock-race/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }))
        .await;
    assert_eq!(commit.status(), 422, "body: {}", commit.text());
    assert!(
        commit.text().contains("already has statement lines"),
        "body: {}",
        commit.text()
    );

    let update_lock_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint
             FROM pgrowlocks('reconciliations') locks
             JOIN reconciliations rec ON rec.ctid = locks.locked_row
             WHERE rec.id = {rec_id}
               AND 'For Update' = ANY(locks.modes)"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing row lock count"))
    })
    .await?;
    assert_eq!(
        update_lock_count, 1,
        "the emptiness rejection must happen only after the reconciliation row is locked"
    );

    Ok(())
}

#[laravel::test]
async fn extraction_commit_recognizes_staged_shaped_external_ids_without_duplicates(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-cross-path").await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let _queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let fa_id = create_financial_account(ws_id, owner).await?;
    let extraction_id = completed_contract_extraction(ws_id, owner, fa_id).await?;
    let rec = with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::create(
            ws_id,
            CreateReconciliationInput {
                financial_account_id: fa_id,
                statement_start_date: Date::new(2026, 11, 1).unwrap(),
                statement_end_date: Date::new(2026, 11, 30).unwrap(),
                beginning_balance: Some(dec("100000.00")),
                statement_ending_balance: dec("103749.50"),
            },
        )
        .await
    })
    .await?;
    let rec_id = rec.id;

    let first_id = str::uuid();
    let second_id = str::uuid();
    let first_external_id = format!("extraction:{extraction_id}:line:0");
    let second_external_id = format!("extraction:{extraction_id}:line:1");
    let first_bbox = json!([300, 40, 330, 960]);
    let second_bbox = json!([340, 40, 370, 960]);
    let first_date = Date::new(2026, 11, 3).unwrap();
    let second_date = Date::new(2026, 11, 12).unwrap();
    let first_amount = dec("5000.00");
    let second_amount = dec("-1250.50");
    let confidence = dec("0.950");
    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "INSERT INTO statement_lines (
                 id, workspace_id, reconciliation_id, transaction_date, description,
                 reference, amount, external_id, is_ignored, bbox, page, confidence, extraction_id
             )
             VALUES
                 ({first_id}, {ws_id}, {rec_id}, {first_date}, 'Client deposit',
                  NULL, {first_amount}, {first_external_id}, FALSE, {first_bbox}, 0, {confidence}, {extraction_id}),
                 ({second_id}, {ws_id}, {rec_id}, {second_date}, 'MERALCO BILLS PAYMENT',
                  NULL, {second_amount}, {second_external_id}, FALSE, {second_bbox}, 0, {confidence}, {extraction_id})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;

    let commit = app
        .post("/w/statement-cross-path/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());
    let body: Value = commit.json();
    assert_eq!(body["reconciliation_id"], rec_id.to_string());
    assert_eq!(body["created"], false);

    #[derive(db::FromRow)]
    struct CrossPathLineCount {
        count: i64,
        missing_evidence: i64,
    }
    let counts: CrossPathLineCount = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint AS count,
                    COUNT(*) FILTER (WHERE bbox IS NULL OR page IS NULL)::bigint AS missing_evidence
             FROM statement_lines
             WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id}"
        )
        .select_one_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing cross-path line counts"))
    })
    .await?;
    assert_eq!(
        counts.count, 2,
        "exact external-ID recognition must not duplicate cross-path rows"
    );
    assert_eq!(
        counts.missing_evidence, 0,
        "same-extraction bbox/page evidence must survive document refresh"
    );
    Ok(())
}

#[laravel::test]
async fn rejected_and_failed_extractions_cannot_commit(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-terminal-commit").await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let _queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let fa_id = create_financial_account(ws_id, owner).await?;
    let extraction_id = completed_contract_extraction(ws_id, owner, fa_id).await?;

    for (status, reason) in [
        (ExtractionStatus::Rejected, "This doesn't look like a bank statement"),
        (ExtractionStatus::Failed, "The statement couldn't be read"),
    ] {
        let mut terminal = read(
            &[page(0, november_page())],
            &[AccountCandidate {
                id: fa_id,
                name: "BPI Corporate Checking".into(),
                account_mask: Some("****4821".into()),
                currency_code: "PHP".into(),
                is_active: true,
            }],
        );
        terminal.status = status;
        terminal.reasons = vec![reason.to_string()];
        let stored_result = db::Json(terminal);
        let status_raw = status.as_str();
        with_admin_context(async move || {
            db::query!("ALTER TABLE statement_extractions DISABLE TRIGGER statement_extractions_terminal_immutability")
                .statement()
                .await?;
            db::query!(
                "UPDATE statement_extractions
                 SET status = {status_raw}, result = {stored_result}, updated_at = now()
                 WHERE workspace_id = {ws_id} AND id = {extraction_id}"
            )
            .update()
            .await?;
            db::query!("ALTER TABLE statement_extractions ENABLE TRIGGER statement_extractions_terminal_immutability")
                .statement()
                .await?;
            Ok(())
        })
        .await?;

        let commit = app
            .post("/w/statement-terminal-commit/reconciliations/smart-upload")
            .acting_as(&owner_user)
            .json(json!({
                "extraction_id": extraction_id,
                "commit": true,
                "auto_match": false,
            }))
            .await;
        assert_eq!(commit.status(), 422, "{status_raw} body: {}", commit.text());
        assert!(commit.text().contains(reason), "{status_raw} body: {}", commit.text());
    }

    Ok(())
}

#[laravel::test]
async fn extraction_contract_enforces_input_and_authentication_boundaries(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-contract-auth").await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let missing_id = str::uuid();

    let both = app
        .post("/w/statement-contract-auth/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": missing_id,
            "filename": "s.png",
            "content_type": "image/png",
            "data_base64": "iVBORw0KGgo=",
            "commit": true,
        }))
        .await;
    assert_eq!(both.status(), 422);

    let missing = app
        .post("/w/statement-contract-auth/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": missing_id,
            "commit": true,
        }))
        .await;
    assert_eq!(missing.status(), 404);

    let unauthenticated = app
        .get(format!(
            "/w/statement-contract-auth/reconciliations/extractions/{missing_id}"
        ))
        .await;
    assert!(unauthenticated.status() == 302 || unauthenticated.status() == 401);

    Ok(())
}

#[laravel::test]
async fn committed_unbridged_extraction_evidence_survives_purge_for_bridge_recovery(
    app: Application,
) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-committed-purge").await?;
    let owner = owner_id(ws_id).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let _queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let fa_id = create_financial_account(ws_id, owner).await?;
    let extraction_id = completed_contract_extraction(ws_id, owner, fa_id).await?;

    let commit = app
        .post("/w/statement-committed-purge/reconciliations/smart-upload")
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
        }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());
    let rec_id: Uuid = commit.json()["reconciliation_id"].as_str().unwrap().parse().unwrap();

    with_admin_context(async move || {
        db::query!(
            "UPDATE statement_extractions
             SET expires_at = now() - interval '1 minute'
             WHERE workspace_id = {ws_id} AND id = {extraction_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;
    StatementReading::purge_expired().await?;

    assert!(
        StatementReading::find(ws_id, extraction_id).await?.is_some(),
        "committed extraction rows must be retained for provenance"
    );
    let provenance_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM statement_lines
             WHERE workspace_id = {ws_id} AND reconciliation_id = {rec_id} AND extraction_id = {extraction_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing provenance count"))
    })
    .await?;
    assert_eq!(provenance_count, 2);
    let artifact_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM statement_extraction_pages
             WHERE workspace_id = {ws_id} AND extraction_id = {extraction_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing artifact count"))
    })
    .await?;
    assert_eq!(
        artifact_count, 1,
        "completed unbridged extraction pages are retained for bridge recovery"
    );
    let original_retained: bool = with_admin_context(async move || {
        db::query!(
            "SELECT file_data IS NOT NULL FROM statement_extractions
             WHERE workspace_id = {ws_id} AND id = {extraction_id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing extraction row"))
    })
    .await?;
    assert!(
        original_retained,
        "completed unbridged original upload bytes are retained for bridge recovery"
    );

    Ok(())
}

async fn configured_reader(app: &Application, slug: &str) -> laravel::Result<(Uuid, i64)> {
    let ws_id = workspace(app, slug).await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    Ok((ws_id, owner_id(ws_id).await?))
}

async fn upload(ws_id: Uuid, owner: i64, original: &[u8], force_re_read: bool) -> laravel::Result<Uuid> {
    let started = StatementReading::start_with_file_outcome(
        ws_id,
        owner,
        "bpi-november.png",
        "image/png",
        vec![normalize_image(original)?],
        Some(original.to_vec()),
        force_re_read,
    )
    .await?
    .expect("vision is configured");
    Ok(started.extraction_id)
}

async fn stage(ws_id: Uuid, extraction_id: Uuid) -> laravel::Result<()> {
    NormalizeStatementExtractionJob {
        workspace_id: ws_id,
        extraction_id,
    }
    .handle()
    .await
}

/// Moves the start of a read into the past, which runtime SQL must not do.
async fn backdate_read(ws_id: Uuid, extraction_id: Uuid, minutes: i32) -> laravel::Result<()> {
    with_admin_context(async move || {
        db::query!("ALTER TABLE statement_extractions DISABLE TRIGGER statement_extractions_terminal_immutability")
            .statement()
            .await?;
        db::query!(
            "UPDATE statement_extractions SET created_at = now() - make_interval(mins => {minutes})
             WHERE workspace_id = {ws_id} AND id = {extraction_id}"
        )
        .update()
        .await?;
        db::query!("ALTER TABLE statement_extractions ENABLE TRIGGER statement_extractions_terminal_immutability")
            .statement()
            .await?;
        Ok(())
    })
    .await
}

async fn staged_states(ws_id: Uuid) -> laravel::Result<HashMap<Uuid, (String, i64)>> {
    Ok(staged_reads(ws_id)
        .await?
        .into_iter()
        .map(|read| (read.extraction_id, (read.ingestion_state, read.open_lines)))
        .collect())
}

#[laravel::test]
async fn the_newest_read_of_a_file_is_the_one_staged_for_review(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-re-read").await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    let second = upload(ws_id, owner, &original, true).await?;
    backdate_read(ws_id, second, 30).await?;
    StatementReading::run(ws_id, second).await?;
    let other_file = upload(ws_id, owner, &png(400, 501), false).await?;
    StatementReading::run(ws_id, other_file).await?;
    stage(ws_id, other_file).await?;

    stage(ws_id, first).await?;
    stage(ws_id, second).await?;
    let staged = staged_states(ws_id).await?;
    assert_eq!(staged[&first], ("superseded".to_string(), 0));
    assert_eq!(staged[&second], ("normalized".to_string(), 2));
    assert_eq!(staged[&other_file], ("normalized".to_string(), 2));

    let third = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, third).await?;
    let late = upload(ws_id, owner, &original, true).await?;
    backdate_read(ws_id, late, 10).await?;
    StatementReading::run(ws_id, late).await?;
    stage(ws_id, third).await?;
    stage(ws_id, late).await?;
    let staged = staged_states(ws_id).await?;
    assert_eq!(staged[&second], ("superseded".to_string(), 0));
    assert_eq!(staged[&third], ("normalized".to_string(), 2));
    assert_eq!(
        staged[&late],
        ("superseded".to_string(), 0),
        "an older read that is staged last does not replace the newest one"
    );
    Ok(())
}

#[laravel::test]
async fn a_staged_read_with_lines_in_commit_is_not_replaced(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-re-read-commit").await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    stage(ws_id, first).await?;
    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        let item_id: Uuid = db::query!(
            "SELECT id FROM ingestion_items
             WHERE workspace_id = {ws_id} AND extraction_id = {first} ORDER BY row_index LIMIT 1"
        )
        .scalar()
        .await?
        .expect("staged line");
        for state in [CommitState::ReadyToCommit, CommitState::CommitInProgress] {
            let actor = IngestionActor::user(owner, str::uuid());
            IngestionService::transition_commit_state(ws_id, item_id, state, actor, None).await?;
        }
        Ok(())
    })
    .await?;

    let second = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, second).await?;
    stage(ws_id, second).await?;
    let staged = staged_states(ws_id).await?;
    assert_eq!(staged[&first], ("normalized".to_string(), 2));
    assert_eq!(staged[&second], ("normalized".to_string(), 2));
    Ok(())
}

/// Runs `scenario` in a database of its own, where every upload and job has its own connection. The scenario also gets
/// one more connection, for a colleague's open transaction.
async fn in_own_database(
    slug: &str,
    scenario: impl AsyncFnOnce(&Application, Uuid, i64, PgConnection) -> laravel::Result<()>,
) -> laravel::Result<()> {
    let (external_app, database) = external_database::migrated_app("statement_reads").await?;
    let url = external_database::database_url(&database)?;
    let app = external_app.clone();
    let outcome = external_app
        .scope(async move || {
            let (ws_id, owner) = configured_reader(&app, slug).await?;
            let colleague = PgConnection::connect(&url).await?;
            scenario(&app, ws_id, owner, colleague).await
        })
        .await;
    external_database::drop_database(database).await?;
    outcome
}

/// The SQL that opens a transaction and takes the lock that `key` names.
fn hold_key(key: &str) -> String {
    format!("BEGIN; SELECT pg_advisory_xact_lock(hashtextextended('{key}', 0))")
}

#[laravel::test]
async fn two_uploads_of_one_file_at_the_same_moment_share_one_read(_app: Application) -> laravel::Result<()> {
    let slug = "statement-same-moment";
    in_own_database(slug, async |app, ws_id, owner, mut colleague| {
        let owner_user = User::find_or_fail(owner as u64).await?;
        let queue = queue::fake();
        let _http = client::fake().prevent_stray_requests();
        let original = png(400, 500);
        let picture = general_purpose::STANDARD.encode(&original);
        let probe = async || {
            app.post(format!("/w/{slug}/reconciliations/smart-upload"))
                .acting_as(&owner_user)
                .json(json!({
                    "filename": "bpi-november.png",
                    "content_type": "image/png",
                    "data_base64": picture,
                    "commit": false,
                }))
                .await
        };

        let file_sha256 = hex::encode(Sha256::digest(&original));
        colleague
            .batch(&hold_key(&format!("statement-upload:{ws_id}:{file_sha256}")))
            .await?;
        let (first, second, released) = tokio::join!(probe(), probe(), finish_once_waited_for(&mut colleague, 2, ""));
        released?;
        assert_eq!(first.status(), 200, "body: {}", first.text());
        assert_eq!(second.status(), 200, "body: {}", second.text());
        let first: Value = first.json();
        let second: Value = second.json();
        assert!(first["extraction_id"].is_string());
        assert_eq!(first["extraction_id"], second["extraction_id"]);
        queue.assert_pushed_times::<ExtractStatementJob>(1);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn two_reads_of_one_file_staged_at_the_same_moment_leave_the_newest(_app: Application) -> laravel::Result<()> {
    in_own_database(
        "statement-staged-together",
        async |_app, ws_id, owner, mut colleague| {
            let _queue = queue::fake();
            let _http = client::fake()
                .with(
                    "api.openai.com/v1/chat/completions",
                    openai_reply(&november_page().to_string()),
                )
                .prevent_stray_requests();
            let original = png(400, 500);
            let first = upload(ws_id, owner, &original, false).await?;
            StatementReading::run(ws_id, first).await?;
            let second = upload(ws_id, owner, &original, true).await?;
            StatementReading::run(ws_id, second).await?;

            let file_sha256 = hex::encode(Sha256::digest(&original));
            colleague
                .batch(&hold_key(&format!("statement-bridge:{ws_id}:{file_sha256}")))
                .await?;
            let (one, other, released) = tokio::join!(
                stage(ws_id, first),
                stage(ws_id, second),
                finish_once_waited_for(&mut colleague, 2, ""),
            );
            released?;
            one?;
            other?;
            let staged = staged_states(ws_id).await?;
            assert_eq!(staged[&first], ("superseded".to_string(), 0));
            assert_eq!(staged[&second], ("normalized".to_string(), 2));
            Ok(())
        },
    )
    .await
}

#[laravel::test]
async fn staging_a_newer_read_waits_for_a_proposal_on_a_line_of_the_older_one(
    _app: Application,
) -> laravel::Result<()> {
    in_own_database("statement-lock-order", async |_app, ws_id, owner, mut colleague| {
        let _queue = queue::fake();
        let _http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                openai_reply(&november_page().to_string()),
            )
            .prevent_stray_requests();
        let original = png(400, 500);
        let first = upload(ws_id, owner, &original, false).await?;
        StatementReading::run(ws_id, first).await?;
        stage(ws_id, first).await?;
        let second = upload(ws_id, owner, &original, true).await?;
        StatementReading::run(ws_id, second).await?;
        let item_id: Uuid = with_admin_context(async move || {
            db::query!(
                "SELECT id FROM ingestion_items
                 WHERE workspace_id = {ws_id} AND extraction_id = {first} ORDER BY id LIMIT 1"
            )
            .scalar()
            .await
        })
        .await?
        .expect("staged line");

        // As when a proposal is applied: the line is locked, and then an event refers to its envelope.
        colleague
            .batch(&hold_key(&format!("proposal-staging-assignment:{ws_id}:{item_id}")))
            .await?;
        colleague
            .batch(&format!(
                "SELECT id FROM ingestion_items WHERE id = '{item_id}' FOR UPDATE"
            ))
            .await?;
        let refer_to_the_envelope =
            format!("SELECT id FROM ingestion_envelopes WHERE source_extraction_id = '{first}' FOR KEY SHARE");
        let (newer, applied) = tokio::join!(
            stage(ws_id, second),
            finish_once_waited_for(&mut colleague, 1, &refer_to_the_envelope),
        );
        applied?;
        newer?;
        let staged = staged_states(ws_id).await?;
        assert_eq!(staged[&first], ("superseded".to_string(), 0));
        assert_eq!(staged[&second], ("normalized".to_string(), 2));
        Ok(())
    })
    .await
}

#[laravel::test]
async fn an_unfinished_read_is_reused_for_an_hour(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-stalled").await?;
    let queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();
    let original = png(400, 500);
    let first = upload(ws_id, owner, &original, false).await?;

    backdate_read(ws_id, first, 5).await?;
    assert_eq!(upload(ws_id, owner, &original, false).await?, first);
    queue.assert_pushed_times::<ExtractStatementJob>(1);

    backdate_read(ws_id, first, 120).await?;
    assert_ne!(upload(ws_id, owner, &original, false).await?, first);
    queue.assert_pushed_times::<ExtractStatementJob>(2);
    Ok(())
}

#[laravel::test]
async fn a_finished_read_is_reused_for_as_long_as_it_is_kept(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-finished").await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);
    let first = upload(ws_id, owner, &original, false).await?;
    StatementReading::run(ws_id, first).await?;

    backdate_read(ws_id, first, 120).await?;
    assert_eq!(upload(ws_id, owner, &original, false).await?, first);
    Ok(())
}

#[laravel::test]
async fn a_new_read_without_lines_does_not_replace_a_read_with_lines(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-empty-re-read").await?;
    let _queue = queue::fake();
    let mut without_lines = november_page();
    without_lines["lines"] = json!([]);
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(openai_reply(&november_page().to_string()))
                .push(openai_reply(&without_lines.to_string()))
                .push(openai_reply(&november_page().to_string())),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    stage(ws_id, first).await?;
    let empty = upload(ws_id, owner, &original, true).await?;
    backdate_read(ws_id, empty, 30).await?;
    let read = StatementReading::run(ws_id, empty).await?;
    assert_eq!(read.status, ExtractionStatus::Completed);
    assert!(read.lines.is_empty());
    stage(ws_id, empty).await?;
    let staged = staged_states(ws_id).await?;
    assert_eq!(staged[&first], ("normalized".to_string(), 2));
    assert_eq!(staged[&empty], ("normalized".to_string(), 0));
    assert_eq!(
        upload(ws_id, owner, &original, false).await?,
        first,
        "the next upload shows the newest read that has lines"
    );

    let third = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, third).await?;
    stage(ws_id, third).await?;
    let staged = staged_states(ws_id).await?;
    assert_eq!(staged[&first], ("superseded".to_string(), 0));
    assert_eq!(staged[&empty], ("superseded".to_string(), 0));
    assert_eq!(staged[&third], ("normalized".to_string(), 2));
    Ok(())
}

#[laravel::test]
async fn a_read_imported_from_the_upload_card_stays_and_marks_the_lines_of_a_newer_read(
    app: Application,
) -> laravel::Result<()> {
    let slug = "statement-imported-re-read";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    create_financial_account(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    stage(ws_id, first).await?;
    let commit = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({ "extraction_id": first, "commit": true, "auto_match": false }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());

    let second = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, second).await?;
    stage(ws_id, second).await?;
    let staged = staged_states(ws_id).await?;
    assert_eq!(staged[&first], ("normalized".to_string(), 2));
    assert_eq!(staged[&second], ("normalized".to_string(), 2));
    assert_eq!(lines_waiting_after_an_import(ws_id, first).await?, 0);
    assert_eq!(lines_waiting_after_an_import(ws_id, second).await?, 2);
    Ok(())
}

/// How many pictures and files of statements are stored, by the place that holds them.
#[derive(db::FromRow, Debug, PartialEq)]
struct StoredPictures {
    attached: i64,
    read: i64,
    staged: i64,
}

async fn stored_pictures(ws_id: Uuid) -> laravel::Result<StoredPictures> {
    with_admin_context(async move || {
        Ok(db::query!(
            "SELECT (SELECT COUNT(*) FROM reconciliation_statement_documents WHERE workspace_id = {ws_id})
                  + (SELECT COUNT(*) FROM reconciliation_statement_pages WHERE workspace_id = {ws_id}) AS attached,
                    (SELECT COUNT(file_data) FROM statement_extractions WHERE workspace_id = {ws_id})
                  + (SELECT COUNT(*) FROM statement_extraction_pages WHERE workspace_id = {ws_id}) AS read,
                    (SELECT COUNT(data) FROM ingestion_artifacts
                     WHERE workspace_id = {ws_id} AND artifact_kind IN ('original_upload', 'rendered_page')) AS staged"
        )
        .select_one_as()
        .await?
        .expect("one row"))
    })
    .await
}

#[laravel::test]
async fn a_removed_statement_leaves_no_picture_and_no_waiting_line(app: Application) -> laravel::Result<()> {
    let slug = "statement-removed-pictures";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    create_financial_account(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);
    let import = async |extraction_id: Uuid| {
        let sent = app
            .post(format!("/w/{slug}/reconciliations/smart-upload"))
            .acting_as(&owner_user)
            .json(json!({ "extraction_id": extraction_id, "commit": true, "auto_match": false }))
            .await;
        assert_eq!(sent.status(), 200, "body: {}", sent.text());
        sent.json()["reconciliation_id"].as_str().unwrap().to_string()
    };
    let remove = async |reconciliation_id: &str| {
        let removed = app
            .delete(format!(
                "/w/{slug}/reconciliations/{reconciliation_id}/statement-document?clear_lines=true"
            ))
            .acting_as(&owner_user)
            .await;
        assert_eq!(removed.status(), 200, "body: {}", removed.text());
    };
    let none = StoredPictures {
        attached: 0,
        read: 0,
        staged: 0,
    };

    // The statement is removed before the job that stages it has run.
    let read = upload(ws_id, owner, &original, false).await?;
    StatementReading::run(ws_id, read).await?;
    let first = import(read).await;
    remove(&first).await;
    assert_eq!(stored_pictures(ws_id).await?, none);
    StatementReading::run(ws_id, read).await?;
    stage(ws_id, read).await?;
    assert_eq!(stored_pictures(ws_id).await?, none);
    assert!(staged_states(ws_id).await?.is_empty());

    // The same file can be uploaded again. Its reading is still there.
    assert_eq!(upload(ws_id, owner, &original, false).await?, read);
    assert_eq!(import(read).await, first);
    remove(&first).await;
    assert_eq!(stored_pictures(ws_id).await?, none);

    // A new read that is staged, and an older one that it replaced.
    let older = upload(ws_id, owner, &original, true).await?;
    backdate_read(ws_id, older, 60).await?;
    StatementReading::run(ws_id, older).await?;
    stage(ws_id, older).await?;
    let staged = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, staged).await?;
    stage(ws_id, staged).await?;
    assert_eq!(staged_states(ws_id).await?[&older], ("superseded".to_string(), 0));
    import(staged).await;
    remove(&first).await;
    assert_eq!(stored_pictures(ws_id).await?, none);
    assert_eq!(staged_states(ws_id).await?[&staged], ("removed".to_string(), 0));
    Ok(())
}

/// How many open staged lines of a read wait for a review because another read of the file is imported.
async fn lines_waiting_after_an_import(ws_id: Uuid, extraction_id: Uuid) -> laravel::Result<i64> {
    with_admin_context(async move || {
        Ok(db::query!(
            "SELECT COUNT(DISTINCT i.id) FROM ingestion_items i
             JOIN ingestion_events e ON e.workspace_id = i.workspace_id AND e.item_id = i.id
             WHERE i.workspace_id = {ws_id} AND i.extraction_id = {extraction_id}
               AND i.review_state = 'needs_review' AND e.axis = 'review'
               AND strpos(e.reason, 'Another read of this file is already imported into a reconciliation') > 0"
        )
        .scalar()
        .await?
        .unwrap_or(0))
    })
    .await
}

async fn staged_line_ids(ws_id: Uuid, extraction_id: Uuid) -> laravel::Result<Vec<Uuid>> {
    with_admin_context(async move || {
        db::query!(
            "SELECT id FROM ingestion_items
             WHERE workspace_id = {ws_id} AND extraction_id = {extraction_id} ORDER BY row_index"
        )
        .select_as()
        .await
    })
    .await
}

#[laravel::test]
async fn an_import_from_the_upload_card_marks_the_open_lines_of_another_read(app: Application) -> laravel::Result<()> {
    let slug = "statement-import-marks-other";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    create_financial_account(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let mut three_lines = november_page();
    three_lines["lines"].as_array_mut().expect("lines").push(line(
        "2026-11-20",
        "Coffee",
        "-10.00",
        "103739.50",
        [380, 40, 410, 960],
    ));
    three_lines["closing_balance"] = json!("103739.50");
    three_lines["total_debits"] = json!("1260.50");
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            client::sequence()
                .push(openai_reply(&november_page().to_string()))
                .push(openai_reply(&three_lines.to_string()))
                .push(openai_reply(&november_page().to_string())),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    stage(ws_id, first).await?;
    let second = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, second).await?;
    stage(ws_id, second).await?;
    let other_file = upload(ws_id, owner, &png(400, 501), false).await?;
    StatementReading::run(ws_id, other_file).await?;
    stage(ws_id, other_file).await?;

    let lines = staged_line_ids(ws_id, second).await?;
    let [ready, waiting, rejected] = lines[..] else {
        panic!("three staged lines, not {}", lines.len());
    };
    let reviewed = [
        (ready, ReviewState::Ready),
        (waiting, ReviewState::NeedsReview),
        (rejected, ReviewState::Rejected),
    ];
    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        for (item_id, state) in reviewed {
            let actor = IngestionActor::user(owner, str::uuid());
            IngestionService::transition_review_state(ws_id, item_id, state, actor, None).await?;
        }
        Ok(())
    })
    .await?;

    let commit = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({ "extraction_id": first, "commit": true, "auto_match": false }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());
    assert_eq!(lines_waiting_after_an_import(ws_id, second).await?, 2);
    assert_eq!(lines_waiting_after_an_import(ws_id, other_file).await?, 0);
    let rejected_state: Option<String> = with_admin_context(async move || {
        db::query!("SELECT review_state FROM ingestion_items WHERE workspace_id = {ws_id} AND id = {rejected}")
            .scalar()
            .await
    })
    .await?;
    assert_eq!(rejected_state.as_deref(), Some("rejected"));
    Ok(())
}

#[laravel::test]
async fn an_import_and_the_staging_of_another_read_at_the_same_moment_leave_a_mark(
    _app: Application,
) -> laravel::Result<()> {
    let slug = "statement-import-while-staged";
    in_own_database(slug, async |app, ws_id, owner, mut colleague| {
        create_financial_account(ws_id, owner).await?;
        let owner_user = User::find_or_fail(owner as u64).await?;
        let _queue = queue::fake();
        let _http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                openai_reply(&november_page().to_string()),
            )
            .prevent_stray_requests();
        let original = png(400, 500);
        let first = upload(ws_id, owner, &original, false).await?;
        StatementReading::run(ws_id, first).await?;
        let second = upload(ws_id, owner, &original, true).await?;
        StatementReading::run(ws_id, second).await?;

        let file_sha256 = hex::encode(Sha256::digest(&original));
        colleague
            .batch(&hold_key(&format!("statement-bridge:{ws_id}:{file_sha256}")))
            .await?;
        let import = async {
            app.post(format!("/w/{slug}/reconciliations/smart-upload"))
                .acting_as(&owner_user)
                .json(json!({ "extraction_id": first, "commit": true, "auto_match": false }))
                .await
        };
        let (imported, staged, released) = tokio::join!(
            import,
            stage(ws_id, second),
            finish_once_waited_for(&mut colleague, 2, "")
        );
        released?;
        staged?;
        assert_eq!(imported.status(), 200, "body: {}", imported.text());
        assert_eq!(lines_waiting_after_an_import(ws_id, second).await?, 2);
        Ok(())
    })
    .await
}

/// Sets the staged lines of a read ready to commit. Returns their envelope and their IDs.
async fn ready_to_commit(ws_id: Uuid, owner: i64, extraction_id: Uuid) -> laravel::Result<(Uuid, Vec<Uuid>)> {
    let item_ids = staged_line_ids(ws_id, extraction_id).await?;
    let ids = item_ids.clone();
    let envelope_id = with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        let actor = IngestionActor::user(owner, str::uuid());
        for item_id in ids {
            IngestionService::transition_review_state(ws_id, item_id, ReviewState::Ready, actor, None).await?;
            IngestionService::transition_commit_state(ws_id, item_id, CommitState::ReadyToCommit, actor, None).await?;
        }
        db::query!(
            "SELECT id FROM ingestion_envelopes
             WHERE workspace_id = {ws_id} AND source_extraction_id = {extraction_id}"
        )
        .scalar()
        .await
    })
    .await?
    .expect("envelope");
    Ok((envelope_id, item_ids))
}

async fn permit_staged_commits(ws_id: Uuid, owner: i64) -> laravel::Result<()> {
    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        let actor = IngestionActor::user(owner, str::uuid());
        for mode in [CompatibilityMode::ShadowStaging, CompatibilityMode::StagingOptional] {
            CompatibilityService::set_mode(ws_id, WorkspaceRole::Owner, mode, actor, None).await?;
        }
        Ok(())
    })
    .await
}

async fn november_reconciliation(ws_id: Uuid, account_id: Uuid) -> laravel::Result<Uuid> {
    let id = str::uuid();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO reconciliations
             (id, workspace_id, financial_account_id, statement_start_date, statement_end_date, statement_ending_balance)
             VALUES ({id}, {ws_id}, {account_id}, '2026-11-01', '2026-11-30', 0)"
        )
        .insert()
        .await
    })
    .await?;
    Ok(id)
}

async fn statement_line_count(ws_id: Uuid) -> laravel::Result<i64> {
    with_admin_context(async move || {
        Ok(
            db::query!("SELECT COUNT(*) FROM statement_lines WHERE workspace_id = {ws_id}")
                .scalar()
                .await?
                .unwrap_or(0),
        )
    })
    .await
}

#[laravel::test]
async fn staged_lines_that_another_read_of_the_file_imported_are_not_added_again(
    app: Application,
) -> laravel::Result<()> {
    let slug = "statement-staged-after-import";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    create_financial_account(ws_id, owner).await?;
    permit_staged_commits(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    let second = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, second).await?;
    stage(ws_id, second).await?;
    let other_file = upload(ws_id, owner, &png(400, 501), false).await?;
    StatementReading::run(ws_id, other_file).await?;
    stage(ws_id, other_file).await?;

    let import = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({ "extraction_id": first, "commit": true, "auto_match": false }))
        .await;
    assert_eq!(import.status(), 200, "body: {}", import.text());
    let reconciliation_id = import.json()["reconciliation_id"].clone();
    let commit = async |read: Uuid| {
        let (envelope_id, item_ids) = ready_to_commit(ws_id, owner, read).await?;
        Ok::<_, laravel::Error>(
            app.post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                .acting_as(&owner_user)
                .json(json!({
                    "envelope_id": envelope_id,
                    "reconciliation_id": reconciliation_id,
                    "item_ids": item_ids,
                }))
                .await,
        )
    };

    let refused = commit(second).await?;
    assert_eq!(refused.status(), 200, "body: {}", refused.text());
    assert_eq!(refused.json()["commit"]["failed"], json!(2), "{}", refused.text());
    assert_eq!(statement_line_count(ws_id).await?, 2);

    let equal_rows = commit(other_file).await?;
    assert_eq!(equal_rows.status(), 200, "body: {}", equal_rows.text());
    assert_eq!(equal_rows.json()["commit"]["inserted"], json!(2));
    assert_eq!(statement_line_count(ws_id).await?, 4);

    stage(ws_id, first).await?;
    let own_lines = commit(first).await?;
    assert_eq!(own_lines.status(), 200, "body: {}", own_lines.text());
    assert_eq!(own_lines.json()["commit"]["existing"], json!(2));
    assert_eq!(statement_line_count(ws_id).await?, 4);
    Ok(())
}

#[laravel::test]
async fn a_read_is_not_imported_elsewhere_after_staged_lines_of_the_file_are_committed(
    app: Application,
) -> laravel::Result<()> {
    let slug = "statement-import-after-staged";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    let account_id = create_financial_account(ws_id, owner).await?;
    permit_staged_commits(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);
    let first = upload(ws_id, owner, &original, false).await?;
    StatementReading::run(ws_id, first).await?;
    let second = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, second).await?;
    stage(ws_id, second).await?;
    let (envelope_id, item_ids) = ready_to_commit(ws_id, owner, second).await?;
    let reconciliation_id = november_reconciliation(ws_id, account_id).await?;
    let committed = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&owner_user)
        .json(json!({
            "envelope_id": envelope_id,
            "reconciliation_id": reconciliation_id,
            "item_ids": item_ids,
        }))
        .await;
    assert_eq!(committed.status(), 200, "body: {}", committed.text());

    let refused = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({
            "extraction_id": first,
            "commit": true,
            "auto_match": false,
            "statement_start_date": "2026-12-01",
            "statement_end_date": "2026-12-31",
        }))
        .await;
    assert_eq!(refused.status(), 409, "body: {}", refused.text());
    let refused = refused.json();
    assert_eq!(refused["reconciliation_id"], reconciliation_id.to_string());
    let message = refused["message"].as_str().expect("message");
    assert!(
        message.ends_with(
            "It has lines that were committed from the review list and stay there, so continue in that reconciliation."
        ),
        "{message}"
    );
    assert_eq!(statement_line_count(ws_id).await?, 2);
    Ok(())
}

#[laravel::test]
async fn a_file_can_be_imported_again_after_the_reconciliation_of_its_staged_lines_is_cancelled(
    app: Application,
) -> laravel::Result<()> {
    let slug = "statement-cancelled-staged";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    let account_id = create_financial_account(ws_id, owner).await?;
    permit_staged_commits(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let post = async |path: String, body: Value| {
        let sent = app
            .post(format!("/w/{slug}/{path}"))
            .acting_as(&owner_user)
            .json(body)
            .await;
        assert_eq!(sent.status(), 200, "{path}: {}", sent.text());
        sent.json()
    };
    let original = png(400, 500);
    let read = upload(ws_id, owner, &original, false).await?;
    StatementReading::run(ws_id, read).await?;
    stage(ws_id, read).await?;
    let (envelope_id, item_ids) = ready_to_commit(ws_id, owner, read).await?;
    let cancelled = november_reconciliation(ws_id, account_id).await?;
    let commit = json!({ "envelope_id": envelope_id, "reconciliation_id": cancelled, "item_ids": item_ids });
    post("ingestion/reconciliation-commits".into(), commit).await;

    post(format!("reconciliations/{cancelled}/cancel"), json!({})).await;
    let none = StoredPictures {
        attached: 0,
        read: 0,
        staged: 0,
    };
    assert_eq!(stored_pictures(ws_id).await?, none);

    // The kept reading, and a new one, can both be used for the same month.
    assert_eq!(upload(ws_id, owner, &original, false).await?, read);
    let import = |extraction_id: Uuid| json!({ "extraction_id": extraction_id, "commit": true, "auto_match": false });
    let imported = post("reconciliations/smart-upload".into(), import(read)).await;
    assert_eq!(imported["created"], true);
    assert_ne!(imported["reconciliation_id"], cancelled.to_string());
    assert_eq!(statement_line_count(ws_id).await?, 4);
    let second = imported["reconciliation_id"].as_str().unwrap();
    post(format!("reconciliations/{second}/cancel"), json!({})).await;

    let new_read = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, new_read).await?;
    stage(ws_id, new_read).await?;
    assert_eq!(lines_waiting_after_an_import(ws_id, new_read).await?, 0);
    let imported = post("reconciliations/smart-upload".into(), import(new_read)).await;
    assert_eq!(imported["created"], true);
    assert_eq!(statement_line_count(ws_id).await?, 6);
    Ok(())
}

#[laravel::test]
async fn an_import_and_a_staged_commit_of_two_reads_at_the_same_moment_store_the_lines_once(
    _app: Application,
) -> laravel::Result<()> {
    let slug = "statement-import-while-committed";
    in_own_database(slug, async |app, ws_id, owner, mut colleague| {
        let account_id = create_financial_account(ws_id, owner).await?;
        permit_staged_commits(ws_id, owner).await?;
        let reconciliation_id = november_reconciliation(ws_id, account_id).await?;
        let owner_user = User::find_or_fail(owner as u64).await?;
        let _queue = queue::fake();
        let _http = client::fake()
            .with(
                "api.openai.com/v1/chat/completions",
                openai_reply(&november_page().to_string()),
            )
            .prevent_stray_requests();
        let original = png(400, 500);
        let first = upload(ws_id, owner, &original, false).await?;
        StatementReading::run(ws_id, first).await?;
        let second = upload(ws_id, owner, &original, true).await?;
        StatementReading::run(ws_id, second).await?;
        stage(ws_id, second).await?;
        let (envelope_id, item_ids) = ready_to_commit(ws_id, owner, second).await?;

        let file_sha256 = hex::encode(Sha256::digest(&original));
        colleague
            .batch(&hold_key(&format!("statement-bridge:{ws_id}:{file_sha256}")))
            .await?;
        let import = async {
            app.post(format!("/w/{slug}/reconciliations/smart-upload"))
                .acting_as(&owner_user)
                .json(json!({ "extraction_id": first, "commit": true, "auto_match": false }))
                .await
        };
        let commit = async {
            app.post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                .acting_as(&owner_user)
                .json(json!({
                    "envelope_id": envelope_id,
                    "reconciliation_id": reconciliation_id,
                    "item_ids": item_ids,
                }))
                .await
        };
        let (imported, committed, released) =
            tokio::join!(import, commit, finish_once_waited_for(&mut colleague, 2, ""));
        released?;
        let statuses = [imported.status().as_u16(), committed.status().as_u16()];
        assert!(
            matches!(statuses, [200, 422] | [422, 200]),
            "{} {}",
            imported.text(),
            committed.text()
        );
        assert_eq!(statement_line_count(ws_id).await?, 2);
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_read_with_a_committed_line_marks_the_lines_of_a_newer_read(app: Application) -> laravel::Result<()> {
    let slug = "statement-staged-commit-marks";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    create_financial_account(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    stage(ws_id, first).await?;
    let commit = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({ "extraction_id": first, "commit": true, "auto_match": false }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());
    let reconciliation_id: Uuid = commit.json()["reconciliation_id"]
        .as_str()
        .expect("id")
        .parse()
        .unwrap();
    let item_id = staged_line_ids(ws_id, first).await?[0];
    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        let actor = IngestionActor::user(owner, str::uuid());
        for mode in [CompatibilityMode::ShadowStaging, CompatibilityMode::StagingOptional] {
            CompatibilityService::set_mode(ws_id, WorkspaceRole::Owner, mode, actor, None).await?;
        }
        IngestionService::transition_review_state(ws_id, item_id, ReviewState::Ready, actor, None).await?;
        IngestionService::transition_commit_state(ws_id, item_id, CommitState::ReadyToCommit, actor, None).await?;
        let envelope_id = db::query!("SELECT envelope_id FROM ingestion_items WHERE id = {item_id}")
            .scalar()
            .await?
            .expect("envelope");
        let input = StagedReconciliationCommitInput {
            workspace_id: ws_id,
            envelope_id,
            reconciliation_id,
            item_ids: vec![item_id],
        };
        let committed = StagedReconciliationCommitService::commit(input, actor).await?;
        assert_eq!(committed.existing, 1);
        // Staged commits have not always written the reconciliation on the read.
        db::query!(
            "UPDATE statement_extractions SET reconciliation_id = NULL WHERE workspace_id = {ws_id} AND id = {first}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;

    let second = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, second).await?;
    stage(ws_id, second).await?;
    assert_eq!(lines_waiting_after_an_import(ws_id, second).await?, 2);
    Ok(())
}

#[laravel::test]
async fn the_review_list_shows_each_line_of_a_file_once_after_a_new_read(app: Application) -> laravel::Result<()> {
    let slug = "statement-listed-once";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let original = png(400, 500);

    let first = upload(ws_id, owner, &original, false).await?;
    backdate_read(ws_id, first, 60).await?;
    StatementReading::run(ws_id, first).await?;
    stage(ws_id, first).await?;
    let replaced = staged_line_ids(ws_id, first).await?;
    let second = upload(ws_id, owner, &original, true).await?;
    StatementReading::run(ws_id, second).await?;
    stage(ws_id, second).await?;
    permit_staged_commits(ws_id, owner).await?;

    let listed = async |query: String| {
        let response = app
            .get(format!("/w/{slug}/ingestion/items{query}"))
            .acting_as(&owner_user)
            .await;
        assert_eq!(response.status(), 200, "body: {}", response.text());
        let mut ids: Vec<Uuid> = response.json()["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|item| item["id"].as_str().expect("id").parse().unwrap())
            .collect();
        ids.sort();
        ids
    };
    let mut newest = staged_line_ids(ws_id, second).await?;
    newest.sort();
    assert_eq!(listed(String::new()).await, newest);

    let replaced_id = replaced[0];
    let old_envelope: Uuid = with_admin_context(async move || {
        db::query!("SELECT envelope_id FROM ingestion_items WHERE workspace_id = {ws_id} AND id = {replaced_id}")
            .scalar()
            .await
    })
    .await?
    .expect("envelope");
    assert!(listed(format!("?envelope_id={old_envelope}")).await.is_empty());
    Ok(())
}

#[laravel::test]
async fn the_rows_of_a_statement_are_open_work_only_while_they_can_be_committed(
    app: Application,
) -> laravel::Result<()> {
    let slug = "statement-equal-lines";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    create_financial_account(ws_id, owner).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let mut reading = november_page();
    let withdrawal = |balance: &str, bbox| line("2026-11-12", "ATM withdrawal", "-1000.00", balance, bbox);
    reading["lines"][1] = withdrawal("104000.00", [340, 40, 370, 960]);
    reading["lines"]
        .as_array_mut()
        .expect("lines")
        .push(withdrawal("103000.00", [380, 40, 410, 960]));
    reading["total_debits"] = json!("2,000.00");
    reading["closing_balance"] = json!("103,000.00");
    let _queue = queue::fake();
    let _http = client::fake()
        .with("api.openai.com/v1/chat/completions", openai_reply(&reading.to_string()))
        .prevent_stray_requests();
    let id = upload(ws_id, owner, &png(400, 500), false).await?;
    StatementReading::run(ws_id, id).await?;
    stage(ws_id, id).await?;

    // The open rows in all, then the unmatched lines, the duplicates and the rows without details.
    let open = async || {
        let overview = app
            .get(format!("/w/{slug}/assistant/exceptions"))
            .acting_as(&owner_user)
            .await
            .json();
        let reports = &overview["reports"];
        [&overview, &reports[0], &reports[1], &reports[2]].map(|counted| counted["total_count"].as_i64())
    };
    assert_eq!(open().await, [0, 0, 0, 0].map(Some));
    permit_staged_commits(ws_id, owner).await?;
    assert_eq!(open().await, [3, 0, 2, 3].map(Some));
    with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
        let (mode, actor) = (
            CompatibilityMode::ShadowStaging,
            IngestionActor::user(owner, str::uuid()),
        );
        CompatibilityService::set_mode(ws_id, WorkspaceRole::Owner, mode, actor, None).await
    })
    .await?;

    let commit = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({ "extraction_id": id, "commit": true, "auto_match": false }))
        .await;
    assert_eq!(commit.status(), 200, "body: {}", commit.text());
    assert_eq!(open().await, [3, 3, 0, 0].map(Some));
    Ok(())
}

#[laravel::test]
async fn expired_statement_extractions_are_purged(app: Application) -> laravel::Result<()> {
    let ws_id = workspace(&app, "statement-purge").await?;
    let conn = connection(ws_id, "openai", None, true).await?;
    let vision = model(ws_id, conn, "gpt-4.1-mini", json!(["vision"])).await?;
    set_default(ws_id, "vision", &[vision]).await?;
    let owner = owner_id(ws_id).await?;
    let _queue = queue::fake();
    let _http = client::fake().prevent_stray_requests();

    let id = StatementReading::start(
        ws_id,
        owner,
        "purge.png",
        "image/png",
        vec![normalize_image(&png(400, 400))?],
    )
    .await?
    .expect("vision is configured");

    with_admin_context(async move || {
        db::query!(
            "UPDATE statement_extractions
             SET expires_at = now() - interval '1 minute'
             WHERE workspace_id = {ws_id} AND id = {id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;

    StatementReading::purge_expired().await?;
    assert!(StatementReading::find(ws_id, id).await?.is_none());
    let page_count: i64 = with_admin_context(async move || {
        db::query!(
            "SELECT COUNT(*)::bigint FROM statement_extraction_pages
             WHERE workspace_id = {ws_id} AND extraction_id = {id}"
        )
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("missing page count"))
    })
    .await?;
    assert_eq!(page_count, 0);

    Ok(())
}

#[laravel::test]
async fn a_statement_that_nobody_imports_loses_its_file_after_30_days(app: Application) -> laravel::Result<()> {
    let slug = "statement-unconfirmed";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    create_financial_account(ws_id, owner).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let days = |days: i32| days * 24 * 60;

    // One read is staged, and one was never staged.
    let staged = upload(ws_id, owner, &png(400, 500), false).await?;
    StatementReading::run(ws_id, staged).await?;
    stage(ws_id, staged).await?;
    let unstaged = upload(ws_id, owner, &png(410, 500), false).await?;
    StatementReading::run(ws_id, unstaged).await?;
    let before = stored_pictures(ws_id).await?;
    for read in [staged, unstaged] {
        backdate_read(ws_id, read, days(29)).await?;
    }
    purge_unconfirmed_statements().await?;
    assert_eq!(stored_pictures(ws_id).await?, before);

    for read in [staged, unstaged] {
        backdate_read(ws_id, read, days(30)).await?;
    }
    purge_unconfirmed_statements().await?;
    let none = StoredPictures {
        attached: 0,
        read: 0,
        staged: 0,
    };
    assert_eq!(stored_pictures(ws_id).await?, none);
    assert_eq!(staged_states(ws_id).await?[&staged], ("removed".to_string(), 0));

    // An imported statement keeps its file.
    let imported = upload(ws_id, owner, &png(420, 500), false).await?;
    StatementReading::run(ws_id, imported).await?;
    stage(ws_id, imported).await?;
    let sent = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&User::find_or_fail(owner as u64).await?)
        .json(json!({ "extraction_id": imported, "commit": true, "auto_match": false }))
        .await;
    assert_eq!(sent.status(), 200, "body: {}", sent.text());
    backdate_read(ws_id, imported, days(31)).await?;
    let before = stored_pictures(ws_id).await?;
    purge_unconfirmed_statements().await?;
    assert_eq!(stored_pictures(ws_id).await?, before);
    Ok(())
}

#[laravel::test]
async fn a_statement_with_a_line_in_a_proposal_or_in_the_books_keeps_its_file(app: Application) -> laravel::Result<()> {
    let (ws_id, owner) = configured_reader(&app, "statement-in-use").await?;
    create_financial_account(ws_id, owner).await?;
    let _queue = queue::fake();
    let _http = client::fake()
        .with(
            "api.openai.com/v1/chat/completions",
            openai_reply(&november_page().to_string()),
        )
        .prevent_stray_requests();
    let read = upload(ws_id, owner, &png(400, 500), false).await?;
    StatementReading::run(ws_id, read).await?;
    stage(ws_id, read).await?;
    backdate_read(ws_id, read, 40 * 24 * 60).await?;
    let before = stored_pictures(ws_id).await?;
    let set_first_line = async |review_state: &'static str, commit_state: &'static str| {
        with_admin_context(async move || {
            db::query!("ALTER TABLE ingestion_items DISABLE TRIGGER USER")
                .statement()
                .await?;
            db::query!(
                "UPDATE ingestion_items SET review_state = {review_state}, commit_state = {commit_state}
                 WHERE id = (SELECT id FROM ingestion_items
                             WHERE workspace_id = {ws_id} AND extraction_id = {read} ORDER BY row_index LIMIT 1)"
            )
            .update()
            .await?;
            db::query!("ALTER TABLE ingestion_items ENABLE TRIGGER USER")
                .statement()
                .await?;
            Ok(())
        })
        .await
    };
    for (review_state, commit_state) in [("proposal_open", "not_ready"), ("ready", "commit_in_progress")] {
        set_first_line(review_state, commit_state).await?;
        purge_unconfirmed_statements().await?;
        assert_eq!(stored_pictures(ws_id).await?, before, "{review_state} {commit_state}");
    }
    Ok(())
}

#[laravel::test]
async fn a_statement_in_another_currency_than_the_account_is_refused(app: Application) -> laravel::Result<()> {
    let slug = "statement-currency";
    let (ws_id, owner) = configured_reader(&app, slug).await?;
    let owner_user = User::find_or_fail(owner as u64).await?;
    let fa_id = create_financial_account(ws_id, owner).await?;
    let _queue = queue::fake();
    let extraction_id = completed_contract_extraction_with(ws_id, owner, fa_id, |read| {
        read.account.currency_code = Some("USD".into());
    })
    .await?;

    let refused = app
        .post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(&owner_user)
        .json(json!({ "extraction_id": extraction_id, "commit": true, "financial_account_id": fa_id }))
        .await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["message"],
        "This statement is in USD, but BPI Corporate Checking is in PHP. Choose an account in USD."
    );
    app.assert_database_count("reconciliations", 0).await;
    Ok(())
}

#[laravel::test]
async fn a_failed_check_turns_automatic_matching_off_unless_the_request_asks_for_it(
    app: Application,
) -> laravel::Result<()> {
    use app::accounting::{CreateJournalInput, JournalLineInput, JournalService, TransactionKind};

    for (slug, check_passed, auto_match, expected) in [
        ("statement-check-passed", true, None, 1),
        ("statement-check-failed", false, None, 0),
        ("statement-check-asked", false, Some(true), 1),
    ] {
        let (ws_id, owner) = configured_reader(&app, slug).await?;
        let owner_user = User::find_or_fail(owner as u64).await?;
        let fa_id = create_financial_account(ws_id, owner).await?;
        with_workspace_context(ws_id, Some(owner), WorkspaceRole::Owner, async move |_ctx| {
            let account = async |number: &'static str| -> laravel::Result<Uuid> {
                Ok(
                    db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {number}")
                        .scalar()
                        .await?
                        .expect("account"),
                )
            };
            let line = |account_id, debit: &str, credit: &str| JournalLineInput {
                account_id,
                description: None,
                debit: dec(debit),
                credit: dec(credit),
                party_id: None,
                tax_code_id: None,
                dimension_id: None,
            };
            let input = CreateJournalInput {
                entry_date: "2026-11-03".parse()?,
                transaction_type: TransactionKind::Journal,
                description: "Client deposit".into(),
                reference: None,
                currency_code: "PHP".into(),
                exchange_rate: None,
                party_id: None,
                idempotency_key: None,
                lines: vec![
                    line(account("10200").await?, "5000.00", "0"),
                    line(account("40100").await?, "0", "5000.00"),
                ],
            };
            JournalService::create_journal(ws_id, "PHP", owner, input, true).await?;
            Ok(())
        })
        .await?;
        let _queue = queue::fake();
        let extraction_id = completed_contract_extraction_with(ws_id, owner, fa_id, |read| {
            let balance = read.checks.iter_mut().find(|check| check.name == "balance_equation");
            balance.expect("the balance check").passed = check_passed;
        })
        .await?;

        let mut payload = json!({ "extraction_id": extraction_id, "commit": true });
        if let Some(auto_match) = auto_match {
            payload["auto_match"] = json!(auto_match);
        }
        let committed = app
            .post(format!("/w/{slug}/reconciliations/smart-upload"))
            .acting_as(&owner_user)
            .json(payload)
            .await;
        assert_eq!(committed.status(), 200, "{slug}: {}", committed.text());
        assert_eq!(committed.json()["matched_count"], expected, "{slug}");
    }
    Ok(())
}
