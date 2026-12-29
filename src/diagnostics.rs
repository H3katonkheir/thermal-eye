//! The report behind "Copy details": what someone can paste when asking for help.
//!
//! It lists hardware names and readings, which is what is needed to debug a sensor,
//! and scrubs the username and PC name. Drive serial numbers are never collected.
//! What it says about the hardware is enough to make a test of: see `replay`.

use std::fmt::Write;

use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::core::{PCWSTR, w};

use crate::driver::{self, PawnIo};
use crate::logfile;
use crate::model::{Link, Monitor};
use crate::update;

const DAY: u32 = 24 * 60 * 60;

fn windows_value(name: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 128];
    let mut size = size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
            name,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    status.is_ok().then(|| String::from_utf16_lossy(&buffer[..(size as usize / 2).saturating_sub(1)]))
}

pub fn windows_version() -> String {
    let release = windows_value(w!("DisplayVersion")).unwrap_or_default();
    let build = windows_value(w!("CurrentBuild")).unwrap_or_else(|| "unknown".into());
    format!("Windows {release} build {build}").replace("  ", " ")
}

fn is_installed() -> bool {
    let root = std::env::var_os("ProgramFiles");
    let exe = std::env::current_exe().ok();
    root.zip(exe).is_some_and(|(root, exe)| exe.starts_with(root))
}

/// "0-7,16" for those logical processors.
fn spans(processors: &[usize]) -> String {
    let runs = processors.chunk_by(|a, b| a + 1 == *b).map(|run| match run {
        [one] => one.to_string(),
        run => format!("{}-{}", run[0], run[run.len() - 1]),
    });
    runs.collect::<Vec<_>>().join(",")
}

/// The library's ID for a device, up to where some continue with a path from Windows.
fn plain(id: &str) -> &str {
    let end = id.find(|c: char| !c.is_ascii_alphanumeric() && !"/-_".contains(c)).unwrap_or(id.len());
    id[..end].trim_end_matches('/')
}

fn link_text(link: &Link) -> String {
    match link {
        Link::Starting => "starting".into(),
        Link::AwaitingConsent => "waiting for permission".into(),
        Link::Connected { elevated: true } => "connected, full access".into(),
        Link::Connected { elevated: false } => "connected, limited (not elevated)".into(),
        Link::Lost(reason) => format!("lost: {reason}"),
    }
}

pub fn report(monitor: &Monitor) -> String {
    let mut app = String::new();
    let install = if is_installed() { "installed" } else { "portable" };
    let _ = writeln!(app, "Thermal Eye {} ({install})", update::CURRENT_VERSION);
    let _ = writeln!(app, "{}", windows_version());
    let _ = writeln!(app, "Sensors: {}, started via {}", link_text(&monitor.link), monitor.launch);
    let pawnio = match PawnIo::find() {
        PawnIo::Missing => "not installed".to_owned(),
        _ => driver::pawnio_version().unwrap_or_else(|| "installed".to_owned()),
    };
    let _ = writeln!(app, "PawnIO driver: {pawnio}");
    let _ = writeln!(app, "Start with Windows: {}", if monitor.autostart { "on" } else { "off" });
    let _ = writeln!(app, "Update status: {:?}", monitor.update);
    let log = logfile::recent().join("\n");
    // The hardware goes as it is. Taking out a short name could break up any other word.
    format!("{}{}\nRecent log:\n{}\n", logfile::scrub(&app), hardware(monitor), logfile::scrub(&log))
}

