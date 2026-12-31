use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use laravel::db;
use laravel::numeric::Decimal;
use laravel::str::{self, Uuid};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::accounting::accounts_service::normalize_subtype;
use crate::accounting::money::normalize_currency;
use crate::accounting::reports::is_cash_account;
use crate::events::{AccountUpdated, CategoryMappingUpdated, now_iso8601};
use crate::migration::write_authority::assert_operational_write_allowed;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoaPreset {
    PhilippinesSmb,
    PhilippinesSmbNonVat,
    /// Not registered for VAT, with the 8% income tax rate, which replaces the 3% percentage tax.
    #[serde(rename = "philippines_smb_8_percent")]
    PhilippinesSmbEightPercent,
    GeneralSmallBusiness,
}

impl CoaPreset {
    const ALL: [Self; 4] = [
        Self::PhilippinesSmb,
        Self::PhilippinesSmbNonVat,
        Self::PhilippinesSmbEightPercent,
        Self::GeneralSmallBusiness,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PhilippinesSmb => "philippines_smb",
            Self::PhilippinesSmbNonVat => "philippines_smb_non_vat",
            Self::PhilippinesSmbEightPercent => "philippines_smb_8_percent",
            Self::GeneralSmallBusiness => "general_small_business",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PhilippinesSmb => "Philippines SMB (VAT-Registered)",
            Self::PhilippinesSmbNonVat => "Philippines SMB (Non-VAT, 3% Tax)",
            Self::PhilippinesSmbEightPercent => "Philippines SMB (Non-VAT, 8% Rate)",
            Self::GeneralSmallBusiness => "General Small Business",
        }
    }

    pub fn is_philippine(self) -> bool {
        self != Self::GeneralSmallBusiness
    }

    fn is_without_vat(self) -> bool {
        matches!(self, Self::PhilippinesSmbNonVat | Self::PhilippinesSmbEightPercent)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetSummary {
    pub id: &'static str,
    pub version: u32,
    pub label: &'static str,
    pub description: &'static str,
    pub industries: &'static [&'static str],
    pub account_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetCatalog {
    pub applied_preset_id: Option<String>,
    pub recommended_preset_id: &'static str,
    pub presets: Vec<CoaPresetSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetPlannedCreate {
    pub name: String,
    pub account_number: String,
    pub account_type: String,
    pub subtype: Option<String>,
    pub renumbered_from: Option<String>,
    pub synthesized_for: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetPlannedReuse {
    pub name: String,
    pub account_number: Option<String>,
    pub matched_by: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetPlannedFillSubtype {
    pub name: String,
    pub subtype: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetPlannedMap {
    pub mapping_type: String,
    pub source_key: String,
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetPlannedTaxCode {
    pub code: String,
    pub name: String,
}

/// A tax code and the account that it will post to.
#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetPlannedTaxCodeLink {
    pub code: String,
    pub name: String,
    pub account_number: String,
    pub account_name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetConflict {
    pub account_number: String,
    pub existing_account_type: String,
    pub preset_account_type: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetPreview {
    pub preset_id: String,
    pub preset_label: String,
    pub plan_hash: String,
    pub is_noop: bool,
    pub will_create: Vec<CoaPresetPlannedCreate>,
    pub will_reuse: Vec<CoaPresetPlannedReuse>,
    pub will_fill_subtype: Vec<CoaPresetPlannedFillSubtype>,
    pub will_map: Vec<CoaPresetPlannedMap>,
    pub will_add_tax_codes: Vec<CoaPresetPlannedTaxCode>,
    /// Codes that the workspace has without an account.
    pub will_link_tax_codes: Vec<CoaPresetPlannedTaxCodeLink>,
    pub changes_preset: bool,
    pub keeps_existing_mappings: usize,
    pub conflicts: Vec<CoaPresetConflict>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CoaPresetApplyResult {
    pub created: usize,
    pub mappings_written: usize,
    pub tax_codes_added: usize,
    pub tax_codes_linked: usize,
    pub preset_id: String,
}

/// The templates a workspace can use. The Philippine ones are only for a workspace in the Philippines.
pub fn preset_catalog(applied_preset_id: Option<&str>, is_philippine: bool) -> CoaPresetCatalog {
    let mut catalog = CoaPresetCatalog {
        applied_preset_id: applied_preset_id.map(ToString::to_string),
        recommended_preset_id: if is_philippine {
            CoaPreset::PhilippinesSmb.as_str()
        } else {
            CoaPreset::GeneralSmallBusiness.as_str()
        },
        presets: vec![
            CoaPresetSummary {
                id: CoaPreset::PhilippinesSmb.as_str(),
                version: 1,
                label: CoaPreset::PhilippinesSmb.label(),
                description: "5-digit Philippine SMB chart of accounts with BIR VAT, EWT, and Percentage Tax mappings. Sales are VATable.",
                industries: &["Services", "Retail", "Consulting", "Agency"],
                account_count: preset_specs(CoaPreset::PhilippinesSmb).len(),
            },
            CoaPresetSummary {
                id: CoaPreset::PhilippinesSmbNonVat.as_str(),
                version: 1,
                label: CoaPreset::PhilippinesSmbNonVat.label(),
                description: "For a business that is not registered for VAT. Sales have the 3% percentage tax code PT010, and there are no VAT accounts or VAT tax codes.",
                industries: &["Services", "Retail", "Consulting", "Agency"],
                account_count: preset_specs(CoaPreset::PhilippinesSmbNonVat).len(),
            },
            CoaPresetSummary {
                id: CoaPreset::PhilippinesSmbEightPercent.as_str(),
                version: 1,
                label: CoaPreset::PhilippinesSmbEightPercent.label(),
                description: "For a business that is not registered for VAT and uses the 8% income tax rate. Sales have no percentage tax code, and there are no VAT accounts.",
                industries: &["Services", "Retail", "Consulting", "Agency"],
                account_count: preset_specs(CoaPreset::PhilippinesSmbEightPercent).len(),
            },
            CoaPresetSummary {
                id: CoaPreset::GeneralSmallBusiness.as_str(),
                version: 1,
                label: CoaPreset::GeneralSmallBusiness.label(),
                description: "Clean international small-business chart of accounts for any functional currency.",
                industries: &["General", "SaaS", "Services"],
                account_count: preset_specs(CoaPreset::GeneralSmallBusiness).len(),
            },
        ],
    };
    if !is_philippine {
        catalog
            .presets
            .retain(|p| p.id == CoaPreset::GeneralSmallBusiness.as_str());
    }
    catalog
}

impl FromStr for CoaPreset {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "philippines_smb" => Ok(Self::PhilippinesSmb),
            "philippines_smb_non_vat" => Ok(Self::PhilippinesSmbNonVat),
            "philippines_smb_8_percent" => Ok(Self::PhilippinesSmbEightPercent),
            "general_small_business" => Ok(Self::GeneralSmallBusiness),
            other => Err(format!("unknown COA preset: {other}")),
        }
    }
}

#[derive(Clone)]
struct AccountSpec {
    number: &'static str,
    name: &'static str,
    account_type: &'static str,
    subtype: &'static str,
    normal_balance: &'static str,
    is_system: bool,
    bir_income_category: Option<&'static str>,
    vat_classification: Option<&'static str>,
    is_vat_exempt: bool,
    default_atc_code: Option<&'static str>,
}

struct MappingSpec {
    mapping_type: &'static str,
    source_key: &'static str,
    account_number: &'static str,
}

const COMMON_ACCOUNTS: &[AccountSpec] = &[
    AccountSpec {
        number: "10100",
        name: "Cash on Hand",
        account_type: "asset",
        subtype: "cash",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "10200",
        name: "Cash in Bank",
        account_type: "asset",
        subtype: "bank",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "11000",
        name: "Accounts Receivable",
        account_type: "asset",
        subtype: "accounts_receivable",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "12000",
        name: "Input VAT Receivable",
        account_type: "asset",
        subtype: "tax_asset",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: None,
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "20100",
        name: "Accounts Payable",
        account_type: "liability",
        subtype: "accounts_payable",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "21100",
        name: "Output VAT Payable",
        account_type: "liability",
        subtype: "tax_liability",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: None,
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "21200",
        name: "Expanded Withholding Tax Payable",
        account_type: "liability",
        subtype: "tax_liability",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: Some("WC120"),
    },
    AccountSpec {
        number: "30100",
        name: "Owner's Capital",
        account_type: "equity",
        subtype: "owner_equity",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "30200",
        name: "Retained Earnings",
        account_type: "equity",
        subtype: "retained_earnings",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    // Credit like every equity account, so what the owner takes shows as a minus in equity.
    AccountSpec {
        number: "30300",
        name: "Owner's Draw",
        account_type: "equity",
        subtype: "owner_draw",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "40100",
        name: "Sales Revenue - Vatable",
        account_type: "revenue",
        subtype: "sales",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: Some("sales_of_goods_and_services"),
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "40200",
        name: "Service Revenue",
        account_type: "revenue",
        subtype: "service_revenue",
        normal_balance: "credit",
        is_system: false,
        bir_income_category: Some("professional_and_service_fees"),
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "40300",
        name: "VAT-Exempt Sales",
        account_type: "revenue",
        subtype: "exempt_sales",
        normal_balance: "credit",
        is_system: false,
        bir_income_category: Some("exempt_sales"),
        vat_classification: Some("vat_exempt"),
        is_vat_exempt: true,
        default_atc_code: None,
    },
    AccountSpec {
        number: "50100",
        name: "Cost of Goods Sold",
        account_type: "cost_of_revenue",
        subtype: "cogs",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: Some("cost_of_sales"),
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: Some("WC158"),
    },
    AccountSpec {
        number: "60100",
        name: "Operating Expenses",
        account_type: "expense",
        subtype: "operating_expense",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: Some("operating_expenses"),
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "60200",
        name: "Rent Expense",
        account_type: "expense",
        subtype: "rent",
        normal_balance: "debit",
        is_system: false,
        bir_income_category: Some("rent_expense"),
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: Some("WC100"),
    },
    AccountSpec {
        number: "60300",
        name: "Professional Fees Expense",
        account_type: "expense",
        subtype: "professional_fees",
        normal_balance: "debit",
        is_system: false,
        bir_income_category: Some("professional_fees"),
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: Some("WI010"),
    },
    AccountSpec {
        number: "60400",
        name: "Utilities & Communications",
        account_type: "expense",
        subtype: "utilities",
        normal_balance: "debit",
        is_system: false,
        bir_income_category: Some("utilities_expense"),
        vat_classification: Some("vatable"),
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "70100",
        name: "Foreign Exchange Gain",
        account_type: "other_income",
        subtype: "fx_gain",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: Some("other_taxable_income"),
        vat_classification: Some("non_vat"),
        is_vat_exempt: true,
        default_atc_code: None,
    },
    AccountSpec {
        number: "80100",
        name: "Foreign Exchange Loss",
        account_type: "other_expense",
        subtype: "fx_loss",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: Some("other_deductible_expense"),
        vat_classification: Some("non_vat"),
        is_vat_exempt: true,
        default_atc_code: None,
    },
];

/// Input VAT, output VAT and VAT-exempt sales.
const VAT_ACCOUNT_NUMBERS: [&str; 3] = ["12000", "21100", "40300"];
const CWT_ACCOUNT_NUMBER: &str = "12100";
const CWT_ACCOUNT_NAME: &str = "Creditable Withholding Tax (Form 2307)";
const PERCENTAGE_TAX_WITHHELD_NUMBER: &str = "12200";

const PHILIPPINES_EXTRA_ACCOUNTS: &[AccountSpec] = &[
    AccountSpec {
        number: CWT_ACCOUNT_NUMBER,
        name: CWT_ACCOUNT_NAME,
        account_type: "asset",
        subtype: "cwt_asset",
        normal_balance: "debit",
        is_system: true,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: PERCENTAGE_TAX_WITHHELD_NUMBER,
        name: "Percentage Tax Withheld (Form 2307)",
        account_type: "asset",
        subtype: "percentage_tax_withheld",
        normal_balance: "debit",
        is_system: false,
        bir_income_category: None,
        vat_classification: None,
        is_vat_exempt: false,
        default_atc_code: None,
    },
    AccountSpec {
        number: "21300",
        name: "Percentage Tax Payable",
        account_type: "liability",
        subtype: "tax_liability",
        normal_balance: "credit",
        is_system: true,
        bir_income_category: None,
        vat_classification: Some("non_vat"),
        is_vat_exempt: false,
        default_atc_code: Some("PT010"),
    },
];

const CORE_MAPPINGS: &[MappingSpec] = &[
    MappingSpec {
        mapping_type: "core",
        source_key: "default_cash",
        account_number: "10100",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "default_bank",
        account_number: "10200",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "accounts_receivable",
        account_number: "11000",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "accounts_payable",
        account_number: "20100",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "owner_equity",
        account_number: "30100",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "retained_earnings",
        account_number: "30200",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "owner_draw",
        account_number: "30300",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "default_revenue",
        account_number: "40100",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "default_cogs",
        account_number: "50100",
    },
    MappingSpec {
        mapping_type: "core",
        source_key: "default_expense",
        account_number: "60100",
    },
    MappingSpec {
        mapping_type: "fx",
        source_key: "fx_gain",
        account_number: "70100",
    },
    MappingSpec {
        mapping_type: "fx",
        source_key: "fx_loss",
        account_number: "80100",
    },
];

const PHILIPPINES_TAX_MAPPINGS: &[MappingSpec] = &[
    MappingSpec {
        mapping_type: "tax",
        source_key: "input_vat",
        account_number: "12000",
    },
    MappingSpec {
        mapping_type: "tax",
        source_key: "output_vat",
        account_number: "21100",
    },
    MappingSpec {
        mapping_type: "tax",
        source_key: "withholding_tax_payable",
        account_number: "21200",
    },
    MappingSpec {
        mapping_type: "tax",
        source_key: "cwt_receivable",
        account_number: CWT_ACCOUNT_NUMBER,
    },
];

fn preset_specs(preset: CoaPreset) -> Vec<AccountSpec> {
    let mut specs = COMMON_ACCOUNTS.to_vec();
    if preset.is_philippine() {
        specs.extend_from_slice(PHILIPPINES_EXTRA_ACCOUNTS);
    }
    if preset.is_without_vat() {
        specs.retain(|spec| !VAT_ACCOUNT_NUMBERS.contains(&spec.number));
    }
    for spec in &mut specs {
        match preset {
            CoaPreset::PhilippinesSmb => {}
            CoaPreset::PhilippinesSmbNonVat | CoaPreset::PhilippinesSmbEightPercent => {
                if spec.vat_classification == Some("vatable") && spec.account_type == "revenue" {
                    spec.vat_classification = Some("non_vat");
                    spec.default_atc_code = Some("PT010");
                }
                if preset == CoaPreset::PhilippinesSmbEightPercent {
                    spec.default_atc_code = None;
                }
                if spec.number == "40100" {
                    spec.name = "Sales Revenue";
                }
            }
            CoaPreset::GeneralSmallBusiness => {
                spec.bir_income_category = None;
                spec.vat_classification = None;
                spec.is_vat_exempt = false;
                spec.default_atc_code = None;
                spec.name = match spec.number {
                    "12000" => "Tax Receivable",
                    "21100" => "Sales Tax Payable",
                    "21200" => "Withholding Tax Payable",
                    "40100" => "Sales Revenue",
                    "40300" => "Tax-Exempt Sales",
                    _ => spec.name,
                };
            }
        }
    }
    specs
}

fn preset_mappings(preset: CoaPreset) -> Vec<&'static MappingSpec> {
    let mut mappings: Vec<&MappingSpec> = CORE_MAPPINGS.iter().collect();
    if preset.is_philippine() {
        mappings.extend(PHILIPPINES_TAX_MAPPINGS);
    }
    if preset.is_without_vat() {
        mappings.retain(|mapping| !VAT_ACCOUNT_NUMBERS.contains(&mapping.account_number));
    }
    mappings
}

/// Applies a COA preset idempotently without deleting existing workspace accounts.
pub async fn apply_coa_preset(workspace_id: Uuid, currency_code: &str, preset: CoaPreset) -> laravel::Result<usize> {
    assert_operational_write_allowed(workspace_id).await?;
    let currency = normalize_currency(currency_code)?;

    let specs = preset_specs(preset);

    let mut number_to_id: HashMap<&str, Uuid> = HashMap::new();

    for spec in &specs {
        let existing_id: Option<Uuid> = db::query!(
            "SELECT id FROM accounts
             WHERE workspace_id = {workspace_id} AND account_number = {spec.number}"
        )
        .scalar()
        .await?;

        let account_id = if let Some(id) = existing_id {
            id
        } else {
            let id = str::uuid();

            db::query!(
                "INSERT INTO accounts (
                     id, workspace_id, account_number, name, account_type, subtype,
                     normal_balance, currency_code, is_system, is_active,
                     bir_income_category, vat_classification, is_vat_exempt, default_atc_code
                 )
                 VALUES (
                     {id}, {workspace_id}, {spec.number}, {spec.name}, {spec.account_type},
                     {spec.subtype}, {spec.normal_balance}, {currency}, {spec.is_system}, true,
                     {spec.bir_income_category}, {spec.vat_classification}, {spec.is_vat_exempt},
                     {spec.default_atc_code}
                 )"
            )
            .insert()
            .await?;
            id
        };

        number_to_id.insert(spec.number, account_id);
    }

    for mapping in preset_mappings(preset) {
        let Some(&account_id) = number_to_id.get(mapping.account_number) else {
            return Err(laravel::Error::msg(format!(
                "COA preset {} failed to resolve required mapping {}:{} -> {}",
                preset.as_str(),
                mapping.mapping_type,
                mapping.source_key,
                mapping.account_number
            )));
        };

        let id = str::uuid();
        db::query!(
            "INSERT INTO category_mappings (id, workspace_id, mapping_type, source_key, account_id)
             VALUES ({id}, {workspace_id}, {mapping.mapping_type}, {mapping.source_key}, {account_id})
             ON CONFLICT (workspace_id, mapping_type, source_key) DO NOTHING"
        )
        .insert()
        .await?;
    }

    let preset_name = preset.as_str();
    db::query!(
        "UPDATE workspaces SET coa_preset = {preset_name}, updated_at = now()
         WHERE id = {workspace_id}"
    )
    .update()
    .await?;

    Ok(specs.len())
}

#[derive(Debug, Clone, laravel::db::FromRow)]
struct ExistingAccountRow {
    id: Uuid,
    account_number: String,
    name: String,
    account_type: String,
    subtype: Option<String>,
    is_active: bool,
    vat_classification: Option<String>,
    default_atc_code: Option<String>,
}

#[derive(Debug, Clone, laravel::db::FromRow)]
struct ExistingMappingRow {
    mapping_type: String,
    source_key: String,
    account_id: Uuid,
}

#[derive(Debug, Clone, laravel::db::FromRow)]
struct ExistingTaxCodeRow {
    code: String,
    tax_type: String,
    is_active: bool,
    account_id: Option<Uuid>,
}

struct PlannedPresetInternal {
    preview: CoaPresetPreview,
    create_specs: Vec<(usize, String)>,
    fill_subtype_ids: Vec<(Uuid, String)>,
    resolved_spec_accounts: HashMap<&'static str, PlannedAccountTarget>,
    mappings_to_write: Vec<&'static MappingSpec>,
}

enum PlannedAccountTarget {
    Existing(Uuid),
    NewNumber(String),
}

fn allocate_non_conflicting_number(base: &str, used: &mut HashSet<String>) -> String {
    if let Ok(mut num) = base.parse::<u64>() {
        loop {
            num += 1;
            let candidate = num.to_string();
            if candidate.len() <= 20 && !used.contains(&candidate) {
                used.insert(candidate.clone());
                return candidate;
            }
        }
    }
    let mut suffix = 1u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if candidate.len() <= 20 && !used.contains(&candidate) {
            used.insert(candidate.clone());
            return candidate;
        }
        suffix += 1;
    }
}

/// The number of a preset account can already belong to an unrelated account of the same type. Its movements must not
/// become cash or tax credits, so an account without a subtype counts only when it has the name from the preset.
fn has_other_use(account: &ExistingAccountRow, name: &str, subtype: &str) -> bool {
    match account.subtype.as_deref().map(str::trim) {
        None | Some("") => comparable_name(&account.name) != comparable_name(name),
        Some(existing) => existing != subtype,
    }
}

/// One name for the subtypes of the same kind, which the form, an import and the presets can name differently.
fn subtype_kind(subtype: &str) -> &str {
    match subtype {
        "account_receivable" => "accounts_receivable",
        "owners_equity" => "owner_equity",
        "sales_revenue" => "sales",
        "cost_of_goods" => "cogs",
        "general_operations" => "operating_expense",
        cash if is_cash_account("asset", Some(cash)) => "cash",
        other => other,
    }
}

/// Whether an account that has the number of a preset account has another name and a subtype of another kind.
fn is_another_kind(account: &ExistingAccountRow, spec: &AccountSpec) -> bool {
    comparable_name(&account.name) != comparable_name(spec.name)
        && normalize_subtype(account.subtype.as_deref())
            .is_some_and(|subtype| subtype_kind(&subtype) != subtype_kind(spec.subtype))
}

/// The mappings for which a subtype proves nothing, so their lines look for a name.
fn has_strict_account(mapping: &MappingSpec) -> bool {
    matches!(mapping.source_key, "owner_draw" | "input_vat" | "output_vat")
}

fn comparable_name(name: &str) -> String {
    name.trim().replace(['\u{2018}', '\u{2019}'], "'").to_lowercase()
}

fn is_named_by_a_template(name: &str, number: &str) -> bool {
    CoaPreset::ALL
        .into_iter()
        .flat_map(preset_specs)
        .any(|s| s.number == number && comparable_name(s.name) == comparable_name(name))
}

/// Whether the name is the name of the line. The VAT lines also have a short name.
fn has_line_name(name: &str, line_name: &str) -> bool {
    let name = comparable_name(name);
    name == comparable_name(line_name)
        || matches!(
            (line_name, name.as_str()),
            ("Input VAT Receivable", "input vat") | ("Output VAT Payable", "output vat")
        )
}

fn strict_mappings() -> impl Iterator<Item = &'static MappingSpec> {
    CORE_MAPPINGS
        .iter()
        .chain(PHILIPPINES_TAX_MAPPINGS)
        .filter(|m| has_strict_account(m))
}

/// Whether the account has the name that the template gives to Owner's Draw, Input VAT or Output VAT. A template
/// without VAT still knows the VAT accounts by the names of the VAT template.
fn has_name_of_another_strict_line(account: &ExistingAccountRow, spec: &AccountSpec, specs: &[AccountSpec]) -> bool {
    strict_mappings()
        .filter(|m| m.account_number != spec.number)
        .filter_map(|m| {
            specs
                .iter()
                .chain(COMMON_ACCOUNTS)
                .find(|s| s.number == m.account_number)
        })
        .any(|s| has_line_name(&account.name, s.name))
}

/// The existing account that a line of the template uses.
#[derive(Clone, Copy)]
enum LineAccount<'a> {
    Linked(&'a ExistingAccountRow),
    OnNumber(&'a ExistingAccountRow),
    Named(&'a ExistingAccountRow),
    /// Its number belongs to this account, and nothing would find a new account for the line again.
    LeftOut(&'a ExistingAccountRow),
}

/// What points to the account of a line, by the number of the line.
struct LineLinks {
    mapped: HashMap<&'static str, Uuid>,
    /// The accounts that the tax codes of the line post to.
    tax_codes: HashMap<&'static str, Vec<Uuid>>,
    /// The lines whose new account gets a mapping or a tax code.
    links_a_new_account: HashSet<&'static str>,
    /// The accounts mapped to Owner's Draw, Input VAT and Output VAT, also when the template has no such line.
    strict_accounts: HashMap<&'static str, Uuid>,
}

impl LineLinks {
    /// Whether another line has the account by its mapping, or by its tax codes when it has no mapping.
    fn is_linked_to_another(&self, mappings: &[&MappingSpec], number: &str, id: Uuid) -> bool {
        let has_mapping = |number: &str| mappings.iter().any(|m| m.account_number == number);
        self.mapped.iter().any(|(n, linked)| *n != number && *linked == id)
            || self
                .tax_codes
                .iter()
                .any(|(n, linked)| *n != number && !has_mapping(n) && linked.contains(&id))
    }
}

/// Gives each line of the template its account. A line without one needs a new account.
///
/// Owner's Draw, Input VAT and Output VAT are the strict lines. The first that fits wins: the mapped account; the active
/// account that a tax code of the line posts to; an active account with the name of the line, on its number first; the
/// one on its number with a name from any template; one with the short name of the line; for Owner's Draw the only active
/// account with that subtype. They use no account that another line has by a link.
///
/// `kept_specs` are the VAT lines that the template leaves out. They get an account that the business has, but no new one.
///
/// Another line uses the account on its number, or else an active one with its name. Only when the account on its number
/// belongs to a strict line, by name or link, and does not have the name of this line, its own mapping and tax codes come
/// first, and without them it may be left out.
fn assign_accounts<'a>(
    specs: &[AccountSpec],
    kept_specs: &[AccountSpec],
    mappings: &[&MappingSpec],
    links: &LineLinks,
    accounts: &'a [ExistingAccountRow],
) -> HashMap<&'static str, LineAccount<'a>> {
    let has_mapping = |number: &str| mappings.iter().any(|m| m.account_number == number);
    let account_by_id = |id: Uuid| accounts.iter().find(|a| a.id == id);
    let is_strict = |spec: &AccountSpec| {
        mappings
            .iter()
            .any(|m| m.account_number == spec.number && has_strict_account(m))
    };
    let (strict, others): (Vec<&AccountSpec>, Vec<&AccountSpec>) = specs.iter().partition(|s| is_strict(s));
    let mut assigned = HashMap::new();
    let mut strict_accounts = links.strict_accounts.clone();

    let kept = kept_specs
        .iter()
        .filter(|s| !links.strict_accounts.contains_key(s.number));
    for spec in strict.into_iter().chain(kept) {
        let account = strict_account(spec, specs, mappings, links, accounts);
        if let Some(LineAccount::Linked(a) | LineAccount::Named(a)) = account {
            strict_accounts.insert(spec.number, a.id);
        }
        assigned.extend(account.map(|a| (spec.number, a)));
    }

    for spec in others {
        let on_number = accounts
            .iter()
            .find(|a| a.account_number == spec.number && a.account_type == spec.account_type);
        let named = accounts
            .iter()
            .find(|a| {
                a.is_active
                    && a.account_type == spec.account_type
                    && comparable_name(&a.name) == comparable_name(spec.name)
            })
            .map(LineAccount::Named);
        let is_of_strict_line = |a: &ExistingAccountRow| {
            comparable_name(&a.name) != comparable_name(spec.name)
                && (strict_accounts.iter().any(|(n, id)| *n != spec.number && *id == a.id)
                    || has_name_of_another_strict_line(a, spec, specs))
        };
        let account = match on_number {
            Some(account) if is_of_strict_line(account) => {
                let codes = links.tax_codes.get(spec.number).map(Vec::as_slice).unwrap_or_default();
                let linked = links
                    .mapped
                    .get(spec.number)
                    .or_else(|| codes.iter().find(|id| **id != account.id || !has_mapping(spec.number)));
                match linked.and_then(|id| account_by_id(*id)) {
                    Some(linked) if linked.id == account.id => Some(LineAccount::OnNumber(account)),
                    Some(linked) => Some(LineAccount::Linked(linked)),
                    None => named.or_else(|| {
                        (!links.links_a_new_account.contains(spec.number)).then_some(LineAccount::LeftOut(account))
                    }),
                }
            }
            Some(account) => Some(LineAccount::OnNumber(account)),
            None => named,
        };
        assigned.extend(account.map(|a| (spec.number, a)));
    }
    assigned
}

/// The account of a strict line, in the order that `assign_accounts` describes.
fn strict_account<'a>(
    spec: &AccountSpec,
    specs: &[AccountSpec],
    mappings: &[&MappingSpec],
    links: &LineLinks,
    accounts: &'a [ExistingAccountRow],
) -> Option<LineAccount<'a>> {
    let usable: Vec<&ExistingAccountRow> = accounts
        .iter()
        .filter(|a| {
            a.is_active
                && a.account_type == spec.account_type
                && !links.is_linked_to_another(mappings, spec.number, a.id)
        })
        .collect();
    let is_kept = specs.iter().all(|s| s.number != spec.number);
    let named = usable
        .iter()
        .copied()
        .filter(|a| {
            has_line_name(&a.name, spec.name)
                || (!is_kept && a.account_number == spec.number && is_named_by_a_template(&a.name, spec.number))
        })
        .min_by_key(|a| {
            let has_full_name = comparable_name(&a.name) == comparable_name(spec.name);
            (!has_full_name, a.account_number != spec.number)
        });
    let codes = links.tax_codes.get(spec.number).map(Vec::as_slice).unwrap_or_default();
    let linked = links
        .mapped
        .get(spec.number)
        .and_then(|id| accounts.iter().find(|a| a.id == *id))
        .or_else(|| usable.iter().copied().find(|a| codes.contains(&a.id)));
    match linked {
        Some(account) => Some(LineAccount::Linked(account)),
        None => named
            .or_else(|| only_owner_draw(spec, specs, accounts).filter(|a| usable.iter().any(|u| u.id == a.id)))
            .map(LineAccount::Named),
    }
}

/// For the line Owner's Draw, the only active equity account with that subtype, unless its name is another line.
fn only_owner_draw<'a>(
    spec: &AccountSpec,
    specs: &[AccountSpec],
    accounts: &'a [ExistingAccountRow],
) -> Option<&'a ExistingAccountRow> {
    let mut draws = accounts.iter().filter(|a| {
        a.is_active
            && a.account_type == spec.account_type
            && normalize_subtype(a.subtype.as_deref()).as_deref() == Some("owner_draw")
    });
    let first = draws.next()?;
    let has_name_of_another_line = specs
        .iter()
        .any(|s| s.number != spec.number && comparable_name(s.name) == comparable_name(&first.name));
    (spec.subtype == "owner_draw" && draws.next().is_none() && !has_name_of_another_line).then_some(first)
}

fn other_use_of_cwt_account<'a>(
    mapping: &MappingSpec,
    targets: &HashMap<&'static str, PlannedAccountTarget>,
    existing: &'a [ExistingAccountRow],
) -> Option<&'a str> {
    if mapping.source_key != "cwt_receivable" {
        return None;
    }
    let Some(PlannedAccountTarget::Existing(id)) = targets.get(mapping.account_number) else {
        return None;
    };
    existing
        .iter()
        .find(|a| a.id == *id)
        .filter(|a| has_other_use(a, CWT_ACCOUNT_NAME, "cwt_asset"))
        .map(|a| a.name.as_str())
}

