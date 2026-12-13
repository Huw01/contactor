use crate::pyjson::dumps;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value};
use std::path::Path;

pub const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS samples(
  vin TEXT NOT NULL, ts INTEGER NOT NULL, name TEXT NOT NULL,
  num REAL, txt TEXT, lat REAL, lon REAL, resend INTEGER DEFAULT 0, recv_ts INTEGER,
  PRIMARY KEY (vin, ts, name)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS samples_name_ts ON samples(vin, name, ts);
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, vin TEXT, ts INTEGER, kind TEXT, body TEXT);
CREATE TABLE IF NOT EXISTS state(vin TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS meta(k TEXT PRIMARY KEY, v TEXT);
CREATE TABLE IF NOT EXISTS weather_cache(obs_id TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS outbox(
  id INTEGER PRIMARY KEY AUTOINCREMENT, created_ts INTEGER NOT NULL, cypher TEXT NOT NULL,
  params_json TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, last_error TEXT);
";

pub fn init_schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(SCHEMA_SQL)?;
    migrate(db)
}

pub fn migrate(db: &Connection) -> rusqlite::Result<()> {
    let has: bool = db
        .prepare("SELECT 1 FROM pragma_table_info('samples') WHERE name='recv_ts'")?
        .exists([])?;
    if !has {
        db.execute_batch("ALTER TABLE samples ADD COLUMN recv_ts INTEGER")?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutboxRow {
    pub id: i64,
    pub cypher: String,
    pub params_json: String,
    pub attempts: i64,
}

pub const OUTBOX_MAX_ATTEMPTS: i64 = 20;

pub fn outbox_push(db: &Connection, created_ts: i64, cypher: &str, params_json: &str, err: &str) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO outbox(created_ts, cypher, params_json, attempts, last_error) VALUES (?,?,?,0,?)",
        params![created_ts, cypher, params_json, err],
    )?;
    Ok(db.last_insert_rowid())
}

pub fn outbox_head(db: &Connection) -> rusqlite::Result<Option<OutboxRow>> {
    db.query_row(
        "SELECT id, cypher, params_json, attempts FROM outbox WHERE attempts < ? ORDER BY id LIMIT 1",
        [OUTBOX_MAX_ATTEMPTS],
        |r| Ok(OutboxRow { id: r.get(0)?, cypher: r.get(1)?, params_json: r.get(2)?, attempts: r.get(3)? }),
    )
    .optional()
}

pub fn outbox_pending(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row("SELECT count(*) FROM outbox WHERE attempts < ?", [OUTBOX_MAX_ATTEMPTS], |r| r.get(0))
}

pub fn outbox_done(db: &Connection, id: i64) -> rusqlite::Result<()> {
    db.execute("DELETE FROM outbox WHERE id=?", [id]).map(|_| ())
}

pub fn outbox_failed(db: &Connection, id: i64, err: &str, permanent: bool) -> rusqlite::Result<()> {
    let err: String = err.chars().take(500).collect();
    let floor = if permanent { OUTBOX_MAX_ATTEMPTS } else { 0 };
    db.execute("UPDATE outbox SET attempts = max(attempts + 1, ?3), last_error = ?2 WHERE id = ?1", params![id, err, floor]).map(|_| ())
}

pub fn open_db(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(std::time::Duration::from_secs(30))?;
    db.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    db.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY;")?;
    init_schema(&db)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(db)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Num(f64),
    Txt(String),
    Loc(f64, f64),
}

impl Val {
    pub fn num(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            _ => None,
        }
    }
    pub fn txt(&self) -> Option<&str> {
        match self {
            Self::Txt(s) => Some(s),
            _ => None,
        }
    }
    pub fn to_json(&self) -> Value {
        match self {
            Self::Num(n) => serde_json::json!(n),
            Self::Txt(s) => Value::String(s.clone()),
            Self::Loc(a, b) => serde_json::json!([a, b]),
        }
    }
}

pub fn opt_json(v: &Option<Val>) -> Value {
    v.as_ref().map_or(Value::Null, Val::to_json)
}

