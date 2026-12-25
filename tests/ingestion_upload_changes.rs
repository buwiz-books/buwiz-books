use app::ingestion::compatibility::{CompatibilityMode, CompatibilityService};
use app::ingestion::uploads::purge_refused_uploads;
use app::ingestion::{CommitState, IngestionActor, IngestionService, ReviewState};
use app::models::{User, WorkspaceRole};
use app::proposals::{
    NewProposalInput, ProposalActionFamily, ProposalEffectInput, ProposalService, SubmitProposalInput,
};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::str::{self, Uuid};
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

async fn create_user(email: &str) -> User {
    let password = Password::from("UploadChanges!2026");
    create!(User {
        name: "Upload Changes",
        email,
        email_verified_at: laravel::now(),
        password: &password,
    })
    .await
    .expect("create user")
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

async fn viewer(workspace_id: Uuid, email: &str) -> User {
    let user = create_user(email).await;
    let id = str::uuid();
    let user_id = user.id as i64;
    let role = WorkspaceRole::Viewer.as_str();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({id}, {workspace_id}, {user_id}, {role})"
        )
        .insert()
        .await
    })
    .await
    .expect("add viewer");
    user
}

/// Uploads a CSV file without an account.
async fn post_upload(app: &Application, user: &User, slug: &str, key: &str, csv: &str) -> TestResponse {
    app.post(format!("/w/{slug}/ingestion/uploads"))
        .acting_as(user)
        .json(json!({
            "ingestion_idempotency_key": key,
            "filename": "bank.csv",
            "csv_content": csv,
            "date_format": "YYYY-MM-DD",
        }))
        .await
}

async fn upload(app: &Application, user: &User, slug: &str, key: &str, csv: &str) -> Uuid {
    let response = post_upload(app, user, slug, key, csv).await;
    response.assert_status(201);
    response.json()["upload"]["envelope_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

async fn rows(app: &Application, user: &User, slug: &str, envelope_id: Uuid) -> Vec<Value> {
    let response = app
        .get(format!("/w/{slug}/ingestion/items?envelope_id={envelope_id}"))
        .acting_as(user)
        .await;
    response.assert_status(200);
    response.json()["items"].as_array().expect("items").clone()
}

async fn bank_account(workspace_id: Uuid, number: &str, currency: &str) -> laravel::Result<Uuid> {
    let id = str::uuid();
    let (number, currency) = (number.to_string(), currency.to_string());
    db::query!(
        "INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
         SELECT {id}, workspace_id, id, 'Operating Bank', 'bank', {currency}
         FROM accounts WHERE workspace_id = {workspace_id} AND account_number = {number}"
    )
    .insert()
    .await?;
    Ok(id)
}

async fn ledger_account(workspace_id: Uuid, number: &str) -> laravel::Result<Uuid> {
    let number = number.to_string();
    db::query!("SELECT id FROM accounts WHERE workspace_id = {workspace_id} AND account_number = {number}")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("ledger account missing"))
}

async fn assign(app: &Application, user: &User, slug: &str, envelope_id: Uuid, account_id: Uuid) -> TestResponse {
    app.post(format!("/w/{slug}/ingestion/envelopes/{envelope_id}/financial-account"))
        .acting_as(user)
        .json(json!({ "financial_account_id": account_id }))
        .await
}

async fn remove(app: &Application, user: &User, slug: &str, envelope_id: Uuid) -> TestResponse {
    app.delete(format!("/w/{slug}/ingestion/envelopes/{envelope_id}"))
        .acting_as(user)
        .await
}

/// Books the first row of an upload that has an account, as a draft or as a posted entry.
async fn book_first_row(
    app: &Application,
    user: &User,
    slug: &str,
    workspace_id: Uuid,
    envelope_id: Uuid,
    post: bool,
) -> laravel::Result<()> {
    let user_id = user.id as i64;
    let item_id: Uuid = rows(app, user, slug, envelope_id).await[0]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let actor = IngestionActor::user(user_id, str::uuid());
        IngestionService::transition_review_state(workspace_id, item_id, ReviewState::Ready, actor, None).await?;
        IngestionService::transition_commit_state(workspace_id, item_id, CommitState::ReadyToCommit, actor, None).await
    })
    .await?;
    let response = app
        .post(format!("/w/{slug}/ingestion/bank-import-commits"))
        .acting_as(user)
        .json(json!({
            "envelope_id": envelope_id,
            "item_ids": [item_id],
            "default_category_id": ledger_account(workspace_id, "60100").await?,
            "post": post,
        }))
        .await;
    response.assert_status(200);
    assert_eq!(response.json()["commit"]["created"], 1, "{}", response.json());
    Ok(())
}

