//! What the law of a country asks for on paper, as data.

use laravel::numeric::Decimal;
use laravel::time::civil::Date;

pub enum PaperRule {
    /// A sale of this amount or more needs an invoice of its own. The smaller sales of a day without one get one invoice
    /// together, when together they reach it.
    OwnInvoiceFrom(i64),
}

pub struct ListedRule {
    /// The country of the business, as `workspaces.country_code` has it.
    pub country: &'static str,
    pub rule: PaperRule,
    /// The currency of the amount.
    pub currency: &'static str,
    /// The rule counts from this day on, until a later one of its country takes its place.
    pub first_day: Date,
    pub source: &'static str,
}

pub static PAPER_RULES: &[ListedRule] = &[ListedRule {
    country: "PH",
    rule: PaperRule::OwnInvoiceFrom(500),
    currency: "PHP",
    first_day: Date::constant(2024, 1, 22),
    source: "https://bir-cdn.bir.gov.ph/BIR/pdf/RMC%20No.%2077-2024.pdf",
}];

/// Whether the small sales of a day get one invoice together.
///
/// Decided: it looks at the total of the day, because a closing does not know which sales had an invoice already. The
/// price is that the line also shows on a day whose small sales alone stay below the amount.
///
/// Decided: a rule counts only for books in the currency of its amount, because step 1 converts nothing. The price is that
/// books in another currency get no line.
pub fn needs_one_invoice(country: Option<&str>, currency: &str, day: Date, sold: &Decimal) -> bool {
    let rules = PAPER_RULES
        .iter()
        .filter(|listed| country == Some(listed.country) && currency == listed.currency && listed.first_day <= day);
    rules
        .max_by_key(|listed| listed.first_day)
        .is_some_and(|listed| match listed.rule {
            PaperRule::OwnInvoiceFrom(amount) => *sold >= Decimal::from(amount),
        })
}

#[cfg(test)]
mod tests {
    use laravel::numeric::Decimal;
    use laravel::time::civil::date;

    use super::{PAPER_RULES, needs_one_invoice};

    #[test]
    fn a_day_gets_one_invoice_where_its_country_has_the_rule() {
        for (country, currency, day, sold, needs) in [
            (Some("PH"), "PHP", date(2027, 1, 18), 3_850, true),
            (Some("PH"), "USD", date(2027, 1, 18), 3_850, false),
            (Some("PH"), "PHP", date(2027, 1, 18), 500, true),
            (Some("PH"), "PHP", date(2027, 1, 18), 499, false),
            (Some("PH"), "PHP", date(2024, 1, 21), 3_850, false),
            (Some("SG"), "PHP", date(2027, 1, 18), 3_850, false),
            (None, "PHP", date(2027, 1, 18), 3_850, false),
        ] {
            let found = needs_one_invoice(country, currency, day, &Decimal::from(sold));
            assert_eq!(found, needs, "{country:?} {currency} {day} {sold}");
        }
        assert!(PAPER_RULES.iter().all(|listed| listed.source.starts_with("https://")));
    }
}
