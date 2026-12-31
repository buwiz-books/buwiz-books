use std::collections::{HashMap, HashSet};

use laravel::db::{self, DatabaseError};
use laravel::str::{self, Uuid};
use serde::{Deserialize, Serialize};

use crate::accounting::ledger_transfer::name_key;
use crate::accounting::money::normalize_currency;
use crate::accounting::{CategoryResolver, PeriodCloseService, is_cash_account};
use crate::batch_item::SAVED_AT_THE_SAME_TIME;
use crate::events::{AccountUpdated, CategoryMappingUpdated, now_iso8601};
use crate::lock_order::lock_workspace_no_key_update;
use crate::migration::write_authority::{MigrationProductionWriteAuthority, assert_operational_write_allowed};
use crate::models::{Account, CategoryMapping};

const MAX_ACCOUNT_HIERARCHY_DEPTH: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateAccountInput {
    pub parent_id: Option<Uuid>,
    pub account_number: String,
    pub name: String,
    pub account_type: String,
    pub subtype: Option<String>,
    pub currency_code: Option<String>,
    pub description: Option<String>,
    pub bir_income_category: Option<String>,
    pub vat_classification: Option<String>,
    pub is_vat_exempt: bool,
    pub default_atc_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, laravel::validation::Validate)]
pub struct ImportAccountRowInput {
    /// The number of this row in the user's file, for messages.
    #[serde(default)]
    pub row: Option<usize>,
    pub name: String,
    #[serde(default)]
    pub account_number: Option<String>,
    #[serde(default)]
    pub parent_id: Option<Uuid>,
    #[serde(default)]
    pub parent_name: Option<String>,
    #[serde(default)]
    pub parent_account_number: Option<String>,
    pub account_type: String,
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub currency_code: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub bir_income_category: Option<String>,
    #[serde(default)]
    pub vat_classification: Option<String>,
    #[serde(default)]
    pub is_vat_exempt: bool,
    #[serde(default)]
    pub default_atc_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateAccountInput {
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub subtype: Option<String>,
    pub description: Option<String>,
    pub bir_income_category: Option<String>,
    pub vat_classification: Option<String>,
    pub is_vat_exempt: bool,
    pub default_atc_code: Option<String>,
}

pub fn normal_balance_for_type(account_type: &str) -> laravel::Result<&'static str> {
    match account_type {
        "asset" | "cost_of_revenue" | "expense" | "other_expense" => Ok("debit"),
        "liability" | "equity" | "revenue" | "other_income" => Ok("credit"),
        other => Err(laravel::Error::msg(format!(
            "Invalid account_type '{other}'; expected one of asset, liability, equity, revenue, cost_of_revenue, expense, other_income, other_expense"
        ))),
    }
}

