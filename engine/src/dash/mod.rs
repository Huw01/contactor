pub mod assets;
pub mod live;
pub mod physics;
pub mod privacy;
pub mod replay;
pub mod serve;
pub mod statechart;
pub mod util;

use live::LiveSource;
use privacy::Privacy;
use replay::ReplaySource;
use serde_json::{Value, json};
use std::sync::Mutex;
use util::DR;

pub const API_VERSION: &str = "1.0.0";
pub const CONTRACT: &str = "contactor-dashboard-api/1";
pub const ENGINE: &str = concat!("contactor ", env!("CARGO_PKG_VERSION"));
pub const SECTIONS: [&str; 9] = ["live", "statechart", "morning_brief", "timeline_24h", "gate_samples", "physics_trips", "charge_sessions", "lfp_health", "metagraph"];

pub enum Source {
    Live(LiveSource),
    Replay(ReplaySource),
}

impl Source {
    pub fn mode(&self) -> &'static str {
        match self {
            Source::Live(_) => "live",
            Source::Replay(_) => "replay",
        }
    }
}

pub struct App {
    src: Source,
    pub privacy_on: bool,
    home_hint: Option<(f64, f64)>,
    shaper: Mutex<Option<Privacy>>,
}

type Tick = (Value, Vec<Value>, Vec<Value>);

impl App {
    pub fn new(src: Source, privacy_on: bool, home_hint: Option<(f64, f64)>) -> Self {
        App { src, privacy_on, home_hint, shaper: Mutex::new(None) }
    }

    pub fn mode(&self) -> &'static str {
        self.src.mode()
    }

    fn raw_snapshot(&self) -> DR<Value> {
        match &self.src {
            Source::Live(l) => l.snapshot(),
            Source::Replay(r) => Ok(r.snapshot()),
        }
    }

    fn shape(&self, snap: Value) -> DR<Value> {
        if !self.privacy_on {
            return Ok(snap);
        }
        let v = &snap["source"]["vehicle"];
        let vin = v["vin"].as_str().unwrap_or("").to_string();
        let home = match (v["home"]["lat"].as_f64(), v["home"]["lon"].as_f64()) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => self.home_hint,
        };
        let mut guard = self.shaper.lock().unwrap_or_else(|p| p.into_inner());
        if guard.as_ref().is_none_or(|p| p.vin != vin) {
            *guard = Some(Privacy::new(&vin, home));
        }
        match guard.as_ref() {
            Some(p) => p.apply(&snap),
            None => Ok(snap),
        }
    }

    pub fn snapshot(&self) -> DR<Value> {
        let s = self.raw_snapshot()?;
        self.shape(s)
    }

    pub fn stream_cursor(&self) -> Option<i64> {
        match &self.src {
            Source::Live(l) => Some(l.clock.now() as i64),
            Source::Replay(_) => None,
        }
    }

    pub fn live_tick(&self, since: Option<i64>) -> DR<Tick> {
        let (live, gs, tr) = match &self.src {
            Source::Live(l) => l.live_tick(since)?,
            Source::Replay(r) => r.live_tick(),
        };
        if !self.privacy_on {
            return Ok((live, gs, tr));
        }
        let ready = self.shaper.lock().unwrap_or_else(|p| p.into_inner()).is_some();
        if !ready {
            self.snapshot()?;
        }
        let guard = self.shaper.lock().unwrap_or_else(|p| p.into_inner());
        let Some(p) = guard.as_ref() else { return Ok((live, gs, tr)) };
        let o = p.walk(&json!({"live": live, "gs": gs, "tr": tr}), None);
        let list = |k: &str| o[k].as_array().cloned().unwrap_or_default();
        Ok((o["live"].clone(), list("gs"), list("tr")))
    }
}
