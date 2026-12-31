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
const VAT_ACCOUNT_NUMBERS: [&str; 3] = ["12000", "21100", VAT_EXEMPT_SALES_NUMBER];
const VAT_EXEMPT_SALES_NUMBER: &str = "40300";
const SERVICE_REVENUE_NUMBER: &str = "40200";
const SALES_NUMBERS: [&str; 3] = ["40100", SERVICE_REVENUE_NUMBER, VAT_EXEMPT_SALES_NUMBER];
/// Expanded withholding tax and percentage tax.
const TAX_PAYABLE_NUMBERS: [&str; 2] = ["21200", "21300"];
const CWT_ACCOUNT_NUMBER: &str = "12100";
const CWT_ACCOUNT_NAME: &str = "Creditable Withholding Tax (Form 2307)";
const PERCENTAGE_TAX_WITHHELD_NUMBER: &str = "12200";
/// The reports find the account for percentage tax withheld only by its subtype.
const PERCENTAGE_TAX_WITHHELD_HINT: &str = " Create another account with that subtype to record it.";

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
    // A list without VAT touches nothing of VAT: it creates no VAT account, writes no input_vat or output_vat mapping, and
    // links no VAT tax code. VAT accounts, mappings and codes that the business already has stay exactly as they are. A
    // mapped account cannot be deactivated, and a business without VAT must be able to put an account of its own away.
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
    is_system: bool,
    is_active: bool,
    vat_classification: Option<String>,
    is_vat_exempt: bool,
    bir_income_category: Option<String>,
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

/// Lines whose subtypes cover several kinds of account, so the number and the subtype alone do not prove the account.
fn is_strict_line(preset: CoaPreset, number: &str) -> bool {
    match number {
        "30300" => true,
        "12000" | "21100" | "21200" | "21300" => preset.is_philippine(),
        _ => false,
    }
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

/// The account of a line, and how the line found it: by a link, by its name or by its number.
struct LineAccount<'a> {
    account: &'a ExistingAccountRow,
    matched_by: &'static str,
}

/// What points to the account of a line, by the number of the line.
struct LineLinks {
    mapped: HashMap<&'static str, Uuid>,
    /// In the order of the tax codes in the list.
    tax_codes: HashMap<&'static str, Vec<Uuid>>,
    /// The accounts of VAT, when the list has no VAT mappings: mapped, posted to by a VAT code, or with a VAT name.
    vat_accounts: Vec<(&'static str, Uuid)>,
    /// The same accounts for every list.
    used_by_vat: HashSet<Uuid>,
}

/// Gives each line of a list the account it uses. The rule is in `docs/buwiz-forms-export.md`, under "How a list finds
/// the accounts that a business already has". Claims come before numbers, so that a number never gives a line an account
/// that a strict line claimed.
fn assign_accounts<'a>(
    preset: CoaPreset,
    specs: &[AccountSpec],
    links: &LineLinks,
    accounts: &'a [ExistingAccountRow],
) -> HashMap<&'static str, LineAccount<'a>> {
    let is_strict = |spec: &AccountSpec| is_strict_line(preset, spec.number);
    let mut assigned: HashMap<&'static str, LineAccount> = HashMap::new();
    for is_active in [true, false] {
        for spec in specs {
            if assigned.contains_key(spec.number) {
                continue;
            }
            if let Some(line) = claimed_account(spec, is_strict(spec), is_active, links, accounts) {
                assigned.insert(spec.number, line);
            }
        }

        let claimed: HashSet<Uuid> = assigned.values().map(|line| line.account.id).collect();
        let claimed_by_strict_line: HashSet<Uuid> = assigned
            .iter()
            .filter(|(number, _)| is_strict_line(preset, number))
            .map(|(_, line)| line.account.id)
            .collect();
        for spec in specs {
            if assigned.contains_key(spec.number) {
                continue;
            }
            let taken = if is_strict(spec) {
                &claimed
            } else {
                &claimed_by_strict_line
            };
            let is_free = |a: &ExistingAccountRow| {
                !taken.contains(&a.id)
                    && links
                        .vat_accounts
                        .iter()
                        .all(|(number, id)| *number == spec.number || *id != a.id)
            };
            let (account, matched_by) = if spec.subtype == "owner_draw" {
                (only_owner_draw(spec, specs, accounts), "name")
            } else {
                let on_number = accounts.iter().find(|a| {
                    a.is_active == is_active
                        && a.account_number == spec.number
                        && a.account_type == spec.account_type
                        && !is_another_kind(a, spec)
                        && (!is_strict(spec) || (a.is_system && normalize_subtype(a.subtype.as_deref()).is_some()))
                });
                (on_number, "number")
            };
            if let Some(account) = account.filter(|a| is_free(a)) {
                assigned.insert(spec.number, LineAccount { account, matched_by });
            }
        }
    }
    assigned
}

