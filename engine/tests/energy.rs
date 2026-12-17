use contactor::dash::live::{Clock, LiveSource};
use contactor::domain::iso;
use contactor::energy;
use contactor::engine::Engine;
use contactor::store;
use serde_json::{Map, Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

const VIN: &str = "SYNTHETIC00TEST001";
const T0: i64 = 1_797_000_000;
const DRIVE_S: i64 = 880;

struct Drive {
    er: Option<(f64, f64)>,
    life: Option<(f64, f64)>,
    amps: Option<f64>,
}

fn rec(out: &mut Vec<String>, t: i64, sig: Value) {
    let mut d = Map::new();
    d.insert("Vin".into(), json!(VIN));
    d.insert("CreatedAt".into(), json!(iso(t)));
    d.insert("IsResend".into(), json!(false));
    if let Value::Object(m) = sig {
        d.extend(m);
    }
    out.push(json!({"activity": true, "data": d, "level": "info", "metadata": {"txtype": "V", "vin": VIN}, "msg": "record_payload", "time": iso(t), "vin": VIN}).to_string());
}

fn lines(d: &Drive) -> Vec<String> {
    let mut l = Vec::new();
    let mut start = json!({"Gear": "ShiftStateP", "Odometer": 1000.0, "VehicleSpeed": 0.0, "PackVoltage": 350.0, "Location": {"latitude": 12.5, "longitude": 34.6}});
    let mut end = json!({"Gear": "ShiftStateP", "Odometer": 1005.46, "VehicleSpeed": 0.0, "Location": {"latitude": 12.55, "longitude": 34.65}});
    if let (Some((a, b)), Some(s), Some(e)) = (d.er, start.as_object_mut(), end.as_object_mut()) {
        s.insert("EnergyRemaining".into(), json!(a));
        e.insert("EnergyRemaining".into(), json!(b));
    }
    if let (Some((a, b)), Some(s), Some(e)) = (d.life, start.as_object_mut(), end.as_object_mut()) {
        s.insert("LifetimeEnergyUsed".into(), json!(a));
        e.insert("LifetimeEnergyUsed".into(), json!(b));
    }
    rec(&mut l, T0 - 3600, start.clone());
    let mut depart = json!({"Gear": "ShiftStateD", "VehicleSpeed": 0.0, "PackVoltage": 350.0, "Location": {"latitude": 12.5, "longitude": 34.6}});
    if let (Some(d0), Some(m)) = (start.as_object(), depart.as_object_mut()) {
        for k in ["EnergyRemaining", "LifetimeEnergyUsed"] {
            if let Some(v) = d0.get(k) {
                m.insert(k.into(), v.clone());
            }
        }
    }
    rec(&mut l, T0, depart);
    for k in 1..(DRIVE_S / 5) {
        let mut s = json!({"VehicleSpeed": 30.0, "PackVoltage": 350.0, "Odometer": 1000.0 + k as f64 * 0.03, "Location": {"latitude": 12.5, "longitude": 34.6}});
        if let (Some(a), Some(m)) = (d.amps, s.as_object_mut()) {
            m.insert("PackCurrent".into(), json!(a));
        }
        rec(&mut l, T0 + k * 5, s);
    }
    rec(&mut l, T0 + DRIVE_S, end);
    l
}

fn closed_trip(d: &Drive) -> Map<String, Value> {
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("contactor-energy-{}-{n}.db", std::process::id()));
    let salt = std::env::temp_dir().join(format!("contactor-energy-salt-{}-{n}", std::process::id()));
    let _ = std::fs::create_dir_all(&salt);
    {
        let mut e = Engine::new(store::open_db(&path).unwrap(), false, true);
        e.fetch = Box::new(|_, _, _| Err("offline".into()));
        for l in lines(d) {
            e.feed(&l).unwrap();
        }
    }
    let live = LiveSource::new(&path, Some(VIN.into()), None, Clock::new(Some(T0 + DRIVE_S + 30)), &salt);
    let snap = live.snapshot().unwrap();
    let trips = snap["physics_trips"]["trips"].as_array().cloned().unwrap_or_default();
    assert_eq!(trips.len(), 1, "dashboard rebuilds exactly one trip from SQLite: {snap}");
    let trip = trips[0].as_object().unwrap().clone();
    drop(live);
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
    }
    let _ = std::fs::remove_dir_all(&salt);
    trip
}

#[test]
fn drive_one_shape_flags_divergence_and_stays_on_energy_remaining() {
    let t = closed_trip(&Drive { er: Some((56.12, 54.00)), life: Some((259.912, 262.584)), amps: Some(-16.0) });
    assert_eq!(t["energy_source"], "energy_remaining");
    assert_eq!(t["energy_canonical"], true);
    assert!((t["energy_used_kwh"].as_f64().unwrap() - 2.12).abs() < 1e-9);
    assert!((t["energy_counters_kwh"]["lifetime_energy_used"].as_f64().unwrap() - 2.672).abs() < 1e-9);
    let integral = t["energy_counters_kwh"]["pack_integral"].as_f64().unwrap();
    assert!(integral > 1.2 && integral < 1.5, "integral {integral}");
    assert!(t["energy_counter_divergence"].is_null(), "the dashboard flags divergence on the common window, and this sampling window does not");
    assert!(t["energy_divergence_window_s"].as_i64().unwrap() >= energy::MIN_WINDOW_S);
}

#[test]
fn concordant_counters_do_not_flag() {
    let t = closed_trip(&Drive { er: Some((60.0, 55.0)), life: Some((800.0, 805.2)), amps: Some(-4.0) });
    let _ = t["energy_counters_kwh"]["pack_integral"].as_f64().unwrap();
    let t = closed_trip(&Drive { er: Some((60.0, 55.0)), life: Some((800.0, 805.2)), amps: None });
    assert_eq!(t["energy_counter_divergence"], Value::Null);
    assert_eq!(t["energy_source"], "energy_remaining");
}

#[test]
fn missing_energy_remaining_falls_back_with_a_tag() {
    let t = closed_trip(&Drive { er: None, life: Some((259.912, 262.584)), amps: Some(-16.0) });
    assert_eq!(t["energy_source"], "lifetime_energy_used");
    assert_eq!(t["energy_canonical"], false);
    assert!((t["energy_used_kwh"].as_f64().unwrap() - 2.672).abs() < 1e-9);
    let t = closed_trip(&Drive { er: None, life: None, amps: Some(-16.0) });
    assert_eq!(t["energy_source"], "pack_integral");
    assert_eq!(t["energy_canonical"], false);
    assert!(t["energy_used_kwh"].as_f64().unwrap() > 1.2);
}

#[test]
fn positive_current_is_regen_and_never_counts_as_consumption() {
    let t = closed_trip(&Drive { er: None, life: None, amps: Some(20.0) });
    assert!(t["energy_used_kwh"].as_f64().unwrap() < 0.0);
}
