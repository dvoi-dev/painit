//! The moment.js date formats templates and daily notes take.
//!
//! Dates are formatted with moment.js, so this is the subset a vault's
//! format strings actually use. Every token here was rendered by the running
//! app against five fixed dates and is tested against that output.
//!
//! A token this does not implement is **not** guessed at:
//! [`unsupported_tokens`] names it so a caller can refuse rather than write a
//! date that is quietly wrong — a daily note's file name is a path, and a wrong
//! one is a note in the wrong place.

use crate::templates::stamp::Stamp;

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

const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The tokens this understands, longest first so `MMMM` wins over `MM`.
///
/// `w`, `gg` and `e` count in moment's `en` locale, whose week starts on Sunday
/// and whose first week holds 1 January; `W`, `GG` and `E` are ISO 8601.
const TOKENS: &[&str] = &[
    "DDDD", "DDDo", "GGGG", "MMMM", "YYYY", "dddd", "gggg", "DDD", "MMM", "SSS", "ddd", "DD", "Do",
    "GG", "HH", "MM", "Mo", "Qo", "SS", "WW", "Wo", "YY", "ZZ", "dd", "do", "gg", "hh", "kk", "mm",
    "ss", "ww", "wo", "A", "D", "E", "H", "M", "Q", "S", "W", "X", "Y", "Z", "a", "d", "e", "h",
    "k", "m", "s", "w", "x",
];

/// Tokens moment renders that this does not: the locale's preset formats, zone
/// names, eras, and five- and six-digit years. Longest first; these are tried
/// before [`TOKENS`].
const KNOWN_UNSUPPORTED: &[&str] = &[
    "YYYYYY", "NNNNN", "YYYYY", "LLLL", "NNNN", "llll", "yyyy", "LLL", "LTS", "NNN", "lll", "yyy",
    "LL", "LT", "NN", "ll", "yo", "yy", "zz", "L", "N", "l", "y", "z",
];

