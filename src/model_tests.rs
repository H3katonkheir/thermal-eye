use super::*;
use crate::day::Day;
use crate::diagnostics::replay;
use crate::topology::L3Domain;

/// The sensor list reported by the machine this was built on.
const SCHEMA: &[u8] = include_bytes!("../tests/fixtures/schema.json");

const TCTL: &str = "/amdcpu/0/temperature/2";
const CCD1: &str = "/amdcpu/0/temperature/3";
const CCD2: &str = "/amdcpu/0/temperature/4";
const NVME: &str = "/nvme/3/temperature/0";
const NVME_WARNING: &str = "/nvme/3/temperature/10";
const NVME_LIMIT: &str = "/nvme/3/temperature/11";
const HARD_DISK: &str = "/hdd/1/temperature/0";

/// 16 cores with two threads each, on one 96 MB and one 32 MB L3 domain.
fn topology() -> Topology {
    Topology {
        cores: (0..16).map(|core| vec![core * 2, core * 2 + 1]).collect(),
        l3: vec![
            L3Domain { processors: (0..16).collect(), size_mb: 96 },
            L3Domain { processors: (16..32).collect(), size_mb: 32 },
        ],
    }
}

fn sensor_ids() -> Vec<String> {
    let schema: serde_json::Value = serde_json::from_slice(SCHEMA).unwrap();
    schema["sensors"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect()
}

fn monitor() -> Monitor {
    let mut monitor = Monitor::new(topology());
    monitor.ingest(SCHEMA);
    monitor
}

/// Sends one sample with the given sensors set and the rest unavailable.
fn sample(monitor: &mut Monitor, readings: &[(&str, f32)]) {
    let ids = sensor_ids();
    let mut values = vec![None; ids.len()];
    for (id, value) in readings {
        let index = ids.iter().position(|s| s == id).unwrap_or_else(|| panic!("no sensor {id}"));
        values[index] = Some(*value);
    }
    let line = serde_json::json!({ "t": "values", "v": values }).to_string();
    monitor.ingest(line.as_bytes());
}

fn component<'m>(monitor: &'m Monitor, key: &str) -> &'m Component {
    monitor.components.iter().find(|c| c.key == key).unwrap()
}

#[test]
fn groups_hardware_into_components_and_skips_the_sensorless_igpu() {
    let monitor = monitor();
    let keys: Vec<_> = monitor.components.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["cpu", "gpu0", "ram", "storage", "system"]);
    assert_eq!(component(&monitor, "cpu").subtitle, "Ryzen 9 9950X3D");
    assert_eq!(component(&monitor, "gpu0").subtitle, "RX 9070 XT");
    assert_eq!(component(&monitor, "gpu0").title, "GPU");
}

#[test]
fn cores_sit_on_their_die_and_the_larger_cache_is_marked() {
    let monitor = monitor();
    let dies = &component(&monitor, "cpu").dies;
    assert_eq!(dies.len(), 2);
    assert_eq!(dies[0].cores.len(), 8);
    assert_eq!(dies[1].cores[0].label, "Core 9");
    assert_eq!(dies[0].note.as_deref(), Some("96 MB L3 · V-Cache"));
    assert_eq!(dies[1].note.as_deref(), Some("32 MB L3"));
}

#[test]
fn clocks_and_power_are_missing_if_all_of_them_read_zero() {
    let mut monitor = monitor();
    let core = |monitor: &Monitor, die: usize| component(monitor, "cpu").dies[die].cores[0].clone();
    let (first, last) = (core(&monitor, 0), core(&monitor, 1));
    let latest = |monitor: &Monitor, id: Option<SeriesId>| monitor.latest(id.unwrap());
    let read = |monitor: &mut Monitor, clock: f32, power: f32| {
        sample(monitor, &[("/amdcpu/0/clock/4", clock), ("/amdcpu/0/clock/20", 0.0), ("/amdcpu/0/power/1", power)]);
    };

    // As without the driver.
    read(&mut monitor, 0.0, 0.0);
    assert_eq!([first.clock, last.clock, first.power].map(|id| latest(&monitor, id)), [None; 3]);

    // A core at rest while another works.
    read(&mut monitor, 4200.0, 7.5);
    assert_eq!([first.clock, last.clock, first.power].map(|id| latest(&monitor, id)), [Some(4200.0), Some(0.0), Some(7.5)]);
}

#[test]
fn core_usage_averages_its_two_threads() {
    let mut monitor = monitor();
    // Logical processors 0 and 1 share physical core 1.
    sample(&mut monitor, &[("/amdcpu/0/load/2", 10.0), ("/amdcpu/0/load/3", 30.0)]);
    let core = &component(&monitor, "cpu").dies[0].cores[0];
    assert_eq!(monitor.latest(core.usage), Some(20.0));
}

#[test]
fn tctl_raises_the_cpu_high_but_is_not_averaged_with_the_dies() {
    let mut monitor = monitor();
    sample(&mut monitor, &[(TCTL, 70.0), (CCD1, 40.0), (CCD2, 50.0)]);
    let cpu = component(&monitor, "cpu");
    assert_eq!(monitor.latest(cpu.high), Some(70.0));
    assert_eq!(monitor.latest(cpu.avg), Some(45.0));
    assert_eq!(monitor.latest(cpu.low), Some(40.0));
}

#[test]
fn a_zero_reading_means_no_data_not_zero_degrees() {
    let mut monitor = monitor();
    sample(&mut monitor, &[(TCTL, 0.0)]);
    let cpu = component(&monitor, "cpu");
    assert_eq!(monitor.latest(cpu.high), None);
    assert!(!monitor.history.series(cpu.rows[0].temp.unwrap()).has_data());
}

#[test]
fn system_lists_the_cpu_socket_but_leaves_it_out_of_its_figures() {
    let mut monitor = monitor();
    sample(&mut monitor, &[
        ("/lpc/it8696e/0/temperature/2", 99.0),
        ("/lpc/it8696e/0/temperature/4", 50.0),
        ("/lpc/it8696e/0/temperature/0", 30.0),
    ]);
    let system = component(&monitor, "system");
    assert_eq!(monitor.latest(system.high), Some(50.0));
    assert_eq!(monitor.latest(system.avg), Some(40.0));
    let labels: Vec<_> = system.rows.iter().map(|r| r.label.as_str()).collect();
    assert!(labels.contains(&"CPU socket") && labels.contains(&"VRM MOS"));
}

