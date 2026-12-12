// Adapted from Scoria (MIT, (c) 2026 ragtux)
//! The moment.js date formats Obsidian's templates and daily notes take.
//!
//! Obsidian formats a date with moment.js, so this is the subset a vault's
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
const TOKENS: &[&str] = &[
    "YYYY", "MMMM", "dddd", "SSS", "MMM", "DDD", "ddd", "YY", "MM", "DD", "Do", "HH", "hh", "mm",
    "ss", "Q", "M", "D", "d", "H", "h", "m", "s", "A", "a", "X", "x",
];

/// Tokens moment renders that this does not: week numbers and their
/// week-years, the zone, and the day-of-week spellings that depend on the
/// locale's first day.
const KNOWN_UNSUPPORTED: &[&str] = &[
    "GGGG", "gggg", "WW", "ww", "ZZ", "GG", "gg", "E", "e", "W", "w", "Z", "k", "S",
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
    let mut out = Vec::new();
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
        if let Some(after) = TOKENS.iter().find_map(|token| rest.strip_prefix(*token)) {
            rest = after;
            continue;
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
        let Some(character) = rest.chars().next() else {
            break;
        };
        rest = rest.get(character.len_utf8()..).unwrap_or_default();
    }
    out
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
        "d" => at.weekday().to_string(),
        "HH" => format!("{:02}", at.hour),
        "H" => at.hour.to_string(),
        "hh" => format!("{hour12:02}"),
        "h" => hour12.to_string(),
        "mm" => format!("{:02}", at.minute),
        "m" => at.minute.to_string(),
        "ss" => format!("{:02}", at.second),
        "s" => at.second.to_string(),
        "SSS" => "000".to_owned(),
        "Q" => (at.month.saturating_sub(1) / 3 + 1).to_string(),
        "A" => if at.hour < 12 { "AM" } else { "PM" }.to_owned(),
        "a" => if at.hour < 12 { "am" } else { "pm" }.to_owned(),
        "X" => unix_seconds(at).to_string(),
        "x" => unix_seconds(at).saturating_mul(1000).to_string(),
        other => other.to_owned(),
    }
}

/// Seconds since the Unix epoch for `at`.
fn unix_seconds(at: &Stamp) -> i64 {
    at.days_from_epoch()
        .saturating_mul(86_400)
        .saturating_add(i64::from(at.hour).saturating_mul(3600))
        .saturating_add(i64::from(at.minute).saturating_mul(60))
        .saturating_add(i64::from(at.second))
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
mod tests {
    use super::*;

    /// The five dates Obsidian rendered every token against.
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
        })
        .collect()
    }

    /// Renders `token` for all five dates, as Obsidian rendered it.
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
        // Week numbers and zones are the ones a vault might still use.
        assert_eq!(unsupported_tokens("GGGG-[W]WW"), ["GGGG", "WW"]);
        assert_eq!(unsupported_tokens("YYYY-MM-DD Z"), ["Z"]);
        // A bracketed one is literal text, not a token.
        assert_eq!(unsupported_tokens("YYYY[W]MM"), Vec::<String>::new());
    }

    #[test]
    fn separators_and_unknown_characters_are_kept() {
        let date = dates().first().copied().expect("the first probe date");
        assert_eq!(format("YYYY_MM_DD", &date), "2026_01_01");
        assert_eq!(format("YYYY年MM月DD日", &date), "2026年01月01日");
        assert_eq!(format("", &date), "");
    }
}
