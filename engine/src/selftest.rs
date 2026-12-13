use crate::domain::iso;
use crate::engine::{Engine, SNAPSHOT_EVERY_S};
use crate::sink::FakeSink;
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

fn props_of<'a>(e: &'a Engine<FakeSink>, label: &'a str) -> Vec<&'a Map<String, Value>> {
    let needle = format!("MERGE (e:{label} ");
    e.g.calls.iter().filter(|(c, _)| c.contains(&needle)).filter_map(|(_, p)| p.get("props").and_then(Value::as_object)).collect()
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
    let mut e = Engine::new(db, FakeSink::default(), true, false);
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

    let trips: Vec<&Map<String, Value>> = props_of(&e, "Trip").into_iter().filter(|p| p["status"] == "closed").collect();
    let num = |p: &Map<String, Value>, k: &str| p.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN);
    let t_ok = trips.len() == 1 && {
        let t = trips[0];
        (35.0..=37.0).contains(&num(t, "distance_km")) && (140.0..165.0).contains(&num(t, "wh_per_km")) && (0.7..0.8).contains(&num(t, "fsd_share")) && t["micro"] == false && t["energy_source"] == "energy_remaining" && t["energy_canonical"] == true
    };
    check("1 closed Trip with sane aggregates", t_ok, trips.first().map(|t| Value::Object((*t).clone()).to_string()).unwrap_or_default().chars().take(300).collect());
    check("signed headwind computed from GpsHeading", trips.first().is_some_and(|t| t.get("avg_headwind_kmh").is_some()), String::new());
    let parks_closed = props_of(&e, "ParkSession").iter().filter(|p| p["status"] == "closed").count();
    check("2 closed ParkSessions (before + after trip)", parks_closed == 2, format!("closed={parks_closed}"));
    let ch: Vec<&Map<String, Value>> = props_of(&e, "ChargeSession").into_iter().filter(|p| p["status"] == "closed").collect();
    check(
        "1 closed DC ChargeSession",
        ch.len() == 1 && ch[0]["charger_kind"] == "DC" && ch[0]["peak_kw"] == json!(144.0) && ch[0]["end_state"] == "Complete",
        ch.first().map(|c| format!("{} {} {}", c["charger_kind"], c["peak_kw"], c["end_state"])).unwrap_or_default(),
    );
    let during = e.g.matching("MERGE (c)-[:DURING]->(p)").count();
    check("ChargeSession linked DURING its ParkSession", during == 1, format!("links={during}"));
    let chain = e.g.matching("PRECEDED_BY").count();
    check("PRECEDED_BY timeline Park<-Trip<-Park<-Trip(open)", chain == 3, format!("links={chain}"));
    let snaps = props_of(&e, "BatterySnapshot");
    check(
        ">=3 BatterySnapshots (periodic + trip_end + charge_end), all 75.1 kWh",
        snaps.len() >= 3 && snaps.iter().all(|s| s["nominal_full_pack_kwh"] == json!(75.1)),
        format!("n={}", snaps.len()),
    );
    check("no graph errors", e.graph_errors == 0, format!("errors={}", e.graph_errors));
    check("Neutral coast-down kept the trip open (1 trip, not 2)", trips.len() == 1 && e.g.matching("MERGE (e:Trip ").count() == 3, String::new());
    let unstamped: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE recv_ts IS NULL", [], |r| r.get(0)).unwrap_or(-1);
    check("samples.recv_ts stamped on every new row", unstamped == 0, format!("null={unstamped}"));
    let pending = store::outbox_pending(&e.db).unwrap_or(-1);
    check("outbox empty: no graph write lost or queued", pending == 0 && e.outbox_queued == 0, format!("pending={pending}"));
    let parks: Vec<&Map<String, Value>> = props_of(&e, "ParkSession").into_iter().filter(|p| p["status"] == "closed").collect();
    check(
        "ParkSession gate flags (contactor_closed_start/end, heater/hvac/sentry_seen)",
        parks.len() == 2
            && parks.iter().all(|p| ["contactor_closed_start", "contactor_closed_end", "heater_seen", "hvac_seen", "sentry_seen"].iter().all(|k| p.contains_key(*k)))
            && parks[0]["contactor_closed_start"] == true
            && parks[1]["heater_seen"] == true
            && parks[1]["sentry_seen"].is_null(),
        parks.iter().map(|p| format!("{}/{}/{}", p["contactor_closed_start"], p["heater_seen"], p["sentry_seen"])).collect::<Vec<_>>().join(" "),
    );
    let wx_links = e.g.matching("MATCH (e:Trip {trip_id: $id}), (w:WeatherObservation").count();
    check("mid-trip weather refreshed (start + every 10 km) and linked to the Trip", wx_links >= 4, format!("links={wx_links}"));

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

    let t_low = now + SNAPSHOT_EVERY_S;
    let low = json!({"data": {"Vin": vin, "CreatedAt": iso(t_low), "IsResend": false, "PackVoltage": 60.46, "NominalFullPackEnergyKwh": 62.78},
        "metadata": {"txtype": "V", "vin": vin}, "msg": "record_payload", "vin": vin});
    let _ = e.feed(&low.to_string());
    let raw: Option<f64> = e.db.query_row("SELECT num FROM samples WHERE vin=? AND name='PackVoltage' AND ts=?", rusqlite::params![vin, t_low], |r| r.get(0)).ok();
    let sid = format!("snap-{}-{}", e.vehicle_key(vin).unwrap_or_default(), iso(t_low));
    let snap = e.g.calls.iter().rev().find(|(c, p)| c.contains("MERGE (e:BatterySnapshot ") && p["id"] == json!(sid)).map(|(_, p)| p["props"].clone());
    check(
        "PackVoltage < 200 V kept raw in SQLite, null + contactors_open=true in BatterySnapshot",
        raw == Some(60.46) && snap.as_ref().is_some_and(|s| s["pack_voltage_v"].is_null() && s.get("pack_voltage_v").is_some() && s["contactors_open"] == true),
        format!("raw={raw:?} snap_pv={:?}", snap.as_ref().map(|s| s["pack_voltage_v"].clone())),
    );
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
