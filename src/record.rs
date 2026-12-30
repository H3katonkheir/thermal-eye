//! Keeps readings on disk: energy by day, and a line a minute with what every part did,
//! for finding out later what a PC was doing.
//!
//! The lines go into a file for each day that a spreadsheet can open. The columns follow
//! the hardware, so a day on which that changes gets another file.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::day::{Day, Moment};
use crate::energy::Energy;
use crate::history::{Accumulator, History, SeriesId};
use crate::logfile;
use crate::model::Monitor;

/// How long the lines are kept. A day takes up less than half a megabyte.
pub const KEPT_DAYS: i32 = 90;
/// Lines held on to while their file can't be written, as when a spreadsheet has it open.
const WAITING: usize = 24 * 60;
const ENERGY: &str = "energy.json";
/// Its file is written whole and at once, which is more work for a drive than a line.
const ENERGY_MINUTES: u32 = 5;

/// A series in the record: its average over each minute, and its highest if that tells more.
pub struct Column {
    pub name: String,
    pub unit: &'static str,
    pub series: SeriesId,
    pub peak: bool,
    pub decimals: usize,
}

/// Gathers the readings of a minute into a line.
pub struct Recorder {
    /// Whether lines are wanted. Energy is kept either way.
    pub on: bool,
    header: String,
    columns: Vec<(Column, Accumulator)>,
    minute: Option<Moment>,
    /// Minutes since the energy was last written.
    unwritten: u32,
    due: Due,
}

/// A finished line and the file it belongs in.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    day: Day,
    header: String,
    line: String,
}

/// What is ready to be written.
#[derive(Default)]
pub struct Due {
    pub rows: Vec<Row>,
    /// It is time to write the energy again.
    pub energy: bool,
}

impl Default for Recorder {
    fn default() -> Self {
        Self { on: false, header: String::new(), columns: Vec::new(), minute: None, unwritten: 0, due: Due::default() }
    }
}

impl Recorder {
    /// Goes on with other columns, once what it has of the old ones is a line.
    pub fn follow(&mut self, mut columns: Vec<Column>) {
        // Two drives of the same model have the same name.
        let names: Vec<_> = columns.iter().map(|column| (column.name.clone(), column.unit)).collect();
        for (index, column) in columns.iter_mut().enumerate() {
            let before = names[..index].iter().filter(|name| **name == names[index]).count();
            if before > 0 {
                column.name.push_str(&format!(" ({})", before + 1));
            }
        }
        let mut names = vec!["Time".to_owned()];
        for column in &columns {
            names.push(quoted(&format!("{} {}", column.name, column.unit)));
            if column.peak {
                names.push(quoted(&format!("{} {} max", column.name, column.unit)));
            }
        }
        let header = names.join(",");
        // A fresh helper mostly finds the same hardware, and then the minute goes on.
        if header == self.header {
            self.columns.iter_mut().zip(columns).for_each(|((column, _), new)| *column = new);
            return;
        }
        self.finish();
        self.header = header;
        self.columns = columns.into_iter().map(|column| (column, Accumulator::default())).collect();
    }

    /// Takes in the sample being assembled.
    pub fn take(&mut self, history: &History, now: Moment) {
        if self.minute != Some(now) {
            self.finish();
            self.minute = Some(now);
        }
        for (column, sums) in &mut self.columns {
            let value = history.pending(column.series);
            sums.add(value, value, value);
        }
    }

    /// Makes everything due, for when the app closes.
    pub fn close(&mut self) {
        self.finish();
        self.due.energy = true;
    }

    /// Ends the line here, even if its minute is not over.
    fn finish(&mut self) {
        let Some(Moment { day, minute }) = self.minute.take() else { return };
        self.unwritten += 1;
        self.due.energy |= self.unwritten >= ENERGY_MINUTES;
        let mut cells = vec![format!("{day} {:02}:{:02}", minute / 60, minute % 60)];
        let mut any = false;
        for (column, sums) in &mut self.columns {
            let sums = std::mem::take(sums);
            let cell = |value: Option<f32>, decimals: usize| value.map_or(String::new(), |value| format!("{value:.decimals$}"));
            any |= sums.avg().is_some();
            cells.push(cell(sums.avg(), column.decimals));
            if column.peak {
                cells.push(cell(sums.high, 0));
            }
        }
        if self.on && any {
            self.due.rows.push(Row { day, header: self.header.clone(), line: cells.join(",") });
        }
    }

    pub fn take_due(&mut self) -> Due {
        if self.due.energy {
            self.unwritten = 0;
        }
        std::mem::take(&mut self.due)
    }
}

