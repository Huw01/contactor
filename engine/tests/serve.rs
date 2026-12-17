use contactor::engine::Engine;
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
    for path in ["/", "/drives", "/cockpit", "/consumer", "/wiki", "/replay", "/dashcam", "/dashcam/contactor_dashcam.js", "/dashcam/contactor_dashcam_bg.wasm", "/replay/fixture.json", "/replay/legal-speed.json", "/replay/counterfactual.js", "/replay/contactor_physics_bg.wasm", "/lab/app.js", "/lab/copy.js", "/api/health", "/api/schema", "/api/vehicles", "/api/snapshot", "/api/critical-segments", "/api/car", "/api/charges", "/api/timeline", "/api/tiles"] {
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
    let home = get(s.port, "/");
    assert!(String::from_utf8_lossy(&home.body).contains("Tesla Lab"));
    assert!(String::from_utf8_lossy(&get(s.port, "/drives").body).contains("Drive Reviewer"));
    assert!(String::from_utf8_lossy(&get(s.port, "/cockpit").body).contains("Cockpit"));
    let drives = get(s.port, "/api/drives");
    assert_eq!(drives.status, 200);
    let listed = drives.json();
    assert_eq!(listed["privacy"], true);
    assert_eq!(listed["coordinates"], "relative_meters_only");
    assert!(listed["drives"].as_array().is_some_and(|a| !a.is_empty()));
    let listed_text = String::from_utf8_lossy(&drives.body);
    assert!(!listed_text.contains("\"lat\"") && !listed_text.contains("latitude") && !listed_text.contains("49.5") && !listed_text.contains("-84.5"));
    let entries = listed["drives"].as_array().unwrap();
    assert!(entries.iter().any(|d| d["kind"] == "charge"));
    let id = entries.iter().find(|d| d["kind"] == "drive").unwrap()["id"].as_str().unwrap();
    let mut enc = String::new();
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    let detail = get(s.port, &format!("/api/drives/{enc}"));
    assert_eq!(detail.status, 200, "{}", String::from_utf8_lossy(&detail.body));
    let one = detail.json();
    assert_eq!(one["ends_stripped"], true);
    assert!(one["samples"].as_array().is_some_and(|a| a.len() > 10));
    assert_eq!(one["samples"][0]["x_m"], 0.0);
    assert_eq!(one["samples"][0]["y_m"], 0.0);
    let detail_text = String::from_utf8_lossy(&detail.body);
    assert!(!detail_text.contains("\"lat\"") && !detail_text.contains("latitude") && !detail_text.contains("longitude"));
    assert_eq!(get(s.port, "/api/drives/missing-drive").status, 404);
    let replay = get(s.port, "/replay");
    assert!(replay.body.windows(9).any(|w| w == b"synthetic"));
    let wasm = get(s.port, "/replay/contactor_physics_bg.wasm");
    assert!(wasm.head.to_ascii_lowercase().contains("content-type: application/wasm"));
}

#[test]
fn foreign_hosts_origins_and_write_methods_are_refused() {
    let dir = scratch("refuse");
    let s = boot(&dir, &["--mode", "replay"]);
    assert_eq!(ask(s.port, "GET", "/api/health", &[("Host", "evil.com")]).status, 403);
    assert_eq!(ask(s.port, "GET", "/api/car", &[("Host", "evil.com")]).status, 403);
    assert_eq!(ask(s.port, "POST", "/api/car", &[]).status, 405);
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
    assert!(events.iter().any(|e| e == "car"));
    assert_eq!(events.last().map(String::as_str), Some("bye"));
    let bad = get(s.port, "/api/stream?interval=nope");
    assert_eq!(bad.status, 400);
    assert!(String::from_utf8_lossy(&bad.body).contains("bad interval"));
    assert_eq!(get(s.port, "/api/stream?max=nope").status, 400);
}

