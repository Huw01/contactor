use super::assets::{self, Site};
use super::live::{Clock, LiveSource};
use super::replay::ReplaySource;
use super::util::{self, CivilZone, DashError, DR};
use super::{API_VERSION, App, ENGINE, SECTIONS, Source};
use crate::critical_events::{self, SegmentQuery};
use crate::paths::{self, Overrides};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const USAGE: &str = "usage: contactor serve [--port N] [--host 127.0.0.1|localhost] [--mode auto|replay|live] [--db PATH] [--data-dir DIR] [--dashboard-dir DIR] [--tiles-dir DIR] [--vehicles PATH] [--fixture PATH] [--privacy] [--home LAT,LON] [--vin VIN] [--tz NAME|NAME,±HH:MM,north_america|europe|none]";
pub const CSP: &str = "default-src 'none'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
pub const SECURITY_HEADERS: [(&str, &str); 6] = [
    ("Content-Security-Policy", CSP),
    ("X-Content-Type-Options", "nosniff"),
    ("X-Frame-Options", "DENY"),
    ("Referrer-Policy", "no-referrer"),
    ("Cross-Origin-Resource-Policy", "same-origin"),
    ("Cache-Control", "no-store"),
];
const ENV_PREFIXES: [&str; 4] = ["DASHBOARD_", "SQLITE_", "PRIVACY_", "CONTACTOR_"];
const MAX_CONNECTIONS: usize = 256;
const MAX_HEAD_BYTES: usize = 32 * 1024;
const FAKE_NOW_MAX: i64 = 32_503_680_000;
const JSON: &str = "application/json; charset=utf-8";
const HTML: &str = "text/html; charset=utf-8";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Live,
    Replay,
}

impl Mode {
    fn parse(s: &str) -> Option<Mode> {
        match s {
            "auto" => Some(Mode::Auto),
            "live" => Some(Mode::Live),
            "replay" => Some(Mode::Replay),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: IpAddr,
    pub port: u16,
    pub mode: Mode,
    pub db: PathBuf,
    pub privacy: bool,
    pub home: Option<(f64, f64)>,
    pub vin: Option<String>,
    pub fixture: Option<PathBuf>,
    pub dashboard_dir: Option<PathBuf>,
    pub vehicles: Option<PathBuf>,
    pub fake_now: Option<i64>,
    pub data_dir: PathBuf,
    pub tiles_dir: PathBuf,
    pub zone: CivilZone,
}

#[derive(Default)]
struct Flags {
    values: HashMap<&'static str, String>,
    privacy: bool,
}

const VALUE_FLAGS: [&str; 13] = ["--port", "--host", "--mode", "--db", "--data-dir", "--dashboard-dir", "--tiles-dir", "--vehicles", "--fixture", "--home", "--vin", "--fake-now", "--tz"];

fn parse_flags(args: &[String]) -> Result<Flags, String> {
    let mut f = Flags::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--privacy" {
            f.privacy = true;
            continue;
        }
        if arg == "-h" || arg == "--help" {
            return Err(USAGE.into());
        }
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let Some(&key) = VALUE_FLAGS.iter().find(|k| **k == name) else {
            return Err(format!("unknown argument {arg}\n{USAGE}"));
        };
        let value = match inline {
            Some(v) => v,
            None => it.next().cloned().ok_or(format!("{key} needs a value"))?,
        };
        f.values.insert(key, value);
    }
    Ok(f)
}

pub fn truthy(v: &str) -> bool {
    matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

fn expand(p: &str, home: Option<&OsString>) -> PathBuf {
    match (p.strip_prefix("~/"), home) {
        (Some(rest), Some(h)) => PathBuf::from(h).join(rest),
        _ if p == "~" => home.map_or_else(|| PathBuf::from(p), PathBuf::from),
        _ => PathBuf::from(p),
    }
}

fn checkout_root(start: &Path) -> Option<PathBuf> {
    start.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

pub fn parse_env_file(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().trim_matches('"').trim_matches('\'').to_string()))
        .collect()
}

