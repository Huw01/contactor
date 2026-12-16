use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "usage: contactor tiles fetch --bbox W,S,E,N [--maxzoom N] [--source URL] [--tiles-dir DIR] [--name FILE]";

const INSTALL: &str = "\
The pmtiles CLI is not installed, so nothing was downloaded.
Install a release binary from https://github.com/protomaps/go-pmtiles/releases
or build it with: go install github.com/protomaps/go-pmtiles/cmd/pmtiles@latest
Then re-run: contactor tiles fetch --bbox W,S,E,N
Only the bounding box you pass is sent to the tile source. A car position is never read or sent.
";

pub fn run(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("fetch") => fetch(&args[1..]),
        Some("-h") | Some("--help") | None => {
            eprintln!("{USAGE}");
            2
        }
        Some(other) => {
            eprintln!("unknown tiles command {other}\n{USAGE}");
            2
        }
    }
}

fn fetch(args: &[String]) -> i32 {
    let mut bbox: Option<String> = None;
    let mut maxzoom = "14".to_string();
    let mut source: Option<String> = None;
    let mut dir: Option<PathBuf> = None;
    let mut name = "region.pmtiles".to_string();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (key, inline) = match arg.split_once('=') {
            Some((k, v)) => (k, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let mut val = |inline: Option<String>| inline.or_else(|| it.next().cloned());
        match key {
            "--bbox" => bbox = val(inline),
            "--maxzoom" => match val(inline) {
                Some(v) => maxzoom = v,
                None => {
                    eprintln!("--maxzoom needs a value\n{USAGE}");
                    return 2;
                }
            },
            "--source" => source = val(inline),
            "--tiles-dir" => dir = val(inline).map(PathBuf::from),
            "--name" => match val(inline) {
                Some(v) => name = v,
                None => {
                    eprintln!("--name needs a value\n{USAGE}");
                    return 2;
                }
            },
            "-h" | "--help" => {
                eprintln!("{USAGE}");
                return 2;
            }
            other => {
                eprintln!("unknown argument {other}\n{USAGE}");
                return 2;
            }
        }
    }
    let Some(bbox) = bbox else {
        eprintln!("--bbox W,S,E,N is required\n{USAGE}");
        return 2;
    };
    if !bbox_ok(&bbox) {
        eprintln!("--bbox must be four numbers W,S,E,N (west,south,east,north)\n{USAGE}");
        return 2;
    }
    if maxzoom.parse::<u8>().ok().is_none_or(|z| z > 15) {
        eprintln!("--maxzoom must be 0..=15");
        return 2;
    }
    if !name.ends_with(".pmtiles") || name.contains('/') || name.contains("..") {
        eprintln!("--name must be a single file name ending in .pmtiles");
        return 2;
    }
    if Command::new("pmtiles").arg("--help").output().is_err() {
        eprintln!("{INSTALL}");
        return 2;
    }
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let dir = dir.unwrap_or_else(|| default_tiles_dir(home.as_deref()));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("cannot create {}: {e}", dir.display());
        return 1;
    }
    let dest = dir.join(&name);
    let source = source.unwrap_or_else(default_source);
    println!("extracting {bbox} at maxzoom {maxzoom}");
    println!("source {source}");
    println!("writing {}", dest.display());
    let status = Command::new("pmtiles")
        .arg("extract")
        .arg(&source)
        .arg(&dest)
        .arg(format!("--bbox={bbox}"))
        .arg(format!("--maxzoom={maxzoom}"))
        .status();
    match status {
        Ok(s) if s.success() => {
            println!("tiles ready: {}", dest.display());
            0
        }
        Ok(s) => {
            eprintln!("pmtiles extract failed ({s})");
            1
        }
        Err(e) => {
            eprintln!("could not run pmtiles: {e}\n{INSTALL}");
            2
        }
    }
}

pub fn default_tiles_dir(home: Option<&Path>) -> PathBuf {
    match home {
        Some(h) => h.join(".local/share/contactor/tiles"),
        None => PathBuf::from(".local/share/contactor/tiles"),
    }
}

fn default_source() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let day = 86_400;
    let ymd = civil_utc(now.saturating_sub(day));
    format!("https://build.protomaps.com/{ymd}.pmtiles")
}

fn civil_utc(secs: u64) -> String {
    let z = secs / 86_400;
    let mut y = 1970i64;
    let mut days = z as i64;
    loop {
        let diy = if is_leap(y) { 366 } else { 365 };
        if days < diy {
            break;
        }
        days -= diy;
        y += 1;
    }
    let leap = is_leap(y);
    let mdays = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut m = 1;
    for d in mdays {
        if days < d {
            break;
        }
        days -= d;
        m += 1;
    }
    format!("{y:04}{m:02}{:02}", days + 1)
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn bbox_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split(',').collect();
    if p.len() != 4 {
        return false;
    }
    let nums: Option<Vec<f64>> = p.iter().map(|x| x.trim().parse::<f64>().ok()).collect();
    let Some(n) = nums else { return false };
    n.iter().all(|x| x.is_finite()) && (-180.0..=180.0).contains(&n[0]) && (-90.0..=90.0).contains(&n[1]) && (-180.0..=180.0).contains(&n[2]) && (-90.0..=90.0).contains(&n[3]) && n[0] < n[2] && n[1] < n[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bbox_rejects_a_single_point_and_accepts_a_box() {
        assert!(bbox_ok("-93.5,44.8,-93.0,45.1"));
        assert!(!bbox_ok("1,2,3"));
        assert!(!bbox_ok("10,10,9,11"));
        assert!(!bbox_ok("nope"));
    }

    #[test]
    fn yesterday_utc_is_eight_digits() {
        let s = civil_utc(1_766_000_000);
        assert_eq!(s.len(), 8);
        assert!(s.chars().all(|c| c.is_ascii_digit()));
    }
}