async fn build_preset_plan(
    workspace_id: Uuid,
    preset: CoaPreset,
    on_conflict: &str,
) -> laravel::Result<PlannedPresetInternal> {
    if !matches!(on_conflict, "renumber" | "skip" | "error") {
        return Err(laravel::Error::msg(format!(
            "Invalid on_conflict option '{on_conflict}'; expected renumber, skip, or error"
        )));
    }

    let specs = preset_specs(preset);

    let existing_accounts: Vec<ExistingAccountRow> = db::query!(
        "SELECT id, account_number, name, account_type, subtype, is_active, vat_classification,
                default_atc_code
         FROM accounts
         WHERE workspace_id = {workspace_id}
         ORDER BY account_number ASC"
    )
    .select_as()
    .await?;

    let existing_mappings: Vec<ExistingMappingRow> = db::query!(
        "SELECT mapping_type, source_key, account_id
         FROM category_mappings
         WHERE workspace_id = {workspace_id}"
    )
    .select_as()
    .await?;

    let by_number: HashMap<&str, &ExistingAccountRow> = existing_accounts
        .iter()
        .map(|a| (a.account_number.as_str(), a))
        .collect();

    let existing_tax_codes: Vec<ExistingTaxCodeRow> = db::query!(
        "SELECT code, tax_type, is_active, account_id
         FROM tax_codes
         WHERE workspace_id = {workspace_id}
         ORDER BY code ASC"
    )
    .select_as()
    .await?;

    let mut used_numbers: HashSet<String> = existing_accounts.iter().map(|a| a.account_number.clone()).collect();
    let mapped_account = |mapping: &MappingSpec| {
        existing_mappings
            .iter()
            .find(|m| m.mapping_type == mapping.mapping_type && m.source_key == mapping.source_key)
            .map(|m| m.account_id)
    };

    let mut will_create = Vec::new();
    let mut will_reuse = Vec::new();
    let mut will_fill_subtype = Vec::new();
    let mut conflicts = Vec::new();
    let mut warnings = Vec::new();
    let mut create_specs = Vec::new();
    let mut fill_subtype_ids = Vec::new();
    let mut resolved_spec_accounts: HashMap<&'static str, PlannedAccountTarget> = HashMap::new();
    let mut explained_numbers: HashSet<&'static str> = HashSet::new();
    let mut other_accounts: HashMap<&'static str, (&ExistingAccountRow, &'static str)> = HashMap::new();

    let mappings = preset_mappings(preset);

    let mut links = LineLinks {
        mapped: mappings
            .iter()
            .filter_map(|m| Some((m.account_number, mapped_account(m)?)))
            .collect(),
        tax_codes: HashMap::new(),
        links_a_new_account: mappings.iter().map(|m| m.account_number).collect(),
        strict_accounts: strict_mappings()
            .filter_map(|m| Some((m.account_number, mapped_account(m)?)))
            .collect(),
    };
    for (number, code) in PH_BIR_TAX_CODES
        .iter()
        .filter_map(|c| Some((c.account_number?, c.code)))
    {
        if let Some(id) = existing_tax_codes
            .iter()
            .find(|t| t.code == code)
            .and_then(|t| t.account_id)
        {
            links.tax_codes.entry(number).or_default().push(id);
        }
    }
    let preset_codes = preset_tax_codes(preset);
    let has_no_account = |code: &TaxCodeSpec| {
        existing_tax_codes
            .iter()
            .all(|t| t.code != code.code || t.account_id.is_none())
    };
    links.links_a_new_account.extend(
        preset_codes
            .iter()
            .filter(|c| has_no_account(c))
            .filter_map(|c| c.account_number),
    );
    let mut kept_specs = Vec::new();
    if preset.is_without_vat() {
        kept_specs = preset_specs(CoaPreset::PhilippinesSmb);
        kept_specs.retain(|s| {
            VAT_ACCOUNT_NUMBERS.contains(&s.number) && strict_mappings().any(|m| m.account_number == s.number)
        });
    }
    let assigned = assign_accounts(&specs, &kept_specs, &mappings, &links, &existing_accounts);

    for (idx, spec) in specs.iter().enumerate() {
        let is_strict = mappings
            .iter()
            .any(|m| m.account_number == spec.number && has_strict_account(m));
        let taken = match assigned.get(spec.number) {
            Some(LineAccount::Linked(account)) => Some((account, "link")),
            Some(LineAccount::OnNumber(account)) => Some((account, "number")),
            Some(LineAccount::Named(account)) => Some((account, "name")),
            Some(LineAccount::LeftOut(_)) | None => None,
        };
        if let Some((existing, matched_by)) = taken {
            will_reuse.push(CoaPresetPlannedReuse {
                name: existing.name.clone(),
                account_number: Some(existing.account_number.clone()),
                matched_by: matched_by.into(),
            });
            let lacks_subtype = existing.subtype.as_deref().is_none_or(|s| s.trim().is_empty());
            let other_use = matched_by == "number" && has_other_use(existing, spec.name, spec.subtype);
            let is_the_line = matched_by != "link" || has_line_name(&existing.name, spec.name);
            if is_the_line && lacks_subtype && !spec.subtype.is_empty() && !other_use {
                will_fill_subtype.push(CoaPresetPlannedFillSubtype {
                    name: existing.name.clone(),
                    subtype: spec.subtype.to_string(),
                });
                fill_subtype_ids.push((existing.id, spec.subtype.to_string()));
            }
            let has_a_free_number = preset == CoaPreset::PhilippinesSmb
                && !is_strict
                && matched_by == "number"
                && existing.is_active
                && VAT_ACCOUNT_NUMBERS.contains(&spec.number)
                && !is_named_by_a_template(&existing.name, spec.number);
            if has_a_free_number {
                warnings.push(format!(
                    "{} {} stays as it is, so {} is not added.",
                    existing.account_number, existing.name, spec.name
                ));
            }
            if spec.number == PERCENTAGE_TAX_WITHHELD_NUMBER && other_use {
                warnings.push(format!(
                    "{} ({}) is not marked as percentage tax withheld. Create another account with that subtype to record it.",
                    existing.name, existing.account_number
                ));
            } else if spec.number != CWT_ACCOUNT_NUMBER && lacks_subtype && other_use {
                if !has_a_free_number {
                    warnings.push(format!(
                        "{} ({}) is not {} from the template, so it gets no subtype and no category mapping. Choose its subtype if it is the same kind of account.",
                        existing.name, existing.account_number, spec.name
                    ));
                }
                explained_numbers.insert(spec.number);
                continue;
            } else if !existing.is_active {
                warnings.push(format!(
                    "{} {} is deactivated. Activate it to use it.",
                    existing.account_number, existing.name
                ));
                explained_numbers.insert(spec.number);
                continue;
            }
            if matched_by == "number" && is_another_kind(existing, spec) {
                other_accounts.insert(spec.number, (existing, spec.name));
            }
            resolved_spec_accounts.insert(spec.number, PlannedAccountTarget::Existing(existing.id));
            continue;
        }
        match assigned.get(spec.number) {
            Some(LineAccount::LeftOut(existing)) if on_conflict != "error" => {
                warnings.push(format!(
                    "{} is left out: {} is used by {}.",
                    spec.name, spec.number, existing.name
                ));
                explained_numbers.insert(spec.number);
            }
            _ if by_number.contains_key(spec.number) => {
                let existing = by_number[spec.number];
                let same_type = existing.account_type == spec.account_type;
                if !same_type {
                    conflicts.push(CoaPresetConflict {
                        account_number: spec.number.to_string(),
                        existing_account_type: existing.account_type.clone(),
                        preset_account_type: spec.account_type.to_string(),
                    });
                }
                match on_conflict {
                    "renumber" => {
                        let new_num = allocate_non_conflicting_number(spec.number, &mut used_numbers);
                        if same_type && !is_strict {
                            warnings.push(format!(
                                "{} gets the number {new_num}: {} is used by {}.",
                                spec.name, spec.number, existing.name
                            ));
                        } else if same_type {
                            let is_used_by_another = assigned.iter().any(|(number, account)| {
                                *number != spec.number
                                    && matches!(
                                        account,
                                        LineAccount::Linked(a) | LineAccount::OnNumber(a) | LineAccount::Named(a)
                                            if a.id == existing.id
                                    )
                            });
                            let (reason, hint) = if !existing.is_active {
                                ("deactivated".into(), String::new())
                            } else if is_used_by_another
                                || links.is_linked_to_another(&mappings, spec.number, existing.id)
                            {
                                ("another account of the template".into(), String::new())
                            } else {
                                (
                                    format!("not {} from the template", spec.name),
                                    format!(
                                        " To use {} instead, rename it to \"{}\" first.",
                                        existing.name, spec.name
                                    ),
                                )
                            };
                            warnings.push(format!(
                                "{} ({}) is {reason}, so {} gets the number {new_num}.{hint}",
                                existing.name, existing.account_number, spec.name
                            ));
                        }
                        will_create.push(CoaPresetPlannedCreate {
                            name: spec.name.to_string(),
                            account_number: new_num.clone(),
                            account_type: spec.account_type.to_string(),
                            subtype: Some(spec.subtype.to_string()),
                            renumbered_from: Some(spec.number.to_string()),
                            synthesized_for: None,
                        });
                        create_specs.push((idx, new_num.clone()));
                        resolved_spec_accounts.insert(spec.number, PlannedAccountTarget::NewNumber(new_num));
                    }
                    "skip" if is_strict || same_type => {
                        let codes: Vec<&str> = preset_codes
                            .iter()
                            .filter(|c| c.account_number == Some(spec.number) && has_no_account(c))
                            .map(|c| c.code)
                            .collect();
                        let without_account = if codes.is_empty() {
                            String::new()
                        } else {
                            format!(" Tax codes without an account: {}.", codes.join(", "))
                        };
                        warnings.push(format!(
                            "Skipped {}: number {} is already used by {}. It gets no account and no category mapping.{without_account}",
                            spec.name, spec.number, existing.name
                        ));
                        explained_numbers.insert(spec.number);
                    }
                    "skip" => {
                        warnings.push(format!(
                            "Skipped {} ({}): account number {} is already used by {}",
                            spec.name, spec.account_type, spec.number, existing.account_type
                        ));
                    }
                    _ => {
                        return Err(laravel::Error::msg(format!(
                            "Account number {} conflicts with existing {} account '{}'",
                            spec.number, existing.account_type, existing.name
                        )));
                    }
                }
            }
            _ => {
                used_numbers.insert(spec.number.to_string());
                will_create.push(CoaPresetPlannedCreate {
                    name: spec.name.to_string(),
                    account_number: spec.number.to_string(),
                    account_type: spec.account_type.to_string(),
                    subtype: Some(spec.subtype.to_string()),
                    renumbered_from: None,
                    synthesized_for: None,
                });
                create_specs.push((idx, spec.number.to_string()));
                resolved_spec_accounts.insert(spec.number, PlannedAccountTarget::NewNumber(spec.number.to_string()));
            }
        }
    }

    let mut will_map = Vec::new();
    let mut keeps_existing_mappings = 0usize;
    let mut mappings_to_write = Vec::new();

    for &mapping in &mappings {
        if mapped_account(mapping).is_some() {
            keeps_existing_mappings += 1;
        } else if let Some(name) = other_use_of_cwt_account(mapping, &resolved_spec_accounts, &existing_accounts) {
            warnings.push(format!(
                "Cannot set mapping {}:{} because account {} ({name}) is not marked as creditable withholding tax",
                mapping.mapping_type, mapping.source_key, mapping.account_number
            ));
        } else if let Some((account, preset_name)) = other_accounts.get(mapping.account_number) {
            warnings.push(format!(
                "{} ({}) is not {preset_name} from the template, so it gets no category mapping.",
                account.name, account.account_number
            ));
        } else if resolved_spec_accounts.contains_key(mapping.account_number) {
            will_map.push(CoaPresetPlannedMap {
                mapping_type: mapping.mapping_type.to_string(),
                source_key: mapping.source_key.to_string(),
                source: "preset".into(),
            });
            mappings_to_write.push(mapping);
        } else if !explained_numbers.contains(mapping.account_number) {
            warnings.push(format!(
                "Cannot set mapping {}:{} because account {} was skipped",
                mapping.mapping_type, mapping.source_key, mapping.account_number
            ));
        }
    }

    // A business without VAT keeps the VAT accounts that it already has, so their mappings are set too.
    for mapping in strict_mappings() {
        let (account, matched_by) = match assigned.get(mapping.account_number) {
            Some(LineAccount::Linked(account)) => (account, "link"),
            Some(LineAccount::Named(account)) => (account, "name"),
            _ => continue,
        };
        if kept_specs.iter().all(|s| s.number != mapping.account_number) {
            continue;
        }
        will_reuse.push(CoaPresetPlannedReuse {
            name: account.name.clone(),
            account_number: Some(account.account_number.clone()),
            matched_by: matched_by.into(),
        });
        resolved_spec_accounts.insert(mapping.account_number, PlannedAccountTarget::Existing(account.id));
        will_map.push(CoaPresetPlannedMap {
            mapping_type: mapping.mapping_type.to_string(),
            source_key: mapping.source_key.to_string(),
            source: "preset".into(),
        });
        mappings_to_write.push(mapping);
    }

    for spec in &specs {
        let Some(PlannedAccountTarget::Existing(id)) = resolved_spec_accounts.get(spec.number) else {
            continue;
        };
        let Some(account) = existing_accounts.iter().find(|a| a.id == *id) else {
            continue;
        };
        if spec.vat_classification.is_some()
            && account.vat_classification.is_some()
            && account.vat_classification.as_deref() != spec.vat_classification
        {
            warnings.push(format!(
                "{} ({}) keeps its VAT label. Change it on the account if the business changed its VAT registration.",
                account.name, account.account_number
            ));
        } else if spec.account_type == "revenue"
            && let Some(code) = spec.default_atc_code
            && account.default_atc_code.as_deref().is_none_or(|c| c.trim().is_empty())
        {
            warnings.push(format!(
                "{} ({}) has no tax code. Add {code} on the account if the business pays the 3% percentage tax.",
                account.name, account.account_number
            ));
        } else if preset == CoaPreset::PhilippinesSmbEightPercent
            && account
                .default_atc_code
                .as_deref()
                .is_some_and(|c| c.trim().eq_ignore_ascii_case("PT010"))
            && spec.account_type == "revenue"
        {
            warnings.push(format!(
                "{} ({}) keeps the 3% tax code PT010. Remove it if the business uses the 8% income tax rate.",
                account.name, account.account_number
            ));
        }
    }

    // The template does not use these accounts, so apply links no tax code to them.
    resolved_spec_accounts.retain(|number, _| !other_accounts.contains_key(number));
    for (number, id) in &links.mapped {
        if existing_accounts.iter().any(|a| a.id == *id && a.is_active) {
            resolved_spec_accounts.insert(number, PlannedAccountTarget::Existing(*id));
        }
    }

    let will_add_tax_codes: Vec<CoaPresetPlannedTaxCode> = preset_codes
        .iter()
        .filter(|spec| existing_tax_codes.iter().all(|t| t.code != spec.code))
        .map(|spec| CoaPresetPlannedTaxCode {
            code: spec.code.to_string(),
            name: spec.name.to_string(),
        })
        .collect();
    let will_link_tax_codes: Vec<CoaPresetPlannedTaxCodeLink> = preset_codes
        .iter()
        .filter(|code| {
            existing_tax_codes
                .iter()
                .any(|t| t.code == code.code && t.account_id.is_none())
        })
        .filter_map(|code| {
            let number = code.account_number?;
            let (account_number, account_name) = match resolved_spec_accounts.get(number)? {
                PlannedAccountTarget::Existing(id) => {
                    let account = existing_accounts.iter().find(|a| a.id == *id)?;
                    (account.account_number.clone(), account.name.clone())
                }
                PlannedAccountTarget::NewNumber(new_number) => {
                    let spec = specs.iter().find(|s| s.number == number)?;
                    (new_number.clone(), spec.name.to_string())
                }
            };
            Some(CoaPresetPlannedTaxCodeLink {
                code: code.code.to_string(),
                name: code.name.to_string(),
                account_number,
                account_name,
            })
        })
        .collect();
    let kept_vat_codes: Vec<&str> = existing_tax_codes
        .iter()
        .filter(|t| t.is_active && t.tax_type == "vat")
        .map(|t| t.code.as_str())
        .collect();
    if !kept_vat_codes.is_empty() && preset_codes.iter().all(|spec| spec.tax_type != "vat") {
        warnings.push(format!(
            "This template has no VAT codes, but {} stay and can still be chosen in a transaction.",
            kept_vat_codes.join(", ")
        ));
    }

    let preset_name = preset.as_str();
    let changes_preset: Option<bool> =
        db::query!("SELECT coa_preset IS DISTINCT FROM {preset_name} FROM workspaces WHERE id = {workspace_id}")
            .scalar()
            .await?;
    let changes_preset = changes_preset.unwrap_or(false);

    let is_noop = will_create.is_empty()
        && will_fill_subtype.is_empty()
        && will_map.is_empty()
        && will_add_tax_codes.is_empty()
        && will_link_tax_codes.is_empty()
        && !changes_preset;

    let hash_payload = serde_json::json!({
        "preset_id": preset.as_str(),
        "on_conflict": on_conflict,
        "will_create": &will_create,
        "will_reuse": &will_reuse,
        "will_fill_subtype": &will_fill_subtype,
        "will_map": &will_map,
        "will_add_tax_codes": &will_add_tax_codes,
        "will_link_tax_codes": &will_link_tax_codes,
        "changes_preset": changes_preset,
        "keeps_existing_mappings": keeps_existing_mappings,
        "conflicts": &conflicts,
    });
    let mut hasher = Sha256::new();
    hasher.update(hash_payload.to_string().as_bytes());
    let plan_hash: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();

    let preview = CoaPresetPreview {
        preset_id: preset.as_str().to_string(),
        preset_label: preset.label().to_string(),
        plan_hash,
        is_noop,
        will_create,
        will_reuse,
        will_fill_subtype,
        will_map,
        will_add_tax_codes,
        will_link_tax_codes,
        changes_preset,
        keeps_existing_mappings,
        conflicts,
        warnings,
    };

    Ok(PlannedPresetInternal {
        preview,
        create_specs,
        fill_subtype_ids,
        resolved_spec_accounts,
        mappings_to_write,
    })
}