pub fn load_env(env_file: &Path, cwd: &Path, process: &[(String, String)]) -> HashMap<String, String> {
    let mut warn: Vec<PathBuf> = vec![cwd.join(".env")];
    warn.extend(checkout_root(cwd).map(|r| r.join(".env")));
    warn.extend(std::env::current_exe().ok().and_then(|e| e.parent().and_then(checkout_root)).map(|r| r.join(".env")));
    warn.sort();
    warn.dedup();
    for p in warn.iter().filter(|p| p.is_file() && p.as_path() != env_file) {
        eprintln!("warning: ignoring {} (a .env inside the checkout is never read; put it in $CONTACTOR_DATA_DIR/.env)", p.display());
    }
    let mut env: HashMap<String, String> = HashMap::new();
    let inside_checkout = checkout_root(env_file.parent().unwrap_or(Path::new("/"))).is_some();
    if env_file.is_file() && !inside_checkout {
        if let Ok(text) = std::fs::read_to_string(env_file) {
            for (k, v) in parse_env_file(&text) {
                env.entry(k).or_insert(v);
            }
        }
    }
    for (k, v) in process.iter().filter(|(k, _)| ENV_PREFIXES.iter().any(|p| k.starts_with(p))) {
        env.insert(k.clone(), v.clone());
    }
    env
}

pub fn choose_bind(host: &str, in_container: bool) -> Result<IpAddr, String> {
    match host {
        "0.0.0.0" if in_container => Ok(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
        "127.0.0.1" | "localhost" => Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        _ => Err("DASHBOARD_HOST must be 127.0.0.1 or localhost (0.0.0.0 only with CONTACTOR_IN_CONTAINER=1). This dashboard has no auth; put an authenticated reverse proxy in front for remote access.".into()),
    }
}

fn zone_from_flag(spec: Option<&str>, host: CivilZone) -> Result<CivilZone, String> {
    match spec.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(host),
        Some(spec) => CivilZone::parse(spec),
    }
}

pub fn resolve_config(args: &[String], process: &[(String, String)], cwd: &Path) -> Result<Config, String> {
    let f = parse_flags(args)?;
    let getenv = |k: &str| process.iter().find(|(n, _)| n == k).map(|(_, v)| OsString::from(v));
    let home_dir = getenv("HOME");
    let flag_path = |k: &str| f.values.get(k).map(|v| expand(v, home_dir.as_ref()));
    let over = Overrides { data_dir: flag_path("--data-dir"), ..Default::default() };
    let p = paths::resolve(&over, &getenv, &|x| x.exists());
    let env = load_env(&p.env_file, cwd, process);
    let get = |k: &str| env.get(k).filter(|v| !v.is_empty()).cloned();
    let host = f.values.get("--host").cloned().or_else(|| get("DASHBOARD_HOST")).unwrap_or_else(|| "127.0.0.1".into());
    let in_container = getenv("CONTACTOR_IN_CONTAINER").is_some_and(|v| truthy(&v.to_string_lossy()));
    let bind = choose_bind(&host, in_container)?;
    let port_s = f.values.get("--port").cloned().or_else(|| get("DASHBOARD_PORT")).unwrap_or_else(|| "8767".into());
    let port: u16 = port_s.trim().parse().map_err(|_| format!("invalid port {port_s:?}"))?;
    let explicit = f.values.get("--mode").cloned();
    let mode_s = explicit.clone().or_else(|| get("DASHBOARD_MODE")).unwrap_or_else(|| "replay".into());
    let mut mode = Mode::parse(&mode_s).ok_or(format!("DASHBOARD_MODE must be replay, live or auto (got {mode_s:?})"))?;
    let db_s = f.values.get("--db").cloned().or_else(|| get("SQLITE_DB_PATH")).or_else(|| get("CONTACTOR_DB"));
    let db = db_s.map_or_else(|| p.data_dir.join("raw_telemetry.db"), |d| expand(&d, home_dir.as_ref()));
    let db = std::path::absolute(&db).unwrap_or(db);
    let have_db = db.is_file();
    if mode == Mode::Live && !have_db {
        if explicit.as_deref() == Some("live") {
            return Err(format!(
                "--mode live needs an existing raw_telemetry.db; not found at {}. Set --db, SQLITE_DB_PATH or CONTACTOR_DATA_DIR, or use --mode replay for the demo.",
                db.display()
            ));
        }
        eprintln!("no raw_telemetry.db at {} yet, starting the replay demo (synthetic data)", db.display());
        mode = Mode::Replay;
    }
    if mode == Mode::Auto && !have_db {
        mode = Mode::Replay;
    }
    let home = match f.values.get("--home") {
        None => None,
        Some(h) => Some(super::ingest::parse_home(h)?),
    };
    let fake_now = match f.values.get("--fake-now") {
        None => None,
        Some(v) => Some(v.trim().parse::<i64>().ok().filter(|t| (0..=FAKE_NOW_MAX).contains(t)).ok_or(format!("--fake-now must be a unix timestamp in seconds (got {v:?})"))?),
    };
    let opt_path = |flag: &str, var: &str| flag_path(flag).or_else(|| get(var).map(|v| expand(&v, home_dir.as_ref())));
    let home_path = home_dir.as_ref().map(PathBuf::from);
    let tiles_dir = flag_path("--tiles-dir").or_else(|| get("CONTACTOR_TILES_DIR").map(|v| expand(&v, home_dir.as_ref()))).unwrap_or_else(|| crate::tiles::default_tiles_dir(home_path.as_deref()));
    let spec = f.values.get("--tz").cloned().or_else(|| get("CONTACTOR_TZ"));
    let zone = zone_from_flag(spec.as_deref(), CivilZone::host())?;
    Ok(Config {
        bind,
        port,
        mode,
        db,
        privacy: f.privacy || get("PRIVACY_MODE").is_some_and(|v| truthy(&v)),
        home,
        vin: f.values.get("--vin").cloned(),
        fixture: opt_path("--fixture", "CONTACTOR_FIXTURE"),
        dashboard_dir: opt_path("--dashboard-dir", "CONTACTOR_DASHBOARD_DIR"),
        vehicles: opt_path("--vehicles", "CONTACTOR_VEHICLES_REGISTRY"),
        fake_now,
        data_dir: p.data_dir.clone(),
        tiles_dir,
        zone,
    })
}