fn lacks_subtype(account: &ExistingAccountRow) -> bool {
    account.subtype.as_deref().is_none_or(|s| s.trim().is_empty())
}

fn has_claimed_name(account: &ExistingAccountRow, spec: &AccountSpec, is_strict: bool) -> bool {
    has_line_name(&account.name, spec.name)
        || (is_strict && account.account_number == spec.number && is_named_by_a_template(&account.name, spec.number))
}

/// The active accounts without a subtype that have the name and the type of a line, with the subtype of that line. It
/// does not matter which account the line itself uses.
fn missing_subtypes(
    preset: CoaPreset,
    specs: &[AccountSpec],
    accounts: &[ExistingAccountRow],
) -> (Vec<CoaPresetPlannedFillSubtype>, Vec<(Uuid, String)>) {
    specs
        .iter()
        .flat_map(|spec| {
            let is_strict = is_strict_line(preset, spec.number);
            accounts
                .iter()
                .filter(move |a| {
                    a.is_active
                        && a.account_type == spec.account_type
                        && lacks_subtype(a)
                        && has_claimed_name(a, spec, is_strict)
                })
                .map(|a| {
                    let planned = CoaPresetPlannedFillSubtype {
                        name: a.name.clone(),
                        subtype: spec.subtype.to_string(),
                    };
                    (planned, (a.id, spec.subtype.to_string()))
                })
        })
        .unzip()
}

/// The active or deactivated account that a line claims by a link or by its name.
fn claimed_account<'a>(
    spec: &AccountSpec,
    is_strict: bool,
    is_active: bool,
    links: &LineLinks,
    accounts: &'a [ExistingAccountRow],
) -> Option<LineAccount<'a>> {
    let usable = || {
        accounts
            .iter()
            .filter(|a| a.is_active == is_active && a.account_type == spec.account_type)
    };
    let mapped = links.mapped.get(spec.number);
    let codes = links.tax_codes.get(spec.number).into_iter().flatten();
    let linked = mapped
        .into_iter()
        .chain(codes)
        .find_map(|id| usable().find(|a| a.id == *id));
    if let Some(account) = linked {
        return Some(LineAccount {
            account,
            matched_by: "link",
        });
    }
    if !is_active && accounts.iter().all(|a| a.account_number != spec.number) {
        return None;
    }
    usable()
        .filter(|a| has_claimed_name(a, spec, is_strict))
        .min_by_key(|a| {
            let has_full_name = comparable_name(&a.name) == comparable_name(spec.name);
            (!has_full_name, a.account_number != spec.number)
        })
        .map(|account| LineAccount {
            account,
            matched_by: "name",
        })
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

fn vat_label_sentence(account: &ExistingAccountRow) -> String {
    format!(
        "{} ({}) keeps its VAT label. Change it on the account if the business changed its VAT registration.",
        account.name, account.account_number
    )
}

/// The income categories that an account can have, as the category form lists them.
enum IncomeCategory {
    SalesOfGoodsAndServices,
    GrossSalesGoods,
    GrossReceiptsServices,
    ProfessionalAndServiceFees,
    RentalIncome,
    ExemptSales,
    ExemptIncome,
    IncomeUnderFinalTax,
    CapitalGains,
    OtherTaxableIncome,
}

