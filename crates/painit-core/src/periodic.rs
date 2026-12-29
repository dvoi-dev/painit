//! Daily, weekly and monthly periodic notes, and the calendar month grid.
//!
//! The module is clock-free: callers pass the date in, so every path and every
//! grid is a fixed value in tests. Paths follow the configured moment format
//! and folder, and a format token the template engine cannot render is refused
//! instead of guessing a file name.

use jiff::Span;
use jiff::civil::Date;

use crate::note::NotePath;
use crate::settings::{DailyNotesConfig, Period};
use crate::templates::{Stamp, UnsupportedTokens, try_format};

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A periodic note path could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PeriodicNoteError {
    /// The configured format names a token that would be written wrongly.
    #[error(transparent)]
    Format(#[from] UnsupportedTokens),
    /// The configured folder and format do not make a valid vault path.
    #[error("Invalid periodic note path: {0}")]
    Path(String),
}

/// Returns the vault path of the note for `period` at `at`.
///
/// # Errors
///
/// Returns [`PeriodicNoteError::Format`] when the format has a token this
/// cannot render, and [`PeriodicNoteError::Path`] when the result is not a
/// valid vault path.
pub fn note_path(
    config: &DailyNotesConfig,
    period: Period,
    at: &Stamp,
) -> Result<NotePath, PeriodicNoteError> {
    let name = try_format(config.periodic_format(period), at)?;
    let folder = config.periodic_folder(period).trim_matches('/');
    let candidate = if folder.is_empty() {
        format!("{name}.md")
    } else {
        format!("{folder}/{name}.md")
    };
    NotePath::parse(&candidate).map_err(|error| PeriodicNoteError::Path(error.to_string()))
}

/// Builds the template stamp for a civil date at `offset_seconds` east of UTC.
///
/// The time of day is midnight, so a periodic note path stays stable for the
/// whole day even when its format contains time tokens.
#[must_use]
pub fn stamp_for_date(date: Date, offset_seconds: i32) -> Stamp {
    Stamp {
        year: i64::from(date.year()),
        month: u32::try_from(date.month()).unwrap_or_default(),
        day: u32::try_from(date.day()).unwrap_or_default(),
        hour: 0,
        minute: 0,
        second: 0,
        offset_seconds,
    }
}

/// Moves `date` by `steps` periods, keeping the day of month where it fits.
///
/// Weekly steps count ISO weeks (seven days). Monthly steps clamp the day to
/// the target month's length, so 31 January plus one month is 28 February.
#[must_use]
pub fn shift_date(date: Date, period: Period, steps: i64) -> Option<Date> {
    match period {
        Period::Daily => add_days(date, steps),
        Period::Weekly => add_days(date, steps.checked_mul(7)?),
        Period::Monthly => add_months(date, steps),
    }
}

/// The first day of the month `date` falls in.
#[must_use]
pub fn month_start(date: Date) -> Date {
    Date::new(date.year(), date.month(), 1).unwrap_or(date)
}

/// The English month name for a 1-12 month number.
#[must_use]
pub fn month_name(month: i8) -> &'static str {
    usize::try_from(month)
        .ok()
        .and_then(|month| month.checked_sub(1))
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or_default()
}

/// One day cell in a calendar month grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarCell {
    /// The civil date this cell stands for.
    pub date: Date,
    /// Whether the date belongs to the grid's own month.
    pub in_month: bool,
}

/// A month laid out in Monday-first weeks, including the days before and after
/// the month needed to fill complete rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthGrid {
    /// Calendar year of the displayed month.
    pub year: i16,
    /// Month of the displayed month, 1-12.
    pub month: i8,
    /// Complete weeks, each with seven cells from Monday to Sunday.
    pub weeks: Vec<Vec<CalendarCell>>,
}

/// Lays out the month `year`-`month` in Monday-first weeks.
#[must_use]
pub fn month_grid(year: i16, month: i8) -> Option<MonthGrid> {
    let first = Date::new(year, month, 1).ok()?;
    let leading = i64::from(first.weekday().to_monday_zero_offset());
    let start = add_days(first, -leading)?;
    let days = i64::from(days_in_month(year, month)?);
    let cells = leading
        .checked_add(days)?
        .checked_add(6)?
        .checked_div(7)?
        .checked_mul(7)?;
    let weeks = usize::try_from(cells / 7).ok()?;
    let mut rows = Vec::with_capacity(weeks);
    for week in 0..weeks {
        let mut row = Vec::with_capacity(7);
        for column in 0..7 {
            let offset = i64::try_from(week.checked_mul(7)?.checked_add(column)?).ok()?;
            let date = add_days(start, offset)?;
            row.push(CalendarCell {
                date,
                in_month: date.year() == year && date.month() == month,
            });
        }
        rows.push(row);
    }
    Some(MonthGrid {
        year,
        month,
        weeks: rows,
    })
}

fn add_days(date: Date, days: i64) -> Option<Date> {
    let span = Span::new().try_days(days).ok()?;
    date.checked_add(span).ok()
}

fn add_months(date: Date, months: i64) -> Option<Date> {
    let total = i64::from(date.year())
        .checked_mul(12)?
        .checked_add(i64::from(date.month()) - 1)?
        .checked_add(months)?;
    let year = i16::try_from(total.div_euclid(12)).ok()?;
    let month = i8::try_from(total.rem_euclid(12) + 1).ok()?;
    let day = date.day().min(days_in_month(year, month)?);
    Date::new(year, month, day).ok()
}

fn days_in_month(year: i16, month: i8) -> Option<i8> {
    let first = Date::new(year, month, 1).ok()?;
    let next = if month == 12 {
        Date::new(year.checked_add(1)?, 1, 1).ok()?
    } else {
        Date::new(year, month + 1, 1).ok()?
    };
    let days = next.duration_since(first).as_secs() / 86_400;
    i8::try_from(days).ok()
}