pub struct Server {
    pub listener: TcpListener,
    pub port: u16,
    pub app: Arc<App>,
    pub site: Arc<Site>,
    pub tiles: PathBuf,
}

pub fn build(cfg: &Config) -> Result<Server, String> {
    util::install_zone(cfg.zone.clone());
    let site = Site::new(cfg.dashboard_dir.as_deref(), cfg.vehicles.as_deref())?;
    let replay = || -> Result<Source, String> {
        let bytes = match &cfg.fixture {
            Some(p) => std::fs::read(p).map_err(|e| format!("cannot read fixture {}: {e}", p.display()))?,
            None => assets::FIXTURE.to_vec(),
        };
        ReplaySource::new(&bytes).map(Source::Replay).map_err(|e| format!("bad replay fixture: {}", e.msg))
    };
    let live = || LiveSource::new(&cfg.db, cfg.vin.clone(), cfg.home, Clock::new(cfg.fake_now), &cfg.data_dir);
    let src = match cfg.mode {
        Mode::Replay => replay()?,
        Mode::Live => Source::Live(live()),
        Mode::Auto => {
            let l = live();
            if l.db_exists() && l.trip_count() >= 1 { Source::Live(l) } else { replay()? }
        }
    };
    let listener = TcpListener::bind((cfg.bind, cfg.port)).map_err(|e| format!("cannot bind {}:{}: {e}", cfg.bind, cfg.port))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    Ok(Server { listener, port, app: Arc::new(App::new(src, cfg.home, cfg.privacy)), site: Arc::new(site), tiles: cfg.tiles_dir.clone() })
}

