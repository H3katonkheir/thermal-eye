//! Reads the saved lines back at the start, so that the history goes on from them.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use crate::day::{Day, Moment};
use crate::history::{Minute, NOTHING};
use crate::logfile;

/// What the files say about the last day or two.
#[derive(Default)]
pub struct Past {
    /// The place of each reading in a minute, by its heading.
    places: HashMap<String, usize>,
    /// By the number of the minute.
    minutes: HashMap<i64, Vec<Minute>>,
}

impl Past {
    /// Reads the files of today and yesterday, as far as they can be read.
    pub fn read(folder: &Path, today: Day) -> Self {
        let mut past = Self::default();
        for day in [today.before(1), today] {
            for number in 1.. {
                match std::fs::read(folder.join(file_name(day, number))) {
                    Ok(file) => past.add(&String::from_utf8_lossy(&file)),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                    Err(e) => {
                        logfile::write(format!("Saved readings of {day} can't be read: {e}"));
                        break;
                    }
                }
            }
        }
        past
    }

    /// Takes in a file, however its region writes numbers. Lines that are cut short or
    /// make no sense are left out.
    pub fn add(&mut self, file: &str) {
        // Without its end, the last number of a line may not be all there.
        let lines = file.split_inclusive('\n').filter_map(|line| line.strip_suffix('\n'));
        let mut lines = lines.map(|line| line.trim_end_matches('\r'));
        let Some(header) = lines.next() else { return };
        let Some(names) = header.strip_prefix("Time") else { return };
        let separator = &names[..names.find(|c: char| c.is_alphanumeric() || c == '"').unwrap_or(0)];
        if separator.is_empty() {
            return;
        }
        let headings = split(header, separator);
        // Each cell's place, and whether it is the highest of the minute.
        let mut places = Vec::new();
        for (index, heading) in headings.iter().enumerate().skip(1) {
            let average = heading.strip_suffix(" max").filter(|name| *name == headings[index - 1]);
            let next = self.places.len();
            let place = *self.places.entry(average.unwrap_or(heading).to_owned()).or_insert(next);
            places.push((place, average.is_some()));
        }
        for line in lines {
            let cells = split(line, separator);
            let Some(minute) = cells.first().and_then(|time| read_time(time)) else { continue };
            if cells.len() != headings.len() {
                continue;
            }
            let mut read = vec![NOTHING; self.places.len()];
            for (&(place, is_highest), cell) in places.iter().zip(&cells[1..]) {
                let value = read_number(cell);
                if is_highest {
                    read[place][1] = value;
                } else {
                    read[place] = [value; 2];
                }
            }
            // A minute has two lines if the app was closed and opened in it.
            let minute = self.minutes.entry(minute).or_default();
            minute.resize(read.len(), NOTHING);
            for (cell, [average, highest]) in minute.iter_mut().zip(read) {
                if !average.is_nan() {
                    let together = if cell[0].is_nan() { average } else { (cell[0] + average) / 2.0 };
                    *cell = [together, cell[1].max(highest)];
                }
            }
        }
    }

    /// The minutes there are.
    pub fn minutes(&self) -> impl Iterator<Item = i64> {
        self.minutes.keys().copied()
    }

    pub fn place(&self, heading: &str) -> Option<usize> {
        self.places.get(heading).copied()
    }

    pub fn cell(&self, minute: i64, place: usize) -> Minute {
        self.minutes.get(&minute).and_then(|cells| cells.get(place)).copied().unwrap_or(NOTHING)
    }
}

/// A day has more than one file if the hardware changed.
pub fn file_name(day: Day, number: u32) -> String {
    if number == 1 { format!("{day}.csv") } else { format!("{day} ({number}).csv") }
}

