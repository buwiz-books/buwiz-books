use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use app::accounting::{CreateJournalInput, JournalLineInput, JournalService, PeriodCloseService, TransactionKind};
use app::models::{User, WorkspaceRole};
use app::tenancy::{with_admin_context, with_workspace_context};
use laravel::db;
use laravel::foundation::Application;
use laravel::hash::Password;
use laravel::model::create;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use laravel::testing::MakesHttpRequests;
use laravel::time::civil::Date;
use serde_json::{Value, json};

fn dec(s: &str) -> Decimal {
    s.parse::<Decimal>().expect("valid decimal")
}

fn dt(s: &str) -> Date {
    s.parse::<Date>().expect("valid ISO date")
}

async fn create_user(email: &str, name: &str) -> User {
    let pw = Password::from("LedgerP3!2026");
    create!(User {
        name,
        email,
        email_verified_at: laravel::now(),
        password: &pw,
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
    .expect("add member");
}

async fn create_workspace(app: &Application, owner: &User, name: &str, slug: &str) -> Uuid {
    let resp = app
        .post("/workspaces")
        .acting_as(owner)
        .json(json!({
            "name": name,
            "slug": slug,
            "functional_currency": "PHP",
            "timezone": "Asia/Manila",
            "coa_preset": "philippines_smb",
        }))
        .await;
    resp.assert_status(201);
    resp.json()["workspace"]["id"].as_str().unwrap().parse().unwrap()
}

async fn find_account_id(ws_id: Uuid, user_id: i64, account_number: &str) -> Uuid {
    let acct_num = account_number.to_string();
    with_workspace_context(ws_id, Some(user_id), WorkspaceRole::Owner, async move |_ctx| {
        let id: Uuid =
            db::query!("SELECT id FROM accounts WHERE workspace_id = {ws_id} AND account_number = {acct_num} LIMIT 1")
                .scalar::<Uuid>()
                .await?
                .expect("account exists");
        Ok(id)
    })
    .await
    .expect("find account")
}

#[laravel::test]
async fn test_ledger_phase3_csv_export_and_financial_package_zip(app: Application) {
    let owner = create_user("p3-export-owner@example.com", "P3 Owner").await;
    let viewer = create_user("p3-export-viewer@example.com", "P3 Viewer").await;
    let owner_id = owner.id as i64;
    let viewer_id = viewer.id as i64;

    let ws_id = create_workspace(&app, &owner, "Ledger P3 Export Co", "ledger-p3-export").await;
    add_member(ws_id, viewer_id, WorkspaceRole::Viewer).await;

    let bank_id = find_account_id(ws_id, owner_id, "10200").await;
    let rev_id = find_account_id(ws_id, owner_id, "40100").await;

    with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
        JournalService::create_journal(
            ws_id,
            "PHP",
            owner_id,
            CreateJournalInput {
                entry_date: dt("2026-12-05"),
                transaction_type: TransactionKind::PayIn,
                description: "=FORMULA_TEST, Client Payment".to_string(),
                reference: Some("  =REF_FORMULA".to_string()),
                party_id: None,
                currency_code: "PHP".to_string(),
                exchange_rate: None,
                idempotency_key: None,
                lines: vec![
                    JournalLineInput {
                        account_id: bank_id,
                        debit: dec("12500.50"),
                        credit: dec("0"),
                        description: Some("Receipt".to_string()),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                    JournalLineInput {
                        account_id: rev_id,
                        debit: dec("0"),
                        credit: dec("12500.50"),
                        description: Some("Revenue".to_string()),
                        party_id: None,
                        tax_code_id: None,
                        dimension_id: None,
                    },
                ],
            },
            true,
        )
        .await?;
        Ok(())
    })
    .await
    .expect("seed export journal");

    // 1. Viewer can export CSV with exact decimals and formula-injection escaping
    let csv_resp = app
        .get(format!(
            "/w/ledger-p3-export/transactions/export.csv?account_id={bank_id}&date_from=2026-12-01&date_to=2026-12-31"
        ))
        .acting_as(&viewer)
        .await;
    csv_resp.assert_status(200);
    let csv_text = csv_resp.text();
    assert!(
        csv_text.starts_with(
            "\u{FEFF}Date,Entry #,Type,Status,Source,Party,Description,Reference,Account Number,Account Name,Counter Account,Department,Location,Debit,Credit,Currency\r\n"
        ),
        "unexpected CSV header: {csv_text}"
    );
    assert!(csv_text.contains("12500.50"), "exact decimal must appear in CSV");
    assert!(
        csv_text.contains("\"'=FORMULA_TEST, Client Payment\""),
        "leading '=' must be formula-neutralized and comma-quoted: {csv_text}"
    );
    assert!(
        csv_text.contains("'  =REF_FORMULA"),
        "leading whitespace before '=' must be formula-neutralized: {csv_text}"
    );

    // 2. Viewer can download Financial Package ZIP containing all 5 exact-decimal CSVs
    let zip_resp = app
        .post("/w/ledger-p3-export/transactions/financial-package")
        .acting_as(&viewer)
        .json(json!({
            "date_from": "2026-12-01",
            "date_to": "2026-12-31",
            "include_transaction_list": true,
            "include_trial_balance": true,
            "include_profit_loss": true,
            "include_balance_sheet": true,
            "include_cash_flow": true
        }))
        .await;
    zip_resp.assert_status(200);
    let zip_lossy = zip_resp.text();
    assert!(
        zip_lossy.as_bytes().starts_with(b"PK\x03\x04"),
        "HTTP response must be a valid ZIP"
    );

    // Parse exact raw ZIP bytes from LedgerTransferService and verify exact decimals in each CSV entry
    let raw_zip: Vec<u8> = with_workspace_context(ws_id, Some(viewer_id), WorkspaceRole::Viewer, async move |_ctx| {
        let accounts: Vec<app::models::Account> =
            db::query!("SELECT * FROM accounts WHERE workspace_id = {ws_id} ORDER BY account_number ASC")
                .select_as()
                .await?;
        let lctx = app::accounting::LedgerReadContext {
            workspace_id: ws_id,
            functional_currency: "PHP",
            timezone: "Asia/Manila",
            accounts: &accounts,
            parties: &[],
            dimensions: &[],
        };
        app::accounting::LedgerTransferService::build_financial_package_zip(
            &lctx,
            &app::accounting::FinancialPackageRequest {
                date_from: "2026-12-01".to_string(),
                date_to: "2026-12-31".to_string(),
                include_transaction_list: true,
                include_trial_balance: true,
                include_profit_loss: true,
                include_balance_sheet: true,
                include_cash_flow: true,
            },
        )
        .await
    })
    .await
    .expect("build financial package ZIP");
    let mut entries = std::collections::HashMap::<String, String>::new();
    let mut i = 0usize;
    while i + 30 <= raw_zip.len() && &raw_zip[i..i + 4] == b"PK\x03\x04" {
        let comp_size = u32::from_le_bytes(raw_zip[i + 18..i + 22].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes(raw_zip[i + 26..i + 28].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(raw_zip[i + 28..i + 30].try_into().unwrap()) as usize;
        let name_start = i + 30;
        let data_start = name_start + name_len + extra_len;
        let name = String::from_utf8(raw_zip[name_start..name_start + name_len].to_vec()).expect("utf8 name");
        let data = String::from_utf8(raw_zip[data_start..data_start + comp_size].to_vec()).expect("utf8 csv");
        entries.insert(name, data);
        i = data_start + comp_size;
    }
    for csv_name in [
        "transaction-list.csv",
        "trial-balance.csv",
        "profit-loss.csv",
        "balance-sheet.csv",
        "cash-flow.csv",
    ] {
        let content = entries
            .get(csv_name)
            .unwrap_or_else(|| panic!("ZIP missing {csv_name}"));
        assert!(
            content.contains("12500.50"),
            "{csv_name} must contain exact decimal 12500.50, got:\n{content}"
        );
    }

    // 3. All-false package request rejected with 422
    let empty_pkg = app
        .post("/w/ledger-p3-export/transactions/financial-package")
        .acting_as(&owner)
        .json(json!({
            "date_from": "2026-12-01",
            "date_to": "2026-12-31",
            "include_transaction_list": false,
            "include_trial_balance": false,
            "include_profit_loss": false,
            "include_balance_sheet": false,
            "include_cash_flow": false
        }))
        .await;
    empty_pkg.assert_status(422);
}

#[laravel::test]
async fn test_ledger_phase3_bank_and_journal_csv_imports(app: Application) {
    let owner = create_user("p3-imp-owner@example.com", "Imp Owner").await;
    let bookkeeper = create_user("p3-imp-bk@example.com", "Imp BK").await;
    let viewer = create_user("p3-imp-viewer@example.com", "Imp Viewer").await;
    let owner_id = owner.id as i64;
    let bk_id = bookkeeper.id as i64;
    let viewer_id = viewer.id as i64;

    let ws_id = create_workspace(&app, &owner, "Ledger P3 Import Co", "ledger-p3-import").await;
    let other_ws_id = create_workspace(&app, &owner, "Other Tenant Co", "ledger-p3-other").await;

    add_member(ws_id, bk_id, WorkspaceRole::Bookkeeper).await;
    add_member(ws_id, viewer_id, WorkspaceRole::Viewer).await;

    let bank_id = find_account_id(ws_id, owner_id, "10200").await;
    let exp_id = find_account_id(ws_id, owner_id, "60100").await;
    let rev_id = find_account_id(ws_id, owner_id, "40100").await;
    let other_bank_id = find_account_id(other_ws_id, owner_id, "10200").await;

    let (loc_id, party_a_id, party_b_id): (Uuid, Uuid, Uuid) =
        with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
            let dept_id = str::uuid();
            let loc_id = str::uuid();
            let party_a = str::uuid();
            let party_b = str::uuid();
            db::query!(
                "INSERT INTO dimensions (id, workspace_id, code, name, dimension_type)
                 VALUES ({dept_id}, {ws_id}, 'OPS', 'Operations', 'department')"
            )
            .statement()
            .await?;
            db::query!(
                "INSERT INTO dimensions (id, workspace_id, code, name, dimension_type)
                 VALUES ({loc_id}, {ws_id}, 'MKT', 'Makati HQ', 'location')"
            )
            .statement()
            .await?;
            db::query!(
                "INSERT INTO parties (id, workspace_id, name, party_type)
                 VALUES ({party_a}, {ws_id}, 'Alpha Vendor', 'vendor')"
            )
            .statement()
            .await?;
            db::query!(
                "INSERT INTO parties (id, workspace_id, name, party_type)
                 VALUES ({party_b}, {ws_id}, 'Beta Customer', 'customer')"
            )
            .statement()
            .await?;

            PeriodCloseService::close_period(ws_id, dt("2026-10-31"), owner_id).await?;
            Ok((loc_id, party_a, party_b))
        })
        .await
        .expect("seed dimensions, parties & period close");

    // 1. Viewer blocked (403) on bank & journal imports
    let v_bank = app
        .post("/w/ledger-p3-import/transactions/import/bank/validate")
        .acting_as(&viewer)
        .json(json!({
            "bank_account_id": bank_id,
            "default_category_id": exp_id,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "rows": []
        }))
        .await;
    v_bank.assert_status(403);

    // 2. Bookkeeper blocked (403) when post=true
    let bk_post = app
        .post("/w/ledger-p3-import/transactions/import/bank/commit")
        .acting_as(&bookkeeper)
        .json(json!({
            "bank_account_id": bank_id,
            "default_category_id": exp_id,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "post": true,
            "rows": []
        }))
        .await;
    bk_post.assert_status(403);

    // 3. Cross-tenant account rejected in bank import commit
    let xtenant = app
        .post("/w/ledger-p3-import/transactions/import/bank/commit")
        .acting_as(&owner)
        .json(json!({
            "bank_account_id": other_bank_id,
            "default_category_id": exp_id,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "rows": [{ "row": 1, "date": "2026-12-01", "amount": "100.00", "description": "Cross tenant" }]
        }))
        .await;
    xtenant.assert_status(422);

    // 4. Bank validate detects closed period & valid rows cleanly
    let bank_rows = json!([
        {
            "row": 1,
            "date": "2026-12-02",
            "amount": "5,250.75",
            "description": "Client wire receipt",
            "category_id": rev_id,
            "department": "Operations",
            "location": "Makati HQ"
        },
        {
            "row": 2,
            "date": "2026-12-03",
            "amount": "-1,100.25",
            "description": "Office supplies purchase"
        },
        {
            "row": 3,
            "date": "2026-10-15",
            "amount": "-500.00",
            "description": "Closed period entry"
        }
    ]);

    let val_resp = app
        .post("/w/ledger-p3-import/transactions/import/bank/validate")
        .acting_as(&bookkeeper)
        .json(json!({
            "bank_account_id": bank_id,
            "default_category_id": exp_id,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "rows": bank_rows
        }))
        .await;
    val_resp.assert_status(200);
    let val_body: Value = val_resp.json();
    assert_eq!(val_body["valid_count"], 2);
    assert_eq!(val_body["invalid_count"], 1);
    assert_eq!(val_body["rows"][0]["normalized_amount"], "5250.75");
    assert_eq!(val_body["rows"][1]["normalized_amount"], "-1100.25");
    assert_eq!(val_body["rows"][2]["valid"], false);

    // 5. Bank commit (owner, post=true) imports 2 valid rows and rejects closed-period row
    let commit_resp = app
        .post("/w/ledger-p3-import/transactions/import/bank/commit")
        .acting_as(&owner)
        .json(json!({
            "bank_account_id": bank_id,
            "default_category_id": exp_id,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "post": true,
            "rows": bank_rows
        }))
        .await;
    commit_resp.assert_status(200);
    let commit_body: Value = commit_resp.json();
    assert_eq!(commit_body["imported"], 2);
    assert_eq!(commit_body["failed"], 1);
    assert_eq!(commit_body["total"], 3);

    let (import_count, loc_lines): (i64, i64) =
        with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
            let ic: i64 = db::query!(
                "SELECT COUNT(*) FROM journal_headers
                 WHERE workspace_id = {ws_id} AND source = 'import' AND status = 'posted'"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            let ll: i64 = db::query!(
                "SELECT COUNT(*) FROM journal_lines
                 WHERE workspace_id = {ws_id} AND location_dimension_id = {loc_id}"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            Ok((ic, ll))
        })
        .await
        .expect("verify bank import");
    assert_eq!(import_count, 2);
    assert_eq!(loc_lines, 2);

    // 5b. Re-committing the exact same bank CSV is idempotent after transient replay state expiry
    with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
        db::query!(
            "UPDATE operation_idempotency
             SET expires_at = now() - INTERVAL '1 minute'
             WHERE workspace_id = {ws_id} AND operation = 'journal.create'"
        )
        .update()
        .await?;
        Ok(())
    })
    .await
    .expect("expire journal replay state");

    let bank_recommit = app
        .post("/w/ledger-p3-import/transactions/import/bank/commit")
        .acting_as(&owner)
        .json(json!({
            "bank_account_id": bank_id,
            "default_category_id": exp_id,
            "date_format": "YYYY-MM-DD",
            "positive_is_inflow": true,
            "post": true,
            "rows": bank_rows
        }))
        .await;
    bank_recommit.assert_status(200);
    let bank_recommit_body: Value = bank_recommit.json();
    assert_eq!(
        bank_recommit_body["results"][0]["entry_number"],
        commit_body["results"][0]["entry_number"]
    );
    let import_count_after: i64 =
        with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
            let ic: i64 = db::query!(
                "SELECT COUNT(*) FROM journal_headers
                 WHERE workspace_id = {ws_id} AND source = 'import' AND status = 'posted'"
            )
            .scalar()
            .await?
            .unwrap_or(0);
            Ok(ic)
        })
        .await
        .expect("recount bank imports");
    assert_eq!(import_count_after, 2, "bank re-commit must not create duplicates");

    // 6. Journal CSV validate & commit: groups by reference_number, rejects unbalanced & closed periods,
    // preserves per-line party_id, enforces RBAC for post=true, and is idempotent on re-commit
    let j_rows = json!([
        {
            "row": 1,
            "reference_number": "JV-BAL-01",
            "date": "12/04/2026",
            "category_number": "60100",
            "party": "Alpha Vendor",
            "department": "Operations",
            "location": "Makati HQ",
            "debit": "3,400.00",
            "credit": "0",
            "memo": "Accrued expense"
        },
        {
            "row": 2,
            "reference_number": "JV-BAL-01",
            "date": "12/04/2026",
            "category_number": "10200",
            "party": "Beta Customer",
            "debit": "0",
            "credit": "3,400.00",
            "memo": "Accrued expense"
        },
        {
            "row": 3,
            "reference_number": "JV-UNBAL-02",
            "date": "12/04/2026",
            "category_number": "60100",
            "debit": "100.00",
            "credit": "0"
        },
        {
            "row": 4,
            "reference_number": "JV-UNBAL-02",
            "date": "12/04/2026",
            "category_number": "10200",
            "debit": "0",
            "credit": "90.00"
        },
        {
            "row": 5,
            "reference_number": "JV-CLOSED-03",
            "date": "10/15/2026",
            "category_number": "60100",
            "debit": "50.00",
            "credit": "0"
        },
        {
            "row": 6,
            "reference_number": "JV-CLOSED-03",
            "date": "10/15/2026",
            "category_number": "10200",
            "debit": "0",
            "credit": "50.00"
        }
    ]);

    let j_val = app
        .post("/w/ledger-p3-import/transactions/import/journals/validate")
        .acting_as(&bookkeeper)
        .json(json!({
            "date_format": "MM/DD/YYYY",
            "rows": j_rows
        }))
        .await;
    j_val.assert_status(200);
    let j_val_body: Value = j_val.json();
    assert_eq!(j_val_body["valid_count"], 1);
    assert_eq!(j_val_body["invalid_count"], 2);
    assert_eq!(j_val_body["groups"][0]["valid"], true);
    assert_eq!(j_val_body["groups"][0]["entry_date"], "2026-12-04");
    assert_eq!(j_val_body["groups"][1]["valid"], false);
    assert_eq!(j_val_body["groups"][2]["valid"], false);

    // Bookkeeper cannot commit journals with post=true (403)
    app.post("/w/ledger-p3-import/transactions/import/journals/commit")
        .acting_as(&bookkeeper)
        .json(json!({
            "date_format": "MM/DD/YYYY",
            "post": true,
            "rows": j_rows
        }))
        .await
        .assert_status(403);

    // Bookkeeper commits as draft (post=false); closed-period and unbalanced groups fail
    let j_commit = app
        .post("/w/ledger-p3-import/transactions/import/journals/commit")
        .acting_as(&bookkeeper)
        .json(json!({
            "date_format": "MM/DD/YYYY",
            "post": false,
            "rows": j_rows
        }))
        .await;
    j_commit.assert_status(200);
    let j_commit_body: Value = j_commit.json();
    assert_eq!(j_commit_body["imported"], 1);
    assert_eq!(j_commit_body["failed"], 2);
    assert_eq!(j_commit_body["total"], 3);
    assert_eq!(j_commit_body["results"][0]["success"], true);
    assert_eq!(j_commit_body["results"][1]["success"], false);
    assert_eq!(j_commit_body["results"][2]["success"], false);

    // Verify per-line party_id preserved independently
    let line_parties: Vec<Option<Uuid>> =
        with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
            let rows: Vec<(Option<Uuid>,)> = db::query!(
                "SELECT jl.party_id
                 FROM journal_lines jl
                 JOIN journal_headers jh ON jh.id = jl.journal_header_id
                 WHERE jh.workspace_id = {ws_id} AND jh.reference = 'JV-BAL-01'
                 ORDER BY jl.line_number ASC"
            )
            .select_as()
            .await?;
            Ok(rows.into_iter().map(|(p,)| p).collect())
        })
        .await
        .expect("check per-line parties");
    assert_eq!(line_parties, vec![Some(party_a_id), Some(party_b_id)]);

    // Re-committing the exact same journal CSV is idempotent (no duplicate draft)
    let j_recommit = app
        .post("/w/ledger-p3-import/transactions/import/journals/commit")
        .acting_as(&bookkeeper)
        .json(json!({
            "date_format": "MM/DD/YYYY",
            "post": false,
            "rows": j_rows
        }))
        .await;
    j_recommit.assert_status(200);
    let j_recommit_body: Value = j_recommit.json();
    assert_eq!(j_recommit_body["imported"], 0);
    assert_eq!(j_recommit_body["already_imported"], 1);
    assert_eq!(
        j_recommit_body["results"][0]["entry_number"],
        j_commit_body["results"][0]["entry_number"]
    );
    let j_draft_count: i64 = with_workspace_context(ws_id, Some(owner_id), WorkspaceRole::Owner, async move |_ctx| {
        let cnt: i64 = db::query!(
            "SELECT COUNT(*) FROM journal_headers
                 WHERE workspace_id = {ws_id} AND reference = 'JV-BAL-01'"
        )
        .scalar()
        .await?
        .unwrap_or(0);
        Ok(cnt)
    })
    .await
    .expect("recount journal drafts");
    assert_eq!(j_draft_count, 1, "journal re-commit must not create duplicates");

    // 7. Regression checks for parser & dimension hardening
    assert!(app::accounting::parse_import_decimal("123,45").is_err());
    assert!(app::accounting::parse_import_decimal("1,234.56").is_ok());
    assert!(app::accounting::parse_import_decimal("0.123456789").is_err());
    assert!(app::accounting::parse_import_decimal("0.12345678").is_ok());
    assert!(app::accounting::parse_import_decimal("1e-9").is_err());
    assert!(app::accounting::parse_import_decimal("1E-9").is_err());
    assert!(app::accounting::parse_import_decimal("1e+8").is_err());
    assert!(app::accounting::parse_import_decimal("1E2").is_err());
    assert!(app::accounting::parse_import_date("67562-01-01", "YYYY-MM-DD").is_err());
    assert!(app::accounting::parse_import_date("2026-257-01", "YYYY-MM-DD").is_err());
    assert!(app::accounting::parse_import_date("Dec 5, 26", "MMM D, YYYY").is_err());
    assert!(app::accounting::parse_import_date("Dec 5, 2026", "MMM D, YYYY").is_ok());
}