#[test]
fn ram_shows_only_dimm_readings_and_adopts_the_limits_they_report() {
    let mut monitor = monitor();
    assert_eq!(component(&monitor, "ram").rows.len(), 2);
    assert_eq!(limit(&monitor, "ram", "DIMM 1"), Limit::typical(65.0, 85.0), "until it says");
    let mut report = |warn: f32, max: f32| {
        sample(&mut monitor, &[("/memory/dimm/1/temperature/3", warn), ("/memory/dimm/1/temperature/5", max)]);
        limit(&monitor, "ram", "DIMM 1")
    };
    assert_eq!(report(55.0, 85.0), Limit::new(65.0, 85.0), "what sensors come with is no warning to act on");
    assert_eq!(report(70.0, 95.0), Limit::new(70.0, 95.0));
    assert!(limit(&monitor, "ram", "DIMM 3").typical, "a module speaks for itself only");
}

/// What the sensor of that name is judged by.
fn limit(monitor: &Monitor, key: &str, name: &str) -> Limit {
    let probe = component(monitor, key).probes.iter().find(|probe| probe.name == name).unwrap_or_else(|| panic!("no {name}"));
    monitor.limit(probe.temp).unwrap()
}

/// The name, reading and limit of the sensor that a component is warned about.
fn trouble(monitor: &Monitor, key: &str) -> Option<(String, f32, f32)> {
    let sensor = monitor.trouble(component(monitor, key))?;
    Some((sensor.probe.name.clone(), sensor.celsius, sensor.limit.max))
}

#[test]
fn each_sensor_is_judged_by_its_own_limit() {
    let mut monitor = monitor();
    let warm = [(NVME, 70.0), (NVME_WARNING, 84.0), (NVME_LIMIT, 89.0), (HARD_DISK, 62.0)];
    (0..10).for_each(|_| sample(&mut monitor, &warm));
    let storage = component(&monitor, "storage");
    assert_eq!(monitor.latest(storage.high), Some(70.0), "the SSD is warmer");
    assert_eq!(trouble(&monitor, "storage"), Some(("WDC WD40EZRX-00SPEB0".into(), 62.0, 60.0)), "but fine, unlike the hard disk");
    assert_eq!(limit(&monitor, "storage", "KINGSTON SKC3000S1024G"), Limit::new(84.0, 89.0));
    // It can sit anywhere in the drive, so the drive's limits say nothing about it.
    let second = storage.probes.iter().find(|probe| probe.name.ends_with("sensor 2")).unwrap();
    assert_eq!(monitor.limit(second.temp), None);

    assert_eq!(limit(&monitor, "gpu0", "Core"), Limit::typical(85.0, 90.0));
    assert_eq!(limit(&monitor, "gpu0", "Hot Spot"), Limit::typical(95.0, 105.0));
    assert_eq!(limit(&monitor, "storage", "ADATA SU630"), Limit::typical(60.0, 70.0));
    assert_eq!(limit(&monitor, "system", "VRM MOS"), Limit::typical(70.0, 90.0));
}

#[test]
fn a_warning_waits_for_the_heat_to_last_and_ends_once_it_is_over() {
    let mut monitor = monitor();
    let mut tctl = |celsius: f32, seconds: usize| {
        (0..seconds).for_each(|_| sample(&mut monitor, &[(TCTL, celsius)]));
        trouble(&monitor, "cpu").is_some()
    };
    assert!(!tctl(50.0, 20) && !tctl(94.0, 5), "a boost is not trouble");
    assert!(tctl(94.0, 5));
    assert!((0..4).all(|_| tctl(84.0, 1) && tctl(85.0, 1)), "hovering does not make it flicker");
    assert!(!tctl(60.0, 1), "cooled down");
    assert!(!tctl(50.0, 20) && tctl(86.0, 10));
    assert!(!tctl(84.0, 20), "stayed under its warning");
}

#[test]
fn clearing_the_history_does_not_call_off_a_warning() {
    let mut monitor = monitor();
    (0..10).for_each(|_| sample(&mut monitor, &[(TCTL, 90.0)]));
    let cleared = monitor.history.clear();
    assert!(trouble(&monitor, "cpu").is_some());
    monitor.history.restore(cleared);
    assert!(trouble(&monitor, "cpu").is_some());
}

#[test]
fn nothing_is_current_while_the_helper_is_not_connected() {
    let mut monitor = monitor();
    (0..10).for_each(|_| sample(&mut monitor, &[(TCTL, 90.0)]));
    let high = component(&monitor, "cpu").high;
    assert_eq!(monitor.latest(high), Some(90.0));
    monitor.link = Link::Lost("gone".into());
    let stats = monitor.stats(high, 60);
    assert_eq!((monitor.latest(high), stats.now, stats.high), (None, None, Some(90.0)));
    assert_eq!(trouble(&monitor, "cpu"), None);
}

#[test]
fn time_without_readings_counts_as_time() {
    let mut monitor = monitor();
    let start = Instant::now();
    let read = |monitor: &mut Monitor, seconds: u64, celsius: f32| {
        let values: Vec<_> = sensor_ids().iter().map(|_| Some(celsius)).collect();
        monitor.apply_values(&values, start + std::time::Duration::from_secs(seconds), Moment::now());
    };
    // A minute of heat, eight hours of sleep, and cool again.
    (0..60).for_each(|second| read(&mut monitor, second, 90.0));
    read(&mut monitor, 8 * 3600, 40.0);
    let high = component(&monitor, "cpu").high;
    assert_eq!(monitor.stats(high, 300).high, Some(40.0), "that was last night");
    assert_eq!(monitor.stats(high, 6 * 3600).high, Some(40.0));
    assert_eq!(monitor.stats(high, 24 * 3600).high, Some(90.0));

    // A helper that takes its time has missed nothing.
    monitor.history.clear();
    (0..20).for_each(|sample| read(&mut monitor, 8 * 3600 + 5 * sample, 50.0));
    let points = monitor.history.series(high).points(60, 60, false);
    assert_eq!(points.iter().filter(|point| !point.is_nan()).count(), 21);
}

#[test]
fn a_cpu_without_any_temperature_is_noticed_after_a_while() {
    let mut monitor = monitor();
    monitor.link = Link::Connected { elevated: true };
    (0..BLANK - 1).for_each(|_| sample(&mut monitor, &[(TCTL, 0.0), (NVME, 40.0)]));
    assert!(!monitor.cpu_stays_blank(), "it can take a moment");
    sample(&mut monitor, &[(NVME, 40.0)]);
    assert!(monitor.cpu_stays_blank());

    monitor.pawnio = PawnIo::Missing;
    assert!(!monitor.cpu_stays_blank(), "that says enough");
    monitor.pawnio = PawnIo::Installed;
    monitor.link = Link::Connected { elevated: false };
    assert!(!monitor.cpu_stays_blank(), "so does that");
    monitor.link = Link::Connected { elevated: true };
    sample(&mut monitor, &[(CCD1, 40.0)]);
    assert!(!monitor.cpu_stays_blank());
}

