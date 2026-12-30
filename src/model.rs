//! Turns the helper's flat sensor list into the components shown in the widget.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::day::Moment;
use crate::driver::PawnIo;
use crate::energy::Energy;
use crate::history::{History, Minute, NOTHING, SeriesId, Stats};
use crate::letters::Letter;
use crate::logfile;
use crate::past::Past;
use crate::record::{Column, Recorder};
use crate::topology::Topology;

/// Temperatures outside this range are disconnected inputs or failed reads
/// (without driver access the CPU reports a literal 0, also for its clocks and power).
const PLAUSIBLE_TEMP: std::ops::RangeInclusive<f32> = 1.0..=150.0;
/// In watts, for one part. Power is worked out from counters, which can jump after sleep,
/// and a single wild reading would stay in the day's energy.
const PLAUSIBLE_POWER: std::ops::RangeInclusive<f32> = 0.0..=1500.0;
/// The key of the power row, next to those of the components.
pub const POWER: &str = "power";
/// What the library adds to a core's name for how far it is below its limit.
const DISTANCE: &str = " Distance to TjMax";
/// Where RAM starts to need attention. Modules leave their own warning at the 55° that
/// the sensors come with, which a game can reach with nothing wrong.
const RAM_WARNING: f32 = 65.0;
/// How far a sensor has to drop below its warning for that to be over at once, in °C.
const COOLED_BY: f32 = 3.0;
/// Readings come every second. A pause of more seconds than this shows in the history.
const MISSED: u64 = 5;
/// Samples without the CPU's power before its graphics count by themselves. The first
/// reading is always blank, because the library needs two to tell the power.
const CPU_SILENT: u32 = 10;
const DAY_MINUTES: i64 = 24 * 60;
/// Samples without a CPU temperature before something must be wrong.
const BLANK: u32 = 30;

#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
enum Message {
    Schema { admin: bool, hardware: Vec<HardwareDef>, sensors: Vec<SensorDef> },
    Values { v: Vec<Option<f32>> },
    Log { message: String },
}

#[derive(Deserialize)]
struct HardwareDef {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct SensorDef {
    id: String,
    hw: String,
    name: String,
    kind: String,
}

impl SensorDef {
    fn is(&self, kind: &str, name: &str) -> bool {
        self.kind == kind && self.name == name
    }
}

/// One sensor exactly as reported, for the diagnostics report.
pub struct RawSensor {
    /// Its number among the sensors of its kind, which is how the library ends its ID.
    pub number: String,
    pub name: String,
    pub kind: String,
    pub series: SeriesId,
}

pub struct RawHardware {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub sensors: Vec<RawSensor>,
}

/// How warm a sensor may get, in degrees Celsius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit {
    /// Where it starts to need attention.
    pub warn: f32,
    pub max: f32,
    /// What is usual for this kind of sensor, as the part gives no figure of its own.
    pub typical: bool,
}

impl Limit {
    /// Closeness of the warning. The same for every sensor, so that unlike parts compare.
    pub const WARNING: f32 = 0.8;
    /// Where closeness starts: about as cool as a part gets.
    const COLD: f32 = 20.0;

    fn new(warn: f32, max: f32) -> Self {
        // Reported figures can be anything, even the same.
        let max = max.max(Self::COLD + 2.0);
        Self { warn: warn.clamp(Self::COLD + 1.0, max - 1.0), max, typical: false }
    }

    fn typical(warn: f32, max: f32) -> Self {
        Self { typical: true, ..Self::new(warn, max) }
    }

    /// How close a reading comes: 0 when cold, `WARNING` at the warning, 1 at the limit.
    pub fn closeness(&self, celsius: f32) -> f32 {
        if celsius < self.warn {
            (celsius - Self::COLD) / (self.warn - Self::COLD) * Self::WARNING
        } else {
            Self::WARNING + (celsius - self.warn) / (self.max - self.warn) * (1.0 - Self::WARNING)
        }
    }
}

/// A sensor behind a component's figures.
#[derive(Clone, Debug)]
pub struct Probe {
    pub name: String,
    pub temp: SeriesId,
    /// Counts towards the average as well as the hottest and coolest.
    averaged: bool,
}

/// The sensor of a component that comes closest to its own limit.
#[derive(Clone, Copy, Debug)]
pub struct Closest<'a> {
    pub probe: &'a Probe,
    pub celsius: f32,
    pub limit: Limit,
}

impl Closest<'_> {
    pub fn closeness(&self) -> f32 {
        self.limit.closeness(self.celsius)
    }
}

/// A sensor line under a component: a temperature, a usage figure, or both.
#[derive(Clone, Debug)]
pub struct Row {
    /// Stable identity, used to remember graph selections.
    pub key: String,
    pub label: String,
    pub temp: Option<SeriesId>,
    pub usage: Option<SeriesId>,
    /// Shown on a line of their own under the row.
    pub extras: Vec<Extra>,
}

#[derive(Clone, Debug)]
pub struct Core {
    pub key: String,
    pub label: String,
    /// Intel has a sensor in each core. AMD mostly has one for each die.
    pub temp: Option<SeriesId>,
    pub usage: SeriesId,
    pub clock: Option<SeriesId>,
    pub power: Option<SeriesId>,
}

/// A CPU die: its temperature row and the cores on it.
#[derive(Clone, Debug)]
pub struct Die {
    pub row: Row,
    pub note: Option<String>,
    pub cores: Vec<Core>,
}

#[derive(Clone, Copy, Debug)]
pub enum Unit {
    Megahertz,
    Watts,
    Rpm,
}

#[derive(Clone, Debug)]
pub enum Extra {
    Reading { label: String, series: SeriesId, unit: Unit },
    /// Used and total, with the factor that converts them to gigabytes.
    Capacity { label: String, used: SeriesId, total: SeriesId, to_gb: f32 },
    /// A drive's used and free space, both in gigabytes.
    Space { free: SeriesId, total: SeriesId },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Cpu,
    Gpu,
    Memory,
    Storage,
    System,
}

#[derive(Clone, Debug)]
pub struct Component {
    pub key: String,
    /// What its energy is kept under. Graphics cards go by name, because `key` counts
    /// them, and taking one out would give its energy to the next.
    pub meter: String,
    pub kind: Kind,
    pub title: String,
    pub subtitle: String,
    /// Hottest sensor at each sample.
    pub high: SeriesId,
    /// Coolest sensor at each sample.
    pub low: SeriesId,
    /// Mean of the component's sensors at each sample.
    pub avg: SeriesId,
    pub usage: Option<SeriesId>,
    /// What all of it draws, in watts.
    pub power: Option<SeriesId>,
    /// The sensors behind those temperatures.
    pub probes: Vec<Probe>,
    pub rows: Vec<Row>,
    pub dies: Vec<Die>,
    pub extras: Vec<Extra>,
}

impl Component {
    pub fn has_details(&self) -> bool {
        !self.rows.is_empty() || !self.dies.is_empty() || !self.extras.is_empty()
    }

    /// What to call one of its parts away from its row. Those of a graphics card have
    /// plain names, such as "Core", which could be of anything.
    pub fn name_of(&self, part: &Part) -> String {
        if self.kind == Kind::Gpu { format!("{} {}", self.title, part.label) } else { part.label.to_owned() }
    }