pub async fn preview_coa_preset(
    workspace_id: Uuid,
    preset: CoaPreset,
    on_conflict: &str,
) -> laravel::Result<CoaPresetPreview> {
    let plan = build_preset_plan(workspace_id, preset, on_conflict).await?;
    Ok(plan.preview)
}

pub async fn apply_coa_preset_with_options(
    workspace_id: Uuid,
    preset: CoaPreset,
    expected_plan_hash: Option<&str>,
    on_conflict: &str,
) -> laravel::Result<CoaPresetApplyResult> {
    assert_operational_write_allowed(workspace_id).await?;

    // Lock the workspace row so concurrent preset applications and changes of the functional currency serialize.
    let functional_currency: String =
        db::query!("SELECT functional_currency FROM workspaces WHERE id = {workspace_id} FOR UPDATE")
            .scalar()
            .await?
            .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
    let currency = normalize_currency(&functional_currency)?;

    let plan = build_preset_plan(workspace_id, preset, on_conflict).await?;
    if let Some(expected) = expected_plan_hash
        && !expected.trim().is_empty()
        && expected.trim() != plan.preview.plan_hash
    {
        return Err(laravel::Error::msg(
            "plan_hash mismatch: chart of accounts changed since preview; please preview again",
        ));
    }

    let specs = preset_specs(preset);

    let mut created_by_number: HashMap<String, Uuid> = HashMap::new();
    for (spec_idx, assigned_number) in &plan.create_specs {
        let spec = &specs[*spec_idx];
        let id = str::uuid();

        db::query!(
            "INSERT INTO accounts (
                 id, workspace_id, account_number, name, account_type, subtype,
                 normal_balance, currency_code, is_system, is_active,
                 bir_income_category, vat_classification, is_vat_exempt, default_atc_code
             )
             VALUES (
                 {id}, {workspace_id}, {assigned_number}, {spec.name}, {spec.account_type},
                 {spec.subtype}, {spec.normal_balance}, {currency}, {spec.is_system}, true,
                 {spec.bir_income_category}, {spec.vat_classification}, {spec.is_vat_exempt},
                 {spec.default_atc_code}
             )"
        )
        .insert()
        .await?;

        created_by_number.insert(assigned_number.clone(), id);
    }

    for (acc_id, subtype) in &plan.fill_subtype_ids {
        db::query!(
            "UPDATE accounts
             SET subtype = {subtype}, updated_at = now()
             WHERE id = {acc_id} AND workspace_id = {workspace_id}
               AND (subtype IS NULL OR BTRIM(subtype) = '')"
        )
        .update()
        .await?;
    }

    let account_ids: HashMap<&'static str, Uuid> = plan
        .resolved_spec_accounts
        .iter()
        .filter_map(|(number, target)| {
            let id = match target {
                PlannedAccountTarget::Existing(id) => id,
                PlannedAccountTarget::NewNumber(assigned) => created_by_number.get(assigned)?,
            };
            Some((*number, *id))
        })
        .collect();

    let mut mappings_written = 0usize;
    let mut last_mapping: Option<(Uuid, String, String, Uuid)> = None;
    for mapping in &plan.mappings_to_write {
        let Some(&account_id) = account_ids.get(mapping.account_number) else {
            continue;
        };

        let id = str::uuid();
        let inserted = db::query!(
            "INSERT INTO category_mappings (id, workspace_id, mapping_type, source_key, account_id)
             VALUES ({id}, {workspace_id}, {mapping.mapping_type}, {mapping.source_key}, {account_id})
             ON CONFLICT (workspace_id, mapping_type, source_key) DO NOTHING"
        )
        .insert()
        .await?;
        if inserted.rows_affected() > 0 {
            mappings_written += 1;
            last_mapping = Some((
                id,
                mapping.mapping_type.to_string(),
                mapping.source_key.to_string(),
                account_id,
            ));
        }
    }

    let preset_name = preset.as_str();
    db::query!(
        "UPDATE workspaces SET coa_preset = {preset_name}, updated_at = now()
         WHERE id = {workspace_id}"
    )
    .update()
    .await?;

    let preset_codes = preset_tax_codes(preset);
    insert_tax_codes(workspace_id, &preset_codes, &account_ids).await?;
    let mut tax_codes_linked = 0;
    for planned in &plan.preview.will_link_tax_codes {
        let account_id = preset_codes
            .iter()
            .find(|spec| spec.code == planned.code)
            .and_then(|spec| account_ids.get(spec.account_number?))
            .copied();
        let linked = db::query!(
            "UPDATE tax_codes SET account_id = {account_id}, updated_at = now()
             WHERE workspace_id = {workspace_id} AND code = {planned.code} AND account_id IS NULL"
        )
        .update()
        .await?;
        tax_codes_linked += linked as usize;
    }

    if let Some(&first_account_id) = created_by_number
        .values()
        .next()
        .or_else(|| plan.fill_subtype_ids.first().map(|(id, _)| id))
    {
        AccountUpdated {
            workspace_id,
            account_id: first_account_id,
            action: "preset_applied".into(),
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;
    }

    if let Some((mapping_id, mapping_type, source_key, account_id)) = last_mapping {
        CategoryMappingUpdated {
            workspace_id,
            mapping_id,
            mapping_type,
            source_key,
            account_id,
            occurred_at: now_iso8601(),
        }
        .dispatch()
        .await?;
    }

    Ok(CoaPresetApplyResult {
        created: created_by_number.len(),
        mappings_written,
        tax_codes_added: plan.preview.will_add_tax_codes.len(),
        tax_codes_linked,
        preset_id: preset_name.to_string(),
    })
}