impl IncomeCategory {
    fn from_label(label: &str) -> Option<Self> {
        Some(match label {
            "sales_of_goods_and_services" => Self::SalesOfGoodsAndServices,
            "gross_sales_goods" => Self::GrossSalesGoods,
            "gross_receipts_services" => Self::GrossReceiptsServices,
            "professional_and_service_fees" => Self::ProfessionalAndServiceFees,
            "rental_income" => Self::RentalIncome,
            "exempt_sales" => Self::ExemptSales,
            "exempt_income" => Self::ExemptIncome,
            "income_under_final_tax" => Self::IncomeUnderFinalTax,
            "capital_gains" => Self::CapitalGains,
            "other_taxable_income" => Self::OtherTaxableIncome,
            _ => return None,
        })
    }

    fn is_ordinary_sales(&self) -> bool {
        match self {
            Self::SalesOfGoodsAndServices
            | Self::GrossSalesGoods
            | Self::GrossReceiptsServices
            | Self::ProfessionalAndServiceFees
            | Self::RentalIncome => true,
            Self::ExemptSales
            | Self::ExemptIncome
            | Self::IncomeUnderFinalTax
            | Self::CapitalGains
            | Self::OtherTaxableIncome => false,
        }
    }
}

/// Whether the account holds sales that the 3% percentage tax is on when the business is not registered for VAT: a
/// revenue account that is not VAT-exempt, with an ordinary sales or service category or with none. The general list
/// gives its exempt sales no label and no category, so the subtype and the name count too. An import can bring a
/// category that is not in the list, and that one does not count.
fn takes_percentage_tax(account: &ExistingAccountRow) -> bool {
    let category = account.bir_income_category.as_deref().map_or("", str::trim);
    account.account_type == "revenue"
        && !account.is_vat_exempt
        && account.vat_classification.as_deref() != Some("vat_exempt")
        && normalize_subtype(account.subtype.as_deref()).as_deref() != Some("exempt_sales")
        && !is_named_by_a_template(&account.name, VAT_EXEMPT_SALES_NUMBER)
        && (category.is_empty() || IncomeCategory::from_label(category).is_some_and(|c| c.is_ordinary_sales()))
}