pub fn serve_forever(s: Server) {
    let active = Arc::new(AtomicUsize::new(0));
    for conn in s.listener.incoming() {
        let Ok(stream) = conn else { continue };
        if active.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
            continue;
        }
        active.fetch_add(1, Ordering::SeqCst);
        let (app, site, active, port, tiles) = (s.app.clone(), s.site.clone(), active.clone(), s.port, s.tiles.clone());
        std::thread::spawn(move || {
            handle_connection(stream, &app, &site, port, &tiles);
            active.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

pub fn run(args: &[String]) -> i32 {
    let process: Vec<(String, String)> = std::env::vars().collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cfg = match resolve_config(args, &process, &cwd) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let server = match build(&cfg) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    println!(
        "LISTENING http://127.0.0.1:{}  Lab /  Drives /drives  Cockpit /cockpit  Consumer /consumer  Wiki /wiki  Replay /replay  mode={} privacy=True location={}",
        server.port,
        server.app.mode(),
        if server.app.omit_location() { "omitted" } else { "local" }
    );
    let _ = std::io::stdout().flush();
    serve_forever(server);
    0
}

pub struct Request {
    pub method: String,
    pub target: String,
    headers: Vec<(String, String)>,
}

impl Request {
    pub fn parse(head: &str) -> Option<Request> {
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split_whitespace();
        let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
        let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string())).collect();
        Some(Request { method, target, headers })
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_lowercase();
        self.headers.iter().find(|(k, _)| *k == name).map(|(_, v)| v.as_str())
    }

    pub fn host_count(&self) -> usize {
        self.headers.iter().filter(|(k, _)| k == "host").count()
    }

    pub fn absolute_authority(&self) -> Option<String> {
        let rest = self.target.strip_prefix("http://").or_else(|| self.target.strip_prefix("https://"))?;
        Some(rest.split(['/', '?', '#']).next().unwrap_or("").to_lowercase())
    }

    pub fn path(&self) -> &str {
        let t = self.target.as_str();
        let t = match t.strip_prefix("http://").or_else(|| t.strip_prefix("https://")) {
            Some(rest) => rest.find('/').map_or("/", |i| &rest[i..]),
            None => t,
        };
        t.split(['?', '#']).next().unwrap_or("/")
    }

    pub fn query(&self, key: &str) -> Option<String> {
        let q = self.target.split_once('?')?.1.split('#').next()?;
        q.split('&').filter_map(|kv| kv.split_once('=').or(Some((kv, "")))).find(|(k, _)| *k == key).map(|(_, v)| v.replace('+', " "))
    }
}

pub fn origin_ok(req: &Request, port: u16) -> bool {
    let ok_hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let host = req.header("host").unwrap_or("").to_lowercase();
    if req.host_count() != 1 || !ok_hosts.contains(&host) {
        return false;
    }
    if req.absolute_authority().is_some_and(|a| !ok_hosts.contains(&a)) {
        return false;
    }
    req.header("origin").is_none_or(|o| ok_hosts.iter().any(|h| o.to_lowercase() == format!("http://{h}")))
}

pub struct Response {
    pub code: u16,
    pub ctype: &'static str,
    pub body: Vec<u8>,
    pub allow: bool,
}

fn json_resp(code: u16, v: &Value) -> Response {
    Response { code, ctype: JSON, body: v.to_string().into_bytes(), allow: code == 405 }
}

fn error_resp(code: u16, msg: &str) -> Response {
    json_resp(code, &json!({"error": msg}))
}

pub fn internal_error(e: &DashError) -> Response {
    eprintln!("[api] 500 {}: {}", e.kind, e.msg);
    json_resp(500, &json!({"error": "internal", "kind": e.kind}))
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        400 => "Bad Request",
        503 => "Service Unavailable",
        403 => "Forbidden",
        404 => "Not Found",
        206 => "Partial Content",
        405 => "Method Not Allowed",
        416 => "Range Not Satisfiable",
        _ => "Internal Server Error",
    }
}

