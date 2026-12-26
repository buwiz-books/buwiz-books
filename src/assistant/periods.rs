use laravel::time::ToSpan;
use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::accounting::{business_quarter, business_year, date_in_timezone};
use crate::models::Workspace;

pub const MAX_DAYS: i32 = 366;
pub const MAX_RANGES: usize = 4;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub from: Date,
    pub to: Date,
}

impl From<(Date, Date)> for Range {
    fn from((from, to): (Date, Date)) -> Self {
        Self { from, to }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Period {
    Month { year: i16, month: i8 },
    Quarter { year: i16, quarter: i8 },
    Date { date: Date },
    Ranges { ranges: Vec<Range> },
    ThisMonth {},
    ThisQuarter {},
}

#[derive(Clone, Copy, Serialize)]
pub struct Calendar {
    pub today: Date,
    pub fiscal_start: i8,
}

impl Calendar {
    pub fn for_workspace(workspace: &Workspace) -> Self {
        Self {
            today: date_in_timezone(laravel::now().timestamp(), &workspace.timezone),
            fiscal_start: workspace.year_start_month(),
        }
    }

    /// The business year that holds `date`.
    pub fn year(&self, date: Date) -> Range {
        business_year(date, self.fiscal_start).into()
    }

    /// The quarter of the business year that holds `date`.
    pub fn quarter(&self, date: Date) -> Range {
        business_quarter(date, self.fiscal_start).into()
    }

    /// The business year that starts in the calendar year `year`. A year number always means this one.
    pub fn year_from(&self, year: i16) -> Option<Range> {
        Some(self.year(Date::new(year, self.fiscal_start, 1).ok()?))
    }
}

impl Period {
    pub fn resolve(&self, calendar: Calendar) -> Option<Vec<Range>> {
        let today = calendar.today;
        let ranges = match *self {
            Self::Month { year, month } => {
                let from = Date::new(year, month, 1).ok()?;
                vec![Range {
                    from,
                    to: from.last_of_month(),
                }]
            }
            Self::Quarter { year, quarter } => {
                if !(1..=4).contains(&quarter) {
                    return None;
                }
                let first_day = calendar.year_from(year)?.from;
                vec![calendar.quarter(first_day.checked_add(((quarter - 1) * 3).months()).ok()?)]
            }
            Self::ThisMonth {} => vec![Range {
                from: today.first_of_month(),
                to: today,
            }],
            Self::ThisQuarter {} => vec![Range {
                from: calendar.quarter(today).from,
                to: today,
            }],
            Self::Date { date } => vec![Range { from: date, to: date }],
            Self::Ranges { ref ranges } => {
                if ranges.is_empty() || ranges.len() > MAX_RANGES {
                    return None;
                }
                ranges.clone()
            }
        };
        valid_ranges(&ranges).then_some(ranges)
    }
}

pub fn valid_ranges(ranges: &[Range]) -> bool {
    let mut days = 0;
    !ranges.is_empty()
        && ranges.len() <= MAX_RANGES
        && ranges.iter().enumerate().all(|(i, r)| {
            if r.from.year() < 1000
                || r.from > r.to
                || ranges[..i].iter().any(|other| r.from <= other.to && other.from <= r.to)
            {
                return false;
            }
            let Ok(span) = r.from.until(r.to) else { return false };
            days += span.get_days() + 1;
            days <= MAX_DAYS
        })
}

fn shift_month_start(year: i16, month: i8, delta_months: i32) -> Option<Date> {
    let total = i32::from(year) * 12 + i32::from(month - 1) + delta_months;
    let new_year = i16::try_from(total.div_euclid(12)).ok()?;
    let new_month = i8::try_from(total.rem_euclid(12) + 1).ok()?;
    Date::new(new_year, new_month, 1).ok()
}

/// Computes the comparable prior period for a verified inclusive date range:
/// - Full calendar month -> previous full calendar month
/// - Month-to-date window (day 1..=D within one month) -> day 1..=min(D, prev_last) of previous month
/// - Full 3-month quarter (day 1..=last_of_month spanning 3 months) -> previous 3-month quarter
/// - Any other range of N days -> immediately preceding N-day range
pub fn prior_range(range: Range) -> Option<Range> {
    if !valid_ranges(&[range]) {
        return None;
    }
    let prior = if range.from == range.from.first_of_month() && range.to == range.from.last_of_month() {
        let from = shift_month_start(range.from.year(), range.from.month(), -1)?;
        Range {
            from,
            to: from.last_of_month(),
        }
    } else if range.from.day() == 1 && range.from.year() == range.to.year() && range.from.month() == range.to.month() {
        let from = shift_month_start(range.from.year(), range.from.month(), -1)?;
        let day = range.to.day().min(from.last_of_month().day());
        let to = Date::new(from.year(), from.month(), day).ok()?;
        Range { from, to }
    } else if range.from.day() == 1 && range.to == range.to.last_of_month() {
        let months = (i32::from(range.to.year()) - i32::from(range.from.year())) * 12
            + (i32::from(range.to.month()) - i32::from(range.from.month()))
            + 1;
        let from = shift_month_start(range.from.year(), range.from.month(), -months)?;
        let end_month = shift_month_start(range.from.year(), range.from.month(), -1)?;
        Range {
            from,
            to: end_month.last_of_month(),
        }
    } else {
        let span = range.from.until(range.to).ok()?.get_days() + 1;
        let to = range.from.checked_sub(1.days()).ok()?;
        let from = range.from.checked_sub(span.days()).ok()?;
        Range { from, to }
    };
    valid_ranges(&[prior]).then_some(prior)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(from: &str, to: &str) -> Range {
        Range {
            from: from.parse().unwrap(),
            to: to.parse().unwrap(),
        }
    }

    #[test]
    fn leap_month_and_fiscal_year_rollover() {
        let cal = Calendar {
            today: "2024-01-14".parse().unwrap(),
            fiscal_start: 11,
        };
        assert_eq!(
            Period::Month { year: 2024, month: 2 }.resolve(cal),
            Some(vec![range("2024-02-01", "2024-02-29")])
        );
        assert_eq!(
            Period::Quarter { year: 2023, quarter: 1 }.resolve(cal),
            Some(vec![range("2023-11-01", "2024-01-31")])
        );
        assert_eq!(
            Period::ThisQuarter {}.resolve(cal),
            Some(vec![range("2023-11-01", "2024-01-14")])
        );
        assert_eq!(
            Period::ThisMonth {}.resolve(cal),
            Some(vec![range("2024-01-01", "2024-01-14")])
        );
        assert!(
            Period::Quarter {
                year: i16::MAX,
                quarter: 4
            }
            .resolve(cal)
            .is_none()
        );
        assert!(Period::Quarter { year: 2025, quarter: 5 }.resolve(cal).is_none());
        assert!(Period::Month { year: 2025, month: 13 }.resolve(cal).is_none());
    }

    #[test]
    fn date_pairs_are_inclusive_disjoint_and_bounded_across_the_list() {
        let year = range("2024-01-01", "2024-12-31");
        let day = range("2025-01-01", "2025-01-01");
        assert!(valid_ranges(&[year]));
        assert!(!valid_ranges(&[day, year]));
        assert!(!valid_ranges(&[day, day]));
        assert!(!valid_ranges(&[year, range("2023-12-30", "2024-01-01")]));
        assert!(valid_ranges(&[day, range("2024-01-02", "2024-12-31")]));
        assert!(!valid_ranges(&[range("2024-01-02", "2024-01-01")]));
        assert!(!valid_ranges(&[]));
        let pairs: Vec<_> = (1..=5)
            .map(|n| {
                let date = Date::new(2026, 1, n).unwrap();
                Range { from: date, to: date }
            })
            .collect();
        assert!(valid_ranges(&pairs[..4]));
        assert!(!valid_ranges(&pairs));
    }

    #[test]
    fn prior_range_covers_full_month_mtd_quarter_and_custom_windows() {
        assert_eq!(
            prior_range(range("2026-12-01", "2026-12-31")),
            Some(range("2026-11-01", "2026-11-30"))
        );
        assert_eq!(
            prior_range(range("2026-12-01", "2026-12-14")),
            Some(range("2026-11-01", "2026-11-14"))
        );
        assert_eq!(
            prior_range(range("2026-03-01", "2026-03-30")),
            Some(range("2026-02-01", "2026-02-28"))
        );
        assert_eq!(
            prior_range(range("2026-10-01", "2026-12-31")),
            Some(range("2026-07-01", "2026-09-30"))
        );
        assert_eq!(
            prior_range(range("2026-12-05", "2026-12-14")),
            Some(range("2026-11-25", "2026-12-04"))
        );
    }
}
