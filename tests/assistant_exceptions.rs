use app::assistant::exceptions::{MAX_EXCEPTION_ITEMS, run_operation_in_context};
use app::ingestion::compatibility::{CompatibilityMode, CompatibilityService};
use app::ingestion::manual_csv::{ManualCsvStagingService, ManualCsvUploadInput};
use app::ingestion::{CommitState, IngestionActor, IngestionService, ItemIngestionState, ReviewState};
use app::models::{User, Workspace, WorkspaceRole};
use app::seeders::seed_demo_workspaces;
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::{
    db,
    foundation::Application,
    str::{self, Uuid},
    testing::MakesHttpRequests,
};
use serde_json::{Value, json};
use std::collections::HashSet;

const EXCEPTIONS_PATH: &str = "/w/manila-trading/assistant/exceptions";
const ACTIVITY_PATH: &str = "/w/manila-trading/assistant/messages";

async fn demo() -> laravel::Result<(User, Workspace)> {
    seed_demo_workspaces().await?;
    with_admin_context(async move || {
        let mut users: Vec<User> = db::query!("SELECT * FROM users WHERE email='demo@books.local'")
            .select_as()
            .await?;
        let mut workspaces: Vec<Workspace> = db::query!("SELECT * FROM workspaces WHERE slug='manila-trading'")
            .select_as()
            .await?;
        Ok((users.remove(0), workspaces.remove(0)))
    })
    .await
}

/// A new business with one bank account and staging turned on.
struct Business {
    id: Uuid,
    slug: String,
    owner: User,
    bank: Uuid,
}

