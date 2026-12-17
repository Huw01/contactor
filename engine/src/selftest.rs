use crate::domain::iso;
use crate::engine::Engine;
use crate::store;
use crate::weather::{normalize_weather, wx_key};
use serde_json::{Map, Value, json};

pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

pub fn synth_lines(vin: &str, now: i64) -> Vec<String> {
    let mut l = Vec::new();
    let mut rec = |t: i64, sig: Value| {
        let mut d = Map::new();
        d.insert("Vin".into(), json!(vin));
        d.insert("CreatedAt".into(), json!(iso(t)));
        d.insert("IsResend".into(), json!(false));
        if let Value::Object(m) = sig {
            d.extend(m);
        }
        l.push(json!({"activity": true, "data": d, "level": "info", "metadata": {"txtype": "V", "vin": vin}, "msg": "record_payload", "time": iso(t), "vin": vin}).to_string());
    };
    let t0 = now - 6 * 3600;
    rec(t0, json!({"Gear": "ShiftStateP", "Soc": 80.0, "BatteryLevel": 80.0, "EnergyRemaining": 60.0, "NominalFullPackEnergyKwh": 75.1,
        "Odometer": 1000.0, "Location": {"latitude": 45.48, "longitude": -73.60}, "OutsideTemp": -2.0, "InsideTemp": 3.0, "PackVoltage": 395.2,
        "BrickVoltageMax": 4.101, "BrickVoltageMin": 4.095, "NumBrickVoltageMax": 12, "NumBrickVoltageMin": 88, "BrickSocMinPercent": 79.0,
        "RatedRange": 250.0, "LifetimeDcChargeEnergyKwh": 120.0, "LifetimeEnergyChargedKwh": 900.0, "LifetimeEnergyUsed": 800.0,
        "SelfDrivingMilesSinceReset": 10.0, "MilesSinceReset": 100.0, "DetailedChargeState": "DetailedChargeStateDisconnected", "Version": "2026.38.5.13 abc"}));
    let td = t0 + 3600;
    rec(td, json!({"Gear": "ShiftStateD", "VehicleSpeed": 0.0, "Location": {"latitude": 45.48, "longitude": -73.60}}));
    for i in 1..25i64 {
        let fi = i as f64;
        let heading = if i < 12 { ((i * 5) % 360) as f64 } else { 200.0 };
        rec(td + i * 100, json!({"VehicleSpeed": 55.0 + (i % 5) as f64, "GpsHeading": heading,
            "Location": {"latitude": 45.48 + fi * 0.004, "longitude": -73.60 + fi * 0.003}, "Odometer": 1000.0 + fi * 0.9,
            "EnergyRemaining": 60.0 - fi * 0.22, "Soc": 80.0 - fi * 0.24, "PackCurrent": -95.0, "PackVoltage": 392.0,
            "LifetimeEnergyUsed": 800.0 + fi * 0.2, "SelfDrivingMilesSinceReset": 10.0 + fi * 0.7, "MilesSinceReset": 100.0 + fi * 0.9,
            "OutsideTemp": -2.0, "InsideTemp": 20.0}));
    }
    rec(td + 1250, json!({"Gear": "ShiftStateN"}));
    rec(td + 1260, json!({"Gear": "ShiftStateD"}));
    let te = td + 25 * 100;
    rec(te, json!({"Gear": "ShiftStateP", "VehicleSpeed": 0.0, "Soc": 75.5, "EnergyRemaining": 54.5, "Odometer": 1022.5,
        "Location": {"latitude": 45.58, "longitude": -73.53}, "SelfDrivingMilesSinceReset": 27.5, "MilesSinceReset": 122.5, "LifetimeEnergyUsed": 805.0}));
    let tc = te + 1800;
    rec(tc, json!({"DetailedChargeState": "DetailedChargeStateCharging", "FastChargerPresent": true, "FastChargerType": "FastChargerTesla", "ChargeLimitSoc": 90.0, "BatteryHeaterOn": true}));
    for i in 1..11i64 {
        let fi = i as f64;
        rec(tc + i * 120, json!({"DCChargingPower": 150.0 - fi * 6.0, "DCChargingEnergyIn": fi * 3.1, "Soc": 75.5 + fi * 1.2, "EnergyRemaining": 54.5 + fi * 0.9, "ChargerVoltage": 420.0}));
    }
    rec(tc + 1300, json!({"DetailedChargeState": "DetailedChargeStateComplete", "Soc": 87.5, "EnergyRemaining": 64.4}));
    rec(tc + 1800, json!({"DetailedChargeState": "DetailedChargeStateDisconnected"}));
    rec(tc + 7200, json!({"Gear": "ShiftStateR", "VehicleSpeed": 2.0}));
    l
}