#[test]
fn closeness_puts_every_warning_in_the_same_place() {
    for limit in [Limit::new(84.0, 89.0), Limit::typical(50.0, 60.0), ten_below(100.0)] {
        assert_eq!((limit.closeness(20.0), limit.closeness(limit.warn), limit.closeness(limit.max)), (0.0, Limit::WARNING, 1.0));
        assert!(limit.closeness(limit.warn - 1.0) < Limit::WARNING && limit.closeness(limit.max + 5.0) > 1.0);
    }
    // Whatever a part reports has to give some scale.
    for (warn, max) in [(80.0, 80.0), (90.0, 85.0), (1.0, 1.0), (1.0, 85.0)] {
        let limit = Limit::new(warn, max);
        assert!(limit.warn < limit.max && limit.closeness(45.0).is_finite(), "{warn} and {max} became {limit:?}");
    }
}

#[test]
fn processors_get_the_limit_their_maker_gives() {
    let ryzen = |name: &str| {
        let limit = cpu_limit(&format!("AMD Ryzen {name}"));
        (limit.max, limit.typical)
    };
    assert_eq!(ryzen("9 9950X3D"), (95.0, false));
    assert_eq!(ryzen("7 7800X3D 8-Core Processor"), (89.0, false));
    assert_eq!(ryzen("7 5800X3D"), (90.0, false));
    assert_eq!(ryzen("5 5600X"), (95.0, false));
    assert_eq!(ryzen("Threadripper 2950X"), (68.0, false));
    for unknown in ["AI 9 HX 370", "9 7945HX", "Threadripper 7980X", "7 3700X", "Z1 Extreme"] {
        assert_eq!(ryzen(unknown), (95.0, true), "{unknown}");
    }
    assert_eq!(cpu_limit("Intel Core i5-13600K"), Limit::typical(90.0, 100.0));
}

#[test]
fn drives_have_their_letters_before_their_names_and_go_by_them() {
    let mut monitor = monitor();
    let plain = rows(&monitor, "storage").join("|");
    // The library ends this name in a space.
    assert!(plain.ends_with("|ADATA SU630"), "{plain}");
    let keys = |monitor: &Monitor| component(monitor, "storage").rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>();
    let mut sorted = keys(&monitor);
    sorted.sort();

    // A stick on a drive without sensors, two letters on one drive, and a drive without any.
    monitor.set_letters(vec![('C', 3), ('D', 0), ('E', 1), ('G', 1), ('H', 7)]);
    let named = [
        "C: KINGSTON SKC3000S1024G",
        "C: KINGSTON SKC3000S1024G · sensor 2",
        "D: ADATA SU630",
        "E: G: WDC WD40EZRX-00SPEB0",
        "WDC WD1003FZEX-00MK2A0",
    ];
    assert_eq!(rows(&monitor, "storage"), named);
    assert_eq!(component(&monitor, "storage").probes.iter().map(|probe| probe.name.as_str()).collect::<Vec<_>>(), named);
    let mut after = keys(&monitor);
    after.sort();
    assert_eq!(after, sorted, "the graph remembers drives by these");
    let spaces = component(&monitor, "storage").rows.iter().map(|row| row.extras.len());
    assert_eq!(spaces.collect::<Vec<_>>(), [0, 1, 1, 1, 1], "each under its own drive");

    monitor.ingest(SCHEMA);
    assert_eq!(rows(&monitor, "storage"), named, "also with a fresh helper");
    monitor.set_letters(Vec::new());
    assert_eq!(rows(&monitor, "storage").join("|"), plain);
}

#[test]
fn storage_ignores_threshold_sensors_and_shows_the_busiest_drive() {
    let mut monitor = monitor();
    sample(&mut monitor, &[
        ("/nvme/3/load/53", 95.0),
        ("/hdd/1/load/53", 0.0),
        ("/hdd/2/load/53", 0.0),
        ("/ssd/0/load/53", 0.0),
    ]);
    let storage = component(&monitor, "storage");
    assert!(!storage.rows.iter().any(|r| r.key.contains("temperature/10")));
    assert_eq!(monitor.latest(storage.usage.unwrap()), Some(95.0));
}

