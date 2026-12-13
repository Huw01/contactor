use contactor::engine::Engine;
use contactor::sink::FakeSink;
use contactor::store::SCHEMA_SQL;
use rusqlite::Connection;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Reply {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    fn has_header(&self, name: &str) -> bool {
        self.head.lines().any(|l| l.to_ascii_lowercase().starts_with(&format!("{}:", name.to_ascii_lowercase())))
    }
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("contactor-serve-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn boot(data_dir: &Path, args: &[&str]) -> Server {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_contactor"));
    for (k, _) in std::env::vars() {
        if ["DASHBOARD_", "SQLITE_", "PRIVACY_", "CONTACTOR_"].iter().any(|p| k.starts_with(p)) {
            cmd.env_remove(k);
        }
    }
    let mut child = cmd
        .arg("serve")
        .args(["--port", "0"])
        .args(args)
        .env("CONTACTOR_DATA_DIR", data_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = line
        .split_whitespace()
        .find_map(|w| w.strip_prefix("http://127.0.0.1:"))
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("no LISTENING line: {line:?}"));
    Server { child, port }
}

fn ask(port: u16, method: &str, path: &str, extra: &[(&str, &str)]) -> Reply {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    if !extra.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("Host: 127.0.0.1:{port}\r\n"));
    }
    for (k, v) in extra {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let body = raw.get(split + 4..).unwrap_or_default().to_vec();
    let status = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    Reply { status, head, body }
}

fn get(port: u16, path: &str) -> Reply {
    ask(port, "GET", path, &[])
}

#[test]
fn replay_serves_every_route_with_security_headers_and_no_cors() {
    let dir = scratch("replay");
    let s = boot(&dir, &["--mode", "replay"]);
    for path in ["/", "/cockpit", "/consumer", "/wiki", "/replay", "/replay/fixture.json", "/replay/legal-speed.json", "/replay/counterfactual.js", "/replay/contactor_physics_bg.wasm", "/api/health", "/api/schema", "/api/vehicles", "/api/snapshot", "/api/critical-segments"] {
        let r = get(s.port, path);
        assert_eq!(r.status, 200, "{path}");
        for h in ["Content-Security-Policy", "X-Content-Type-Options", "X-Frame-Options", "Referrer-Policy"] {
            assert!(r.has_header(h), "{path} missing {h}");
        }
        assert!(!r.head.to_ascii_lowercase().contains("access-control-"), "{path} leaks CORS");
    }
    assert_eq!(get(s.port, "/api/health").json()["mode"], "replay");
    assert_eq!(get(s.port, "/api/vehicles").json()["model_count"], 5);
    assert_eq!(get(s.port, "/api/snapshot").json()["contract"], "contactor-dashboard-api/1");
    let crit = get(s.port, "/api/critical-segments?decel=-4");
    assert_eq!(crit.status, 200);
    let body = crit.json();
    assert_eq!(body["privacy"], true);
    assert_eq!(body["source"], "replay");
    assert_eq!(body["coordinates"], "relative_displacement_only");
    assert!(body["segments"].as_array().is_some_and(|a| a.is_empty()));
    assert_eq!(body["thresholds"]["hard_decel_mps2"].as_f64(), Some(-4.0));
    let crit_text = String::from_utf8_lossy(&crit.body);
    assert!(!crit_text.contains("latitude") && !crit_text.contains("\"lat\"") && !crit_text.contains("longitude"));
    assert_eq!(get(s.port, "/api/critical-segments?decel=2").status, 400);
    assert_eq!(get(s.port, "/nope").status, 404);
    let replay = get(s.port, "/replay");
    assert!(replay.body.windows(4).any(|w| w == b"Real"));
    let wasm = get(s.port, "/replay/contactor_physics_bg.wasm");
    assert!(wasm.head.to_ascii_lowercase().contains("content-type: application/wasm"));
}

#[test]
fn foreign_hosts_origins_and_write_methods_are_refused() {
    let dir = scratch("refuse");
    let s = boot(&dir, &["--mode", "replay"]);
    assert_eq!(ask(s.port, "GET", "/api/health", &[("Host", "evil.com")]).status, 403);
    assert_eq!(ask(s.port, "GET", "/api/health", &[("Origin", "https://evil.com")]).status, 403);
    assert_eq!(ask(s.port, "GET", "/api/health", &[("Host", "127.0.0.1:1")]).status, 403);
    assert_eq!(ask(s.port, "GET", "/api/health", &[("Origin", &format!("http://localhost:{}", s.port))]).status, 200);
    for m in ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"] {
        let r = ask(s.port, m, "/api/snapshot", &[]);
        assert_eq!(r.status, 405, "{m}");
        assert!(r.head.contains("Allow: GET, HEAD"), "{m}");
    }
    let head = ask(s.port, "HEAD", "/", &[]);
    assert_eq!((head.status, head.body.len()), (200, 0));
}

#[test]
fn stream_emits_hello_snapshot_and_bye() {
    let dir = scratch("stream");
    let s = boot(&dir, &["--mode", "replay"]);
    let r = get(s.port, "/api/stream?interval=0.05&max=3");
    assert_eq!(r.status, 200);
    assert!(r.head.contains("text/event-stream"));
    let events: Vec<String> = String::from_utf8_lossy(&r.body).lines().filter_map(|l| l.strip_prefix("event: ").map(str::to_owned)).collect();
    assert_eq!(events.first().map(String::as_str), Some("hello"));
    assert!(events.iter().any(|e| e == "snapshot"));
    assert_eq!(events.last().map(String::as_str), Some("bye"));
}

