use std::fs;
use std::path::{Path, PathBuf};

const EXTERNAL_PREFIX: &str = "// EXTERNAL(";

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "fixtures") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn comments(src: &str) -> Vec<(usize, &str)> {
    let b = src.as_bytes();
    let (mut i, mut line, mut found) = (0, 1, Vec::new());
    while i < b.len() {
        let rest = &src[i..];
        if rest.starts_with("//") {
            let end = rest.find('\n').unwrap_or(rest.len());
            found.push((line, &rest[..end]));
            i += end;
        } else if rest.starts_with("/*") {
            let mut depth = 0;
            let mut j = 0;
            loop {
                if rest[j..].starts_with("/*") {
                    depth += 1;
                    j += 2;
                } else if rest[j..].starts_with("*/") {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    j += rest[j..].chars().next().unwrap().len_utf8();
                }
                if j >= rest.len() {
                    break;
                }
            }
            found.push((line, &rest[..j]));
            line += rest[..j].matches('\n').count();
            i += j;
        } else if rest.starts_with('r') && (rest.starts_with("r\"") || rest.starts_with("r#")) {
            let hashes = rest[1..].bytes().take_while(|&c| c == b'#').count();
            if rest[1 + hashes..].starts_with('"') {
                let close = format!("\"{}", "#".repeat(hashes));
                let end = rest[2 + hashes..].find(&close).map_or(rest.len(), |p| 2 + hashes + p + close.len());
                line += rest[..end].matches('\n').count();
                i += end;
            } else {
                i += 1;
            }
        } else if rest.starts_with('"') {
            let mut j = 1;
            while j < rest.len() && !rest[j..].starts_with('"') {
                j += if rest[j..].starts_with('\\') { 2 } else { rest[j..].chars().next().unwrap().len_utf8() };
            }
            let end = (j + 1).min(rest.len());
            line += rest[..end].matches('\n').count();
            i += end;
        } else if let Some(esc) = rest.strip_prefix("'\\") {
            i += esc.find('\'').map_or(1, |p| p + 3);
        } else if rest.len() > 2 && rest.starts_with('\'') && rest[1..].chars().nth(1) == Some('\'') {
            i += 1 + rest[1..].chars().next().unwrap().len_utf8() + 1;
        } else {
            if b[i] == b'\n' {
                line += 1;
            }
            i += rest.chars().next().unwrap().len_utf8();
        }
    }
    found
}

fn is_external_constraint(comment: &str) -> bool {
    comment.strip_prefix(EXTERNAL_PREFIX).and_then(|r| r.split_once("): ")).is_some_and(|(url, why)| {
        (url.starts_with("https://") || url.starts_with("http://")) && !why.trim().is_empty()
    })
}

fn sources_in(dirs: &[&str]) -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for d in dirs {
        rust_files(&root.join(d), &mut files);
    }
    files.into_iter().map(|p| (p.clone(), fs::read_to_string(p).unwrap())).collect()
}

fn sources() -> Vec<(PathBuf, String)> {
    sources_in(&["src", "tests"])
}

#[test]
fn src_has_zero_comments_with_no_exceptions() {
    let offenders: Vec<String> = sources_in(&["src"])
        .iter()
        .flat_map(|(path, src)| comments(src).into_iter().map(move |(line, c)| format!("{}:{line}: {c}", path.display())))
        .collect();
    assert!(offenders.is_empty(), "engine/src carries zero comments; encode the rule as a type, test or lint:\n{}", offenders.join("\n"));
}

#[test]
fn tests_carry_only_external_constraint_comments() {
    let offenders: Vec<String> = sources_in(&["tests"])
        .iter()
        .flat_map(|(path, src)| {
            comments(src)
                .into_iter()
                .filter(|(_, c)| !is_external_constraint(c))
                .map(move |(line, c)| format!("{}:{line}: {c}", path.display()))
        })
        .collect();
    assert!(offenders.is_empty(), "encode the rule as a type, test or lint, or cite the external source:\n{}", offenders.join("\n"));
}

#[test]
fn lint_attributes_are_never_silenced_in_source() {
    let offenders: Vec<String> = sources()
        .iter()
        .filter(|(path, _)| !path.ends_with("no_comments.rs"))
        .filter(|(_, src)| src.contains("#[allow(") || src.contains("#![allow("))
        .map(|(path, _)| path.display().to_string())
        .collect();
    assert!(offenders.is_empty(), "fix the code instead of allowing the lint: {offenders:?}");
}

#[test]
fn the_comment_scanner_understands_rust_lexing() {
    let src = "let a = \"// not a comment\"; // real\nlet r = r#\"/* no */\"#; /* block\n// inner */ let c = '/'; // tail";
    let got: Vec<(usize, &str)> = comments(src);
    assert_eq!(got.iter().map(|(l, _)| *l).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert!(is_external_constraint("// EXTERNAL(https://sqlite.org/x): reason"));
    assert!(!is_external_constraint("// EXTERNAL(): reason"));
    assert!(!is_external_constraint("// plain"));
}