    /// Everything in it that can go on the graph by itself.
    pub fn parts(&self) -> impl Iterator<Item = Part<'_>> {
        fn of_row(row: &Row) -> Part<'_> {
            Part { key: &row.key, label: &row.label, temp: row.temp, usage: row.usage, power: None }
        }
        fn of_core(core: &Core) -> Part<'_> {
            Part { key: &core.key, label: &core.label, temp: core.temp, usage: Some(core.usage), power: core.power }
        }
        let dies = self.dies.iter().flat_map(|die| std::iter::once(of_row(&die.row)).chain(die.cores.iter().map(of_core)));
        self.rows.iter().map(of_row).chain(dies)
    }
}

/// A sensor, die or core of a component.
pub struct Part<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub temp: Option<SeriesId>,
    pub usage: Option<SeriesId>,
    pub power: Option<SeriesId>,
}

/// What the PC draws, as far as its parts say.
#[derive(Clone, Debug)]
pub struct Power {
    /// The parts together.
    pub total: SeriesId,
    /// What they used in each sample together, in joules, and the seconds that it took.
    pub energy: SeriesId,
    clock: SeriesId,
    pub parts: Vec<PowerPart>,
    /// The processor, whose figure covers the graphics inside it.
    cpu: Option<SeriesId>,
    /// Samples in a row without that figure.
    cpu_silent: u32,
}

/// A component that says what it draws.
#[derive(Clone, Debug)]
pub struct PowerPart {
    /// As in its component.
    pub meter: String,
    pub kind: Kind,
    pub title: String,
    /// Watts that count in the total.
    pub series: SeriesId,
    /// Joules in each sample.
    pub energy: SeriesId,
    /// The sensor of graphics inside the processor. It only counts while the processor
    /// says nothing, or it would count twice.
    inside: Option<SeriesId>,
}

/// Progress of the updater. Versions are the release being offered.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading(String),
    Ready(String),
    Installing(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Starting,
    AwaitingConsent,
    Connected { elevated: bool },
    Lost(String),
}

enum Rule {
    Max(Vec<SeriesId>),
    Min(Vec<SeriesId>),
    Mean(Vec<SeriesId>),
    Sum(Vec<SeriesId>),
}

struct Derived {
    out: SeriesId,
    rule: Rule,
}

impl Derived {
    fn inputs(&self) -> &[SeriesId] {
        match &self.rule {
            Rule::Max(ids) | Rule::Min(ids) | Rule::Mean(ids) | Rule::Sum(ids) => ids,
        }
    }

    fn compute(&self, read: impl Fn(SeriesId) -> f32) -> f32 {
        let values = self.inputs().iter().map(|&id| read(id)).filter(|v| !v.is_nan());
        match self.rule {
            Rule::Max(_) => values.fold(f32::NAN, f32::max),
            Rule::Min(_) => values.fold(f32::NAN, f32::min),
            Rule::Sum(_) => values.fold(f32::NAN, |a, v| if a.is_nan() { v } else { a + v }),
            Rule::Mean(_) => {
                let (sum, count) = values.fold((0.0, 0), |(s, n), v| (s + v, n + 1));
                if count == 0 { f32::NAN } else { sum / count as f32 }
            }
        }
    }

    /// The same for a minute, of which the averages and the highest are known, but not
    /// what came at the same time. So this takes only one input at its highest, where a
    /// sum of all those could be more than there ever was.
    fn compute_minute(&self, read: impl Fn(SeriesId) -> Minute) -> Minute {
        let avg = self.compute(|id| read(id)[0]);
        let high = match self.rule {
            Rule::Max(_) | Rule::Min(_) => self.compute(|id| read(id)[1]),
            Rule::Mean(_) => avg,
            Rule::Sum(_) => avg + self.inputs().iter().map(|&id| read(id)[1] - read(id)[0]).fold(0.0, f32::max),
        };
        [avg, high]
    }
}

struct Binding {
    series: SeriesId,
    /// Readings outside this are thrown away.
    plausible: Option<std::ops::RangeInclusive<f32>>,
}

/// Works out a limit that the hardware reports through sensors of its own, given
/// their latest readings.
type ReadLimit = Box<dyn Fn(&dyn Fn(SeriesId) -> Option<f32>) -> Option<Limit> + Send>;

pub struct Monitor {
    pub link: Link,
    /// The helper has full access, as it said when it connected.
    elevated: bool,
    /// "Start with Windows" is on.
    pub autostart: bool,
    /// The driver that most temperatures are read through.
    pub pawnio: PawnIo,
    pub update: UpdateState,
    /// How the helper was started, for the diagnostics report.
    pub launch: &'static str,
    pub hardware: Vec<RawHardware>,
    pub components: Vec<Component>,
    /// Absent if no part says what it draws.
    pub power: Option<Power>,
    pub energy: Energy,
    pub history: History,
    pub recorder: Recorder,
    /// The saved readings, until they are too long ago to matter.
    past: Option<Past>,
    /// When the first readings came in.
    first: Option<Moment>,
    /// The minute in which the user cleared the history, by its number. What was saved
    /// until then stays away.
    pub cleared: Option<i64>,
    pub topology: Topology,
    letters: Vec<Letter>,
    /// The storage rows without those letters, in the library's order.
    drives: Vec<Row>,
    bindings: Vec<Binding>,
    /// When the last readings came in.
    last_values: Option<Instant>,
    cpu_temperatures: Vec<SeriesId>,
    /// Samples in a row without any of those.
    cpu_blank: u32,
    /// The CPU's clocks, and its power readings.
    cpu_activity: [Vec<SeriesId>; 2],
    derived: Vec<Derived>,
    /// What each temperature sensor is judged by. One without is only listed.
    limits: HashMap<SeriesId, Limit>,
    /// Limits that come from readings, and the sensors they are for.
    reported: Vec<(Vec<SeriesId>, ReadLimit)>,
}

impl Monitor {
    pub fn new(topology: Topology) -> Self {
        Self {
            link: Link::Starting,
            elevated: false,
            autostart: false,
            pawnio: PawnIo::Installed,
            update: UpdateState::Idle,
            launch: "not started",
            hardware: Vec::new(),
            components: Vec::new(),
            power: None,
            energy: Energy::default(),
            history: History::default(),
            recorder: Recorder::default(),
            past: None,
            first: None,
            cleared: None,
            topology,
            letters: Vec::new(),
            drives: Vec::new(),
            bindings: Vec::new(),
            last_values: None,
            cpu_temperatures: Vec::new(),
            cpu_blank: 0,
            cpu_activity: Default::default(),
            derived: Vec::new(),
            limits: HashMap::new(),
            reported: Vec::new(),
        }
    }

    /// Applies one line of the helper's stream.
    pub fn ingest(&mut self, line: &[u8]) {
        self.ingest_at(line, Instant::now(), Moment::now());
    }

