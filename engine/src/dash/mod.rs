pub mod assets;
pub mod drives;
pub mod ingest;
pub mod lab;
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
    home_hint: Option<(f64, f64)>,
    shaper: Mutex<Option<Privacy>>,
    omit_location: bool,
}

type Tick = (Value, Vec<Value>, Vec<Value>);

impl App {
    pub fn new(src: Source, home_hint: Option<(f64, f64)>, omit_location: bool) -> Self {
        App { src, home_hint, shaper: Mutex::new(None), omit_location }
    }

    pub fn omit_location(&self) -> bool {
        self.omit_location
    }

    pub fn health(&self) -> DR<()> {
        match &self.src {
            Source::Live(l) => l.check_db(),
            Source::Replay(_) => Ok(()),
        }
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
            Some(p) => p.apply(snap),
            None => Ok(snap),
        }
    }

    pub fn snapshot(&self) -> DR<Value> {
        let s = self.raw_snapshot()?;
        self.shape(s)
    }

    pub fn critical_segments(&self, q: &crate::critical_events::SegmentQuery) -> DR<Value> {
        match &self.src {
            Source::Live(l) => l.critical_segments(q),
            Source::Replay(_) => Ok(crate::critical_events::empty_report("replay", &q.thresholds)),
        }
    }

    fn drives_checked(&self, id: Option<&str>) -> DR<Option<Value>> {
        let doc = match &self.src {
            Source::Live(l) => l.drives(id)?,
            Source::Replay(r) => r.drives(id),
        };
        if doc.as_ref().is_some_and(drives::leaks) {
            return Err(util::DashError::new("PrivacyLeak", "drives redaction failed"));
        }
        Ok(doc)
    }

    pub fn drives(&self, id: Option<&str>) -> DR<Option<Value>> {
        let Some(want) = id else { return self.drives_checked(None) };
        if want.starts_with("d-") || want.starts_with("c-") {
            let list = self.drives_checked(None)?;
            let Some(list) = list else { return Ok(None) };
            let Some(real) = drives::canonical_id(&list, want) else { return Ok(None) };
            return self.drives_checked(Some(&real));
        }
        self.drives_checked(Some(want))
    }

    pub fn car(&self) -> DR<Value> {
        match &self.src {
            Source::Live(l) => l.consumer_car(self.omit_location),
            Source::Replay(r) => Ok(r.consumer_car(self.omit_location)),
        }
    }

    pub fn charges(&self, id: Option<&str>) -> DR<Option<Value>> {
        match &self.src {
            Source::Live(l) => l.consumer_charges(id, self.omit_location),
            Source::Replay(r) => Ok(r.consumer_charges(id, self.omit_location)),
        }
    }

    pub fn timeline_days(&self, days: i64) -> DR<Value> {
        match &self.src {
            Source::Live(l) => l.consumer_timeline(days, self.omit_location),
            Source::Replay(r) => Ok(r.consumer_timeline(days, self.omit_location)),
        }
    }

    pub fn track(&self, id: &str) -> DR<lab::TrackOut> {
        if self.omit_location {
            return Ok(lab::TrackOut::Omitted);
        }
        let real = if id.starts_with("d-") {
            let list = self.drives_checked(None)?;
            let Some(list) = list else { return Ok(lab::TrackOut::Missing) };
            match drives::canonical_id(&list, id) {
                Some(found) => found,
                None => return Ok(lab::TrackOut::Missing),
            }
        } else {
            id.to_string()
        };
        match &self.src {
            Source::Live(l) => l.consumer_track(&real, false),
            Source::Replay(r) => Ok(r.consumer_track(&real, false)),
        }
    }

    pub fn tile_index(&self, names: Vec<String>) -> Value {
        json!({"files": names, "ready": !names.is_empty()})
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
        let ready = self.shaper.lock().unwrap_or_else(|p| p.into_inner()).is_some();
        if !ready {
            self.snapshot()?;
        }
        let guard = self.shaper.lock().unwrap_or_else(|p| p.into_inner());
        let Some(p) = guard.as_ref() else { return Ok((live, gs, tr)) };
        let mut o = p.walk_owned(json!({"live": live, "gs": gs, "tr": tr}), None);
        let mut list = |k: &str| match o[k].take() {
            Value::Array(a) => a,
            _ => Vec::new(),
        };
        let (gs, tr) = (list("gs"), list("tr"));
        Ok((o["live"].take(), gs, tr))
    }
}