/// One spelling for each subtype: " Bank-Accounts " and "bank accounts" are stored as "bank_accounts".
pub(super) fn normalize_subtype(subtype: Option<&str>) -> Option<String> {
    let words: Vec<String> = subtype?
        .split(|c: char| c.is_whitespace() || matches!(c, '-' | '_'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    (!words.is_empty()).then(|| words.join("_"))
}

fn check_vat_labels(vat_classification: Option<&str>, is_vat_exempt: bool) -> laravel::Result<()> {
    match vat_classification {
        Some(vat @ ("vatable" | "zero_rated")) if is_vat_exempt => Err(laravel::Error::msg(format!(
            "An account with the VAT classification '{vat}' cannot be VAT-exempt"
        ))),
        None | Some("vatable" | "vat_exempt" | "zero_rated" | "non_vat") => Ok(()),
        Some(unknown) => Err(laravel::Error::msg(format!("Invalid VAT classification '{unknown}'"))),
    }
}

fn check_atc_code(atc_code: Option<&str>) -> laravel::Result<()> {
    if atc_code.is_some_and(|code| code.chars().count() > 20) {
        return Err(laravel::Error::msg("ATC code must be at most 20 characters"));
    }
    Ok(())
}

pub fn expected_account_type_for_mapping(mapping_type: &str, source_key: &str) -> Option<&'static str> {
    match (mapping_type, source_key) {
        ("core", "default_cash" | "default_bank" | "accounts_receivable") => Some("asset"),
        ("core", "accounts_payable") => Some("liability"),
        ("core", "retained_earnings" | "owner_equity" | "owners_equity" | "owner_draw" | "opening_balance_equity") => {
            Some("equity")
        }
        ("core", "default_revenue") => Some("revenue"),
        ("core", "default_cogs") => Some("cost_of_revenue"),
        ("core", "default_expense") => Some("expense"),
        ("core", "box_at_home" | "gcash") => Some("asset"),
        ("core", "helpers_pay") => Some("expense"),
        ("core", "drawer_gap") => Some("other_expense"),
        ("core", "customer_deposits" | "borrowed") => Some("liability"),
        ("core" | "fx", "fx_gain") => Some("other_income"),
        ("core" | "fx", "fx_loss") => Some("other_expense"),
        ("tax", "input_vat" | "cwt_receivable" | "withholding_tax_receivable") => Some("asset"),
        ("tax", "output_vat" | "ewt_payable" | "withholding_tax_payable" | "percentage_tax_payable") => {
            Some("liability")
        }
        _ => None,
    }
}

pub struct AccountService;

impl AccountService {
    /// Accounts whose lines record money in a bank, cash or card account, so they are never a category.
    pub async fn money_account_ids(ws_id: Uuid) -> laravel::Result<HashSet<Uuid>> {
        #[derive(db::FromRow)]
        struct AccountRow {
            id: Uuid,
            account_type: String,
            subtype: Option<String>,
            is_financial_account: bool,
        }
        let rows: Vec<AccountRow> = db::query!(
            "SELECT a.id, a.account_type, a.subtype,
                    EXISTS (
                        SELECT 1 FROM financial_accounts fa
                        WHERE fa.workspace_id = a.workspace_id AND fa.account_id = a.id
                    ) AS is_financial_account
             FROM accounts a
             WHERE a.workspace_id = {ws_id}"
        )
        .select_as()
        .await?;
        Ok(rows
            .into_iter()
            .filter(|a| {
                a.is_financial_account
                    || is_cash_account(&a.account_type, a.subtype.as_deref())
                    || (a.account_type == "liability"
                        && matches!(a.subtype.as_deref(), Some("credit_card" | "credit_cards")))
            })
            .map(|a| a.id)
            .collect())
    }

    pub async fn list(workspace_id: Uuid) -> laravel::Result<Vec<Account>> {
        db::query!(
            "SELECT id, workspace_id, parent_id, account_number, name, account_type, subtype,
                    normal_balance, currency_code, description, is_system, is_active,
                    bir_income_category, vat_classification, is_vat_exempt, default_atc_code,
                    created_at, updated_at
             FROM accounts
             WHERE workspace_id = {workspace_id}
             ORDER BY account_number ASC"
        )
        .select_as()
        .await
    }

    /// The accounts that a journal line uses. The journal can also be a draft or void.
    pub async fn ids_with_journal_lines(workspace_id: Uuid) -> laravel::Result<HashSet<Uuid>> {
        let ids: Vec<Uuid> = db::query!(
            "SELECT id
             FROM accounts a
             WHERE a.workspace_id = {workspace_id}
               AND EXISTS (
                   SELECT 1 FROM journal_lines l
                   WHERE l.workspace_id = a.workspace_id AND l.account_id = a.id
               )"
        )
        .select_as()
        .await?;
        Ok(ids.into_iter().collect())
    }

    pub async fn create(workspace_id: Uuid, mut input: CreateAccountInput) -> laravel::Result<Account> {
        assert_operational_write_allowed(workspace_id).await?;
        input.subtype = normalize_subtype(input.subtype.as_deref());
        Self::create_unchecked(workspace_id, input).await
    }

    /// Makes an account with the first free number from `first_number` on.
    pub(crate) async fn create_with_next_number(
        workspace_id: Uuid,
        first_number: u32,
        name: &str,
        account_type: &str,
        subtype: &str,
    ) -> laravel::Result<Account> {
        // Two accounts that are made at the same moment would get the same number.
        lock_workspace_no_key_update(workspace_id).await?;
        let numbers: Vec<String> =
            db::query!("SELECT account_number FROM accounts WHERE workspace_id = {workspace_id}")
                .select_as()
                .await?;
        let used: HashSet<String> = numbers.into_iter().collect();
        let account_number = (first_number..)
            .map(|number| number.to_string())
            .find(|number| !used.contains(number))
            .ok_or_else(|| laravel::Error::msg("There is no free account number"))?;
        let input = CreateAccountInput {
            parent_id: None,
            account_number,
            name: name.to_string(),
            account_type: account_type.to_string(),
            subtype: Some(subtype.to_string()),
            currency_code: None,
            description: None,
            bir_income_category: None,
            vat_classification: None,
            is_vat_exempt: false,
            default_atc_code: None,
        };
        Self::create(workspace_id, input).await
    }

    pub(crate) async fn create_with_migration_authority(
        workspace_id: Uuid,
        input: CreateAccountInput,
        _authority: &MigrationProductionWriteAuthority,
    ) -> laravel::Result<Account> {
        Self::create_unchecked(workspace_id, input).await
    }

    async fn create_unchecked(workspace_id: Uuid, input: CreateAccountInput) -> laravel::Result<Account> {
        let normal_balance = normal_balance_for_type(&input.account_type)?;
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(laravel::Error::msg("Account name is required"));
        }
        check_vat_labels(input.vat_classification.as_deref(), input.is_vat_exempt)?;
        check_atc_code(input.default_atc_code.as_deref())?;
        // Before the other accounts, because a change of the functional currency locks them in this order too.
        let functional_currency: String =
            db::query!("SELECT functional_currency FROM workspaces WHERE id = {workspace_id} FOR SHARE")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
        let currency = normalize_currency(input.currency_code.as_deref().unwrap_or(&functional_currency))?;

        if let Some(parent_id) = input.parent_id {
            Self::validate_parent(workspace_id, None, parent_id, &input.account_type).await?;
        }

        let requested_number = input.account_number.trim().to_string();
        let account_number = if requested_number.is_empty() {
            let existing = Self::list(workspace_id).await?;
            crate::accounting::category_activity::generate_next_account_number(
                &existing,
                input.parent_id,
                &input.account_type,
            )
        } else {
            if requested_number.chars().count() > 20 {
                return Err(laravel::Error::msg("Account number must be at most 20 characters"));
            }
            requested_number
        };

        let id = str::uuid();
        let parent_id = input.parent_id;
        let account_type = input.account_type;
        let subtype = input.subtype;
        let description = input.description;
        let bir_income_category = input.bir_income_category;
        let vat_classification = input.vat_classification;
        let is_vat_exempt = input.is_vat_exempt;
        let default_atc_code = input.default_atc_code;
        let account: Account = db::query!(
            "INSERT INTO accounts (
                 id, workspace_id, parent_id, account_number, name, account_type, subtype,
                 normal_balance, currency_code, description, is_system, is_active,
                 bir_income_category, vat_classification, is_vat_exempt, default_atc_code
             )
             VALUES (
                 {id}, {workspace_id}, {parent_id}, {account_number}, {name}, {account_type}, {subtype},
                 {normal_balance}, {currency}, {description}, FALSE, TRUE,
                 {bir_income_category}, {vat_classification}, {is_vat_exempt}, {default_atc_code}
             )
             RETURNING id, workspace_id, parent_id, account_number, name, account_type, subtype,
                       normal_balance, currency_code, description, is_system, is_active,
                       bir_income_category, vat_classification, is_vat_exempt, default_atc_code,
                       created_at, updated_at"
        )
        .insert_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Failed to create account"))?;

        AccountUpdated {
            workspace_id,
            account_id: account.id,
            action: "created".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(account)
    }

    pub async fn import_atomic(workspace_id: Uuid, rows: Vec<ImportAccountRowInput>) -> laravel::Result<Vec<Account>> {
        assert_operational_write_allowed(workspace_id).await?;
        if rows.is_empty() {
            return Err(laravel::Error::msg("At least one account row is required"));
        }

        // Serialize concurrent chart-of-accounts mutations for this workspace.
        let functional_currency: String =
            db::query!("SELECT functional_currency FROM workspaces WHERE id = {workspace_id} FOR UPDATE")
                .scalar()
                .await?
                .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;

        #[derive(laravel::db::FromRow)]
        struct ExistingRow {
            id: Uuid,
            account_number: String,
            name: String,
            account_type: String,
            is_active: bool,
        }

        let existing: Vec<ExistingRow> = db::query!(
            "SELECT id, account_number, name, account_type, is_active
             FROM accounts
             WHERE workspace_id = {workspace_id}"
        )
        .select_as()
        .await?;

        let mut known_by_number: HashMap<String, Uuid> =
            existing.iter().map(|a| (a.account_number.clone(), a.id)).collect();
        let mut known_by_name_and_type: HashMap<(String, String), Vec<(Uuid, bool)>> = HashMap::new();
        let mut known_by_name: HashMap<String, Vec<(Uuid, bool)>> = HashMap::new();
        for acc in &existing {
            known_by_name_and_type
                .entry((acc.name.to_lowercase(), acc.account_type.clone()))
                .or_default()
                .push((acc.id, acc.is_active));
            known_by_name
                .entry(acc.name.to_lowercase())
                .or_default()
                .push((acc.id, acc.is_active));
        }

        struct ValidatedRow {
            row_num: usize,
            account_number: String,
            name: String,
            account_type: String,
            normal_balance: &'static str,
            subtype: Option<String>,
            currency: String,
            description: Option<String>,
            is_active: bool,
            bir_income_category: Option<String>,
            vat_classification: Option<String>,
            is_vat_exempt: bool,
            default_atc_code: Option<String>,
            parent_id: Option<Uuid>,
            parent_account_number: Option<String>,
            parent_name: Option<String>,
        }

        let mut batch_numbers: HashSet<String> = HashSet::new();
        let mut pending: Vec<ValidatedRow> = Vec::with_capacity(rows.len());

        for (idx, row) in rows.into_iter().enumerate() {
            let row_num = row.row.unwrap_or(idx + 1);
            let name = row.name.trim().to_string();
            if name.is_empty() || name.chars().count() > 160 {
                return Err(laravel::Error::msg(format!(
                    "Row {row_num}: account name is required and must be at most 160 characters"
                )));
            }

            let account_number = row.account_number.as_deref().map(str::trim).unwrap_or("").to_string();
            if account_number.is_empty() || account_number.chars().count() > 20 {
                return Err(laravel::Error::msg(format!(
                    "Row {row_num}: account_number is required and must be at most 20 characters"
                )));
            }
            if known_by_number.contains_key(&account_number) {
                return Err(laravel::Error::msg(format!(
                    "Row {row_num}: account_number '{account_number}' already exists"
                )));
            }
            if !batch_numbers.insert(account_number.clone()) {
                return Err(laravel::Error::msg(format!(
                    "Row {row_num}: duplicate account_number '{account_number}' in import batch"
                )));
            }

            let account_type = row.account_type.trim().to_lowercase();
            let normal_balance = normal_balance_for_type(&account_type)
                .map_err(|e| laravel::Error::msg(format!("Row {row_num}: {e}")))?;

            let currency = normalize_currency(row.currency_code.as_deref().unwrap_or(&functional_currency))
                .map_err(|e| laravel::Error::msg(format!("Row {row_num}: {e}")))?;

            let is_active = match row.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                None => true,
                Some(s) if s.eq_ignore_ascii_case("active") => true,
                Some(s) if s.eq_ignore_ascii_case("deactivated") => false,
                Some(other) => {
                    return Err(laravel::Error::msg(format!(
                        "Row {row_num}: invalid status '{other}'; expected active or deactivated"
                    )));
                }
            };

            let vat_classification = row
                .vat_classification
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase);
            if let Some(ref vc) = vat_classification
                && !matches!(vc.as_str(), "vatable" | "vat_exempt" | "zero_rated" | "non_vat")
            {
                return Err(laravel::Error::msg(format!(
                    "Row {row_num}: invalid vat_classification '{vc}'"
                )));
            }
            check_vat_labels(vat_classification.as_deref(), row.is_vat_exempt)
                .map_err(|e| laravel::Error::msg(format!("Row {row_num}: {e}")))?;

            let default_atc_code = row
                .default_atc_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(ref atc) = default_atc_code
                && atc.chars().count() > 20
            {
                return Err(laravel::Error::msg(format!(
                    "Row {row_num}: default_atc_code must be at most 20 characters"
                )));
            }

            pending.push(ValidatedRow {
                row_num,
                account_number,
                name,
                account_type,
                normal_balance,
                subtype: normalize_subtype(row.subtype.as_deref()),
                currency,
                description: row
                    .description
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
                is_active,
                bir_income_category: row
                    .bir_income_category
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
                vat_classification,
                is_vat_exempt: row.is_vat_exempt,
                default_atc_code,
                parent_id: row.parent_id,
                parent_account_number: row
                    .parent_account_number
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
                parent_name: row
                    .parent_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
            });
        }

        // Insert in dependency passes so in-batch parent/child rows resolve in any order.
        let mut created: Vec<Account> = Vec::with_capacity(pending.len());
        let mut remaining = pending;

        while !remaining.is_empty() {
            let mut next_remaining = Vec::new();
            let mut progressed = false;

            for item in remaining {
                let resolved_parent = if let Some(pid) = item.parent_id {
                    Some(pid)
                } else if let Some(ref pnum) = item.parent_account_number {
                    match known_by_number.get(pnum) {
                        Some(&pid) => Some(pid),
                        None => {
                            next_remaining.push(item);
                            continue;
                        }
                    }
                } else if let Some(ref pname) = item.parent_name {
                    let lower = pname.to_lowercase();
                    let resolve_unique = |candidates: &[(Uuid, bool)]| -> Option<Uuid> {
                        if candidates.len() == 1 {
                            return Some(candidates[0].0);
                        }
                        let active: Vec<Uuid> = candidates
                            .iter()
                            .filter(|(_, active)| *active)
                            .map(|(id, _)| *id)
                            .collect();
                        if active.len() == 1 { Some(active[0]) } else { None }
                    };
                    if let Some(ids) = known_by_name_and_type.get(&(lower.clone(), item.account_type.clone())) {
                        let Some(pid) = resolve_unique(ids) else {
                            return Err(laravel::Error::msg(format!(
                                "Row {}: ambiguous parent_name '{}'; multiple {} accounts share this name, specify parent_account_number",
                                item.row_num, pname, item.account_type
                            )));
                        };
                        Some(pid)
                    } else if let Some(ids) = known_by_name.get(&lower) {
                        let Some(pid) = resolve_unique(ids) else {
                            return Err(laravel::Error::msg(format!(
                                "Row {}: ambiguous parent_name '{}'; multiple accounts share this name, specify parent_account_number",
                                item.row_num, pname
                            )));
                        };
                        Some(pid)
                    } else {
                        next_remaining.push(item);
                        continue;
                    }
                } else {
                    None
                };

                if let Some(pid) = resolved_parent {
                    Self::validate_parent(workspace_id, None, pid, &item.account_type)
                        .await
                        .map_err(|e| {
                            // A failure of the database keeps its type, so that it goes to the log.
                            if e.is::<DatabaseError>() {
                                e
                            } else {
                                laravel::Error::msg(format!("Row {}: {e}", item.row_num))
                            }
                        })?;
                }

                let id = str::uuid();
                let account: Account = db::query!(
                    "INSERT INTO accounts (
                         id, workspace_id, parent_id, account_number, name, account_type, subtype,
                         normal_balance, currency_code, description, is_system, is_active,
                         bir_income_category, vat_classification, is_vat_exempt, default_atc_code
                     )
                     VALUES (
                         {id}, {workspace_id}, {resolved_parent}, {item.account_number}, {item.name},
                         {item.account_type}, {item.subtype}, {item.normal_balance}, {item.currency},
                         {item.description}, FALSE, {item.is_active}, {item.bir_income_category},
                         {item.vat_classification}, {item.is_vat_exempt}, {item.default_atc_code}
                     )
                     RETURNING id, workspace_id, parent_id, account_number, name, account_type, subtype,
                               normal_balance, currency_code, description, is_system, is_active,
                               bir_income_category, vat_classification, is_vat_exempt, default_atc_code,
                               created_at, updated_at"
                )
                .insert_returning_as()
                .await?
                .ok_or_else(|| laravel::Error::msg(format!("Row {}: failed to create account", item.row_num)))?;

                known_by_number.insert(account.account_number.clone(), account.id);
                known_by_name_and_type
                    .entry((account.name.to_lowercase(), account.account_type.clone()))
                    .or_default()
                    .push((account.id, account.is_active));
                known_by_name
                    .entry(account.name.to_lowercase())
                    .or_default()
                    .push((account.id, account.is_active));

                created.push(account);
                progressed = true;
            }

            if !progressed {
                let first = &next_remaining[0];
                let parent_ref = first
                    .parent_account_number
                    .as_deref()
                    .or(first.parent_name.as_deref())
                    .unwrap_or("(unknown)");
                return Err(laravel::Error::msg(format!(
                    "Row {}: parent account '{}' could not be resolved (missing or cyclic)",
                    first.row_num, parent_ref
                )));
            }

            remaining = next_remaining;
        }

        if let Some(first) = created.first() {
            AccountUpdated {
                workspace_id,
                account_id: first.id,
                action: "imported".into(),
                occurred_at: now_iso8601(),
            }
            .dispatch()
            .await?;
        }

        Ok(created)
    }

    pub async fn update(workspace_id: Uuid, account_id: Uuid, input: UpdateAccountInput) -> laravel::Result<Account> {
        assert_operational_write_allowed(workspace_id).await?;
        // The parent check depends on other accounts, so the updates of a workspace run one after another.
        lock_workspace_no_key_update(workspace_id).await?;
        let existing: Option<Account> = db::query!(
            "SELECT id, workspace_id, parent_id, account_number, name, account_type, subtype,
                    normal_balance, currency_code, description, is_system, is_active,
                    bir_income_category, vat_classification, is_vat_exempt, default_atc_code,
                    created_at, updated_at
             FROM accounts
             WHERE id = {account_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?;

        let Some(existing) = existing else {
            return Err(laravel::Error::msg("Account not found"));
        };

        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(laravel::Error::msg("Account name cannot be empty"));
        }
        check_vat_labels(input.vat_classification.as_deref(), input.is_vat_exempt)?;
        check_atc_code(input.default_atc_code.as_deref())?;

        if let Some(parent_id) = input.parent_id
            && existing.parent_id != Some(parent_id)
        {
            Self::validate_parent(workspace_id, Some(account_id), parent_id, &existing.account_type).await?;
        }

        let parent_id = input.parent_id;
        let subtype = normalize_subtype(input.subtype.as_deref());
        let description = input.description;
        let bir_income_category = input.bir_income_category;
        let vat_classification = input.vat_classification;
        let is_vat_exempt = input.is_vat_exempt;
        let default_atc_code = input.default_atc_code;
        let account: Account = db::query!(
            "UPDATE accounts
             SET parent_id = {parent_id},
                 name = {name},
                 subtype = {subtype},
                 description = {description},
                 bir_income_category = {bir_income_category},
                 vat_classification = {vat_classification},
                 is_vat_exempt = {is_vat_exempt},
                 default_atc_code = {default_atc_code},
                 updated_at = now()
             WHERE id = {account_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, parent_id, account_number, name, account_type, subtype,
                       normal_balance, currency_code, description, is_system, is_active,
                       bir_income_category, vat_classification, is_vat_exempt, default_atc_code,
                       created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Account not found"))?;

        AccountUpdated {
            workspace_id,
            account_id: account.id,
            action: "updated".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(account)
    }

    pub async fn activate(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Account> {
        assert_operational_write_allowed(workspace_id).await?;
        Self::set_active(workspace_id, account_id, true).await
    }

    pub async fn deactivate(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Account> {
        assert_operational_write_allowed(workspace_id).await?;
        Self::check_can_deactivate(workspace_id, account_id).await?;
        Self::set_active(workspace_id, account_id, false).await
    }

    /// Refuses a system account, and an account that a `category_mappings` row, an active financial account or an open shop
    /// uses. The row lock comes first, so that the check sees a financial account that is activated, or a shop that is
    /// saved, at the same moment.
    async fn check_can_deactivate(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<()> {
        let is_system: Option<bool> = db::query!(
            "SELECT is_system
             FROM accounts
             WHERE id = {account_id} AND workspace_id = {workspace_id}
             FOR NO KEY UPDATE"
        )
        .scalar()
        .await?;

        let Some(is_system) = is_system else {
            return Err(laravel::Error::msg("Account not found"));
        };

        #[derive(laravel::db::FromRow)]
        struct MappingKeyRow {
            mapping_type: String,
            source_key: String,
        }

        let mappings: Vec<MappingKeyRow> = db::query!(
            "SELECT mapping_type, source_key
             FROM category_mappings
             WHERE workspace_id = {workspace_id} AND account_id = {account_id}
             ORDER BY mapping_type ASC, source_key ASC"
        )
        .select_as()
        .await?;

        if !mappings.is_empty() {
            let keys: Vec<String> = mappings
                .into_iter()
                .map(|m| format!("{}.{}", m.mapping_type, m.source_key))
                .collect();
            return Err(laravel::Error::msg(format!(
                "Cannot deactivate account targeted by active category mappings ({}); repoint them first",
                keys.join(", ")
            )));
        }

        if is_system {
            return Err(laravel::Error::msg("System accounts cannot be deactivated"));
        }

        let financial_account: Option<String> = db::query!(
            "SELECT name
             FROM financial_accounts
             WHERE workspace_id = {workspace_id} AND account_id = {account_id} AND is_active"
        )
        .scalar()
        .await?;
        if let Some(name) = financial_account {
            return Err(laravel::Error::msg(format!(
                "The financial account '{name}' uses this account, so it stays active"
            )));
        }

        let shop: Option<String> = db::query!(
            "SELECT name
             FROM shops
             WHERE workspace_id = {workspace_id} AND income_account_id = {account_id} AND closed_on IS NULL
             ORDER BY name
             LIMIT 1"
        )
        .scalar()
        .await?;
        if let Some(name) = shop {
            return Err(laravel::Error::msg(format!(
                "The shop '{name}' uses this account for its income, so it stays active"
            )));
        }

        Ok(())
    }

    /// Deletes an account by deactivating it. An account with journal lines keeps its place in the books, so it can
    /// only be deactivated.
    pub async fn delete(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<Account> {
        assert_operational_write_allowed(workspace_id).await?;
        Self::check_can_deactivate(workspace_id, account_id).await?;
        let has_lines: Option<bool> = db::query!(
            "SELECT EXISTS (
                 SELECT 1 FROM journal_lines
                 WHERE workspace_id = {workspace_id} AND account_id = {account_id}
             )"
        )
        .scalar()
        .await?;
        if has_lines == Some(true) {
            return Err(laravel::Error::msg(
                "Cannot delete an account that has transactions; deactivate it instead",
            ));
        }
        Self::set_active(workspace_id, account_id, false).await
    }

    async fn set_active(workspace_id: Uuid, account_id: Uuid, is_active: bool) -> laravel::Result<Account> {
        let account: Account = db::query!(
            "UPDATE accounts
             SET is_active = {is_active}, updated_at = now()
             WHERE id = {account_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, parent_id, account_number, name, account_type, subtype,
                       normal_balance, currency_code, description, is_system, is_active,
                       bir_income_category, vat_classification, is_vat_exempt, default_atc_code,
                       created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Account not found"))?;

        AccountUpdated {
            workspace_id,
            account_id: account.id,
            action: if is_active { "activated" } else { "deactivated" }.into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(account)
    }

    async fn validate_parent(
        workspace_id: Uuid,
        self_id: Option<Uuid>,
        parent_id: Uuid,
        expected_type: &str,
    ) -> laravel::Result<()> {
        if self_id == Some(parent_id) {
            return Err(laravel::Error::msg("An account cannot be its own parent"));
        }

        #[derive(laravel::db::FromRow)]
        struct ParentRow {
            parent_id: Option<Uuid>,
            account_type: String,
        }

        let mut visited = HashSet::new();
        if let Some(id) = self_id {
            visited.insert(id);
        }

        let mut cursor = Some(parent_id);
        let mut depth = 0usize;

        while let Some(curr) = cursor {
            if !visited.insert(curr) {
                return Err(laravel::Error::msg("Account hierarchy cycle detected"));
            }
            depth += 1;
            if depth > MAX_ACCOUNT_HIERARCHY_DEPTH {
                return Err(laravel::Error::msg(format!(
                    "Account hierarchy depth exceeds maximum of {MAX_ACCOUNT_HIERARCHY_DEPTH}"
                )));
            }

            let row: Option<ParentRow> = db::query!(
                "SELECT parent_id, account_type
                 FROM accounts
                 WHERE id = {curr} AND workspace_id = {workspace_id}"
            )
            .select_one_as()
            .await?;

            let Some(row) = row else {
                return Err(laravel::Error::msg("Parent account does not exist in this workspace"));
            };

            if depth == 1 && row.account_type != expected_type {
                return Err(laravel::Error::msg(format!(
                    "Parent account type '{}' does not match child account type '{}'",
                    row.account_type, expected_type
                )));
            }

            cursor = row.parent_id;
        }

        if let Some(id) = self_id
            && depth + Self::levels_below(workspace_id, id).await? > MAX_ACCOUNT_HIERARCHY_DEPTH
        {
            return Err(laravel::Error::msg(format!(
                "Account hierarchy depth exceeds maximum of {MAX_ACCOUNT_HIERARCHY_DEPTH} with the accounts below it"
            )));
        }

        Ok(())
    }

    /// Counts the levels below an account and stops just past the limit. In a stored loop the count ends at the account.
    async fn levels_below(workspace_id: Uuid, account_id: Uuid) -> laravel::Result<usize> {
        let limit = MAX_ACCOUNT_HIERARCHY_DEPTH as i32;
        let levels: Option<i32> = db::query!(
            "WITH RECURSIVE below AS (
                 SELECT id, 1 AS level
                 FROM accounts
                 WHERE workspace_id = {workspace_id} AND parent_id = {account_id}
                 UNION
                 SELECT a.id, b.level + 1
                 FROM accounts a
                 INNER JOIN below b ON a.parent_id = b.id
                 WHERE a.workspace_id = {workspace_id} AND a.id <> {account_id} AND b.level <= {limit}
             )
             SELECT COALESCE(MAX(level), 0) FROM below"
        )
        .scalar()
        .await?;
        Ok(levels.unwrap_or(0) as usize)
    }
}

pub struct CategoryMappingService;

/// An account that the app finds by its `core` mapping, and how to make it when the business has none.
#[derive(Debug)]
pub(crate) struct MappedAccount {
    pub source_key: &'static str,
    pub name: &'static str,
    pub account_type: &'static str,
    pub subtype: &'static str,
    pub first_number: u32,
}

impl CategoryMappingService {
    /// The account of a `core` mapping, or nothing when there is no such mapping. A mapping to an inactive account, or to
    /// one of another type, is an error.
    pub(crate) async fn find_account(workspace_id: Uuid, source_key: &str) -> laravel::Result<Option<Account>> {
        let is_mapped: Option<i64> = db::query!(
            "SELECT 1::BIGINT FROM category_mappings
             WHERE workspace_id = {workspace_id} AND mapping_type = 'core' AND source_key = {source_key}"
        )
        .scalar()
        .await?;
        if is_mapped.is_none() {
            return Ok(None);
        }
        let expected_type = expected_account_type_for_mapping("core", source_key);
        CategoryResolver::resolve(workspace_id, "core", source_key, expected_type.as_slice())
            .await
            .map(Some)
    }

    /// The account of a `core` mapping, or else the one that has the name, or nothing.
    ///
    /// Decided: the mapping comes first, then the one active account of that type that has the name already, by the rule
    /// of the import for names, so that no second account with the same name is made. When two have it, nobody knows which
    /// one was meant, and it is refused. The price is that an account that a person made for something else is taken when
    /// it has the name. They can point the mapping at another one.
    pub(crate) async fn find_account_to_use(
        workspace_id: Uuid,
        wanted: &MappedAccount,
    ) -> laravel::Result<Option<Account>> {
        if let Some(account) = Self::find_account(workspace_id, wanted.source_key).await? {
            return Ok(Some(account));
        }
        let account_type = wanted.account_type;
        let mut named: Vec<Account> = db::query!(
            "SELECT id, workspace_id, parent_id, account_number, name, account_type, subtype, normal_balance,
                    currency_code, description, is_system, is_active, bir_income_category, vat_classification,
                    is_vat_exempt, default_atc_code, created_at, updated_at
             FROM accounts
             WHERE workspace_id = {workspace_id} AND account_type = {account_type} AND is_active"
        )
        .select_as()
        .await?;
        named.retain(|account| name_key(&account.name) == name_key(wanted.name));
        if named.len() > 1 {
            return Err(laravel::Error::msg(format!(
                "More than one account is called {}. Give all but one of them another name first.",
                wanted.name
            )));
        }
        Ok(named.pop())
    }

    /// The account of a `core` mapping. Without a mapping it maps the account `known_id` that was found for it, or a new
    /// one. The caller holds the workspace since it looked for the account.
    pub(crate) async fn map_or_make_account(
        workspace_id: Uuid,
        wanted: &MappedAccount,
        known_id: Option<Uuid>,
    ) -> laravel::Result<Account> {
        if let Some(account) = Self::find_account(workspace_id, wanted.source_key).await? {
            return Ok(account);
        }
        let account = match known_id {
            Some(account_id) => {
                // The row lock holds back a deactivation of the account until the mapping is saved.
                let held: Option<Account> = db::query!(
                    "SELECT id, workspace_id, parent_id, account_number, name, account_type, subtype, normal_balance,
                            currency_code, description, is_system, is_active, bir_income_category, vat_classification,
                            is_vat_exempt, default_atc_code, created_at, updated_at
                     FROM accounts
                     WHERE workspace_id = {workspace_id} AND id = {account_id} AND is_active
                     FOR SHARE"
                )
                .select_one_as()
                .await?;
                held.ok_or_else(|| laravel::Error::msg(SAVED_AT_THE_SAME_TIME))?
            }
            None => {
                AccountService::create_with_next_number(
                    workspace_id,
                    wanted.first_number,
                    wanted.name,
                    wanted.account_type,
                    wanted.subtype,
                )
                .await?
            }
        };
        let (mapping_id, account_id, source_key) = (str::uuid(), account.id, wanted.source_key);
        db::query!(
            "INSERT INTO category_mappings (id, workspace_id, mapping_type, source_key, account_id)
             VALUES ({mapping_id}, {workspace_id}, 'core', {source_key}, {account_id})"
        )
        .insert()
        .await?;
        CategoryMappingUpdated {
            workspace_id,
            mapping_id,
            mapping_type: "core".into(),
            source_key: source_key.into(),
            account_id,
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;
        Ok(account)
    }

    pub async fn list(workspace_id: Uuid) -> laravel::Result<Vec<CategoryMapping>> {
        db::query!(
            "SELECT id, workspace_id, mapping_type, source_key, account_id, tax_code_id,
                    created_at, updated_at
             FROM category_mappings
             WHERE workspace_id = {workspace_id}
             ORDER BY mapping_type ASC, source_key ASC"
        )
        .select_as()
        .await
    }

    /// Points each mapping at its new account and keeps its tax code.
    pub async fn update_accounts(
        workspace_id: Uuid,
        changes: Vec<(Uuid, Uuid)>,
    ) -> laravel::Result<Vec<CategoryMapping>> {
        let current = Self::list(workspace_id).await?;
        let mut updated = Vec::with_capacity(changes.len());
        for (mapping_id, account_id) in changes {
            let Some(mapping) = current.iter().find(|m| m.id == mapping_id) else {
                return Err(laravel::Error::msg("Category mapping not found"));
            };
            updated.push(Self::update_mapping(workspace_id, mapping_id, account_id, mapping.tax_code_id).await?);
        }
        Ok(updated)
    }

    pub async fn update_mapping(
        workspace_id: Uuid,
        mapping_id: Uuid,
        account_id: Uuid,
        tax_code_id: Option<Uuid>,
    ) -> laravel::Result<CategoryMapping> {
        assert_operational_write_allowed(workspace_id).await?;
        // Before the target account, because saving the mapping can queue rows that refer to the workspace.
        PeriodCloseService::lock_workspace_for_share(workspace_id).await?;
        let existing: Option<CategoryMapping> = db::query!(
            "SELECT id, workspace_id, mapping_type, source_key, account_id, tax_code_id,
                    created_at, updated_at
             FROM category_mappings
             WHERE id = {mapping_id} AND workspace_id = {workspace_id}"
        )
        .select_one_as()
        .await?;

        let Some(existing) = existing else {
            return Err(laravel::Error::msg("Category mapping not found"));
        };

        #[derive(laravel::db::FromRow)]
        struct TargetAccountRow {
            account_type: String,
            is_active: bool,
        }

        // The row lock holds back a deactivation of the account until the mapping is saved.
        let target: Option<TargetAccountRow> = db::query!(
            "SELECT account_type, is_active
             FROM accounts
             WHERE id = {account_id} AND workspace_id = {workspace_id}
             FOR SHARE"
        )
        .select_one_as()
        .await?;

        let Some(target) = target else {
            return Err(laravel::Error::msg("Target account does not belong to this workspace"));
        };

        if !target.is_active {
            return Err(laravel::Error::msg("Cannot map category to an inactive account"));
        }

        if let Some(expected_type) = expected_account_type_for_mapping(&existing.mapping_type, &existing.source_key)
            && target.account_type != expected_type
        {
            return Err(laravel::Error::msg(format!(
                "'{}' needs an account of type '{}', but the chosen account is '{}'",
                existing.source_key.replace('_', " "),
                expected_type.replace('_', " "),
                target.account_type.replace('_', " ")
            )));
        }

        if let Some(tc_id) = tax_code_id {
            let exists: Option<i64> =
                db::query!("SELECT 1::BIGINT FROM tax_codes WHERE id = {tc_id} AND workspace_id = {workspace_id}")
                    .scalar()
                    .await?;
            if exists.is_none() {
                return Err(laravel::Error::msg("Tax code does not belong to this workspace"));
            }
        }

        let updated: CategoryMapping = db::query!(
            "UPDATE category_mappings
             SET account_id = {account_id}, tax_code_id = {tax_code_id}, updated_at = now()
             WHERE id = {mapping_id} AND workspace_id = {workspace_id}
             RETURNING id, workspace_id, mapping_type, source_key, account_id, tax_code_id,
                       created_at, updated_at"
        )
        .update_returning_as()
        .await?
        .ok_or_else(|| laravel::Error::msg("Category mapping not found"))?;

        CategoryMappingUpdated {
            workspace_id,
            mapping_id: updated.id,
            mapping_type: updated.mapping_type.clone(),
            source_key: updated.source_key.clone(),
            account_id: updated.account_id,
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;

        Ok(updated)
    }
}
