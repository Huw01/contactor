use contactor::engine::Engine;
use contactor::sink::FakeSink;
use contactor::store::{self, SCHEMA_SQL};
use rusqlite::Connection;
use std::io::Write;
use std::process::{Command, Stdio};

const FIXTURE: &str = include_str!("fixtures/server_log_sample.jsonl");
const SALT: &str = "ingestbatchsalt0123456789";

type Dump = (Vec<(String, i64, String, Option<f64>, Option<String>, Option<f64>, Option<f64>, i64)>, Vec<(i64, String, String)>, Vec<(String, String)>);

fn dump(db: &Connection) -> Dump {
    let samples = db
        .prepare("SELECT vin, ts, name, num, txt, lat, lon, resend FROM samples ORDER BY vin, ts, name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let events = db.prepare("SELECT CASE WHEN kind = 'errors' THEN 0 ELSE ts END, kind, body FROM events ORDER BY id").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    let state = db.prepare("SELECT vin, body FROM state ORDER BY vin").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
    (samples, events, state)
}

fn engine() -> Engine<FakeSink> {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(SCHEMA_SQL).unwrap();
    store::meta_set(&db, "vehicle_key_salt", SALT).unwrap();
    Engine::new(db, FakeSink::default(), false, true)
}

fn lines(n: usize) -> Vec<&'static str> {
    FIXTURE.lines().filter(|l| !l.trim().is_empty()).cycle().take(n).collect()
}

#[test]
fn feeding_inside_one_batch_matches_feeding_line_by_line() {
    let mut a = engine();
    for l in lines(11) {
        a.feed(l).unwrap();
    }
    let mut b = engine();
    store::begin(&b.db, "contactor_batch").unwrap();
    for l in lines(11) {
        b.feed(l).unwrap();
    }
    store::finish(&b.db, "contactor_batch", true).unwrap();
    assert!(b.db.is_autocommit());
    assert_eq!(dump(&a.db), dump(&b.db));
    assert_eq!(a.g.calls, b.g.calls);
    assert!(!dump(&a.db).2.is_empty());
}

#[test]
fn replay_db_commits_and_rebuilds_the_live_episodes() {
    let mut e = engine();
    for l in lines(11) {
        e.feed(l).unwrap();
    }
    let live = dump(&e.db);
    let parks = |e: &Engine<FakeSink>| e.g.matching("MERGE (e:ParkSession ").map(|p| p["id"].to_string()).collect::<Vec<_>>();
    let live_parks = parks(&e);
    e.g.calls.clear();
    e.replay_db().unwrap();
    assert!(e.db.is_autocommit(), "replay leaves no open transaction");
    let replayed = dump(&e.db);
    assert_eq!((&replayed.0, &replayed.1), (&live.0, &live.1));
    assert_eq!(replayed.2.len(), 1);
    assert!(replayed.2[0].1.contains("\"park\": {\"id\": \"park-vk"), "{}", replayed.2[0].1);
    assert_eq!(parks(&e), live_parks);
}

#[test]
fn stdin_mode_commits_every_line_it_reads() {
    let dir = std::env::temp_dir().join(format!("contactor-ingest-batch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let db = dir.join("t.db");
    {
        let c = store::open_db(&db).unwrap();
        store::meta_set(&c, "vehicle_key_salt", SALT).unwrap();
    }
    let mut input = String::new();
    for l in lines(3000) {
        input.push_str(l);
        input.push('\n');
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_contactor"))
        .args(["--stdin", "--dry-run", "--offline", "--env", "/dev/null", "--db"])
        .arg(&db)
        .env("HOME", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("record error"));
    let mut want = engine();
    for l in lines(3000) {
        want.feed(l).unwrap();
    }
    let got = dump(&Connection::open(&db).unwrap());
    assert_eq!(got, dump(&want.db));
    let _ = std::fs::remove_dir_all(&dir);
}
