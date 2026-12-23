//! The tax summary in the form that Buwiz Forms reads (`UniversalTaxPayload` in its `bir-core` crate).
//! `tests/fixtures/universal_tax_payload.json` is a test in both repositories.

use std::collections::BTreeMap;

use laravel::numeric::Decimal;
use laravel::time::civil::Date;
use serde::Serialize;
use serde_json::Number;

use crate::accounting::reports::TaxIncomeSource;
use crate::accounting::{PHILIPPINES, TaxSummaryReport};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum FormsIncomeCategory {
    ProfessionalServices,
    BusinessNonVat,
    BusinessVat,
    PassiveIncome,
    CapitalGains,
    Other(String),
}

impl FormsIncomeCategory {
    /// The table is in `docs/buwiz-forms-export.md`. A category that does not say whether the seller is registered for
    /// VAT keeps its Books name, because Forms chooses returns from these categories.
    fn from_labels(income_category: &str, vat_classification: &str) -> Self {
        match (income_category, vat_classification) {
            ("professional_and_service_fees", _) => Self::ProfessionalServices,
            (
                "sales_of_goods_and_services" | "gross_sales_goods" | "gross_receipts_services" | "rental_income",
                "vatable" | "zero_rated",
            ) => Self::BusinessVat,
            (
                "sales_of_goods_and_services" | "gross_sales_goods" | "gross_receipts_services" | "rental_income",
                "non_vat",
            ) => Self::BusinessNonVat,
            ("income_under_final_tax", _) => Self::PassiveIncome,
            ("capital_gains", _) => Self::CapitalGains,
            (other, _) => Self::Other(other.to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FormsIncomeSource {
    pub category: FormsIncomeCategory,
    pub gross_amount: Number,
    pub is_vat_exempt: bool,
    pub atc_code_override: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FormsPayload {
    pub tin: String,
    pub target_form: Option<String>,
    pub period_start: Date,
    pub period_end: Date,
    pub is_amended: bool,
    pub income_sources: Vec<FormsIncomeSource>,
    pub creditable_withholdings: Number,
    pub previous_tax_paid: Number,
    pub metadata: BTreeMap<&'static str, String>,
}

/// Why Forms could not use the export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportProblem {
    pub code: &'static str,
    pub message: String,
}

fn problem(code: &'static str, message: impl Into<String>) -> ExportProblem {
    ExportProblem {
        code,
        message: message.into(),
    }
}

/// The TIN with its branch code in 5 digits, as the BIR writes it now. Older ones have 3 or 4.
pub fn full_tin(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| !matches!(c, '-' | ' ')).collect();
    ((12..=14).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{}{:0>5}", &digits[..9], &digits[9..]))
}

impl FormsPayload {
    pub fn from_summary(report: &TaxSummaryReport) -> Result<Self, Vec<ExportProblem>> {
        let zero = Decimal::from(0);
        let mut problems = Vec::new();
        if report.country_code.as_deref() != Some(PHILIPPINES) {
            problems.push(problem(
                "country",
                "Buwiz Forms is only for a business in the Philippines. Check the country in Workspace Settings.",
            ));
        }
        let tin = report.tin.as_deref().and_then(full_tin);
        if tin.is_none() {
            problems.push(problem(
                "tin",
                "Add the TIN of the business, with its branch code, in Workspace Settings.",
            ));
        }
        if report.currency_code != "PHP" {
            problems.push(problem(
                "currency",
                format!(
                    "Buwiz Forms reads amounts in PHP. This workspace keeps its books in {}.",
                    report.currency_code
                ),
            ));
        }
        if !report.unlabelled_income.is_empty() {
            problems.push(problem(
                "unlabelled_income",
                "Some income accounts have no tax labels. Label them in Books, then export again.",
            ));
        }
        let (start, end) = (report.period_start, report.period_end);
        let next_year = (start.year() + 1, start.month(), start.day());
        if end < start || (end.year(), end.month(), end.day()) >= next_year {
            problems.push(problem("period", "Choose a period of 12 months or less."));
        }
        if report
            .income_sources
            .iter()
            .any(|source| source.gross_amount.round(2) < zero)
        {
            problems.push(problem(
                "negative_income",
                "One kind of income is below zero for this period. Buwiz Forms reads only amounts of zero or more.",
            ));
        }
        if report.percentage_tax_withheld.round(2) < zero {
            problems.push(problem(
                "negative_withholding",
                "The percentage tax withheld is below zero for this period. Buwiz Forms reads only amounts of zero or more.",
            ));
        }
        if report.income_sources.iter().any(|source| {
            atc(source).as_deref() == Some("PT010")
                && (source.is_vat_exempt
                    || source.vat_classification != "non_vat"
                    || matches!(
                        source.bir_income_category.as_str(),
                        "income_under_final_tax" | "capital_gains" | "exempt_sales" | "exempt_income"
                    ))
        }) {
            problems.push(problem(
                // PT010 is the 3% tax of a seller who is not registered for VAT (Tax Code, section 116).
                "percentage_tax_code",
                "PT010 is only for Non-VAT sales. It cannot be on income that is exempt, under final tax or a capital gain. Change the labels or remove the code on the income account.",
            ));
        }
        let Some(tin) = tin.filter(|_| problems.is_empty()) else {
            return Err(problems);
        };

        let text = |amount: &Decimal| amount.round(2).to_string();
        Ok(Self {
            tin,
            target_form: None,
            period_start: start,
            period_end: end,
            is_amended: false,
            income_sources: report
                .income_sources
                .iter()
                .map(|source| FormsIncomeSource {
                    category: FormsIncomeCategory::from_labels(&source.bir_income_category, &source.vat_classification),
                    gross_amount: centavos(&source.gross_amount),
                    is_vat_exempt: source.is_vat_exempt || source.vat_classification == "vat_exempt",
                    atc_code_override: atc(source),
                })
                .collect(),
            // Forms takes this amount from the percentage tax on Form 2551Q, so income tax withheld must not be in it.
            creditable_withholdings: centavos(&report.percentage_tax_withheld),
            previous_tax_paid: centavos(&zero),
            metadata: BTreeMap::from([
                ("source", "buwiz-books".to_string()),
                ("output_vat_total", text(&report.output_vat_total)),
                ("input_vat_total", text(&report.input_vat_total)),
                ("net_vat_payable", text(&report.net_vat_payable)),
                ("ewt_payable_total", text(&report.ewt_payable_total)),
                ("creditable_income_tax_withheld", text(&report.creditable_withholdings)),
            ]),
        })
    }
}

/// The code as the BIR writes it. Users type it by hand.
fn atc(source: &TaxIncomeSource) -> Option<String> {
    let code = source.atc_code.as_deref()?.trim().to_uppercase();
    (!code.is_empty()).then_some(code)
}

/// Forms reads JSON numbers with at most two decimal places.
fn centavos(amount: &Decimal) -> Number {
    amount
        .round(2)
        .to_string()
        .parse()
        .expect("a rounded decimal is a valid number")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_labels_that_say_the_vat_status_choose_a_business_category() {
        let other = |name: &str| FormsIncomeCategory::Other(name.into());
        for (category, vat, expected) in [
            (
                "sales_of_goods_and_services",
                "vatable",
                FormsIncomeCategory::BusinessVat,
            ),
            ("gross_sales_goods", "zero_rated", FormsIncomeCategory::BusinessVat),
            (
                "gross_receipts_services",
                "non_vat",
                FormsIncomeCategory::BusinessNonVat,
            ),
            (
                "sales_of_goods_and_services",
                "vat_exempt",
                other("sales_of_goods_and_services"),
            ),
            (
                "professional_and_service_fees",
                "vatable",
                FormsIncomeCategory::ProfessionalServices,
            ),
            ("rental_income", "vatable", FormsIncomeCategory::BusinessVat),
            ("rental_income", "non_vat", FormsIncomeCategory::BusinessNonVat),
            ("income_under_final_tax", "non_vat", FormsIncomeCategory::PassiveIncome),
            ("capital_gains", "non_vat", FormsIncomeCategory::CapitalGains),
            ("exempt_sales", "vat_exempt", other("exempt_sales")),
            ("other_taxable_income", "non_vat", other("other_taxable_income")),
        ] {
            assert_eq!(
                FormsIncomeCategory::from_labels(category, vat),
                expected,
                "{category} {vat}"
            );
        }
    }

    #[test]
    fn a_tin_needs_its_branch_code() {
        assert_eq!(full_tin("123-456-789-000").as_deref(), Some("12345678900000"));
        assert_eq!(full_tin("123-456-789-012").as_deref(), Some("12345678900012"));
        assert_eq!(full_tin("123 456 789 0000").as_deref(), Some("12345678900000"));
        assert_eq!(full_tin("123-456-789-00012").as_deref(), Some("12345678900012"));
        for raw in ["", "123-456-789", "123-456-789-000000", "123-456-789-00A"] {
            assert_eq!(full_tin(raw), None, "{raw}");
        }
    }

    #[test]
    fn amounts_have_at_most_two_decimal_places() {
        for (raw, expected) in [
            ("1000.50000000", "1000.5"),
            ("0.12600000", "0.13"),
            ("0", "0.0"),
            ("-0.004", "0.0"),
        ] {
            assert_eq!(centavos(&raw.parse().expect("decimal")).to_string(), expected);
        }
    }
}