    /// The same, as if it came in at another time.
    pub fn ingest_at(&mut self, line: &[u8], now: Instant, moment: Moment) {
        match serde_json::from_slice(line) {
            Ok(Message::Schema { admin, hardware, sensors }) => {
                self.elevated = admin;
                self.link = Link::Connected { elevated: admin };
                logfile::write(format!(
                    "Helper reports {} hardware items, {} sensors, admin={admin}",
                    hardware.len(),
                    sensors.len()
                ));
                self.apply_schema(&hardware, &sensors);
                self.look_back(moment);
            }
            Ok(Message::Values { v }) => {
                // They had stopped for a while, and are back.
                if matches!(self.link, Link::Starting) {
                    self.link = Link::Connected { elevated: self.elevated };
                }
                self.apply_values(&v, now, moment);
            }
            Ok(Message::Log { message }) => logfile::write(format!("Helper: {message}")),
            Err(e) => logfile::write(format!("Unreadable message from the helper: {e}")),
        }
    }

    fn apply_schema(&mut self, hardware: &[HardwareDef], sensors: &[SensorDef]) {
        let mut builder = Builder {
            history: &mut self.history,
            topology: &self.topology,
            hardware,
            sensors,
            derived: Vec::new(),
            components: Vec::new(),
            limits: HashMap::new(),
            reported: Vec::new(),
            integrated: Vec::new(),
        };
        builder.cpu();
        builder.gpus();
        builder.memory();
        builder.storage();
        builder.system();
        self.power = builder.power();
        let columns = builder.columns();
        let Builder { derived, components, limits, reported, .. } = builder;
        self.recorder.follow(columns);
        (self.components, self.derived, self.limits, self.reported) = (components, derived, limits, reported);
        let storage = self.components.iter().find(|component| component.kind == Kind::Storage);
        self.drives = storage.map_or(Vec::new(), |storage| storage.rows.clone());
        self.name_drives();
        self.hardware = hardware
            .iter()
            .map(|item| RawHardware {
                id: item.id.clone(),
                name: item.name.clone(),
                kind: item.kind.clone(),
                sensors: sensors
                    .iter()
                    .filter(|sensor| sensor.hw == item.id)
                    .map(|sensor| RawSensor {
                        number: sensor.id.rsplit('/').next().unwrap_or_default().to_owned(),
                        name: sensor.name.clone(),
                        kind: sensor.kind.clone(),
                        series: self.history.id(&sensor.id),
                    })
                    .collect(),
            })
            .collect();
        self.bindings = sensors
            .iter()
            .map(|sensor| Binding {
                series: self.history.id(&sensor.id),
                plausible: match sensor.kind.as_str() {
                    "Temperature" => Some(PLAUSIBLE_TEMP),
                    "Power" => Some(PLAUSIBLE_POWER),
                    _ => None,
                },
            })
            .collect();
        let cpus: Vec<&str> = hardware.iter().filter(|item| item.kind == "Cpu").map(|item| item.id.as_str()).collect();
        let [temperatures, clocks, powers] = ["Temperature", "Clock", "Power"].map(|kind| {
            let of_kind = |sensor: &&SensorDef| sensor.kind == kind && cpus.contains(&sensor.hw.as_str());
            // The bus runs at its speed whatever the CPU does.
            let sensors = sensors.iter().filter(of_kind).filter(|sensor| sensor.name != "Bus Speed");
            sensors.map(|sensor| self.history.id(&sensor.id)).collect::<Vec<_>>()
        });
        (self.cpu_temperatures, self.cpu_activity) = (temperatures, [clocks, powers]);
        self.cpu_blank = 0;
    }

    /// Takes in the saved readings, for the history to go on from.
    pub fn remember(&mut self, past: Past, now: Moment) {
        self.past = Some(past);
        self.look_back(now);
    }

    /// Puts the saved minutes of the last day before the history. Again when other parts
    /// come in, because the first list can be short of what takes long to find.
    fn look_back(&mut self, now: Moment) {
        self.past.take_if(|_| !self.history.can_look_back());
        let (Some(past), false) = (&self.past, self.components.is_empty()) else { return };
        let start = self.first.unwrap_or(now).number();
        // The clock may have been set back since.
        let cleared = self.cleared.filter(|&cleared| cleared <= now.number()).unwrap_or(i64::MIN);
        let known = || past.minutes().filter(|&minute| minute > cleared && minute <= start);
        // The app may have been closed in the same minute.
        let end = if known().any(|minute| minute == start) { start + 1 } else { start };
        let Some(first) = known().filter(|&minute| minute >= end - DAY_MINUTES).min() else { return };

        let count = self.history.count();
        let mut minutes = vec![vec![NOTHING; (end - first) as usize]; count];
        let saved: Vec<_> = self.recorder.headings().filter_map(|(name, id)| Some((id, past.place(&name)?))).collect();
        for (index, minute) in (first..end).enumerate() {
            let mut now = vec![NOTHING; count];
            saved.iter().for_each(|&(id, place)| now[id] = past.cell(minute, place));
            if let Some(Power { parts, cpu: Some(cpu), .. }) = &self.power
                && now[*cpu][0].is_nan()
            {
                parts.iter().filter_map(|part| Some((part.series, part.inside?))).for_each(|(id, inside)| now[id] = now[inside]);
            }
            for rule in &self.derived {
                // Some of these are on record themselves.
                if now[rule.out][0].is_nan() {
                    now[rule.out] = rule.compute_minute(|id| now[id]);
                }
            }
            if let Some(power) = &self.power {
                // Watts are joules by the second.
                power.parts.iter().for_each(|part| now[part.energy] = now[part.series]);
                now[power.energy] = now[power.total];
                now[power.clock] = [1.0; 2];
            }
            minutes.iter_mut().zip(now).for_each(|(series, value)| series[index] = value);
        }
        self.history.look_back(&minutes);
        let there = known().filter(|&minute| minute >= first).count();
        logfile::write(format!("The history goes on from {there} saved minutes, of the last {}", end - first));
    }

    pub fn set_letters(&mut self, letters: Vec<Letter>) {
        self.letters = letters;
        self.name_drives();
    }

    /// Puts its letters before the name of each drive, and the drives in that order, with
    /// those without a letter last. Only on show: the saved readings would get other columns
    /// whenever a letter changes.
    fn name_drives(&mut self) {
        let Some(storage) = self.components.iter_mut().find(|component| component.kind == Kind::Storage) else { return };
        let letters_of = |row: &Row| {
            // The number is in the sensor's ID, as in "t:/nvme/3/temperature/0".
            let drive = row.key.split('/').nth(2).and_then(|number| number.parse::<u32>().ok());
            self.letters.iter().filter(move |(_, on)| Some(*on) == drive).map(|(letter, _)| *letter)
        };
        storage.rows.clone_from(&self.drives);
        // Rows of one drive stay together, because equal ones keep their order.
        storage.rows.sort_by_key(|row| letters_of(row).next().map_or((true, ' '), |letter| (false, letter)));
        for row in &mut storage.rows {
            let letters: String = letters_of(row).map(|letter| format!("{letter}: ")).collect();
            row.label.insert_str(0, &letters);
        }
        storage.probes = probes(&storage.rows);
    }