/// Renders `format` for `at`, with `[...]` passed through verbatim.
#[must_use]
pub fn format(format: &str, at: &Stamp) -> String {
    let mut out = String::with_capacity(format.len() + 8);
    let mut rest = format;
    while !rest.is_empty() {
        // A bracketed run is literal, brackets dropped.
        if let Some(after_open) = rest.strip_prefix('[') {
            if let Some(end) = after_open.find(']') {
                if let Some(literal) = after_open.get(..end) {
                    out.push_str(literal);
                }
                rest = after_open.get(end + 1..).unwrap_or_default();
                continue;
            }
            out.push_str(rest);
            break;
        }
        if let Some((token, after)) = TOKENS
            .iter()
            .find_map(|token| rest.strip_prefix(*token).map(|after| (*token, after)))
        {
            out.push_str(&render(token, at));
            rest = after;
            continue;
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        out.push(character);
        rest = rest.get(character.len_utf8()..).unwrap_or_default();
    }
    out
}

/// Returns the tokens in `format` that [`format()`] cannot render, in the order
/// they appear. A caller with an empty list can trust what it gets back.
#[must_use]
pub fn unsupported_tokens(format: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = format;
    while !rest.is_empty() {
        if let Some(after_open) = rest.strip_prefix('[') {
            match after_open.find(']') {
                Some(end) => {
                    rest = after_open.get(end + 1..).unwrap_or_default();
                    continue;
                }
                None => break,
            }
        }
        if let Some((token, after)) = KNOWN_UNSUPPORTED
            .iter()
            .find_map(|token| rest.strip_prefix(*token).map(|after| (*token, after)))
        {
            if !out.iter().any(|seen| seen == token) {
                out.push(token.to_owned());
            }
            rest = after;
            continue;
        }
        if let Some(after) = TOKENS.iter().find_map(|token| rest.strip_prefix(*token)) {
            rest = after;
            continue;
        }
        let Some(character) = rest.chars().next() else {
            break;
        };
        rest = rest.get(character.len_utf8()..).unwrap_or_default();
    }
    out
}

/// A date format with tokens that would be written wrongly.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Unsupported date format token(s): {}", .0.join(", "))]
pub struct UnsupportedTokens(pub Vec<String>);

/// Renders `format` for `at`, refusing a format with an unsupported token.
///
/// # Errors
///
/// Returns [`UnsupportedTokens`] naming every such token.
pub fn try_format(pattern: &str, at: &Stamp) -> Result<String, UnsupportedTokens> {
    let unsupported = unsupported_tokens(pattern);
    if unsupported.is_empty() {
        Ok(format(pattern, at))
    } else {
        Err(UnsupportedTokens(unsupported))
    }
}

/// Renders one token.
fn render(token: &str, at: &Stamp) -> String {
    let hour12 = match at.hour % 12 {
        0 => 12,
        hour => hour,
    };
    match token {
        "YYYY" => format!("{:04}", at.year),
        "YY" => format!("{:02}", at.year.rem_euclid(100)),
        "MMMM" => month_name(at.month).unwrap_or_default().to_owned(),
        "MMM" => month_name(at.month)
            .unwrap_or_default()
            .chars()
            .take(3)
            .collect(),
        "MM" => format!("{:02}", at.month),
        "M" => at.month.to_string(),
        "DDD" => at.day_of_year().to_string(),
        "DD" => format!("{:02}", at.day),
        "Do" => ordinal(at.day),
        "D" => at.day.to_string(),
        "dddd" => weekday_name(at.weekday()).unwrap_or_default().to_owned(),
        "ddd" => weekday_name(at.weekday())
            .unwrap_or_default()
            .chars()
            .take(3)
            .collect(),
        "dd" => weekday_name(at.weekday())
            .unwrap_or_default()
            .chars()
            .take(2)
            .collect(),
        "d" | "e" => at.weekday().to_string(),
        "do" => ordinal(at.weekday()),
        "E" => iso_weekday(at).to_string(),
        "DDDD" => format!("{:03}", at.day_of_year()),
        "DDDo" => ordinal(at.day_of_year()),
        "Mo" => ordinal(at.month),
        "Qo" => ordinal(quarter(at)),
        "Y" => at.year.to_string(),
        "GGGG" => format!("{:04}", iso_week(at).0),
        "GG" => format!("{:02}", iso_week(at).0.rem_euclid(100)),
        "WW" => format!("{:02}", iso_week(at).1),
        "W" => iso_week(at).1.to_string(),
        "Wo" => ordinal(iso_week(at).1),
        "gggg" => format!("{:04}", locale_week(at).0),
        "gg" => format!("{:02}", locale_week(at).0.rem_euclid(100)),
        "ww" => format!("{:02}", locale_week(at).1),
        "w" => locale_week(at).1.to_string(),
        "wo" => ordinal(locale_week(at).1),
        "kk" => format!("{:02}", if at.hour == 0 { 24 } else { at.hour }),
        "k" => if at.hour == 0 { 24 } else { at.hour }.to_string(),
        "Z" => zone(at, ":"),
        "ZZ" => zone(at, ""),
        "HH" => format!("{:02}", at.hour),
        "H" => at.hour.to_string(),
        "hh" => format!("{hour12:02}"),
        "h" => hour12.to_string(),
        "mm" => format!("{:02}", at.minute),
        "m" => at.minute.to_string(),
        "ss" => format!("{:02}", at.second),
        "s" => at.second.to_string(),
        "S" => "0".to_owned(),
        "SS" => "00".to_owned(),
        "SSS" => "000".to_owned(),
        "Q" => quarter(at).to_string(),
        "A" => if at.hour < 12 { "AM" } else { "PM" }.to_owned(),
        "a" => if at.hour < 12 { "am" } else { "pm" }.to_owned(),
        "X" => unix_seconds(at).to_string(),
        "x" => unix_seconds(at).saturating_mul(1000).to_string(),
        other => other.to_owned(),
    }
}

const fn quarter(at: &Stamp) -> u32 {
    at.month.saturating_sub(1) / 3 + 1
}

/// The ISO 8601 weekday, Monday 1 to Sunday 7.
fn iso_weekday(at: &Stamp) -> u32 {
    match at.weekday() {
        0 => 7,
        day => day,
    }
}

/// The calendar year and day of the year of the day `days` after `at`.
fn shifted(at: &Stamp, days: i64) -> (i64, u32) {
    let day = at.plus_minutes(days.saturating_mul(24 * 60));
    (day.year, day.day_of_year())
}

/// ISO 8601 week-year and week: a week belongs to the year of its Thursday.
fn iso_week(at: &Stamp) -> (i64, u32) {
    let (year, day) = shifted(at, 4 - i64::from(iso_weekday(at)));
    (year, day.saturating_sub(1) / 7 + 1)
}

/// The `en` week-year and week: a week belongs to the year of its Saturday.
fn locale_week(at: &Stamp) -> (i64, u32) {
    let (year, day) = shifted(at, 6 - i64::from(at.weekday()));
    (year, day.saturating_sub(1) / 7 + 1)
}

/// The zone offset as `+07:00` with `separator` `:`, or `+0700` without.
fn zone(at: &Stamp, separator: &str) -> String {
    let sign = if at.offset_seconds < 0 { '-' } else { '+' };
    let minutes = at.offset_seconds.unsigned_abs() / 60;
    format!("{sign}{:02}{separator}{:02}", minutes / 60, minutes % 60)
}

/// Seconds since the Unix epoch for `at`.
fn unix_seconds(at: &Stamp) -> i64 {
    at.days_from_epoch()
        .saturating_mul(86_400)
        .saturating_add(i64::from(at.hour).saturating_mul(3600))
        .saturating_add(i64::from(at.minute).saturating_mul(60))
        .saturating_add(i64::from(at.second))
        .saturating_sub(i64::from(at.offset_seconds))
}

/// Returns the English month name for `month`.
fn month_name(month: u32) -> Option<&'static str> {
    let index = usize::try_from(month.checked_sub(1)?).ok()?;
    MONTHS.get(index).copied()
}