fn split(line: &str, separator: &str) -> Vec<String> {
    let mut cells = vec![String::new()];
    let mut quoted = false;
    let mut rest = line;
    while let Some(next) = rest.chars().next() {
        let cell = cells.last_mut().unwrap();
        let mut length = next.len_utf8();
        if quoted && rest.starts_with("\"\"") {
            cell.push('"');
            length = 2;
        } else if next == '"' {
            quoted = !quoted;
        } else if !quoted && rest.starts_with(separator) {
            cells.push(String::new());
            length = separator.len();
        } else {
            cell.push(next);
        }
        rest = &rest[length..];
    }
    cells
}

/// Reads the number of a minute from text such as "2026-12-30 18:05".
fn read_time(text: &str) -> Option<i64> {
    let (day, time) = text.split_once(' ')?;
    let (hour, minute) = time.split_once(':')?;
    let (hour, minute) = (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?);
    let moment = Moment { day: Day::parse(day)?, minute: hour.checked_mul(60)?.checked_add(minute)? };
    (hour < 24 && minute < 60).then(|| moment.number())
}

fn read_number(text: &str) -> f32 {
    let plain = |c: char| if c.is_ascii_digit() || c == '-' { c } else { '.' };
    let value = text.chars().map(plain).collect::<String>().parse().unwrap_or(f32::NAN);
    if value.is_finite() { value } else { f32::NAN }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: u32) -> i64 {
        Moment { day: Day::new(2026, 12, 30), minute }.number()
    }

    fn cell(past: &Past, minute: u32, heading: &str) -> Option<Minute> {
        Some(past.cell(at(minute), past.place(heading)?)).filter(|cell| !cell[0].is_nan())
    }

    #[test]
    fn lines_are_read_whatever_the_region() {
        for file in [
            "Time;A, B C;A, B C max;\"D; E %\"\r\n2026-12-30 00:05;40,5;50,0;7\r\n",
            "Time,\"A, B C\",\"A, B C max\",D; E %\r\n2026-12-30 00:05,40.5,50.0,7\r\n",
            "Time\tA, B C\tA, B C max\tD; E %\n2026-12-30 00:05\t40.5\t50.0\t7\n",
        ] {
            let mut past = Past::default();
            past.add(file);
            assert_eq!(cell(&past, 5, "A, B C"), Some([40.5, 50.0]), "{file}");
            assert_eq!(cell(&past, 5, "D; E %"), Some([7.0, 7.0]), "{file}");
        }
    }

    #[test]
    fn broken_lines_are_left_out() {
        let mut past = Past::default();
        past.add("Time,A C,B C\r\n2026-12-30 00:01,1,1\r\n2026-12-30 00:02,2\r\n30/12/2026 00:03,3,3\r\n2026-12-30 24:00,4,4\r\n\0\0\0\r\n2026-12-30 00:05,,5\r\n2026-12-30 00:06,x,inf\r\n2026-12-30 00:07,7,7");
        let found: Vec<_> = (0..1500).filter(|minute| cell(&past, *minute, "A C").is_some()).collect();
        assert_eq!(found, [1]);
        assert_eq!((cell(&past, 5, "B C"), cell(&past, 6, "B C")), (Some([5.0, 5.0]), None));
        for file in ["", "\r\n", "Time", "Time\r\n", "Hello,A\r\n2026-12-30 00:08,8\r\n", "Time,A C,B C\r\n"] {
            past.add(file);
        }
        assert!(past.minutes().all(|minute| minute < at(8)));
    }

    #[test]
    fn files_with_other_columns_join_and_so_do_lines_of_the_same_minute() {
        let mut past = Past::default();
        past.add("Time,A C,A C max\r\n2026-12-30 00:01,10,30\r\n2026-12-30 00:01,20,25\r\n");
        past.add("Time,B C,A C,A C max\r\n2026-12-30 00:01,1,,\r\n2026-12-30 00:02,2,40,50\r\n");
        assert_eq!((cell(&past, 1, "A C"), cell(&past, 2, "A C")), (Some([15.0, 30.0]), Some([40.0, 50.0])));
        assert_eq!((cell(&past, 1, "B C"), cell(&past, 2, "B C")), (Some([1.0, 1.0]), Some([2.0, 2.0])));
    }
}
