use contactor::engine::{Engine, R, log};
use contactor::paths::{self, Overrides};
use contactor::store::{self, meta_get, meta_set};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const USAGE: &str = "usage: contactor (--follow [FILE] | --stdin | --replay-db | --self-test | --init) [--data-dir DIR] [--db PATH] [--log PATH] [--env PATH] [--offline]\n       contactor serve [--port N] [--host 127.0.0.1|localhost] [--mode auto|replay|live] [--db PATH] [--data-dir DIR] [--dashboard-dir DIR] [--tiles-dir DIR] [--vehicles PATH] [--fixture PATH] [--privacy] [--home LAT,LON] [--vin VIN] [--tz NAME|NAME,±HH:MM,north_america|europe|none] [--fake-now SEC]\n       contactor tiles fetch --bbox W,S,E,N [--maxzoom N] [--source URL] [--tiles-dir DIR] [--name FILE]\n       contactor decode-vin <VIN> [<VIN> ...] [--json] | --self-test\n       contactor critical-segments (--db PATH | --jsonl PATH) [--from SEC] [--to SEC] [--vin VIN] [--salt SALT] [--decel MPS2] [--friction-j J] [--current-a A] [--sag-v V] [--mass KG] [--regen-cap MPS2] | --self-test\n       contactor dashcam <file.mp4> [more.mp4 ...] [--format csv|json] [--out PATH]";