#[derive(Debug, Clone)]
pub struct Row {
    pub ts: i64,
    pub num: Option<f64>,
    pub txt: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

fn row_val(num: Option<f64>, txt: Option<String>, lat: Option<f64>, lon: Option<f64>) -> Option<Val> {
    match (num, txt, lat, lon) {
        (Some(n), _, _, _) => Some(Val::Num(n)),
        (None, Some(t), _, _) => Some(Val::Txt(t)),
        (None, None, Some(a), Some(b)) => Some(Val::Loc(a, b)),
        _ => None,
    }
}

pub type Classified = (Option<f64>, Option<String>, Option<f64>, Option<f64>);

pub fn classify(v: &Value) -> Option<Classified> {
    match v {
        Value::Null => None,
        Value::String(s) if s == "<invalid>" => None,
        Value::Bool(b) => Some((Some(if *b { 1.0 } else { 0.0 }), None, None, None)),
        Value::Number(n) => Some((n.as_f64(), None, None, None)),
        Value::String(s) => Some((None, Some(s.clone()), None, None)),
        Value::Object(o) if o.contains_key("latitude") => {
            match (o.get("latitude").and_then(Value::as_f64), o.get("longitude").and_then(Value::as_f64)) {
                (Some(a), Some(b)) => Some((None, None, Some(a), Some(b))),
                _ => Some((None, Some(dumps(v)), None, None)),
            }
        }
        other => Some((None, Some(dumps(other)), None, None)),
    }
}

pub fn store(db: &Connection, vin: &str, ts: i64, sigs: &Map<String, Value>, resend: bool, recv_ts: i64) -> rusqlite::Result<Map<String, Value>> {
    begin(db, "contactor_store")?;
    let out = insert_samples(db, vin, ts, sigs, resend, recv_ts);
    finish(db, "contactor_store", out.is_ok())?;
    out
}

fn insert_samples(db: &Connection, vin: &str, ts: i64, sigs: &Map<String, Value>, resend: bool, recv_ts: i64) -> rusqlite::Result<Map<String, Value>> {
    let mut new = Map::new();
    let mut st = db.prepare_cached("INSERT OR IGNORE INTO samples(vin,ts,name,num,txt,lat,lon,resend,recv_ts) VALUES (?,?,?,?,?,?,?,?,?)")?;
    for (name, v) in sigs {
        let Some((num, txt, lat, lon)) = classify(v) else { continue };
        if st.execute(params![vin, ts, name, num, txt, lat, lon, resend as i64, recv_ts])? > 0 {
            new.insert(name.clone(), v.clone());
        }
    }
    Ok(new)
}

pub fn begin(db: &Connection, name: &str) -> rusqlite::Result<()> {
    db.execute_batch(&format!("SAVEPOINT {name}"))
}

pub fn finish(db: &Connection, name: &str, keep: bool) -> rusqlite::Result<()> {
    let released = if keep { db.execute_batch(&format!("RELEASE {name}")) } else { Err(rusqlite::Error::ExecuteReturnedResults) };
    match released {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = db.execute_batch(&format!("ROLLBACK TO {name}; RELEASE {name}"));
            if keep { Err(e) } else { Ok(()) }
        }
    }
}

const VAL_AT_SQL: &str = "SELECT num,txt,lat,lon FROM samples INDEXED BY samples_name_ts WHERE vin=? AND name=? AND ts<=? ORDER BY ts DESC LIMIT 1";
const SERIES_SQL: &str = "SELECT ts,num,txt,lat,lon FROM samples INDEXED BY samples_name_ts WHERE vin=? AND name=? AND ts BETWEEN ? AND ? ORDER BY ts";