    fn apply_values(&mut self, values: &[Option<f32>], now: Instant, moment: Moment) {
        self.first.get_or_insert(moment);
        // The PC slept, or the helper was gone. The time counts, or the last five minutes
        // would go back to before that.
        let passed = self.last_values.replace(now).map_or(Duration::ZERO, |last| now - last);
        let missed = passed.as_secs();
        if missed > MISSED {
            self.history.skip(missed as usize - 1);
        }
        for (binding, value) in self.bindings.iter().zip(values) {
            let Some(value) = value else { continue };
            if binding.plausible.as_ref().is_none_or(|plausible| plausible.contains(value)) {
                self.history.set(binding.series, *value);
            }
        }
        // One core can rest at 0, but not all of them at once.
        for sensors in &self.cpu_activity {
            if !sensors.iter().any(|&sensor| self.history.pending(sensor) > 0.0) {
                sensors.iter().for_each(|&sensor| self.history.set(sensor, f32::NAN));
            }
        }
        let is_blank = |sensor: &SeriesId| self.history.pending(*sensor).is_nan();
        self.cpu_blank = if self.cpu_temperatures.iter().all(is_blank) { self.cpu_blank + 1 } else { 0 };
        if let Some(Power { parts, cpu: Some(cpu), cpu_silent, .. }) = &mut self.power {
            *cpu_silent = if self.history.pending(*cpu).is_nan() { *cpu_silent + 1 } else { 0 };
            for part in parts.iter().filter(|_| *cpu_silent >= CPU_SILENT) {
                if let Some(sensor) = part.inside {
                    self.history.set(part.series, self.history.pending(sensor));
                }
            }
        }
        for rule in &self.derived {
            self.history.set(rule.out, rule.compute(|id| self.history.pending(id)));
        }
        let read = |id: SeriesId| Some(self.history.pending(id)).filter(|value| !value.is_nan());
        for (sensors, limit) in &self.reported {
            if let Some(limit) = limit(&read) {
                self.limits.extend(sensors.iter().map(|&sensor| (sensor, limit)));
            }
        }
        // Nobody knows what the parts drew while nothing came in.
        let seconds = if missed > MISSED { 1.0 } else { passed.as_secs_f64() };
        if let Some(power) = &self.power {
            for part in &power.parts {
                let joules = f64::from(self.history.pending(part.series)) * seconds;
                if joules > 0.0 {
                    self.energy.add(moment.day, &part.meter, joules / 3600.0);
                }
                self.history.set(part.energy, joules as f32);
            }
            self.history.set(power.energy, self.history.pending(power.total) * seconds as f32);
            self.history.set(power.clock, seconds as f32);
        }
        self.recorder.take(&self.history, moment);
        self.history.commit();
    }

    pub fn is_connected(&self) -> bool {
        matches!(self.link, Link::Connected { .. })
    }

    /// The driver would give more readings than there are now.
    pub fn lacks_driver(&self) -> bool {
        self.link == Link::Connected { elevated: true } && self.pawnio != PawnIo::Installed
    }

    /// Everything is there to read the CPU's temperature, and still none comes.
    pub fn cpu_stays_blank(&self) -> bool {
        self.link == Link::Connected { elevated: true } && self.pawnio == PawnIo::Installed && self.cpu_blank >= BLANK
    }

    /// Watt-hours used in the last `seconds`, as far as the readings go, by a series of joules.
    pub fn used(&self, energy: SeriesId, seconds: u32) -> f64 {
        let Some(power) = &self.power else { return 0.0 };
        self.history.series(energy).sum(self.history.series(power.clock), seconds) / 3600.0
    }

    /// Without `now` while nothing comes in: an old reading looks just like a live one.
    pub fn stats(&self, series: SeriesId, seconds: u32) -> Stats {
        let stats = self.history.series(series).stats(seconds);
        Stats { now: stats.now.filter(|_| self.is_connected()), ..stats }
    }

    pub fn latest(&self, series: SeriesId) -> Option<f32> {
        self.history.series(series).latest().filter(|_| self.is_connected())
    }

    pub fn limit(&self, sensor: SeriesId) -> Option<Limit> {
        self.limits.get(&sensor).copied()
    }

    /// The sensor that comes closest to its own limit, going by the readings that
    /// `read` gives. The hottest is not always the one: a hard disk at 60° is in more
    /// trouble than an SSD at 70°.
    pub fn closest<'m>(&self, component: &'m Component, read: impl Fn(SeriesId) -> Option<f32>) -> Option<Closest<'m>> {
        let probes = component.probes.iter();
        let read = |probe| Some(Closest { probe, celsius: read(probe.temp)?, limit: self.limit(probe.temp)? });
        probes.filter_map(read).max_by(|a, b| a.closeness().total_cmp(&b.closeness()))
    }

    /// The sensor to warn about, if any. It has to average past its warning for ten
    /// seconds, because a healthy processor jumps by ten degrees whenever it boosts.
    pub fn trouble<'m>(&self, component: &'m Component) -> Option<Closest<'m>> {
        let settled = |id: SeriesId| {
            let warn = self.limit(id)?.warn;
            let still = self.latest(id)? >= warn - COOLED_BY;
            self.history.series(id).sustained().filter(|&settled| still && settled >= warn)
        };
        let closest = self.closest(component, settled)?;
        Some(Closest { celsius: self.latest(closest.probe.temp)?, ..closest })
    }

    /// How close the sensors behind the average come to their limits, on average.
    pub fn average_closeness(&self, component: &Component) -> Option<f32> {
        let averaged = component.probes.iter().filter(|probe| probe.averaged);
        let closeness = averaged.filter_map(|probe| Some(self.limit(probe.temp)?.closeness(self.latest(probe.temp)?)));
        let (sum, count) = closeness.fold((0.0, 0), |(sum, count), value| (sum + value, count + 1));
        (count > 0).then_some(sum / count as f32)
    }
}

struct Builder<'a> {
    history: &'a mut History,
    topology: &'a Topology,
    hardware: &'a [HardwareDef],
    sensors: &'a [SensorDef],
    derived: Vec<Derived>,
    components: Vec<Component>,
    limits: HashMap<SeriesId, Limit>,
    reported: Vec<(Vec<SeriesId>, ReadLimit)>,
    /// Keys of the graphics that are part of the processor.
    integrated: Vec<String>,
}