/// Enters a journal of (account number, debit, credit) lines and returns its header.
async fn enter_journal(
    app: &Application,
    owner: &User,
    slug: &str,
    ws_id: Uuid,
    fields: Value,
    lines: &[(&str, &str, &str)],
) -> Value {
    let mut body = json!({ "entry_date": "2026-12-05", "transaction_type": "journal", "post": true, "lines": [] });
    for (account_number, debit, credit) in lines {
        let account_id = find_account_id(ws_id, owner.id as i64, account_number).await;
        let line = json!({ "account_id": account_id, "debit": debit, "credit": credit });
        body["lines"].as_array_mut().expect("lines").push(line);
    }
    for (name, value) in fields.as_object().expect("fields") {
        body[name] = value.clone();
    }
    let created = app
        .post(format!("/w/{slug}/transactions"))
        .acting_as(owner)
        .json(body)
        .await;
    created.assert_status(201);
    created.json()["transaction"]["header"].clone()
}

async fn export_csv(app: &Application, owner: &User, slug: &str, query: &str) -> Vec<u8> {
    let exported = app
        .get(format!(
            "/w/{slug}/transactions/export.csv?date_from=2026-12-01&date_to=2026-12-31{query}"
        ))
        .acting_as(owner)
        .await;
    exported.assert_status(200);
    exported.bytes().to_vec()
}

