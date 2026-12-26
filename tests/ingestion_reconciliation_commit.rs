use app::accounting::reconciliation::{
    ExtractedStatementLineDisposition, ExtractedStatementLineInput, ReconciliationService,
    ReconfigureReconciliationInput,
};
use app::accounting::{CreateJournalInput, JournalLineInput, JournalService, PeriodCloseService, TransactionKind};
use app::ingestion::compatibility::{CompatibilityMode, CompatibilityService};
use app::ingestion::reconciliation_commit::{StagedReconciliationCommitInput, StagedReconciliationCommitService};
use app::ingestion::{CommitState, IngestionActor, IngestionService, ReviewState};
use app::jobs::NormalizeStatementExtractionJob;
use app::models::{User, WorkspaceRole};
use app::statement_reading::extraction::{
    AccountInfo, Balances, Classification, Confidence, DocumentType, ExtractedLine, ExtractionPage, ExtractionSource,
    ExtractionStatus, PageReading, Period, StatementExtraction,
};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

async fn create_user(email: &str) -> User {
    let password = Password::from("ReconcileBridge!2026");
    create!(User {
        name: "Reconciliation Bridge Owner",
        email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
    .expect("create user")
}

async fn add_member(workspace_id: Uuid, user_id: i64, role: WorkspaceRole) {
    let id = str::uuid();
    let role_str = role.as_str().to_string();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({id}, {workspace_id}, {user_id}, {role_str})"
        )
        .insert()
        .await
    })
    .await
    .expect("add workspace member");
}

async fn workspace(app: &Application, slug: &str) -> (Uuid, User) {
    let user = create_user(&format!("{slug}@example.com")).await;
    let response = app
        .post("/workspaces")
        .acting_as(&user)
        .json(json!({
            "name": slug,
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "coa_preset": "philippines_smb",
        }))
        .await;
    response.assert_status(201);
    let workspace_id = response.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
    (workspace_id, user)
}

fn actor(user_id: i64) -> IngestionActor {
    IngestionActor::user(user_id, str::uuid())
}

async fn enable_staging(workspace_id: Uuid, user_id: i64) -> laravel::Result<()> {
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        for mode in [CompatibilityMode::ShadowStaging, CompatibilityMode::StagingOptional] {
            CompatibilityService::set_mode(workspace_id, WorkspaceRole::Owner, mode, actor(user_id), None).await?;
        }
        Ok(())
    })
    .await
}

async fn financial_account(workspace_id: Uuid, _user_id: i64) -> laravel::Result<Uuid> {
    financial_account_on_ledger(workspace_id, "10200").await
}

async fn financial_account_on_ledger(workspace_id: Uuid, number: &str) -> laravel::Result<Uuid> {
    let account_number = number.to_string();
    let ledger_account: Option<Uuid> =
        db::query!("SELECT id FROM accounts WHERE workspace_id = {workspace_id} AND account_number = {account_number}")
            .scalar()
            .await?;
    let ledger_account = ledger_account.ok_or_else(|| laravel::Error::msg("bank ledger account missing"))?;
    let id = str::uuid();
    db::query!(
        "INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
         VALUES ({id}, {workspace_id}, {ledger_account}, 'Reconciliation Bridge Bank', 'bank', 'PHP')"
    )
    .insert()
    .await?;
    Ok(id)
}

async fn reconciliation(workspace_id: Uuid, user_id: i64, financial_account_id: Uuid) -> laravel::Result<Uuid> {
    let id = str::uuid();
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "INSERT INTO reconciliations
             (id, workspace_id, financial_account_id, statement_start_date, statement_end_date, statement_ending_balance)
             VALUES ({id}, {workspace_id}, {financial_account_id}, '2025-11-01', '2025-11-30', 0)"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(id)
}

fn line(index: i32, amount: &str) -> ExtractedLine {
    ExtractedLine {
        page: 0,
        bbox: Some([100 + (index % 40) * 20, 50, 112 + (index % 40) * 20, 950]),
        transaction_date: "2025-11-03".parse().unwrap(),
        description: format!("Line {index}"),
        reference: Some(format!("REF{index}")),
        amount: amount.to_string(),
        running_balance: None,
        confidence: 0.91,
        flags: Vec::new(),
    }
}

fn completed_result(lines: Vec<ExtractedLine>, account_id: Uuid) -> StatementExtraction {
    StatementExtraction {
        status: ExtractionStatus::Completed,
        source: ExtractionSource::Vision,
        model: Some("claude-sonnet-5-5".to_string()),
        prompt_version: "statement-v1".to_string(),
        confidence: Confidence::High,
        classification: Classification {
            is_statement: true,
            document_type: Some(DocumentType::BankStatement),
            score: 0.98,
        },
        account: AccountInfo {
            currency_code: Some("PHP".to_string()),
            financial_account_id: Some(account_id),
            financial_account_name: Some("Reconciliation Bridge Bank".to_string()),
            ..AccountInfo::default()
        },
        period: Period::default(),
        balances: Balances::default(),
        pages: vec![ExtractionPage {
            index: 0,
            width: 1000,
            height: 1400,
            read: true,
        }],
        lines,
        checks: Vec::new(),
        reasons: Vec::new(),
    }
}

async fn seed_extraction(workspace_id: Uuid, user_id: i64, result: StatementExtraction) -> laravel::Result<Uuid> {
    let original = format!("original-bytes-{}", str::uuid());
    seed_extraction_of_file(workspace_id, user_id, result, &original).await
}

async fn seed_extraction_of_file(
    workspace_id: Uuid,
    user_id: i64,
    result: StatementExtraction,
    original: &str,
) -> laravel::Result<Uuid> {
    let extraction_id = str::uuid();
    let original = original.as_bytes().to_vec();
    let file_sha256 = hex::encode(Sha256::digest(&original));
    let filename = format!("reconciliation-bridge-{extraction_id}.jpg");
    let content_type = "image/jpeg".to_string();
    let result_model = result.model.clone();
    let result_prompt_version = result.prompt_version.clone();
    let stored_result = db::Json(result.clone());
    let stored_page_result = db::Json(PageReading {
        document_type: DocumentType::BankStatement,
        is_statement: true,
        statement_score: 0.98,
        institution_name: None,
        account_name: None,
        account_mask_last4: None,
        currency_code: result.account.currency_code.clone(),
        period_start: None,
        period_end: None,
        opening_balance: None,
        closing_balance: None,
        total_credits: None,
        total_debits: None,
        lines: Vec::new(),
    });
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let extraction_status = "completed".to_string();
        let page_status = "completed".to_string();
        let page_count = 1_i32;
        db::query!(
            "INSERT INTO statement_extractions
             (id, workspace_id, uploaded_by, file_sha256, filename, content_type, file_data, page_count, status, model, prompt_version, result, created_at)
             VALUES ({extraction_id}, {workspace_id}, {user_id}, {file_sha256}, {filename}, {content_type}, {original}, {page_count}, {extraction_status}, {result_model}, {result_prompt_version}, {stored_result}, clock_timestamp())"
        )
        .insert()
        .await?;
        let page_id = str::uuid();
        let png = format!("png-{extraction_id}-0").into_bytes();
        let width = 1000_i32;
        let height = 1400_i32;
        db::query!(
            "INSERT INTO statement_extraction_pages
             (id, workspace_id, extraction_id, page_index, png, width, height, status, result, model)
             VALUES ({page_id}, {workspace_id}, {extraction_id}, 0, {png}, {width}, {height}, {page_status}, {stored_page_result}, {result_model})"
        )
        .insert()
        .await?;
        Ok(())
    })
    .await?;
    Ok(extraction_id)
}

async fn stage_ready_rows(
    workspace_id: Uuid,
    user_id: i64,
    financial_account_id: Uuid,
    lines: Vec<ExtractedLine>,
) -> laravel::Result<(Uuid, Uuid, Vec<Uuid>)> {
    let original = format!("original-bytes-{}", str::uuid());
    stage_ready_rows_of_file(workspace_id, user_id, financial_account_id, lines, &original).await
}

async fn stage_ready_rows_of_file(
    workspace_id: Uuid,
    user_id: i64,
    financial_account_id: Uuid,
    lines: Vec<ExtractedLine>,
    original: &str,
) -> laravel::Result<(Uuid, Uuid, Vec<Uuid>)> {
    let result = completed_result(lines, financial_account_id);
    let extraction_id = seed_extraction_of_file(workspace_id, user_id, result, original).await?;
    NormalizeStatementExtractionJob {
        workspace_id,
        extraction_id,
    }
    .handle()
    .await?;
    let envelope_id: Uuid = db::query!(
        "SELECT id FROM ingestion_envelopes WHERE workspace_id = {workspace_id} AND source_extraction_id = {extraction_id}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("staged extraction envelope missing"))?;
    let item_ids: Vec<Uuid> = db::query!(
        "SELECT id FROM ingestion_items
         WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id}
         ORDER BY row_index"
    )
    .select_as()
    .await?;
    let transition_item_ids = item_ids.clone();
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        for item_id in &transition_item_ids {
            IngestionService::transition_review_state(
                workspace_id,
                *item_id,
                ReviewState::Ready,
                actor(user_id),
                Some("approved for reconciliation commit test".into()),
            )
            .await?;
            IngestionService::transition_commit_state(
                workspace_id,
                *item_id,
                CommitState::ReadyToCommit,
                actor(user_id),
                Some("ready for reconciliation commit test".into()),
            )
            .await?;
        }
        Ok(())
    })
    .await?;
    Ok((extraction_id, envelope_id, item_ids))
}

async fn stage_rows_bulk_ready(
    workspace_id: Uuid,
    user_id: i64,
    financial_account_id: Uuid,
    lines: Vec<ExtractedLine>,
) -> laravel::Result<(Uuid, Uuid, Vec<Uuid>)> {
    let result = completed_result(lines, financial_account_id);
    let extraction_id = seed_extraction(workspace_id, user_id, result).await?;
    NormalizeStatementExtractionJob {
        workspace_id,
        extraction_id,
    }
    .handle()
    .await?;
    let envelope_id: Uuid = db::query!(
        "SELECT id FROM ingestion_envelopes WHERE workspace_id = {workspace_id} AND source_extraction_id = {extraction_id}"
    )
    .scalar()
    .await?
    .ok_or_else(|| laravel::Error::msg("staged extraction envelope missing"))?;
    let item_ids: Vec<Uuid> = db::query!(
        "SELECT id FROM ingestion_items
         WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id}
         ORDER BY row_index"
    )
    .select_as()
    .await?;
    let review_state = ReviewState::Ready.as_str();
    let commit_state = CommitState::ReadyToCommit.as_str();
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "UPDATE ingestion_items
             SET review_state = {review_state}, commit_state = {commit_state}, version = version + 1, updated_at = now()
             WHERE workspace_id = {workspace_id} AND envelope_id = {envelope_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await?;
    Ok((extraction_id, envelope_id, item_ids))
}

fn extracted_input(extraction_id: Uuid, index: i32, amount: &str) -> ExtractedStatementLineInput {
    ExtractedStatementLineInput {
        transaction_date: "2025-11-03".parse().unwrap(),
        description: format!("Line {index}"),
        reference: Some(format!("REF{index}")),
        amount: amount.parse::<Decimal>().unwrap(),
        external_id: Some(format!("extraction:{extraction_id}:line:{index}")),
        bbox: Some([100 + index * 20, 50, 112 + index * 20, 950]),
        page: Some(0),
        confidence: "0.910".parse::<Decimal>().unwrap(),
    }
}

fn payload(envelope_id: Uuid, reconciliation_id: Uuid, item_ids: &[Uuid]) -> Value {
    json!({
        "envelope_id": envelope_id,
        "reconciliation_id": reconciliation_id,
        "item_ids": item_ids,
    })
}