async fn permit_staged_commits(workspace_id: Uuid, user: &User) -> laravel::Result<()> {
    let user_id = user.id as i64;
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let actor = IngestionActor::user(user_id, str::uuid());
        for mode in [CompatibilityMode::ShadowStaging, CompatibilityMode::StagingOptional] {
            CompatibilityService::set_mode(workspace_id, WorkspaceRole::Owner, mode, actor, None).await?;
        }
        Ok(())
    })
    .await
}

/// Puts the first row of an upload into an open proposal.
async fn propose_first_row(
    app: &Application,
    user: &User,
    slug: &str,
    workspace_id: Uuid,
    envelope_id: Uuid,
) -> laravel::Result<()> {
    let user_id = user.id as i64;
    let category_id = ledger_account(workspace_id, "60100").await?;
    let item_id = rows(app, user, slug, envelope_id).await[0]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    with_workspace_context(workspace_id, Some(user_id), WorkspaceRole::Owner, async move |_| {
        let actor = IngestionActor::user(user_id, str::uuid());
        let draft = ProposalService::create_draft(
            NewProposalInput {
                workspace_id,
                proposal_type: "staged_row_effects".into(),
                idempotency_key: "first-row".into(),
                effects: vec![ProposalEffectInput {
                    ingestion_item_id: item_id,
                    action_family: ProposalActionFamily::AssignCategory,
                    target_account_id: Some(category_id),
                    target_party_id: None,
                    tags: Vec::new(),
                    review_route: None,
                }],
                agent_provenance: None,
                rule_version_id: None,
                simulation_id: None,
            },
            actor,
        )
        .await?;
        let submission = SubmitProposalInput {
            workspace_id,
            proposal_id: draft.proposal_id,
            expected_payload_sha256: draft.payload_sha256,
            expected_base_state_sha256: draft.base_state_sha256,
            idempotency_key: "first-row-submit".into(),
        };
        ProposalService::submit(submission, actor).await?;
        Ok(())
    })
    .await
}

async fn stored_file_count(workspace_id: Uuid) -> laravel::Result<i64> {
    Ok(
        db::query!("SELECT COUNT(*) FROM ingestion_artifacts WHERE workspace_id = {workspace_id} AND data IS NOT NULL")
            .scalar()
            .await?
            .unwrap_or(0),
    )
}

const CSV: &str = "date,description,amount\n2026-12-01,Coffee,-120.00\n2026-12-02,Deposit,500.00\n";

#[laravel::test]
async fn an_upload_without_an_account_gets_one_later(app: Application) -> laravel::Result<()> {
    let slug = "upload-account";
    let (ws, owner) = workspace(&app, slug).await;
    let account_id = bank_account(ws, "10200", "PHP").await?;
    let envelope_id = upload(&app, &owner, slug, "bank-file", CSV).await;
    let staged = rows(&app, &owner, slug, envelope_id).await;

    let reader = viewer(ws, "upload-account-viewer@example.com").await;
    assign(&app, &reader, slug, envelope_id, account_id)
        .await
        .assert_status(403);
    let (other_ws, stranger) = workspace(&app, "upload-account-other").await;
    let other_account = bank_account(other_ws, "10200", "PHP").await?;
    assign(&app, &stranger, "upload-account-other", envelope_id, other_account)
        .await
        .assert_status(404);
    assign(&app, &owner, slug, str::uuid(), account_id)
        .await
        .assert_status(404);
    assign(&app, &owner, slug, envelope_id, str::uuid())
        .await
        .assert_status(422);
    let assigned = assign(&app, &owner, slug, envelope_id, account_id).await;
    assigned.assert_status(200);
    assert_eq!(
        assigned.json()["envelope"]["financial_account_id"],
        json!(account_id),
        "{}",
        assigned.json()
    );

    let assigned_rows = rows(&app, &owner, slug, envelope_id).await;
    assert_eq!(assigned_rows.len(), 2);
    for (before, after) in staged.iter().zip(&assigned_rows) {
        assert_eq!(before["id"], after["id"]);
        assert_ne!(before["dedupe_hash"], after["dedupe_hash"]);
        assert_eq!(after["duplicate_metadata"]["dedupe_hash"], after["dedupe_hash"]);
        assert_eq!(after["duplicate_metadata"]["duplicate_detected"], false);
        assert_eq!(after["review_state"], "unreviewed");
    }
    Ok(())
}