pub fn val_at(db: &Connection, vin: &str, name: &str, t: i64) -> rusqlite::Result<Option<Val>> {
    let r = db
        .prepare_cached(VAL_AT_SQL)?
        .query_row(params![vin, name, t], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    Ok(r.and_then(|(a, b, c, d)| row_val(a, b, c, d)))
}

pub fn series(db: &Connection, vin: &str, name: &str, t0: i64, t1: i64) -> rusqlite::Result<Vec<Row>> {
    let mut st = db.prepare_cached(SERIES_SQL)?;
    let rows = st.query_map(params![vin, name, t0, t1], |r| {
        Ok(Row { ts: r.get(0)?, num: r.get(1)?, txt: r.get(2)?, lat: r.get(3)?, lon: r.get(4)? })
    })?;
    rows.collect()
}

pub fn meta_get(db: &Connection, k: &str) -> rusqlite::Result<Option<String>> {
    db.query_row("SELECT v FROM meta WHERE k=?", [k], |r| r.get(0)).optional()
}

pub fn meta_set(db: &Connection, k: &str, v: &str) -> rusqlite::Result<()> {
    db.execute("INSERT OR REPLACE INTO meta VALUES (?,?)", params![k, v]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD_SCHEMA: &str = "
CREATE TABLE samples(vin TEXT NOT NULL, ts INTEGER NOT NULL, name TEXT NOT NULL,
  num REAL, txt TEXT, lat REAL, lon REAL, resend INTEGER DEFAULT 0, PRIMARY KEY (vin, ts, name)) WITHOUT ROWID;
CREATE INDEX samples_name_ts ON samples(vin, name, ts);
CREATE TABLE events(id INTEGER PRIMARY KEY, vin TEXT, ts INTEGER, kind TEXT, body TEXT);
CREATE TABLE state(vin TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE meta(k TEXT PRIMARY KEY, v TEXT);
CREATE TABLE weather_cache(obs_id TEXT PRIMARY KEY, body TEXT NOT NULL);
INSERT INTO samples VALUES ('V', 100, 'Soc', 55.5, NULL, NULL, NULL, 0), ('V', 100, 'Gear', NULL, 'ShiftStateP', NULL, NULL, 1);
INSERT INTO meta VALUES ('follow:/x', '1234');
";

    fn cols(db: &Connection) -> Vec<String> {
        db.prepare("SELECT name FROM pragma_table_info('samples')").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    }

    #[test]
    fn migrates_an_old_db_in_place_and_idempotently() {
        let p = std::env::temp_dir().join(format!("contactor-migrate-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        Connection::open(&p).unwrap().execute_batch(OLD_SCHEMA).unwrap();
        let db = open_db(&p).unwrap();
        assert_eq!(cols(&db), ["vin", "ts", "name", "num", "txt", "lat", "lon", "resend", "recv_ts"]);
        type Row = (String, Option<f64>, Option<String>, i64, Option<i64>);
        let rows: Vec<Row> = db
            .prepare("SELECT name, num, txt, resend, recv_ts FROM samples ORDER BY name")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows, vec![("Gear".into(), None, Some("ShiftStateP".into()), 1, None), ("Soc".into(), Some(55.5), None, 0, None)], "old rows intact, recv_ts NULL");
        assert_eq!(meta_get(&db, "follow:/x").unwrap().as_deref(), Some("1234"), "follow offset preserved");
        assert_eq!(outbox_pending(&db).unwrap(), 0);
        drop(db);
        let db = open_db(&p).unwrap();
        assert_eq!(cols(&db).len(), 9);
        let mut sigs = Map::new();
        sigs.insert("Soc".into(), serde_json::json!(56.0));
        store(&db, "V", 200, &sigs, false, 1_797_000_000).unwrap();
        let r: i64 = db.query_row("SELECT recv_ts FROM samples WHERE ts=200", [], |r| r.get(0)).unwrap();
        assert_eq!(r, 1_797_000_000);
        let n: i64 = db.query_row("SELECT count(*) FROM samples", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 3);
        drop(db);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", p.display()));
        }
    }

    #[test]
    fn outbox_is_fifo_with_dead_letters() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        let a = outbox_push(&db, 1, "A", "{}", "down").unwrap();
        let b = outbox_push(&db, 2, "B", "{}", "down").unwrap();
        assert_eq!(outbox_head(&db).unwrap().unwrap().id, a);
        outbox_failed(&db, a, "still down", false).unwrap();
        assert_eq!(outbox_head(&db).unwrap().unwrap(), OutboxRow { id: a, cypher: "A".into(), params_json: "{}".into(), attempts: 1 });
        outbox_failed(&db, a, "syntax", true).unwrap();
        assert_eq!(outbox_head(&db).unwrap().unwrap().id, b, "dead letter skipped");
        outbox_done(&db, b).unwrap();
        assert_eq!((outbox_pending(&db).unwrap(), outbox_head(&db).unwrap()), (0, None));
        let total: i64 = db.query_row("SELECT count(*) FROM outbox", [], |r| r.get(0)).unwrap();
        assert_eq!(total, 1, "dead letter kept");
    }

    #[test]
    fn point_and_range_lookups_use_the_name_index() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        for sql in [
            "EXPLAIN QUERY PLAN SELECT num,txt,lat,lon FROM samples INDEXED BY samples_name_ts WHERE vin=? AND name=? AND ts<=? ORDER BY ts DESC LIMIT 1",
            "EXPLAIN QUERY PLAN SELECT ts,num,txt,lat,lon FROM samples INDEXED BY samples_name_ts WHERE vin=? AND name=? AND ts BETWEEN ? AND ? ORDER BY ts",
        ] {
            let n = sql.matches('?').count();
            let plan: Vec<String> = db
                .prepare(sql)
                .unwrap()
                .query_map(rusqlite::params_from_iter(std::iter::repeat_n(1, n)), |r| r.get(3))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert!(plan.iter().any(|p| p.contains("samples_name_ts") && p.contains("name=?")), "{plan:?}");
        }
    }

    #[test]
    fn lookups_pick_the_named_signal_across_dense_other_signals() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        let mut sigs = Map::new();
        sigs.insert("Odometer".into(), serde_json::json!(100.0));
        store(&db, "V", 10, &sigs, false, 0).unwrap();
        for t in 11..2000 {
            let mut s = Map::new();
            s.insert("VehicleSpeed".into(), serde_json::json!(t as f64));
            s.insert("Location".into(), serde_json::json!({"latitude": 1.0, "longitude": 2.0}));
            store(&db, "V", t, &s, false, 0).unwrap();
        }
        store(&db, "W", 1500, &sigs, false, 0).unwrap();
        assert_eq!(val_at(&db, "V", "Odometer", 1999).unwrap(), Some(Val::Num(100.0)));
        assert_eq!(val_at(&db, "V", "Odometer", 9).unwrap(), None);
        assert_eq!(val_at(&db, "V", "Location", 1999).unwrap(), Some(Val::Loc(1.0, 2.0)));
        let s = series(&db, "V", "VehicleSpeed", 100, 104).unwrap();
        assert_eq!(s.iter().map(|r| (r.ts, r.num)).collect::<Vec<_>>(), (100..=104).map(|t| (t, Some(t as f64))).collect::<Vec<_>>());
        assert!(series(&db, "V", "Odometer", 11, 2000).unwrap().is_empty());
    }

    #[test]
    fn per_signal_lookups_seek_the_name_index_instead_of_scanning_history() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(SCHEMA_SQL).unwrap();
        for sql in [VAL_AT_SQL, SERIES_SQL] {
            let plan: Vec<String> = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap().query_map(rusqlite::params_from_iter(vec![rusqlite::types::Null; sql.matches('?').count()]), |r| r.get(3)).unwrap().map(Result::unwrap).collect();
            assert!(plan.iter().any(|p| p.contains("samples_name_ts") && p.contains("name=?")), "{plan:?}");
        }
        for t in 0..400 {
            db.execute("INSERT INTO samples(vin,ts,name,num) VALUES ('V',?,'Soc',?)", params![t * 10, t as f64]).unwrap();
            db.execute("INSERT INTO samples(vin,ts,name,txt) VALUES ('V',?,'Gear','ShiftStateD')", params![t * 10 + 5]).unwrap();
        }
        assert_eq!(val_at(&db, "V", "Soc", 1234).unwrap(), Some(Val::Num(123.0)));
        assert_eq!(val_at(&db, "V", "Soc", -1).unwrap(), None);
        assert_eq!(val_at(&db, "V", "SentryMode", 4000).unwrap(), None);
        let s = series(&db, "V", "Gear", 100, 200).unwrap();
        assert_eq!(s.iter().map(|r| r.ts).collect::<Vec<_>>(), vec![105, 115, 125, 135, 145, 155, 165, 175, 185, 195]);
        assert!(series(&db, "V", "SentryMode", 0, 4000).unwrap().is_empty());
    }

    #[test]
    fn a_failed_record_rolls_back_alone_inside_an_open_batch() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        db.execute_batch("CREATE TEMP TRIGGER boom BEFORE INSERT ON samples WHEN NEW.name='Bad' BEGIN SELECT RAISE(ABORT, 'boom'); END;").unwrap();
        begin(&db, "contactor_batch").unwrap();
        let mut ok = Map::new();
        ok.insert("Soc".into(), serde_json::json!(50.0));
        store(&db, "V", 1, &ok, false, 0).unwrap();
        let mut bad = Map::new();
        bad.insert("Gear".into(), serde_json::json!("ShiftStateD"));
        bad.insert("Bad".into(), serde_json::json!(1.0));
        assert!(store(&db, "V", 2, &bad, false, 0).is_err());
        assert!(!db.is_autocommit(), "batch still open after a failed record");
        finish(&db, "contactor_batch", true).unwrap();
        assert!(db.is_autocommit());
        let rows: Vec<(i64, String)> = db.prepare("SELECT ts, name FROM samples ORDER BY ts").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        assert_eq!(rows, vec![(1, "Soc".to_string())]);
    }

    #[test]
    fn finish_without_keep_discards_the_savepoint() {
        let db = Connection::open_in_memory().unwrap();
        init_schema(&db).unwrap();
        begin(&db, "x").unwrap();
        meta_set(&db, "k", "v").unwrap();
        finish(&db, "x", false).unwrap();
        assert!(db.is_autocommit());
        assert_eq!(meta_get(&db, "k").unwrap(), None);
    }
}