/// The sentences about the VAT label and the tax code of a sales account. `docs/buwiz-forms-export.md` has them as a
/// table, under "What the preview says about the labels of an account".
fn label_sentences(preset: CoaPreset, number: &str, account: &ExistingAccountRow) -> Vec<String> {
    let is_exempt_number = number == VAT_EXEMPT_SALES_NUMBER;
    let list_labels: &[&str] = match preset {
        CoaPreset::GeneralSmallBusiness => return Vec::new(),
        CoaPreset::PhilippinesSmb if is_exempt_number => &["vat_exempt"],
        CoaPreset::PhilippinesSmb => &["vatable"],
        // Exempt sales are right in a business without VAT, on every number.
        CoaPreset::PhilippinesSmbNonVat | CoaPreset::PhilippinesSmbEightPercent => &["vat_exempt", "non_vat"],
    };
    let label = account.vat_classification.as_deref();
    let takes_percentage_tax = takes_percentage_tax(account);
    let code = account.default_atc_code.as_deref().map_or("", str::trim);

    let mut sentences = Vec::new();
    if label.is_some_and(|label| !list_labels.contains(&label)) {
        sentences.push(vat_label_sentence(account));
    }
    if preset == CoaPreset::PhilippinesSmbNonVat && code.is_empty() && takes_percentage_tax {
        sentences.push(format!(
            "{} ({}) has no tax code. Add PT010 on the account if the business pays the 3% percentage tax.",
            account.name, account.account_number
        ));
    }
    // PT010 is only for sales with the 3% percentage tax.
    let reason_to_remove = match preset {
        CoaPreset::PhilippinesSmb => Some("the business is registered for VAT"),
        CoaPreset::PhilippinesSmbEightPercent => Some("the business uses the 8% income tax rate"),
        _ => (!takes_percentage_tax).then_some(
            "its income does not take the 3% percentage tax, such as VAT-exempt sales, interest or capital gains",
        ),
    };
    if let Some(reason) = reason_to_remove.filter(|_| code.eq_ignore_ascii_case("PT010")) {
        sentences.push(format!(
            "{} ({}) keeps the 3% tax code PT010. Remove it if {reason}.",
            account.name, account.account_number
        ));
    }
    sentences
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

fn mapped_account(existing_mappings: &[ExistingMappingRow], mapping: &MappingSpec) -> Option<Uuid> {
    existing_mappings
        .iter()
        .find(|m| m.mapping_type == mapping.mapping_type && m.source_key == mapping.source_key)
        .map(|m| m.account_id)
}

fn collect_links(
    mappings: &[&'static MappingSpec],
    existing_mappings: &[ExistingMappingRow],
    existing_tax_codes: &[ExistingTaxCodeRow],
    existing_accounts: &[ExistingAccountRow],
) -> LineLinks {
    let mut links = LineLinks {
        mapped: mappings
            .iter()
            .filter_map(|m| Some((m.account_number, mapped_account(existing_mappings, m)?)))
            .collect(),
        tax_codes: HashMap::new(),
        vat_accounts: Vec::new(),
        used_by_vat: HashSet::new(),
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
    for mapping in PHILIPPINES_TAX_MAPPINGS
        .iter()
        .filter(|m| VAT_ACCOUNT_NUMBERS.contains(&m.account_number))
    {
        let number = mapping.account_number;
        let codes = links.tax_codes.get(number).into_iter().flatten().copied();
        let vat_line = COMMON_ACCOUNTS.iter().find(|s| s.number == number);
        let named = existing_accounts
            .iter()
            .filter(|a| vat_line.is_some_and(|s| has_line_name(&a.name, s.name)))
            .map(|a| a.id);
        let accounts: Vec<Uuid> = mapped_account(existing_mappings, mapping)
            .into_iter()
            .chain(codes)
            .chain(named)
            .collect();
        links.used_by_vat.extend(&accounts);
        if mappings.iter().all(|m| m.source_key != mapping.source_key) {
            links.vat_accounts.extend(accounts.into_iter().map(|id| (number, id)));
        }
    }
    links
}

/// Whether the VAT list leaves the account on the number of VAT-exempt sales as it is and adds no second one.
fn keeps_exempt_sales_out(preset: CoaPreset, account: &ExistingAccountRow, spec: &AccountSpec) -> bool {
    preset == CoaPreset::PhilippinesSmb
        && spec.number == VAT_EXEMPT_SALES_NUMBER
        && normalize_subtype(account.subtype.as_deref()).as_deref() != Some(spec.subtype)
        && !is_named_by_a_template(&account.name, spec.number)
}

#[derive(Default)]
struct LinePlan<'a> {
    used_numbers: HashSet<String>,
    will_create: Vec<CoaPresetPlannedCreate>,
    will_reuse: Vec<CoaPresetPlannedReuse>,
    conflicts: Vec<CoaPresetConflict>,
    warnings: Vec<String>,
    create_specs: Vec<(usize, String)>,
    resolved_spec_accounts: HashMap<&'static str, PlannedAccountTarget>,
    explained_numbers: HashSet<&'static str>,
    /// Accounts that only a mapping or a tax code gives to a line, each with the name of one line that uses it.
    linked_without_subtype: Vec<(&'a ExistingAccountRow, &'static str)>,
    explained_subtypes: HashSet<Uuid>,
}

impl LinePlan<'_> {
    fn create(&mut self, idx: usize, spec: &AccountSpec, number: String, renumbered_from: Option<String>) {
        self.used_numbers.insert(number.clone());
        self.will_create.push(CoaPresetPlannedCreate {
            name: spec.name.to_string(),
            account_number: number.clone(),
            account_type: spec.account_type.to_string(),
            subtype: Some(spec.subtype.to_string()),
            renumbered_from,
            synthesized_for: None,
        });
        self.create_specs.push((idx, number.clone()));
        self.resolved_spec_accounts
            .insert(spec.number, PlannedAccountTarget::NewNumber(number));
    }
}

struct LineContext<'a> {
    preset: CoaPreset,
    on_conflict: &'a str,
    mappings: &'a [&'static MappingSpec],
    preset_codes: &'a [&'static TaxCodeSpec],
    existing_mappings: &'a [ExistingMappingRow],
    existing_tax_codes: &'a [ExistingTaxCodeRow],
    by_number: &'a HashMap<&'a str, &'a ExistingAccountRow>,
    assigned: &'a HashMap<&'static str, LineAccount<'a>>,
    used_by_vat: &'a HashSet<Uuid>,
    withheld_hint: &'static str,
}