impl<'a> Builder<'a> {
    fn of(&self, hardware: &HardwareDef) -> Vec<&'a SensorDef> {
        self.sensors.iter().filter(|s| s.hw == hardware.id).collect()
    }

    fn find(&mut self, hardware: &HardwareDef, kind: &str, name: &str) -> Option<SeriesId> {
        let sensor = self.of(hardware).into_iter().find(|s| s.is(kind, name))?;
        Some(self.history.id(&sensor.id))
    }

    fn derive(&mut self, key: &str, rule: Rule) -> SeriesId {
        let out = self.history.id(key);
        self.derived.push(Derived { out, rule });
        out
    }

    /// The hottest, coolest and average of some sensors.
    fn figures(&mut self, key: &str, probes: &[Probe]) -> [SeriesId; 3] {
        let of = |averaged: bool| probes.iter().filter(|probe| probe.averaged || !averaged).map(|probe| probe.temp).collect();
        let rules = [("high", Rule::Max(of(false))), ("low", Rule::Min(of(false))), ("avg", Rule::Mean(of(true)))];
        rules.map(|(figure, rule)| self.derive(&format!("{key}/{figure}"), rule))
    }

    /// A limit for sensors, which holds until `report` has a better one.
    fn judge(&mut self, probes: &[Probe], limit: Limit) {
        self.limits.extend(probes.iter().map(|probe| (probe.temp, limit)));
    }

    fn report(&mut self, probes: &[Probe], limit: impl Fn(&dyn Fn(SeriesId) -> Option<f32>) -> Option<Limit> + Send + 'static) {
        self.reported.push((probes.iter().map(|probe| probe.temp).collect(), Box::new(limit)));
    }

    fn temp_row(&mut self, sensor: &SensorDef, label: String) -> Row {
        Row {
            key: format!("t:{}", sensor.id),
            label,
            temp: Some(self.history.id(&sensor.id)),
            usage: None,
            extras: Vec::new(),
        }
    }

    fn reading(&mut self, hw: &HardwareDef, kind: &str, name: &str, label: &str, unit: Unit) -> Option<Extra> {
        let series = self.find(hw, kind, name)?;
        Some(Extra::Reading { label: label.into(), series, unit })
    }

    /// The average is of the dies on AMD, and of the cores on Intel. The control value
    /// that AMD's fans follow and Intel's package sensor count towards the high, and
    /// only stand in for the average when there is nothing else.
    fn cpu(&mut self) {
        let Some(hw) = self.hardware.iter().find(|h| h.kind == "Cpu") else { return };

        let mut rows = Vec::new();
        let mut die_temps: BTreeMap<usize, Row> = BTreeMap::new();
        let mut distances = Vec::new();
        for sensor in self.of(hw).into_iter().filter(|s| s.kind == "Temperature") {
            if is_summary(&sensor.name) {
                continue;
            }
            // Intel reports each core's margin below TjMax as a Temperature sensor;
            // it is a distance, not a reading, so it must not count towards the figures.
            if let Some(core) = sensor.name.strip_suffix(DISTANCE) {
                let core = self.find(hw, "Temperature", core);
                distances.extend(core.map(|core| (core, self.history.id(&sensor.id))));
                continue;
            }
            if let Some(die) = ccd_number(&sensor.name) {
                let row = self.temp_row(sensor, format!("CCD{die}"));
                die_temps.insert(die, row);
            } else {
                let label = match sensor.name.as_str() {
                    "Core (Tctl/Tdie)" | "Core (Tctl)" => "Tctl",
                    "Core (Tdie)" => "Tdie",
                    name => name,
                };
                rows.push(self.temp_row(sensor, label.to_owned()));
            }
        }

        let mut probes = probes(die_temps.values());
        let has_tdie = rows.iter().any(|row| row.label == "Tdie");
        for row in &rows {
            let averaged = match row.label.as_str() {
                // Where Tdie comes separately, Tctl is that plus up to 27° for the fans.
                "Tctl" if has_tdie => continue,
                "Tctl" | "CPU Package" => false,
                "Tdie" | "CPU Core" | "CPU Cores" => true,
                name if name.contains("Core #") => true,
                // Listed only: without knowing what it is, it could be anything.
                _ => continue,
            };
            probes.extend(probe(row).map(|probe| Probe { averaged, ..probe }));
        }
        if !probes.iter().any(|probe| probe.averaged) {
            probes.iter_mut().for_each(|probe| probe.averaged = true);
        }
        let [high, low, avg] = self.figures("cpu", &probes);
        self.judge(&probes, cpu_limit(&hw.name));
        if !distances.is_empty() {
            // The two add up to the limit, whichever core they are from.
            self.report(&probes, move |read| {
                distances.iter().find_map(|&(core, distance)| Some(ten_below(read(core)? + read(distance)?)))
            });
        }

        let dies = self.cpu_dies(hw, &die_temps);
        rows.extend(die_temps.into_values());
        // The dies and cores show their own.
        let cores = dies.iter().flat_map(|die| &die.cores).filter_map(|core| core.temp);
        let shown: Vec<SeriesId> = dies.iter().filter_map(|die| die.row.temp).chain(cores).collect();
        rows.retain(|row| !row.temp.is_some_and(|temp| shown.contains(&temp)));
        let usage = self.find(hw, "Load", "CPU Total");
        // "Package" is AMD; Intel names the same figure "CPU Package".
        let power = self.find(hw, "Power", "Package").or_else(|| self.find(hw, "Power", "CPU Package"));
        let extras = [
            power.map(|series| Extra::Reading { label: "Package".into(), series, unit: Unit::Watts }),
            self.reading(hw, "Clock", "Cores (Average Effective)", "Avg clock", Unit::Megahertz),
        ];
        self.components.push(Component {
            key: "cpu".into(),
            meter: "cpu".into(),
            kind: Kind::Cpu,
            title: "CPU".into(),
            subtitle: short_cpu_name(&hw.name),
            high,
            low,
            avg,
            usage,
            power,
            probes,
            rows,
            dies,
            extras: extras.into_iter().flatten().collect(),
        });
    }

    /// The cores by die, as far as the sensors and the L3 caches tell. Since Zen 3 a die
    /// has one cache, and before that it had two, each for half of its cores.
    fn cpu_dies(&mut self, hw: &HardwareDef, temps: &BTreeMap<usize, Row>) -> Vec<Die> {
        let caches = &self.topology.l3;
        // How many caches go together. None if they don't fit the dies, for one group of cores.
        let together = match temps.len() {
            0 => Some(1),
            dies => (!caches.is_empty() && caches.len().is_multiple_of(dies)).then_some(caches.len() / dies),
        };
        let mut groups: BTreeMap<usize, Vec<(usize, Vec<SeriesId>)>> = BTreeMap::new();
        for (core, series) in self.cpu_threads(hw) {
            let processor = self.topology.cores.get(core).and_then(|c| c.first().copied());
            let cache = processor.and_then(|p| self.topology.l3_of(p)).unwrap_or(0);
            groups.entry(together.map_or(0, |together| cache / together)).or_default().push((core, series));
        }

        let sizes = |group: usize| -> Vec<u32> {
            let of_group = caches.chunks(together.unwrap_or(caches.len()).max(1)).nth(group);
            of_group.unwrap_or_default().iter().map(|cache| cache.size_mb).collect()
        };
        let total = |group: &usize| sizes(*group).iter().sum::<u32>();
        let smallest = groups.keys().map(total).min();
        let split = groups.len() > 1;

        let mut dies = Vec::new();
        for (group, members) in groups {
            let number = group + 1;
            let cores = members.iter().map(|(core, series)| self.core(hw, *core, series.clone())).collect();
            let all: Vec<SeriesId> = members.iter().flat_map(|(_, s)| s.iter().copied()).collect();
            let usage = self.derive(&format!("die/{number}/usage"), Rule::Mean(all));

            // The sensors are numbered by position, and not every position has a die.
            let sensor = together.and_then(|_| temps.values().nth(group)).cloned();
            let mut row = sensor.unwrap_or_else(|| Row {
                key: format!("die:{number}"),
                // AMD calls the cores around an L3 cache a CCX.
                label: if split && !hw.name.contains("Intel") { format!("CCX{number}") } else { "Cores".to_owned() },
                temp: None,
                usage: None,
                extras: Vec::new(),
            });
            row.usage = Some(usage);

            let sizes = sizes(group);
            let note = sizes.first().filter(|&&size| size > 0).map(|size| {
                let same = sizes.iter().all(|other| other == size);
                let size = match sizes.len() {
                    1 => size.to_string(),
                    count if same => format!("{count} × {size}"),
                    _ => sizes.iter().map(u32::to_string).collect::<Vec<_>>().join(" + "),
                };
                let stacked = hw.name.contains("X3D") && smallest.is_some_and(|smallest| total(&group) > smallest);
                format!("{size} MB L3{}", if stacked { " · V-Cache" } else { "" })
            });
            dies.push(Die { row, note, cores });
        }
        dies
    }

    fn core(&mut self, hw: &HardwareDef, core: usize, threads: Vec<SeriesId>) -> Core {
        let n = core + 1;
        let name = format!("Core #{n}");
        let effective = format!("{name} (Effective)");
        let clock = self
            .find(hw, "Clock", &effective)
            .or_else(|| self.find(hw, "Clock", &name))
            .or_else(|| Some(self.nth_core(hw, "Clock", core)?.0));
        let power = self.find(hw, "Power", &format!("{name} (SMU)")).or_else(|| self.find(hw, "Power", &name));
        let (temp, label) = match self.find(hw, "Temperature", &name) {
            Some(temp) => (Some(temp), None),
            None => self.nth_core(hw, "Temperature", core).unzip(),
        };
        Core {
            key: format!("core:{n}"),
            label: label.unwrap_or_else(|| format!("Core {n}")),
            temp,
            usage: self.derive(&format!("core/{n}/usage"), Rule::Mean(threads)),
            clock,
            power,
        }
    }

    /// The clock or temperature of a core on Intel, and what to call that core. They are
    /// named `CPU Core #n`, `P-Core #n` or `E-Core #n`, with one for each core, in order.
    /// AMD's `Core #n` is found by its number, and can be missing.
    fn nth_core(&mut self, hw: &HardwareDef, kind: &str, core: usize) -> Option<(SeriesId, String)> {
        let is_core = |s: &&SensorDef| {
            s.kind == kind && s.name.contains("Core #") && !s.name.starts_with("Core #") && !s.name.ends_with(DISTANCE)
        };
        let sensor = self.of(hw).into_iter().filter(is_core).nth(core)?;
        Some((self.history.id(&sensor.id), core_name(&sensor.name)))
    }

    /// Per-thread load sensors, grouped by physical core. The library names them
    /// either `CPU Core #c Thread #t` or, on this generation, `CPU Core #<logical>`.
    fn cpu_threads(&mut self, hw: &HardwareDef) -> BTreeMap<usize, Vec<SeriesId>> {
        let mut threads: BTreeMap<usize, Vec<SeriesId>> = BTreeMap::new();
        // When any load sensor carries a `Thread #` suffix the library numbers them by
        // core (`CPU Core #c` and `CPU Core #c Thread #t`), including single-thread cores
        // such as Intel's E-cores; otherwise the number is the logical processor.
        let numbered_by_core = self.of(hw).iter().any(|s| s.kind == "Load" && s.name.contains("Thread"));
        for sensor in self.of(hw).into_iter().filter(|s| s.kind == "Load") {
            let Some(rest) = sensor.name.strip_prefix("CPU Core #") else { continue };
            let Some(number) = leading_number(rest) else { continue };
            let core = if numbered_by_core {
                number - 1
            } else {
                self.topology.core_of(number - 1).unwrap_or(number - 1)
            };
            threads.entry(core).or_default().push(self.history.id(&sensor.id));
        }
        threads
    }

    fn gpus(&mut self) {
        let gpus: Vec<_> = self
            .hardware
            .iter()
            .filter(|h| h.kind.starts_with("Gpu"))
            .filter(|h| self.of(h).iter().any(|s| s.kind == "Temperature" || s.is("Load", "GPU Core")))
            .collect();

        for (index, hw) in gpus.iter().enumerate() {
            let sensors = self.of(hw);
            let mut rows = Vec::new();
            for sensor in sensors.iter().filter(|s| s.kind == "Temperature") {
                let label = sensor.name.strip_prefix("GPU ").unwrap_or(&sensor.name).to_owned();
                rows.push(self.temp_row(sensor, label));
            }
            let key = format!("gpu{index}");
            let probes = probes(&rows);
            let [high, low, avg] = self.figures(&key, &probes);
            for probe in &probes {
                // The hot spot and the memory are made to run hotter than the rest of the chip.
                let limit = if probe.name == "Core" { Limit::typical(85.0, 90.0) } else { Limit::typical(95.0, 105.0) };
                self.judge(std::slice::from_ref(probe), limit);
            }
            let usage = self.find(hw, "Load", "GPU Core").or_else(|| self.find(hw, "Load", "D3D 3D"));

            let mut extras = Vec::new();
            // Of the whole card, if that is among them: others are for the chip or the plug.
            let powers = || sensors.iter().filter(|s| s.kind == "Power");
            let whole = ["GPU Total", "GPU Package"].iter().find_map(|name| powers().find(|s| s.name == *name));
            let power = whole.or_else(|| powers().next()).map(|s| self.history.id(&s.id));
            extras.extend(power.map(|series| Extra::Reading { label: "Power".into(), series, unit: Unit::Watts }));
            if hw.id.starts_with("/gpu-intel-integrated") || (hw.kind == "GpuAmd" && is_inside_cpu(&hw.name)) {
                self.integrated.push(key.clone());
            }
            extras.extend(self.reading(hw, "Clock", "GPU Core", "Clock", Unit::Megahertz));
            if let (Some(used), Some(total)) = (
                self.find(hw, "SmallData", "GPU Memory Used"),
                self.find(hw, "SmallData", "GPU Memory Total"),
            ) {
                extras.push(Extra::Capacity { label: "VRAM".into(), used, total, to_gb: 1.0 / 1024.0 });
            }
            // The fastest, whatever the library calls them: they can stop one by one.
            let fans: Vec<_> = sensors.iter().filter(|s| s.kind == "Fan").map(|s| self.history.id(&s.id)).collect();
            if !fans.is_empty() {
                let series = self.derive(&format!("{key}/fan"), Rule::Max(fans));
                extras.push(Extra::Reading { label: "Fan".into(), series, unit: Unit::Rpm });
            }

            let same = gpus[..index].iter().filter(|other| other.name == hw.name).count();
            self.components.push(Component {
                key,
                meter: if same > 0 { format!("{} ({})", hw.name, same + 1) } else { hw.name.clone() },
                kind: Kind::Gpu,
                title: if gpus.len() > 1 { format!("GPU {}", index + 1) } else { "GPU".into() },
                subtitle: hw.name.replace("AMD Radeon ", "").replace("NVIDIA GeForce ", ""),
                high,
                low,
                avg,
                usage,
                power,
                probes,
                rows,
                dies: Vec::new(),
                extras,
            });
        }
    }

    fn memory(&mut self) {
        let Some(total_hw) = self.hardware.iter().find(|h| h.id == "/ram") else { return };

        let mut rows = Vec::new();
        let dimms: Vec<_> = self.hardware.iter().filter(|h| h.id.starts_with("/memory/dimm")).collect();
        for hw in &dimms {
            let first = rows.len();
            for sensor in self.of(hw).into_iter().filter(|s| s.kind == "Temperature" && s.name.starts_with("DIMM")) {
                rows.push(self.temp_row(sensor, sensor.name.replace('#', "")));
            }
            let own = probes(&rows[first..]);
            self.judge(&own, Limit::typical(RAM_WARNING, 85.0));
            let warn = self.find(hw, "Temperature", "Thermal Sensor High Limit");
            let max = self.find(hw, "Temperature", "Thermal Sensor Critical High Limit");
            if let (Some(warn), Some(max)) = (warn, max) {
                self.report(&own, move |read| Some(Limit::new(read(warn)?.max(RAM_WARNING), read(max)?)));
            }
        }

        let probes = probes(&rows);
        let [high, low, avg] = self.figures("ram", &probes);
        let usage = self.find(total_hw, "Load", "Memory");

        let mut extras = Vec::new();
        if let (Some(used), Some(free)) = (
            self.find(total_hw, "Data", "Memory Used"),
            self.find(total_hw, "Data", "Memory Available"),
        ) {
            let total = self.derive("ram/total", Rule::Sum(vec![used, free]));
            extras.push(Extra::Capacity { label: "In use".into(), used, total, to_gb: 1.0 });
        }

        let subtitle = match dimms.first() {
            Some(hw) => format!("{} × {}", dimms.len(), short_dimm_name(&hw.name)),
            None => "System memory".into(),
        };
        self.components.push(Component {
            key: "ram".into(),
            meter: "ram".into(),
            kind: Kind::Memory,
            title: "RAM".into(),
            subtitle,
            high,
            low,
            avg,
            usage,
            power: None,
            probes,
            rows,
            dies: Vec::new(),
            extras,
        });
    }

    fn storage(&mut self) {
        let drives: Vec<_> = self.hardware.iter().filter(|h| h.kind == "Storage").collect();
        if drives.is_empty() {
            return;
        }

        let mut rows = Vec::new();
        let mut activity = Vec::new();
        for hw in &drives {
            let name = hw.name.trim();
            let drive_usage = self.find(hw, "Load", "Total Activity");
            activity.extend(drive_usage);
            let free = self.find(hw, "Data", "Free Space");
            let total = self.find(hw, "Data", "Total Space");
            let space: Vec<_> = free.zip(total).map(|(free, total)| Extra::Space { free, total }).into_iter().collect();
            let first = rows.len();
            let temps = self
                .of(hw)
                .into_iter()
                .filter(|s| s.kind == "Temperature" && !s.name.contains("Warning") && !s.name.contains("Critical"));
            for (index, sensor) in temps.enumerate() {
                let label = if index == 0 { name.to_owned() } else { format!("{name} · sensor {}", index + 1) };
                let mut row = self.temp_row(sensor, label);
                row.usage = if index == 0 { drive_usage } else { None };
                rows.push(row);
            }
            // Under the drive's last row, so it doesn't split a drive's sensors.
            if rows.len() > first {
                rows.last_mut().unwrap().extras = space;
            }
            // A drive's limits go for its main sensor. Others can be anywhere inside, and hotter by design.
            let main = probes(rows.get(first));
            if hw.id.starts_with("/nvme") {
                self.judge(&main, Limit::typical(70.0, 80.0));
                let warn = self.find(hw, "Temperature", "Warning Temperature");
                let max = self.find(hw, "Temperature", "Critical Temperature");
                if let Some(max) = max {
                    self.report(&main, move |read| {
                        let max = read(max)?;
                        Some(Limit::new(warn.and_then(read).unwrap_or(max - 10.0), max))
                    });
                }
            } else if hw.id.starts_with("/hdd") {
                self.judge(&main, Limit::typical(50.0, 60.0));
            } else {
                self.judge(&main, Limit::typical(60.0, 70.0));
            }
        }

        let probes = probes(&rows);
        let [high, low, avg] = self.figures("storage", &probes);
        // The busiest drive, as Task Manager shows it: a mean lets idle drives hide a saturated one.
        let usage = (!activity.is_empty()).then(|| self.derive("storage/usage", Rule::Max(activity)));
        self.components.push(Component {
            key: "storage".into(),
            meter: "storage".into(),
            kind: Kind::Storage,
            title: "Storage".into(),
            subtitle: format!("{} drive{}", drives.len(), if drives.len() == 1 { "" } else { "s" }),
            high,
            low,
            avg,
            usage,
            power: None,
            probes,
            rows,
            dies: Vec::new(),
            extras: Vec::new(),
        });
    }

    /// What the parts draw together. Graphics inside the processor are in its own figure.
    fn power(&mut self) -> Option<Power> {
        let cpu = self.components.iter().find(|c| c.kind == Kind::Cpu).and_then(|c| c.power);
        let history = &mut *self.history;
        let mut parts = Vec::new();
        for component in &self.components {
            let Some(sensor) = component.power else { continue };
            let meter = &component.meter;
            let inside = (cpu.is_some() && self.integrated.contains(&component.key)).then_some(sensor);
            parts.push(PowerPart {
                meter: meter.clone(),
                kind: component.kind,
                title: component.title.clone(),
                series: if inside.is_some() { history.id(&format!("{meter}/power")) } else { sensor },
                energy: history.id(&format!("{meter}/energy")),
                inside,
            });
        }
        if parts.is_empty() {
            return None;
        }
        let [energy, clock] = ["power/energy", "power/clock"].map(|key| history.id(key));
        let total = self.derive("power/total", Rule::Sum(parts.iter().map(|part| part.series).collect()));
        Some(Power { total, energy, clock, parts, cpu, cpu_silent: 0 })
    }

    /// What goes on record: every temperature but those of single cores, and what each
    /// component does as a whole.
    fn columns(&self) -> Vec<Column> {
        let mut columns = Vec::new();
        for component in &self.components {
            let title = &component.title;
            let mut add = |name: String, unit, series, peak, decimals| columns.push(Column { name, unit, series, peak, decimals });
            for row in component.rows.iter().chain(component.dies.iter().map(|die| &die.row)) {
                if let Some(temp) = row.temp {
                    add(format!("{title} {}", row.label.replace(" · ", " ")), "C", temp, true, 1);
                }
            }
            if let Some(usage) = component.usage {
                add(title.clone(), "%", usage, true, 0);
            }
            if let Some(power) = component.power {
                add(title.clone(), "W", power, true, 1);
            }
            for extra in &component.extras {
                match extra {
                    Extra::Reading { label, series, unit: Unit::Rpm } => add(format!("{title} {label}"), "RPM", *series, false, 0),
                    Extra::Reading { label, series, unit: Unit::Megahertz } => {
                        add(format!("{title} {label}"), "MHz", *series, false, 0);
                    }
                    _ => {}
                }
            }
        }
        columns
    }

    /// Motherboard sensors. All are listed, but only those on the board itself count.
    fn system(&mut self) {
        // On many ASUS boards a second chip has the sensors of the board itself.
        let is_chip = |h: &&HardwareDef| ["SuperIO", "EmbeddedController"].contains(&h.kind.as_str());
        let chips: Vec<_> = self.hardware.iter().filter(is_chip).collect();
        if chips.is_empty() {
            return;
        }
        let board = self.hardware.iter().find(|h| h.kind == "Motherboard").map_or("", |h| h.name.as_str());

        let mut rows = Vec::new();
        let mut extras = Vec::new();
        let mut counted: Vec<Probe> = Vec::new();
        for hw in &chips {
            for sensor in self.of(hw) {
                let label = board_label(board, &sensor.id).unwrap_or_else(|| sensor.name.replace('#', ""));
                match sensor.kind.as_str() {
                    "Temperature" => {
                        let row = self.temp_row(sensor, label.clone());
                        if is_board_part(&label) {
                            counted.extend(probe(&row));
                        }
                        rows.push(row);
                    }
                    "Fan" => {
                        let series = self.history.id(&sensor.id);
                        extras.push(Extra::Reading { label, series, unit: Unit::Rpm });
                    }
                    _ => {}
                }
            }
        }

        let [high, low, avg] = self.figures("system", &counted);
        self.judge(&counted, Limit::typical(70.0, 90.0));
        self.components.push(Component {
            key: "system".into(),
            meter: "system".into(),
            kind: Kind::System,
            title: "System".into(),
            subtitle: board.replace("Gigabyte ", ""),
            high,
            low,
            avg,
            usage: None,
            power: None,
            probes: counted,
            rows,
            dies: Vec::new(),
            extras,
        });
    }
}

