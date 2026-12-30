//! How much energy the measured parts used, day by day.

use std::collections::BTreeMap;

use crate::day::Day;

/// Days kept, which is more than the widget shows: they can't be had back later.
const KEPT_DAYS: i32 = 366;

/// Watt-hours by day, and then by the meter of the component.
#[derive(Default)]
pub struct Energy {
    days: BTreeMap<Day, BTreeMap<String, f64>>,
}

impl Energy {
    /// Reads what `to_json` wrote. `None` if it is anything else.
    pub fn from_json(bytes: &[u8]) -> Option<Self> {
        let days: BTreeMap<String, BTreeMap<String, f64>> = serde_json::from_slice(bytes).ok()?;
        let days = days.into_iter().map(|(day, parts)| Some((Day::parse(&day)?, parts))).collect::<Option<_>>()?;
        Some(Self { days })
    }

    pub fn to_json(&self) -> String {
        let round = |value: f64| (value * 100.0).round() / 100.0;
        let days: BTreeMap<String, BTreeMap<&str, f64>> = self
            .days
            .iter()
            .map(|(day, parts)| (day.to_string(), parts.iter().map(|(key, used)| (key.as_str(), round(*used))).collect()))
            .collect();
        serde_json::to_string_pretty(&days).unwrap_or_default()
    }

    pub fn add(&mut self, day: Day, key: &str, watt_hours: f64) {
        if !self.days.contains_key(&day) {
            self.days.insert(day, BTreeMap::new());
            self.days.retain(|kept, _| *kept > day.before(KEPT_DAYS));
        }
        let parts = self.days.get_mut(&day).expect("just added");
        match parts.get_mut(key) {
            Some(used) => *used += watt_hours,
            None => _ = parts.insert(key.to_owned(), watt_hours),
        }
    }

    /// Adds what was counted elsewhere.
    pub fn merge(&mut self, other: Self) {
        for (day, parts) in other.days {
            parts.into_iter().for_each(|(key, used)| self.add(day, &key, used));
        }
    }

    /// What one part used on a day.
    pub fn of(&self, day: Day, key: &str) -> f64 {
        self.days.get(&day).and_then(|parts| parts.get(key)).copied().unwrap_or(0.0)
    }

    /// What everything used on a day.
    pub fn on(&self, day: Day) -> f64 {
        self.days.get(&day).map_or(0.0, |parts| parts.values().sum())
    }

    /// The same over this many days, up to and including `day`.
    pub fn until(&self, day: Day, days: i32) -> f64 {
        (0..days).map(|ago| self.on(day.before(ago))).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TODAY: (i32, i32, i32) = (2026, 12, 30);

    fn today() -> Day {
        Day::new(TODAY.0, TODAY.1, TODAY.2)
    }

    #[test]
    fn energy_adds_up_by_part_and_by_day() {
        let mut energy = Energy::default();
        energy.add(today(), "cpu", 10.0);
        energy.add(today(), "cpu", 5.0);
        energy.add(today(), "gpu0", 20.0);
        energy.add(today().before(6), "cpu", 100.0);
        energy.add(today().before(7), "cpu", 1000.0);
        assert_eq!((energy.of(today(), "cpu"), energy.on(today())), (15.0, 35.0));
        assert_eq!((energy.until(today(), 7), energy.until(today(), 30)), (135.0, 1135.0));
    }

    #[test]
    fn energy_survives_being_written_and_read() {
        let mut energy = Energy::default();
        energy.add(today(), "cpu", 12.345);
        let read = Energy::from_json(energy.to_json().as_bytes()).unwrap();
        assert_eq!(read.of(today(), "cpu"), 12.35);
        for broken in ["", "[]", "{\"2026-12-30\": 5}", "{\"yesterday\": {}}"] {
            assert!(Energy::from_json(broken.as_bytes()).is_none(), "{broken}");
        }
    }

    #[test]
    fn days_go_after_a_year() {
        let mut energy = Energy::default();
        energy.add(today().before(KEPT_DAYS), "cpu", 1.0);
        energy.add(today().before(KEPT_DAYS - 1), "cpu", 2.0);
        energy.add(today(), "cpu", 4.0);
        assert_eq!(energy.until(today(), 2 * KEPT_DAYS), 6.0);
    }
}