impl<'a> LineContext<'a> {
    fn plan_line(&self, idx: usize, spec: &AccountSpec, plan: &mut LinePlan<'a>) -> laravel::Result<()> {
        if let Some(line) = self.assigned.get(spec.number) {
            self.use_account(spec, line, plan);
        } else if let Some(existing) = self.by_number.get(spec.number) {
            self.plan_taken_number(idx, spec, existing, plan)?;
        } else {
            plan.create(idx, spec, spec.number.to_string(), None);
        }
        Ok(())
    }

    fn use_account(&self, spec: &AccountSpec, line: &LineAccount<'a>, plan: &mut LinePlan<'a>) {
        let &LineAccount {
            account: existing,
            matched_by,
        } = line;
        let lacks_subtype = lacks_subtype(existing);
        let has_another_use = has_other_use(existing, spec.name, spec.subtype);
        let other_use = matched_by == "number" && has_another_use;
        if existing.is_active && lacks_subtype && matched_by == "link" {
            match plan
                .linked_without_subtype
                .iter_mut()
                .find(|(a, _)| a.id == existing.id)
            {
                Some(entry) if existing.account_number == spec.number => entry.1 = spec.name,
                Some(_) => {}
                None => plan.linked_without_subtype.push((existing, spec.name)),
            }
        }
        let is_unrelated = lacks_subtype && other_use;
        let is_counted = plan
            .will_reuse
            .iter()
            .any(|r: &CoaPresetPlannedReuse| r.account_number.as_ref() == Some(&existing.account_number));
        if existing.is_active && !is_unrelated && !is_counted {
            plan.will_reuse.push(CoaPresetPlannedReuse {
                name: existing.name.clone(),
                account_number: Some(existing.account_number.clone()),
                matched_by: matched_by.into(),
            });
        }
        let has_a_free_number = matched_by == "number" && keeps_exempt_sales_out(self.preset, existing, spec);
        if has_a_free_number {
            plan.warnings.push(format!(
                "{} {} stays as it is, so {} is not added.",
                existing.account_number, existing.name, spec.name
            ));
        }
        if !existing.is_active && !is_unrelated {
            let warning = self.without_account(
                spec,
                format!(
                    "{} {} is deactivated. Activate it to use it.",
                    existing.account_number, existing.name
                ),
            );
            if !plan.warnings.contains(&warning) {
                plan.warnings.push(warning);
            }
            plan.explained_numbers.insert(spec.number);
            return;
        } else if spec.number == PERCENTAGE_TAX_WITHHELD_NUMBER && has_another_use {
            plan.warnings.push(format!(
                "{} ({}) is not marked as percentage tax withheld.{}",
                existing.name, existing.account_number, self.withheld_hint
            ));
        } else if spec.number != CWT_ACCOUNT_NUMBER && is_unrelated {
            if !has_a_free_number {
                let sentence = format!(
                    "{} ({}) is not {} from the template, so it gets no subtype and no category mapping. Choose its subtype if it is the same kind of account.",
                    existing.name, existing.account_number, spec.name
                );
                plan.warnings.push(self.without_account(spec, sentence));
                plan.explained_subtypes.insert(existing.id);
            }
            plan.explained_numbers.insert(spec.number);
            return;
        }
        plan.resolved_spec_accounts
            .insert(spec.number, PlannedAccountTarget::Existing(existing.id));
    }