async fn line_count(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<i64> {
    Ok(db::query!(
        "SELECT COUNT(*)::bigint FROM statement_lines
         WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
    )
    .scalar()
    .await?
    .unwrap_or(0))
}

struct ExternalFixture {
    slug: String,
    workspace_id: Uuid,
    user: User,
    financial_account_id: Uuid,
    other_financial_account_id: Uuid,
    reconciliation_id: Uuid,
    extraction_id: Uuid,
    envelope_id: Uuid,
    item_ids: Vec<Uuid>,
}

async fn external_test_app() -> laravel::Result<Application> {
    let outside = db::default_connection()?.outside_transaction();
    let database: String = db::query!(outside, "SELECT current_database()")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("current test database missing"))?;
    let base_url =
        std::env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1/laravel".into());
    let (prefix, _) = base_url
        .rsplit_once('/')
        .ok_or_else(|| laravel::Error::msg("DATABASE_URL does not name a database"))?;
    let url = format!("{prefix}/{database}");
    Ok(app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("DATABASE_URL", url.clone()), ("ADMIN_DATABASE_URL", url)])
        .create())
}

async fn external_fixture(app: &Application, slug: &str, row_count: i32) -> laravel::Result<ExternalFixture> {
    let fixture_app = app.clone();
    let slug_owned = format!("{slug}-{}", &str::uuid().simple().to_string()[..12]);
    app.scope(async move || {
        let (ws, user) = workspace(&fixture_app, &slug_owned).await;
        let user_id = user.id as i64;
        enable_staging(ws, user_id).await?;
        let financial_account_id = financial_account(ws, user_id).await?;
        let other_financial_account_id = financial_account_on_ledger(ws, "10100").await?;
        let reconciliation_id = reconciliation(ws, user_id, financial_account_id).await?;
        let lines = (0..row_count).map(|index| line(index, "10.00")).collect::<Vec<_>>();
        let (extraction_id, envelope_id, item_ids) = if row_count >= 100 {
            stage_rows_bulk_ready(ws, user_id, financial_account_id, lines).await?
        } else {
            stage_ready_rows(ws, user_id, financial_account_id, lines).await?
        };
        Ok(ExternalFixture {
            slug: slug_owned,
            workspace_id: ws,
            user,
            financial_account_id,
            other_financial_account_id,
            reconciliation_id,
            extraction_id,
            envelope_id,
            item_ids,
        })
    })
    .await
}

async fn wait_for_query_lock_wait(app: &Application, query_fragment: &str) -> laravel::Result<()> {
    let query_fragment = query_fragment.to_string();
    app.scope(async move || {
        let conn = db::default_connection()?.outside_transaction();
        for _ in 0..400 {
            let needle = query_fragment.clone();
            let waiting: bool = db::query!(
                conn.clone(),
                "SELECT EXISTS(
                     SELECT 1
                     FROM pg_stat_activity
                     WHERE datname = current_database()
                       AND wait_event_type = 'Lock'
                       AND position({needle} in query) > 0
                 )"
            )
            .scalar()
            .await?
            .unwrap_or(false);
            if waiting {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        Err(laravel::Error::msg("timed out waiting for query lock wait"))
    })
    .await
}

async fn cleanup_external_fixture(app: &Application, workspace_id: Uuid, user_id: i64) -> laravel::Result<()> {
    app.scope(async move || {
        let conn = db::default_connection()?.outside_transaction();
        conn.transaction(async move |tx| {
            db::query!(tx, "DELETE FROM workspaces WHERE id = {workspace_id}")
                .statement()
                .await?;
            db::query!(tx, "DELETE FROM users WHERE id = {user_id}")
                .statement()
                .await?;
            Ok(())
        })
        .await
    })
    .await
}

#[laravel::test]
async fn two_connection_repoint_before_first_commit_validation_is_reread_and_fails_closed(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-race-repoint-first", 1).await?;
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();

    let repoint_app = external_app.clone();
    let reconciliation_id = fixture.reconciliation_id;
    let other_financial_account_id = fixture.other_financial_account_id;
    let repoint = tokio::spawn(async move {
        repoint_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "SELECT id FROM financial_accounts WHERE id = {other_financial_account_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    db::query!(
                        tx,
                        "SELECT id FROM reconciliations WHERE id = {reconciliation_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    let _ = locked_tx.send(());
                    let _ = release_rx.await;
                    db::query!(
                        tx,
                        "UPDATE reconciliations
                         SET financial_account_id = {other_financial_account_id}, updated_at = now()
                         WHERE id = {reconciliation_id}"
                    )
                    .statement()
                    .await?;
                    Ok(())
                })
                .await
            })
            .await
    });

    locked_rx
        .await
        .map_err(|_| laravel::Error::msg("repoint lock signal missing"))?;
    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "FROM reconciliations").await?;
    let _ = release_tx.send(());
    let response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    repoint
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;

    response.assert_status(422);
    assert!(
        response.json()["message"]
            .as_str()
            .unwrap_or_default()
            .contains("envelope account does not match")
    );
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 0);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn two_connection_repoint_waiting_behind_first_commit_fails_after_rows_become_visible(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-race-bridge-first", 20).await?;
    let reconciliation_id = fixture.reconciliation_id;
    let first_item_id = fixture.item_ids[0];
    let workspace_id = fixture.workspace_id;
    let (item_locked_tx, item_locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_item_tx, release_item_rx) = tokio::sync::oneshot::channel::<()>();
    let blocker_app = external_app.clone();
    let item_blocker = tokio::spawn(async move {
        blocker_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "SELECT id FROM ingestion_items WHERE id = {first_item_id} AND workspace_id = {workspace_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    let _ = item_locked_tx.send(());
                    let _ = release_item_rx.await;
                    Ok(())
                })
                .await
            })
            .await
    });
    item_locked_rx
        .await
        .map_err(|_| laravel::Error::msg("item blocker lock signal missing"))?;

    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "FROM ingestion_items").await?;

    let repoint_app = external_app.clone();
    let other_financial_account_id = fixture.other_financial_account_id;
    let repoint = tokio::spawn(async move {
        repoint_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "SELECT id FROM financial_accounts WHERE id = {other_financial_account_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    db::query!(
                        tx,
                        "UPDATE reconciliations
                         SET financial_account_id = {other_financial_account_id}, updated_at = now()
                         WHERE id = {reconciliation_id}"
                    )
                    .statement()
                    .await?;
                    Ok(())
                })
                .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "UPDATE reconciliations").await?;
    let _ = release_item_tx.send(());
    item_blocker
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    let repoint_result = repoint.await.map_err(|error| laravel::Error::msg(error.to_string()))?;

    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(20));
    let error = repoint_result
        .expect_err("post-commit repoint must fail closed")
        .to_string();
    assert!(
        error.contains("committed reconciliation financial-account scope is immutable"),
        "unexpected repoint error: {error}"
    );
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 20);
    let persisted: Uuid = external_app
        .scope(async move || {
            let conn = db::default_connection()?.outside_transaction();
            db::query!(
                conn,
                "SELECT financial_account_id FROM reconciliations WHERE id = {reconciliation_id}"
            )
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("reconciliation missing"))
        })
        .await?;
    assert_eq!(persisted, fixture.financial_account_id);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn two_connection_finalize_waiting_behind_first_commit_sees_the_committed_lines(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-race-finalize", 20).await?;
    let reconciliation_id = fixture.reconciliation_id;
    let first_item_id = fixture.item_ids[0];
    let workspace_id = fixture.workspace_id;
    let (item_locked_tx, item_locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_item_tx, release_item_rx) = tokio::sync::oneshot::channel::<()>();
    let blocker_app = external_app.clone();
    let item_blocker = tokio::spawn(async move {
        blocker_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "SELECT id FROM ingestion_items WHERE id = {first_item_id} AND workspace_id = {workspace_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    let _ = item_locked_tx.send(());
                    let _ = release_item_rx.await;
                    Ok(())
                })
                .await
            })
            .await
    });
    item_locked_rx
        .await
        .map_err(|_| laravel::Error::msg("item blocker lock signal missing"))?;

    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "FROM ingestion_items").await?;

    let finalize_app = external_app.clone();
    let user_id = fixture.user.id as i64;
    let finalize = tokio::spawn(async move {
        finalize_app
            .scope(async move || {
                with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
                    ReconciliationService::finalize(workspace_id, user_id, reconciliation_id).await
                })
                .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "FROM reconciliations").await?;
    let _ = release_item_tx.send(());
    item_blocker
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    let open_lines_error = finalize
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))?
        .expect_err("finalize must see the committed open lines")
        .to_string();

    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(20));
    assert!(
        open_lines_error.contains("20 statement lines are neither matched nor ignored"),
        "unexpected finalize error: {open_lines_error}"
    );
    let finalized = external_app
        .scope(async move || {
            with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
                db::query!(
                    "UPDATE statement_lines SET is_ignored = TRUE
                     WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
                )
                .update()
                .await?;
                ReconciliationService::finalize(workspace_id, user_id, reconciliation_id).await
            })
            .await
        })
        .await?;
    assert_eq!(finalized.status, "completed");
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 20);

    let cleanup_workspace_id = fixture.workspace_id;
    let cleanup_user_id = fixture.user.id as i64;
    let replay_scope_app = external_app.clone();
    let request_app = replay_scope_app.clone();
    let replay = replay_scope_app
        .scope(async move || {
            request_app
                .post(format!("/w/{}/ingestion/reconciliation-commits", fixture.slug))
                .acting_as(&fixture.user)
                .json(payload(
                    fixture.envelope_id,
                    fixture.reconciliation_id,
                    &fixture.item_ids,
                ))
                .await
        })
        .await;
    replay.assert_status(200);
    assert_eq!(replay.json()["commit"]["existing"], json!(20));
    assert_eq!(replay.json()["commit"]["replayed"], json!(20));
    cleanup_external_fixture(&external_app, cleanup_workspace_id, cleanup_user_id).await?;
    Ok(())
}