/// Whether AMD graphics are part of the processor. Those are called "Radeon(TM) Graphics",
/// "Radeon 780M Graphics" or "Radeon(TM) RX Vega 11 Graphics". Some cards end that way too,
/// such as "Radeon (TM) RX 480 Graphics", but have a number after RX or WX.
fn is_inside_cpu(name: &str) -> bool {
    let words: Vec<&str> = name.split_whitespace().collect();
    let is_card = words.windows(2).any(|pair| ["RX", "WX"].contains(&pair[0]) && pair[1].starts_with(|c: char| c.is_ascii_digit()));
    name.ends_with("Graphics") && !is_card
}

fn probe(row: &Row) -> Option<Probe> {
    Some(Probe { name: row.label.clone(), temp: row.temp?, averaged: true })
}

fn probes<'r>(rows: impl IntoIterator<Item = &'r Row>) -> Vec<Probe> {
    rows.into_iter().filter_map(probe).collect()
}

/// Whether a motherboard sensor is named after a part of the board. The CPU has its own row.
/// The rest are inputs for something to connect to, with names such as "Temperature 3" or
/// "Auxiliary", and can read a steady 118° when nothing is.
fn is_board_part(label: &str) -> bool {
    const PARTS: [&str; 12] =
        ["Motherboard", "System", "Chipset", "PCH", "bridge", "VRM", "VREG", "MOS", "SoC", "PCI", "M2", "M.2"];
    !label.contains("CPU") && (label == "EC" || PARTS.iter().any(|part| label.contains(part)))
}

