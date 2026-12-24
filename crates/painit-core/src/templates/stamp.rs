//! The instant a template is expanded at.
//!
//! The module is clock-free: the caller passes the moment in, so every test is
//! a fixed date and no dependency is needed for one.

/// A civil date and time, already in the zone it is to be written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// Calendar year.
    pub year: i64,
    /// Month of the year, 1-12.
    pub month: u32,
    /// Day of the month, 1-31.
    pub day: u32,
    /// Hour of the day, 0-23.
    pub hour: u32,
    /// Minute of the hour, 0-59.
    pub minute: u32,
    /// Second of the minute, 0-59.
    pub second: u32,
    /// The zone's offset from UTC in seconds east, for `Z` and `X`.
    pub offset_seconds: i32,
}

impl Stamp {
    /// Returns the civil date `offset` seconds east of UTC at `unix` seconds.
    #[must_use]
    pub fn from_unix(unix: i64, offset: i64) -> Self {
        let local = unix.saturating_add(offset);
        let days = local.div_euclid(86_400);
        let secs = local.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        Self {
            year,
            month,
            day,
            hour: u32::try_from(secs / 3600).unwrap_or_default(),
            minute: u32::try_from((secs % 3600) / 60).unwrap_or_default(),
            second: u32::try_from(secs % 60).unwrap_or_default(),
            offset_seconds: i32::try_from(offset).unwrap_or_default(),
        }
    }

    /// Returns days since the Unix epoch, which is what the weekday counts from.
    #[must_use]
    pub fn days_from_epoch(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// Returns the weekday with Sunday as 0, the way moment's `d` numbers days.
    #[must_use]
    pub fn weekday(&self) -> u32 {
        // 1970-01-01 was a Thursday.
        u32::try_from(self.days_from_epoch().saturating_add(4).rem_euclid(7)).unwrap_or_default()
    }

    /// Returns the day of the year, 1 on the first of January.
    #[must_use]
    pub fn day_of_year(&self) -> u32 {
        let first = days_from_civil(self.year, 1, 1);
        u32::try_from(
            self.days_from_epoch()
                .saturating_sub(first)
                .saturating_add(1),
        )
        .unwrap_or_default()
    }

    /// Returns whether this date falls in a leap year.
    #[must_use]
    pub const fn is_leap_year(&self) -> bool {
        let year = self.year;
        (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
    }

    /// Returns the civil time `minutes` later on the same wall clock, carrying
    /// into the hour, the day, the month and the year.
    #[must_use]
    pub fn plus_minutes(&self, minutes: i64) -> Self {
        let secs = self
            .days_from_epoch()
            .saturating_mul(86_400)
            .saturating_add(i64::from(self.hour).saturating_mul(3600))
            .saturating_add(i64::from(self.minute).saturating_mul(60))
            .saturating_add(i64::from(self.second));
        let later = Self::from_unix(secs.saturating_add(minutes.saturating_mul(60)), 0);
        Self {
            offset_seconds: self.offset_seconds,
            ..later
        }
    }
}

/// Howard Hinnant's days-from-civil, exact for every proleptic Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days.saturating_add(719_468);
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = u32::try_from(day_of_year - (153 * month_prime + 2) / 5 + 1).unwrap_or_default();
    let month = u32::try_from(if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    })
    .unwrap_or_default();
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
#[allow(
    clippy::indexing_slicing,
    reason = "the probe table is a fixed fixture indexed by its own cases"
)]
mod tests {
    use super::*;

    /// The dates the probe rendered every token against.
    const PROBE: &[(i64, u32, u32, u32, u32, u32)] = &[
        (2026, 1, 1, 0, 5, 0),
        (2024, 2, 29, 13, 45, 30),
        (2026, 12, 31, 23, 59, 59),
        (2026, 10, 18, 9, 7, 3),
        (2026, 10, 19, 0, 0, 0),
    ];

    fn stamp(ix: usize) -> Stamp {
        let (year, month, day, hour, minute, second) = PROBE[ix];
        Stamp {
            year,
            month,
            day,
            hour,
            minute,
            second,
            offset_seconds: 0,
        }
    }

    #[test]
    fn weekdays_match_the_ones_obsidian_rendered() {
        // moment's `d` for the five probe dates.
        let want = [4, 4, 4, 0, 1];
        for (ix, d) in want.iter().enumerate() {
            assert_eq!(stamp(ix).weekday(), *d, "for {:?}", PROBE[ix]);
        }
    }

    #[test]
    fn days_of_the_year_match() {
        // moment's `DDD`, leap year included.
        let want = [1, 60, 365, 291, 292];
        for (ix, d) in want.iter().enumerate() {
            assert_eq!(stamp(ix).day_of_year(), *d, "for {:?}", PROBE[ix]);
        }
    }

    #[test]
    fn a_civil_date_round_trips_through_the_epoch() {
        for (ix, _) in PROBE.iter().enumerate() {
            let stamp = stamp(ix);
            let unix = stamp.days_from_epoch() * 86_400
                + i64::from(stamp.hour) * 3600
                + i64::from(stamp.minute) * 60
                + i64::from(stamp.second);
            assert_eq!(Stamp::from_unix(unix, 0), stamp, "for {:?}", PROBE[ix]);
        }
        // The epoch itself, and a date before it.
        assert_eq!(
            Stamp::from_unix(0, 0),
            Stamp {
                year: 1970,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
                offset_seconds: 0,
            }
        );
        assert_eq!(Stamp::from_unix(-1, 0).year, 1969);
        assert_eq!(Stamp::from_unix(0, 3600).offset_seconds, 3600);
    }

    #[test]
    fn a_minute_later_carries_into_the_hour_the_day_and_the_year() {
        let stamp = |year, month, day, hour, minute, second| Stamp {
            year,
            month,
            day,
            hour,
            minute,
            second,
            offset_seconds: 0,
        };
        assert_eq!(
            stamp(2026, 11, 9, 20, 19, 39).plus_minutes(1),
            stamp(2026, 11, 9, 20, 20, 39)
        );
        assert_eq!(
            stamp(2026, 11, 9, 20, 59, 0).plus_minutes(1),
            stamp(2026, 11, 9, 21, 0, 0)
        );
        assert_eq!(
            stamp(2024, 2, 28, 23, 59, 5).plus_minutes(1),
            stamp(2024, 2, 29, 0, 0, 5)
        );
        assert_eq!(
            stamp(2026, 12, 31, 23, 59, 59).plus_minutes(1),
            stamp(2027, 1, 1, 0, 0, 59)
        );
    }

    #[test]
    fn an_offset_moves_the_civil_date() {
        // Five past midnight UTC is the previous evening six hours west.
        let utc = Stamp::from_unix(1_767_225_900, 0);
        let west = Stamp::from_unix(1_767_225_900, -6 * 3600);
        assert_eq!((utc.year, utc.month, utc.day, utc.hour), (2026, 1, 1, 0));
        assert_eq!(
            (west.year, west.month, west.day, west.hour),
            (2025, 12, 31, 18)
        );
    }
}