#[test]
fn a_problem_reported_by_the_helper_reaches_the_log() {
    let mut monitor = monitor();
    monitor.ingest(br#"{"t":"log","message":"IOException: driver went away"}"#);
    assert!(crate::logfile::recent().iter().any(|line| line.ends_with("Helper: IOException: driver went away")));
    assert!(monitor.components.len() == 5, "the stream carries on");
}

#[test]
fn history_survives_the_sensor_list_being_announced_again() {
    let mut monitor = monitor();
    sample(&mut monitor, &[(CCD1, 40.0)]);
    monitor.ingest(SCHEMA);
    sample(&mut monitor, &[(CCD1, 60.0)]);
    let high = component(&monitor, "cpu").high;
    assert_eq!(monitor.stats(high, 60).high, Some(60.0));
    assert_eq!(monitor.stats(high, 60).avg, Some(50.0));
}

// ---- Other people's hardware: regression tests from the 0.3.4 readiness audit ----

/// Builds a monitor for one hardware item from `(name, kind, value)` sensors, using
/// the same schema-then-values stream the helper would send.
fn one_pc(kind: &str, id: &str, name: &str, topology: Topology, sensors: &[(String, String, f32)]) -> Monitor {
    let defs: Vec<_> = sensors
        .iter()
        .enumerate()
        .map(|(i, (n, k, _))| serde_json::json!({ "id": format!("{id}/{i}"), "hw": id, "name": n, "kind": k }))
        .collect();
    let schema = serde_json::json!({
        "t": "schema",
        "admin": true,
        "hardware": [{ "id": id, "name": name, "type": kind }],
        "sensors": defs,
    });
    let values: Vec<_> = sensors.iter().map(|(_, _, v)| *v).collect();
    let mut monitor = Monitor::new(topology);
    monitor.ingest(schema.to_string().as_bytes());
    monitor.ingest(serde_json::json!({ "t": "values", "v": values }).to_string().as_bytes());
    monitor
}

/// An Intel sensor list in LibreHardwareMonitor's names: `p` two-thread P-cores and
/// `e` single-thread E-cores, with every core and the package reading `temp`. Each
/// core also reports its margin below TjMax, which the library files as a temperature.
fn intel(p: usize, e: usize, temp: f32, p_load: f32, e_load: f32) -> Monitor {
    let core_name = |i: usize| -> String {
        if e == 0 {
            format!("CPU Core #{}", i + 1)
        } else if i < p {
            format!("P-Core #{}", i + 1)
        } else {
            format!("E-Core #{}", i + 1 - p)
        }
    };
    let mut s: Vec<(String, String, f32)> = Vec::new();
    for i in 0..p + e {
        if i < p {
            for t in 1..=2 {
                s.push((format!("CPU Core #{} Thread #{t}", i + 1), "Load".into(), p_load));
            }
        } else {
            s.push((format!("CPU Core #{}", i + 1), "Load".into(), e_load));
        }
    }
    s.push(("CPU Total".into(), "Load".into(), 5.0));
    s.push(("Core Max".into(), "Temperature".into(), temp));
    s.push(("Core Average".into(), "Temperature".into(), temp));
    for i in 0..p + e {
        s.push((core_name(i), "Temperature".into(), temp));
    }
    s.push(("CPU Package".into(), "Temperature".into(), temp));
    for i in 0..p + e {
        s.push((format!("{} Distance to TjMax", core_name(i)), "Temperature".into(), 100.0 - temp));
    }
    s.push(("Bus Speed".into(), "Clock".into(), 100.0));
    for i in 0..p + e {
        s.push((core_name(i), "Clock".into(), 1000.0 + i as f32));
    }
    s.push(("CPU Package".into(), "Power".into(), 65.0));

    let mut next = 0;
    let cores: Vec<Vec<usize>> = (0..p + e)
        .map(|i| {
            let threads = if i < p { 2 } else { 1 };
            let v = (next..next + threads).collect();
            next += threads;
            v
        })
        .collect();
    let topology = Topology { cores, l3: vec![L3Domain { processors: (0..next).collect(), size_mb: 30 }] };
    one_pc("Cpu", "/intelcpu/0", "Intel Core i5-13600K", topology, &s)
}

#[test]
fn intel_temperatures_ignore_the_distance_to_tjmax_sensors() {
    for temp in [32.0, 60.0, 92.0] {
        for (p, e) in [(6usize, 0usize), (8, 4)] {
            let monitor = intel(p, e, temp, 10.0, 100.0);
            let cpu = component(&monitor, "cpu");
            assert_eq!(monitor.latest(cpu.high), Some(temp), "{p}P+{e}E high at {temp}");
            assert_eq!(monitor.latest(cpu.avg), Some(temp), "{p}P+{e}E avg at {temp}");
            assert_eq!(monitor.latest(cpu.low), Some(temp), "{p}P+{e}E low at {temp}");
            assert!(!cpu.rows.iter().any(|r| r.label.contains("Distance to TjMax")), "no distance rows");
        }
    }
}

#[test]
fn intel_cores_carry_clock_usage_and_package_power() {
    for (p, e) in [(6usize, 0usize), (8, 4)] {
        let monitor = intel(p, e, 50.0, 10.0, 100.0);
        let cpu = component(&monitor, "cpu");
        assert_eq!(cpu.dies.len(), 1);
        assert_eq!(cpu.dies[0].row.label, "Cores", "Intel die is not labelled CCD");
        let cores = &cpu.dies[0].cores;
        assert_eq!(cores.len(), p + e, "every core is listed");
        for (i, core) in cores.iter().enumerate() {
            assert_eq!(monitor.latest(core.clock.expect("a core clock")), Some(1000.0 + i as f32), "core {i} clock");
            assert_eq!(monitor.latest(core.usage), Some(if i < p { 10.0 } else { 100.0 }), "core {i} usage");
        }
        assert!(
            cpu.extras.iter().any(|e| matches!(e, Extra::Reading { label, .. } if label == "Package")),
            "package power is shown",
        );
    }
}

#[test]
fn intel_cores_carry_their_temperature_and_only_the_package_keeps_a_row() {
    let monitor = intel(6, 8, 91.0, 10.0, 100.0);
    let cpu = component(&monitor, "cpu");
    let rows: Vec<_> = cpu.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(rows, ["CPU Package"]);
    let cores = &cpu.dies[0].cores;
    assert_eq!((cores[0].label.as_str(), cores[13].label.as_str()), ("P-Core 1", "E-Core 8"));
    assert!(cores.iter().all(|core| monitor.latest(core.temp.unwrap()) == Some(91.0)));
    assert_eq!(cpu.probes.len(), 15, "they all still count");
    // The temperature and the distance to the limit add up to the limit.
    assert_eq!(limit(&monitor, "cpu", "CPU Package"), Limit::new(90.0, 100.0));
}

const RYZEN_5_3600: &str = include_str!("../tests/reports/ryzen-5-3600.txt");
const RYZEN_9_3900X: &str = include_str!("../tests/reports/ryzen-9-3900x.txt");
const RYZEN_7_2700X: &str = include_str!("../tests/reports/ryzen-7-2700x.txt");

/// Name, note, temperature and number of cores of each die.
fn dies(monitor: &Monitor) -> Vec<(&str, &str, Option<f32>, usize)> {
    let dies = component(monitor, "cpu").dies.iter();
    dies.map(|Die { row, note, cores }| {
        (row.label.as_str(), note.as_deref().unwrap_or(""), row.temp.and_then(|temp| monitor.latest(temp)), cores.len())
    })
    .collect()
}

/// The names of a component's rows, apart from its dies and cores.
fn rows<'m>(monitor: &'m Monitor, key: &str) -> Vec<&'m str> {
    component(monitor, key).rows.iter().map(|row| row.label.as_str()).collect()
}

/// Hottest, coolest and average.
fn figures(monitor: &Monitor, key: &str) -> [Option<f32>; 3] {
    let component = component(monitor, key);
    [component.high, component.low, component.avg].map(|id| monitor.latest(id))
}

#[test]
fn older_ryzens_have_two_caches_on_a_die() {
    let monitor = replay(RYZEN_5_3600);
    assert_eq!(dies(&monitor), [("CCD1", "2 × 16 MB L3", Some(55.5), 6)]);
    assert_eq!(figures(&monitor, "cpu"), [Some(62.25), Some(55.5), Some(55.5)]);

    let monitor = replay(RYZEN_9_3900X);
    let expected = [("CCD1", "2 × 16 MB L3", Some(61.25), 6), ("CCD2", "2 × 16 MB L3", Some(55.75), 6)];
    assert_eq!(dies(&monitor), expected);
    assert_eq!(figures(&monitor, "cpu"), [Some(68.0), Some(55.75), Some(58.5)]);
    let usage = component(&monitor, "cpu").dies.iter().map(|die| monitor.latest(die.row.usage.unwrap()));
    assert_eq!(usage.collect::<Vec<_>>(), [Some(60.5), Some(20.5)], "each has its own cores");
}

#[test]
fn cores_without_a_die_sensor_go_by_their_cache() {
    let monitor = replay(RYZEN_7_2700X);
    assert_eq!(dies(&monitor), [("CCX1", "8 MB L3", None, 4), ("CCX2", "8 MB L3", None, 4)]);
}