fn hardware(monitor: &Monitor) -> String {
    let mut text = String::new();
    let cores: Vec<_> = monitor.topology.cores.iter().map(|core| spans(core)).collect();
    let caches = monitor.topology.l3.iter().map(|cache| format!("{} MB for {}", cache.size_mb, spans(&cache.processors)));
    let _ = writeln!(text, "Cores: {}", cores.join(" "));
    let _ = writeln!(text, "L3 caches: {}", caches.collect::<Vec<_>>().join("; "));

    // Without the helper, which is when a report is most likely, the last readings still help.
    let _ = writeln!(text, "\n{}:", if monitor.is_connected() { "Sensors now" } else { "Last readings" });
    let counted: Vec<_> = monitor.components.iter().flat_map(|component| &component.probes).map(|probe| probe.temp).collect();
    for hardware in &monitor.hardware {
        let _ = writeln!(text, "[{}] {} ({})", hardware.kind, hardware.name.trim(), plain(&hardware.id));
        for sensor in &hardware.sensors {
            let history = monitor.history.series(sensor.series);
            let id = format!("{}/{}", sensor.kind, sensor.number);
            let value = history.latest().map_or("no reading".to_owned(), |v| format!("{v:.2}"));
            let _ = write!(text, "  {id:<14}  {:<34}  {value}", sensor.name);
            if sensor.kind == "Temperature" && !counted.contains(&sensor.series) {
                let _ = write!(text, "   not counted");
            }
            // Most limits are what is usual. Whether they suit this PC shows in how often it passes them.
            if let Some(limit) = monitor.limit(sensor.series) {
                let source = if limit.typical { "typical" } else { "known" };
                let highest = history.stats(DAY).high.map_or("-".to_owned(), |v| format!("{v:.0}"));
                let past = history.seconds_from(limit.warn);
                let _ = write!(
                    text,
                    "   warning {:.0}, limit {:.0} ({source}), 24h max {highest}, {past} s past warning in 1h",
                    limit.warn, limit.max
                );
            }
            let _ = writeln!(text);
        }
    }
    text
}