    fn plan_taken_number(
        &self,
        idx: usize,
        spec: &AccountSpec,
        existing: &ExistingAccountRow,
        plan: &mut LinePlan<'a>,
    ) -> laravel::Result<()> {
        let is_strict = is_strict_line(self.preset, spec.number) && !TAX_PAYABLE_NUMBERS.contains(&spec.number);
        let same_type = existing.account_type == spec.account_type;
        let stays = same_type && keeps_exempt_sales_out(self.preset, existing, spec);
        match self.on_conflict {
            mode if !self.links_a_new_account(spec.number)
                && (mode == "renumber" || stays || (mode == "skip" && same_type)) =>
            {
                let mut sentence = if stays {
                    format!(
                        "{} {} stays as it is, so {} is not added.",
                        existing.account_number, existing.name, spec.name
                    )
                } else {
                    format!(
                        "{} is left out: {} is used by {}.",
                        spec.name, spec.number, existing.name
                    )
                };
                if spec.number == PERCENTAGE_TAX_WITHHELD_NUMBER {
                    sentence.push_str(self.withheld_hint);
                }
                plan.warnings.push(self.without_account(spec, sentence));
                plan.explained_numbers.insert(spec.number);
            }
            "renumber" => {
                self.renumber(idx, spec, existing, plan);
            }
            "skip" if is_strict || same_type => {
                let sentence = format!(
                    "Skipped {}: number {} is already used by {}. It gets no account and no category mapping.",
                    spec.name, spec.number, existing.name
                );
                plan.warnings.push(self.without_account(spec, sentence));
                plan.explained_numbers.insert(spec.number);
            }
            "skip" => {
                let sentence = format!(
                    "Skipped {} ({}): account number {} is already used by {}.",
                    spec.name, spec.account_type, spec.number, existing.account_type
                );
                plan.warnings.push(self.without_account(spec, sentence));
            }
            _ => {
                return Err(laravel::Error::msg(format!(
                    "Account number {} conflicts with existing {} account '{}'",
                    spec.number, existing.account_type, existing.name
                )));
            }
        }
        Ok(())
    }

    fn renumber(&self, idx: usize, spec: &AccountSpec, existing: &ExistingAccountRow, plan: &mut LinePlan<'a>) {
        let same_type = existing.account_type == spec.account_type;
        if !same_type {
            plan.conflicts.push(CoaPresetConflict {
                account_number: spec.number.to_string(),
                existing_account_type: existing.account_type.clone(),
                preset_account_type: spec.account_type.to_string(),
            });
        }
        let new_num = allocate_non_conflicting_number(spec.number, &mut plan.used_numbers);
        if same_type && !self.has_name_advice(spec, existing) {
            plan.warnings.push(format!(
                "{} gets the number {new_num}: {} is used by {}.",
                spec.name, spec.number, existing.name
            ));
        } else if same_type {
            let is_used_by_another = self.assigned.values().any(|line| line.account.id == existing.id);
            let (reason, hint) = if !existing.is_active {
                ("deactivated".into(), String::new())
            } else if is_used_by_another {
                ("another account of the template".into(), String::new())
            } else if is_another_kind(existing, spec) {
                (format!("not {} from the template", spec.name), String::new())
            } else {
                (
                    format!("not {} from the template", spec.name),
                    format!(
                        " To use {} instead, rename it to \"{}\" first.",
                        existing.name, spec.name
                    ),
                )
            };
            plan.warnings.push(format!(
                "{} ({}) is {reason}, so {} gets the number {new_num}.{hint}",
                existing.name, existing.account_number, spec.name
            ));
        }
        plan.create(idx, spec, new_num, Some(spec.number.to_string()));
    }

    /// An account of VAT on a tax-payable number must keep its name, so its sentence gives no advice to rename it.
    fn has_name_advice(&self, spec: &AccountSpec, existing: &ExistingAccountRow) -> bool {
        is_strict_line(self.preset, spec.number)
            && (!TAX_PAYABLE_NUMBERS.contains(&spec.number)
                || (!is_another_kind(existing, spec) && !self.used_by_vat.contains(&existing.id)))
    }

