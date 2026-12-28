//! Calendar days, which the standard library does not have. The arithmetic is that of the
//! proleptic Gregorian calendar, in years that begin in March, so that a leap day is the last.

use std::fmt;

const MINUTE: i64 = 60_000;
const DAY: i64 = 1440 * MINUTE;
/// Days in 400 years, after which the calendar repeats.
const ERA: i64 = 146_097;
/// From 1 March of the year 0 to 1 January 1970.
const EPOCH: i64 = 719_468;

/// A day, as the number of days since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Day(pub(super) i64);

impl Day {
    /// 0001-01-01: a year is written with four digits.
    pub(super) const FIRST: Day = Day(-719_162);
    /// 9999-12-31.
    const LAST: Day = Day(2_932_896);

    /// The day of a time in milliseconds, so many minutes east of UTC.
    pub(super) fn at(now: u64, offset: i32) -> Day {
        // The clock of a Memory gives no more than 2^53.
        let now = i64::try_from(now).unwrap_or(0);
        let day = Day((now + i64::from(offset) * MINUTE).div_euclid(DAY));
        day.clamp(Day::FIRST, Day::LAST)
    }

    fn from_civil(year: i64, month: i64, day: i64) -> Day {
        let year = if month > 2 { year } else { year - 1 };
        let of_era = year.rem_euclid(400);
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        Day(year.div_euclid(400) * ERA + of_era * 365 + of_era / 4 - of_era / 100 + of_year - EPOCH)
    }

    /// Year, month and day.
    pub(super) fn civil(self) -> (i64, i64, i64) {
        let days = self.0 + EPOCH;
        let of_era = days.rem_euclid(ERA);
        let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let month = (5 * of_year + 2) / 153;
        let day = of_year - (153 * month + 2) / 5 + 1;
        let year = year + days.div_euclid(ERA) * 400;
        if month < 10 {
            (year, month + 3, day)
        } else {
            (year + 1, month - 9, day)
        }
    }

    /// Reads a day that exists, written exactly YYYY-MM-DD.
    pub(super) fn read(text: &str) -> Option<Day> {
        let mut parts = text.splitn(3, '-');
        let mut number = |digits| {
            let part = parts.next()?;
            let fits = part.len() == digits && part.bytes().all(|byte| byte.is_ascii_digit());
            part.parse::<i64>().ok().filter(|_| fits)
        };
        let (year, month, day) = (number(4)?, number(2)?, number(2)?);
        if year < 1 || !(1..=12).contains(&month) {
            return None;
        }
        let read = Day::from_civil(year, month, day);
        (read.civil() == (year, month, day)).then_some(read)
    }

    /// YYYY-MM.
    pub(super) fn month(self) -> String {
        let (year, month, _) = self.civil();
        format!("{year:04}-{month:02}")
    }

    /// The first day of the next month.
    pub(super) fn next_month(self) -> Day {
        match self.civil() {
            (year, 12, _) => Day::from_civil(year + 1, 1, 1),
            (year, month, _) => Day::from_civil(year, month + 1, 1),
        }
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = self.civil();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_day_follows_the_one_before_it() {
        let (mut year, mut month, mut day) = (1, 1, 1);
        let first = Day::from_civil(1, 1, 1);
        for number in first.0..first.0 + 2 * ERA {
            assert_eq!(Day(number).civil(), (year, month, day));
            assert_eq!(Day::from_civil(year, month, day), Day(number));
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let length = match month {
                2 if leap => 29,
                2 => 28,
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            (year, month, day) = match (month, day) {
                (12, 31) => (year + 1, 1, 1),
                (_, last) if last == length => (year, month + 1, 1),
                _ => (year, month, day + 1),
            };
        }
        assert_eq!(Day::from_civil(1970, 1, 1), Day(0));
    }

    #[test]
    fn only_days_that_exist_are_read() {
        for good in ["0001-01-01", "2024-02-29", "2026-12-31", "9999-12-31"] {
            assert_eq!(
                Day::read(good).map(|day| day.to_string()).as_deref(),
                Some(good)
            );
        }
        for bad in [
            "",
            "-",
            "2026",
            "2026-1-01",
            "2026-13-01",
            "2026-00-10",
            "2026-02-29",
            "2026-01-00",
            "0000-01-01",
            "+026-01-01",
            "2026-01-01 ",
            "2026-01-01-1",
            "２０２６-01-01",
            "дата",
        ] {
            assert!(Day::read(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_day_begins_at_midnight_of_the_offset() {
        let midnight = 1_767_225_600_000; // 2026-01-01 UTC
        assert_eq!(Day::at(midnight - 1, 0).to_string(), "2025-12-31");
        assert_eq!(Day::at(midnight, 0).to_string(), "2026-01-01");
        assert_eq!(Day::at(midnight - 1, 180).to_string(), "2026-01-01");
        assert_eq!(Day::at(midnight, -60).to_string(), "2025-12-31");
        assert_eq!(Day::at(0, i32::MIN).to_string(), "0001-01-01");
        assert_eq!(
            Day::at(crate::json::MAX_NUMBER, 0).to_string(),
            "9999-12-31"
        );
        let end = (Day::LAST.0 as u64) * DAY as u64;
        assert_eq!(Day::at(end, 0).to_string(), "9999-12-31");
        assert_eq!(Day::from_civil(1, 1, 1), Day::FIRST);
    }
}