/// Shows again what a report says, so that a test can use the one from someone's PC.
#[cfg(test)]
pub fn replay(report: &str) -> Monitor {
    use crate::topology::{L3Domain, Topology};
    use serde_json::json;

    fn processors(spans: &str) -> Vec<usize> {
        let run = |run: &str| {
            let (first, last) = run.split_once('-').unwrap_or((run, run));
            first.parse().unwrap()..=last.parse().unwrap()
        };
        spans.split(',').flat_map(run).collect()
    }

    let mut topology = Topology::default();
    let (mut hardware, mut sensors, mut values) = (Vec::new(), Vec::new(), Vec::new());
    let mut hw = String::new();
    for line in report.lines().take_while(|line| *line != "Recent log:") {
        if let Some(cores) = line.strip_prefix("Cores: ") {
            topology.cores = cores.split_whitespace().map(processors).collect();
        } else if let Some(caches) = line.strip_prefix("L3 caches: ") {
            let caches = caches.split("; ").filter_map(|cache| cache.split_once(" MB for "));
            let caches = caches.map(|(size, spans)| L3Domain { processors: processors(spans), size_mb: size.parse().unwrap() });
            topology.l3 = caches.collect();
        } else if let Some((kind, rest)) = line.strip_prefix('[').and_then(|line| line.split_once("] ")) {
            let (name, id) = rest.trim_end_matches(')').rsplit_once(" (").unwrap();
            hw = id.to_owned();
            hardware.push(json!({ "id": hw, "name": name, "type": kind }));
        } else if line.starts_with("  ") {
            let columns: Vec<_> = line.split("  ").map(str::trim).filter(|column| !column.is_empty()).collect();
            let [sensor, name, value, ..] = columns[..] else { panic!("what is {line:?}?") };
            let (kind, _) = sensor.split_once('/').unwrap();
            sensors.push(json!({ "id": format!("{hw}/{}", sensor.to_lowercase()), "hw": hw, "name": name, "kind": kind }));
            values.push(value.parse::<f32>().ok());
        }
    }
    let mut monitor = Monitor::new(topology);
    let schema = json!({ "t": "schema", "admin": true, "hardware": hardware, "sensors": sensors });
    for line in [schema, json!({ "t": "values", "v": values })] {
        monitor.ingest(line.to_string().as_bytes());
    }
    monitor
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::UpdateState;
    use crate::topology::Topology;

    const SCHEMA: &[u8] = include_bytes!("../tests/fixtures/schema.json");

    fn monitor() -> Monitor {
        let mut monitor = Monitor::new(Topology::default());
        monitor.ingest(SCHEMA);
        monitor
    }

    #[test]
    fn the_report_names_the_hardware_and_says_what_has_no_reading() {
        let report = report(&monitor());
        assert!(report.contains("AMD Ryzen 9 9950X3D"));
        assert!(report.contains("Core (Tctl/Tdie)"));
        assert!(report.contains("no reading"));
        assert!(report.contains("connected, full access"));
    }

    #[test]
    fn the_report_says_how_each_temperature_sits_against_its_limit() {
        let mut monitor = monitor();
        let tctl = monitor.components[0].probes.iter().find(|probe| probe.name == "Tctl").unwrap().temp;
        for celsius in [60.0, 86.0, 91.0] {
            monitor.history.set(tctl, celsius);
            monitor.history.commit();
        }
        let report = report(&monitor);
        let line = report.lines().find(|line| line.contains("Core (Tctl/Tdie)")).unwrap();
        assert!(line.ends_with("91.00   warning 85, limit 95 (known), 24h max 91, 2 s past warning in 1h"), "{line}");
        assert!(report.contains("(typical)"));
    }

    #[test]
    fn what_a_report_says_is_enough_to_show_the_same_again() {
        use crate::topology::L3Domain;
        let mut monitor = Monitor::new(Topology {
            cores: (0..12).map(|core| vec![core * 2, core * 2 + 1]).chain((24..32).map(|core| vec![core])).collect(),
            l3: vec![
                L3Domain { processors: (0..16).collect(), size_mb: 96 },
                L3Domain { processors: (16..31).chain([33]).collect(), size_mb: 32 },
            ],
        });
        monitor.ingest(SCHEMA);
        let sensors = monitor.hardware.iter().map(|hardware| hardware.sensors.len()).sum();
        let values: Vec<_> = (0..sensors).map(|sensor| (sensor % 5 > 0).then_some(20.0 + sensor as f32 / 4.0)).collect();
        monitor.ingest(serde_json::json!({ "t": "values", "v": values }).to_string().as_bytes());

        let report = report(&monitor);
        assert!(report.contains("L3 caches: 96 MB for 0-15; 32 MB for 16-30,33\n"));
        let again = replay(&report);
        assert_eq!(hardware(&again), hardware(&monitor));
        assert_eq!(format!("{:?}", again.components), format!("{:?}", monitor.components));
    }

    #[test]
    fn the_report_keeps_the_last_readings_once_the_helper_has_stopped() {
        let mut monitor = monitor();
        let tctl = monitor.components[0].high;
        monitor.history.set(monitor.components[0].probes[0].temp, 48.0);
        monitor.history.commit();
        monitor.link = Link::Lost("The sensor helper stopped".into());
        assert_eq!(monitor.latest(tctl), None);
        let report = report(&monitor);
        assert!(report.contains("48.00") && report.contains("Last readings") && !report.contains("Sensors now"));
    }

    #[test]
    fn the_report_never_contains_the_username_or_pc_name() {
        let path = format!(r"C:\Users\{}\thing", std::env::var("USERNAME").unwrap());
        logfile::write(format!("opened {path}"));
        let mut monitor = monitor();
        monitor.update = UpdateState::Failed(format!("Could not write {path}"));
        // A short name can well be part of what some device is called.
        let report = report(&monitor).replace(&hardware(&monitor), "").to_lowercase();
        for variable in ["USERNAME", "COMPUTERNAME"] {
            let value = std::env::var(variable).unwrap().to_lowercase();
            assert!(!report.contains(&value), "{variable} leaked");
        }
    }

    #[test]
    fn the_windows_version_is_readable() {
        assert!(windows_version().contains("build "));
        assert!(!windows_version().contains("unknown"));
    }
}