    fn has_no_account(&self, code: &TaxCodeSpec) -> bool {
        self.existing_tax_codes
            .iter()
            .all(|t| t.code != code.code || t.account_id.is_none())
    }

    fn links_a_new_account(&self, number: &str) -> bool {
        self.mappings
            .iter()
            .any(|m| m.account_number == number && mapped_account(self.existing_mappings, m).is_none())
            || self
                .preset_codes
                .iter()
                .any(|c| c.account_number == Some(number) && self.has_no_account(c))
    }

    /// The sentence for a line that gets no account also names the tax codes that stay without one.
    fn without_account(&self, spec: &AccountSpec, sentence: String) -> String {
        let codes: Vec<&str> = self
            .preset_codes
            .iter()
            .filter(|c| c.account_number == Some(spec.number) && self.has_no_account(c))
            .map(|c| c.code)
            .collect();
        if codes.is_empty() {
            sentence
        } else {
            format!("{sentence} Tax codes without an account: {}.", codes.join(", "))
        }
    }
}

/// The tax codes of the list that the business has without an account, each with the account of its line.
fn plan_tax_code_links(
    preset_codes: &[&'static TaxCodeSpec],
    existing_tax_codes: &[ExistingTaxCodeRow],
    specs: &[AccountSpec],
    resolved_spec_accounts: &HashMap<&'static str, PlannedAccountTarget>,
    existing_accounts: &[ExistingAccountRow],
) -> Vec<CoaPresetPlannedTaxCodeLink> {
    preset_codes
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
        .collect()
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

    let mut existing_accounts: Vec<ExistingAccountRow> = db::query!(
        "SELECT id, account_number, name, account_type, subtype, is_system, is_active, vat_classification,
                is_vat_exempt, bir_income_category, default_atc_code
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

    let existing_tax_codes: Vec<ExistingTaxCodeRow> = db::query!(
        "SELECT code, tax_type, is_active, account_id
         FROM tax_codes
         WHERE workspace_id = {workspace_id}
         ORDER BY code ASC"
    )
    .select_as()
    .await?;

    let mappings = preset_mappings(preset);

    let links = collect_links(&mappings, &existing_mappings, &existing_tax_codes, &existing_accounts);

    // Every line judges an account with the subtype that this plan gives it, so that applying the list again decides the
    // same.
    let (will_fill_subtype, fill_subtype_ids) = missing_subtypes(preset, &specs, &existing_accounts);
    for (id, subtype) in &fill_subtype_ids {
        if let Some(account) = existing_accounts.iter_mut().find(|a| a.id == *id) {
            account.subtype = Some(subtype.clone());
        }
    }
    let by_number: HashMap<&str, &ExistingAccountRow> = existing_accounts
        .iter()
        .map(|a| (a.account_number.as_str(), a))
        .collect();

    let preset_codes = preset_tax_codes(preset);
    let withheld_hint = if existing_accounts.iter().any(|a| {
        a.is_active
            && a.account_type == "asset"
            && normalize_subtype(a.subtype.as_deref()).as_deref() == Some("percentage_tax_withheld")
    }) {
        ""
    } else {
        PERCENTAGE_TAX_WITHHELD_HINT
    };
    let assigned = assign_accounts(preset, &specs, &links, &existing_accounts);
    let context = LineContext {
        preset,
        on_conflict,
        mappings: &mappings,
        preset_codes: &preset_codes,
        existing_mappings: &existing_mappings,
        existing_tax_codes: &existing_tax_codes,
        by_number: &by_number,
        assigned: &assigned,
        used_by_vat: &links.used_by_vat,
        withheld_hint,
    };
    let mut lines = LinePlan {
        // A new number must not be one that a later line of the list creates its account on.
        used_numbers: existing_accounts
            .iter()
            .map(|a| a.account_number.clone())
            .chain(specs.iter().map(|s| s.number.to_string()))
            .collect(),
        ..LinePlan::default()
    };
    for (idx, spec) in specs.iter().enumerate() {
        context.plan_line(idx, spec, &mut lines)?;
    }
    let LinePlan {
        will_create,
        will_reuse,
        conflicts,
        mut warnings,
        create_specs,
        resolved_spec_accounts,
        explained_numbers,
        linked_without_subtype,
        explained_subtypes,
        ..
    } = lines;

    for (account, line_name) in linked_without_subtype {
        if !explained_subtypes.contains(&account.id) {
            warnings.push(format!(
                "{} ({}) is not {line_name} from the template, so it gets no subtype. Choose its subtype if it is the same kind of account.",
                account.name, account.account_number
            ));
        }
    }

    let mut will_map = Vec::new();
    let mut keeps_existing_mappings = 0usize;
    if preset.is_without_vat() {
        keeps_existing_mappings += PHILIPPINES_TAX_MAPPINGS
            .iter()
            .filter(|m| {
                VAT_ACCOUNT_NUMBERS.contains(&m.account_number) && mapped_account(&existing_mappings, m).is_some()
            })
            .count();
    }
    let mut mappings_to_write = Vec::new();

    for &mapping in &mappings {
        if mapped_account(&existing_mappings, mapping).is_some() {
            keeps_existing_mappings += 1;
        } else if let Some(name) = other_use_of_cwt_account(mapping, &resolved_spec_accounts, &existing_accounts) {
            warnings.push(format!(
                "Cannot set mapping {}:{} because account {} ({name}) is not marked as creditable withholding tax",
                mapping.mapping_type, mapping.source_key, mapping.account_number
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

    for spec in specs.iter().filter(|s| !SALES_NUMBERS.contains(&s.number)) {
        let Some(PlannedAccountTarget::Existing(id)) = resolved_spec_accounts.get(spec.number) else {
            continue;
        };
        let keeps_label = |a: &&ExistingAccountRow| {
            a.id == *id
                && (a.account_number == spec.number || has_line_name(&a.name, spec.name))
                && spec.vat_classification.is_some()
                && a.vat_classification.is_some()
                && a.vat_classification.as_deref() != spec.vat_classification
        };
        if let Some(account) = existing_accounts.iter().find(keeps_label) {
            let sentence = vat_label_sentence(account);
            if !warnings.contains(&sentence) {
                warnings.push(sentence);
            }
        }
    }
    let is_exempt_sales_account = |account: &ExistingAccountRow| {
        matches!(
            resolved_spec_accounts.get(VAT_EXEMPT_SALES_NUMBER),
            Some(PlannedAccountTarget::Existing(id)) if *id == account.id
        )
    };
    for number in SALES_NUMBERS {
        let line = specs.iter().find(|s| s.number == number);
        let on_number = by_number
            .get(number)
            .copied()
            .filter(|a| a.is_active && a.account_type == "revenue");
        let on_another_number = match resolved_spec_accounts.get(number) {
            Some(PlannedAccountTarget::Existing(id)) => existing_accounts
                .iter()
                .find(|a| a.id == *id)
                .filter(|a| !SALES_NUMBERS.contains(&a.account_number.as_str()))
                .filter(|a| number == VAT_EXEMPT_SALES_NUMBER || !is_exempt_sales_account(a)),
            _ => None,
        };
        for account in on_number.into_iter().chain(on_another_number) {
            // An account that stays in the place of VAT-exempt sales holds ordinary sales.
            let stays = line.is_some_and(|line| keeps_exempt_sales_out(preset, account, line));
            let number = if stays { SERVICE_REVENUE_NUMBER } else { number };
            for sentence in label_sentences(preset, number, account) {
                if !warnings.contains(&sentence) {
                    warnings.push(sentence);
                }
            }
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
    let will_link_tax_codes = plan_tax_code_links(
        &preset_codes,
        &existing_tax_codes,
        &specs,
        &resolved_spec_accounts,
        &existing_accounts,
    );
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
    let mut first_linked_account = None;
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
        if linked > 0 && first_linked_account.is_none() {
            first_linked_account = account_id;
        }
    }

    if let Some(&first_account_id) = created_by_number
        .values()
        .next()
        .or_else(|| plan.fill_subtype_ids.first().map(|(id, _)| id))
        .or(first_linked_account.as_ref())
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