#[cfg(test)]
mod tests {
    use super::{
        PeriodicNoteError, month_grid, month_name, month_start, note_path, shift_date,
        stamp_for_date,
    };
    use crate::settings::{DailyNotesConfig, Period, PeriodicNoteConfig};

    fn date(year: i16, month: i8, day: i8) -> jiff::civil::Date {
        jiff::civil::Date::new(year, month, day).expect("valid test date")
    }

    #[test]
    fn default_paths_use_each_periods_observed_format() {
        let config = DailyNotesConfig::default();
        let at = stamp_for_date(date(2026, 12, 29), 0);
        assert_eq!(
            note_path(&config, Period::Daily, &at)
                .expect("daily path")
                .as_str(),
            "2026-12-29.md"
        );
        assert_eq!(
            note_path(&config, Period::Weekly, &at)
                .expect("weekly path")
                .as_str(),
            "2027-W01.md"
        );
        assert_eq!(
            note_path(&config, Period::Monthly, &at)
                .expect("monthly path")
                .as_str(),
            "2026-12.md"
        );
    }

    #[test]
    fn configured_formats_folders_and_templates_are_used_per_period() {
        let config = DailyNotesConfig {
            format: Some("YYYY/MM/DD".to_owned()),
            folder: Some("Journal".to_owned()),
            template: Some("Templates/Daily.md".to_owned()),
            weekly: Some(PeriodicNoteConfig {
                format: Some("GGGG-[W]WW".to_owned()),
                folder: Some("Journal/Weeks".to_owned()),
                template: Some("Templates/Week.md".to_owned()),
                ..PeriodicNoteConfig::default()
            }),
            monthly: Some(PeriodicNoteConfig {
                format: None,
                folder: Some("/Journal/Months/".to_owned()),
                template: None,
                ..PeriodicNoteConfig::default()
            }),
            ..DailyNotesConfig::default()
        };
        let at = stamp_for_date(date(2026, 12, 29), 0);
        assert_eq!(
            note_path(&config, Period::Daily, &at)
                .expect("daily path")
                .as_str(),
            "Journal/2026/12/29.md"
        );
        assert_eq!(
            note_path(&config, Period::Weekly, &at)
                .expect("weekly path")
                .as_str(),
            "Journal/Weeks/2026-W53.md"
        );
        assert_eq!(
            note_path(&config, Period::Monthly, &at)
                .expect("monthly path")
                .as_str(),
            "Journal/Months/2026-12.md"
        );
        assert_eq!(
            config.periodic_template(Period::Weekly),
            "Templates/Week.md"
        );
        assert_eq!(config.periodic_template(Period::Monthly), "");
    }

    #[test]
    fn unsupported_tokens_are_refused_for_every_period() {
        let config = DailyNotesConfig {
            weekly: Some(PeriodicNoteConfig {
                format: Some("LLLL".to_owned()),
                ..PeriodicNoteConfig::default()
            }),
            ..DailyNotesConfig::default()
        };
        let at = stamp_for_date(date(2026, 12, 29), 0);
        assert_eq!(
            note_path(&config, Period::Weekly, &at),
            Err(PeriodicNoteError::Format(
                crate::templates::UnsupportedTokens(vec!["LLLL".to_owned()])
            ))
        );
    }

    #[test]
    fn shifting_dates_handles_weeks_and_month_ends() {
        assert_eq!(
            shift_date(date(2026, 12, 29), Period::Daily, -1),
            Some(date(2026, 12, 28))
        );
        assert_eq!(
            shift_date(date(2026, 12, 29), Period::Weekly, 1),
            Some(date(2027, 1, 5))
        );
        assert_eq!(
            shift_date(date(2026, 1, 31), Period::Monthly, 1),
            Some(date(2026, 2, 28))
        );
        assert_eq!(
            shift_date(date(2024, 1, 31), Period::Monthly, 1),
            Some(date(2024, 2, 29))
        );
        assert_eq!(
            shift_date(date(2026, 3, 31), Period::Monthly, -1),
            Some(date(2026, 2, 28))
        );
        assert_eq!(
            shift_date(date(2026, 12, 15), Period::Monthly, 1),
            Some(date(2027, 1, 15))
        );
    }

    #[test]
    fn month_grid_starts_on_monday_and_pads_to_complete_weeks() {
        let grid = month_grid(2026, 2).expect("February grid");
        assert_eq!(grid.weeks.len(), 5);
        let first = grid.weeks.first().and_then(|week| week.first()).copied();
        assert_eq!(
            first,
            Some(super::CalendarCell {
                date: date(2026, 1, 26),
                in_month: false,
            })
        );
        let last = grid.weeks.last().and_then(|week| week.last()).copied();
        assert_eq!(
            last,
            Some(super::CalendarCell {
                date: date(2026, 3, 1),
                in_month: false,
            })
        );
        let in_month = grid
            .weeks
            .iter()
            .flatten()
            .filter(|cell| cell.in_month)
            .count();
        assert_eq!(in_month, 28);
    }

    #[test]
    fn leap_year_february_fits_five_weeks_and_month_names_match() {
        let grid = month_grid(2024, 2).expect("leap February grid");
        assert_eq!(grid.weeks.len(), 5);
        assert_eq!(
            grid.weeks
                .iter()
                .flatten()
                .filter(|cell| cell.in_month)
                .count(),
            29
        );
        assert_eq!(month_name(1), "January");
        assert_eq!(month_name(12), "December");
        assert_eq!(month_name(13), "");
        assert_eq!(month_start(date(2026, 12, 29)), date(2026, 12, 1));
    }
}