fn ten_below(max: f32) -> Limit {
    Limit::new(max - 10.0, max)
}

/// What a processor should stay under, unless it reports that itself, as Intel's do.
/// AMD's figures are "Max. Operating Temperature (Tjmax)" in its specifications.
fn cpu_limit(name: &str) -> Limit {
    let model = name.split(' ').find(|word| word.len() >= 4 && word.is_char_boundary(4) && word[..4].parse::<u32>().is_ok());
    let known = match model {
        _ if !name.contains("Ryzen") => None,
        Some(model) if name.contains("Threadripper") => model.starts_with(['1', '2']).then_some(68.0),
        Some(model) if model.starts_with('7') && model.ends_with("X3D") => Some(89.0),
        Some("5500" | "5700X" | "5800X" | "5900X" | "5950X" | "5600X3D" | "5700X3D" | "5800X3D") => Some(90.0),
        Some("5600X") => Some(95.0),
        Some("2700X") => Some(85.0),
        Some(model) if model.starts_with(['7', '9']) && ["", "X", "X3D"].contains(&&model[4..]) => Some(95.0),
        _ => None,
    };
    let usual = if name.contains("Intel") { 100.0 } else { 95.0 };
    known.map_or(Limit { typical: true, ..ten_below(usual) }, ten_below)
}