#[laravel::test]
async fn the_rows_are_compared_with_the_books_when_the_upload_gets_its_account(
    app: Application,
) -> laravel::Result<()> {
    let slug = "upload-account-booked";
    let (ws, owner) = workspace(&app, slug).await;
    let account_id = bank_account(ws, "10200", "PHP").await?;
    let envelope_id = upload(&app, &owner, slug, "bank-file", CSV).await;
    let import = app
        .post(format!("/w/{slug}/transactions/import/bank/commit"))
        .acting_as(&owner)
        .json(json!({
            "bank_account_id": ledger_account(ws, "10200").await?,
            "default_category_id": ledger_account(ws, "60100").await?,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "post": false,
            "rows": [{ "row": 2, "date": "2026-12-01", "description": "Coffee", "amount": "-120.00" }],
        }))
        .await;
    import.assert_status(200);

    assign(&app, &owner, slug, envelope_id, account_id)
        .await
        .assert_status(200);

    let assigned = rows(&app, &owner, slug, envelope_id).await;
    let coffee = &assigned[0]["duplicate_metadata"];
    assert_eq!(assigned[0]["review_state"], "needs_review");
    assert_eq!(coffee["duplicate_detected"], true);
    assert_eq!(coffee["existing_journal_match"]["match_type"], "possible_duplicate");
    assert_eq!(
        coffee["existing_journal_match"]["entry_number"],
        import.json()["results"][0]["entry_number"]
    );
    assert_eq!(assigned[1]["review_state"], "unreviewed");
    assert_eq!(assigned[1]["duplicate_metadata"]["duplicate_detected"], false);
    Ok(())
}

#[laravel::test]
async fn a_refused_account_is_explained_in_plain_words(app: Application) -> laravel::Result<()> {
    let slug = "upload-account-refused";
    let (ws, owner) = workspace(&app, slug).await;
    let pesos = bank_account(ws, "10200", "PHP").await?;
    let dollars = bank_account(ws, "10100", "USD").await?;
    let envelope_id = upload(&app, &owner, slug, "bank-file", CSV).await;
    let detail = app
        .get(format!("/w/{slug}/ingestion/envelopes/{envelope_id}"))
        .acting_as(&owner)
        .await;
    assert_eq!(detail.json()["currency_code"], "PHP");

    let other_currency = assign(&app, &owner, slug, envelope_id, dollars).await;
    other_currency.assert_status(422);
    assert_eq!(
        other_currency.json()["message"],
        "This account uses another currency than the rows of the upload."
    );

    propose_first_row(&app, &owner, slug, ws, envelope_id).await?;
    let in_use = assign(&app, &owner, slug, envelope_id, pesos).await;
    in_use.assert_status(422);
    assert_eq!(
        in_use.json()["message"],
        "Rows of this upload are in the books or in an open proposal, so its account stays."
    );
    Ok(())
}

#[laravel::test]
async fn an_upload_does_not_change_while_a_migration_blocks_writes(app: Application) -> laravel::Result<()> {
    let slug = "upload-frozen";
    let (ws, owner) = workspace(&app, slug).await;
    let account_id = bank_account(ws, "10200", "PHP").await?;
    let envelope_id = upload(&app, &owner, slug, "bank-file", CSV).await;
    propose_first_row(&app, &owner, slug, ws, envelope_id).await?;
    // How a migration starts is not the subject here, and the triggers accept the state only from the migration.
    db::query!("ALTER TABLE workspace_migration_states DISABLE TRIGGER USER")
        .statement()
        .await?;
    db::query!(
        "UPDATE workspace_migration_states
         SET current_authoritative_system = 'quickbooks_online', migration_interaction_mode = 'migration_trial'
         WHERE workspace_id = {ws}"
    )
    .update()
    .await?;

    for blocked in [
        assign(&app, &owner, slug, envelope_id, account_id).await,
        remove(&app, &owner, slug, envelope_id).await,
    ] {
        blocked.assert_status(409);
        assert!(blocked.text().contains("operational writes"), "{}", blocked.text());
    }
    Ok(())
}