#[derive(Default)]
struct Args {
    follow: bool,
    stdin: bool,
    replay: bool,
    self_test: bool,
    init: bool,
    offline: bool,
    data_dir: Option<PathBuf>,
    db: Option<PathBuf>,
    log: Option<PathBuf>,
    env: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut a = Args::default();
    let mut it = std::env::args().skip(1).peekable();
    while let Some(arg) = it.next() {
        let mut path = |name: &str| it.next().map(PathBuf::from).ok_or(format!("{name} needs a path"));
        match arg.as_str() {
            "--follow" => {
                a.follow = true;
                if it.peek().is_some_and(|n| !n.starts_with("--")) {
                    a.log = it.next().map(PathBuf::from);
                }
            }
            "--stdin" => a.stdin = true,
            "--replay-db" => a.replay = true,
            "--self-test" => a.self_test = true,
            "--init" => a.init = true,
            "--offline" => a.offline = true,
            "--data-dir" => a.data_dir = Some(path("--data-dir")?),
            "--db" => a.db = Some(path("--db")?),
            "--log" => a.log = Some(path("--log")?),
            "--env" => a.env = Some(path("--env")?),
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(a)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match argv.first().map(String::as_str) {
        Some("serve") => std::process::exit(contactor::dash::serve::run(&argv[1..])),
        Some("tiles") => std::process::exit(contactor::tiles::run(&argv[1..])),
        Some("decode-vin") => std::process::exit(contactor::vin::run_cli(&argv[1..])),
        Some("critical-segments") => std::process::exit(contactor::critical_events::run_cli(&argv[1..])),
        Some("dashcam") => std::process::exit(contactor_dashcam::run_cli(&argv[1..])),
        _ => {}
    }
    let a = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if a.self_test {
        let checks = contactor::selftest::run();
        let ok = checks.iter().all(|c| c.ok);
        for c in &checks {
            println!("{} {} {}", if c.ok { "PASS" } else { "FAIL" }, c.name, c.detail);
        }
        println!("SELF-TEST {} ({}/{})", if ok { "PASSED" } else { "FAILED" }, checks.iter().filter(|c| c.ok).count(), checks.len());
        std::process::exit(if ok { 0 } else { 1 });
    }
    if let Err(e) = run(a) {
        log(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}

fn run(a: Args) -> R<()> {
    let overrides = Overrides { data_dir: a.data_dir.clone(), db: a.db.clone(), log: a.log.clone(), env: a.env.clone() };
    let p = paths::resolve(&overrides, &|k| std::env::var_os(k), &|f| f.exists());
    let a = Args { offline: a.offline || std::env::var("CONTACTOR_OFFLINE").is_ok_and(|v| matches!(v.as_str(), "1" | "true")), ..a };
    let modes = [a.follow, a.stdin, a.replay, a.init].iter().filter(|m| **m).count();
    if modes != 1 {
        return Err(format!("pick exactly one mode\n{USAGE}"));
    }
    if let Some(dir) = p.db.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    log(&format!("data dir {} (db {})", p.data_dir.display(), p.db.display()));
    let db = store::open_db(&p.db).map_err(|e| e.to_string())?;
    dispatch(Engine::new(db, false, a.offline), &a, &p.log)
}

fn dispatch(mut e: Engine, a: &Args, log_path: &Path) -> R<()> {
    if a.init {
        println!("initialized SQLite schema");
        return Ok(());
    }
    if a.replay {
        e.replay_db()?;
        return Ok(());
    }
    if a.stdin {
        let mut r = BufReader::with_capacity(READ_BUF, std::io::stdin().lock());
        let mut batch = Batch::default();
        let mut line = String::new();
        loop {
            line.clear();
            let n = match r.read_line(&mut line) {
                Ok(n) => n,
                Err(err) => {
                    batch.close(&e.db)?;
                    return Err(err.to_string());
                }
            };
            if n == 0 {
                break;
            }
            batch.open(&e.db)?;
            if let Err(err) = e.feed(&line) {
                log(&format!("record error: {err}"));
            }
            batch.after_line(&e.db, r.buffer().is_empty())?;
        }
        return batch.close(&e.db);
    }
    follow(&mut e, log_path)
}

const READ_BUF: usize = 1 << 16;
const BATCH_MAX_LINES: usize = 1024;

#[derive(Default)]
struct Batch {
    lines: usize,
}

impl Batch {
    fn open(&mut self, db: &rusqlite::Connection) -> R<()> {
        if self.lines == 0 {
            store::begin(db, "contactor_batch").map_err(|e| e.to_string())?;
        }
        self.lines += 1;
        Ok(())
    }

    fn after_line(&mut self, db: &rusqlite::Connection, drained: bool) -> R<()> {
        if drained || self.lines >= BATCH_MAX_LINES { self.close(db) } else { Ok(()) }
    }

    fn close(&mut self, db: &rusqlite::Connection) -> R<()> {
        if self.lines == 0 {
            return Ok(());
        }
        self.lines = 0;
        store::finish(db, "contactor_batch", true).map_err(|e| e.to_string())
    }
}

fn follow(e: &mut Engine, path: &Path) -> R<()> {
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let key = format!("follow:{}", abs.display());
    let mut off: u64 = meta_get(&e.db, &key).map_err(|e| e.to_string())?.and_then(|v| v.parse().ok()).unwrap_or(0);
    log(&format!("contactor {} following {} from offset {off}", env!("CARGO_PKG_VERSION"), path.display()));
    let mut reader: Option<(BufReader<std::fs::File>, u64)> = None;
    let mut buf = Vec::new();
    let mut batch = Batch::default();
    loop {
        if reader.is_none() {
            let Ok(f) = std::fs::File::open(path) else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            let md = f.metadata().map_err(|e| e.to_string())?;
            if md.len() < off {
                off = 0;
            }
            let mut r = BufReader::with_capacity(READ_BUF, f);
            r.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
            reader = Some((r, md.ino()));
        }
        let Some((r, ino)) = reader.as_mut() else { continue };
        buf.clear();
        let n = r.read_until(b'\n', &mut buf).map_err(|e| e.to_string())?;
        if n > 0 && buf.ends_with(b"\n") {
            batch.open(&e.db)?;
            let line = String::from_utf8_lossy(&buf);
            if let Err(err) = e.feed(&line) {
                log(&format!("record error: {}", err.chars().take(300).collect::<String>()));
            }
            off += n as u64;
            meta_set(&e.db, &key, &off.to_string()).map_err(|e| e.to_string())?;
            batch.after_line(&e.db, r.buffer().is_empty())?;
        } else {
            batch.close(&e.db)?;
            if n > 0 {
                r.seek(SeekFrom::Start(off)).map_err(|e| e.to_string())?;
            }
            std::thread::sleep(Duration::from_millis(500));
            if let Ok(md) = std::fs::metadata(path) {
                if md.ino() != *ino || md.len() < off {
                    log("log rotated or truncated: reopening from offset 0");
                    reader = None;
                    off = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::USAGE;

    fn command_line(usage: &str) -> &str {
        usage.trim_start_matches("usage: ")
    }

    #[test]
    fn usage_lists_every_subcommand_flag() {
        for part in [
            contactor::dash::serve::USAGE,
            contactor::tiles::USAGE,
            contactor::vin::USAGE,
            contactor::critical_events::USAGE,
        ] {
            assert!(USAGE.contains(command_line(part)), "{part}");
        }
        assert!(USAGE.contains("contactor dashcam <file.mp4> [more.mp4 ...] [--format csv|json] [--out PATH]"));
        assert!(USAGE.contains("--fake-now SEC"));
        assert!(USAGE.contains("--mass KG"));
        assert!(USAGE.contains("--regen-cap MPS2"));
        assert!(USAGE.contains("--tiles-dir DIR"));
        assert!(USAGE.contains("--name FILE"));
    }

    #[test]
    fn readme_includes_the_usage_string() {
        let readme = include_str!("../README.md");
        assert!(readme.contains(USAGE), "engine/README.md must include the CLI usage string");
    }
}
