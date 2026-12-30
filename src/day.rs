//! Days and minutes by the clock on the wall, for what is kept from one run to the next.

use std::fmt;

use windows::Win32::System::SystemInformation::GetLocalTime;

/// A day, counted from 1 January 1970. Written as in `2026-12-30`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day(i32);

/// A minute of a day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    pub day: Day,
    /// Since midnight.
    pub minute: u32,
}

impl Moment {
    pub fn now() -> Self {
        let time = unsafe { GetLocalTime() };
        let day = Day::new(time.wYear.into(), time.wMonth.into(), time.wDay.into());
        Self { day, minute: u32::from(time.wHour) * 60 + u32::from(time.wMinute) }
    }

    /// Counts the minutes from one day to the next.
    pub fn number(self) -> i64 {
        i64::from(self.day.0) * 24 * 60 + i64::from(self.minute)
    }
}

impl Day {
    /// Counts in years from March, so that a leap day comes last, and in the 400 years
    /// after which the calendar repeats.
    pub fn new(year: i32, month: i32, day: i32) -> Self {
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let year = year.rem_euclid(400);
        let days = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        Self(era * 146_097 + year * 365 + year / 4 - year / 100 + days - 719_468)
    }

    fn date(self) -> (i32, i32, i32) {
        let days = self.0 + 719_468;
        let (era, days) = (days.div_euclid(146_097), days.rem_euclid(146_097));
        let year = (days - days / 1460 + days / 36_524 - days / 146_096) / 365;
        let days = days - (365 * year + year / 4 - year / 100);
        let month = (5 * days + 2) / 153;
        let day = days - (153 * month + 2) / 5 + 1;
        let month = if month < 10 { month + 3 } else { month - 9 };
        (year + era * 400 + i32::from(month <= 2), month, day)
    }

    /// Reads what `Display` writes, and nothing that is not a date.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.splitn(3, '-').map(|part| part.parse().ok());
        let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
        let parsed = ((1970..=9999).contains(&year) && (1..=12).contains(&month)).then(|| Self::new(year, month, day))?;
        (parsed.to_string() == text).then_some(parsed)
    }

    pub fn before(self, days: i32) -> Self {
        Self(self.0 - days)
    }

    /// As in "Wed 30 Dec".
    pub fn name(self) -> String {
        const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
        format!("{} {}", WEEKDAYS[self.0.rem_euclid(7) as usize], self.short())
    }

    /// As in "30 Dec".
    pub fn short(self) -> String {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let (_, month, day) = self.date();
        format!("{day} {}", MONTHS[month as usize - 1])
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (year, month, day) = self.date();
        write!(f, "{year:04}-{month:02}-{day:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_follow_the_calendar() {
        assert_eq!(Day::new(1970, 1, 1), Day(0));
        let day = Day::new(2026, 12, 30);
        assert_eq!((day.to_string(), day.name()), ("2026-12-30".to_owned(), "Wed 30 Dec".to_owned()));
        assert_eq!(Day::new(2027, 1, 1).before(1).to_string(), "2026-12-31");
        assert_eq!(Day::new(2028, 3, 1).before(1).to_string(), "2028-02-29", "a leap year");
        assert_eq!(Day::new(2100, 3, 1).before(1).to_string(), "2100-02-28", "not one");
        for number in (0..80_000).step_by(7) {
            assert_eq!(Day::parse(&Day(number).to_string()), Some(Day(number)));
        }
    }

    #[test]
    fn only_dates_are_read_as_dates() {
        for text in ["", "2026-12", "2026-13-01", "2026-02-30", "2026-1-1", "2026-12-30-2", "energy", "9999999999-01-01"] {
            assert_eq!(Day::parse(text), None, "{text}");
        }
    }
}
