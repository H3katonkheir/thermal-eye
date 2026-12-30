use super::*;
use crate::topology::L3Domain;

/// The sensor list reported by the machine this was built on.
const SCHEMA: &[u8] = include_bytes!("../tests/fixtures/schema.json");

const TCTL: &str = "/amdcpu/0/temperature/2";
const CCD1: &str = "/amdcpu/0/temperature/3";
const CCD2: &str = "/amdcpu/0/temperature/4";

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
    sample(&mut monitor, &[
        ("/memory/dimm/1/temperature/3", 60.0),
        ("/memory/dimm/1/temperature/5", 90.0),
    ]);
    let ram = component(&monitor, "ram");
    assert_eq!((ram.warn, ram.critical), (60.0, 90.0));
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
fn a_two_fan_graphics_card_still_shows_its_fan() {
    let sensors: Vec<(String, String, f32)> = [
        ("GPU Core", "Temperature", 55.0),
        ("GPU Core", "Load", 30.0),
        ("GPU Core", "Clock", 2500.0),
        ("GPU Fan 1", "Fan", 1400.0),
        ("GPU Fan 2", "Fan", 1390.0),
    ]
    .iter()
    .map(|(n, k, v)| (n.to_string(), k.to_string(), *v))
    .collect();
    let monitor = one_pc("GpuNvidia", "/gpu-nvidia/0", "NVIDIA GeForce RTX 4070", Topology::default(), &sensors);
    let gpu = component(&monitor, "gpu0");
    assert!(
        gpu.extras.iter().any(|e| matches!(e, Extra::Reading { label, .. } if label == "Fan")),
        "a multi-fan card still shows a fan reading",
    );
}