struct TaxCodeSpec {
    code: &'static str,
    name: &'static str,
    tax_type: &'static str,
    atc_code: Option<&'static str>,
    rate: &'static str,
    vat_classification: Option<&'static str>,
    account_number: Option<&'static str>,
}

const PH_BIR_TAX_CODES: &[TaxCodeSpec] = &[
    TaxCodeSpec {
        code: "VAT-12",
        name: "12% Standard VAT",
        tax_type: "vat",
        atc_code: None,
        rate: "0.120000",
        vat_classification: Some("vatable"),
        account_number: Some("21100"),
    },
    TaxCodeSpec {
        code: "VAT-ZERO",
        name: "0% Zero-Rated VAT",
        tax_type: "vat",
        atc_code: None,
        rate: "0.000000",
        vat_classification: Some("zero_rated"),
        account_number: None,
    },
    TaxCodeSpec {
        code: "VAT-EXEMPT",
        name: "VAT-Exempt",
        tax_type: "vat",
        atc_code: None,
        rate: "0.000000",
        vat_classification: Some("vat_exempt"),
        account_number: None,
    },
    TaxCodeSpec {
        code: "NON-VAT-3",
        name: "3% Percentage Tax (Non-VAT)",
        tax_type: "percentage",
        atc_code: Some("PT010"),
        rate: "0.030000",
        vat_classification: Some("non_vat"),
        account_number: Some("21300"),
    },
    TaxCodeSpec {
        code: "EWT-WI010",
        name: "5% Professional Fees EWT (Individual)",
        tax_type: "ewt",
        atc_code: Some("WI010"),
        rate: "0.050000",
        vat_classification: None,
        account_number: Some("21200"),
    },
    TaxCodeSpec {
        code: "EWT-WC100",
        name: "5% Rental EWT (Corporate)",
        tax_type: "ewt",
        atc_code: Some("WC100"),
        rate: "0.050000",
        vat_classification: None,
        account_number: Some("21200"),
    },
    TaxCodeSpec {
        code: "EWT-WC120",
        name: "2% Contractors & Services EWT",
        tax_type: "ewt",
        atc_code: Some("WC120"),
        rate: "0.020000",
        vat_classification: None,
        account_number: Some("21200"),
    },
    TaxCodeSpec {
        code: "EWT-WC158",
        name: "1% Top Withholding Agents - Goods",
        tax_type: "ewt",
        atc_code: Some("WC158"),
        rate: "0.010000",
        vat_classification: None,
        account_number: Some("21200"),
    },
    TaxCodeSpec {
        code: "EWT-WC160",
        name: "2% Top Withholding Agents - Services",
        tax_type: "ewt",
        atc_code: Some("WC160"),
        rate: "0.020000",
        vat_classification: None,
        account_number: Some("21200"),
    },
];