async fn package_files(app: &Application, owner: &User, slug: &str) -> HashMap<String, Vec<u8>> {
    let package = app
        .post(format!("/w/{slug}/transactions/financial-package"))
        .acting_as(owner)
        .json(json!({ "date_from": "2026-12-01", "date_to": "2026-12-31" }))
        .await;
    package.assert_status(200);
    let mut archive = zip::ZipArchive::new(Cursor::new(package.bytes().to_vec())).expect("ZIP archive");
    (0..archive.len())
        .map(|index| {
            let mut file = archive.by_index(index).expect("ZIP entry");
            let mut content = Vec::new();
            file.read_to_end(&mut content).expect("ZIP content");
            (file.name().expect("ZIP entry name").to_string(), content)
        })
        .collect()
}

fn csv_rows(content: &[u8]) -> Vec<HashMap<String, String>> {
    csv::Reader::from_reader(content)
        .deserialize()
        .collect::<Result<_, _>>()
        .expect("CSV rows")
}

/// The sum of the debit column and of the credit column for each account number.
fn movements(rows: &[HashMap<String, String>], debit: &str, credit: &str) -> BTreeMap<String, (Decimal, Decimal)> {
    let mut movements = BTreeMap::new();
    for row in rows {
        let (debits, credits) = movements
            .entry(row["Account Number"].clone())
            .or_insert((dec("0"), dec("0")));
        *debits += dec(&row[debit]);
        *credits += dec(&row[credit]);
    }
    movements
}