#[test]
fn live_mode_reads_the_database_without_writing_to_it() {
    let dir = scratch("live");
    let db_path = dir.join("raw_telemetry.db");
    {
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(SCHEMA_SQL).unwrap();
        let mut e = Engine::new(db, FakeSink::default(), false, true);
        for l in include_str!("fixtures/server_log_sample.jsonl").lines().filter(|l| !l.trim().is_empty()) {
            e.feed(l).unwrap();
        }
    }
    let before = std::fs::read(&db_path).unwrap();
    let db_arg = db_path.to_string_lossy().into_owned();
    let s = boot(&dir, &["--mode", "live", "--db", &db_arg, "--fake-now", "1765599300"]);
    assert_eq!(get(s.port, "/api/health").json()["mode"], "live");
    let snap = get(s.port, "/api/snapshot");
    assert_eq!(snap.status, 200);
    assert_eq!(snap.json()["contract"], "contactor-dashboard-api/1");
    drop(s);
    assert_eq!(std::fs::read(&db_path).unwrap(), before, "live mode must never write");
    assert!(!dir.join("raw_telemetry.db-wal").exists());
}

#[test]
fn explicit_live_mode_without_a_database_fails_loudly() {
    let dir = scratch("nodb");
    let missing = dir.join("absent.db").to_string_lossy().into_owned();
    let out = Command::new(env!("CARGO_BIN_EXE_contactor"))
        .args(["serve", "--port", "0", "--mode", "live", "--db", &missing])
        .env("CONTACTOR_DATA_DIR", &dir)
        .output()
        .unwrap();
    assert!(!out.status.success());
}

#[test]
fn live_critical_segments_hide_the_vehicle_identifier() {
    let dir = scratch("critical");
    let db_path = dir.join("raw_telemetry.db");
    let vin = "SYNTHETIC00TEST001";
    let t0 = 1_700_000_000i64;
    {
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(SCHEMA_SQL).unwrap();
        let mph = 20.0 / contactor::critical_events::MPH_TO_MPS;
        let put = |ts: i64, name: &str, num: Option<f64>, txt: Option<&str>| {
            db.execute(
                "INSERT INTO samples(vin, ts, name, num, txt, resend, recv_ts) VALUES (?1,?2,?3,?4,?5,0,?2)",
                rusqlite::params![vin, ts, name, num, txt],
            )
            .unwrap();
        };
        put(t0, "VehicleSpeed", Some(mph), None);
        put(t0, "PackVoltage", Some(400.0), None);
        put(t0, "PackCurrent", Some(-20.0), None);
        put(t0, "AutopilotState", None, Some("SelfDriving"));
        put(t0, "LongitudinalAcceleration", Some(0.0), None);
        put(t0 + 1, "VehicleSpeed", Some(mph), None);
        put(t0 + 1, "PackVoltage", Some(350.0), None);
        put(t0 + 1, "PackCurrent", Some(-500.0), None);
        put(t0 + 1, "LongitudinalAcceleration", Some(-6.0), None);
        put(t0 + 1, "BrakePedal", Some(1.0), None);
        put(t0 + 1, "AutopilotState", None, Some("none"));
    }
    let before = std::fs::read(&db_path).unwrap();
    let db_arg = db_path.to_string_lossy().into_owned();
    let s = boot(&dir, &["--mode", "live", "--db", &db_arg, "--fake-now", "1700000010"]);
    let r = get(s.port, "/api/critical-segments?from=1700000000&to=1700000010");
    assert_eq!(r.status, 200, "{}", String::from_utf8_lossy(&r.body));
    let body = r.json();
    assert_eq!(body["source"], "sqlite");
    assert_eq!(body["privacy"], true);
    let text = String::from_utf8_lossy(&r.body);
    assert!(!text.contains(vin));
    assert!(body["vehicle_key"].as_str().is_some_and(|k| k.starts_with("vk") && k.len() == 14));
    let reasons = body["segments"][0]["reasons"].to_string();
    assert!(reasons.contains("hard_decel"), "{reasons}");
    assert!(reasons.contains("voltage_sag"), "{reasons}");
    assert!(!text.contains("latitude") && !text.contains("\"lat\""));
    drop(s);
    assert_eq!(std::fs::read(&db_path).unwrap(), before, "critical-segments must not write the database");
}

#[test]
fn critical_segments_self_test_passes() {
    let out = Command::new(env!("CARGO_BIN_EXE_contactor")).args(["critical-segments", "--self-test"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}{}", String::from_utf8_lossy(&out.stderr));
    assert!(text.contains("SELF-TEST PASSED"));
    assert!(!text.contains("FAIL "));
}

#[test]
fn decode_vin_cli_self_test_passes() {
    let out = Command::new(env!("CARGO_BIN_EXE_contactor")).args(["decode-vin", "--self-test"]).output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("SELF-TEST PASS: 16 tests, 0 failures, 0 errors"));
}
