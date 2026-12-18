use laravel::time::civil::Date;
use serde::{Deserialize, Serialize};

use crate::accounting::date_in_timezone;
use crate::models::Workspace;

pub const MAX_DAYS: i32 = 366;
pub const MAX_RANGES: usize = 4;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub from: Date,
    pub to: Date,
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
            fiscal_start: workspace.fiscal_year_start_month as i8,
        }
    }

    pub fn fiscal_year(&self) -> i16 {
        self.today.year() - i16::from(self.today.month() < self.fiscal_start)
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
                // Fiscal years are identified by the year in which they start.
                let offset = calendar.fiscal_start - 1 + (quarter - 1) * 3;
                let start = |n: i8| Date::new(year.checked_add(i16::from(n / 12))?, n % 12 + 1, 1).ok();
                vec![Range {
                    from: start(offset)?,
                    to: start(offset + 2)?.last_of_month(),
                }]
            }
            Self::ThisMonth {} => vec![Range {
                from: today.first_of_month(),
                to: today,
            }],
            Self::ThisQuarter {} => {
                let quarter = (today.month() - calendar.fiscal_start).rem_euclid(12) / 3 + 1;
                let mut ranges = Self::Quarter {
                    year: calendar.fiscal_year(),
                    quarter,
                }
                .resolve(calendar)?;
                ranges[0].to = today;
                ranges
            }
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
}