#[laravel::test]
async fn test_ledger_phase3_csv_files_start_with_the_utf8_mark(app: Application) {
    let owner = create_user("p3-mark-owner@example.com", "Mark Owner").await;
    let slug = "ledger-p3-mark";
    let ws_id = create_workspace(&app, &owner, "Ledger P3 Mark Co", slug).await;
    let party = app
        .post(format!("/w/{slug}/parties"))
        .acting_as(&owner)
        .json(json!({ "name": "Peñafrancia Trading", "party_type": "vendor" }))
        .await;
    party.assert_status(201);
    let fields = json!({ "description": "Rent", "party_id": party.json()["party"]["id"] });
    let lines = [("60100", "500.00", "0"), ("10200", "0", "500.00")];
    enter_journal(&app, &owner, slug, ws_id, fields, &lines).await;

    let export = export_csv(&app, &owner, slug, "").await;
    let mut files = package_files(&app, &owner, slug).await;
    assert_eq!(files.len(), 5);
    files.insert("ledger.csv".to_string(), export);
    for (report, query) in [
        ("trial-balance", "to=2026-12-31"),
        ("general-ledger", "from=2026-12-01&to=2026-12-31"),
    ] {
        let downloaded = app
            .get(format!("/w/{slug}/reports/{report}?{query}&format=csv"))
            .acting_as(&owner)
            .await;
        downloaded.assert_status(200);
        files.insert(format!("report {report}"), downloaded.bytes().to_vec());
    }
    for (name, content) in &files {
        let text = std::str::from_utf8(content).expect("UTF-8");
        assert!(content.starts_with(b"\xEF\xBB\xBF"), "{name}: {text}");
        assert_eq!(text.matches('\u{FEFF}').count(), 1, "{name}");
    }
    for name in ["ledger.csv", "transaction-list.csv"] {
        let rows = csv_rows(&files[name]);
        assert_eq!(rows[0]["Date"], "2026-12-05", "{name}");
        assert_eq!(rows[0]["Party"], "Peñafrancia Trading", "{name}");
    }
}