pub fn run() -> Vec<Check> {
    let mut out = Vec::new();
    let mut check = |name: &'static str, ok: bool, detail: String| out.push(Check { name, ok, detail });
    let vin = "SYNTHETIC00TEST001";
    let dbp = std::env::temp_dir().join(format!("contactor-selftest-{}-{}.db", std::process::id(), crate::domain::now_unix()));
    let db = match store::open_db(&dbp) {
        Ok(db) => db,
        Err(e) => {
            check("temp SQLite opens", false, e.to_string());
            return out;
        }
    };
    let mut e = Engine::new(db, true, false);
    e.fetch = Box::new(|lat, lon, ts| {
        let (la, lo, hour) = wx_key(lat, lon, ts);
        let row = json!({"time": &iso(hour)[..16], "temperature_2m": 1.0, "apparent_temperature": -1.0, "relative_humidity_2m": 80.0,
            "dew_point_2m": -2.0, "surface_pressure": 1000.0, "wind_speed_10m": 10.0, "wind_direction_10m": 90.0, "wind_gusts_10m": 15.0,
            "precipitation": 0.0, "rain": 0.0, "snowfall": 0.0, "weather_code": 3});
        Ok(normalize_weather(row.as_object().unwrap_or(&Map::new()), la, lo, json!(100.0), "selftest-stub"))
    });
    let now = 1_797_048_643;
    let lines = synth_lines(vin, now);
    let fed: u32 = lines.iter().map(|l| e.feed(l).unwrap_or(0)).sum();
    let samples: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE vin=?", [vin], |r| r.get(0)).unwrap_or(0);
    check("records ingested into SQLite", fed as usize == lines.len() && samples > 150, format!("records={fed} samples={samples}"));
    let again: u32 = lines[..5].iter().map(|l| e.feed(l).unwrap_or(0)).sum();
    let samples2: i64 = e.db.query_row("SELECT count(*) FROM samples", [], |r| r.get(0)).unwrap_or(0);
    check("duplicate replay is a no-op (idempotent)", again == 0 && samples2 == samples, format!("again={again}"));

    let state: i64 = e.db.query_row("SELECT count(*) FROM state WHERE vin=?", [vin], |r| r.get(0)).unwrap_or(0);
    let wx: i64 = e.db.query_row("SELECT count(*) FROM weather_cache", [], |r| r.get(0)).unwrap_or(0);
    let charging: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE vin=? AND name='DetailedChargeState' AND txt LIKE '%Charging%'", [vin], |r| r.get(0)).unwrap_or(0);
    let gears: i64 = e.db.query_row("SELECT count(DISTINCT txt) FROM samples WHERE vin=? AND name='Gear'", [vin], |r| r.get(0)).unwrap_or(0);
    check("episode state and weather cache are in SQLite", state == 1 && wx > 0, format!("state={state} weather={wx}"));
    check("charge and gear samples kept for the dashboard to rebuild", charging > 0 && gears >= 3, format!("charging={charging} gears={gears}"));
    let unstamped: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE recv_ts IS NULL", [], |r| r.get(0)).unwrap_or(-1);
    check("samples.recv_ts stamped on every new row", unstamped == 0, format!("null={unstamped}"));
    let outbox: i64 = e.db.query_row("SELECT count(*) FROM sqlite_master WHERE type='table' AND name='outbox'", [], |r| r.get(0)).unwrap_or(-1);
    check("legacy outbox table is not created", outbox == 0, format!("outbox={outbox}"));

    for (cat, status) in [(1765599045i64, "CONNECTED"), (1765599178, "DISCONNECTED")] {
        let line = json!({"activity": true, "context": "fleet-telemetry", "data": {"ConnectionID": "synthetic-conn", "CreatedAt": cat,
            "NetworkInterface": "cellular", "Status": status, "Vin": vin}, "level": "info",
            "metadata": {"txtype": "connectivity", "vin": vin}, "msg": "record_payload", "vin": vin});
        let _ = e.feed(&line.to_string());
    }
    let evs: Vec<(i64, String, String)> = e
        .db
        .prepare("SELECT ts, kind, body FROM events WHERE vin=? ORDER BY id")
        .and_then(|mut q| q.query_map([vin], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    check(
        "connectivity events with integer CreatedAt stored in SQLite events",
        evs.len() == 2 && evs[0].0 == 1765599045 && evs[1].0 == 1765599178 && evs[0].2.contains("\"CONNECTED\"") && evs[1].2.contains("DISCONNECTED"),
        format!("{:?}", evs.iter().map(|e| (e.0, e.1.clone())).collect::<Vec<_>>()),
    );

    let t_low = now + 6 * 3600;
    let low = json!({"data": {"Vin": vin, "CreatedAt": iso(t_low), "IsResend": false, "PackVoltage": 60.46, "NominalFullPackEnergyKwh": 62.78},
        "metadata": {"txtype": "V", "vin": vin}, "msg": "record_payload", "vin": vin});
    let _ = e.feed(&low.to_string());
    let raw: Option<f64> = e.db.query_row("SELECT num FROM samples WHERE vin=? AND name='PackVoltage' AND ts=?", rusqlite::params![vin, t_low], |r| r.get(0)).ok();
    check("PackVoltage under 200 V kept raw in SQLite", raw == Some(60.46), format!("raw={raw:?}"));
    drop(e);
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{ext}", dbp.display()));
    }
    check("temp SQLite removed", !dbp.exists(), String::new());
    for (name, ok, detail) in crate::dashcam_sei::self_check() {
        check(name, ok, detail);
    }
    for (name, ok, detail) in crate::critical_events::self_check() {
        check(name, ok, detail);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn self_test_passes() {
        let checks = super::run();
        let failed: Vec<String> = checks.iter().filter(|c| !c.ok).map(|c| format!("{}: {}", c.name, c.detail)).collect();
        assert!(failed.is_empty(), "{failed:#?}");
        assert!(checks.len() >= 13);
    }
}
