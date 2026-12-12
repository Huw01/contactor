use contactor::domain::iso;
use contactor::energy;
use contactor::engine::Engine;
use contactor::sink::FakeSink;
use contactor::store::SCHEMA_SQL;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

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
    let mut start = json!({"Gear": "ShiftStateP", "Odometer": 1000.0, "VehicleSpeed": 0.0, "PackVoltage": 350.0});
    let mut end = json!({"Gear": "ShiftStateP", "Odometer": 1005.46, "VehicleSpeed": 0.0});
    if let (Some((a, b)), Some(s), Some(e)) = (d.er, start.as_object_mut(), end.as_object_mut()) {
        s.insert("EnergyRemaining".into(), json!(a));
        e.insert("EnergyRemaining".into(), json!(b));
    }
    if let (Some((a, b)), Some(s), Some(e)) = (d.life, start.as_object_mut(), end.as_object_mut()) {
        s.insert("LifetimeEnergyUsed".into(), json!(a));
        e.insert("LifetimeEnergyUsed".into(), json!(b));
    }
    rec(&mut l, T0 - 3600, start);
    rec(&mut l, T0, json!({"Gear": "ShiftStateD", "VehicleSpeed": 0.0}));
    for k in 1..(DRIVE_S / 5) {
        let mut s = json!({"VehicleSpeed": 30.0, "PackVoltage": 350.0, "Odometer": 1000.0 + k as f64 * 0.03});
        if let (Some(a), Some(m)) = (d.amps, s.as_object_mut()) {
            m.insert("PackCurrent".into(), json!(a));
        }
        rec(&mut l, T0 + k * 5, s);
    }
    rec(&mut l, T0 + DRIVE_S, end);
    l
}

fn closed_trip(d: &Drive) -> Map<String, Value> {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA_SQL).unwrap();
    let mut e = Engine::new(db, FakeSink::default(), false, true);
    e.fetch = Box::new(|_, _, _| Err("offline".into()));
    for l in lines(d) {
        e.feed(&l).unwrap();
    }
    let trips: Vec<&Map<String, Value>> = e.g.matching("MERGE (e:Trip ").filter_map(|p| p["props"].as_object()).filter(|p| p["status"] == "closed").collect();
    assert_eq!(trips.len(), 1, "exactly one closed trip");
    trips[0].clone()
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
    let div = &t["energy_counter_divergence"];
    assert!(div["max_pct"].as_f64().unwrap() > 25.0);
    assert_eq!(div["threshold_pct"].as_f64().unwrap(), energy::DIVERGENCE_THRESHOLD * 100.0);
    assert_eq!(div["canonical_source"], "energy_remaining");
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