#[laravel::test]
async fn test_ledger_phase3_each_exported_line_names_its_own_account(app: Application) {
    let owner = create_user("p3-account-owner@example.com", "Account Owner").await;
    let slug = "ledger-p3-account";
    let ws_id = create_workspace(&app, &owner, "Ledger P3 Account Co", slug).await;
    let sale = [
        ("10200", "1120.00", "0"),
        ("40100", "0", "1000.00"),
        ("20100", "0", "120.00"),
    ];
    enter_journal(&app, &owner, slug, ws_id, json!({ "description": "Sale" }), &sale).await;
    let rent = [("60100", "500.00", "0"), ("10200", "0", "500.00")];
    enter_journal(&app, &owner, slug, ws_id, json!({ "description": "Rent" }), &rent).await;

    let files = package_files(&app, &owner, slug).await;
    let mut trial_balance = csv_rows(&files["trial-balance.csv"]);
    trial_balance.retain(|row| !row["Account Number"].is_empty());
    let expected = movements(&trial_balance, "Total Debit", "Total Credit");
    assert_eq!(expected.len(), 4);
    let export = csv_rows(&export_csv(&app, &owner, slug, "").await);
    for rows in [&export, &csv_rows(&files["transaction-list.csv"])] {
        assert_eq!(rows.len(), 5);
        assert_eq!(movements(rows, "Debit", "Credit"), expected);
        for row in rows {
            let account = trial_balance
                .iter()
                .find(|account| account["Account Number"] == row["Account Number"])
                .expect("account in the trial balance");
            assert_eq!(row["Account Name"], account["Account Name"]);
            if row["Description"] == "Rent" {
                assert_ne!(row["Counter Account"], row["Account Name"]);
            } else {
                assert_eq!(row["Counter Account"], "Split (2 accounts)");
            }
        }
    }

    let bank_id = find_account_id(ws_id, owner.id as i64, "10200").await;
    let bank_rows = csv_rows(&export_csv(&app, &owner, slug, &format!("&account_id={bank_id}")).await);
    assert_eq!(movements(&bank_rows, "Debit", "Credit")["10200"], expected["10200"]);
    assert_eq!(bank_rows.len(), 2);
}