#[laravel::test]
async fn two_connection_finalize_shape_first_cannot_deadlock_commit(_app: Application) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-race-finalize-first", 20).await?;
    let reconciliation_id = fixture.reconciliation_id;
    let workspace_id = fixture.workspace_id;
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();

    let shape_app = external_app.clone();
    let finalize_shape = tokio::spawn(async move {
        shape_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "SELECT id FROM reconciliations WHERE id = {reconciliation_id} AND workspace_id = {workspace_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    let _ = locked_tx.send(());
                    let _ = release_rx.await;
                    db::query!(
                        tx,
                        "SELECT books_closed_through FROM workspaces WHERE id = {workspace_id} FOR SHARE"
                    )
                    .statement()
                    .await?;
                    Ok(())
                })
                .await
            })
            .await
    });

    locked_rx
        .await
        .map_err(|_| laravel::Error::msg("finalize-shape lock signal missing"))?;

    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "FROM reconciliations").await?;
    let _ = release_tx.send(());
    finalize_shape
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;

    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(20));
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 20);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn two_connection_direct_sql_terminal_first_blocks_repoint(_app: Application) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-race-terminal-first", 1).await?;
    let workspace_id = fixture.workspace_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_id = fixture.item_ids[0];
    let statement_line_id = str::uuid();
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();

    let terminal_app = external_app.clone();
    let terminal = tokio::spawn(async move {
        terminal_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "INSERT INTO statement_lines
                         (id, workspace_id, reconciliation_id, transaction_date, description, reference, amount,
                          external_id, bbox, page, confidence, extraction_id)
                         SELECT {statement_line_id}, workspace_id, {reconciliation_id}, transaction_date,
                                description, reference, amount, external_line_id, bbox, page, confidence, extraction_id
                         FROM ingestion_items
                         WHERE workspace_id = {workspace_id} AND id = {item_id}"
                    )
                    .insert()
                    .await?;
                    let _ = locked_tx.send(());
                    let _ = release_rx.await;
                    db::query!(
                        tx,
                        "UPDATE ingestion_items SET commit_state = 'commit_in_progress'
                         WHERE workspace_id = {workspace_id} AND id = {item_id}"
                    )
                    .update()
                    .await?;
                    let key = "direct-sql-terminal-first".to_string();
                    let source = "staged_bridge".to_string();
                    db::query!(
                        tx,
                        "UPDATE ingestion_items
                         SET commit_state = 'statement_line_committed',
                             committed_statement_line_id = {statement_line_id},
                             committed_reconciliation_id = {reconciliation_id},
                             commit_idempotency_key = {key},
                             commit_applied_at = now(),
                             commit_source = {source}
                         WHERE workspace_id = {workspace_id} AND id = {item_id}"
                    )
                    .update()
                    .await?;
                    Ok(())
                })
                .await
            })
            .await
    });

    locked_rx
        .await
        .map_err(|_| laravel::Error::msg("terminal linkage lock signal missing"))?;

    let repoint_app = external_app.clone();
    let other_financial_account_id = fixture.other_financial_account_id;
    let repoint = tokio::spawn(async move {
        repoint_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "UPDATE reconciliations
                         SET financial_account_id = {other_financial_account_id}, updated_at = now()
                         WHERE id = {reconciliation_id}"
                    )
                    .statement()
                    .await?;
                    Ok(())
                })
                .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "UPDATE reconciliations").await?;
    let _ = release_tx.send(());
    terminal
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let repoint_result = repoint.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    let error = repoint_result
        .expect_err("repoint behind committed terminal linkage must fail")
        .to_string();
    assert!(
        error.contains("committed reconciliation financial-account scope is immutable"),
        "unexpected repoint error: {error}"
    );

    let persisted: Uuid = external_app
        .scope(async move || {
            let conn = db::default_connection()?.outside_transaction();
            db::query!(
                conn,
                "SELECT financial_account_id FROM reconciliations WHERE id = {reconciliation_id}"
            )
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("reconciliation missing"))
        })
        .await?;
    assert_eq!(persisted, fixture.financial_account_id);
    let terminal_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM ingestion_items
         WHERE workspace_id = {workspace_id} AND id = {item_id} AND commit_state = 'statement_line_committed'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(terminal_count, 1);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn two_connection_repoint_first_direct_sql_terminal_revalidates_and_fails(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-race-repoint-terminal", 1).await?;
    let workspace_id = fixture.workspace_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_id = fixture.item_ids[0];
    let statement_line_id = str::uuid();
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();

    let repoint_app = external_app.clone();
    let other_financial_account_id = fixture.other_financial_account_id;
    let repoint = tokio::spawn(async move {
        repoint_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "UPDATE reconciliations
                         SET financial_account_id = {other_financial_account_id}, updated_at = now()
                         WHERE id = {reconciliation_id}"
                    )
                    .statement()
                    .await?;
                    let _ = locked_tx.send(());
                    let _ = release_rx.await;
                    Ok(())
                })
                .await
            })
            .await
    });

    locked_rx
        .await
        .map_err(|_| laravel::Error::msg("repoint lock signal missing"))?;

    let terminal_app = external_app.clone();
    let terminal = tokio::spawn(async move {
        terminal_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "INSERT INTO statement_lines
                         (id, workspace_id, reconciliation_id, transaction_date, description, reference, amount,
                          external_id, bbox, page, confidence, extraction_id)
                         SELECT {statement_line_id}, workspace_id, {reconciliation_id}, transaction_date,
                                description, reference, amount, external_line_id, bbox, page, confidence, extraction_id
                         FROM ingestion_items
                         WHERE workspace_id = {workspace_id} AND id = {item_id}"
                    )
                    .insert()
                    .await?;
                    db::query!(
                        tx,
                        "UPDATE ingestion_items SET commit_state = 'commit_in_progress'
                         WHERE workspace_id = {workspace_id} AND id = {item_id}"
                    )
                    .update()
                    .await?;
                    let key = "direct-sql-repoint-first".to_string();
                    let source = "staged_bridge".to_string();
                    db::query!(
                        tx,
                        "UPDATE ingestion_items
                         SET commit_state = 'statement_line_committed',
                             committed_statement_line_id = {statement_line_id},
                             committed_reconciliation_id = {reconciliation_id},
                             commit_idempotency_key = {key},
                             commit_applied_at = now(),
                             commit_source = {source}
                         WHERE workspace_id = {workspace_id} AND id = {item_id}"
                    )
                    .update()
                    .await?;
                    Ok(())
                })
                .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "INSERT INTO statement_lines").await?;
    let _ = release_tx.send(());
    repoint
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let terminal_result = terminal.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    let error = terminal_result
        .expect_err("terminal linkage behind committed repoint must fail")
        .to_string();
    assert!(
        error.contains("incoherent_staged_statement_commit_scope"),
        "unexpected terminal linkage error: {error}"
    );

    let persisted: Uuid = external_app
        .scope(async move || {
            let conn = db::default_connection()?.outside_transaction();
            db::query!(
                conn,
                "SELECT financial_account_id FROM reconciliations WHERE id = {reconciliation_id}"
            )
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("reconciliation missing"))
        })
        .await?;
    assert_eq!(persisted, fixture.other_financial_account_id);
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 0);
    let terminal_count: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM ingestion_items
         WHERE workspace_id = {workspace_id} AND id = {item_id} AND commit_state = 'statement_line_committed'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(terminal_count, 0);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn staged_reconciliation_commit_inserts_links_events_and_exactly_replays(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-basic";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(1));
    assert_eq!(response.json()["commit"]["results"][0]["outcome"], json!("inserted"));
    let line_id = response.json()["commit"]["results"][0]["statement_line_id"]
        .as_str()
        .expect("statement line id")
        .parse::<Uuid>()
        .unwrap();
    let item_id = item_ids[0];
    #[derive(db::FromRow)]
    struct LinkRow {
        commit_state: String,
        committed_statement_line_id: Option<Uuid>,
        committed_reconciliation_id: Option<Uuid>,
        commit_source: Option<String>,
        commit_idempotency_key: Option<String>,
    }
    let link: LinkRow = db::query!(
        "SELECT commit_state, committed_statement_line_id, committed_reconciliation_id, commit_source, commit_idempotency_key
         FROM ingestion_items WHERE workspace_id = {ws} AND id = {item_id}"
    )
    .select_one_as()
    .await?
    .expect("linkage row");
    assert_eq!(link.commit_state, "statement_line_committed");
    assert_eq!(link.committed_statement_line_id, Some(line_id));
    assert_eq!(link.committed_reconciliation_id, Some(reconciliation_id));
    assert_eq!(link.commit_source.as_deref(), Some("staged_bridge"));
    assert!(link.commit_idempotency_key.is_some());

    #[derive(db::FromRow)]
    struct StoredLineRow {
        external_id: Option<String>,
        page: Option<i32>,
        bbox: Option<Value>,
        confidence: Option<Decimal>,
        extraction_id: Option<Uuid>,
    }
    let stored: StoredLineRow = db::query!(
        "SELECT external_id, page, bbox, confidence, extraction_id
         FROM statement_lines WHERE workspace_id = {ws} AND id = {line_id}"
    )
    .select_one_as()
    .await?
    .expect("stored line");
    assert!(stored.external_id.as_deref().is_some_and(|id| id.ends_with(":line:0")));
    assert_eq!(stored.page, Some(0));
    assert_eq!(stored.bbox, Some(json!([100, 50, 112, 950])));
    assert_eq!(stored.confidence, Some("0.910".parse::<Decimal>().unwrap()));
    assert_eq!(stored.extraction_id, Some(extraction));

    let outcome_events: i64 = db::query!(
        "SELECT COUNT(*)::bigint FROM ingestion_events
         WHERE workspace_id = {ws} AND item_id = {item_id} AND event_type = 'item.reconciliation_commit_outcome'"
    )
    .scalar()
    .await?
    .unwrap_or(0);
    assert_eq!(outcome_events, 1);
    let outcome_metadata: Option<Value> = db::query!(
        "SELECT metadata FROM ingestion_events
         WHERE workspace_id = {ws} AND item_id = {item_id} AND event_type = 'item.reconciliation_commit_outcome'"
    )
    .scalar()
    .await?;
    let outcome_metadata = outcome_metadata.expect("outcome event metadata");
    assert_eq!(outcome_metadata["bridge"], json!("reconciliation_statement"));
    assert_eq!(outcome_metadata["outcome"], json!("inserted"));
    assert_eq!(outcome_metadata["row_index"], json!(0));
    assert_eq!(outcome_metadata["replayed"], json!(false));
    assert_eq!(outcome_metadata["statement_line_id"], json!(line_id));
    assert_eq!(outcome_metadata["reconciliation_id"], json!(reconciliation_id));
    assert_eq!(
        outcome_metadata["external_id"],
        json!(format!("extraction:{extraction}:line:0"))
    );
    assert_eq!(outcome_metadata["error"], Value::Null);

    let replay = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    replay.assert_status(200);
    assert_eq!(replay.json()["commit"]["existing"], json!(1));
    assert_eq!(replay.json()["commit"]["replayed"], json!(1));
    assert_eq!(
        replay.json()["commit"]["results"][0]["statement_line_id"],
        json!(line_id)
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    Ok(())
}

#[laravel::test]
async fn legacy_first_line_is_linked_without_duplicate_and_conflict_fails_closed(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-legacy-first";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::add_extracted_statement_lines_with_outcomes(
            ws,
            reconciliation_id,
            extraction,
            vec![extracted_input(extraction, 0, "10.00")],
        )
        .await
    })
    .await?;
    assert_eq!(first[0].disposition, ExtractedStatementLineDisposition::Inserted);

    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["existing"], json!(1));
    assert_eq!(
        response.json()["commit"]["results"][0]["statement_line_id"],
        json!(first[0].line.id)
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    let item_id = item_ids[0];
    let state: Option<String> =
        db::query!("SELECT commit_state FROM ingestion_items WHERE workspace_id = {ws} AND id = {item_id}")
            .scalar()
            .await?;
    assert_eq!(state.as_deref(), Some("statement_line_committed"));
    Ok(())
}

#[laravel::test]
async fn staged_first_line_is_recognized_by_legacy_direct_without_duplicate(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-staged-first";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let input = StagedReconciliationCommitInput {
        workspace_id: ws,
        envelope_id,
        reconciliation_id,
        item_ids,
    };
    let staged = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        StagedReconciliationCommitService::commit(input, actor(user_id)).await
    })
    .await?;
    assert_eq!(staged.inserted, 1);

    let legacy = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::add_extracted_statement_lines_with_outcomes(
            ws,
            reconciliation_id,
            extraction,
            vec![extracted_input(extraction, 0, "10.00")],
        )
        .await
    })
    .await?;
    assert_eq!(legacy[0].disposition, ExtractedStatementLineDisposition::Existing);
    assert_eq!(
        legacy[0].line.id,
        staged.results[0].statement_line_id.expect("staged line")
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    Ok(())
}

#[laravel::test]
async fn concurrent_staged_and_legacy_commits_create_exactly_one_line(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-cross-race";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let bridge_payload = payload(envelope_id, reconciliation_id, &item_ids);
    let legacy_input = extracted_input(extraction, 0, "10.00");
    let bridge = async {
        app.post(format!("/w/{slug}/ingestion/reconciliation-commits"))
            .acting_as(&user)
            .json(bridge_payload)
            .await
    };
    let legacy = async {
        with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
            ReconciliationService::add_extracted_statement_lines_with_outcomes(
                ws,
                reconciliation_id,
                extraction,
                vec![legacy_input],
            )
            .await
        })
        .await
    };
    let (bridge_response, legacy_result) = tokio::join!(bridge, legacy);
    bridge_response.assert_status(200);
    legacy_result?;
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    Ok(())
}

#[laravel::test]
async fn concurrent_identical_bridge_commits_replay_without_duplicate_lines(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-identical-race";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = async {
        app.post(format!("/w/{slug}/ingestion/reconciliation-commits"))
            .acting_as(&user)
            .json(payload(envelope_id, reconciliation_id, &item_ids))
            .await
    };
    let second = async {
        app.post(format!("/w/{slug}/ingestion/reconciliation-commits"))
            .acting_as(&user)
            .json(payload(envelope_id, reconciliation_id, &item_ids))
            .await
    };
    let (first, second) = tokio::join!(first, second);
    first.assert_status(200);
    second.assert_status(200);
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    let inserted = first.json()["commit"]["inserted"].as_u64().unwrap_or(0)
        + second.json()["commit"]["inserted"].as_u64().unwrap_or(0);
    let replayed = first.json()["commit"]["replayed"].as_u64().unwrap_or(0)
        + second.json()["commit"]["replayed"].as_u64().unwrap_or(0);
    assert_eq!((inserted, replayed), (1, 1));
    Ok(())
}