/// A seller who is not registered for VAT must not charge it, so only the VAT preset has VAT codes.
fn preset_tax_codes(preset: CoaPreset) -> Vec<&'static TaxCodeSpec> {
    PH_BIR_TAX_CODES
        .iter()
        .filter(|spec| match preset {
            CoaPreset::PhilippinesSmb => true,
            CoaPreset::PhilippinesSmbNonVat => spec.tax_type != "vat",
            CoaPreset::PhilippinesSmbEightPercent => !matches!(spec.tax_type, "vat" | "percentage"),
            CoaPreset::GeneralSmallBusiness => false,
        })
        .collect()
}

pub async fn seed_ph_bir_tax_codes(workspace_id: Uuid) -> laravel::Result<usize> {
    seed_preset_tax_codes(workspace_id, CoaPreset::PhilippinesSmb).await
}

pub async fn seed_preset_tax_codes(workspace_id: Uuid, preset: CoaPreset) -> laravel::Result<usize> {
    let specs = preset_tax_codes(preset);
    if specs.is_empty() {
        return Ok(0);
    }
    assert_operational_write_allowed(workspace_id).await?;
    let mut account_ids = HashMap::new();
    for number in specs.iter().filter_map(|spec| spec.account_number) {
        let account_id: Option<Uuid> = db::query!(
            "SELECT id FROM accounts
             WHERE workspace_id = {workspace_id} AND account_number = {number}"
        )
        .scalar()
        .await?;
        if let Some(account_id) = account_id {
            account_ids.insert(number, account_id);
        }
    }
    insert_tax_codes(workspace_id, &specs, &account_ids).await?;

    Ok(specs.len())
}

/// Adds the codes that the workspace does not have. `account_ids` has the account for each preset number. A code
/// whose number is not in it gets no account.
async fn insert_tax_codes(
    workspace_id: Uuid,
    specs: &[&TaxCodeSpec],
    account_ids: &HashMap<&str, Uuid>,
) -> laravel::Result<()> {
    for spec in specs {
        let account_id = spec.account_number.and_then(|number| account_ids.get(number)).copied();
        let id = str::uuid();
        let rate = Decimal::from_str(spec.rate).map_err(|e| laravel::Error::msg(format!("invalid tax rate: {e}")))?;

        db::query!(
            "INSERT INTO tax_codes (
                 id, workspace_id, code, name, tax_type, atc_code, rate,
                 vat_classification, account_id, is_active
             )
             VALUES (
                 {id}, {workspace_id}, {spec.code}, {spec.name}, {spec.tax_type},
                 {spec.atc_code}, {rate}, {spec.vat_classification}, {account_id}, true
             )
             ON CONFLICT (workspace_id, code) DO NOTHING"
        )
        .insert()
        .await?;
    }

    Ok(())
}