#[laravel::test]
async fn test_ledger_phase3_package_lists_posted_entries_only(app: Application) {
    let owner = create_user("p3-posted-owner@example.com", "Posted Owner").await;
    let slug = "ledger-p3-posted";
    let ws_id = create_workspace(&app, &owner, "Ledger P3 Posted Co", slug).await;
    let lines = [("60100", "500.00", "0"), ("10200", "0", "500.00")];
    let posted = enter_journal(&app, &owner, slug, ws_id, json!({ "description": "Rent" }), &lines).await;
    let draft = json!({ "description": "Rent draft", "post": false });
    enter_journal(&app, &owner, slug, ws_id, draft, &lines).await;
    let twice = enter_journal(
        &app,
        &owner,
        slug,
        ws_id,
        json!({ "description": "Rent twice" }),
        &lines,
    )
    .await;
    let twice_id = twice["id"].as_str().expect("journal id");
    app.post(format!("/w/{slug}/transactions/{twice_id}/void"))
        .acting_as(&owner)
        .json(json!({}))
        .await
        .assert_status(200);

    let files = package_files(&app, &owner, slug).await;
    let listed = csv_rows(&files["transaction-list.csv"]);
    assert_eq!(listed.len(), 2);
    assert!(
        listed.iter().all(|row| row["Entry #"] == posted["entry_number"]),
        "{listed:?}"
    );
    let mut trial_balance = csv_rows(&files["trial-balance.csv"]);
    trial_balance.retain(|row| !row["Account Number"].is_empty());
    assert_eq!(
        movements(&listed, "Debit", "Credit"),
        movements(&trial_balance, "Total Debit", "Total Credit")
    );

    // The ledger page exports what its own filter shows.
    assert_eq!(csv_rows(&export_csv(&app, &owner, slug, "").await).len(), 6);
}