#[laravel::test]
async fn rows_of_a_statement_read_are_listed_only_while_they_can_be_committed(app: Application) -> laravel::Result<()> {
    let slug = "review-finished-statement";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    let fa = financial_account(ws, user_id).await?;
    let first = reconciliation(ws, user_id, fa).await?;
    let (extraction, envelope_id, _) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;
    let listed = async || {
        let mut counts = Vec::new();
        for query in [String::new(), format!("?envelope_id={envelope_id}")] {
            let response = app
                .get(format!("/w/{slug}/ingestion/items{query}"))
                .acting_as(&user)
                .await;
            response.assert_status(200);
            counts.push(response.json()["items"].as_array().expect("items").len());
        }
        counts
    };
    assert_eq!(listed().await, [0, 0]);
    assert_eq!(staged_missing_count(&app, &user, slug).await, 0);

    enable_staging(ws, user_id).await?;
    assert_eq!(listed().await, [1, 1]);
    assert_eq!(staged_missing_count(&app, &user, slug).await, 1);

    stop_staged_commits(ws, user_id).await?;
    assert_eq!(listed().await, [0, 0]);
    assert_eq!(staged_missing_count(&app, &user, slug).await, 0);

    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction, "2025-11-30").await;
    direct.assert_status(200);
    assert_eq!(line_count(ws, first).await?, 1);
    assert_eq!(listed().await, [0, 0]);

    permit_staged_commits(ws, user_id).await?;
    assert_eq!(listed().await, [1, 1]);
    Ok(())
}

#[laravel::test]
async fn a_rule_is_tested_on_the_rows_of_a_statement_read_in_the_default_mode(app: Application) -> laravel::Result<()> {
    let slug = "rule-test-statement";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    let fa = financial_account(ws, user_id).await?;
    let (_, _, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let review = app
        .get(format!("/w/{slug}/ingestion/items?limit=20"))
        .acting_as(&user)
        .await;
    assert_eq!(review.json()["items"], json!([]));
    let listed = app
        .get(format!("/w/{slug}/ingestion/items?limit=20&for_rule_test=true"))
        .acting_as(&user)
        .await;
    listed.assert_status(200);
    let listed = listed.json()["items"].as_array().expect("items").clone();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], json!(item_ids[0]));

    let rule = app
        .post(format!("/w/{slug}/rules"))
        .acting_as(&user)
        .json(json!({
            "name": "Tag it",
            "priority": 1,
            "ast": {
                "schema_version": 1,
                "evaluator_version": 1,
                "normalizer_version": 1,
                "condition": {"all": [{"field": "currency_code", "op": "eq", "value": "PHP"}]},
                "actions": [{"family": "add_tag", "tags": ["statement"]}],
            },
            "idempotency_key": "rule-test-create",
        }))
        .await;
    rule.assert_status(201);
    let simulation = app
        .post(format!("/w/{slug}/rules/simulations"))
        .acting_as(&user)
        .json(json!({
            "rule_version_ids": [rule.json()["version_id"]],
            "ingestion_item_ids": [listed[0]["id"]],
            "expires_in_seconds": 3600,
            "idempotency_key": "rule-test-simulate",
        }))
        .await;
    simulation.assert_status(201);
    assert_eq!(simulation.json()["evaluation_count"], 1);
    Ok(())
}

#[laravel::test]
async fn completed_reconciliation_fails_closed_and_reopening_allows_retry(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-finalized-retry";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;
    db::query!(
        "UPDATE reconciliations SET status = 'completed', updated_at = now()
         WHERE workspace_id = {ws} AND id = {reconciliation_id}"
    )
    .update()
    .await?;

    let failed = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    failed.assert_status(200);
    assert_eq!(failed.json()["commit"]["failed"], json!(1));
    assert!(
        failed.json()["commit"]["results"][0]["error"]
            .as_str()
            .expect("failure error")
            .contains("in-progress")
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 0);
    let item_id = item_ids[0];
    let state: Option<String> =
        db::query!("SELECT commit_state FROM ingestion_items WHERE workspace_id = {ws} AND id = {item_id}")
            .scalar()
            .await?;
    assert_eq!(state.as_deref(), Some("commit_failed"));

    db::query!(
        "UPDATE reconciliations SET status = 'in_progress', updated_at = now()
         WHERE workspace_id = {ws} AND id = {reconciliation_id}"
    )
    .update()
    .await?;
    let retry = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    retry.assert_status(200);
    assert_eq!(retry.json()["commit"]["inserted"], json!(1));
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    Ok(())
}

#[laravel::test]
async fn conflicting_existing_external_id_is_written_as_retryable_failure(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-external-conflict";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;
    with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::add_extracted_statement_lines_with_outcomes(
            ws,
            reconciliation_id,
            extraction,
            vec![extracted_input(extraction, 0, "11.00")],
        )
        .await?;
        Ok(())
    })
    .await?;

    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["failed"], json!(1));
    assert!(
        response.json()["commit"]["results"][0]["error"]
            .as_str()
            .expect("conflict error")
            .contains("statement_line_external_id_conflict")
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    let item_id = item_ids[0];
    let state: Option<String> =
        db::query!("SELECT commit_state FROM ingestion_items WHERE workspace_id = {ws} AND id = {item_id}")
            .scalar()
            .await?;
    assert_eq!(state.as_deref(), Some("commit_failed"));
    Ok(())
}

#[laravel::test]
async fn replay_with_different_reconciliation_fails_closed_without_duplicate(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-replay-conflict";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let first_reconciliation = reconciliation(ws, user_id, fa).await?;
    let second_reconciliation = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, first_reconciliation, &item_ids))
        .await;
    first.assert_status(200);
    let conflict = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, second_reconciliation, &item_ids))
        .await;
    conflict.assert_status(409);
    assert_eq!(line_count(ws, first_reconciliation).await?, 1);
    assert_eq!(line_count(ws, second_reconciliation).await?, 0);
    Ok(())
}

/// Commits a read statement from the Reconciliations page, into the period from 1 November 2025 to `end_date`.
async fn commit_from_reconciliations_page(
    app: &Application,
    user: &User,
    slug: &str,
    financial_account_id: Uuid,
    extraction_id: Uuid,
    end_date: &str,
) -> laravel::testing::TestResponse {
    app.post(format!("/w/{slug}/reconciliations/smart-upload"))
        .acting_as(user)
        .json(json!({
            "extraction_id": extraction_id,
            "commit": true,
            "auto_match": false,
            "financial_account_id": financial_account_id,
            "statement_start_date": "2025-11-01",
            "statement_end_date": end_date,
            "statement_ending_balance": "0",
        }))
        .await
}

/// Two open reconciliations of one account. The first one ends on 30 November 2025, the second on 15 November 2025.
async fn overlapping_reconciliations(
    workspace_id: Uuid,
    user_id: i64,
    financial_account_id: Uuid,
) -> laravel::Result<(Uuid, Uuid)> {
    let first = reconciliation(workspace_id, user_id, financial_account_id).await?;
    let second = reconciliation(workspace_id, user_id, financial_account_id).await?;
    db::query!(
        "UPDATE reconciliations SET statement_end_date = '2025-11-15'
         WHERE workspace_id = {workspace_id} AND id = {second}"
    )
    .update()
    .await?;
    Ok((first, second))
}

#[laravel::test]
async fn a_statement_in_one_reconciliation_is_refused_by_another(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-one-home";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let (first, second) = overlapping_reconciliations(ws, user_id, fa).await?;
    let (extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction, "2025-11-30").await;
    direct.assert_status(200);
    assert_eq!(direct.json()["reconciliation_id"], json!(first));
    assert_eq!(line_count(ws, first).await?, 1);

    let staged = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, second, &item_ids))
        .await;
    staged.assert_status(409);
    assert_eq!(line_count(ws, second).await?, 0);
    Ok(())
}

#[laravel::test]
async fn a_statement_stays_with_the_reconciliation_that_took_its_first_row(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-first-home";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let (first, second) = overlapping_reconciliations(ws, user_id, fa).await?;
    let lines = vec![line(0, "10.00"), line(1, "20.00")];
    let (extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, lines).await?;
    let commit = async |reconciliation_id: Uuid, item_id: Uuid| {
        app.post(format!("/w/{slug}/ingestion/reconciliation-commits"))
            .acting_as(&user)
            .json(payload(envelope_id, reconciliation_id, &[item_id]))
            .await
    };

    commit(first, item_ids[0]).await.assert_status(200);
    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction, "2025-11-15").await;
    assert_eq!(direct.json()["reconciliation_id"], json!(first));
    assert_eq!(direct.json()["lines_added"], json!(1), "{}", direct.json());
    assert_eq!(line_count(ws, first).await?, 2);
    commit(second, item_ids[1]).await.assert_status(409);
    assert_eq!(line_count(ws, second).await?, 0);

    commit(first, item_ids[1]).await.assert_status(200);
    assert_eq!(line_count(ws, first).await?, 2);
    Ok(())
}

/// A statement of two lines, of which the first one came into the reconciliation through the Review page.
async fn half_committed_statement(
    app: &Application,
    user: &User,
    slug: &str,
    workspace_id: Uuid,
    financial_account_id: Uuid,
) -> laravel::Result<(Uuid, Uuid, Uuid, Vec<Uuid>)> {
    let user_id = user.id as i64;
    enable_staging(workspace_id, user_id).await?;
    let reconciliation_id = reconciliation(workspace_id, user_id, financial_account_id).await?;
    let lines = vec![line(0, "-10.00"), line(1, "-20.00")];
    let (extraction_id, envelope_id, item_ids) =
        stage_ready_rows(workspace_id, user_id, financial_account_id, lines).await?;
    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(user)
        .json(payload(envelope_id, reconciliation_id, &item_ids[..1]))
        .await;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(1));
    Ok((reconciliation_id, extraction_id, envelope_id, item_ids))
}

async fn commit_from_review_page_after_another_read(
    app: &Application,
    user: &User,
    slug: &str,
    reconciliation_id: Uuid,
    (envelope_id, item_ids): (Uuid, &[Uuid]),
) -> (Vec<Value>, Vec<Value>) {
    let commit = commit_from_review_page(app, user, slug, envelope_id, reconciliation_id, item_ids).await;
    let results = commit["results"].as_array().expect("results");
    let column = |name: &str| results.iter().map(|row| row[name].clone()).collect();
    (column("outcome"), column("error"))
}

const IN_THE_BOOKS: &str = "Another read of this file already added this line to Reconciliation Bridge Bank, \
                            2025-11-01 to 2025-11-30, so it was not added again.";

#[laravel::test]
async fn a_second_read_adds_the_lines_that_the_first_one_left_out(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-second-read";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let lines = |step| (0..10).step_by(step).map(|index| line(index, "10.00")).collect();
    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, lines(2), "one file").await?;
    commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;
    assert_eq!(line_count(ws, rec).await?, 5);

    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, lines(1), "one file").await?;
    let commit = async |item_ids: &[Uuid]| {
        commit_from_review_page_after_another_read(&app, &user, slug, rec, (envelope_id, item_ids)).await
    };
    let (outcomes, errors) = commit(&item_ids).await;
    for (index, (outcome, error)) in outcomes.iter().zip(&errors).enumerate() {
        let expected = if index % 2 == 0 {
            (json!("failed"), json!(IN_THE_BOOKS))
        } else {
            (json!("inserted"), Value::Null)
        };
        assert_eq!((outcome.clone(), error.clone()), expected, "row {index}");
    }
    assert_eq!(line_count(ws, rec).await?, 10);

    assert_eq!(commit(&item_ids[..2]).await.0, [json!("failed"), json!("existing")]);
    assert_eq!(line_count(ws, rec).await?, 10);
    Ok(())
}

/// Lines of one day with one amount, in the order of the page.
fn lines_named(descriptions: &[&str]) -> Vec<ExtractedLine> {
    let mut lines = Vec::new();
    for (index, description) in (0..).zip(descriptions) {
        let mut line = line(index, "10.00");
        line.description = description.to_string();
        lines.push(line);
    }
    lines
}

const HELD_FOR_WATER: &str = "Another read of this file already added a line with this date and amount to \
                              Reconciliation Bridge Bank, 2025-11-01 to 2025-11-30: \"Water bill\". It was not added \
                              again. If this is a different line, open the reconciliation that you \
                              are adding lines to and add it there with Import Statement CSV.";