#[test]
fn tctl_does_not_count_when_it_is_only_tdie_with_an_offset() {
    let monitor = replay(RYZEN_7_2700X);
    assert_eq!(rows(&monitor, "cpu"), ["Tctl", "Tdie"]);
    assert_eq!(figures(&monitor, "cpu"), [Some(62.0); 3]);
    assert_eq!(limit(&monitor, "cpu", "Tdie"), Limit::new(75.0, 85.0));
    assert_eq!(component(&monitor, "cpu").probes.len(), 1);
}

/// Cores of two threads on caches of these sizes in MB, all with as many cores.
fn caches(cores: usize, sizes: &[u32]) -> Topology {
    let each = cores * 2 / sizes.len();
    let cache = |(index, &size_mb)| L3Domain { processors: (index * each..(index + 1) * each).collect(), size_mb };
    Topology {
        cores: (0..cores).map(|core| vec![core * 2, core * 2 + 1]).collect(),
        l3: sizes.iter().enumerate().map(cache).collect(),
    }
}

/// An AMD processor with these temperature sensors, reading 41, 42, …
fn ryzen(name: &str, cores: usize, l3: &[u32], temperatures: &[&str]) -> Monitor {
    let loads = (0..cores * 2).map(|n| (format!("CPU Core #{} Thread #{}", n / 2 + 1, n % 2 + 1), "Load".to_owned(), 10.0));
    let temperatures = temperatures.iter().zip(41..).map(|(name, celsius)| (name.to_string(), "Temperature".to_owned(), celsius as f32));
    one_pc("Cpu", "/amdcpu/0", name, caches(cores, l3), &loads.chain(temperatures).collect::<Vec<_>>())
}

#[test]
fn a_die_keeps_the_number_of_its_sensor() {
    // Some have room for a second die, and the only one in that place.
    let monitor = ryzen("AMD Ryzen 5 5600X", 6, &[32], &["Core (Tctl/Tdie)", "CCD2 (Tdie)"]);
    assert_eq!(dies(&monitor), [("CCD2", "32 MB L3", Some(42.0), 6)]);
    let monitor = ryzen("AMD Ryzen 9 9900X3D", 12, &[96, 32], &["Core (Tctl/Tdie)", "CCD1 (Tdie)", "CCD3 (Tdie)"]);
    assert_eq!(dies(&monitor), [("CCD1", "96 MB L3 · V-Cache", Some(42.0), 6), ("CCD3", "32 MB L3", Some(43.0), 6)]);
}

#[test]
fn dies_that_do_not_match_the_caches_are_listed_apart_from_the_cores() {
    for (l3, note) in [(&[16, 16, 8][..], "16 + 16 + 8 MB L3"), (&[16], "16 MB L3")] {
        let monitor = ryzen("AMD Ryzen 9 9999", 12, l3, &["Core (Tctl/Tdie)", "CCD1 (Tdie)", "CCD2 (Tdie)"]);
        assert_eq!(dies(&monitor), [("Cores", note, None, 12)]);
        assert_eq!(rows(&monitor, "cpu"), ["Tctl", "CCD1", "CCD2"]);
        assert_eq!(figures(&monitor, "cpu"), [Some(43.0), Some(41.0), Some(42.5)]);
    }
}

#[test]
fn some_ryzens_have_a_sensor_in_each_core() {
    let monitor = ryzen("AMD Ryzen 5 3400G", 4, &[4], &["Core (Tctl/Tdie)", "Core #1", "Core #2", "Core #4", "GFX"]);
    let cores = component(&monitor, "cpu").dies[0].cores.iter();
    let temps: Vec<_> = cores.map(|core| core.temp.and_then(|temp| monitor.latest(temp))).collect();
    assert_eq!(temps, [Some(42.0), Some(43.0), None, Some(44.0)], "each its own");
    assert_eq!(rows(&monitor, "cpu"), ["Tctl", "GFX"]);
    assert_eq!(figures(&monitor, "cpu"), [Some(44.0), Some(41.0), Some(43.0)]);
}

#[test]
fn a_cpu_sensor_it_does_not_know_is_listed_but_does_not_count() {
    let monitor = replay(RYZEN_5_3600);
    assert_eq!(rows(&monitor, "cpu"), ["Tctl", "SoC"]);
    let cpu = component(&monitor, "cpu");
    let counted: Vec<_> = cpu.probes.iter().map(|probe| probe.name.as_str()).collect();
    assert_eq!(counted, ["CCD1", "Tctl"]);
}

#[test]
fn only_sensors_of_the_board_itself_count_for_system() {
    // One whose sensors the library has no names for, and an input with nothing connected.
    let monitor = replay(RYZEN_5_3600);
    assert_eq!(figures(&monitor, "system"), [None; 3]);
    assert!(rows(&monitor, "system").contains(&"Temperature 3"));

    let monitor = replay(RYZEN_9_3900X);
    let counted: Vec<_> = component(&monitor, "system").probes.iter().map(|probe| probe.name.as_str()).collect();
    assert_eq!(counted, ["System 1", "PCIe x16", "VRM MOS", "PCH", "PCIe x8", "System 2"]);
    assert_eq!(figures(&monitor, "system"), [Some(63.0), Some(37.0), Some(290.0 / 6.0)]);
}

#[test]
fn an_asus_board_has_its_sensors_on_a_chip_of_its_own() {
    let monitor = replay(RYZEN_7_2700X);
    assert_eq!(rows(&monitor, "system"), ["Chipset", "CPU", "Motherboard", "VRM", "VRM"]);
    assert_eq!(figures(&monitor, "system"), [Some(54.0), Some(36.0), Some(47.0)]);
}

#[test]
fn board_sensors_are_told_apart_by_name() {
    // As the library has them, in SuperIOHardware.cs.
    for part in [
        "Motherboard", "System", "System 1", "Chipset", "PCH", "PCH TS10", "PCH Chip", "Northbridge", "Southbridge", "VRM", "VRM MOS",
        "Core VRM", "VREG", "MOS", "VSoC MOS", "Core SoC", "PCIe x16", "PCIe 2", "PCI-E", "M2 1", "M.2", "EC",
    ] {
        assert!(is_board_part(part), "{part}");
    }
    for other in [
        "CPU", "CPU Core", "CPU Package", "CPU Socket", "CPU socket", "CPU (PECI)", "CPUTIN", "MOS CPU", "PCH CPU", "PCH Chip CPU Max",
        "Temperature 1", "Temperature 03", "Auxiliary", "AUX 0", "Auxiliary Index 2", "External 1", "Thermistor Sensor", "T-Sensor", "TSENSOR",
        "T1", "Virtual", "Probe", "Unknown Temperature 1", "PECI 0 Calibrated", "SMBus 0", "Agent 0 DIMM 1", "Device 0", "EC_TEMP1", "Unused 0",
    ] {
        assert!(!is_board_part(other), "{other}");
    }
}