impl Business {
    async fn open(app: &Application, slug: &str) -> laravel::Result<Self> {
        let owner = User::factory().create().await?;
        let created = app
            .post("/workspaces")
            .acting_as(&owner)
            .json(json!({
                "name": slug,
                "slug": slug,
                "functional_currency": "PHP",
                "timezone": "Asia/Manila",
                "coa_preset": "philippines_smb",
            }))
            .await;
        created.assert_status(201);
        let id: Uuid = created.json()["workspace"]["id"].as_str().unwrap().parse().unwrap();
        let bank = str::uuid();
        let owner_id = i64::try_from(owner.id).unwrap();
        with_workspace_context(id, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            db::query!(
                "INSERT INTO financial_accounts (id, workspace_id, account_id, name, account_kind, currency_code)
                 SELECT {bank}, workspace_id, id, 'Main Bank', 'bank', 'PHP'
                 FROM accounts WHERE workspace_id = {id} AND account_number = '10100'"
            )
            .insert()
            .await?;
            for mode in [CompatibilityMode::ShadowStaging, CompatibilityMode::StagingOptional] {
                CompatibilityService::set_mode(id, WorkspaceRole::Owner, mode, actor(owner_id), None).await?;
            }
            Ok(())
        })
        .await?;
        Ok(Self {
            id,
            slug: slug.to_string(),
            owner,
            bank,
        })
    }

    fn owner_id(&self) -> i64 {
        i64::try_from(self.owner.id).unwrap()
    }

    async fn reconciliation(&self, status: &'static str) -> laravel::Result<Uuid> {
        let (id, workspace, bank) = (str::uuid(), self.id, self.bank);
        with_workspace_context(workspace, Some(self.owner_id()), WorkspaceRole::Owner, async move |_| {
            db::query!(
                "INSERT INTO reconciliations (id, workspace_id, financial_account_id, statement_start_date, statement_end_date, statement_ending_balance, status)
                 VALUES ({id}, {workspace}, {bank}, DATE '2026-10-01', DATE '2026-12-31', 1000.00, {status})"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await?;
        Ok(id)
    }

    async fn statement_lines(&self, reconciliation: Uuid, date: &'static str, count: i32) -> laravel::Result<()> {
        let workspace = self.id;
        with_workspace_context(workspace, Some(self.owner_id()), WorkspaceRole::Owner, async move |_| {
            db::query!(
                "INSERT INTO statement_lines (id, workspace_id, reconciliation_id, transaction_date, description, amount)
                 SELECT gen_random_uuid(), {workspace}, {reconciliation}, {date}::date, 'Bank line ' || n, -250.00
                 FROM generate_series(1, {count}::int) AS n"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await
    }

    /// Stages a CSV upload, and returns its envelope and its rows in file order.
    async fn stage(&self, csv: &str) -> laravel::Result<(Uuid, Vec<Uuid>)> {
        let (workspace, bank, owner_id) = (self.id, self.bank, self.owner_id());
        let csv_bytes = csv.as_bytes().to_vec();
        with_workspace_context(workspace, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            let upload = ManualCsvStagingService::stage_upload(
                ManualCsvUploadInput {
                    workspace_id: workspace,
                    filename: Some("bank.csv".into()),
                    csv_bytes,
                    ingestion_idempotency_key: format!("stage-{}", str::uuid()),
                    financial_account_id: Some(bank),
                    date_format: "YYYY-MM-DD".into(),
                    positive_is_inflow: true,
                },
                actor(owner_id),
            )
            .await?;
            let envelope = upload.envelope_id;
            let items = db::query!(
                "SELECT id FROM ingestion_items
                 WHERE workspace_id = {workspace} AND envelope_id = {envelope}
                 ORDER BY row_index"
            )
            .select_as()
            .await?;
            Ok((envelope, items))
        })
        .await
    }

    async fn review(&self, item: Uuid, next: ReviewState) -> laravel::Result<()> {
        let (workspace, owner_id) = (self.id, self.owner_id());
        with_workspace_context(workspace, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            IngestionService::transition_review_state(workspace, item, next, actor(owner_id), None).await
        })
        .await
    }

    /// Commits a staged row as a draft journal.
    async fn commit(&self, app: &Application, envelope: Uuid, item: Uuid) -> laravel::Result<()> {
        let (workspace, owner_id) = (self.id, self.owner_id());
        self.review(item, ReviewState::Ready).await?;
        let category: Uuid = with_workspace_context(workspace, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            IngestionService::transition_commit_state(
                workspace,
                item,
                CommitState::ReadyToCommit,
                actor(owner_id),
                None,
            )
            .await?;
            db::query!("SELECT id FROM accounts WHERE workspace_id = {workspace} AND account_number = '40100'")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("income account missing"))
        })
        .await?;
        let committed = app
            .post(format!("/w/{}/ingestion/bank-import-commits", self.slug))
            .acting_as(&self.owner)
            .json(json!({
                "envelope_id": envelope,
                "item_ids": [item],
                "default_category_id": category,
                "post": false,
            }))
            .await;
        committed.assert_status(200);
        assert_eq!(committed.json()["commit"]["created"], 1);
        Ok(())
    }

    async fn quarantine(&self, item: Uuid) -> laravel::Result<()> {
        let (workspace, owner_id) = (self.id, self.owner_id());
        with_workspace_context(workspace, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            let next = ItemIngestionState::Quarantined;
            IngestionService::transition_item_ingestion_state(workspace, item, next, actor(owner_id), None).await
        })
        .await
    }

    async fn reject(&self, item: Uuid) -> laravel::Result<()> {
        let (workspace, owner_id) = (self.id, self.owner_id());
        self.review(item, ReviewState::Rejected).await?;
        with_workspace_context(workspace, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            let next = CommitState::CommitNotApplicable;
            IngestionService::transition_commit_state(workspace, item, next, actor(owner_id), None).await
        })
        .await
    }

    async fn assign_account(&self, item: Uuid) -> laravel::Result<()> {
        let workspace = self.id;
        with_workspace_context(
            workspace,
            Some(self.owner_id()),
            WorkspaceRole::Owner,
            async move |_| {
                db::query!(
                    "INSERT INTO ingestion_item_staging_assignments (id, workspace_id, item_id, assigned_account_id)
                 SELECT gen_random_uuid(), workspace_id, {item}, id
                 FROM accounts WHERE workspace_id = {workspace} AND account_number = '50100'"
                )
                .insert()
                .await?;
                Ok(())
            },
        )
        .await
    }

    /// Adds a proposal that expires the given number of hours from now.
    async fn proposal(&self, status: &'static str, expires_in_hours: i32) -> laravel::Result<()> {
        let (workspace, owner_id) = (self.id, self.owner_id());
        let (id, version, sha) = (str::uuid(), str::uuid(), "a".repeat(64));
        with_workspace_context(workspace, Some(owner_id), WorkspaceRole::Owner, async move |_| {
            db::query!(
                "INSERT INTO proposals (id, workspace_id, proposal_type, status, active_payload_version_id, active_payload_sha256, base_state_sha256, expires_at, nonce, submitted_at, creation_idempotency_key, actor_type, actor_user_id, correlation_id)
                 VALUES ({id}, {workspace}, 'staged_row_effects', {status}, {version}, {sha}, {sha}, NOW() + make_interval(hours => {expires_in_hours}::int), gen_random_uuid(), NOW(), {id}::text, 'user', {owner_id}, {id})"
            )
            .insert()
            .await?;
            db::query!(
                "INSERT INTO proposal_payload_versions (id, workspace_id, proposal_id, version_number, schema_version, canonical_payload_json, payload_sha256, canonical_base_state_json, base_state_sha256, actor_type, actor_user_id, correlation_id, sealed_at)
                 VALUES ({version}, {workspace}, {id}, 1, 'books.proposal.payload.v1', '{{}}', {sha}, '{{}}', {sha}, 'user', {owner_id}, {id}, NOW())"
            )
            .insert()
            .await?;
            Ok(())
        })
        .await
    }

    async fn overview(&self, app: &Application) -> Value {
        let response = app
            .get(format!("/w/{}/assistant/exceptions", self.slug))
            .acting_as(&self.owner)
            .await;
        response.assert_status(200);
        response.json()
    }

    async fn report(&self, app: &Application, operation: &str) -> Value {
        self.overview(app).await["reports"]
            .as_array()
            .unwrap()
            .iter()
            .find(|report| report["operation"] == operation)
            .unwrap()
            .clone()
    }
}