#[laravel::test]
async fn a_line_that_two_reads_spell_differently_is_added_once(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-spelling";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let read = lines_named(&["Water bill"]);
    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, read, "one file").await?;
    commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;

    for (description, reason) in [("WATER  BILL", IN_THE_BOOKS), ("Water works", HELD_FOR_WATER)] {
        let read = lines_named(&[description]);
        let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, read, "one file").await?;
        let read = (envelope_id, &item_ids[..]);
        let (outcomes, errors) = commit_from_review_page_after_another_read(&app, &user, slug, rec, read).await;
        assert_eq!((outcomes, errors), (vec![json!("failed")], vec![json!(reason)]));
    }
    assert_eq!(stored_lines(ws, rec).await?, ["Water bill: 10.00"]);
    Ok(())
}

#[laravel::test]
async fn of_two_lines_with_one_date_and_amount_the_one_left_out_is_added(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-left-out";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let mut lines_in_the_books = 0;
    // The place of the line in the second read that is in the books. Without an equal text it is the first one.
    for (second_read, repeated) in [
        (["Water bill", "Power bill"], 0),
        (["Power bill", "Water bill"], 1),
        (["Water works", "Power bill"], 0),
    ] {
        for requests in [vec![vec![0, 1]], vec![vec![0], vec![1]], vec![vec![1], vec![0]]] {
            let file = format!("{second_read:?} {requests:?}");
            let first_read = lines_named(&["Water bill"]);
            let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, first_read, &file).await?;
            commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;

            let read = lines_named(&second_read);
            let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, read, &file).await?;
            for rows in requests {
                let request: Vec<Uuid> = rows.iter().map(|&row| item_ids[row]).collect();
                let commit = commit_from_review_page(&app, &user, slug, envelope_id, rec, &request).await;
                for (result, row) in commit["results"].as_array().expect("results").iter().zip(rows) {
                    let expected = if row == repeated { "failed" } else { "inserted" };
                    assert_eq!(result["outcome"], expected, "{file}, row {row}: {commit}");
                }
            }
            lines_in_the_books += 2;
            assert_eq!(line_count(ws, rec).await?, lines_in_the_books, "{file}");
        }
    }
    Ok(())
}

#[laravel::test]
async fn an_upload_is_complete_when_two_reads_hold_all_its_lines(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-two-reads-upload";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let read = lines_named(&["Water bill"]);
    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, read, "one file").await?;
    commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;

    let read = lines_named(&["WATER BILL", "Power bill", "Rent"]);
    let (extraction_id, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, read, "one file").await?;
    let documents = async || -> laravel::Result<Option<i64>> {
        db::query!("SELECT COUNT(*) FROM reconciliation_statement_documents WHERE reconciliation_id = {rec}")
            .scalar()
            .await
    };
    let upload = async || commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids[1..2]).await;
    let incomplete = upload().await;
    incomplete.assert_status(422);
    assert_eq!(
        incomplete.json()["message"],
        "This reconciliation has lines that were committed from the review list and stay there, so this statement was \
         not added to it. Add the lines that are missing with Import Statement CSV on the page of the reconciliation."
    );
    assert_eq!((line_count(ws, rec).await?, documents().await?), (2, Some(0)));

    commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids[2..]).await;
    for status in ["in_progress", "completed"] {
        let status = status.to_string();
        db::query!("UPDATE reconciliations SET status = {status} WHERE workspace_id = {ws} AND id = {rec}")
            .update()
            .await?;
        let complete = upload().await;
        assert_eq!(complete.status(), 200, "{}", complete.text());
        assert_eq!(complete.json()["lines_added"], json!(0));
        assert_eq!((line_count(ws, rec).await?, documents().await?), (3, Some(1)));
    }
    Ok(())
}

#[laravel::test]
async fn an_upload_that_misses_no_line_of_another_read_says_so(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-nothing-missing";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let read = lines_named(&["Water bill"]);
    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, read, "one file").await?;
    commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;

    let read = completed_result(lines_named(&["WATER BILL"]), fa);
    let extraction_id = seed_extraction_of_file(ws, user_id, read, "one file").await?;
    let refused = commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    refused.assert_status(422);
    assert_eq!(
        refused.json()["message"],
        "No line of this statement is missing in this reconciliation, so nothing was added."
    );
    assert_eq!(line_count(ws, rec).await?, 1);
    Ok(())
}

#[laravel::test]
async fn of_two_equal_printed_lines_one_is_new_when_one_is_in_the_books(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-equal-lines";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = card_account(ws).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let equal = |count| vec![line(0, "-10.00"); count];
    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, equal(1), "one file").await?;
    let first = commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;
    assert_eq!(first["inserted"], json!(1), "{first}");

    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, equal(2), "one file").await?;
    for (rows, expected) in [
        (&item_ids[..1], vec!["failed"]),
        (&item_ids[1..], vec!["inserted"]),
        (&item_ids[..], vec!["failed", "existing"]),
    ] {
        let read = (envelope_id, rows);
        let (outcomes, _) = commit_from_review_page_after_another_read(&app, &user, slug, rec, read).await;
        assert_eq!(outcomes, expected);
    }
    assert_eq!(stored_lines(ws, rec).await?, ["Line 0: 10.00", "Line 0: 10.00"]);
    Ok(())
}

#[laravel::test]
async fn lines_in_the_wrong_account_do_not_stop_the_right_one(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-right-account";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let wrong = financial_account_on_ledger(ws, "10100").await?;
    let right = financial_account(ws, user_id).await?;
    for (account, inserted) in [(wrong, 1), (right, 1), (right, 0)] {
        let rec = reconciliation(ws, user_id, account).await?;
        let lines = vec![line(0, "10.00")];
        let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, account, lines, "one file").await?;
        let commit = commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;
        assert_eq!(commit["inserted"], json!(inserted), "{commit}");
        assert_eq!(line_count(ws, rec).await?, inserted);
    }
    Ok(())
}

#[laravel::test]
async fn a_linked_read_without_lines_does_not_stop_another_read(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-empty-read";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let empty = seed_extraction_of_file(ws, user_id, completed_result(Vec::new(), fa), "one file").await?;
    let imported = commit_from_reconciliations_page(&app, &user, slug, fa, empty, "2025-11-30").await;
    imported.assert_status(200);
    assert_eq!(imported.json()["reconciliation_id"], json!(rec));

    let lines = vec![line(0, "10.00")];
    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, lines, "one file").await?;
    let commit = commit_from_review_page(&app, &user, slug, envelope_id, rec, &item_ids).await;
    assert_eq!(commit["inserted"], json!(1), "{commit}");
    Ok(())
}

async fn post_deposit(workspace_id: Uuid, user_id: i64) -> laravel::Result<Uuid> {
    let mut accounts = Vec::new();
    for number in ["10200", "40100"] {
        let id: Option<Uuid> =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {workspace_id} AND account_number = {number}")
                .scalar()
                .await?;
        accounts.push(id.expect("ledger account"));
    }
    let line = |account_id, debit: &str, credit: &str| JournalLineInput {
        account_id,
        description: None,
        debit: debit.parse().unwrap(),
        credit: credit.parse().unwrap(),
        party_id: None,
        tax_code_id: None,
        dimension_id: None,
    };
    let input = CreateJournalInput {
        entry_date: "2025-11-03".parse().unwrap(),
        transaction_type: TransactionKind::Journal,
        description: "Deposit".into(),
        reference: None,
        currency_code: "PHP".into(),
        exchange_rate: None,
        party_id: None,
        idempotency_key: None,
        lines: vec![line(accounts[0], "10", "0"), line(accounts[1], "0", "10")],
    };
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let posted = JournalService::create_journal(workspace_id, "PHP", user_id, input, true).await?;
        Ok(posted.lines[0].id)
    })
    .await
}

#[laravel::test]
async fn a_matched_line_that_stayed_when_its_statement_was_removed_is_recognized(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-kept-line";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let rec = reconciliation(ws, user_id, fa).await?;
    let lines = vec![line(0, "10.00"), line(1, "20.00")];
    let (extraction_id, envelope_id, item_ids) =
        stage_ready_rows_of_file(ws, user_id, fa, lines.clone(), "one file").await?;
    let imported = commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    imported.assert_status(200);
    let kept: Option<Uuid> =
        db::query!("SELECT id FROM statement_lines WHERE reconciliation_id = {rec} AND description = 'Line 0'")
            .scalar()
            .await?;
    let kept = kept.expect("line");
    let entry = post_deposit(ws, user_id).await?;
    app.post(format!("/w/{slug}/reconciliations/{rec}/statement-lines/{kept}/match"))
        .acting_as(&user)
        .json(json!({ "journal_line_ids": [entry] }))
        .await
        .assert_status(200);
    app.delete(format!(
        "/w/{slug}/reconciliations/{rec}/statement-document?clear_lines=true"
    ))
    .acting_as(&user)
    .await
    .assert_status(200);
    assert_eq!(line_count(ws, rec).await?, 1);

    // The rows of the removed statement are out of the review list. A new read of its file knows the line that stayed.
    app.post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, rec, &item_ids))
        .await
        .assert_status(422);
    let (_, envelope_id, item_ids) = stage_ready_rows_of_file(ws, user_id, fa, lines, "one file").await?;
    let (outcomes, errors) =
        commit_from_review_page_after_another_read(&app, &user, slug, rec, (envelope_id, &item_ids)).await;
    assert_eq!(outcomes, ["failed", "inserted"], "{errors:?}");
    assert_eq!(errors[0], IN_THE_BOOKS);
    assert_eq!(line_count(ws, rec).await?, 2);
    Ok(())
}

async fn stop_staged_commits(workspace_id: Uuid, user_id: i64) -> laravel::Result<()> {
    set_mode(workspace_id, user_id, CompatibilityMode::ShadowStaging).await
}

async fn permit_staged_commits(workspace_id: Uuid, user_id: i64) -> laravel::Result<()> {
    set_mode(workspace_id, user_id, CompatibilityMode::StagingOptional).await
}

async fn set_mode(workspace_id: Uuid, user_id: i64, mode: CompatibilityMode) -> laravel::Result<()> {
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        CompatibilityService::set_mode(workspace_id, WorkspaceRole::Owner, mode, actor(user_id), None).await?;
        Ok(())
    })
    .await
}

/// The document of a reconciliation that a person attached by hand.
async fn attach_document(workspace_id: Uuid, user_id: i64, reconciliation_id: Uuid) -> laravel::Result<()> {
    db::query!(
        "INSERT INTO reconciliation_statement_documents
         (id, workspace_id, reconciliation_id, filename, content_type, file_size_bytes, file_data, uploaded_by)
         VALUES (gen_random_uuid(), {workspace_id}, {reconciliation_id}, 'by-hand.pdf', 'application/pdf', 1, '\\x00', {user_id})"
    )
    .insert()
    .await?;
    Ok(())
}

async fn staged_missing_count(app: &Application, user: &User, slug: &str) -> i64 {
    let response = app.get(format!("/w/{slug}/assistant/exceptions")).acting_as(user).await;
    response.assert_status(200);
    let overview = response.json();
    let reports = overview["reports"].as_array().expect("reports");
    let total: i64 = reports.iter().filter_map(|report| report["total_count"].as_i64()).sum();
    assert_eq!(overview["total_count"], json!(total));
    reports
        .iter()
        .find(|report| report["operation"] == "exceptions.staged_missing")
        .map_or(0, |report| report["total_count"].as_i64().expect("total"))
}

#[laravel::test]
async fn a_row_that_is_not_in_the_reconciliation_is_listed_while_it_can_be_committed(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-row-left";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    let fa = financial_account(ws, user_id).await?;
    let (reconciliation_id, extraction_id, envelope_id, item_ids) =
        half_committed_statement(&app, &user, slug, ws, fa).await?;
    let listed = async || {
        let mut found = Vec::new();
        for query in [String::new(), format!("?envelope_id={envelope_id}")] {
            let response = app
                .get(format!("/w/{slug}/ingestion/items{query}"))
                .acting_as(&user)
                .await;
            response.assert_status(200);
            let items = response.json()["items"].as_array().expect("items").clone();
            found.push(items.iter().map(|item| item["id"].clone()).collect::<Vec<_>>());
        }
        found
    };
    assert!(listed().await.iter().all(|rows| rows.contains(&json!(item_ids[1]))));
    assert_eq!(staged_missing_count(&app, &user, slug).await, 1);

    stop_staged_commits(ws, user_id).await?;
    assert_eq!(listed().await, [Vec::<Value>::new(), Vec::new()]);
    assert_eq!(staged_missing_count(&app, &user, slug).await, 0);

    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    direct.assert_status(200);
    assert_eq!(direct.json()["lines_added"], json!(1));
    assert_eq!(line_count(ws, reconciliation_id).await?, 2);
    assert_eq!(listed().await, [Vec::<Value>::new(), Vec::new()]);
    assert_eq!(staged_missing_count(&app, &user, slug).await, 0);

    permit_staged_commits(ws, user_id).await?;
    assert_eq!(staged_missing_count(&app, &user, slug).await, 1);
    Ok(())
}

