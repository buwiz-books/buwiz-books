//! What "year" and "quarter" mean for a business: its year starts in `workspaces.fiscal_year_start_month`, and its
//! quarters are the four blocks of three months from there. Tax periods follow tax law, not this setting.
//!
//! `resources/js/lib/businessYear.ts` is the same rule for the screens. The tests of both read the same cases.

use laravel::db;
use laravel::str::Uuid;
use laravel::time::ToSpan;
use laravel::time::civil::Date;

/// First and last day of the business year that holds `date`. The year before is the one that holds the day before.
pub fn business_year(date: Date, start_month: i8) -> (Date, Date) {
    block(date, start_month, 12)
}

/// First and last day of the quarter that holds `date`.
pub fn business_quarter(date: Date, start_month: i8) -> (Date, Date) {
    block(date, start_month, 3)
}

fn block(date: Date, start_month: i8, months: i8) -> (Date, Date) {
    let elapsed = (date.month() - start_month).rem_euclid(months);
    let first = date.first_of_month().saturating_sub(elapsed.months());
    (first, first.saturating_add((months - 1).months()).last_of_month())
}

/// Names a period by its months, because countries name a year that starts in July differently.
/// Only a year that starts in January is a plain number.
pub fn period_label(from: Date, to: Date, start_month: i8) -> String {
    let same_year = from.year() == to.year();
    let same_month = same_year && from.month() == to.month();
    let whole_months = from.day() == 1 && to == to.last_of_month();
    if from == to {
        return from.strftime("%b %-d, %Y").to_string();
    }
    if whole_months && same_month {
        return from.strftime("%B %Y").to_string();
    }
    if whole_months && start_month == 1 && (from, to) == business_year(from, 1) {
        return from.strftime("%Y").to_string();
    }
    let (first, last) = match (whole_months, same_year) {
        (true, true) => ("%b", "%b %Y"),
        (true, false) => ("%b %Y", "%b %Y"),
        (false, true) if same_month => ("%b %-d", "%-d, %Y"),
        (false, true) => ("%b %-d", "%b %-d, %Y"),
        (false, false) => ("%b %-d, %Y", "%b %-d, %Y"),
    };
    format!("{} to {}", from.strftime(first), to.strftime(last))
}

/// The month in which the year of this workspace starts, 1 to 12.
pub async fn year_start_month(workspace_id: Uuid) -> laravel::Result<i8> {
    let month: i16 = db::query!("SELECT fiscal_year_start_month FROM workspaces WHERE id = {workspace_id}")
        .scalar()
        .await?
        .ok_or_else(|| laravel::Error::msg("Workspace not found"))?;
    Ok(i8::try_from(month)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Cases {
        periods: Vec<PeriodCase>,
        labels: Vec<LabelCase>,
    }

    #[derive(Deserialize)]
    struct PeriodCase {
        start_month: i8,
        date: Date,
        year: Period,
        last_year: Period,
        quarter: Period,
        last_quarter: Period,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Period {
        from: Date,
        to: Date,
        label: String,
    }

    #[derive(Deserialize)]
    struct LabelCase {
        start_month: i8,
        #[serde(flatten)]
        period: Period,
    }

    fn cases() -> Cases {
        serde_json::from_str(include_str!("../../resources/js/lib/businessYear.cases.json")).unwrap()
    }

    #[test]
    fn years_and_quarters_are_counted_from_the_start_month() {
        for case in cases().periods {
            let start = case.start_month;
            let named = |(from, to)| Period {
                from,
                to,
                label: period_label(from, to, start),
            };
            let year = business_year(case.date, start);
            let quarter = business_quarter(case.date, start);
            let on = format!("{} from month {start}", case.date);
            assert_eq!(
                named(business_year(year.0.yesterday().unwrap(), start)),
                case.last_year,
                "{on}"
            );
            assert_eq!(named(year), case.year, "{on}");
            assert_eq!(
                named(business_quarter(quarter.0.yesterday().unwrap(), start)),
                case.last_quarter,
                "{on}"
            );
            assert_eq!(named(quarter), case.quarter, "{on}");
        }
    }

    #[test]
    fn a_label_shows_the_months_and_only_as_many_days_and_years_as_needed() {
        for LabelCase { start_month, period } in cases().labels {
            assert_eq!(period_label(period.from, period.to, start_month), period.label);
        }
    }
}