fn actor(user_id: i64) -> IngestionActor {
    IngestionActor::user(user_id, str::uuid())
}

/// The source and the count of each group, in the order of the report.
fn counts_by_source(report: &Value) -> Vec<(Uuid, i64)> {
    report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| {
            let source = group["source_id"].as_str().unwrap().parse().unwrap();
            (source, group["item_count"].as_i64().unwrap())
        })
        .collect()
}

#[laravel::test]
async fn assistant_exceptions_return_full_server_counts_grouped_by_source(app: Application) -> laravel::Result<()> {
    let (user, workspace) = demo().await?;

    // Baseline overview works with zero model calls
    let baseline = app.get(EXCEPTIONS_PATH).acting_as(&user).await;
    baseline.assert_status(200);
    let base_json: Value = baseline.json();
    let base_reports = base_json["reports"].as_array().unwrap();
    assert_eq!(base_reports.len(), 4);
    let base_stmt_count = base_reports
        .iter()
        .find(|r| r["operation"] == "exceptions.statement_lines")
        .unwrap()["total_count"]
        .as_i64()
        .unwrap();
    let base_prop_count = base_reports
        .iter()
        .find(|r| r["operation"] == "exceptions.stale_proposals")
        .unwrap()["total_count"]
        .as_i64()
        .unwrap();

    // Seed 28 unmatched statement lines on an in_progress reconciliation (> MAX_EXCEPTION_ITEMS = 25)
    // plus 2 lines on a completed reconciliation (must be excluded).
    let open_rec_id = str::uuid();
    let done_rec_id = str::uuid();
    let stale_prop_id = str::uuid();
    let ok_prop_id = str::uuid();
    let ws_id = workspace.id;
    let uid = i64::try_from(user.id).unwrap();

    with_workspace_context(ws_id, Some(uid), WorkspaceRole::Owner, async move |_| {
        #[derive(db::FromRow)]
        struct FaRow {
            id: Uuid,
        }
        let fa: FaRow = db::query!("SELECT id FROM financial_accounts WHERE workspace_id = {ws_id} LIMIT 1")
            .select_as()
            .await?
            .remove(0);
        let fa_id = fa.id;

        db::query!(
            "INSERT INTO reconciliations (id, workspace_id, financial_account_id, statement_start_date, statement_end_date, statement_ending_balance, status)
             VALUES ({open_rec_id}, {ws_id}, {fa_id}, DATE '2026-12-01', DATE '2026-12-31', 100000.00, 'in_progress')"
        )
        .statement()
        .await?;

        db::query!(
            "INSERT INTO reconciliations (id, workspace_id, financial_account_id, statement_start_date, statement_end_date, statement_ending_balance, status)
             VALUES ({done_rec_id}, {ws_id}, {fa_id}, DATE '2026-11-01', DATE '2026-11-30', 50000.00, 'completed')"
        )
        .statement()
        .await?;

        for i in 0..28 {
            let line_id = str::uuid();
            let desc = format!("Unmatched bank line #{i}");
            let ref_no = format!("REF-{i:03}");
            db::query!(
                "INSERT INTO statement_lines (id, workspace_id, reconciliation_id, transaction_date, description, reference, amount)
                 VALUES ({line_id}, {ws_id}, {open_rec_id}, DATE '2026-12-10', {desc}, {ref_no}, -250.00)"
            )
            .statement()
            .await?;
        }
        for i in 0..2 {
            let line_id = str::uuid();
            let desc = format!("Completed rec line #{i}");
            db::query!(
                "INSERT INTO statement_lines (id, workspace_id, reconciliation_id, transaction_date, description, amount)
                 VALUES ({line_id}, {ws_id}, {done_rec_id}, DATE '2026-11-10', {desc}, -100.00)"
            )
            .statement()
            .await?;
        }

        // Seed 1 stale proposal (must appear) and 1 approved proposal (must be excluded)
        let sha = "a".repeat(64);
        let p_ver1 = str::uuid();
        let p_ver2 = str::uuid();
        let corr1 = str::uuid();
        let corr2 = str::uuid();
        let idem1 = format!("test-stale-{stale_prop_id}");
        let idem2 = format!("test-ok-{ok_prop_id}");
        db::query!(
            "INSERT INTO proposals (id, workspace_id, proposal_type, status, active_payload_version_id, active_payload_sha256, base_state_sha256, creation_idempotency_key, actor_type, actor_user_id, correlation_id)
             VALUES ({stale_prop_id}, {ws_id}, 'staged_row_effects', 'stale', {p_ver1}, {sha}, {sha}, {idem1}, 'user', {uid}, {corr1})"
        )
        .statement()
        .await?;
        db::query!(
            "INSERT INTO proposal_payload_versions (id, workspace_id, proposal_id, version_number, schema_version, canonical_payload_json, payload_sha256, canonical_base_state_json, base_state_sha256, actor_type, actor_user_id, correlation_id, sealed_at)
             VALUES ({p_ver1}, {ws_id}, {stale_prop_id}, 1, 'books.proposal.payload.v1', '{{}}', {sha}, '{{}}', {sha}, 'user', {uid}, {corr1}, NOW())"
        )
        .statement()
        .await?;
        db::query!(
            "INSERT INTO proposals (id, workspace_id, proposal_type, status, active_payload_version_id, active_payload_sha256, base_state_sha256, creation_idempotency_key, actor_type, actor_user_id, correlation_id)
             VALUES ({ok_prop_id}, {ws_id}, 'staged_row_effects', 'approved', {p_ver2}, {sha}, {sha}, {idem2}, 'user', {uid}, {corr2})"
        )
        .statement()
        .await?;
        db::query!(
            "INSERT INTO proposal_payload_versions (id, workspace_id, proposal_id, version_number, schema_version, canonical_payload_json, payload_sha256, canonical_base_state_json, base_state_sha256, actor_type, actor_user_id, correlation_id, sealed_at)
             VALUES ({p_ver2}, {ws_id}, {ok_prop_id}, 1, 'books.proposal.payload.v1', '{{}}', {sha}, '{{}}', {sha}, 'user', {uid}, {corr2}, NOW())"
        )
        .statement()
        .await?;

        Ok(())
    })
    .await?;

    // 1. Overview endpoint reports exact full server count (28) while bounding items to 25 and grouping by source_id
    let resp = app.get(EXCEPTIONS_PATH).acting_as(&user).await;
    resp.assert_status(200);
    let body: Value = resp.json();
    let reports = body["reports"].as_array().unwrap();
    let stmt = reports
        .iter()
        .find(|r| r["operation"] == "exceptions.statement_lines")
        .unwrap();
    assert_eq!(stmt["total_count"], base_stmt_count + 28);
    assert_eq!(stmt["truncated"], true);
    let groups = stmt["groups"].as_array().unwrap();
    let seeded_group = groups
        .iter()
        .find(|g| g["source_id"] == open_rec_id.to_string())
        .expect("seeded open reconciliation group present");
    assert!(seeded_group["items"].as_array().unwrap().len() <= MAX_EXCEPTION_ITEMS as usize);
    let total_returned_items: usize = groups.iter().map(|g| g["items"].as_array().unwrap().len()).sum();
    assert_eq!(total_returned_items, MAX_EXCEPTION_ITEMS as usize);
    assert!(
        !groups.iter().any(|g| g["source_id"] == done_rec_id.to_string()),
        "completed reconciliation must be excluded"
    );

    let props = reports
        .iter()
        .find(|r| r["operation"] == "exceptions.stale_proposals")
        .unwrap();
    assert_eq!(props["total_count"], base_prop_count + 1);
    assert!(
        props["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["source_id"] == stale_prop_id.to_string())
    );

    // 2. Dispatch exceptions.statement_lines via POST /assistant/activity
    let act_resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "exceptions.statement_lines",
                "metric_version": 1,
                "fields": {}
            }
        }))
        .await;
    act_resp.assert_status(200);
    let act_body: Value = act_resp.json();
    let act = &act_body["result"];
    assert_eq!(act["kind"], "result");
    assert_eq!(act["card"], "exceptions");
    assert_eq!(act["total_count"], base_stmt_count + 28);
    assert_eq!(act["truncated"], true);
    assert!(
        act["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["source_id"] == open_rec_id.to_string())
    );

    // 3. Empty category returns kind=empty via activity dispatch
    let empty_resp = app
        .post(ACTIVITY_PATH)
        .acting_as(&user)
        .json(json!({
            "version": 2,
            "thread": str::uuid(),
            "turn": str::uuid(),
            "message": {
                "kind": "operation",
                "operation": "exceptions.duplicates",
                "metric_version": 1,
                "fields": {}
            }
        }))
        .await;
    empty_resp.assert_status(200);
    let empty_body: Value = empty_resp.json();
    let empty_json = &empty_body["result"];
    assert_eq!(empty_json["kind"], "empty");
    assert_eq!(empty_json["total_count"], 0);

    // 4. Viewer role is denied
    let viewer = User::factory().create().await?;
    let vid = i64::try_from(viewer.id).unwrap();
    let mem_id = str::uuid();
    with_admin_context(async move || {
        db::query!(
            "INSERT INTO workspace_members (id, workspace_id, user_id, role)
             VALUES ({mem_id}, {ws_id}, {vid}, 'viewer')"
        )
        .statement()
        .await
    })
    .await?;
    let denied = app.get(EXCEPTIONS_PATH).acting_as(&viewer).await;
    denied.assert_status(403);

    Ok(())
}