fn head_bytes(code: u16, ctype: &str, len: Option<usize>, allow: bool, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut h = format!("HTTP/1.1 {code} {}\r\nContent-Type: {ctype}\r\n", reason(code));
    if let Some(n) = len {
        h.push_str(&format!("Content-Length: {n}\r\n"));
    }
    for (k, v) in SECURITY_HEADERS.iter().chain(extra) {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    if allow {
        h.push_str("Allow: GET, HEAD\r\n");
    }
    h.push_str("Connection: close\r\n\r\n");
    h.into_bytes()
}

pub fn route(req: &Request, app: &App, site: &Site, port: u16, tiles: &Path) -> Response {
    if req.method != "GET" && req.method != "HEAD" {
        return error_resp(405, "read-only dashboard: GET only");
    }
    if req.host_count() > 1 {
        return error_resp(400, "exactly one Host header");
    }
    if !origin_ok(req, port) {
        return error_resp(403, "forbidden host or origin");
    }
    let path = req.path();
    let file = |a: &assets::Asset, ctype: &'static str| match a.bytes() {
        Ok(b) => Response { code: 200, ctype, body: b.into_owned(), allow: false },
        Err(e) => internal_error(&DashError::from(e)),
    };
    if let Some(p) = assets::page_for(path) {
        return file(site.page(p), HTML);
    }
    if let Some((asset, ctype)) = site.extra(path) {
        return file(asset, ctype);
    }
    if let Some((vendor, ctype)) = site.vendor_file(path) {
        return match std::fs::read(vendor) {
            Ok(b) => Response { code: 200, ctype, body: b, allow: false },
            Err(e) => internal_error(&DashError::from(e)),
        };
    }
    match path {
        "/api/vehicles" | "/api/vehicles/" => file(&site.registry, JSON),
        "/api/schema" => file(&site.schema, JSON),
        "/api/health" => match app.health() {
            Ok(()) => json_resp(200, &json!({"ok": true, "mode": app.mode(), "privacy": true, "api_version": API_VERSION, "engine": ENGINE})),
            Err(_) => json_resp(503, &json!({"ok": false, "error": "db_unavailable", "mode": app.mode(), "privacy": true, "api_version": API_VERSION, "engine": ENGINE})),
        },
        "/api/snapshot" => match app.snapshot() {
            Ok(s) => json_resp(200, &s),
            Err(e) if e.kind == "DbUnavailable" => json_resp(503, &json!({"error": "db_unavailable"})),
            Err(e) => internal_error(&e),
        },
        "/api/car" => api_value(app.car()),
        "/api/charges" | "/api/charges/" => api_opt(app.charges(None)),
        "/api/timeline" => {
            let days = match req.query("days") {
                None => 14,
                Some(v) => match v.trim().parse::<i64>() {
                    Ok(n) if (1..=120).contains(&n) => n,
                    _ => return error_resp(400, "days must be an integer from 1 to 120"),
                },
            };
            api_value(app.timeline_days(days))
        }
        "/api/tiles" => json_resp(200, &app.tile_index(tile_names(tiles))),
        "/api/drives" | "/api/drives/" => match app.drives(None) {
            Ok(Some(v)) => json_resp(200, &v),
            Ok(None) => error_resp(404, "not found"),
            Err(e) if e.kind == "DbUnavailable" => json_resp(503, &json!({"error": "db_unavailable"})),
            Err(e) if e.kind == "PrivacyLeak" => internal_error(&e),
            Err(e) => internal_error(&e),
        },
        "/api/critical-segments" => match SegmentQuery::from_query(|k| req.query(k)) {
            Ok(q) => match app.critical_segments(&q) {
                Ok(v) if !critical_events::leaks_identity(&v) => json_resp(200, &v),
                Ok(_) => internal_error(&DashError::new("PrivacyLeak", "critical-segments redaction failed")),
                Err(e) if e.kind == "DbUnavailable" => json_resp(503, &json!({"error": "db_unavailable"})),
                Err(e) if e.kind == "BadRequest" => error_resp(400, &e.msg),
                Err(e) => internal_error(&e),
            },
            Err(msg) => error_resp(400, &msg),
        },
        other => {
            if let Some(raw) = other.strip_prefix("/api/charges/") {
                let id = util::percent_decode(raw.trim_end_matches('/'));
                if id.is_empty() || id.contains('/') {
                    return error_resp(404, "not found");
                }
                return api_opt(app.charges(Some(&id)));
            }
            if let Some(raw) = other.strip_prefix("/api/drives/") {
                if let Some(id_raw) = raw.strip_suffix("/track") {
                    let id = util::percent_decode(id_raw.trim_end_matches('/'));
                    if id.is_empty() || id.contains('/') {
                        return error_resp(404, "not found");
                    }
                    return api_track(app.track(&id));
                }
                if raw.is_empty() || raw.contains('/') {
                    return error_resp(404, "not found");
                }
                let id = util::percent_decode(raw);
                if id.is_empty() || id.contains('/') {
                    return error_resp(404, "not found");
                }
                return match app.drives(Some(&id)) {
                    Ok(Some(v)) => json_resp(200, &v),
                    Ok(None) => error_resp(404, "not found"),
                    Err(e) if e.kind == "DbUnavailable" => json_resp(503, &json!({"error": "db_unavailable"})),
                    Err(e) if e.kind == "PrivacyLeak" => internal_error(&e),
                    Err(e) => internal_error(&e),
                };
            }
            error_resp(404, "not found")
        }
    }
}

fn api_value(r: DR<Value>) -> Response {
    match r {
        Ok(v) => json_resp(200, &v),
        Err(e) if e.kind == "DbUnavailable" => json_resp(503, &json!({"error": "db_unavailable"})),
        Err(e) => internal_error(&e),
    }
}

fn api_opt(r: DR<Option<Value>>) -> Response {
    match r {
        Ok(Some(v)) => json_resp(200, &v),
        Ok(None) => error_resp(404, "not found"),
        Err(e) if e.kind == "DbUnavailable" => json_resp(503, &json!({"error": "db_unavailable"})),
        Err(e) => internal_error(&e),
    }
}

fn api_track(r: DR<super::lab::TrackOut>) -> Response {
    match r {
        Ok(super::lab::TrackOut::Ready(v)) => json_resp(200, &v),
        Ok(super::lab::TrackOut::Missing) => error_resp(404, "not found"),
        Ok(super::lab::TrackOut::Omitted) => json_resp(404, &super::lab::omitted_track()),
        Err(e) if e.kind == "DbUnavailable" => json_resp(503, &json!({"error": "db_unavailable"})),
        Err(e) => internal_error(&e),
    }
}