#[test]
fn a_graphics_card_shows_its_fastest_fan() {
    let fan = |monitor: &Monitor| {
        component(monitor, "gpu0").extras.iter().find_map(|extra| match extra {
            Extra::Reading { label, series, .. } if label == "Fan" => monitor.latest(*series),
            _ => None,
        })
    };
    // The first of three stands still.
    assert_eq!(fan(&replay(RYZEN_9_3900X)), Some(1425.0));
    assert_eq!(fan(&replay(RYZEN_5_3600)), Some(1240.0));
    // What the library calls the fan of some cards.
    let sensors = [("GPU Core", "Temperature", 55.0), ("GPU", "Fan", 900.0)].map(|(name, kind, value)| (name.into(), kind.into(), value));
    let monitor = one_pc("GpuNvidia", "/gpu-nvidia/0", "NVIDIA GeForce GTX 970", Topology::default(), &sensors);
    assert_eq!(fan(&monitor), Some(900.0));
}

const CPU_POWER: &str = "/amdcpu/0/power/0";
const GPU_POWER: &str = "/gpu-amd/5/power/3";

/// A second of readings at a time, at a moment of our choosing.
fn read_at(monitor: &mut Monitor, now: Instant, moment: Moment, readings: &[(&str, f32)]) {
    let value = |id: &String| readings.iter().find(|(sensor, _)| sensor == id).map(|(_, value)| *value);
    let values: Vec<_> = sensor_ids().iter().map(value).collect();
    monitor.apply_values(&values, now, moment);
}

#[test]
fn power_adds_up_the_parts_that_report_it() {
    let mut monitor = monitor();
    let power = monitor.power.clone().unwrap();
    assert_eq!(power.parts.iter().map(|part| part.title.as_str()).collect::<Vec<_>>(), ["CPU", "GPU"]);
    sample(&mut monitor, &[(CPU_POWER, 80.0), (GPU_POWER, 200.0)]);
    assert_eq!(monitor.latest(power.total), Some(280.0));
    sample(&mut monitor, &[(GPU_POWER, 200.0)]);
    assert_eq!(monitor.latest(power.total), Some(200.0));
    // What a counter can make of the time asleep.
    sample(&mut monitor, &[(CPU_POWER, 4.0e6), (GPU_POWER, -30.0)]);
    assert_eq!(monitor.latest(power.total), None);
}

#[test]
fn energy_goes_by_the_time_between_readings_and_leaves_out_pauses() {
    let mut monitor = monitor();
    let start = Instant::now();
    let moment = Moment { day: Day::new(2026, 12, 30), minute: 0 };
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    // Every two seconds, as on a PC that is slow to read.
    (0..=1800).for_each(|step| read_at(&mut monitor, at(2 * step), moment, &[(CPU_POWER, 100.0), (GPU_POWER, 50.0)]));
    let used = |monitor: &Monitor| monitor.energy.on(moment.day);
    assert!((used(&monitor) - 150.0).abs() < 0.1, "an hour at 150 W, not {}", used(&monitor));
    assert!((monitor.energy.of(moment.day, "cpu") - 100.0).abs() < 0.1);
    // Every span is as long as it says, although it has half as many readings.
    let power = monitor.power.clone().unwrap();
    for (seconds, expected) in [(300, 12.5), (900, 37.5), (3600, 150.0), (6 * 3600, 150.0)] {
        let used = monitor.used(power.energy, seconds);
        assert!((used - expected).abs() < 0.2, "{used} Wh in {seconds} s");
        assert!((monitor.used(power.parts[0].energy, seconds) * 1.5 - expected).abs() < 0.2);
    }

    read_at(&mut monitor, at(8 * 3600), moment, &[(CPU_POWER, 100.0)]);
    assert!(used(&monitor) < 150.2, "nobody knows about the night");
    let tomorrow = Moment { day: Day::new(2026, 12, 31), ..moment };
    read_at(&mut monitor, at(8 * 3600 + 1), tomorrow, &[(CPU_POWER, 3600.0 / 4.0)]);
    assert!((used(&monitor) - 150.0).abs() < 0.2 && (monitor.energy.on(tomorrow.day) - 0.25).abs() < 0.01);
}

/// A processor and graphics cards, with the power sensors that each has.
fn with_power(cpu: &str, cards: &[(&str, &str, &str, &[&str])]) -> Monitor {
    let mut hardware = vec![serde_json::json!({ "id": "/cpu", "name": cpu, "type": "Cpu" })];
    let mut sensors = vec![serde_json::json!({ "id": "/cpu/power/0", "hw": "/cpu", "name": "CPU Package", "kind": "Power" })];
    for (id, name, kind, powers) in cards {
        hardware.push(serde_json::json!({ "id": id, "name": name, "type": kind }));
        sensors.push(serde_json::json!({ "id": format!("{id}/load/0"), "hw": id, "name": "GPU Core", "kind": "Load" }));
        for (index, power) in powers.iter().enumerate() {
            sensors.push(serde_json::json!({ "id": format!("{id}/power/{index}"), "hw": id, "name": power, "kind": "Power" }));
        }
    }
    let mut monitor = Monitor::new(Topology::default());
    monitor.ingest(serde_json::json!({ "t": "schema", "admin": true, "hardware": hardware, "sensors": sensors }).to_string().as_bytes());
    monitor
}

/// Readings of a monitor from `with_power`, a second apart: the processor's watts, and
/// those of one sensor for each card.
fn seconds_of(monitor: &mut Monitor, seconds: u32, cpu: Option<f32>, cards: &[f32]) {
    let moment = Moment { day: Day::new(2026, 12, 30), minute: 0 };
    let values: Vec<_> = std::iter::once(cpu).chain(cards.iter().flat_map(|watts| [Some(50.0), Some(*watts)])).collect();
    for _ in 0..seconds {
        let now = monitor.last_values.unwrap_or_else(Instant::now) + Duration::from_secs(1);
        monitor.apply_values(&values, now, moment);
    }
}

#[test]
fn graphics_inside_the_processor_do_not_count_twice() {
    for (id, name, kind, power) in [
        ("/gpu-intel-integrated/1", "Intel UHD Graphics 770", "GpuIntel", "GPU Power"),
        ("/gpu-amd/0", "AMD Radeon(TM) Graphics", "GpuAmd", "GPU Core"),
        ("/gpu-amd/0", "AMD Radeon 780M Graphics", "GpuAmd", "GPU Core"),
    ] {
        let card = ("/gpu-nvidia/0", "NVIDIA GeForce RTX 4070", "GpuNvidia", &["GPU Package"][..]);
        let mut monitor = with_power("Some CPU", &[(id, name, kind, &[power]), card]);
        // The first reading of a processor is blank.
        seconds_of(&mut monitor, 1, Some(0.0), &[15.0, 200.0]);
        seconds_of(&mut monitor, 60, Some(60.0), &[15.0, 200.0]);
        let total = monitor.power.as_ref().unwrap().total;
        assert_eq!(monitor.latest(total), Some(260.0), "{name}");
        let day = Day::new(2026, 12, 30);
        assert_eq!(monitor.energy.of(day, name), 0.0, "{name}");
        assert!((monitor.energy.of(day, card.1) - 200.0 / 60.0).abs() < 0.01, "{name}");
    }
}