fn quoted(name: &str) -> String {
    if name.contains([',', '"']) { format!("\"{}\"", name.replace('"', "\"\"")) } else { name.to_owned() }
}

struct Disk {
    /// Absent while replaying and in tests, where nothing is to be kept.
    folder: Option<PathBuf>,
    waiting: VecDeque<Row>,
    /// The last write failed, which the log says once.
    failing: bool,
}

static DISK: Mutex<Disk> = Mutex::new(Disk { folder: None, waiting: VecDeque::new(), failing: false });

pub fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ThermalEye").join("history"))
}

/// Starts keeping readings, and returns the energy of earlier days.
pub fn init() -> Energy {
    let Some(folder) = folder() else { return Energy::default() };
    if let Err(e) = fs::create_dir_all(&folder) {
        logfile::write(format!("Readings can't be kept: {e}"));
        return Energy::default();
    }
    let energy = read_energy(&folder);
    DISK.lock().unwrap().folder = Some(folder);
    energy
}

/// Writes what the monitor has ready. Never call this while holding the monitor.
pub fn store(monitor: &Mutex<Monitor>) {
    let mut disk = DISK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (due, energy) = {
        let mut monitor = monitor.lock().unwrap();
        let due = monitor.recorder.take_due();
        let energy = due.energy.then(|| monitor.energy.to_json());
        (due, energy)
    };
    disk.write(due.rows, energy);
}

impl Disk {
    fn write(&mut self, rows: Vec<Row>, energy: Option<String>) {
        let Some(folder) = self.folder.clone() else { return };
        if rows.is_empty() && energy.is_none() {
            return;
        }
        self.waiting.extend(rows);
        let result = self.write_rows(&folder).and(energy.map_or(Ok(()), |energy| write_energy(&folder, &energy)));
        self.waiting.drain(..self.waiting.len().saturating_sub(WAITING));
        if let Err(e) = &result
            && !self.failing
        {
            logfile::write(format!("Readings could not be written: {e}"));
        }
        self.failing = result.is_err();
    }

    fn write_rows(&mut self, folder: &Path) -> io::Result<()> {
        while let Some(row) = self.waiting.front() {
            append(folder, row)?;
            self.waiting.pop_front();
        }
        Ok(())
    }
}

/// Adds a line to the file of its day that has the same columns, or starts one.
fn append(folder: &Path, row: &Row) -> io::Result<()> {
    for number in 1.. {
        let name = if number == 1 { format!("{}.csv", row.day) } else { format!("{} ({number}).csv", row.day) };
        let path = folder.join(name);
        let has = match fs::File::open(&path) {
            Ok(file) => {
                let mut first = String::new();
                BufReader::new(file).read_line(&mut first)?;
                Some(first.trim_end_matches(['\r', '\n']).to_owned())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        // A file can be left empty when the power goes.
        let is_new = has.as_ref().is_none_or(String::is_empty);
        if !is_new && has.as_deref() != Some(&row.header) {
            continue;
        }
        let text = if is_new { format!("{}\r\n{}\r\n", row.header, row.line) } else { format!("{}\r\n", row.line) };
        OpenOptions::new().create(true).append(true).open(path)?.write_all(text.as_bytes())?;
        if is_new {
            clean_up(folder, row.day);
        }
        break;
    }
    Ok(())
}

/// Deletes the files of days that are too long ago, and nothing else in the folder.
fn clean_up(folder: &Path, today: Day) {
    let Ok(files) = fs::read_dir(folder) else { return };
    for path in files.flatten().map(|file| file.path()) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Some(name) = name.strip_suffix(".csv") else { continue };
        let day = Day::parse(name.split(" (").next().unwrap_or_default());
        if day.is_some_and(|day| day <= today.before(KEPT_DAYS)) {
            let _ = fs::remove_file(path);
        }
    }
}

fn read_energy(folder: &Path) -> Energy {
    let path = folder.join(ENERGY);
    let Ok(bytes) = fs::read(&path) else { return Energy::default() };
    Energy::from_json(&bytes).unwrap_or_else(|| {
        // Put aside, because the next write would end whatever is still in it.
        logfile::write("The energy of earlier days can't be read, starting over");
        let _ = fs::rename(&path, path.with_extension("old.json"));
        Energy::default()
    })
}

/// Through another file, so that losing power halfway leaves the old one.
fn write_energy(folder: &Path, energy: &str) -> io::Result<()> {
    let path = folder.join(ENERGY);
    let fresh = path.with_extension("new.json");
    let mut file = fs::File::create(&fresh)?;
    file.write_all(energy.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(fresh, path)
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
