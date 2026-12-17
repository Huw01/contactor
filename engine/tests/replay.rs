use contactor::engine::Engine;
use contactor::store::SCHEMA_SQL;
use rusqlite::Connection;

const VIN: &str = "SYNTHETIC00TEST001";

fn engine() -> Engine {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA_SQL).unwrap();
    Engine::new(db, false, true)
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
}

#[test]
fn real_wake_frame_opens_park_and_never_snapshots_bleed_voltage() {
    let mut e = engine();
    for l in fixture() {
        e.feed(l).unwrap();
    }
    let raw: f64 = e.db.query_row("SELECT num FROM samples WHERE name='PackVoltage' ORDER BY ts LIMIT 1", [], |r| r.get(0)).unwrap();
    assert!(raw < 200.0, "first wake frame really is open-contactor ({raw})");
    let body: String = e.db.query_row("SELECT body FROM state", [], |r| r.get(0)).unwrap();
    assert!(body.contains("\"park\": {\"id\": \"park-vk"), "{body}");
    assert!(body.contains("-2025-12-13T04:10:43+00:00"), "{body}");
    assert!(!body.contains(VIN), "episode ids carry the salted vehicle key, never the VIN");
    let n: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE txt='<invalid>'", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

#[test]
fn replay_db_rebuilds_the_same_episodes_from_sqlite() {
    let mut e = engine();
    for l in fixture() {
        e.feed(l).unwrap();
    }
    let live: String = e.db.query_row("SELECT body FROM state", [], |r| r.get(0)).unwrap();
    e.replay_db().unwrap();
    let replayed: String = e.db.query_row("SELECT body FROM state", [], |r| r.get(0)).unwrap();
    assert_eq!(live, replayed);
}