fn tile_names(dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for ent in rd.flatten() {
            let name = ent.file_name().to_string_lossy().into_owned();
            if name.ends_with(".pmtiles") && !name.contains('/') && !name.contains("..") {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

enum ByteRange {
    Full,
    Part(u64, u64),
    Bad,
}

fn byte_range(header: Option<&str>, len: u64) -> ByteRange {
    let Some(h) = header else { return ByteRange::Full };
    let Some(spec) = h.trim().strip_prefix("bytes=") else { return ByteRange::Bad };
    let spec = spec.split(',').next().unwrap_or(spec).trim();
    let Some((a, b)) = spec.split_once('-') else { return ByteRange::Bad };
    if len == 0 {
        return ByteRange::Bad;
    }
    if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else { return ByteRange::Bad };
        if n == 0 {
            return ByteRange::Bad;
        }
        return ByteRange::Part(len.saturating_sub(n), len - 1);
    }
    let Ok(start) = a.parse::<u64>() else { return ByteRange::Bad };
    if start >= len {
        return ByteRange::Bad;
    }
    let end = if b.is_empty() {
        len - 1
    } else {
        let Ok(n) = b.parse::<u64>() else { return ByteRange::Bad };
        n.min(len - 1)
    };
    if end < start { ByteRange::Bad } else { ByteRange::Part(start, end) }
}

fn tile_head(code: u16, len: u64, content_range: Option<&str>) -> Vec<u8> {
    let mut h = format!(
        "HTTP/1.1 {code} {}\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\n",
        reason(code)
    );
    if let Some(r) = content_range {
        h.push_str(&format!("Content-Range: {r}\r\n"));
    }
    for (k, v) in SECURITY_HEADERS {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("Connection: close\r\n\r\n");
    h.into_bytes()
}

fn serve_pmtiles(stream: &mut TcpStream, req: &Request, dir: &Path, head_only: bool) {
    let name = req.path().trim_start_matches("/tiles/");
    let ok_name = !name.is_empty()
        && !name.contains('/')
        && !name.contains("..")
        && name.ends_with(".pmtiles")
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !ok_name {
        let r = error_resp(404, "not found");
        let mut out = head_bytes(r.code, r.ctype, Some(r.body.len()), false, &[]);
        if !head_only {
            out.extend_from_slice(&r.body);
        }
        let _ = stream.write_all(&out);
        return;
    }
    let mut file = match std::fs::File::open(dir.join(name)) {
        Ok(f) => f,
        Err(_) => {
            let r = error_resp(404, "not found");
            let mut out = head_bytes(r.code, r.ctype, Some(r.body.len()), false, &[]);
            if !head_only {
                out.extend_from_slice(&r.body);
            }
            let _ = stream.write_all(&out);
            return;
        }
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    match byte_range(req.header("range"), len) {
        ByteRange::Bad => {
            let _ = stream.write_all(&tile_head(416, 0, Some(&format!("bytes */{len}"))));
        }
        ByteRange::Full => {
            let _ = stream.write_all(&tile_head(200, len, None));
            if !head_only {
                let _ = std::io::copy(&mut file, stream);
            }
        }
        ByteRange::Part(start, end) => {
            let n = end - start + 1;
            let _ = stream.write_all(&tile_head(206, n, Some(&format!("bytes {start}-{end}/{len}"))));
            if head_only {
                return;
            }
            if file.seek(SeekFrom::Start(start)).is_err() {
                return;
            }
            let _ = std::io::copy(&mut file.take(n), stream);
        }
    }
}

fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        if buf.len() > MAX_HEAD_BYTES {
            return None;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    Some(String::from_utf8_lossy(&buf[..end]).into_owned())
}

fn handle_connection(mut stream: TcpStream, app: &App, site: &Site, port: u16, tiles: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let Some(req) = read_head(&mut stream).and_then(|h| Request::parse(&h)) else { return };
    if std::env::var_os("CONTACTOR_API_LOG").is_some() {
        eprintln!("[api] {} {}", req.method, req.path());
    }
    let head_only = req.method == "HEAD";
    let streaming = req.path() == "/api/stream" && (req.method == "GET" || head_only) && origin_ok(&req, port);
    if streaming {
        stream_events(&mut stream, &req, app, head_only);
        return;
    }
    if req.path().starts_with("/tiles/") && origin_ok(&req, port) && (req.method == "GET" || head_only) {
        serve_pmtiles(&mut stream, &req, tiles, head_only);
        return;
    }
    let r = route(&req, app, site, port, tiles);
    let mut out = head_bytes(r.code, r.ctype, Some(r.body.len()), r.allow, &[]);
    if !head_only {
        out.extend_from_slice(&r.body);
    }
    let _ = stream.write_all(&out);
    let _ = stream.flush();
}

pub struct StreamParams {
    pub interval: f64,
    pub max_events: u64,
    pub snapshot_every: f64,
}

pub fn stream_params(req: &Request, mode: &str) -> Result<StreamParams, String> {
    let f = |k: &str, d: &str| -> Result<f64, String> { req.query(k).unwrap_or_else(|| d.into()).trim().parse::<f64>().map_err(|_| format!("bad {k}")) };
    let interval = f("interval", if mode == "replay" { "2" } else { "5" })?.max(0.05);
    let max_events = req.query("max").unwrap_or_else(|| "0".into()).trim().parse::<u64>().map_err(|_| "bad max".to_string())?;
    let snapshot_every = f("snapshot_every", "60")?.max(1.0);
    Ok(StreamParams { interval, max_events, snapshot_every })
}

struct Emitter<'a> {
    out: &'a mut TcpStream,
    n: u64,
    max: u64,
}

enum Stop {
    Max,
    Gone,
}

impl Emitter<'_> {
    fn send(&mut self, name: &str, data: &Value, id: u64) -> bool {
        let frame = format!("event: {name}\nid: {id}\ndata: {data}\n\n");
        self.out.write_all(frame.as_bytes()).and_then(|_| self.out.flush()).is_ok()
    }

    fn ev(&mut self, name: &str, data: Value) -> Result<(), Stop> {
        self.n += 1;
        if !self.send(name, &data, self.n) {
            return Err(Stop::Gone);
        }
        if self.max > 0 && self.n >= self.max { Err(Stop::Max) } else { Ok(()) }
    }

    fn bye(&mut self, reason: &str) {
        let _ = self.send("bye", &json!({"reason": reason, "ts": super::util::now_ts() as i64}), 1_000_000);
    }
}

fn stream_events(stream: &mut TcpStream, req: &Request, app: &App, head_only: bool) {
    let p = match stream_params(req, app.mode()) {
        Ok(p) => p,
        Err(e) => {
            let r = error_resp(400, &e);
            let mut out = head_bytes(r.code, r.ctype, Some(r.body.len()), false, &[]);
            out.extend_from_slice(&r.body);
            let _ = stream.write_all(&out);
            return;
        }
    };
    let head = head_bytes(200, "text/event-stream; charset=utf-8", None, false, &[("X-Accel-Buffering", "no")]);
    if stream.write_all(&head).is_err() || head_only {
        return;
    }
    let mut em = Emitter { out: stream, n: 0, max: p.max_events };
    match pump(&mut em, app, &p) {
        Err(Stop::Max) => em.bye("max_events"),
        Err(Stop::Gone) => {}
        Ok(reason) => em.bye(reason),
    }
}

fn pump(em: &mut Emitter, app: &App, p: &StreamParams) -> Result<&'static str, Stop> {
    let now = || super::util::now_ts();
    em.ev("hello", json!({"api_version": API_VERSION, "mode": app.mode(), "privacy": true, "server_ts": now() as i64, "retry_ms": (p.interval * 1000.0) as i64, "sections": SECTIONS}))?;
    match app.snapshot() {
        Ok(s) => em.ev("snapshot", s)?,
        Err(e) => {
            internal_error(&e);
            return Ok("error");
        }
    }
    match app.car() {
        Ok(c) => em.ev("car", c)?,
        Err(e) => {
            internal_error(&e);
            return Ok("error");
        }
    }
    let (mut last_snap, mut last_hb) = (Instant::now(), Instant::now());
    let mut since = app.stream_cursor();
    loop {
        std::thread::sleep(Duration::from_secs_f64(p.interval));
        let (live, gs, tr) = match app.live_tick(since) {
            Ok(t) => t,
            Err(e) => {
                internal_error(&e);
                return Ok("error");
            }
        };
        if let Some(c) = app.stream_cursor() {
            since = Some(c);
        }
        em.ev("live", json!({"cursor_ts": live["ts"], "live": live}))?;
        match app.car() {
            Ok(c) => em.ev("car", c)?,
            Err(e) => {
                internal_error(&e);
                return Ok("error");
            }
        }
        for t in tr {
            em.ev("transition", t)?;
        }
        let skip = gs.len().saturating_sub(20);
        for s in gs.into_iter().skip(skip) {
            em.ev("gate_sample", s)?;
        }
        if last_hb.elapsed() >= Duration::from_secs(15) {
            last_hb = Instant::now();
            let seq = em.n;
            em.ev("heartbeat", json!({"ts": now() as i64, "seq": seq}))?;
        }
        if last_snap.elapsed().as_secs_f64() >= p.snapshot_every {
            last_snap = Instant::now();
            match app.snapshot() {
                Ok(s) => em.ev("snapshot", s)?,
                Err(e) => {
                    internal_error(&e);
                    return Ok("error");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::util::{CivilZone, DstRule};
    use super::*;

    fn req(raw: &str) -> Request {
        Request::parse(raw).unwrap_or(Request { method: String::new(), target: String::new(), headers: Vec::new() })
    }

    #[test]
    fn only_loopback_hosts_and_origins_on_our_port_pass() {
        assert!(origin_ok(&req("GET / HTTP/1.1\r\nHost: 127.0.0.1:8767"), 8767));
        assert!(origin_ok(&req("GET / HTTP/1.1\r\nhost: LOCALHOST:8767\r\nOrigin: http://localhost:8767"), 8767));
        assert!(!origin_ok(&req("GET / HTTP/1.1\r\nHost: evil.com"), 8767));
        assert!(!origin_ok(&req("GET / HTTP/1.1\r\nHost: 127.0.0.1:9999"), 8767));
        assert!(!origin_ok(&req("GET / HTTP/1.1\r\nHost: 127.0.0.1:8767\r\nOrigin: http://evil.com"), 8767));
        assert!(!origin_ok(&req("GET / HTTP/1.0"), 8767));
    }

    #[test]
    fn wildcard_bind_needs_a_container_and_routable_hosts_never_bind() {
        assert!(choose_bind("0.0.0.0", false).is_err_and(|e| e.contains("127.0.0.1")));
        assert!(choose_bind("0.0.0.0", true).is_ok());
        assert!(choose_bind("192.0.2.1", true).is_err());
        assert_eq!(choose_bind("localhost", false), Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    }

    #[test]
    fn env_file_parsing_matches_the_python_launcher() {
        let got = parse_env_file("# c\nA=1\n B = \"two\" \nnoequals\nC='3'\n");
        assert_eq!(got, vec![("A".into(), "1".into()), ("B".into(), "two".into()), ("C".into(), "3".into())]);
    }

    #[test]
    fn checkout_env_is_ignored_and_only_the_data_dir_env_is_read() {
        let base = std::env::temp_dir().join(format!("contactor-env-{}", std::process::id()));
        let (repo, data) = (base.join("repo"), base.join("data"));
        let _ = std::fs::create_dir_all(repo.join(".git"));
        let _ = std::fs::create_dir_all(&data);
        let _ = std::fs::write(repo.join(".env"), "DASHBOARD_PORT=1\nDASHBOARD_MODE=live\n");
        let _ = std::fs::write(data.join(".env"), "DASHBOARD_PORT=2\n");
        let env = load_env(&data.join(".env"), &repo, &[]);
        assert_eq!(env.get("DASHBOARD_PORT").map(String::as_str), Some("2"));
        assert!(!env.contains_key("DASHBOARD_MODE"));
        let inside = load_env(&repo.join(".env"), &repo, &[]);
        assert!(inside.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn paths_and_queries_parse_like_urlsplit() {
        let r = req("GET /api/stream?interval=0.5&max=3 HTTP/1.1\r\nHost: x");
        assert_eq!(r.path(), "/api/stream");
        assert_eq!(r.query("max").as_deref(), Some("3"));
        assert_eq!(req("GET http://127.0.0.1:8767/wiki?x HTTP/1.1").path(), "/wiki");
        let p = stream_params(&r, "replay");
        assert!(p.is_ok_and(|p| p.interval == 0.5 && p.max_events == 3 && p.snapshot_every == 60.0));
        assert!(stream_params(&req("GET /api/stream?interval=nope HTTP/1.1\r\nHost: x"), "live").is_err());
        assert!(stream_params(&req("GET /api/stream?max=nope HTTP/1.1\r\nHost: x"), "live").is_err());
    }

    #[test]
    fn time_zone_flag_overrides_env_and_unset_uses_the_host_zone() {
        let dir = std::env::temp_dir().join(format!("contactor-tz-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let host = CivilZone::parse("Asia/Tokyo,+09:00,none").unwrap();
        assert_eq!(zone_from_flag(None, host.clone()).unwrap(), host);
        assert_eq!(zone_from_flag(Some("  "), host.clone()).unwrap(), host);
        assert_eq!(zone_from_flag(Some("America/Toronto"), host).unwrap(), CivilZone::toronto());
        let def = resolve_config(&[], &[], &dir).unwrap();
        assert_eq!(def.zone, CivilZone::host());
        let flagged = resolve_config(&["--tz".into(), "Europe/Berlin,+01:00,europe".into()], &[("CONTACTOR_TZ".into(), "Asia/Shanghai,+08:00,none".into())], &dir).unwrap();
        assert_eq!(flagged.zone, CivilZone::parse("Europe/Berlin,+01:00,europe").unwrap());
        let from_env = resolve_config(&[], &[("CONTACTOR_TZ".into(), "Asia/Shanghai,+08:00,none".into())], &dir).unwrap();
        assert_eq!(from_env.zone.std_offset_secs, 8 * 3600);
        assert_eq!(from_env.zone.dst, DstRule::None);
        assert!(resolve_config(&["--tz".into(), "Europe/Berlin".into()], &[], &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
