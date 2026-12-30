use std::os::windows::fs::OpenOptionsExt;

use super::*;

impl Row {
    /// The cells of the line, each with its heading.
    pub fn cells(&self) -> Vec<(String, String)> {
        let split = |line: &str| line.split(',').map(str::to_owned).collect::<Vec<_>>();
        split(&self.header).into_iter().zip(split(&self.line)).collect()
    }

    /// The file that these would make.
    pub fn file(rows: &[Self]) -> String {
        let lines: String = rows.iter().map(|row| format!("{}\r\n", row.line)).collect();
        format!("{}\r\n{lines}", rows[0].header)
    }
}

/// A folder of its own for a test, which goes when the test is over.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("thermal-eye-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Self(folder)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(&self.0).unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }

    fn disk(&self) -> Disk {
        Disk { folder: Some(self.0.clone()), waiting: VecDeque::new(), failing: false, unread: false }
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn today() -> Day {
    Day::new(2026, 12, 30)
}

fn row(day: Day, header: &str, line: &str) -> Row {
    Row { day, header: header.into(), line: line.into() }
}

#[test]
fn lines_join_the_file_of_their_day_with_the_same_columns() {
    let folder = Folder::new("lines");
    let mut disk = folder.disk();
    disk.write(vec![row(today(), "Time,A", "1,1"), row(today(), "Time,A", "2,2")], None);
    disk.write(vec![row(today(), "Time,A,B", "3,3,3")], None);
    // As after a restart, with the old hardware back.
    folder.disk().write(vec![row(today(), "Time,A", "4,4"), row(today().before(-1), "Time,A", "5,5")], None);
    assert_eq!(folder.names(), ["2026-12-30 (2).csv", "2026-12-30.csv", "2026-12-31.csv"]);
    assert_eq!(folder.read("2026-12-30.csv"), "Time,A\r\n1,1\r\n2,2\r\n4,4\r\n");
    assert_eq!(folder.read("2026-12-30 (2).csv"), "Time,A,B\r\n3,3,3\r\n");
}

#[test]
fn old_files_go_and_anything_else_stays() {
    let folder = Folder::new("old");
    let old = today().before(KEPT_DAYS);
    let kept = today().before(KEPT_DAYS - 1);
    for name in [format!("{old}.csv"), format!("{old} (2).csv"), format!("{kept}.csv"), "notes.csv".into(), format!("{old}.txt")]
    {
        fs::write(folder.0.join(name), "x").unwrap();
    }
    folder.disk().write(vec![row(today(), "Time,A", "1,1")], None);
    assert_eq!(folder.names(), [format!("{old}.txt"), format!("{kept}.csv"), format!("{}.csv", today()), "notes.csv".into()]);
}

#[test]
fn lines_wait_while_their_file_is_taken() {
    let folder = Folder::new("taken");
    let mut disk = folder.disk();
    disk.write(vec![row(today(), "Time,A", "1,1")], None);
    let path = folder.0.join("2026-12-30.csv");
    let excel = OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
    disk.write(vec![row(today(), "Time,A", "2,2")], Some("{}".into()));
    assert!(disk.failing && disk.waiting.len() == 1);
    assert_eq!(folder.read(ENERGY), "{}", "which has a file of its own");
    drop(excel);
    disk.write(vec![row(today(), "Time,A", "3,3")], None);
    assert_eq!(folder.read("2026-12-30.csv"), "Time,A\r\n1,1\r\n2,2\r\n3,3\r\n");
    assert!(!disk.failing);
}

#[test]
fn energy_comes_back_and_a_broken_file_is_put_aside() {
    let folder = Folder::new("energy");
    let mut energy = Energy::default();
    energy.add(today(), "cpu", 250.0);
    folder.disk().write(Vec::new(), Some(energy.to_json()));
    folder.disk().write(Vec::new(), Some(energy.to_json()));
    assert_eq!(read_energy(&folder.0).unwrap().on(today()), 250.0);
    assert_eq!(folder.names(), [ENERGY]);

    fs::write(folder.0.join(ENERGY), "{\"2026-12").unwrap();
    assert_eq!(read_energy(&folder.0).unwrap().on(today()), 0.0);
    assert_eq!(folder.read("energy.old.json"), "{\"2026-12");
}

#[test]
fn energy_that_cannot_be_read_yet_is_added_later_and_never_written_over() {
    let folder = Folder::new("unread");
    let mut before = Energy::default();
    before.add(today(), "cpu", 250.0);
    folder.disk().write(Vec::new(), Some(before.to_json()));

    let taken = OpenOptions::new().read(true).share_mode(0).open(folder.0.join(ENERGY)).unwrap();
    let mut disk = Disk { unread: true, ..folder.disk() };
    assert!(disk.earlier().is_none());
    let mut since = Energy::default();
    since.add(today(), "cpu", 1.0);
    disk.write(vec![row(today(), "Time,A", "1,1")], Some(since.to_json()));
    assert!(disk.failing && disk.unread);
    assert_eq!(folder.read("2026-12-30.csv"), "Time,A\r\n1,1\r\n", "the rest goes on");
    drop(taken);
    assert_eq!(read_energy(&folder.0).unwrap().on(today()), 250.0);

    since.merge(disk.earlier().unwrap());
    assert!(disk.earlier().is_none(), "once is enough");
    disk.write(Vec::new(), Some(since.to_json()));
    assert_eq!(read_energy(&folder.0).unwrap().on(today()), 251.0);
}

#[test]
fn the_files_of_today_and_yesterday_are_read_back() {
    let folder = Folder::new("back");
    let line = |day: Day, header, value| row(day, header, &format!("{day} 12:00,{value}"));
    let (yesterday, before) = (today().before(1), today().before(2));
    let rows = vec![
        line(before, "Time,A C", 1),
        line(yesterday, "Time,A C", 2),
        line(today(), "Time,A C", 3),
        line(today(), "Time,B C", 4),
    ];
    folder.disk().write(rows, None);
    let past = Past::read(&folder.0, today());
    let value = |day, name| past.cell(Moment { day, minute: 720 }.number(), past.place(name).unwrap())[0];
    assert!(value(before, "A C").is_nan());
    assert_eq!([value(yesterday, "A C"), value(today(), "A C"), value(today(), "B C")], [2.0, 3.0, 4.0]);
    assert_eq!(Past::read(&folder.0.join("none"), today()).minutes().count(), 0);
}

#[test]
fn nothing_is_written_without_a_folder() {
    let mut disk = Disk { folder: None, waiting: VecDeque::new(), failing: false, unread: false };
    disk.write(vec![row(today(), "Time,A", "1,1")], Some("{}".into()));
    assert!(disk.waiting.is_empty() && !disk.failing);
}

fn column(name: &str, series: SeriesId) -> Column {
    Column { name: name.into(), unit: "C", series, peak: false, decimals: 0 }
}

/// Records one sample of 40° in each of these minutes.
fn record(recorder: &mut Recorder, history: &mut History, minutes: &[u32]) {
    for &minute in minutes {
        let series = history.id("a");
        history.set(series, 40.0);
        recorder.take(history, Moment { day: today(), minute });
        history.commit();
    }
}

#[test]
fn a_fresh_helper_goes_on_with_the_minute_and_new_hardware_does_not() {
    let mut history = History::default();
    let a = history.id("a");
    let mut recorder = Recorder { on: true, ..Recorder::default() };
    recorder.follow(vec![column("A", a)]);
    record(&mut recorder, &mut history, &[1, 1]);
    recorder.follow(vec![column("A", a)]);
    record(&mut recorder, &mut history, &[1]);
    assert!(recorder.take_due().rows.is_empty());
    recorder.follow(vec![column("A", a), column("B", a)]);
    record(&mut recorder, &mut history, &[1, 2]);
    let rows = recorder.take_due().rows;
    let lines: Vec<_> = rows.iter().map(|row| (row.header.as_str(), row.line.as_str())).collect();
    assert_eq!(lines, [("Time,A C", "2026-12-30 00:01,40"), ("Time,A C,B C", "2026-12-30 00:01,40,40")]);
}

#[test]
fn turned_off_only_energy_is_due() {
    let mut history = History::default();
    let a = history.id("a");
    let mut recorder = Recorder::default();
    recorder.follow(vec![column("A", a)]);
    record(&mut recorder, &mut history, &[1, 1]);
    assert!(!recorder.take_due().energy);
    record(&mut recorder, &mut history, &[2]);
    let due = recorder.take_due();
    assert!(due.energy && due.rows.is_empty());
    record(&mut recorder, &mut history, &[2]);
    assert!(!recorder.take_due().energy);
    recorder.close();
    assert!(recorder.take_due().energy, "not lost when the app closes");
}

#[test]
fn drives_of_the_same_model_get_a_number_and_commas_are_quoted() {
    let mut recorder = Recorder::default();
    recorder.follow(vec![column("Disk", 0), column("Disk", 0), column("Disk", 0), column("A, B", 0)]);
    assert_eq!(recorder.header, "Time,Disk C,Disk (2) C,Disk (3) C,\"A, B C\"");
}

#[test]
fn a_drive_keeps_its_column_whatever_its_letter_is() {
    let mut monitor = crate::model::Monitor::new(Default::default());
    let mut header_with = |letters| {
        monitor.set_letters(letters);
        monitor.ingest(include_bytes!("../tests/fixtures/schema.json"));
        monitor.recorder.header.clone()
    };
    let before = header_with(Vec::new());
    assert!(before.contains("ADATA SU630"));
    assert_eq!(header_with(vec![('D', 0)]), before);
}

#[test]
fn lines_are_written_as_the_region_has_them() {
    let format = |separator: &str, decimal: &str| Format::new(Some(separator.into()), Some(decimal.into()));
    assert_eq!(Format::new(None, None), format(",", "."));
    assert_eq!(format(",", ","), format(";", ","));
    assert!(!Format::of_region().separator.is_empty());

    let mut history = History::default();
    let a = history.id("a");
    let precise = |name| Column { peak: true, decimals: 1, ..column(name, a) };
    let mut recorder = Recorder { on: true, format: format(";", ","), ..Recorder::default() };
    recorder.follow(vec![precise("A, B"), precise("C; D")]);
    record(&mut recorder, &mut history, &[1, 2]);
    let row = recorder.take_due().rows.remove(0);
    assert_eq!(row.header, "Time;A, B C;A, B C max;\"C; D C\";\"C; D C max\"");
    assert_eq!(row.line, "2026-12-30 00:01;40,0;40,0;40,0;40,0");
}