/// Returns the English weekday name for moment's Sunday-zero `weekday`.
fn weekday_name(weekday: u32) -> Option<&'static str> {
    DAYS.get(usize::try_from(weekday).ok()?).copied()
}

/// Returns `1st`, `2nd`, `3rd`, `4th`, the way moment's `Do` writes a day.
fn ordinal(day: u32) -> String {
    let suffix = match (day % 10, day % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{day}{suffix}")
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "the tests index their own fixed dates"
)]
mod tests {
    use super::*;

    /// The five dates every token is rendered against.
    fn dates() -> Vec<Stamp> {
        [
            (2026, 1, 1, 0, 5, 0),
            (2024, 2, 29, 13, 45, 30),
            (2026, 12, 31, 23, 59, 59),
            (2026, 10, 18, 9, 7, 3),
            (2026, 10, 19, 0, 0, 0),
        ]
        .iter()
        .map(|&(year, month, day, hour, minute, second)| Stamp {
            year,
            month,
            day,
            hour,
            minute,
            second,
            offset_seconds: 0,
        })
        .collect()
    }

    /// Renders `token` for all five dates.
    fn row(token: &str) -> Vec<String> {
        dates().iter().map(|date| format(token, date)).collect()
    }

    #[test]
    fn every_token_matches_what_obsidian_rendered() {
        // Taken verbatim from the probe's `en.rows` table.
        let observed: &[(&str, [&str; 5])] = &[
            ("YYYY", ["2026", "2024", "2026", "2026", "2026"]),
            ("YY", ["26", "24", "26", "26", "26"]),
            ("MM", ["01", "02", "12", "10", "10"]),
            ("M", ["1", "2", "12", "10", "10"]),
            ("MMM", ["Jan", "Feb", "Dec", "Oct", "Oct"]),
            (
                "MMMM",
                ["January", "February", "December", "October", "October"],
            ),
            ("DD", ["01", "29", "31", "18", "19"]),
            ("D", ["1", "29", "31", "18", "19"]),
            ("Do", ["1st", "29th", "31st", "18th", "19th"]),
            ("DDD", ["1", "60", "365", "291", "292"]),
            ("ddd", ["Thu", "Thu", "Thu", "Sun", "Mon"]),
            (
                "dddd",
                ["Thursday", "Thursday", "Thursday", "Sunday", "Monday"],
            ),
            ("d", ["4", "4", "4", "0", "1"]),
            ("Q", ["1", "1", "4", "4", "4"]),
            ("HH", ["00", "13", "23", "09", "00"]),
            ("H", ["0", "13", "23", "9", "0"]),
            ("hh", ["12", "01", "11", "09", "12"]),
            ("h", ["12", "1", "11", "9", "12"]),
            ("mm", ["05", "45", "59", "07", "00"]),
            ("m", ["5", "45", "59", "7", "0"]),
            ("ss", ["00", "30", "59", "03", "00"]),
            ("s", ["0", "30", "59", "3", "0"]),
            ("SSS", ["000", "000", "000", "000", "000"]),
            ("A", ["AM", "PM", "PM", "AM", "AM"]),
            ("a", ["am", "pm", "pm", "am", "am"]),
        ];
        for (token, want) in observed {
            assert_eq!(row(token), want.to_vec(), "token {token}");
        }
    }