#[laravel::test]
async fn an_upload_adds_the_missing_lines_only_to_an_open_reconciliation(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-missing-lines";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    let fa = financial_account(ws, user_id).await?;
    let (reconciliation_id, extraction_id, _, _) = half_committed_statement(&app, &user, slug, ws, fa).await?;
    attach_document(ws, user_id, reconciliation_id).await?;
    let set_status = async |status: &str| {
        let status = status.to_string();
        db::query!(
            "UPDATE reconciliations SET status = {status} WHERE workspace_id = {ws} AND id = {reconciliation_id}"
        )
        .update()
        .await
    };
    let send = async || commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;

    set_status("completed").await?;
    let finalized = send().await;
    finalized.assert_status(409);
    assert_eq!(
        finalized.json()["message"],
        "This statement was already imported into Reconciliation Bridge Bank, 2025-11-01 to 2025-11-30, which is \
         finalized, so no lines were added. Reopen it to add the lines that are missing."
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);

    set_status("in_progress").await?;
    for lines_added in [1, 0] {
        let sent = send().await;
        sent.assert_status(200);
        assert_eq!(sent.json()["lines_added"], json!(lines_added), "{}", sent.json());
        assert_eq!(line_count(ws, reconciliation_id).await?, 2);
    }

    set_status("completed").await?;
    let complete = send().await;
    complete.assert_status(200);
    assert_eq!(complete.json()["lines_added"], json!(0));
    Ok(())
}

async fn card_account(workspace_id: Uuid) -> laravel::Result<Uuid> {
    let id = financial_account_on_ledger(workspace_id, "20100").await?;
    set_account_kind(workspace_id, id, "credit_card").await?;
    Ok(id)
}

async fn set_account_kind(workspace_id: Uuid, financial_account_id: Uuid, kind: &str) -> laravel::Result<()> {
    let kind = kind.to_string();
    db::query!(
        "UPDATE financial_accounts SET account_kind = {kind}
         WHERE workspace_id = {workspace_id} AND id = {financial_account_id}"
    )
    .update()
    .await?;
    Ok(())
}

/// The description and the amount of every line of a reconciliation.
async fn stored_lines(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<Vec<String>> {
    db::query!(
        "SELECT description || ': ' || ROUND(amount, 2)::text FROM statement_lines
         WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}
         ORDER BY description"
    )
    .select_as()
    .await
}

async fn commit_from_review_page(
    app: &Application,
    user: &User,
    slug: &str,
    envelope_id: Uuid,
    reconciliation_id: Uuid,
    item_ids: &[Uuid],
) -> Value {
    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(user)
        .json(payload(envelope_id, reconciliation_id, item_ids))
        .await;
    response.assert_status(200);
    response.json()["commit"].clone()
}

#[laravel::test]
async fn card_lines_from_the_review_page_hold_what_is_owed_and_are_added_once(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-card";
    let (ws, user) = workspace(&app, slug).await;
    let fa = card_account(ws).await?;
    let (reconciliation_id, extraction_id, envelope_id, item_ids) =
        half_committed_statement(&app, &user, slug, ws, fa).await?;
    assert_eq!(stored_lines(ws, reconciliation_id).await?, ["Line 0: 10.00"]);

    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    direct.assert_status(200);
    assert_eq!(direct.json()["lines_added"], json!(1), "{}", direct.json());
    let both = ["Line 0: 10.00", "Line 1: 20.00"];
    assert_eq!(stored_lines(ws, reconciliation_id).await?, both);

    let again = commit_from_review_page(&app, &user, slug, envelope_id, reconciliation_id, &item_ids).await;
    assert_eq!(again["existing"], json!(2), "{again}");
    assert_eq!(again["replayed"], json!(1), "{again}");
    assert_eq!(stored_lines(ws, reconciliation_id).await?, both);
    Ok(())
}

#[laravel::test]
async fn card_lines_from_an_upload_are_linked_by_the_review_page(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-card-upload";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = card_account(ws).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let lines = vec![line(0, "-10.00"), line(1, "25.00")];
    let (extraction_id, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, lines).await?;
    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    direct.assert_status(200);
    let both = ["Line 0: 10.00", "Line 1: -25.00"];
    assert_eq!(stored_lines(ws, reconciliation_id).await?, both);

    for replayed in [0, 2] {
        let commit = commit_from_review_page(&app, &user, slug, envelope_id, reconciliation_id, &item_ids).await;
        assert_eq!(commit["existing"], json!(2), "{commit}");
        assert_eq!(commit["replayed"], json!(replayed), "{commit}");
    }
    assert_eq!(stored_lines(ws, reconciliation_id).await?, both);
    Ok(())
}

/// Gives a stored line the sign that is printed on the statement, which runtime SQL must not do to a linked line.
async fn store_with_printed_sign(workspace_id: Uuid, reconciliation_id: Uuid) -> laravel::Result<()> {
    with_admin_context(async move || {
        db::query!("ALTER TABLE statement_lines DISABLE TRIGGER statement_lines_live_staged_commit_linkage")
            .statement()
            .await?;
        db::query!(
            "UPDATE statement_lines SET amount = -amount
             WHERE workspace_id = {workspace_id} AND reconciliation_id = {reconciliation_id}"
        )
        .update()
        .await?;
        db::query!("SET CONSTRAINTS ALL IMMEDIATE").statement().await?;
        db::query!("ALTER TABLE statement_lines ENABLE TRIGGER statement_lines_live_staged_commit_linkage")
            .statement()
            .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn a_linked_card_line_with_the_printed_sign_is_recognized(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-card-printed";
    let (ws, user) = workspace(&app, slug).await;
    let fa = card_account(ws).await?;
    let (reconciliation_id, extraction_id, envelope_id, item_ids) =
        half_committed_statement(&app, &user, slug, ws, fa).await?;
    store_with_printed_sign(ws, reconciliation_id).await?;

    let again = commit_from_review_page(&app, &user, slug, envelope_id, reconciliation_id, &item_ids[..1]).await;
    assert_eq!(again["replayed"], json!(1), "{again}");
    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    direct.assert_status(200);
    assert_eq!(direct.json()["lines_added"], json!(1), "{}", direct.json());
    assert_eq!(
        stored_lines(ws, reconciliation_id).await?,
        ["Line 0: -10.00", "Line 1: 20.00"]
    );
    Ok(())
}

#[laravel::test]
async fn an_unlinked_card_line_with_the_printed_sign_is_not_added_again(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-card-unlinked";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = card_account(ws).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (extraction_id, envelope_id, item_ids) =
        stage_ready_rows(ws, user_id, fa, vec![line(0, "-10.00"), line(1, "-20.00")]).await?;
    with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let printed = vec![extracted_input(extraction_id, 0, "-10.00")];
        ReconciliationService::add_extracted_statement_lines(ws, reconciliation_id, extraction_id, printed).await
    })
    .await?;

    let commit = commit_from_review_page(&app, &user, slug, envelope_id, reconciliation_id, &item_ids).await;
    assert_eq!(commit["failed"], json!(1), "{commit}");
    assert_eq!(commit["inserted"], json!(1), "{commit}");
    let direct = commit_from_reconciliations_page(&app, &user, slug, fa, extraction_id, "2025-11-30").await;
    direct.assert_status(200);
    assert_eq!(direct.json()["lines_added"], json!(0), "{}", direct.json());
    assert_eq!(
        stored_lines(ws, reconciliation_id).await?,
        ["Line 0: -10.00", "Line 1: 20.00"]
    );
    Ok(())
}

/// Links a staged row of -10.00 to a stored line of `amount`, with SQL only.
async fn link_with_sql(workspace_id: Uuid, user_id: i64, account_id: Uuid, amount: &str) -> laravel::Result<()> {
    let reconciliation_id = reconciliation(workspace_id, user_id, account_id).await?;
    let (extraction_id, _, item_ids) =
        stage_ready_rows(workspace_id, user_id, account_id, vec![line(0, "-10.00")]).await?;
    let item_id = item_ids[0];
    let input = extracted_input(extraction_id, 0, amount);
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let stored = ReconciliationService::add_extracted_statement_lines_with_outcomes(
            workspace_id,
            reconciliation_id,
            extraction_id,
            vec![input],
        )
        .await?;
        let line_id = stored[0].line.id;
        db::query!(
            "UPDATE ingestion_items SET commit_state = 'commit_in_progress'
             WHERE workspace_id = {workspace_id} AND id = {item_id}"
        )
        .update()
        .await?;
        db::query!(
            "UPDATE ingestion_items
             SET commit_state = 'statement_line_committed', committed_statement_line_id = {line_id},
                 committed_reconciliation_id = {reconciliation_id}, commit_idempotency_key = 'sql-key',
                 commit_applied_at = now(), commit_source = 'staged_bridge'
             WHERE workspace_id = {workspace_id} AND id = {item_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
}

#[laravel::test]
async fn the_database_links_a_row_only_to_a_line_with_the_sign_of_its_account(app: Application) -> laravel::Result<()> {
    let (ws, user) = workspace(&app, "recon-commit-db-sign").await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let bank = financial_account(ws, user_id).await?;
    let card = card_account(ws).await?;
    let mut accounts = vec![(card, "credit_card", "10.00", "-10.00")];
    accounts.extend(["bank", "cash", "ewallet", "other"].map(|kind| (bank, kind, "-10.00", "10.00")));

    for (account_id, kind, expected, refused) in accounts {
        set_account_kind(ws, account_id, kind).await?;
        link_with_sql(ws, user_id, account_id, expected).await?;
        let error = link_with_sql(ws, user_id, account_id, refused)
            .await
            .expect_err("a line with the other sign is refused")
            .to_string();
        assert!(
            error.contains("untruthful_staged_statement_line_linkage"),
            "{kind}: {error}"
        );
    }
    Ok(())
}

#[laravel::test]
async fn exact_replay_revalidates_live_reconciliation_and_statement_line(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-live-replay";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    first.assert_status(200);
    let line_id = first.json()["commit"]["results"][0]["statement_line_id"]
        .as_str()
        .expect("statement line")
        .parse::<Uuid>()
        .unwrap();

    let tampered_amount = "11.00".to_string();
    db::query!(
        "UPDATE statement_lines SET amount = {tampered_amount}::numeric, updated_at = now()
         WHERE workspace_id = {ws} AND id = {line_id}"
    )
    .update()
    .await?;
    let tampered_replay = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    tampered_replay.assert_status(422);
    assert!(
        tampered_replay.json()["message"]
            .as_str()
            .expect("tamper message")
            .contains("linkage diverged")
    );

    let original_amount = "10.00".to_string();
    db::query!(
        "UPDATE statement_lines SET amount = {original_amount}::numeric, updated_at = now()
         WHERE workspace_id = {ws} AND id = {line_id}"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE reconciliations SET status = 'completed', updated_at = now()
         WHERE workspace_id = {ws} AND id = {reconciliation_id}"
    )
    .update()
    .await?;
    let finalized_replay = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    finalized_replay.assert_status(200);
    assert_eq!(finalized_replay.json()["commit"]["existing"], json!(1));
    assert_eq!(finalized_replay.json()["commit"]["replayed"], json!(1));
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    Ok(())
}

#[laravel::test]
async fn terminal_replay_survives_period_close_while_new_writes_still_fail_closed(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-closed-period-replay";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let mut second = line(1, "20.00");
    second.transaction_date = "2025-11-04".parse().unwrap();
    let (_extraction, envelope_id, item_ids) =
        stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00"), second]).await?;

    let first_item = vec![item_ids[0]];
    let first = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &first_item))
        .await;
    first.assert_status(200);
    assert_eq!(first.json()["commit"]["inserted"], json!(1));

    with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        PeriodCloseService::close_period(ws, "2025-11-30".parse().unwrap(), user_id).await?;
        Ok(())
    })
    .await?;

    let replay = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &first_item))
        .await;
    replay.assert_status(200);
    assert_eq!(replay.json()["commit"]["existing"], json!(1));
    assert_eq!(replay.json()["commit"]["replayed"], json!(1));
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);

    let second_item = vec![item_ids[1]];
    let new_write = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &second_item))
        .await;
    new_write.assert_status(200);
    assert_eq!(new_write.json()["commit"]["failed"], json!(1));
    assert!(
        new_write.json()["commit"]["results"][0]["error"]
            .as_str()
            .expect("closed period error")
            .contains("Period locked")
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);
    Ok(())
}