/// "CPU Core #3" becomes "Core 3", and "P-Core #3" becomes "P-Core 3".
fn core_name(sensor: &str) -> String {
    sensor.trim_start_matches("CPU ").replace('#', "")
}

fn is_summary(name: &str) -> bool {
    matches!(name, "CCDs Max (Tdie)" | "CCDs Average (Tdie)" | "Core Max" | "Core Average")
}

fn ccd_number(name: &str) -> Option<usize> {
    leading_number(name.strip_prefix("CCD")?)
}

fn leading_number(text: &str) -> Option<usize> {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    text[..end].parse().ok().filter(|&n| n > 0)
}

fn short_cpu_name(name: &str) -> String {
    name.replace("AMD ", "").replace("Intel ", "").replace(" Processor", "")
}

/// "A-DATA Technology - AX5U6000C3032G-BLABK (#1)" becomes "A-DATA AX5U6000C3032G-BLABK".
fn short_dimm_name(name: &str) -> String {
    let name = name.split(" (#").next().unwrap_or(name);
    name.replace(" Technology", "").replace(" - ", " ")
}

/// The library has no label table for this exact board, but the X870/X870E AORUS
/// boards it does know all share one, and the readings here line up with it
/// (the third input tracks Tctl to within a degree).
fn board_label(board: &str, sensor: &str) -> Option<String> {
    if !(board.contains("X870") && board.contains("AORUS")) {
        return None;
    }
    let label = match sensor.strip_prefix("/lpc/")? {
        "it8696e/0/temperature/0" => "System 1",
        "it8696e/0/temperature/1" => "Chipset",
        "it8696e/0/temperature/2" => "CPU socket",
        "it8696e/0/temperature/3" => "PCIe x16",
        "it8696e/0/temperature/4" => "VRM MOS",
        "it8696e/0/temperature/5" => "EC",
        "it87952e/0/temperature/0" => "PCIe x4",
        "it87952e/0/temperature/1" => "External 2",
        "it87952e/0/temperature/2" => "System 2",
        "it8696e/0/fan/0" => "CPU fan",
        "it8696e/0/fan/1" => "Sys fan 1",
        "it8696e/0/fan/2" => "Sys fan 2",
        "it8696e/0/fan/3" => "Sys fan 3",
        "it8696e/0/fan/4" => "CPU opt fan",
        "it87952e/0/fan/0" => "Sys fan 5",
        "it87952e/0/fan/1" => "Sys fan 6",
        "it87952e/0/fan/2" => "Sys fan 4",
        _ => return None,
    };
    Some(label.to_owned())
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