#[laravel::test]
async fn every_source_is_listed_with_its_own_count_and_the_largest_first(app: Application) -> laravel::Result<()> {
    let business = Business::open(&app, "exception-sources").await?;
    let newer = business.reconciliation("in_progress").await?;
    let older = business.reconciliation("in_progress").await?;
    business.statement_lines(newer, "2026-12-10", 30).await?;
    business.statement_lines(older, "2026-10-10", 200).await?;

    let report = business.report(&app, "exceptions.statement_lines").await;

    assert_eq!(report["total_count"], 230);
    assert_eq!(report["truncated"], true);
    assert_eq!(counts_by_source(&report), [(older, 200), (newer, 30)]);
    let shown: Vec<usize> = report["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["items"].as_array().unwrap().len())
        .collect();
    assert!(shown.iter().all(|items| *items > 0), "{shown:?}");
    assert_eq!(shown.iter().sum::<usize>(), MAX_EXCEPTION_ITEMS as usize);

    Ok(())
}

#[laravel::test]
async fn duplicates_count_only_the_rows_still_open_for_review(app: Application) -> laravel::Result<()> {
    const DEPOSIT: &str = "date,description,amount,reference\n2026-11-03,Client deposit,5000.00,BPI-REF-000123\n";
    let business = Business::open(&app, "open-duplicates").await?;
    let (first_upload, first) = business.stage(DEPOSIT).await?;
    business.commit(&app, first_upload, first[0]).await?;
    let (second_upload, second) = business.stage(DEPOSIT).await?;

    let report = business.report(&app, "exceptions.duplicates").await;
    assert_eq!(report["total_count"], 1);
    assert_eq!(counts_by_source(&report), [(second_upload, 1)]);
    assert_eq!(report["groups"][0]["items"][0]["id"], second[0].to_string());

    business.review(second[0], ReviewState::Rejected).await?;
    let report = business.report(&app, "exceptions.duplicates").await;
    assert_eq!(report["total_count"], 0);

    Ok(())
}

#[laravel::test]
async fn a_rejected_row_is_no_duplicate_of_the_row_that_stays(app: Application) -> laravel::Result<()> {
    const DEPOSIT: &str = "date,description,amount,reference\n2026-11-03,Client deposit,5000.00,BPI-REF-000123\n";
    let business = Business::open(&app, "rejected-duplicate").await?;
    business.stage(DEPOSIT).await?;
    let (_, second) = business.stage(DEPOSIT).await?;
    assert_eq!(business.report(&app, "exceptions.duplicates").await["total_count"], 2);

    business.reject(second[0]).await?;
    assert_eq!(business.report(&app, "exceptions.duplicates").await["total_count"], 0);

    let (third_upload, _) = business.stage(DEPOSIT).await?;
    let report = business.report(&app, "exceptions.duplicates").await;
    assert_eq!(report["total_count"], 2);
    assert!(counts_by_source(&report).contains(&(third_upload, 1)));

    Ok(())
}

#[laravel::test]
async fn a_staged_row_in_two_categories_counts_once_in_the_total(app: Application) -> laravel::Result<()> {
    let business = Business::open(&app, "two-categories").await?;
    assert_eq!(business.overview(&app).await["total_count"], 0);

    business
        .stage(
            "date,description,amount,reference\n\
             2026-11-03,Client deposit,5000.00,\n\
             2026-11-03,Client deposit,5000.00,\n",
        )
        .await?;

    assert_eq!(totals(&app, &business).await, [json!(0), json!(2), json!(2), json!(0)]);
    assert_eq!(business.overview(&app).await["total_count"], 2);

    Ok(())
}

const OPERATIONS: [&str; 4] = [
    "exceptions.statement_lines",
    "exceptions.duplicates",
    "exceptions.staged_missing",
    "exceptions.stale_proposals",
];

async fn totals(app: &Application, business: &Business) -> Vec<Value> {
    let mut totals = Vec::new();
    for operation in OPERATIONS {
        totals.push(business.report(app, operation).await["total_count"].clone());
    }
    totals
}

/// The ids of all listed items, each once. An overview that is not truncated lists every item.
fn listed_items(overview: &Value) -> HashSet<&str> {
    let reports = overview["reports"].as_array().unwrap();
    assert!(reports.iter().all(|report| report["truncated"] == false));
    reports
        .iter()
        .flat_map(|report| report["groups"].as_array().unwrap())
        .flat_map(|group| group["items"].as_array().unwrap())
        .map(|item| item["id"].as_str().unwrap())
        .collect()
}

#[laravel::test]
async fn each_category_counts_exactly_the_open_rows_of_one_business(app: Application) -> laravel::Result<()> {
    let business = Business::open(&app, "exceptions-own").await?;

    let open = business.reconciliation("in_progress").await?;
    let completed = business.reconciliation("completed").await?;
    business.statement_lines(open, "2026-12-10", 3).await?;
    business.statement_lines(completed, "2026-11-10", 1).await?;
    with_workspace_context(
        business.id,
        Some(business.owner_id()),
        WorkspaceRole::Owner,
        async move |_| {
            db::query!(
                "UPDATE statement_lines SET is_ignored = TRUE
                 WHERE reconciliation_id = {open} AND description = 'Bank line 1'"
            )
            .update()
            .await?;
            Ok(())
        },
    )
    .await?;

    let (first_upload, first) = business
        .stage(
            "date,description,amount,reference\n\
             2026-11-03,Committed twin,5000.00,\n\
             2026-11-04,Open twin,-900.00,\n\
             2026-11-05,Quarantined twin,-100.00,\n\
             2026-11-06,Same reference kept,-50.00,BPI-REF-000777\n\
             2026-11-06,Same reference rejected,-60.00,BPI-REF-000777\n\
             2026-11-09,Complete row,-70.00,\n",
        )
        .await?;
    business.commit(&app, first_upload, first[0]).await?;
    business.review(first[1], ReviewState::Ready).await?;
    business.quarantine(first[2]).await?;
    business.assign_account(first[3]).await?;
    business.reject(first[4]).await?;
    business.assign_account(first[5]).await?;
    business.review(first[5], ReviewState::Ready).await?;
    let (second_upload, _) = business
        .stage(
            "date,description,amount,reference\n\
             2026-11-03,Committed twin,5000.00,\n\
             2026-11-04,Open twin,-900.00,\n\
             2026-11-05,Quarantined twin,-100.00,\n",
        )
        .await?;

    business.proposal("stale", 1).await?;
    business.proposal("failed", 1).await?;
    business.proposal("pending_review", -1).await?;
    business.proposal("pending_review", 1).await?;
    business.proposal("approved", -1).await?;

    let expected = [json!(2), json!(6), json!(5), json!(3)];
    assert_eq!(totals(&app, &business).await, expected);
    let duplicates = business.report(&app, "exceptions.duplicates").await;
    let mut by_upload = counts_by_source(&duplicates);
    by_upload.sort();
    let mut both_uploads = [(first_upload, 3), (second_upload, 3)];
    both_uploads.sort();
    assert_eq!(by_upload, both_uploads);
    let missing = business.report(&app, "exceptions.staged_missing").await;
    assert_eq!(counts_by_source(&missing), [(second_upload, 3), (first_upload, 2)]);
    let overview = business.overview(&app).await;
    assert_eq!(overview["total_count"], 11);
    assert_eq!(listed_items(&overview).len(), 11);

    let other = Business::open(&app, "exceptions-other").await?;
    let other_open = other.reconciliation("in_progress").await?;
    other.statement_lines(other_open, "2026-12-10", 4).await?;
    let deposit = "date,description,amount,reference\n2026-11-03,Committed twin,5000.00,\n";
    other.stage(deposit).await?;
    other.stage(deposit).await?;
    other.proposal("stale", 1).await?;
    assert_eq!(totals(&app, &other).await, [json!(4), json!(2), json!(2), json!(1)]);
    assert_eq!(other.overview(&app).await["total_count"], 7);
    assert_eq!(totals(&app, &business).await, expected);
    assert_eq!(business.overview(&app).await["total_count"], 11);

    // Admin work sees every business, so here only the query itself keeps them apart.
    let id = business.id;
    for (operation, count) in OPERATIONS.into_iter().zip(expected) {
        let report = with_admin_context(async move || run_operation_in_context(operation, id).await)
            .await?
            .unwrap();
        assert_eq!(json!(report.total_count), count, "{operation}");
    }

    Ok(())
}