#[laravel::test]
async fn terminal_replay_fails_when_statement_line_moves_or_content_diverges(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-replay-divergence";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let other_reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    first.assert_status(200);
    let line_id = first.json()["commit"]["results"][0]["statement_line_id"]
        .as_str()
        .expect("statement line")
        .parse::<Uuid>()
        .unwrap();

    db::query!(
        "UPDATE statement_lines SET reconciliation_id = {other_reconciliation_id}, updated_at = now()
         WHERE workspace_id = {ws} AND id = {line_id}"
    )
    .update()
    .await?;
    let moved = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    moved.assert_status(422);
    assert!(
        moved.json()["message"]
            .as_str()
            .expect("moved message")
            .contains("linkage diverged")
    );

    db::query!(
        "UPDATE statement_lines SET reconciliation_id = {reconciliation_id}, confidence = 0.5, updated_at = now()
         WHERE workspace_id = {ws} AND id = {line_id}"
    )
    .update()
    .await?;
    let content_diverged = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    content_diverged.assert_status(422);
    assert!(
        content_diverged.json()["message"]
            .as_str()
            .expect("content divergence message")
            .contains("linkage diverged")
    );
    Ok(())
}

#[laravel::test]
async fn mixed_rows_write_independent_success_and_failure_outcomes_with_scale8_exactness(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-partial";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let mut outside = line(1, "20.00");
    outside.transaction_date = "2025-12-01".parse().unwrap();
    let (_extraction, envelope_id, item_ids) =
        stage_ready_rows(ws, user_id, fa, vec![line(0, "0.12345678"), outside]).await?;

    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["total"], json!(2));
    assert_eq!(response.json()["commit"]["inserted"], json!(1));
    assert_eq!(response.json()["commit"]["failed"], json!(1));
    assert_eq!(response.json()["commit"]["results"][0]["outcome"], json!("inserted"));
    assert_eq!(response.json()["commit"]["results"][1]["outcome"], json!("failed"));
    assert!(
        response.json()["commit"]["results"][1]["error"]
            .as_str()
            .expect("outside-period failure")
            .contains("outside the reconciliation statement period")
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 1);

    let committed_item = item_ids[0];
    let failed_item = item_ids[1];
    let states: Vec<String> = db::query!(
        "SELECT commit_state FROM ingestion_items
         WHERE workspace_id = {ws} AND id IN ({committed_item}, {failed_item})
         ORDER BY row_index"
    )
    .select_as()
    .await?;
    assert_eq!(
        states,
        vec!["statement_line_committed".to_string(), "commit_failed".to_string()]
    );

    let stored_amount: Option<Decimal> = db::query!(
        "SELECT amount FROM statement_lines
         WHERE workspace_id = {ws} AND reconciliation_id = {reconciliation_id}"
    )
    .scalar()
    .await?;
    assert_eq!(stored_amount, Some("0.12345678".parse::<Decimal>().unwrap()));
    Ok(())
}

#[laravel::test]
async fn a_line_that_the_database_refuses_leaves_the_others(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-refused";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(
        ws,
        user_id,
        fa,
        vec![line(0, "10.00"), line(1, "66.00"), line(2, "30.00")],
    )
    .await?;
    db::query!("ALTER TABLE statement_lines ADD CONSTRAINT refuses_66 CHECK (amount <> 66)")
        .statement()
        .await?;

    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    response.assert_status(200);
    let commit = &response.json()["commit"];
    assert_eq!(
        (&commit["inserted"], &commit["failed"]),
        (&json!(2), &json!(1)),
        "{commit}"
    );
    assert_eq!(
        commit["results"][1]["error"],
        "The database refused it. Whoever runs Books can find the reason in the server log."
    );
    assert_eq!(line_count(ws, reconciliation_id).await?, 2);
    Ok(())
}

#[laravel::test]
async fn direct_sql_cannot_forge_or_mutate_staged_statement_linkage(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-db-truth";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) =
        stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00"), line(1, "20.00")]).await?;

    let committed = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids[..1]))
        .await;
    committed.assert_status(200);
    let committed_line_id = committed.json()["commit"]["results"][0]["statement_line_id"]
        .as_str()
        .expect("committed line")
        .parse::<Uuid>()
        .unwrap();

    let unrelated_line_id = str::uuid();
    let unrelated_description = "unrelated statement line".to_string();
    let unrelated_amount = "99.00".to_string();
    let unrelated_date = "2025-11-04".to_string();
    let forge_item = item_ids[1];
    let forge = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "INSERT INTO statement_lines
             (id, workspace_id, reconciliation_id, transaction_date, description, amount)
             VALUES ({unrelated_line_id}, {ws}, {reconciliation_id}, {unrelated_date}::date, {unrelated_description}, {unrelated_amount}::numeric)"
        )
        .insert()
        .await?;
        db::query!(
            "UPDATE ingestion_items SET commit_state = 'commit_in_progress'
             WHERE workspace_id = {ws} AND id = {forge_item}"
        )
        .update()
        .await?;
        let forged_key = "forged-key".to_string();
        let staged_source = "staged_bridge".to_string();
        db::query!(
            "UPDATE ingestion_items
             SET commit_state = 'statement_line_committed',
                 committed_statement_line_id = {unrelated_line_id},
                 committed_reconciliation_id = {reconciliation_id},
                 commit_idempotency_key = {forged_key},
                 commit_applied_at = now(),
                 commit_source = {staged_source}
             WHERE workspace_id = {ws} AND id = {forge_item}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await;
    let forge_error = forge.expect_err("forged statement linkage must fail").to_string();
    assert!(
        forge_error.contains("untruthful_staged_statement_line_linkage")
            || forge_error.contains("incoherent_staged_statement_commit_linkage"),
        "unexpected forge error: {forge_error}"
    );

    let mutation = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let mutated_amount = "11.00".to_string();
        db::query!(
            "UPDATE statement_lines SET amount = {mutated_amount}::numeric, updated_at = now()
             WHERE workspace_id = {ws} AND id = {committed_line_id}"
        )
        .update()
        .await?;
        Ok(())
    })
    .await;
    let mutation_error = mutation
        .expect_err("post-commit statement mutation must fail")
        .to_string();
    assert!(
        mutation_error.contains("untruthful_staged_statement_line_linkage"),
        "unexpected mutation error: {mutation_error}"
    );
    let persisted_amount: Option<Decimal> =
        db::query!("SELECT amount FROM statement_lines WHERE workspace_id = {ws} AND id = {committed_line_id}")
            .scalar()
            .await?;
    assert_eq!(persisted_amount, Some("10.00".parse::<Decimal>().unwrap()));

    with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::set_statement_line_ignored(ws, user_id, reconciliation_id, committed_line_id, true)
            .await?;
        Ok(())
    })
    .await?;
    let replay = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids[..1]))
        .await;
    replay.assert_status(200);
    assert_eq!(replay.json()["commit"]["replayed"], json!(1));
    Ok(())
}

#[laravel::test]
async fn unicode_whitespace_description_canonically_links_without_truthfulness_failure(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-unicode-trim";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let mut spaced = line(0, "10.00");
    spaced.description = "\u{00a0}\t Unicode Canonical Description \u{3000} ".to_string();
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![spaced]).await?;

    let response = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(1));
    let line_id = response.json()["commit"]["results"][0]["statement_line_id"]
        .as_str()
        .expect("statement line")
        .parse::<Uuid>()
        .unwrap();
    let description: Option<String> =
        db::query!("SELECT description FROM statement_lines WHERE workspace_id = {ws} AND id = {line_id}")
            .scalar()
            .await?;
    assert_eq!(description.as_deref(), Some("Unicode Canonical Description"));
    Ok(())
}

#[laravel::test]
async fn committed_reconciliation_account_scope_cannot_be_repointed(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-account-scope-freeze";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    first.assert_status(200);

    let second_fa = financial_account_on_ledger(ws, "10100").await?;
    let repoint = db::query!(
        "UPDATE reconciliations SET financial_account_id = {second_fa}, updated_at = now()
         WHERE workspace_id = {ws} AND id = {reconciliation_id}"
    )
    .update()
    .await;
    assert!(
        repoint.is_err(),
        "committed reconciliation account repoint unexpectedly succeeded"
    );
    let persisted: Option<Uuid> = db::query!(
        "SELECT financial_account_id FROM reconciliations WHERE workspace_id = {ws} AND id = {reconciliation_id}"
    )
    .scalar()
    .await?;
    assert_eq!(persisted, Some(fa));

    let replay = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    replay.assert_status(200);
    assert_eq!(replay.json()["commit"]["replayed"], json!(1));
    Ok(())
}

#[laravel::test]
async fn reconfigure_cannot_move_committed_lines_outside_statement_period(app: Application) -> laravel::Result<()> {
    let slug = "recon-commit-reconfigure-period";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    first.assert_status(200);

    let invalid = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::reconfigure(
            ws,
            user_id,
            reconciliation_id,
            ReconfigureReconciliationInput {
                statement_start_date: None,
                statement_end_date: Some("2025-11-02".parse().unwrap()),
                beginning_balance: None,
                statement_ending_balance: None,
            },
        )
        .await
    })
    .await;
    assert!(
        invalid.is_err(),
        "reconfigure outside committed line period unexpectedly succeeded"
    );

    let valid = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::reconfigure(
            ws,
            user_id,
            reconciliation_id,
            ReconfigureReconciliationInput {
                statement_start_date: None,
                statement_end_date: Some("2025-11-03".parse().unwrap()),
                beginning_balance: None,
                statement_ending_balance: None,
            },
        )
        .await
    })
    .await?;
    assert_eq!(valid.statement_end_date, "2025-11-03".parse().unwrap());
    Ok(())
}

#[laravel::test]
async fn document_removal_preserves_committed_line_provenance_and_clear_fails_truthfully(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-document-removal";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    enable_staging(ws, user_id).await?;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let first = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    first.assert_status(200);
    let line_id = first.json()["commit"]["results"][0]["statement_line_id"]
        .as_str()
        .expect("statement line")
        .parse::<Uuid>()
        .unwrap();

    let clear = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::remove_statement_document(ws, user_id, reconciliation_id, true).await
    })
    .await;
    assert!(clear.is_err(), "clearing committed lines unexpectedly succeeded");

    let removed = with_workspace_context(ws, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        ReconciliationService::remove_statement_document(ws, user_id, reconciliation_id, false).await
    })
    .await?;
    assert_eq!(removed, 0);
    let page: Option<Option<i32>> =
        db::query!("SELECT page FROM statement_lines WHERE workspace_id = {ws} AND id = {line_id}")
            .scalar()
            .await?;
    assert_eq!(page, Some(Some(0)));
    let bbox: Option<Option<Value>> =
        db::query!("SELECT bbox FROM statement_lines WHERE workspace_id = {ws} AND id = {line_id}")
            .scalar()
            .await?;
    assert!(bbox.flatten().is_some(), "committed line bbox provenance was blanked");

    let replay = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    replay.assert_status(200);
    assert_eq!(replay.json()["commit"]["replayed"], json!(1));
    Ok(())
}