#[laravel::test]
async fn test_ledger_phase3_package_splits_the_earnings_by_fiscal_year(app: Application) {
    let owner = create_user("p3-earnings-owner@example.com", "Earnings Owner").await;
    let slug = "ledger-p3-earnings";
    let ws_id = create_workspace(&app, &owner, "Ledger P3 Earnings Co", slug).await;
    for (date, debited, credited, amount) in [
        ("2025-06-10", "10200", "30100", "5000.00"),
        ("2025-06-15", "10200", "40100", "1000.00"),
        ("2026-12-05", "60100", "10200", "300.00"),
    ] {
        let fields = json!({ "entry_date": date, "description": "Entry" });
        let lines = [(debited, amount, "0"), (credited, "0", amount)];
        enter_journal(&app, &owner, slug, ws_id, fields, &lines).await;
    }

    let files = package_files(&app, &owner, slug).await;
    let rows = csv_rows(&files["balance-sheet.csv"]);
    let amount = |name: &str| {
        let row = rows.iter().find(|row| row["Account Name"] == name);
        dec(&row.unwrap_or_else(|| panic!("{name}: {rows:?}"))["Amount"])
    };
    assert_eq!(amount("Retained earnings, earlier years"), dec("1000"));
    assert_eq!(amount("Net income, this fiscal year"), dec("-300"));
    let equity = rows.iter().filter(|row| row["Section"] == "Equity");
    let sum = equity.fold(dec("0"), |sum, row| sum + dec(&row["Amount"]));
    assert_eq!(sum, dec("5700"));
    assert_eq!(sum, amount("Total Equity"));
}
