use crate::error::ParseError;
use crate::export::{clips_document, to_csv};
use crate::mp4::{self, ParseOutput};
use std::io::Write;

pub const USAGE: &str =
    "usage: contactor dashcam <file.mp4> [more.mp4 ...] [--format csv|json] [--out PATH]";

const MAX_BYTES: u64 = 1 << 30;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    Csv,
}

struct Opts {
    files: Vec<String>,
    format: Format,
    out: Option<String>,
}

fn parse_args(args: &[String]) -> Result<Opts, String> {
    let mut files = Vec::new();
    let mut format = Format::Json;
    let mut out = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => return Err(USAGE.into()),
            "--format" => {
                let v = it
                    .next()
                    .ok_or_else(|| format!("--format needs csv or json\n{USAGE}"))?;
                format = parse_format(v)?;
            }
            "--out" => {
                let v = it
                    .next()
                    .ok_or_else(|| format!("--out needs a path\n{USAGE}"))?;
                out = Some(v.clone());
            }
            other if let Some(v) = other.strip_prefix("--format=") => format = parse_format(v)?,
            other if other.starts_with('-') => {
                return Err(format!("unknown argument {other}\n{USAGE}"))
            }
            other => files.push(other.to_string()),
        }
    }
    if files.is_empty() {
        return Err(format!("pick at least one mp4\n{USAGE}"));
    }
    Ok(Opts { files, format, out })
}

fn parse_format(v: &str) -> Result<Format, String> {
    match v {
        "csv" => Ok(Format::Csv),
        "json" => Ok(Format::Json),
        other => Err(format!("unknown format {other}\n{USAGE}")),
    }
}

fn load(path: &str) -> Result<Vec<u8>, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("cannot read {path}: not a file"));
    }
    if meta.len() > MAX_BYTES {
        return Err(format!("refusing {path}: larger than 1 GiB"));
    }
    std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))
}

pub fn run_cli(args: &[String]) -> i32 {
    let opts = match parse_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let mut items: Vec<(String, Result<ParseOutput, ParseError>)> = Vec::new();
    let mut failed = false;
    for path in &opts.files {
        match load(path) {
            Ok(bytes) => match mp4::parse(&bytes) {
                Ok(out) => {
                    if matches!(out, ParseOutput::NoSei { .. }) {
                        eprintln!("{path}: {}", crate::NO_SEI_EXPLANATION);
                    }
                    items.push((path.clone(), Ok(out)));
                }
                Err(err) => {
                    eprintln!("{path}: {err}");
                    failed = true;
                    items.push((path.clone(), Err(err)));
                }
            },
            Err(message) => {
                eprintln!("{message}");
                failed = true;
            }
        }
    }
    let view: Vec<(&str, Result<ParseOutput, ParseError>)> =
        items.iter().map(|(n, r)| (n.as_str(), r.clone())).collect();
    let text = match opts.format {
        Format::Json => clips_document(&view).to_string(),
        Format::Csv => to_csv(&view),
    };
    let write_result = if let Some(path) = &opts.out {
        std::fs::write(path, text.as_bytes()).map_err(|e| format!("cannot write {path}: {e}"))
    } else {
        std::io::stdout()
            .write_all(text.as_bytes())
            .map_err(|e| format!("cannot write stdout: {e}"))
    };
    if let Err(e) = write_result {
        eprintln!("{e}");
        return 1;
    }
    if failed {
        1
    } else {
        0
    }
}
