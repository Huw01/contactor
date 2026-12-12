use contactor::engine::Engine;
use contactor::sink::FakeSink;
use contactor::store::SCHEMA_SQL;
use rusqlite::Connection;
use serde_json::Value;

const VIN: &str = "SYNTHETIC00TEST001";

fn engine() -> Engine<FakeSink> {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA_SQL).unwrap();
    Engine::new(db, FakeSink::default(), false, true)
}

fn fixture() -> Vec<&'static str> {
    include_str!("fixtures/server_log_sample.jsonl").lines().filter(|l| !l.trim().is_empty()).collect()
}

#[test]
fn real_server_log_lines_ingest_cleanly() {
    let mut e = engine();
    for l in fixture() {
        e.feed(l).expect("no record error");
    }
    let evs: Vec<(i64, String, String)> = e
        .db
        .prepare("SELECT ts, kind, body FROM events ORDER BY id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let conn: Vec<&(i64, String, String)> = evs.iter().filter(|e| e.1 == "connectivity").collect();
    assert_eq!(conn.len(), 6);
    assert_eq!((conn[0].0, conn[0].2.contains("\"CONNECTED\"")), (1765599045, true), "integer CreatedAt parsed");
    assert_eq!((conn[1].0, conn[1].2.contains("\"DISCONNECTED\"")), (1765599178, true));
    assert!(evs.iter().any(|e| e.1 == "errors" && e.2.starts_with("{\"_list\": [")), "non-dict data kept as _list");
    assert_eq!(e.graph_errors, 0);
}

#[test]
fn real_wake_frame_opens_park_and_never_snapshots_bleed_voltage() {
    let mut e = engine();
    for l in fixture() {
        e.feed(l).unwrap();
    }
    let raw: f64 = e.db.query_row("SELECT num FROM samples WHERE name='PackVoltage' ORDER BY ts LIMIT 1", [], |r| r.get(0)).unwrap();
    assert!(raw < 200.0, "first wake frame really is open-contactor ({raw})");
    let parks: Vec<&serde_json::Map<String, Value>> = e.g.matching("MERGE (e:ParkSession ").collect();
    assert_eq!(parks.len(), 1);
    let id = parks[0]["id"].as_str().unwrap_or_default();
    assert!(id.starts_with("park-vk") && id.ends_with("-2025-12-13T04:10:43+00:00"), "{id}");
    assert!(!id.contains(VIN), "episode ids carry the salted vehicle key, never the VIN");
    assert_eq!(parks[0]["props"]["partial_start"], true);
    let snap = e.g.matching("MERGE (e:BatterySnapshot ").next().expect("periodic snapshot on first NominalFullPackEnergyKwh");
    assert_eq!(snap["props"]["pack_voltage_v"], Value::Null);
    assert_eq!(snap["props"]["contactors_open"], true);
    assert!(snap["props"]["nominal_full_pack_kwh"].as_f64().unwrap() > 60.0);
    let n: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE txt='<invalid>'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

#[test]
fn replay_db_rebuilds_the_same_episodes_from_sqlite() {
    let mut e = engine();
    for l in fixture() {
        e.feed(l).unwrap();
    }
    let live: Vec<String> = e.g.matching("MERGE (e:ParkSession ").map(|p| p["id"].to_string()).collect();
    e.g.calls.clear();
    e.replay_db().unwrap();
    let replayed: Vec<String> = e.g.matching("MERGE (e:ParkSession ").map(|p| p["id"].to_string()).collect();
    assert_eq!(live, replayed);
    assert_eq!(e.g.matching("MERGE (e:BatterySnapshot ").count(), 0, "replay takes no periodic snapshots");
}