#[laravel::test]
async fn bridge_requires_mode_approved_rows_matching_account_and_workspace_scope(
    app: Application,
) -> laravel::Result<()> {
    let slug = "recon-commit-guards";
    let (ws, user) = workspace(&app, slug).await;
    let user_id = user.id as i64;
    let fa = financial_account(ws, user_id).await?;
    let reconciliation_id = reconciliation(ws, user_id, fa).await?;
    let (_extraction, envelope_id, item_ids) = stage_ready_rows(ws, user_id, fa, vec![line(0, "10.00")]).await?;

    let mode_blocked = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    mode_blocked.assert_status(422);
    assert_eq!(line_count(ws, reconciliation_id).await?, 0);

    enable_staging(ws, user_id).await?;
    let viewer = create_user("recon-commit-viewer@example.com").await;
    add_member(ws, viewer.id as i64, WorkspaceRole::Viewer).await;
    let viewer_attempt = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&viewer)
        .json(payload(envelope_id, reconciliation_id, &item_ids))
        .await;
    viewer_attempt.assert_status(403);
    assert_eq!(line_count(ws, reconciliation_id).await?, 0);

    let (other_ws, other_user) = workspace(&app, "recon-commit-other").await;
    let other_fa = financial_account(other_ws, other_user.id as i64).await?;
    let other_reconciliation = reconciliation(other_ws, other_user.id as i64, other_fa).await?;
    let cross_workspace = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, other_reconciliation, &item_ids))
        .await;
    cross_workspace.assert_status(422);
    assert_eq!(line_count(other_ws, other_reconciliation).await?, 0);

    let mismatched_reconciliation = reconciliation(ws, user_id, fa).await?;
    let second_fa = financial_account_on_ledger(ws, "10100").await?;
    db::query!(
        "UPDATE reconciliations SET financial_account_id = {second_fa}
         WHERE workspace_id = {ws} AND id = {mismatched_reconciliation}"
    )
    .update()
    .await?;
    let mismatched = app
        .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
        .acting_as(&user)
        .json(payload(envelope_id, mismatched_reconciliation, &item_ids))
        .await;
    mismatched.assert_status(422);
    assert_eq!(line_count(ws, mismatched_reconciliation).await?, 0);
    Ok(())
}

fn financial_account_scope_key(workspace_id: Uuid, financial_account_id: Uuid) -> i64 {
    let mut bytes = b"books.financial-account-scope.v1\0".to_vec();
    bytes.extend_from_slice(workspace_id.as_bytes());
    bytes.extend_from_slice(financial_account_id.as_bytes());
    let digest = Sha256::digest(bytes);
    i64::from_be_bytes(digest[..8].try_into().expect("sha256 digest has eight bytes"))
}

async fn run_legacy_commit_lock_shape(
    app: Application,
    workspace_id: Uuid,
    financial_account_id: Uuid,
    reconciliation_id: Uuid,
    locked_tx: Option<tokio::sync::oneshot::Sender<()>>,
    release_rx: Option<tokio::sync::oneshot::Receiver<()>>,
) -> laravel::Result<()> {
    app.scope(async move || {
        let conn = db::default_connection()?.outside_transaction();
        conn.transaction(async move |tx| {
            let key = financial_account_scope_key(workspace_id, financial_account_id);
            db::query!(tx, "SELECT pg_advisory_xact_lock({key})")
                .statement()
                .await?;
            db::query!(
                tx,
                "SELECT id FROM financial_accounts WHERE id = {financial_account_id} AND workspace_id = {workspace_id}"
            )
            .statement()
            .await?;
            db::query!(
                tx,
                "SELECT id FROM reconciliations WHERE id = {reconciliation_id} AND workspace_id = {workspace_id} FOR UPDATE"
            )
            .statement()
            .await?;
            if let Some(locked_tx) = locked_tx {
                let _ = locked_tx.send(());
            }
            if let Some(release_rx) = release_rx {
                let _ = release_rx.await;
            }
            db::query!(
                tx,
                "SELECT books_closed_through FROM workspaces WHERE id = {workspace_id} FOR SHARE"
            )
            .statement()
            .await?;
            Ok(())
        })
        .await
    })
    .await
}

#[laravel::test]
async fn two_connection_legacy_shape_first_serializes_staged_commit_without_deadlock(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-lock-legacy-first", 20).await?;
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
    let shape_app = external_app.clone();
    let shape = tokio::spawn(run_legacy_commit_lock_shape(
        shape_app,
        fixture.workspace_id,
        fixture.financial_account_id,
        fixture.reconciliation_id,
        Some(locked_tx),
        Some(release_rx),
    ));
    locked_rx
        .await
        .map_err(|_| laravel::Error::msg("legacy-shape lock signal missing"))?;

    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });

    wait_for_query_lock_wait(&external_app, "pg_advisory_xact_lock").await?;
    let _ = release_tx.send(());
    shape.await.map_err(|error| laravel::Error::msg(error.to_string()))??;
    let response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(20));
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn two_connection_staged_commit_first_serializes_legacy_shape_without_deadlock(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-lock-staged-first", 20).await?;
    let first_item_id = fixture.item_ids[0];
    let workspace_id = fixture.workspace_id;
    let (item_locked_tx, item_locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_item_tx, release_item_rx) = tokio::sync::oneshot::channel::<()>();
    let blocker_app = external_app.clone();
    let item_blocker = tokio::spawn(async move {
        blocker_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "SELECT id FROM ingestion_items WHERE id = {first_item_id} AND workspace_id = {workspace_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    let _ = item_locked_tx.send(());
                    let _ = release_item_rx.await;
                    Ok(())
                })
                .await
            })
            .await
    });
    item_locked_rx
        .await
        .map_err(|_| laravel::Error::msg("item blocker lock signal missing"))?;

    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });
    wait_for_query_lock_wait(&external_app, "FROM ingestion_items").await?;

    let shape_app = external_app.clone();
    let shape = tokio::spawn(run_legacy_commit_lock_shape(
        shape_app,
        fixture.workspace_id,
        fixture.financial_account_id,
        fixture.reconciliation_id,
        None,
        None,
    ));
    wait_for_query_lock_wait(&external_app, "pg_advisory_xact_lock").await?;
    let _ = release_item_tx.send(());
    item_blocker
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    response.assert_status(200);
    shape.await.map_err(|error| laravel::Error::msg(error.to_string()))??;
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 20);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

fn legacy_commit_payload(fixture: &ExternalFixture) -> Value {
    json!({
        "extraction_id": fixture.extraction_id,
        "commit": true,
        "auto_match": false,
        "financial_account_id": fixture.financial_account_id,
        "statement_start_date": "2025-11-01",
        "statement_end_date": "2025-11-30",
        "statement_ending_balance": "0",
    })
}

#[laravel::test]
async fn two_connection_real_legacy_first_serializes_staged_commit_without_deadlock(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-lock-real-legacy-first", 20).await?;
    let workspace_id = fixture.workspace_id;
    let (workspace_locked_tx, workspace_locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_workspace_tx, release_workspace_rx) = tokio::sync::oneshot::channel::<()>();
    let blocker_app = external_app.clone();
    let blocker = tokio::spawn(async move {
        blocker_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(tx, "SELECT id FROM workspaces WHERE id = {workspace_id} FOR UPDATE")
                        .statement()
                        .await?;
                    let _ = workspace_locked_tx.send(());
                    let _ = release_workspace_rx.await;
                    Ok(())
                })
                .await
            })
            .await
    });
    workspace_locked_rx
        .await
        .map_err(|_| laravel::Error::msg("workspace blocker lock signal missing"))?;

    let legacy_app = external_app.clone();
    let legacy_slug = fixture.slug.clone();
    let legacy_user = fixture.user.clone();
    let legacy_payload = legacy_commit_payload(&fixture);
    let legacy = tokio::spawn(async move {
        let request_app = legacy_app.clone();
        legacy_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{legacy_slug}/reconciliations/smart-upload"))
                    .acting_as(&legacy_user)
                    .json(legacy_payload)
                    .await
            })
            .await
    });
    wait_for_query_lock_wait(&external_app, "FROM workspaces").await?;

    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });
    wait_for_query_lock_wait(&external_app, "FROM statement_extractions").await?;
    let _ = release_workspace_tx.send(());
    blocker
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let legacy_response = legacy.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    let bridge_response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    legacy_response.assert_status(200);
    bridge_response.assert_status(200);
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 20);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn two_connection_staged_first_serializes_real_legacy_commit_without_deadlock(
    _app: Application,
) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-lock-real-staged-first", 20).await?;
    let first_item_id = fixture.item_ids[0];
    let workspace_id = fixture.workspace_id;
    let (item_locked_tx, item_locked_rx) = tokio::sync::oneshot::channel::<()>();
    let (release_item_tx, release_item_rx) = tokio::sync::oneshot::channel::<()>();
    let blocker_app = external_app.clone();
    let blocker = tokio::spawn(async move {
        blocker_app
            .scope(async move || {
                let conn = db::default_connection()?.outside_transaction();
                conn.transaction(async move |tx| {
                    db::query!(
                        tx,
                        "SELECT id FROM ingestion_items WHERE id = {first_item_id} AND workspace_id = {workspace_id} FOR UPDATE"
                    )
                    .statement()
                    .await?;
                    let _ = item_locked_tx.send(());
                    let _ = release_item_rx.await;
                    Ok(())
                })
                .await
            })
            .await
    });
    item_locked_rx
        .await
        .map_err(|_| laravel::Error::msg("item blocker lock signal missing"))?;

    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_ids = fixture.item_ids.clone();
    let bridge = tokio::spawn(async move {
        let request_app = bridge_app.clone();
        bridge_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                    .acting_as(&user)
                    .json(payload(envelope_id, reconciliation_id, &item_ids))
                    .await
            })
            .await
    });
    wait_for_query_lock_wait(&external_app, "FROM ingestion_items").await?;

    let legacy_app = external_app.clone();
    let legacy_slug = fixture.slug.clone();
    let legacy_user = fixture.user.clone();
    let legacy_payload = legacy_commit_payload(&fixture);
    let legacy = tokio::spawn(async move {
        let request_app = legacy_app.clone();
        legacy_app
            .scope(async move || {
                request_app
                    .post(format!("/w/{legacy_slug}/reconciliations/smart-upload"))
                    .acting_as(&legacy_user)
                    .json(legacy_payload)
                    .await
            })
            .await
    });
    wait_for_query_lock_wait(&external_app, "FROM statement_extractions").await?;
    let _ = release_item_tx.send(());
    blocker
        .await
        .map_err(|error| laravel::Error::msg(error.to_string()))??;
    let bridge_response = bridge.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    let legacy_response = legacy.await.map_err(|error| laravel::Error::msg(error.to_string()))?;
    bridge_response.assert_status(200);
    legacy_response.assert_status(200);
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 20);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
async fn external_scale_probe_300_rows(app: Application) -> laravel::Result<()> {
    let _ = app;
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-scale-300", 300).await?;
    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_ids = fixture.item_ids.clone();
    let started = std::time::Instant::now();
    let response = external_app
        .scope(async move || {
            bridge_app
                .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                .acting_as(&user)
                .json(payload(envelope_id, reconciliation_id, &item_ids))
                .await
        })
        .await;
    let elapsed = started.elapsed();
    println!("staged_reconciliation_scale_300 commit_ms={}", elapsed.as_millis());
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(300));
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 300);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}

#[laravel::test]
#[ignore]
async fn ignored_external_scale_probe_2300_rows(_app: Application) -> laravel::Result<()> {
    let external_app = external_test_app().await?;
    let fixture = external_fixture(&external_app, "recon-scale-2300", 2300).await?;
    let bridge_app = external_app.clone();
    let slug = fixture.slug.clone();
    let user = fixture.user.clone();
    let envelope_id = fixture.envelope_id;
    let reconciliation_id = fixture.reconciliation_id;
    let item_ids = fixture.item_ids.clone();
    let started = std::time::Instant::now();
    let response = external_app
        .scope(async move || {
            bridge_app
                .post(format!("/w/{slug}/ingestion/reconciliation-commits"))
                .acting_as(&user)
                .json(payload(envelope_id, reconciliation_id, &item_ids))
                .await
        })
        .await;
    let elapsed = started.elapsed();
    println!("staged_reconciliation_scale_2300 commit_ms={}", elapsed.as_millis());
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["inserted"], json!(2300));
    assert_eq!(line_count(fixture.workspace_id, fixture.reconciliation_id).await?, 2300);
    cleanup_external_fixture(&external_app, fixture.workspace_id, fixture.user.id as i64).await?;
    Ok(())
}