#[test]
fn cards_and_graphics_inside_the_processor_are_told_apart_by_name() {
    for name in ["AMD Radeon(TM) Graphics", "AMD Radeon 780M Graphics", "AMD Radeon(TM) RX Vega 11 Graphics", "AMD Radeon(TM) Vega 8 Graphics"] {
        assert!(is_inside_cpu(name), "{name}");
    }
    for name in [
        "Radeon (TM) RX 480 Graphics", "Radeon(TM) RX 460 Graphics", "Radeon (TM) Pro WX 7100 Graphics", "Radeon RX 580 Series",
        "AMD Radeon RX 9070 XT", "Radeon RX Vega",
    ] {
        assert!(!is_inside_cpu(name), "{name}");
    }
}

#[test]
fn graphics_inside_the_processor_count_while_it_says_nothing() {
    let graphics: &[_] = &[("/gpu-amd/0", "AMD Radeon 780M Graphics", "GpuAmd", &["GPU Core"][..])];
    let mut monitor = with_power("Some CPU", graphics);
    let day = Day::new(2026, 12, 30);
    seconds_of(&mut monitor, 3600 + CPU_SILENT, Some(0.0), &[15.0]);
    let total = monitor.power.as_ref().unwrap().total;
    assert_eq!(monitor.latest(total), Some(15.0));
    let used = monitor.energy.of(day, "AMD Radeon 780M Graphics");
    assert!((used - 15.0).abs() < 0.01, "{used}");

    // The driver came along.
    seconds_of(&mut monitor, 1, Some(60.0), &[15.0]);
    assert_eq!(monitor.latest(total), Some(60.0));
    assert_eq!(monitor.energy.of(day, "AMD Radeon 780M Graphics"), used);

    // A processor without such a sensor is not waited for.
    let schema = r#"{"t":"schema","admin":false,"hardware":[{"id":"/gpu-amd/0","name":"AMD Radeon 780M Graphics","type":"GpuAmd"}],
        "sensors":[{"id":"/gpu-amd/0/load/0","hw":"/gpu-amd/0","name":"GPU Core","kind":"Load"},
        {"id":"/gpu-amd/0/power/0","hw":"/gpu-amd/0","name":"GPU Core","kind":"Power"}]}"#;
    let mut monitor = Monitor::new(Topology::default());
    monitor.ingest(schema.as_bytes());
    monitor.apply_values(&[Some(50.0), Some(15.0)], Instant::now(), Moment { day, minute: 0 });
    assert_eq!(monitor.latest(monitor.power.as_ref().unwrap().total), Some(15.0));
}

#[test]
fn a_card_keeps_its_energy_when_another_is_taken_out() {
    let card = |id, name| (id, name, "GpuNvidia", &["GPU Package"][..]);
    let meters = |cards: &[_]| {
        let power = with_power("Some CPU", cards).power.unwrap();
        power.parts.into_iter().map(|part| part.meter).collect::<Vec<_>>()
    };
    let [old, new] = ["NVIDIA GeForce GTX 1080", "NVIDIA GeForce RTX 4070"];
    assert_eq!(meters(&[card("/gpu-nvidia/0", old), card("/gpu-nvidia/1", new)]), ["cpu", old, new]);
    assert_eq!(meters(&[card("/gpu-nvidia/0", new)]), ["cpu", new]);
    let twins = [card("/gpu-nvidia/0", new), card("/gpu-nvidia/1", new)];
    assert_eq!(meters(&twins), ["cpu", new, "NVIDIA GeForce RTX 4070 (2)"]);
}

#[test]
fn a_graphics_card_counts_with_all_of_it() {
    for (kind, powers) in [
        ("GpuAmd", &["GPU Core", "GPU PPT", "GPU SoC", "GPU Package"][..]),
        ("GpuIntel", &["GPU Package", "GPU Total"]),
        ("GpuNvidia", &["GPU Package", "12VHPWR Connector", "12VHPWR Pin 1"]),
    ] {
        let mut monitor = with_power("Some CPU", &[("/card", "A card", kind, powers)]);
        let whole = powers.iter().position(|name| *name == "GPU Total").or(powers.iter().position(|name| *name == "GPU Package"));
        let id = monitor.history.id(&format!("/card/power/{}", whole.unwrap()));
        assert_eq!(monitor.power.unwrap().parts[1].series, id, "{kind}");
    }
}

#[test]
fn a_minute_goes_on_record_as_one_line_with_every_part() {
    let mut monitor = monitor();
    monitor.recorder.on = true;
    let start = Instant::now();
    let day = Day::new(2026, 12, 30);
    for second in 0..=60 {
        let moment = Moment { day, minute: 14 * 60 + 5 + second / 60 };
        let watts = if second == 30 { 200.0 } else { 100.0 };
        let now = start + Duration::from_secs(second.into());
        read_at(&mut monitor, now, moment, &[(CPU_POWER, watts), (TCTL, 60.0), (HARD_DISK, 35.0)]);
    }
    let due = monitor.recorder.take_due();
    let [row] = &due.rows[..] else { panic!("{:?}", due.rows) };
    let row = row.cells();
    let cell = |name: &str| row.iter().find(|(header, _)| header == name).unwrap_or_else(|| panic!("no {name} in {row:?}")).1.as_str();
    assert_eq!(cell("Time"), "2026-12-30 14:05");
    assert_eq!((cell("CPU Tctl C"), cell("CPU Tctl C max")), ("60.0", "60.0"));
    assert_eq!((cell("CPU W"), cell("CPU W max")), ("101.7", "200.0"));
    assert_eq!(cell("Storage WDC WD40EZRX-00SPEB0 C"), "35.0");
    assert_eq!(cell("GPU W"), "", "a gap stays a gap");
    assert!(row.len() < 100 && !row.iter().any(|(name, _)| name.contains("Core 1")), "single cores would be too much");
}

/// Minutes of readings that go up and down, from this minute of the day on, and the file
/// they end up in.
fn recorded(first: u32, minutes: u32) -> (Monitor, String) {
    let mut monitor = monitor();
    monitor.recorder.on = true;
    let start = Instant::now();
    for second in 0..minutes * 60 {
        let wave = (second % 97) as f32 / 4.0 + (second / 300) as f32;
        let readings = [(TCTL, 50.0 + wave), (CCD1, 40.0 + wave), (NVME, 45.0), (CPU_POWER, 60.0 + wave), (GPU_POWER, 100.0)];
        let moment = Moment { day: Day::new(2026, 12, 30), minute: first + second / 60 };
        read_at(&mut monitor, start + Duration::from_secs(second.into()), moment, &readings);
    }
    monitor.recorder.close();
    let file = crate::record::Row::file(&monitor.recorder.take_due().rows);
    (monitor, file)
}

