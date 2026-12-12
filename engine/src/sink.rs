use serde_json::{Map, Value};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

pub type Params = Map<String, Value>;
pub type Rows = Vec<Map<String, Value>>;

pub trait GraphSink {
    fn run(&mut self, cypher: &str, params: Params) -> Result<Rows, String>;
}

#[derive(Default)]
pub struct FakeSink {
    pub calls: Vec<(String, Params)>,
    pub fail_with: Option<String>,
}

impl GraphSink for FakeSink {
    fn run(&mut self, cypher: &str, params: Params) -> Result<Rows, String> {
        if let Some(e) = &self.fail_with {
            return Err(e.clone());
        }
        self.calls.push((cypher.to_string(), params));
        Ok(Vec::new())
    }
}

pub fn is_transient(err: &str) -> bool {
    if err.starts_with("neo4j transport error") || err.contains("TransientError") || err.contains("DatabaseUnavailable") {
        return true;
    }
    match err.strip_prefix("neo4j error ").and_then(|r| r.get(..3)).and_then(|c| c.parse::<u16>().ok()) {
        Some(code) => code >= 500 || matches!(code, 401 | 403 | 408 | 429),
        None => false,
    }
}

impl FakeSink {
    pub fn matching<'a>(&'a self, needle: &'a str) -> impl Iterator<Item = &'a Params> + 'a {
        self.calls.iter().filter(move |(c, _)| c.contains(needle)).map(|(_, p)| p)
    }
}

pub struct JsonlSink;

impl GraphSink for JsonlSink {
    fn run(&mut self, cypher: &str, params: Params) -> Result<Rows, String> {
        let line = serde_json::json!({"cypher": cypher, "params": params});
        let mut out = std::io::stdout().lock();
        writeln!(out, "{line}").map_err(|e| e.to_string())?;
        Ok(Vec::new())
    }
}

#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

#[derive(Debug)]
pub struct Neo4jSink {
    url: String,
    auth: Secret,
    agent: ureq::Agent,
}

pub fn load_env(path: &Path) -> Result<Map<String, Value>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(parse_env(&text))
}

fn parse_env(text: &str) -> Map<String, Value> {
    let mut env = Map::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            env.insert(k.trim().to_string(), Value::String(v.trim().to_string()));
        }
    }
    env
}

pub fn load_env_layered(path: &Path, getenv: &dyn Fn(&str) -> Option<String>) -> Result<Map<String, Value>, String> {
    let mut env = if path.exists() { load_env(path)? } else { Map::new() };
    for k in ["NEO4J_HTTP", "NEO4J_DATABASE", "NEO4J_USERNAME", "NEO4J_PASSWORD"] {
        if let Some(v) = getenv(k).filter(|v| !v.is_empty()) {
            env.insert(k.to_string(), Value::String(v));
        }
    }
    Ok(env)
}

impl Neo4jSink {
    pub fn from_env_file(path: &Path) -> Result<Self, String> {
        Self::from_env(&load_env_layered(path, &|k| std::env::var(k).ok())?)
    }

    fn from_env(env: &Map<String, Value>) -> Result<Self, String> {
        let get = |k: &str| env.get(k).and_then(Value::as_str).map(str::to_string);
        let base = get("NEO4J_HTTP").unwrap_or_else(|| "http://127.0.0.1:7474".into());
        let base = base.trim_end_matches('/');
        let host = base.split("://").nth(1).unwrap_or("").split(['/', ':']).next().unwrap_or("");
        if host != "127.0.0.1" && host != "localhost" {
            return Err("refusing non-localhost Neo4j endpoint".into());
        }
        let db = get("NEO4J_DATABASE").unwrap_or_else(|| "neo4j".into());
        let user = get("NEO4J_USERNAME").ok_or("NEO4J_USERNAME missing in env file")?;
        let pass = get("NEO4J_PASSWORD").ok_or("NEO4J_PASSWORD missing in env file")?;
        Ok(Self {
            url: format!("{base}/db/{db}/query/v2"),
            auth: Secret(format!("Basic {}", base64(format!("{user}:{pass}").as_bytes()))),
            agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).build(),
        })
    }
}

impl GraphSink for Neo4jSink {
    fn run(&mut self, cypher: &str, params: Params) -> Result<Rows, String> {
        let body = serde_json::json!({"statement": cypher, "parameters": params}).to_string();
        let resp = self
            .agent
            .post(&self.url)
            .set("Authorization", self.auth.expose())
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .send_string(&body);
        let text = match resp {
            Ok(r) => r.into_string().map_err(|e| e.to_string())?,
            Err(ureq::Error::Status(code, r)) => {
                let t: String = r.into_string().unwrap_or_default().chars().take(500).collect();
                return Err(format!("neo4j error {code}: {t}"));
            }
            Err(e) => return Err(format!("neo4j transport error: {e}")),
        };
        let d: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let fields: Vec<String> = d["data"]["fields"].as_array().into_iter().flatten().filter_map(|f| f.as_str().map(String::from)).collect();
        let rows = d["data"]["values"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| fields.iter().cloned().zip(r.as_array().into_iter().flatten().cloned()).collect())
            .collect();
        Ok(rows)
    }
}

fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"neo4j:secret"), "bmVvNGo6c2VjcmV0");
    }

    #[test]
    fn transient_vs_permanent_errors() {
        assert!(is_transient("neo4j transport error: Connection refused"));
        assert!(is_transient("neo4j error 503: unavailable"));
        assert!(is_transient("neo4j error 401: unauthorized"));
        assert!(is_transient("neo4j error 400: {\"code\":\"Neo.TransientError.General.MemoryPoolOutOfMemoryError\"}"));
        assert!(!is_transient("neo4j error 400: Neo.ClientError.Statement.SyntaxError"));
        assert!(!is_transient("expected value at line 1"));
    }

    #[test]
    fn process_env_overrides_missing_or_present_file() {
        let none = std::env::temp_dir().join("contactor-no-such-env-file");
        let g = |k: &str| (k == "NEO4J_PASSWORD").then(|| "from-env".to_string());
        assert_eq!(load_env_layered(&none, &g).unwrap()["NEO4J_PASSWORD"], "from-env");
        let e = parse_env("# c
NEO4J_USERNAME = u 
NEO4J_PASSWORD=file
");
        assert_eq!((e["NEO4J_USERNAME"].as_str(), e["NEO4J_PASSWORD"].as_str()), (Some("u"), Some("file")));
    }

    #[test]
    fn debug_output_never_contains_credentials() {
        let env = parse_env("NEO4J_USERNAME=alice\nNEO4J_PASSWORD=hunter2-s3cret\n");
        let sink = Neo4jSink::from_env(&env).unwrap();
        let shown = format!("{sink:?}");
        let encoded = base64(b"alice:hunter2-s3cret");
        assert!(!shown.contains("hunter2-s3cret") && !shown.contains("alice") && !shown.contains(&encoded), "{shown}");
        assert!(shown.contains("<redacted>"));
    }

    #[test]
    fn refuses_remote_neo4j() {
        let p = std::env::temp_dir().join(format!("contactor-env-{}", std::process::id()));
        std::fs::write(&p, "NEO4J_HTTP=http://example.com:7474\nNEO4J_USERNAME=u\nNEO4J_PASSWORD=p\n").unwrap();
        let r = Neo4jSink::from_env_file(&p);
        std::fs::remove_file(&p).unwrap();
        assert!(matches!(r, Err(e) if e.contains("non-localhost")));
    }
}