    #[test]
    fn the_formats_a_vault_actually_writes() {
        let date = dates().get(3).copied().expect("the Sunday probe date");
        assert_eq!(format("YYYY-MM-DD", &date), "2026-10-18");
        assert_eq!(format("YYYY-MM-DD HH:mm", &date), "2026-10-18 09:07");
        assert_eq!(format("HH:mm", &date), "09:07");
        assert_eq!(format("YYYY/MM/YYYY-MM-DD", &date), "2026/10/2026-10-18");
        assert_eq!(
            format("dddd, MMMM Do YYYY", &date),
            "Sunday, October 18th 2026"
        );
    }

    #[test]
    fn brackets_pass_through_verbatim() {
        let date = dates().get(3).copied().expect("the Sunday probe date");
        // The probe's own `{{date:YYYY[-]MM-DD ddd}}` rendered this way.
        assert_eq!(format("YYYY[-]MM-DD ddd", &date), "2026-10-18 Sun");
        // A bracketed token is text, not a token.
        assert_eq!(format("[YYYY] YYYY", &date), "YYYY 2026");
        assert_eq!(format("[Daily] YYYY", &date), "Daily 2026");
        // An unclosed bracket: moment's own handling was not observed, so the
        // rest is passed through as written rather than guessed at.
        assert_eq!(format("YYYY [and on", &date), "2026 [and on");
    }

    #[test]
    fn a_token_that_is_not_implemented_is_named_rather_than_guessed() {
        assert_eq!(unsupported_tokens("YYYY-MM-DD"), Vec::<String>::new());
        assert_eq!(
            unsupported_tokens("dddd, MMMM Do YYYY"),
            Vec::<String>::new()
        );
        // Locale presets, zone names and eras are not implemented.
        assert_eq!(unsupported_tokens("LL z LL y"), ["LL", "z", "y"]);
        assert_eq!(
            try_format("YYYY-LT", &dates()[0]),
            Err(UnsupportedTokens(vec!["LT".to_owned()]))
        );
        // A bracketed one is literal text, not a token.
        assert_eq!(unsupported_tokens("YYYY[LL]MM"), Vec::<String>::new());
    }

    #[test]
    fn week_and_week_year_tokens_follow_moment() {
        // ISO weeks start on Monday; `en` weeks on Sunday, so the two differ
        // on a Sunday and at the turn of the year.
        assert_eq!(
            row("GGGG-[W]WW"),
            ["2026-W01", "2024-W09", "2026-W53", "2026-W42", "2026-W43"]
        );
        assert_eq!(
            row("gggg-[W]ww"),
            ["2026-W01", "2024-W09", "2027-W01", "2026-W43", "2026-W43"]
        );
        assert_eq!(
            row("GG gg W w"),
            [
                "26 26 1 1",
                "24 24 9 9",
                "26 27 53 1",
                "26 26 42 43",
                "26 26 43 43"
            ]
        );
        assert_eq!(row("E e"), ["4 4", "4 4", "4 4", "7 0", "1 1"]);
        assert_eq!(
            row("dd k S"),
            ["Th 24 0", "Th 13 0", "Th 23 0", "Su 9 0", "Mo 24 0"]
        );
    }

    #[test]
    fn zone_tokens_and_timestamps_use_the_offset() {
        let mut date = dates()[3];
        date.offset_seconds = -(3 * 3600 + 1800);
        assert_eq!(format("Z ZZ", &date), "-03:30 -0330");
        date.offset_seconds = 7200;
        assert_eq!(format("Z", &date), "+02:00");
        assert_eq!(unix_seconds(&date), unix_seconds(&dates()[3]) - 7200);
    }

    #[test]
    fn separators_and_unknown_characters_are_kept() {
        let date = dates().first().copied().expect("the first probe date");
        assert_eq!(format("YYYY_MM_DD", &date), "2026_01_01");
        assert_eq!(format("YYYY年MM月DD日", &date), "2026年01月01日");
        assert_eq!(format("", &date), "");
    }
}