#[laravel::test]
async fn a_removed_upload_loses_its_rows_and_its_file(app: Application) -> laravel::Result<()> {
    let slug = "upload-remove";
    let (ws, owner) = workspace(&app, slug).await;
    let staged = upload(&app, &owner, slug, "wrong-file", CSV).await;
    let refused = upload(
        &app,
        &owner,
        slug,
        "refused-file",
        "date,description,amount\nnot a date,Coffee,-120.00\n",
    )
    .await;
    let kept = upload(
        &app,
        &owner,
        slug,
        "kept-file",
        "date,description,amount\n2026-12-03,Taxi,-300.00\n",
    )
    .await;
    let reader = viewer(ws, "upload-remove-viewer@example.com").await;
    remove(&app, &reader, slug, staged).await.assert_status(403);
    let (_, stranger) = workspace(&app, "upload-remove-other").await;
    remove(&app, &stranger, "upload-remove-other", staged)
        .await
        .assert_status(404);
    remove(&app, &owner, slug, staged).await.assert_status(200);
    remove(&app, &owner, slug, refused).await.assert_status(200);
    remove(&app, &owner, slug, staged).await.assert_status(404);

    assert_eq!(rows(&app, &owner, slug, staged).await, Vec::<Value>::new());
    assert_eq!(rows(&app, &owner, slug, kept).await.len(), 1);
    let all = app.get(format!("/w/{slug}/ingestion/items")).acting_as(&owner).await;
    assert_eq!(all.json()["items"].as_array().expect("items").len(), 1);
    let uploads = app
        .get(format!("/w/{slug}/ingestion/envelopes"))
        .acting_as(&owner)
        .await;
    assert_eq!(uploads.json()["envelopes"].as_array().expect("envelopes").len(), 1);
    let stored_files: Vec<Uuid> =
        db::query!("SELECT envelope_id FROM ingestion_artifacts WHERE workspace_id = {ws} AND data IS NOT NULL")
            .select_as()
            .await?;
    assert_eq!(stored_files, [kept]);

    let same_request = post_upload(&app, &owner, slug, "wrong-file", CSV).await;
    same_request.assert_status(409);
    let again = post_upload(&app, &owner, slug, "wrong-file-again", CSV).await;
    again.assert_status(201);
    assert_eq!(again.json()["upload"]["payload_reuse_envelope_ids"], json!([]));
    let again = again.json()["upload"]["envelope_id"].as_str().unwrap().parse().unwrap();
    for row in rows(&app, &owner, slug, again).await {
        assert_eq!(row["duplicate_metadata"]["duplicate_detected"], false);
    }
    Ok(())
}

#[laravel::test]
async fn an_upload_with_a_row_in_the_books_stays(app: Application) -> laravel::Result<()> {
    for (slug, post, committed) in [
        ("upload-draft", false, "journal_draft_committed"),
        ("upload-posted", true, "journal_post_committed"),
    ] {
        let (ws, owner) = workspace(&app, slug).await;
        permit_staged_commits(ws, &owner).await?;
        let account_id = bank_account(ws, "10200", "PHP").await?;
        let envelope_id = upload(&app, &owner, slug, "bank-file", CSV).await;
        assign(&app, &owner, slug, envelope_id, account_id)
            .await
            .assert_status(200);
        book_first_row(&app, &owner, slug, ws, envelope_id, post).await?;

        remove(&app, &owner, slug, envelope_id).await.assert_status(409);
        let kept = rows(&app, &owner, slug, envelope_id).await;
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0]["commit_state"], committed);
        assert_eq!(stored_file_count(ws).await?, 1);
    }
    Ok(())
}

#[laravel::test]
async fn an_upload_with_a_row_in_an_open_proposal_stays(app: Application) -> laravel::Result<()> {
    let slug = "upload-proposed";
    let (ws, owner) = workspace(&app, slug).await;
    let envelope_id = upload(&app, &owner, slug, "bank-file", CSV).await;
    propose_first_row(&app, &owner, slug, ws, envelope_id).await?;

    remove(&app, &owner, slug, envelope_id).await.assert_status(409);
    assert_eq!(rows(&app, &owner, slug, envelope_id).await.len(), 2);
    assert_eq!(stored_file_count(ws).await?, 1);
    Ok(())
}

#[laravel::test]
async fn a_person_uploads_at_most_twenty_files_a_minute(app: Application) {
    let slug = "upload-limit";
    let (_, owner) = workspace(&app, slug).await;
    for number in 0..20 {
        upload(&app, &owner, slug, &format!("file-{number}"), CSV).await;
    }
    post_upload(&app, &owner, slug, "one-more", CSV)
        .await
        .assert_status(429);

    app.travel(2.minutes());
    upload(&app, &owner, slug, "one-more", CSV).await;
}

#[laravel::test]
async fn the_file_of_a_refused_upload_is_deleted_after_thirty_days(app: Application) -> laravel::Result<()> {
    let slug = "upload-refused";
    let (ws, owner) = workspace(&app, slug).await;
    let refused = upload(
        &app,
        &owner,
        slug,
        "refused-file",
        "date,description,amount\nnot a date,Coffee,-120.00\n",
    )
    .await;
    let staged = upload(&app, &owner, slug, "bank-file", CSV).await;
    let stored_files = async || {
        db::query!(
            "SELECT envelope_id FROM ingestion_artifacts
             WHERE workspace_id = {ws} AND data IS NOT NULL
             ORDER BY created_at, id"
        )
        .select_as::<Uuid>()
        .await
    };

    app.travel(29.days());
    purge_refused_uploads().await?;
    assert_eq!(stored_files().await?.len(), 2);

    app.travel(2.days());
    purge_refused_uploads().await?;
    assert_eq!(stored_files().await?, [staged]);
    let state: Option<String> =
        db::query!("SELECT ingestion_state FROM ingestion_envelopes WHERE workspace_id = {ws} AND id = {refused}")
            .scalar()
            .await?;
    assert_eq!(state.as_deref(), Some("quarantined"));
    Ok(())
}