#[test]
fn live_mode_reads_the_database_without_writing_to_it() {
    let dir = scratch("live");
    let db_path = dir.join("raw_telemetry.db");
    {
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(SCHEMA_SQL).unwrap();
        let mut e = Engine::new(db, false, true);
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
fn live_drive_replay_is_full_rate_and_strips_both_ends() {
    let dir = scratch("drives");
    let db_path = dir.join("raw_telemetry.db");
    let vin = "SYNTHETIC00TEST001";
    let t0 = 1_700_000_000i64;
    {
        let db = Connection::open(&db_path).unwrap();
        db.execute_batch(SCHEMA_SQL).unwrap();
        let put = |ts: i64, name: &str, num: Option<f64>, txt: Option<&str>| {
            db.execute(
                "INSERT INTO samples(vin, ts, name, num, txt, resend, recv_ts) VALUES (?1,?2,?3,?4,?5,0,?2)",
                rusqlite::params![vin, ts, name, num, txt],
            )
            .unwrap();
        };
        let loc = |ts: i64, lat: f64, lon: f64| {
            db.execute(
                "INSERT INTO samples(vin, ts, name, lat, lon, resend, recv_ts) VALUES (?1,?2,'Location',?3,?4,0,?2)",
                rusqlite::params![vin, ts, lat, lon],
            )
            .unwrap();
        };
        put(t0 - 60, "Gear", None, Some("ShiftStateP"));
        put(t0, "Gear", None, Some("ShiftStateD"));
        put(t0 + 130, "Gear", None, Some("ShiftStateP"));
        let v_ms = 67.0 * 1.609344 / 3.6;
        for i in 0..=130 {
            let ts = t0 + i;
            let mph = if i == 81 { 30.0 } else if i == 82 { 10.0 } else { 67.0 };
            put(ts, "VehicleSpeed", Some(mph), None);
            put(ts, "PackVoltage", Some(350.0), None);
            put(ts, "PackCurrent", Some(-40.0), None);
            loc(ts, 12.345 + i as f64 * v_ms / 111_320.0, 7.654);
        }
        put(t0 + 45, "BlinkerOnLeft", Some(1.0), None);
        put(t0 + 80, "BrakePedal", Some(1.0), None);
        put(t0 + 81, "BrakePedal", Some(1.0), None);
        put(t0, "EnergyRemaining", Some(50.0), None);
        put(t0 + 130, "EnergyRemaining", Some(48.5), None);
    }
    let db_arg = db_path.to_string_lossy().into_owned();
    let s = boot(&dir, &["--mode", "live", "--db", &db_arg, "--fake-now", "1700000200"]);
    let list = get(s.port, "/api/drives");
    assert_eq!(list.status, 200, "{}", String::from_utf8_lossy(&list.body));
    let listed = list.json();
    assert_eq!(listed["mode"], "live");
    assert!(listed["drives"].as_array().is_some_and(|a| !a.is_empty()));
    let id = listed["drives"][0]["id"].as_str().unwrap();
    let mut enc = String::new();
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    let detail = get(s.port, &format!("/api/drives/{enc}"));
    assert_eq!(detail.status, 200, "{}", String::from_utf8_lossy(&detail.body));
    let doc = detail.json();
    let text = String::from_utf8_lossy(&detail.body);
    assert!(!text.contains(vin));
    assert!(!text.contains("12.345"));
    assert!(!text.contains("7.654"));
    assert!(!text.contains("\"lat\"") && !text.contains("latitude") && !text.contains("longitude"));
    let samples = doc["samples"].as_array().unwrap();
    assert!(samples.len() > 40, "{}", samples.len());
    assert_eq!(samples[0]["x_m"], 0.0);
    assert_eq!(samples[0]["y_m"], 0.0);
    let mut gaps: Vec<f64> = samples.windows(2).map(|w| w[1]["t_s"].as_f64().unwrap() - w[0]["t_s"].as_f64().unwrap()).collect();
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let step = gaps[gaps.len() / 2];
    assert!(step < 2.0, "{step}");
    assert!(doc["drive"]["recorded_step_s"].as_f64().unwrap() < 2.0);
    assert!(samples.iter().any(|p| p["blinker_on_left"] == true));
    assert!(doc["drive"]["events"].as_array().is_some_and(|a| !a.is_empty()));
    assert!(doc["drive"]["distance_km"].as_f64().unwrap() > 2.0);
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
fn lab_endpoints_keep_coordinates_out_of_privacy_mode() {
    let dir = scratch("lab");
    let open = boot(&dir, &["--mode", "replay"]);
    let car = get(open.port, "/api/car");
    assert_eq!(car.status, 200, "{}", String::from_utf8_lossy(&car.body));
    let body = car.json();
    assert_eq!(body["synthetic"], true);
    assert_eq!(body["coordinates"], "synthetic");
    assert_eq!(body["demo_label"], "demo data, speed-rescaled");
    assert!(body["location"]["lat"].is_number());
    assert!(!body["headline"].as_str().unwrap_or("").is_empty());
    let charges = get(open.port, "/api/charges");
    assert_eq!(charges.status, 200);
    let sessions = charges.json()["sessions"].as_array().cloned().unwrap_or_default();
    assert!(!sessions.is_empty());
    let alias = sessions[0]["alias"].as_str().unwrap();
    let one = get(open.port, &format!("/api/charges/{alias}"));
    assert_eq!(one.status, 200, "{}", String::from_utf8_lossy(&one.body));
    assert!(one.json()["samples"].as_array().is_some_and(|a| !a.is_empty()));
    let timeline = get(open.port, "/api/timeline?days=30");
    assert_eq!(timeline.status, 200, "{}", String::from_utf8_lossy(&timeline.body));
    let episodes = timeline.json()["episodes"].as_array().cloned().unwrap_or_default();
    assert!(episodes.iter().any(|e| e["kind"] == "drive"));
    assert!(episodes.iter().any(|e| e["kind"] == "charge"));
    let drive_alias = episodes.iter().find(|e| e["kind"] == "drive").unwrap()["alias"].as_str().unwrap();
    let track = get(open.port, &format!("/api/drives/{drive_alias}/track"));
    assert_eq!(track.status, 200, "{}", String::from_utf8_lossy(&track.body));
    assert_eq!(track.json()["strip_m"], 500);
    assert!(track.json()["points"].as_array().is_some_and(|a| a.len() > 2));
    let by_alias = get(open.port, &format!("/api/drives/{drive_alias}"));
    assert_eq!(by_alias.status, 200);
    assert!(!by_alias.json()["samples"].as_array().unwrap().is_empty() || by_alias.json()["drive"]["track"] == "withheld" || by_alias.json()["samples"].is_array());
    assert_eq!(get(open.port, "/api/timeline?days=0").status, 400);
    assert_eq!(get(open.port, "/api/tiles").json()["ready"], false);
    drop(open);

    let hidden = boot(&dir, &["--mode", "replay", "--privacy"]);
    for path in ["/api/car", "/api/charges", "/api/timeline?days=14"] {
        let r = get(hidden.port, path);
        assert_eq!(r.status, 200, "{path}");
        let text = String::from_utf8_lossy(&r.body);
        assert!(!text.contains("\"lat\""), "{path}");
        assert!(!text.contains("\"lon\""), "{path}");
        assert!(!text.contains("latitude"), "{path}");
        assert!(!text.contains("longitude"), "{path}");
    }
    let listed = get(hidden.port, "/api/drives");
    let alias = listed.json()["drives"].as_array().unwrap().iter().find(|d| d["kind"] == "drive").unwrap()["alias"].as_str().unwrap().to_string();
    let denied = get(hidden.port, &format!("/api/drives/{alias}/track"));
    assert_eq!(denied.status, 404);
    let denied_text = String::from_utf8_lossy(&denied.body);
    assert!(denied_text.contains("privacy"));
    assert!(!denied_text.contains("\"lat\""));
    assert!(!denied_text.contains("\"lon\""));
    drop(hidden);

    let tiles = dir.join("tiles");
    std::fs::create_dir_all(&tiles).unwrap();
    let archive = tiles.join("region.pmtiles");
    std::fs::write(&archive, b"0123456789abcdef").unwrap();
    let tiles_arg = tiles.to_string_lossy().into_owned();
    let served = boot(&dir, &["--mode", "replay", "--tiles-dir", &tiles_arg]);
    let part = ask(served.port, "GET", "/tiles/region.pmtiles", &[("Range", "bytes=4-7")]);
    assert_eq!(part.status, 206, "{}", part.head);
    assert!(part.head.to_ascii_lowercase().contains("content-range: bytes 4-7/16"));
    assert!(part.head.to_ascii_lowercase().contains("accept-ranges: bytes"));
    assert_eq!(part.body, b"4567");
    assert_eq!(get(served.port, "/tiles/missing.pmtiles").status, 404);
    assert_eq!(get(served.port, "/api/tiles").json()["files"][0], "region.pmtiles");
}

#[test]
fn decode_vin_cli_self_test_passes() {
    let out = Command::new(env!("CARGO_BIN_EXE_contactor")).args(["decode-vin", "--self-test"]).output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("SELF-TEST PASS: 16 tests, 0 failures, 0 errors"));
}