fn past(file: &str) -> Past {
    let mut past = Past::default();
    past.add(file);
    past
}

fn minute(minute: u32) -> Moment {
    Moment { day: Day::new(2026, 12, 30), minute }
}

#[test]
fn the_history_goes_on_from_the_saved_readings() {
    let (before, file) = recorded(600, 90);
    let mut after = monitor();
    after.remember(past(&file), minute(690));
    let power = after.power.clone().unwrap();
    let cpu = component(&after, "cpu");
    let series = [cpu.high, cpu.avg, component(&after, "storage").high, power.total, cpu.power.unwrap()];
    for seconds in [900, 3600, 6 * 3600] {
        for id in series {
            let [old, new] = [&before, &after].map(|monitor| monitor.stats(id, seconds));
            assert!((old.avg.unwrap() - new.avg.unwrap()).abs() < 0.3, "{old:?} {new:?} in {seconds} s");
            // The average has no highest on record.
            let highest = if id == cpu.avg { new.high } else { old.high };
            assert!((highest.unwrap() - new.high.unwrap()).abs() < 0.11, "{old:?} {new:?} in {seconds} s");
            assert!(new.low >= old.low && new.low <= new.avg);
        }
        let [old, new] = [&before, &after].map(|monitor| monitor.used(power.energy, seconds));
        assert!((old / new - 1.0).abs() < 0.01, "{old} and {new} Wh in {seconds} s");
        let points = after.history.series(cpu.high).points(seconds, 100, true);
        assert_eq!(points.iter().filter(|point| !point.is_nan()).count(), (points.len() * 90 * 60).div_ceil(seconds.max(5400) as usize));
    }
    assert_eq!(after.energy.on(Day::new(2026, 12, 30)), 0.0, "that is kept elsewhere");
    assert_eq!((after.latest(cpu.high), after.stats(cpu.high, 300).now), (None, None), "nothing old shows as current");
    assert!(!after.history.series(cpu.dies[0].cores[0].usage).has_data(), "single cores are not on record");
}

#[test]
fn the_time_that_the_app_was_closed_stays_a_gap() {
    let (_, file) = recorded(600, 30);
    let mut after = monitor();
    after.remember(past(&file), minute(640));
    let total = after.power.as_ref().unwrap().total;
    assert_eq!(after.stats(total, 600).avg, None);
    assert!(after.stats(total, 900).avg.is_some());
    let mut late = monitor();
    late.remember(past(&file), Moment { day: Day::new(2026, 12, 31), minute: 640 });
    assert!(!late.history.series(total).has_data(), "that is a day ago");
    // The clock went back while it was closed.
    late.remember(past(&file), minute(599));
    assert!(!late.history.series(total).has_data());
}

#[test]
fn saved_readings_can_come_after_the_first_and_with_other_parts() {
    let (_, file) = recorded(600, 90);
    let run = |remember_at: u32| {
        let mut monitor = monitor();
        let start = Instant::now();
        for second in 0..200 {
            if second == remember_at {
                monitor.remember(past(&file), minute(690 + second / 60));
            }
            if second == 100 {
                // The helper has another look.
                monitor.ingest_at(SCHEMA, start, minute(690 + second / 60));
            }
            read_at(&mut monitor, start + Duration::from_secs(second.into()), minute(690 + second / 60), &[(TCTL, 90.0), (CPU_POWER, 10.0)]);
        }
        monitor
    };
    let [early, late] = [run(0), run(150)];
    let (cpu, power) = (component(&early, "cpu"), early.power.as_ref().unwrap());
    for id in [cpu.high, cpu.avg, power.total, power.energy] {
        for seconds in [300, 3600, 6 * 3600] {
            let [a, b] = [&early, &late].map(|monitor| monitor.history.series(id).points(seconds, 200, true));
            assert!(a.iter().zip(&b).all(|(a, b)| a == b || a.is_nan() && b.is_nan()), "{seconds}");
            assert_eq!(early.stats(id, seconds), late.stats(id, seconds));
        }
    }
    assert_eq!(early.stats(cpu.high, 300).now, Some(90.0));
    assert_eq!(early.stats(cpu.high, 200).low, Some(90.0), "only what came in since");
    assert!(early.stats(cpu.high, 300).low < Some(80.0));
    // A temperature from before the start is nothing to warn about.
    assert_eq!(early.history.series(cpu.high).seconds_from(60.0), 200);
}

#[test]
fn what_was_cleared_is_not_read_back() {
    let (_, file) = recorded(600, 90);
    let mut after = monitor();
    after.cleared = Some(minute(679).number());
    after.remember(past(&file), minute(690));
    let total = after.power.as_ref().unwrap().total;
    let used = after.used(after.power.as_ref().unwrap().energy, 6 * 3600);
    let average = f64::from(after.stats(total, 3600).avg.unwrap());
    assert!((used / average * 60.0 - 10.0).abs() < 0.1, "ten minutes, not {}", used / average * 60.0);
    // In the same run, before the files were read.
    let mut after = monitor();
    read_at(&mut after, Instant::now(), minute(690), &[(CPU_POWER, 10.0)]);
    after.cleared = Some(minute(691).number());
    after.remember(past(&file), minute(691));
    assert_eq!(after.stats(total, 6 * 3600).high, Some(10.0));
}

#[test]
fn saved_power_of_graphics_inside_the_processor_counts_only_without_the_processor() {
    let graphics: &[_] = &[("/gpu-amd/0", "AMD Radeon 780M Graphics", "GpuAmd", &["GPU Core"][..])];
    let mut monitor = with_power("Some CPU", graphics);
    let heading = |column: &str| monitor.recorder.headings().map(|(name, _)| name).find(|name| name.starts_with(column) && name.ends_with(" W")).unwrap();
    let (cpu, gpu) = (heading("CPU"), heading("GPU"));
    let file = format!("Time,{cpu},{cpu} max,{gpu},{gpu} max\r\n2026-12-30 00:01,60,90,15,20\r\n2026-12-30 00:02,,,15,20\r\n");
    monitor.remember(past(&file), minute(3));
    let total = monitor.power.as_ref().unwrap().total;
    assert_eq!(monitor.history.series(total).points(7200, 120, false)[118..], [60.0, 15.0]);
    assert_eq!(monitor.history.series(total).points(7200, 120, true)[118..], [90.0, 20.0]);
}
