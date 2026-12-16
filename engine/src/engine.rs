use crate::domain::*;
use crate::energy;
use crate::pyjson::dumps;
use crate::sink::{GraphSink, Params, Rows, is_transient};
use crate::store::{self, Val, opt_json};
use crate::vehicle_key;
use crate::weather::{self, UPSERT_WEATHER, crosswind_component, headwind_component, wx_key};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;

type SampleRow = (String, i64, String, Option<f64>, Option<String>, Option<f64>, Option<f64>);

pub const MI: f64 = 1.609344;
pub const SYN: &str = "synthetic-";
const MIN_TRIP_S: i64 = 45;
const MIN_TRIP_KM: f64 = 0.15;
pub const SNAPSHOT_EVERY_S: i64 = 6 * 3600;
const TRACK_MIN_STEP_M: f64 = 150.0;
const TRACK_MAX_PTS: usize = 300;
pub const OUTBOX_BACKOFF_S: i64 = 30;
pub const NAV_LOOKBACK_S: i64 = 600;

pub const EXTRA_SCHEMA: [&str; 3] = [
    "CREATE CONSTRAINT park_session_id IF NOT EXISTS FOR (n:ParkSession) REQUIRE n.park_id IS UNIQUE",
    "CREATE INDEX park_started_idx IF NOT EXISTS FOR (n:ParkSession) ON (n.started_at)",
    "CREATE INDEX charge_session_started_idx2 IF NOT EXISTS FOR (n:ChargeSession) ON (n.ended_at)",
];

const VEHICLE_CYPHER: &str = "MERGE (v:Vehicle {vin: $vin}) ON CREATE SET v.created_at = datetime(), v.model = 'Model Y', v.hw_version = 'HW4' ";

pub type R<T> = Result<T, String>;

pub trait OrStr<T> {
    fn s(self) -> R<T>;
}
impl<T, E: std::fmt::Display> OrStr<T> for Result<T, E> {
    fn s(self) -> R<T> {
        self.map_err(|e| e.to_string())
    }
}

pub fn log(msg: &str) {
    let t = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    eprintln!("{:02}:{:02}:{:02} {msg}", t.hour(), t.minute(), t.second());
}

pub fn haversine_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (p1, p2) = (a.0.to_radians(), b.0.to_radians());
    let dl = (b.1 - a.1).to_radians();
    let dp = p2 - p1;
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    6371000.0 * 2.0 * h.sqrt().asin()
}

fn avg(v: &[f64]) -> Option<f64> {
    if v.is_empty() { None } else { Some(v.iter().sum::<f64>() / v.len() as f64) }
}

fn both(a: Option<f64>, b: Option<f64>) -> Option<(f64, f64)> {
    Some((a?, b?))
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrevRef {
    pub label: String,
    pub idkey: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VehicleState {
    pub gear: Option<String>,
    pub active: ActiveEpisode,
    pub prev: Option<PrevRef>,
    pub last_snapshot: i64,
    pub loc: Option<(f64, f64)>,
    pub charge_state: Option<String>,
    pub last_charging_ts: Option<i64>,
    pub trip_wx: Option<TripWx>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TripWx {
    pub last_t: i64,
    pub last_odo_km: Option<f64>,
    pub retry_at: i64,
}

pub type WxFetch = Box<dyn Fn(f64, f64, i64) -> R<Map<String, Value>>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub kind: String,
    pub vin: Option<String>,
    pub ts: i64,
    pub sigs: Map<String, Value>,
    pub resend: bool,
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn nonempty_str(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from)
}

pub fn parse_line(line: &str, now: i64) -> R<Option<Record>> {
    let line = line.trim();
    if !line.starts_with('{') {
        return Ok(None);
    }
    let Ok(o) = serde_json::from_str::<Value>(line) else { return Ok(None) };
    if o.get("msg").and_then(Value::as_str) != Some("record_payload") {
        return Ok(None);
    }
    let md = o.get("metadata").filter(|m| m.is_object()).cloned().unwrap_or(json!({}));
    let kind = nonempty_str(md.get("txtype")).unwrap_or_else(|| "V".into());
    let vin = nonempty_str(o.get("vin")).or_else(|| nonempty_str(md.get("vin")));
    match o.get("data") {
        Some(Value::Object(data)) => {
            let ts = CreatedAt::parse(data.get("CreatedAt"), now).s()?.0;
            let sigs: Map<String, Value> =
                data.iter().filter(|(k, _)| !matches!(k.as_str(), "Vin" | "CreatedAt" | "IsResend")).map(|(k, v)| (k.clone(), v.clone())).collect();
            Ok(Some(Record { kind, vin: vin.or_else(|| nonempty_str(data.get("Vin"))), ts, sigs, resend: truthy(data.get("IsResend")) }))
        }
        other => {
            let mut sigs = Map::new();
            sigs.insert("_list".into(), other.cloned().unwrap_or(Value::Null));
            Ok(Some(Record { kind, vin, ts: now, sigs, resend: false }))
        }
    }
}

struct NodeSpec<'a> {
    label: &'a str,
    idkey: &'a str,
    id: &'a str,
    vehicle_rel: &'a str,
}

pub struct Engine<S: GraphSink> {
    pub db: Connection,
    pub g: S,
    pub syn: bool,
    pub offline: bool,
    pub graph_errors: u64,
    pub fetch: WxFetch,
    pub outbox_queued: u64,
    pub outbox_backoff_s: i64,
    outbox_retry_at: i64,
    salt: Option<String>,
}

impl<S: GraphSink> Engine<S> {
    pub fn new(db: Connection, g: S, syn: bool, offline: bool) -> Self {
        Self {
            db,
            g,
            syn,
            offline,
            graph_errors: 0,
            fetch: Box::new(|la, lo, ts| weather::fetch_weather(la, lo, ts, now_unix())),
            outbox_queued: 0,
            outbox_backoff_s: OUTBOX_BACKOFF_S,
            outbox_retry_at: 0,
            salt: None,
        }
    }

    pub fn vehicle_key(&mut self, vin: &str) -> R<String> {
        let salt = match &self.salt {
            Some(s) => s.clone(),
            None => {
                let s = match store::meta_get(&self.db, vehicle_key::SALT_META_KEY).s()? {
                    Some(s) if s.len() >= 16 => s,
                    _ => {
                        let s = vehicle_key::new_salt();
                        store::meta_set(&self.db, vehicle_key::SALT_META_KEY, &s).s()?;
                        s
                    }
                };
                self.salt = Some(s.clone());
                s
            }
        };
        Ok(vehicle_key::vehicle_key(&salt, vin))
    }

    fn pfx(&self) -> &'static str {
        if self.syn { SYN } else { "" }
    }

    fn run(&mut self, cypher: &str, p: Value) -> R<Rows> {
        let params = obj(p);
        if !self.outbox_clear()? {
            self.enqueue(cypher, &params, "queued behind earlier outbox rows")?;
            return Ok(Vec::new());
        }
        match self.g.run(cypher, params.clone()) {
            Ok(rows) => Ok(rows),
            Err(e) if is_transient(&e) => {
                self.outbox_retry_at = now_unix() + self.outbox_backoff_s;
                self.enqueue(cypher, &params, &e)?;
                Ok(Vec::new())
            }
            Err(e) => Err(e),
        }
    }

    fn run_read(&mut self, cypher: &str, p: Value) -> R<Rows> {
        self.g.run(cypher, obj(p))
    }

    fn enqueue(&mut self, cypher: &str, params: &Params, err: &str) -> R<()> {
        if store::outbox_pending(&self.db).s()? == 0 {
            log(&format!("neo4j unavailable, queuing graph writes in SQLite outbox: {}", err.chars().take(200).collect::<String>()));
        }
        store::outbox_push(&self.db, now_unix(), cypher, &serde_json::to_string(params).s()?, err).s()?;
        self.outbox_queued += 1;
        Ok(())
    }

    fn outbox_clear(&mut self) -> R<bool> {
        if store::outbox_pending(&self.db).s()? == 0 {
            return Ok(true);
        }
        if now_unix() < self.outbox_retry_at {
            return Ok(false);
        }
        self.drain_outbox()?;
        Ok(store::outbox_pending(&self.db).s()? == 0)
    }

    pub fn drain_outbox(&mut self) -> R<usize> {
        let mut done = 0;
        while let Some(row) = store::outbox_head(&self.db).s()? {
            let params = obj(serde_json::from_str(&row.params_json).unwrap_or(Value::Null));
            match self.g.run(&row.cypher, params) {
                Ok(_) => {
                    store::outbox_done(&self.db, row.id).s()?;
                    done += 1;
                }
                Err(e) if is_transient(&e) => {
                    store::outbox_failed(&self.db, row.id, &e, false).s()?;
                    self.outbox_retry_at = now_unix() + self.outbox_backoff_s;
                    break;
                }
                Err(e) => {
                    store::outbox_failed(&self.db, row.id, &e, true).s()?;
                    self.graph_errors += 1;
                    log(&format!("outbox row {} rejected by neo4j, kept as dead letter: {}", row.id, e.chars().take(200).collect::<String>()));
                }
            }
        }
        if done > 0 {
            log(&format!("outbox drained {done} graph writes ({} pending)", store::outbox_pending(&self.db).s()?));
        }
        Ok(done)
    }

    pub fn tick(&mut self) -> R<()> {
        if now_unix() >= self.outbox_retry_at && store::outbox_pending(&self.db).s()? > 0 {
            self.drain_outbox()?;
        }
        Ok(())
    }

    fn val(&self, vin: &str, name: &str, t: i64) -> R<Option<Val>> {
        store::val_at(&self.db, vin, name, t).s()
    }

    fn num(&self, vin: &str, name: &str, t: i64) -> R<Option<f64>> {
        Ok(self.val(vin, name, t)?.and_then(|v| v.num()))
    }

    fn nums(&self, vin: &str, name: &str, t0: i64, t1: i64) -> R<Vec<(i64, f64)>> {
        Ok(store::series(&self.db, vin, name, t0, t1).s()?.into_iter().filter_map(|r| Some((r.ts, r.num?))).collect())
    }

    fn odo_km(&self, vin: &str, t: i64) -> R<Option<f64>> {
        Ok(self.num(vin, "Odometer", t)?.map(|m| m * MI))
    }

    fn gate_seen(&self, vin: &str, names: &[&str], t0: i64, t1: i64) -> R<Option<bool>> {
        let mut known = false;
        for n in names {
            let at0 = self.val(vin, n, t0)?;
            let rows = store::series(&self.db, vin, n, t0, t1).s()?;
            known |= at0.is_some() || !rows.is_empty();
            let on0 = at0.as_ref().is_some_and(|v| signal_on(v.num(), v.txt()));
            if on0 || rows.iter().any(|r| signal_on(r.num, r.txt.as_deref())) {
                return Ok(Some(true));
            }
        }
        Ok(known.then_some(false))
    }

    fn exists(&self, sql: &str, p: impl rusqlite::Params) -> R<bool> {
        self.db.query_row(sql, p, |_| Ok(())).optional().s().map(|r| r.is_some())
    }

    pub fn feed(&mut self, line: &str) -> R<u32> {
        let Some(rec) = parse_line(line, now_unix())? else { return Ok(0) };
        let Some(vin) = rec.vin.clone() else { return Ok(0) };
        if rec.kind == "V" {
            return Ok(u32::from(self.handle(&vin, rec.ts, &rec.sigs, rec.resend)?));
        }
        let body: String = dumps(&Value::Object(rec.sigs)).chars().take(20000).collect();
        self.db.execute("INSERT INTO events(vin,ts,kind,body) VALUES (?,?,?,?)", params![vin, rec.ts, rec.kind, body]).s()?;
        Ok(0)
    }

    pub fn handle(&mut self, vin: &str, ts: i64, sigs: &Map<String, Value>, resend: bool) -> R<bool> {
        store::begin(&self.db, "contactor_record").s()?;
        let out = self.handle_in_tx(vin, ts, sigs, resend);
        let done = store::finish(&self.db, "contactor_record", true).s();
        let out = out?;
        done?;
        Ok(out)
    }

    fn handle_in_tx(&mut self, vin: &str, ts: i64, sigs: &Map<String, Value>, resend: bool) -> R<bool> {
        let new = store::store(&self.db, vin, ts, sigs, resend, now_unix()).s()?;
        if new.is_empty() || resend {
            return Ok(!new.is_empty());
        }
        let (mut st, repairs, before) = self.load_state_body(vin)?;
        if let Some(loc) = new.get("Location").and_then(loc_of) {
            st.loc = Some(loc);
        }
        if let Err(e) = self.process(vin, ts, &new, &mut st, repairs, true) {
            self.graph_errors += 1;
            log(&format!("graph error (data safe in SQLite): {}", e.chars().take(300).collect::<String>()));
        }
        self.save_state_if_changed(vin, &st, before.as_deref())?;
        Ok(true)
    }

    fn process(&mut self, vin: &str, ts: i64, sigs: &Map<String, Value>, st: &mut VehicleState, repairs: Vec<Effect>, periodic: bool) -> R<()> {
        for fx in repairs {
            log(&format!("repairing illegal legacy state: {fx:?}"));
            self.apply(vin, ts, st, fx)?;
        }
        if let Some(g) = sigs.get("Gear") {
            let raw = value_str(g);
            let g = norm_enum(&raw, "ShiftState");
            if let Some(gear) = Gear::parse(g) {
                let key = self.vehicle_key(vin)?;
                let at = At { vehicle_key: &key, ts, gear_known: st.gear.is_some() };
                st.gear = Some(g.to_string());
                self.step(vin, ts, st, Event::Gear(gear), &at)?;
            }
        }
        let detailed = sigs.get("DetailedChargeState").map(|cs| {
            let raw = value_str(cs);
            norm_enum(&raw, "DetailedChargeState").to_string()
        });
        let closed = detailed.as_deref().is_some_and(|s| matches!(ChargeEvent::parse(s), ChargeEvent::End(_)));
        if let Some(s) = detailed {
            st.charge_state = Some(s.clone());
            let ev = ChargeEvent::parse(&s);
            let key = self.vehicle_key(vin)?;
            let at = At { vehicle_key: &key, ts, gear_known: st.gear.is_some() };
            self.step(vin, ts, st, Event::Charge(ev), &at)?;
            if ev == ChargeEvent::Charging && st.active.episode(EpisodeKind::Charge).is_some() {
                st.last_charging_ts = Some(ts);
            }
        }
        if !closed && crate::charge::frame_power_open(sigs) {
            let key = self.vehicle_key(vin)?;
            let at = At { vehicle_key: &key, ts, gear_known: st.gear.is_some() };
            self.step(vin, ts, st, Event::Charge(ChargeEvent::Charging), &at)?;
            if st.active.episode(EpisodeKind::Charge).is_some() {
                st.last_charging_ts = Some(ts);
            }
        }
        self.backfill_context(vin, ts, st)?;
        if sigs.contains_key("Location") {
            self.refresh_trip_weather(vin, ts, st)?;
        }
        if periodic && sigs.contains_key("NominalFullPackEnergyKwh") && ts - st.last_snapshot >= SNAPSHOT_EVERY_S {
            self.snapshot(vin, ts, st, "periodic")?;
        }
        Ok(())
    }

    fn step(&mut self, vin: &str, ts: i64, st: &mut VehicleState, ev: Event, at: &At) -> R<()> {
        let (next, fx) = std::mem::take(&mut st.active).step(ev, at);
        st.active = next;
        for f in fx {
            self.apply(vin, ts, st, f)?;
        }
        Ok(())
    }

    fn apply(&mut self, vin: &str, ts: i64, st: &mut VehicleState, fx: Effect) -> R<()> {
        use EpisodeKind::{Charge, Park, Trip};
        match fx {
            Effect::OpenTrip { trip, partial } => {
                st.trip_wx = Some(TripWx { last_t: ts, last_odo_km: self.odo_km(vin, ts)?, retry_at: 0 });
                self.put_episode(vin, Trip, &trip.id, json!({"status": "open", "partial_start": partial}), (ts, None), Some(st))
            }
            Effect::CloseTrip { trip } => {
                st.trip_wx = None;
                self.close_trip(vin, ts, st, &trip)
            }
            Effect::OpenPark { park, partial } => self.put_episode(vin, Park, &park.id, json!({"status": "open", "partial_start": partial}), (ts, None), Some(st)),
            Effect::ClosePark { park } => self.close_park(vin, ts, st, &park),
            Effect::OpenCharge { charge } => self.put_episode(vin, Charge, &charge.id, json!({"status": "open"}), (ts, None), None),
            Effect::LinkDuring { charge_id, park_id } => {
                self.run("MATCH (c:ChargeSession {session_id:$c}), (p:ParkSession {park_id:$p}) MERGE (c)-[:DURING]->(p)", json!({"c": charge_id, "p": park_id}))
                    .map(|_| ())
            }
            Effect::CloseCharge { charge, end_state } => self.close_charge(vin, ts, st, &charge, end_state),
            Effect::BindContext(kind) => self.bind_context(kind, ts, st),
            Effect::Ignored { reason } => {
                log(&format!("ignored at {}: {reason}", iso(ts)));
                Ok(())
            }
        }
    }

    fn put_episode(&mut self, vin: &str, kind: EpisodeKind, eid: &str, props: Value, (started, ended): (i64, Option<i64>), chain: Option<&mut VehicleState>) -> R<()> {
        self.put_node(vin, NodeSpec { label: kind.label(), idkey: kind.idkey(), id: eid, vehicle_rel: kind.vehicle_rel() }, props, started, ended)?;
        if let Some(st) = chain {
            if let Some(p) = st.prev.as_ref().filter(|p| p.id != eid) {
                let q = format!("MATCH (a:{} {{{}: $a}}), (b:{} {{{}: $b}}) MERGE (a)-[:PRECEDED_BY]->(b)", kind.label(), kind.idkey(), p.label, p.idkey);
                let b = p.id.clone();
                self.run(&q, json!({"a": eid, "b": b}))?;
            }
            st.prev = Some(PrevRef { label: kind.label().into(), idkey: kind.idkey().into(), id: eid.into() });
        }
        Ok(())
    }

    fn put_node(&mut self, vin: &str, node: NodeSpec, props: Value, started: i64, ended: Option<i64>) -> R<()> {
        let NodeSpec { label, idkey, id: eid, vehicle_rel: vrel } = node;
        let mut props = obj(props);
        if self.syn {
            props.insert("synthetic".into(), Value::Bool(true));
        }
        let q = format!(
            "{VEHICLE_CYPHER}MERGE (e:{label} {{{idkey}: $id}}) SET e += $props, e.started_at = datetime($started), e.ended_at = CASE WHEN $ended IS NULL THEN null ELSE datetime($ended) END MERGE (v)-[:{vrel}]->(e)"
        );
        self.run(&q, json!({"vin": vin, "id": eid, "props": props, "started": iso(started), "ended": ended.map(iso)}))?;
        if self.syn {
            self.run("MATCH (v:Vehicle {vin:$vin}) SET v.synthetic = true", json!({"vin": vin}))?;
        }
        Ok(())
    }

    fn syn_map(&self) -> Value {
        if self.syn { json!({"synthetic": true}) } else { json!({}) }
    }

    fn place(&mut self, loc: (f64, f64)) -> R<String> {
        let pid = place_id(self.pfx(), loc.0, loc.1);
        let syn = self.syn_map();
        self.run(
            "MERGE (p:Place {place_id: $pid}) ON CREATE SET p.name = 'Car location', p.kind = 'waypoint', p.location = point({latitude: $lat, longitude: $lon}), p.radius_m = 500 SET p += $syn",
            json!({"pid": pid, "lat": loc.0, "lon": loc.1, "syn": syn}),
        )?;
        Ok(pid)
    }

    fn link_place(&mut self, label: &str, idkey: &str, eid: &str, rel: &str, pid: &str) -> R<()> {
        let q = format!("MATCH (e:{label} {{{idkey}: $id}}), (p:Place {{place_id: $pid}}) MERGE (e)-[:{rel}]->(p)");
        self.run(&q, json!({"id": eid, "pid": pid})).map(|_| ())
    }

    pub fn weather(&mut self, loc: (f64, f64), ts: i64) -> Option<Map<String, Value>> {
        match self.weather_inner(loc, ts) {
            Ok(w) => Some(w),
            Err(e) => {
                log(&format!("weather unavailable: {}", e.chars().take(200).collect::<String>()));
                None
            }
        }
    }

    fn weather_inner(&mut self, loc: (f64, f64), ts: i64) -> R<Map<String, Value>> {
        let (la, lo, hour) = wx_key(loc.0, loc.1, ts);
        let key = format!("{}OBS-{la:.2}_{lo:.2}-{}", self.pfx(), iso(hour));
        let cached: Option<String> = self.db.query_row("SELECT body FROM weather_cache WHERE obs_id=?", [&key], |r| r.get(0)).optional().s()?;
        let w = match cached {
            Some(body) => obj(serde_json::from_str(&body).s()?),
            None => {
                if self.offline {
                    return Err("RuntimeError('offline mode')".into());
                }
                let mut w = (self.fetch)(loc.0, loc.1, ts)?;
                let oid = format!("{}{}", self.pfx(), w.get("obs_id").and_then(Value::as_str).unwrap_or(""));
                w.insert("obs_id".into(), Value::String(oid));
                self.db.execute("INSERT OR REPLACE INTO weather_cache VALUES (?,?)", params![key, dumps(&Value::Object(w.clone()))]).s()?;
                w
            }
        };
        self.run(UPSERT_WEATHER, json!({"w": w}))?;
        if self.syn {
            self.run("MATCH (w:WeatherObservation {obs_id:$i}) SET w.synthetic = true", json!({"i": w.get("obs_id")}))?;
        }
        Ok(w)
    }

    fn link_weather(&mut self, label: &str, idkey: &str, eid: &str, w: Option<&Map<String, Value>>) -> R<()> {
        let Some(w) = w else { return Ok(()) };
        let q = format!("MATCH (e:{label} {{{idkey}: $id}}), (w:WeatherObservation {{obs_id: $o}}) MERGE (e)-[:EXPERIENCED_WEATHER]->(w)");
        self.run(&q, json!({"id": eid, "o": w.get("obs_id")})).map(|_| ())
    }

    fn bind_context(&mut self, kind: EpisodeKind, ts: i64, st: &mut VehicleState) -> R<()> {
        let Some(loc) = st.loc else { return Ok(()) };
        let pfx = self.pfx();
        let Some(ep) = st.active.episode_mut(kind) else { return Ok(()) };
        let (next, steps) = ep.ctx.clone().advance(Some(loc), ts, pfx);
        ep.ctx = next;
        let (id, start) = (ep.id.clone(), ep.start);
        for s in steps {
            match s {
                ContextStep::BindPlace { place_id } => {
                    let pid = self.place(loc)?;
                    debug_assert_eq!(pid, place_id);
                    self.link_place(kind.label(), kind.idkey(), &id, kind.place_rel(), &pid)?;
                }
                ContextStep::FetchWeather => {
                    if let Some(w) = self.weather(loc, start) {
                        self.link_weather(kind.label(), kind.idkey(), &id, Some(&w))?;
                        let oid = w.get("obs_id").and_then(Value::as_str).unwrap_or("").to_string();
                        if let Some(ep) = st.active.episode_mut(kind) {
                            ep.ctx = std::mem::take(&mut ep.ctx).weather_bound(&oid);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn backfill_context(&mut self, _vin: &str, ts: i64, st: &mut VehicleState) -> R<()> {
        for kind in EpisodeKind::ALL {
            if st.active.episode(kind).is_some_and(|e| !e.ctx.is_bound()) {
                self.bind_context(kind, ts, st)?;
            }
        }
        if let ActiveEpisode::Parked { park, charge: Some(c) } = &mut st.active {
            if !c.during {
                let (cid, pid) = (c.id.clone(), park.id.clone());
                c.during = true;
                self.run("MATCH (c:ChargeSession {session_id:$c}), (p:ParkSession {park_id:$p}) MERGE (c)-[:DURING]->(p)", json!({"c": cid, "p": pid}))?;
            }
        }
        Ok(())
    }

    fn refresh_trip_weather(&mut self, vin: &str, ts: i64, st: &mut VehicleState) -> R<()> {
        let (ActiveEpisode::Driving { trip }, Some(loc)) = (&st.active, st.loc) else { return Ok(()) };
        let (tid, t0) = (trip.id.clone(), trip.start);
        let w = match st.trip_wx {
            Some(w) => w,
            None => TripWx { last_t: t0, last_odo_km: self.odo_km(vin, t0)?, retry_at: 0 },
        };
        let odo = self.odo_km(vin, ts)?;
        st.trip_wx = Some(w);
        if ts < w.retry_at || !trip_wx_due(w.last_t, w.last_odo_km, ts, odo) {
            return Ok(());
        }
        match self.weather(loc, ts) {
            Some(obs) => {
                st.trip_wx = Some(TripWx { last_t: ts, last_odo_km: odo.or(w.last_odo_km), retry_at: 0 });
                self.link_weather("Trip", "trip_id", &tid, Some(&obs))
            }
            None => {
                st.trip_wx = Some(TripWx { retry_at: ts + WX_RETRY_S, ..w });
                Ok(())
            }
        }
    }

    fn trip_nav_props(&self, vin: &str, t0: i64, ts: i64) -> R<Map<String, Value>> {
        let t_nav = t0 - NAV_LOOKBACK_S;
        let mut m = Map::new();
        let nums = |n: &str| self.nums(vin, n, t_nav, ts);
        let energy = nums("ExpectedEnergyPercentAtTripArrival")?;
        if let (Some(f), Some(l)) = (energy.first(), energy.last()) {
            m.insert("planned_arrival_energy_pct".into(), json!(py_round(f.1, 2)));
            m.insert("last_arrival_energy_pct".into(), json!(py_round(l.1, 2)));
        }
        if let Some(f) = nums("MilesToArrival")?.first() {
            m.insert("planned_distance_km".into(), json!(py_round(f.1 * MI, 2)));
        }
        if let Some(f) = nums("MinutesToArrival")?.first() {
            m.insert("planned_duration_min".into(), json!(py_round(f.1, 1)));
        }
        let txts = |n: &str| -> R<Vec<String>> {
            Ok(store::series(&self.db, vin, n, t_nav, ts).s()?.into_iter().filter_map(|r| r.txt).filter(|s| !s.is_empty()).collect())
        };
        if let Some(d) = txts("DestinationName")?.pop() {
            m.insert("destination_name".into(), json!(d));
        }
        if let Some(r) = txts("RouteLine")?.into_iter().next() {
            m.insert("route_line".into(), json!(r));
        }
        Ok(m)
    }

    fn close_trip(&mut self, vin: &str, ts: i64, st: &mut VehicleState, trip: &Episode) -> R<()> {
        let (t0, tid) = (trip.start, trip.id.as_str());
        let (odo0, odo1) = (self.num(vin, "Odometer", t0)?, self.num(vin, "Odometer", ts)?);
        let loc_rows: Vec<(i64, (f64, f64))> = store::series(&self.db, vin, "Location", t0, ts).s()?.into_iter().filter_map(|r| Some((r.ts, (r.lat?, r.lon?)))).collect();
        let locs: Vec<(f64, f64)> = loc_rows.iter().map(|r| r.1).collect();
        let dist_km = match both(odo0, odo1) {
            Some((a, b)) if b >= a => (b - a) * MI,
            _ => locs.windows(2).map(|w| haversine_m(w[0], w[1])).sum::<f64>() / 1000.0,
        };
        let dur_s = (ts - t0).max(1);
        let used = both(self.num(vin, "EnergyRemaining", t0)?, self.num(vin, "EnergyRemaining", ts)?).map(|(a, b)| a - b);
        let used_life = both(self.num(vin, "LifetimeEnergyUsed", t0)?, self.num(vin, "LifetimeEnergyUsed", ts)?).map(|(a, b)| b - a);
        let integral = energy::pack_integral_kwh(&self.nums(vin, "PackVoltage", t0, ts)?, &self.nums(vin, "PackCurrent", t0, ts)?);
        let verdict = energy::resolve(energy::EnergyReadings { remaining: used, lifetime: used_life, integral });
        let e_kwh = verdict.kwh;
        let (soc0, soc1) = (self.val(vin, "Soc", t0)?, self.val(vin, "Soc", ts)?);
        let speeds: Vec<f64> = self.nums(vin, "VehicleSpeed", t0, ts)?.into_iter().map(|(_, v)| v * MI).collect();
        let (sd0, sd1) = (self.num(vin, "SelfDrivingMilesSinceReset", t0)?, self.num(vin, "SelfDrivingMilesSinceReset", ts)?);
        let (m0, m1) = (self.num(vin, "MilesSinceReset", t0)?, self.num(vin, "MilesSinceReset", ts)?);
        let (mut fsd, mut tot, mut share, mut reset) = (None, None, None, false);
        if let (Some(s1), Some(mm1)) = (sd1, m1) {
            match (sd0, m0) {
                (Some(s0), Some(mm0)) if s1 >= s0 && mm1 >= mm0 => {
                    fsd = Some(s1 - s0);
                    tot = Some(mm1 - mm0);
                }
                _ => {
                    fsd = Some(s1);
                    tot = Some(mm1);
                    reset = true;
                }
            }
            share = match (fsd, tot) {
                (Some(f), Some(t)) if t > 0.0 => Some(f / t),
                _ => None,
            };
        }
        let temps: Vec<f64> = self.nums(vin, "OutsideTemp", t0, ts)?.into_iter().map(|(_, v)| v).collect();
        let r = |nd: usize| move |v: f64| py_round(v, nd);
        let mut props = obj(json!({
            "status": "closed", "distance_km": py_round(dist_km, 2), "duration_min": py_round(dur_s as f64 / 60.0, 1),
            "start_soc": opt_json(&soc0), "end_soc": opt_json(&soc1),
            "lifetime_energy_used_delta_kwh": used_life.map(r(3)),
            "wh_per_km": e_kwh.filter(|_| dist_km >= 1.0).map(|e| py_round(e * 1000.0 / dist_km, 1)),
            "avg_speed_kmh": py_round(dist_km / (dur_s as f64 / 3600.0), 1),
            "max_speed_kmh": speeds.iter().copied().reduce(f64::max).map(r(1)),
            "fsd_miles_delta": fsd.map(r(2)), "total_miles_delta": tot.map(r(2)),
            "fsd_share": share.map(r(4)), "fsd_counter_reset_suspected": reset,
            "avg_temp_c": avg(&temps).map(r(1)),
            "micro": dur_s < MIN_TRIP_S && dist_km < MIN_TRIP_KM, "partial_end": false,
        }));
        verdict.insert_into(&mut props);
        let mut track: Vec<(f64, f64)> = Vec::new();
        let mut last: Option<(f64, f64)> = None;
        for &p in &locs {
            if last.is_none_or(|l| haversine_m(l, p) >= TRACK_MIN_STEP_M) {
                track.push(p);
                last = Some(p);
            }
        }
        if let Some(&lp) = locs.last() {
            if track.last() != Some(&lp) {
                track.push(lp);
            }
        }
        if track.len() > TRACK_MAX_PTS {
            let step = track.len() as f64 / TRACK_MAX_PTS as f64;
            let tail = *track.last().unwrap_or(&(0.0, 0.0));
            track = (0..TRACK_MAX_PTS).map(|i| track[(i as f64 * step) as usize]).chain(std::iter::once(tail)).collect();
        }
        let mut wx_at: Vec<(i64, Map<String, Value>)> = Vec::new();
        if let (Some(&first), Some(&lastp)) = (locs.first(), locs.last()) {
            if let Some(w) = self.weather(first, t0) {
                wx_at.push((t0, w));
            }
            let odos = self.nums(vin, "Odometer", t0, ts)?;
            let odo0 = self.odo_km(vin, t0)?;
            let mut j = 0;
            let mut cur = odo0;
            let pts: Vec<(i64, Option<f64>)> = loc_rows
                .iter()
                .map(|&(t, _)| {
                    while j < odos.len() && odos[j].0 <= t {
                        cur = Some(odos[j].1 * MI);
                        j += 1;
                    }
                    (t, cur)
                })
                .collect();
            for t in trip_wx_schedule(t0, odo0, &pts) {
                let Some(&(_, p)) = loc_rows.iter().rev().find(|r| r.0 <= t) else { continue };
                if let Some(w) = self.weather(p, t) {
                    wx_at.push((t, w));
                }
            }
            if haversine_m(first, lastp) > 20000.0 {
                if let Some(w) = self.weather(lastp, ts) {
                    wx_at.push((ts, w));
                }
            }
        }
        let mut seen_obs = std::collections::HashSet::new();
        wx_at.retain(|(_, w)| seen_obs.insert(w.get("obs_id").and_then(Value::as_str).unwrap_or("").to_string()));
        let wx: Vec<Map<String, Value>> = wx_at.iter().map(|(_, w)| w.clone()).collect();
        if !wx.is_empty() {
            props.insert("weather_obs_count".into(), json!(wx.len()));
            let (mut hw, mut cw) = (Vec::new(), Vec::new());
            for (t, heading) in self.nums(vin, "GpsHeading", t0, ts)? {
                let Some(sp) = self.num(vin, "VehicleSpeed", t)? else { continue };
                if sp * MI < 15.0 {
                    continue;
                }
                let Some((_, w)) = wx_at.iter().min_by_key(|(wt, _)| (wt - t).abs()) else { continue };
                let (Some(ws), Some(wd)) = (w.get("wind_speed_kmh").and_then(Value::as_f64), w.get("wind_direction_deg").and_then(Value::as_f64)) else { continue };
                hw.push(headwind_component(ws, wd, heading));
                cw.push(crosswind_component(ws, wd, heading));
            }
            if let (Some(h), Some(c)) = (avg(&hw), avg(&cw)) {
                props.insert("avg_headwind_kmh".into(), json!(py_round(h, 2)));
                props.insert("avg_crosswind_kmh".into(), json!(py_round(c, 2)));
            }
            for (k, f) in [
                ("avg_humidity_pct", "relative_humidity_pct"),
                ("avg_dew_point_c", "dew_point_c"),
                ("avg_air_density_kg_m3", "air_density_kg_m3"),
                ("precipitation_mm", "precipitation_mm"),
                ("snowfall_cm", "snowfall_cm"),
            ] {
                let vals: Vec<f64> = wx.iter().filter_map(|w| w.get(f).and_then(Value::as_f64)).collect();
                if let Some(a) = avg(&vals) {
                    props.insert(k.into(), json!(py_round(a, 4)));
                }
            }
        }
        props.extend(self.trip_nav_props(vin, t0, ts)?);
        self.put_episode(vin, EpisodeKind::Trip, tid, Value::Object(props), (t0, Some(ts)), None)?;
        if !track.is_empty() {
            let tr: Vec<[f64; 2]> = track.iter().map(|&(a, b)| [a, b]).collect();
            self.run(
                "MATCH (t:Trip {trip_id:$id}) SET t.track = [p IN $tr | point({latitude: p[0], longitude: p[1]})], t.track_points = size($tr)",
                json!({"id": tid, "tr": tr}),
            )?;
        }
        if let Some(&lp) = locs.last() {
            let pid = self.place(lp)?;
            self.link_place("Trip", "trip_id", tid, "ENDED_AT", &pid)?;
        }
        for w in &wx {
            self.link_weather("Trip", "trip_id", tid, Some(w))?;
        }
        self.snapshot(vin, ts, st, "trip_end")
    }

    fn close_park(&mut self, vin: &str, ts: i64, _st: &mut VehicleState, park: &Episode) -> R<()> {
        let t0 = park.start;
        let (soc0, soc1) = (self.val(vin, "Soc", t0)?, self.val(vin, "Soc", ts)?);
        let (e0, e1) = (self.num(vin, "EnergyRemaining", t0)?, self.num(vin, "EnergyRemaining", ts)?);
        let charged = self.exists(
            "SELECT 1 FROM samples INDEXED BY samples_name_ts WHERE vin=? AND name IN ('DetailedChargeState','ChargeState') AND ts BETWEEN ? AND ? AND txt LIKE '%Charging%' LIMIT 1",
            params![vin, t0, ts],
        )?;
        let dur_h = (ts - t0).max(1) as f64 / 3600.0;
        let drain = both(e0, e1).filter(|_| !charged).map(|(a, b)| a - b);
        let temps: Vec<f64> = self.nums(vin, "OutsideTemp", t0, ts)?.into_iter().map(|(_, v)| v).collect();
        let soc_drop = both(soc0.as_ref().and_then(Val::num), soc1.as_ref().and_then(Val::num)).filter(|_| !charged).map(|(a, b)| py_round(a - b, 2));
        let (pv0, pv1) = (self.num(vin, "PackVoltage", t0)?, self.num(vin, "PackVoltage", ts)?);
        let closed = |v: Option<f64>| v.map(|v| !PackVoltageReading::classify(v).contactors_open());
        let heater = self.gate_seen(vin, &["BatteryHeaterOn"], t0, ts)?;
        let hvac = self.gate_seen(vin, &["HvacPower", "PreconditioningEnabled", "DefrostMode", "ClimateKeeperMode"], t0, ts)?;
        let sentry = self.gate_seen(vin, &["SentryMode"], t0, ts)?;
        let props = json!({
            "status": "closed", "duration_min": py_round(dur_h * 60.0, 1), "start_soc": opt_json(&soc0), "end_soc": opt_json(&soc1),
            "included_charging": charged,
            "energy_drain_kwh": drain.map(|d| py_round(d, 3)),
            "phantom_drain_kwh_per_day": drain.filter(|_| dur_h >= 1.0).map(|d| py_round(d / dur_h * 24.0, 3)),
            "soc_drop_pct": soc_drop,
            "avg_outside_temp_c": avg(&temps).map(|t| py_round(t, 1)),
            "pack_voltage_start_v": pv0.map(|v| py_round(v, 2)), "pack_voltage_end_v": pv1.map(|v| py_round(v, 2)),
            "contactor_closed_start": closed(pv0), "contactor_closed_end": closed(pv1),
            "heater_seen": heater, "hvac_seen": hvac, "sentry_seen": sentry,
        });
        self.put_episode(vin, EpisodeKind::Park, &park.id, props, (t0, Some(ts)), None)
    }

    fn close_charge(&mut self, vin: &str, ts: i64, st: &mut VehicleState, c: &Episode, end_state: ChargeEnd) -> R<()> {
        let t0 = c.start;
        let t_end = ts;
        let (soc0, soc1) = (self.val(vin, "Soc", t0)?, self.val(vin, "Soc", t_end)?);
        let dc: Vec<(i64, f64)> = self.nums(vin, "DCChargingPower", t0, t_end)?;
        let ac: Vec<(i64, f64)> = self.nums(vin, "ACChargingPower", t0, t_end)?;
        let fast = self.exists("SELECT 1 FROM samples INDEXED BY samples_name_ts WHERE vin=? AND name='FastChargerPresent' AND ts BETWEEN ? AND ? AND num=1 LIMIT 1", params![vin, t0, t_end])?;
        let dc_pos = dc.iter().any(|p| p.1 > 0.0);
        let ac_pos = ac.iter().any(|p| p.1 > 0.0);
        let kind = if fast || (dc_pos && !ac_pos) { "DC" } else { "AC" };
        let mut kw: Vec<(i64, f64)> = if kind == "DC" { dc } else { ac };
        kw.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let counter = self.nums(vin, if kind == "DC" { "DCChargingEnergyIn" } else { "ACChargingEnergyIn" }, t0, t_end)?;
        let energy = crate::charge::session_energy(&counter, &kw, t_end);
        let er = both(self.num(vin, "EnergyRemaining", t0)?, self.num(vin, "EnergyRemaining", t_end)?);
        let e_added = energy.kwh.or(er.map(|(a, b)| b - a));
        let source = energy.source.or(er.map(|_| "calculated"));
        let (rr0, rr1) = (self.num(vin, "RatedRange", t0)?, self.num(vin, "RatedRange", t_end)?);
        let rated = both(rr0, rr1).map(|(a, b)| py_round((b - a) * MI, 1));
        let ftype = self.val(vin, "FastChargerType", t_end)?;
        let lim = self.num(vin, "ChargeLimitSoc", t_end)?;
        let pre = self.exists(
            "SELECT 1 FROM samples INDEXED BY samples_name_ts WHERE vin=? AND name IN ('PreconditioningEnabled','BatteryHeaterOn') AND ts BETWEEN ? AND ? AND num=1 LIMIT 1",
            params![vin, t0, t_end],
        )?;
        let positive: Vec<(i64, f64)> = kw.iter().copied().filter(|p| p.1 > 0.0).collect();
        let step = (positive.len() / 60).max(1);
        let (mut curve_soc, mut curve_kw) = (Vec::new(), Vec::new());
        for &(t, p) in positive.iter().step_by(step) {
            if let Some(s) = self.num(vin, "Soc", t)? {
                curve_soc.push(s);
                curve_kw.push(py_round(p, 2));
            }
        }
        let mut props = obj(json!({
            "status": "closed", "end_state": end_state.as_str(), "charger_kind": kind,
            "fast_charger_type": ftype.as_ref().and_then(Val::txt), "duration_min": py_round((t_end - t0) as f64 / 60.0, 1),
            "plugged_until": iso(ts), "start_soc": opt_json(&soc0), "end_soc": opt_json(&soc1),
            "energy_added_kwh": e_added.map(|v| py_round(v, 3)),
            "energy_source": source,
            "rated_range_added_km": rated,
            "peak_kw": kw.iter().map(|p| p.1).reduce(f64::max).map(|v| py_round(v, 2)),
            "avg_kw": crate::charge::time_weighted_kw(&kw).map(|v| py_round(v, 2)),
            "preconditioned": pre, "charge_limit_soc": lim,
            "curve_soc": curve_soc, "curve_kw": curve_kw,
        }));
        if let Some(ot) = self.num(vin, "OutsideTemp", t0)? {
            props.insert("outside_temp_c".into(), json!(ot));
        }
        self.put_episode(vin, EpisodeKind::Charge, &c.id, Value::Object(props), (t0, Some(t_end)), None)?;
        self.snapshot(vin, ts, st, "charge_end")
    }

    pub fn snapshot(&mut self, vin: &str, ts: i64, st: &mut VehicleState, why: &str) -> R<()> {
        let g = |s: &Self, n: &str| s.val(vin, n, ts);
        let gn = |s: &Self, n: &str| s.num(vin, n, ts);
        let f = |v: Option<f64>, k: f64, nd: usize| v.map(|v| py_round(v * k, nd));
        let (nom, er) = (gn(self, "NominalFullPackEnergyKwh")?, gn(self, "EnergyRemaining")?);
        let (bmax, bmin) = (gn(self, "BrickVoltageMax")?, gn(self, "BrickVoltageMin")?);
        let (dc, tot) = (gn(self, "LifetimeDcChargeEnergyKwh")?, gn(self, "LifetimeEnergyChargedKwh")?);
        let (sd, ms) = (gn(self, "SelfDrivingMilesSinceReset")?, gn(self, "MilesSinceReset")?);
        let soc = g(self, "Soc")?;
        if nom.is_none() && er.is_none() && soc.is_none() {
            return Ok(());
        }
        let pack = gn(self, "PackVoltage")?.map(PackVoltageReading::classify);
        let gj = |s: &Self, n: &str| -> R<Value> { Ok(opt_json(&s.val(vin, n, ts)?)) };
        let mut props = obj(json!({
            "odometer_km": f(gn(self, "Odometer")?, MI, 1), "battery_level": gj(self, "BatteryLevel")?, "soc": opt_json(&soc),
            "energy_remaining_kwh": f(er, 1.0, 3), "nominal_full_pack_kwh": f(nom, 1.0, 3),
            "rated_range_km": f(gn(self, "RatedRange")?, MI, 1),
            "pack_voltage_v": f(pack.and_then(PackVoltageReading::snapshot_voltage), 1.0, 2),
            "contactors_open": pack.map(PackVoltageReading::contactors_open),
            "pack_current_a": f(gn(self, "PackCurrent")?, 1.0, 2), "brick_v_max": f(bmax, 1.0, 4), "brick_v_min": f(bmin, 1.0, 4),
            "brick_v_spread_v": both(bmax, bmin).map(|(a, b)| py_round(a - b, 4)),
            "num_brick_v_max": gj(self, "NumBrickVoltageMax")?, "num_brick_v_min": gj(self, "NumBrickVoltageMin")?,
            "brick_soc_min_pct": gj(self, "BrickSocMinPercent")?,
            "inside_temp_c": gj(self, "InsideTemp")?, "outside_temp_c": gj(self, "OutsideTemp")?,
            "charging_state": st.charge_state, "charge_limit_soc": gj(self, "ChargeLimitSoc")?,
            "lifetime_dc_kwh": f(dc, 1.0, 3), "lifetime_charged_kwh": f(tot, 1.0, 3),
            "lifetime_ac_kwh": both(tot, dc).map(|(t, d)| py_round(t - d, 3)),
            "dc_fast_charge_ratio": both(dc, tot).filter(|&(_, t)| t > 0.0).map(|(d, t)| py_round(d / t, 4)),
            "cumulative_fsd_share": both(sd, ms).filter(|&(_, m)| m > 0.0).map(|(s, m)| py_round(s / m, 4)),
            "trigger": why, "source": "fleet_telemetry",
        }));
        let open = pack.is_some_and(PackVoltageReading::contactors_open);
        props.retain(|k, v| !v.is_null() || (open && k == "pack_voltage_v"));
        let sid = format!("snap-{}-{}", self.vehicle_key(vin)?, iso(ts));
        self.put_node(vin, NodeSpec { label: "BatterySnapshot", idkey: "snapshot_id", id: &sid, vehicle_rel: "HAS_BATTERY_SNAPSHOT" }, Value::Object(props), ts, None)?;
        self.run("MATCH (s:BatterySnapshot {snapshot_id:$id}) SET s.ts = s.started_at REMOVE s.started_at, s.ended_at", json!({"id": sid}))?;
        if let Some(loc) = st.loc {
            let pid = self.place(loc)?;
            self.link_place("BatterySnapshot", "snapshot_id", &sid, "AT_PLACE", &pid)?;
            let w = self.weather(loc, ts);
            self.link_weather("BatterySnapshot", "snapshot_id", &sid, w.as_ref())?;
        }
        if let Some(Val::Txt(fw)) = g(self, "Version")? {
            if !fw.is_empty() {
                let fw = format!("{}{}", self.pfx(), fw.split(' ').next().unwrap_or(""));
                let syn = self.syn_map();
                self.run(
                    "MERGE (fw:FirmwareVersion {version:$fw}) ON CREATE SET fw.first_seen_at = datetime($ts) SET fw += $syn WITH fw MATCH (s:BatterySnapshot {snapshot_id:$id}), (v:Vehicle {vin:$vin}) MERGE (s)-[:ON_FIRMWARE]->(fw) MERGE (v)-[:ON_FIRMWARE]->(fw)",
                    json!({"fw": fw, "ts": iso(ts), "id": sid, "vin": vin, "syn": syn}),
                )?;
            }
        }
        st.last_snapshot = ts;
        Ok(())
    }

    pub fn load_state(&mut self, vin: &str) -> R<(VehicleState, Vec<Effect>)> {
        self.load_state_body(vin).map(|(st, repairs, _)| (st, repairs))
    }

    fn load_state_body(&mut self, vin: &str) -> R<(VehicleState, Vec<Effect>, Option<String>)> {
        let body: Option<String> = self.db.prepare_cached("SELECT body FROM state WHERE vin=?").s()?.query_row([vin], |r| r.get(0)).optional().s()?;
        let Some(body) = body else { return Ok((VehicleState::default(), vec![], None)) };
        let (st, repairs) = self.parse_state(&body)?;
        Ok((st, repairs, Some(body)))
    }

    fn parse_state(&mut self, body: &str) -> R<(VehicleState, Vec<Effect>)> {
        let v: Value = serde_json::from_str(body).s()?;
        Ok(self.state_from_json(&v))
    }

    fn state_from_json(&mut self, v: &Value) -> (VehicleState, Vec<Effect>) {
        let trip = self.load_episode(&v["trip"], EpisodeKind::Trip);
        let park = self.load_episode(&v["park"], EpisodeKind::Park);
        let charge = self.load_episode(&v["charge"], EpisodeKind::Charge);
        let mut repairs = Vec::new();
        let active = match (trip, park, charge) {
            (Some(trip), park, charge) => {
                if let Some(c) = charge {
                    repairs.push(Effect::CloseCharge { charge: c, end_state: ChargeEnd::Disconnected });
                }
                if let Some(p) = park {
                    repairs.push(Effect::ClosePark { park: p });
                }
                ActiveEpisode::Driving { trip }
            }
            (None, Some(park), charge) => ActiveEpisode::Parked { park, charge },
            (None, None, Some(c)) => {
                repairs.push(Effect::CloseCharge { charge: c, end_state: ChargeEnd::Disconnected });
                ActiveEpisode::None
            }
            (None, None, None) => ActiveEpisode::None,
        };
        let i = |x: &Value| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64));
        let prev = match (&v["prev"]["label"], &v["prev"]["idkey"], &v["prev"]["id"]) {
            (Value::String(l), Value::String(k), Value::String(id)) => Some(PrevRef { label: l.clone(), idkey: k.clone(), id: id.clone() }),
            _ => None,
        };
        let loc = match (v["loc"].get(0).and_then(Value::as_f64), v["loc"].get(1).and_then(Value::as_f64)) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => None,
        };
        let st = VehicleState {
            gear: v["gear"].as_str().map(String::from),
            active,
            prev,
            last_snapshot: i(&v["last_snapshot"]).unwrap_or(0),
            loc,
            charge_state: v["charge_state"].as_str().map(String::from),
            last_charging_ts: i(&v["last_charging_ts"]),
            trip_wx: v["trip_wx"]["last_t"].as_i64().map(|last_t| TripWx {
                last_t,
                last_odo_km: v["trip_wx"]["last_odo_km"].as_f64(),
                retry_at: v["trip_wx"]["retry_at"].as_i64().unwrap_or(0),
            }),
        };
        (st, repairs)
    }

    fn load_episode(&mut self, v: &Value, kind: EpisodeKind) -> Option<Episode> {
        let id = v.get("id")?.as_str()?.to_string();
        let start = v.get("start").and_then(|s| s.as_i64().or_else(|| s.as_f64().map(|f| f as i64)))?;
        let ctx = if v.get("place").is_some() {
            let place = v["place"].as_bool().unwrap_or(false);
            let wx = v["wx"].as_bool().unwrap_or(false);
            let pid = v["place_id"].as_str().unwrap_or("").to_string();
            let retry = v.get("wx_try").and_then(Value::as_i64).map_or(0, |t| t + WX_RETRY_S);
            match (place, wx) {
                (true, true) => ContextBinding::Bound { place_id: pid, weather_id: v["obs_id"].as_str().unwrap_or("").to_string() },
                (true, false) => ContextBinding::Pending { place: Some(pid), wx_retry_at: retry },
                _ => ContextBinding::Pending { place: None, wx_retry_at: retry },
            }
        } else {
            self.hydrate_ctx(kind, &id)
        };
        Some(Episode { id, start, ctx, during: v["during"].as_bool().unwrap_or(false) })
    }

    fn hydrate_ctx(&mut self, kind: EpisodeKind, id: &str) -> ContextBinding {
        let q = format!(
            "MATCH (e:{} {{{}: $id}}) RETURN [(e)-[:{}]->(p:Place) | p.place_id][0] AS p, [(e)-[:EXPERIENCED_WEATHER]->(w:WeatherObservation) | w.obs_id][0] AS w",
            kind.label(),
            kind.idkey(),
            kind.place_rel()
        );
        let rows = self.run_read(&q, json!({"id": id})).unwrap_or_default();
        let row = rows.first();
        let p = row.and_then(|r| r.get("p")).and_then(Value::as_str).map(String::from);
        let w = row.and_then(|r| r.get("w")).and_then(Value::as_str).map(String::from);
        match (p, w) {
            (Some(p), Some(w)) => ContextBinding::Bound { place_id: p, weather_id: w },
            (p, _) => ContextBinding::Pending { place: p, wx_retry_at: 0 },
        }
    }

    pub fn save_state(&self, vin: &str, st: &VehicleState) -> R<()> {
        self.save_state_if_changed(vin, st, None)
    }

    fn save_state_if_changed(&self, vin: &str, st: &VehicleState, before: Option<&str>) -> R<()> {
        let body = state_body(st);
        if before == Some(body.as_str()) {
            return Ok(());
        }
        self.db.prepare_cached("INSERT OR REPLACE INTO state(vin,body) VALUES (?,?)").s()?.execute(params![vin, body]).s()?;
        Ok(())
    }

    pub fn replay_db(&mut self) -> R<usize> {
        store::begin(&self.db, "contactor_replay").s()?;
        let out = self.replay_db_in_tx();
        let done = store::finish(&self.db, "contactor_replay", true).s();
        let out = out?;
        done?;
        Ok(out)
    }
}

fn state_body(st: &VehicleState) -> String {
    dumps(&state_json(st))
}

fn state_json(st: &VehicleState) -> Value {
    let ep = |e: Option<&Episode>, charge: bool| -> Value {
        let Some(e) = e else { return Value::Null };
        let mut m = Map::new();
        m.insert("id".into(), json!(e.id));
        m.insert("start".into(), json!(e.start));
        m.insert("place".into(), json!(e.ctx.place().is_some()));
        m.insert("wx".into(), json!(e.ctx.is_bound()));
        match &e.ctx {
            ContextBinding::Pending { wx_retry_at, .. } if *wx_retry_at > 0 => {
                m.insert("wx_try".into(), json!(wx_retry_at - WX_RETRY_S));
            }
            ContextBinding::Bound { weather_id, .. } if !weather_id.is_empty() => {
                m.insert("obs_id".into(), json!(weather_id));
            }
            _ => {}
        }
        if let Some(p) = e.ctx.place().filter(|p| !p.is_empty()) {
            m.insert("place_id".into(), json!(p));
        }
        if charge {
            m.insert("during".into(), json!(e.during));
        }
        Value::Object(m)
    };
    let mut v = obj(json!({
        "gear": st.gear,
        "trip": ep(st.active.episode(EpisodeKind::Trip), false),
        "park": ep(st.active.episode(EpisodeKind::Park), false),
        "charge": ep(st.active.episode(EpisodeKind::Charge), true),
        "prev": st.prev.as_ref().map(|p| json!({"label": p.label, "idkey": p.idkey, "id": p.id})),
        "last_snapshot": st.last_snapshot,
        "loc": st.loc.map(|(a, b)| vec![a, b]),
        "charge_state": st.charge_state,
    }));
    if let Some(t) = st.last_charging_ts {
        v.insert("last_charging_ts".into(), json!(t));
    }
    if let (Some(w), Some(_)) = (st.trip_wx, st.active.episode(EpisodeKind::Trip)) {
        v.insert("trip_wx".into(), json!({"last_t": w.last_t, "last_odo_km": w.last_odo_km, "retry_at": w.retry_at}));
    }
    Value::Object(v)
}

impl<S: GraphSink> Engine<S> {
    fn flush_states(&self, states: &[(String, Value)]) -> R<()> {
        for (vin, v) in states {
            self.db.execute("INSERT OR REPLACE INTO state(vin,body) VALUES (?,?)", params![vin, dumps(v)]).s()?;
        }
        Ok(())
    }

    fn replay_db_in_tx(&mut self) -> R<usize> {
        self.db.execute("DELETE FROM state", []).s()?;
        let rows: Vec<SampleRow> = {
            let mut q = self.db.prepare("SELECT vin, ts, name, num, txt, lat, lon FROM samples ORDER BY ts, vin").s()?;
            let it = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))).s()?;
            it.collect::<Result<_, _>>().s()?
        };
        let mut n = 0;
        let mut i = 0;
        let mut states: Vec<(String, Value)> = Vec::new();
        while i < rows.len() {
            let (vin, ts) = (rows[i].0.clone(), rows[i].1);
            let mut sigs = Map::new();
            while i < rows.len() && rows[i].0 == vin && rows[i].1 == ts {
                let (_, _, name, num, txt, lat, lon) = &rows[i];
                let v = match (lat, txt, num) {
                    (Some(a), _, _) => json!({"latitude": a, "longitude": lon}),
                    (None, Some(t), _) => json!(t),
                    (None, None, Some(x)) => json!(x),
                    _ => Value::Null,
                };
                sigs.insert(name.clone(), v);
                i += 1;
            }
            let saved = states.iter().position(|(v, _)| *v == vin);
            let (mut st, repairs) = match saved {
                Some(k) => self.state_from_json(&states[k].1),
                None => (VehicleState::default(), vec![]),
            };
            if let Some(loc) = sigs.get("Location").and_then(loc_of) {
                st.loc = Some(loc);
            }
            if let Err(e) = self.process(&vin, ts, &sigs, &mut st, repairs, false) {
                self.flush_states(&states)?;
                return Err(e);
            }
            if let Some(k) = saved {
                states.remove(k);
            }
            states.push((vin, state_json(&st)));
            n += 1;
        }
        self.flush_states(&states)?;
        log(&format!("replayed {n} timestamps"));
        Ok(n)
    }
}

fn loc_of(v: &Value) -> Option<(f64, f64)> {
    Some((v.get("latitude")?.as_f64()?, v.get("longitude")?.as_f64()?))
}

fn value_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::FakeSink;

    fn engine() -> Engine<FakeSink> {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(store::SCHEMA_SQL).unwrap();
        let mut e = Engine::new(db, FakeSink::default(), false, false);
        e.fetch = Box::new(|lat, lon, ts| {
            let (la, lo, hour) = wx_key(lat, lon, ts);
            let row = json!({"time": &iso(hour)[..16], "temperature_2m": 1.0, "apparent_temperature": -1.0, "relative_humidity_2m": 80.0,
                "dew_point_2m": -2.0, "surface_pressure": 1000.0, "wind_speed_10m": 10.0, "wind_direction_10m": 90.0, "wind_gusts_10m": 15.0,
                "precipitation": 0.0, "rain": 0.0, "snowfall": 0.0, "weather_code": 3});
            Ok(weather::normalize_weather(row.as_object().unwrap(), la, lo, json!(100.0), "test-stub"))
        });
        e
    }

    #[test]
    fn replay_db_state_cache_matches_the_per_timestamp_sqlite_round_trip() {
        let mut e = engine();
        for (k, vin) in ["VA", "VB"].into_iter().enumerate() {
            for l in crate::selftest::synth_lines(vin, 1_765_000_000 + k as i64 * 977) {
                e.feed(&l).unwrap();
            }
        }
        let state_rows = |e: &Engine<FakeSink>| -> Vec<(String, String)> {
            e.db.prepare("SELECT vin, body FROM state ORDER BY rowid").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        e.g.calls.clear();
        assert!(e.replay_db().unwrap() > 50);
        let (got_calls, got_state) = (std::mem::take(&mut e.g.calls), state_rows(&e));
        e.db.execute("DELETE FROM state", []).unwrap();
        let rows: Vec<SampleRow> = e
            .db
            .prepare("SELECT vin, ts, name, num, txt, lat, lon FROM samples ORDER BY ts, vin")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut i = 0;
        while i < rows.len() {
            let (vin, ts) = (rows[i].0.clone(), rows[i].1);
            let mut sigs = Map::new();
            while i < rows.len() && rows[i].0 == vin && rows[i].1 == ts {
                let (_, _, name, num, txt, lat, lon) = &rows[i];
                let v = match (lat, txt, num) {
                    (Some(a), _, _) => json!({"latitude": a, "longitude": lon}),
                    (None, Some(t), _) => json!(t),
                    (None, None, Some(x)) => json!(x),
                    _ => Value::Null,
                };
                sigs.insert(name.clone(), v);
                i += 1;
            }
            let (mut st, repairs) = e.load_state(&vin).unwrap();
            if let Some(loc) = sigs.get("Location").and_then(loc_of) {
                st.loc = Some(loc);
            }
            e.process(&vin, ts, &sigs, &mut st, repairs, false).unwrap();
            e.save_state(&vin, &st).unwrap();
        }
        assert_eq!(got_calls, e.g.calls);
        assert_eq!(got_state, state_rows(&e));
        assert_eq!(got_state.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), vec!["VA", "VB"]);
    }

    fn frame(e: &mut Engine<FakeSink>, vin: &str, t: i64, sig: Value) -> u32 {
        let mut d = obj(sig);
        d.insert("Vin".into(), json!(vin));
        d.insert("CreatedAt".into(), json!(iso(t).replace("+00:00", "Z")));
        d.insert("IsResend".into(), json!(false));
        let line = json!({"data": d, "metadata": {"txtype": "V", "vin": vin}, "msg": "record_payload", "vin": vin});
        e.feed(&line.to_string()).unwrap()
    }

    fn count(e: &Engine<FakeSink>, needle: &str) -> usize {
        e.g.matching(needle).count()
    }

    #[test]
    fn deferred_context_binds_place_and_weather_once() {
        let mut e = engine();
        let t0 = 1_797_048_000;
        frame(&mut e, "V2", t0, json!({"Gear": "ShiftStateP", "Soc": 70.0}));
        frame(&mut e, "V2", t0 + 60, json!({"DetailedChargeState": "DetailedChargeStateCharging"}));
        assert_eq!(count(&e, "MERGE (e)-[:AT_PLACE]->(p)"), 0, "no GPS yet: nothing bound");
        assert_eq!(count(&e, "MERGE (c)-[:DURING]->(p)"), 1);
        frame(&mut e, "V2", t0 + 120, json!({"Location": {"latitude": 45.48, "longitude": -73.6}}));
        frame(&mut e, "V2", t0 + 180, json!({"Location": {"latitude": 45.48, "longitude": -73.6}, "Soc": 70.5}));
        assert_eq!(count(&e, "MATCH (e:ParkSession {park_id: $id}), (p:Place"), 1);
        assert_eq!(count(&e, "MATCH (e:ChargeSession {session_id: $id}), (p:Place"), 1);
        assert_eq!(count(&e, "MERGE (e)-[:EXPERIENCED_WEATHER]->(w)"), 2, "weather bound to both, exactly once");
        let hour = iso(t0 - t0.rem_euclid(3600));
        assert!(e.g.matching("EXPERIENCED_WEATHER").all(|p| p["o"].as_str().unwrap().ends_with(&hour)), "weather is the hour the episode STARTED");
        let (st, _) = e.load_state("V2").unwrap();
        assert!(st.active.episode(EpisodeKind::Park).unwrap().ctx.is_bound());
        assert!(st.active.episode(EpisodeKind::Charge).unwrap().ctx.is_bound());
        frame(&mut e, "V2", t0 + 600, json!({"Gear": "ShiftStateD"}));
        let (st, _) = e.load_state("V2").unwrap();
        assert!(matches!(&st.active, ActiveEpisode::Driving { trip } if trip.ctx.is_bound()));
        assert_eq!(e.graph_errors, 0);
    }

    #[test]
    fn weather_failure_retries_after_300s_only() {
        let mut e = engine();
        e.offline = true;
        let t0 = 1_797_048_000;
        frame(&mut e, "V3", t0, json!({"Gear": "ShiftStateP", "Location": {"latitude": 45.48, "longitude": -73.6}}));
        frame(&mut e, "V3", t0 + 100, json!({"Soc": 1.0}));
        let (st, _) = e.load_state("V3").unwrap();
        assert_eq!(st.active.episode(EpisodeKind::Park).unwrap().ctx, ContextBinding::Pending { place: Some("loc-45.480_-73.600".into()), wx_retry_at: t0 + 300 });
        e.offline = false;
        frame(&mut e, "V3", t0 + 200, json!({"Soc": 2.0}));
        assert_eq!(count(&e, "EXPERIENCED_WEATHER"), 0);
        frame(&mut e, "V3", t0 + 300, json!({"Soc": 3.0}));
        assert_eq!(count(&e, "EXPERIENCED_WEATHER"), 1);
        assert_eq!(count(&e, "MERGE (p:Place"), 1, "place merged once");
    }

    #[test]
    fn cold_start_charge_never_orphans_and_driving_charge_is_ignored() {
        let mut e = engine();
        frame(&mut e, "V4", 1000, json!({"DetailedChargeState": "DetailedChargeStateCharging"}));
        assert_eq!(count(&e, "MERGE (e:ParkSession"), 1);
        assert_eq!(count(&e, "MERGE (e:ChargeSession"), 1);
        assert_eq!(count(&e, "MERGE (c)-[:DURING]->(p)"), 1);
        frame(&mut e, "V4", 2000, json!({"Gear": "ShiftStateD"}));
        let before = e.g.calls.len();
        frame(&mut e, "V4", 2100, json!({"DetailedChargeState": "DetailedChargeStateCharging"}));
        assert_eq!(e.g.calls.len(), before, "no graph write for charging-while-driving");
        let (st, _) = e.load_state("V4").unwrap();
        assert!(matches!(st.active, ActiveEpisode::Driving { .. }));
    }

    #[test]
    fn open_contactor_snapshot_writes_null_never_stale() {
        let mut e = engine();
        frame(&mut e, "V5", 100_000, json!({"PackVoltage": 359.59, "NominalFullPackEnergyKwh": 62.78}));
        frame(&mut e, "V5", 100_000 + SNAPSHOT_EVERY_S, json!({"PackVoltage": 60.46, "NominalFullPackEnergyKwh": 62.78}));
        let snaps: Vec<&Map<String, Value>> = e.g.matching("MERGE (e:BatterySnapshot").map(|p| p["props"].as_object().unwrap()).collect();
        assert_eq!(snaps.len(), 2);
        assert_eq!(snaps[0]["pack_voltage_v"], json!(359.59));
        assert_eq!(snaps[0]["contactors_open"], json!(false));
        assert_eq!(snaps[1]["pack_voltage_v"], Value::Null, "never the hours-old 359.59");
        assert_eq!(snaps[1]["contactors_open"], json!(true));
        let raw: f64 = e.db.query_row("SELECT num FROM samples WHERE vin='V5' AND name='PackVoltage' AND ts=?", [100_000 + SNAPSHOT_EVERY_S], |r| r.get(0)).unwrap();
        assert_eq!(raw, 60.46, "SQLite keeps the raw reading");
    }

    #[test]
    fn legacy_python_state_round_trips_and_hydrates() {
        let mut e = engine();
        let legacy = r#"{"gear": "P", "trip": null, "park": {"id": "park-V6-2025-12-13T04:10:43+00:00", "start": 1765599043}, "charge": null, "prev": {"label": "ParkSession", "idkey": "park_id", "id": "park-V6-2025-12-13T04:10:43+00:00"}, "last_snapshot": 1765599043, "loc": [45.48, -73.57], "charge_state": "Disconnected"}"#;
        e.db.execute("INSERT INTO state VALUES ('V6', ?)", [legacy]).unwrap();
        let (st, repairs) = e.load_state("V6").unwrap();
        assert!(repairs.is_empty());
        assert_eq!(count(&e, "RETURN [(e)-[:AT_PLACE]->(p:Place) | p.place_id][0] AS p"), 1, "hydrated from graph");
        assert_eq!(st.gear.as_deref(), Some("P"));
        assert_eq!(st.loc, Some((45.48, -73.57)));
        assert_eq!(st.last_snapshot, 1765599043);
        e.save_state("V6", &st).unwrap();
        let (st2, _) = e.load_state("V6").unwrap();
        assert_eq!(st2, st);
    }

    fn trip_frames(e: &mut Engine<FakeSink>, vin: &str, t0: i64) {
        frame(e, vin, t0, json!({"Gear": "ShiftStateP", "Odometer": 1000.0, "Location": {"latitude": 45.48, "longitude": -73.6}, "PackVoltage": 390.0}));
        frame(e, vin, t0 + 600, json!({"Gear": "ShiftStateD", "DestinationName": "Home", "ExpectedEnergyPercentAtTripArrival": 61.0,
            "MilesToArrival": 22.0, "MinutesToArrival": 40.0, "RouteLine": "enc_polyline_1"}));
        for i in 1..25i64 {
            let fi = i as f64;
            frame(e, vin, t0 + 600 + i * 100, json!({"VehicleSpeed": 55.0, "GpsHeading": 200.0, "Odometer": 1000.0 + fi * 0.9,
                "Location": {"latitude": 45.48 + fi * 0.004, "longitude": -73.60 + fi * 0.003}, "ExpectedEnergyPercentAtTripArrival": 61.0 - fi * 0.1}));
        }
    }

    fn props<'a>(e: &'a Engine<FakeSink>, label: &str, status: &str) -> Vec<&'a Map<String, Value>> {
        let needle = format!("MERGE (e:{label} ");
        e.g.calls.iter().filter(|(c, _)| c.contains(&needle)).filter_map(|(_, p)| p["props"].as_object()).filter(|p| p["status"] == status).collect()
    }

    #[test]
    fn outbox_queues_on_neo4j_outage_and_drains_fifo_on_recovery() {
        let t0 = 1_797_048_000;
        let mut healthy = engine();
        trip_frames(&mut healthy, "V8", t0);
        frame(&mut healthy, "V8", t0 + 3200, json!({"Gear": "ShiftStateP"}));

        let mut e = engine();
        let salt = store::meta_get(&healthy.db, vehicle_key::SALT_META_KEY).unwrap().unwrap();
        store::meta_set(&e.db, vehicle_key::SALT_META_KEY, &salt).unwrap();
        e.outbox_backoff_s = 0;
        e.g.fail_with = Some("neo4j transport error: Connection refused".into());
        trip_frames(&mut e, "V8", t0);
        assert!(e.g.calls.is_empty());
        let queued = store::outbox_pending(&e.db).unwrap();
        assert!(queued > 10, "queued={queued}");
        assert_eq!(e.graph_errors, 0, "an outage is not a lost write");
        let (st, _) = e.load_state("V8").unwrap();
        assert!(matches!(st.active, ActiveEpisode::Driving { .. }), "episode state machine kept going");
        e.g.fail_with = None;
        frame(&mut e, "V8", t0 + 3200, json!({"Gear": "ShiftStateP"}));
        assert_eq!(store::outbox_pending(&e.db).unwrap(), 0);
        let a: Vec<&String> = e.g.calls.iter().map(|c| &c.0).collect();
        let b: Vec<&String> = healthy.g.calls.iter().map(|c| &c.0).collect();
        assert_eq!(a, b, "same statements, same order as with Neo4j up");
        assert_eq!(e.g.calls.iter().map(|c| &c.1).collect::<Vec<_>>(), healthy.g.calls.iter().map(|c| &c.1).collect::<Vec<_>>());
    }

    #[test]
    fn writes_queue_behind_a_non_empty_outbox_until_the_retry_is_due() {
        let mut e = engine();
        e.outbox_backoff_s = 3600;
        e.g.fail_with = Some("neo4j error 503: restarting".into());
        frame(&mut e, "V10", 1000, json!({"Gear": "ShiftStateP"}));
        let queued = store::outbox_pending(&e.db).unwrap();
        assert!(queued > 0);
        e.g.fail_with = None;
        frame(&mut e, "V10", 1100, json!({"Gear": "ShiftStateD"}));
        assert!(e.g.calls.is_empty(), "a healthy sink is not written to while older rows wait");
        assert!(store::outbox_pending(&e.db).unwrap() > queued);
    }

    #[test]
    fn graph_reads_are_never_queued() {
        let mut e = engine();
        e.g.fail_with = Some("neo4j transport error: Connection refused".into());
        assert!(e.run_read("MATCH (n) RETURN n", json!({})).is_err());
        assert_eq!(store::outbox_pending(&e.db).unwrap(), 0);
    }

    #[test]
    fn outbox_tick_drains_without_new_frames_and_dead_letters_bad_statements() {
        let mut e = engine();
        e.outbox_backoff_s = 0;
        e.g.fail_with = Some("neo4j error 503: restarting".into());
        frame(&mut e, "V9", 1000, json!({"Gear": "ShiftStateP"}));
        let n = store::outbox_pending(&e.db).unwrap();
        assert!(n > 0);
        e.tick().unwrap();
        let attempts: i64 = e.db.query_row("SELECT attempts FROM outbox ORDER BY id LIMIT 1", [], |r| r.get(0)).unwrap();
        assert_eq!(attempts, 1, "a failed drain counts an attempt on the head only");
        e.g.fail_with = None;
        e.tick().unwrap();
        assert_eq!(store::outbox_pending(&e.db).unwrap(), 0);
        assert_eq!(e.g.calls.len() as i64, n);
        store::outbox_push(&e.db, 1, "BAD CYPHER", "{}", "seed").unwrap();
        e.g.fail_with = Some("neo4j error 400: Neo.ClientError.Statement.SyntaxError".into());
        e.tick().unwrap();
        assert_eq!(store::outbox_pending(&e.db).unwrap(), 0);
        let dead: i64 = e.db.query_row("SELECT count(*) FROM outbox WHERE attempts >= ?", [store::OUTBOX_MAX_ATTEMPTS], |r| r.get(0)).unwrap();
        assert_eq!((dead, e.graph_errors), (1, 1), "kept as a dead letter, counted");
        let before = store::outbox_push(&e.db, 1, "x", "{}", "probe").unwrap();
        e.db.execute("DELETE FROM outbox WHERE id=?", [before]).unwrap();
        frame(&mut e, "V9", 2000, json!({"Gear": "ShiftStateD"}));
        assert_eq!(store::outbox_pending(&e.db).unwrap(), 0);
        assert_eq!(e.graph_errors, 2);
    }

    #[test]
    fn park_session_gate_flags() {
        let mut e = engine();
        let t0 = 1_797_048_000;
        frame(&mut e, "VA", t0, json!({"Gear": "ShiftStateP", "PackVoltage": 391.5, "BatteryHeaterOn": false, "EnergyRemaining": 60.0}));
        frame(&mut e, "VA", t0 + 600, json!({"HvacPower": "HvacPowerStateOff", "DefrostMode": "DefrostModeStateOff"}));
        frame(&mut e, "VA", t0 + 1200, json!({"HvacPower": "HvacPowerStatePrecondition"}));
        frame(&mut e, "VA", t0 + 3600, json!({"PackVoltage": 60.46, "EnergyRemaining": 59.5, "HvacPower": "HvacPowerStateOff"}));
        frame(&mut e, "VA", t0 + 4000, json!({"Gear": "ShiftStateD"}));
        let p = props(&e, "ParkSession", "closed");
        assert_eq!(p.len(), 1);
        let p = p[0];
        assert_eq!((p["contactor_closed_start"].clone(), p["contactor_closed_end"].clone()), (json!(true), json!(false)));
        assert_eq!((p["pack_voltage_start_v"].clone(), p["pack_voltage_end_v"].clone()), (json!(391.5), json!(60.46)));
        assert_eq!(p["heater_seen"], json!(false), "streamed, never on");
        assert_eq!(p["hvac_seen"], json!(true), "HvacPower enum Precondition");
        assert_eq!(p["sentry_seen"], Value::Null, "SentryMode never streamed: unknown, not false");
        let hv: String = e.db.query_row("SELECT txt FROM samples WHERE vin='VA' AND name='HvacPower' AND ts=?", [t0 + 1200], |r| r.get(0)).unwrap();
        assert_eq!(hv, "HvacPowerStatePrecondition", "enum stored as text");
        frame(&mut e, "VA", t0 + 5000, json!({"BatteryHeaterOn": true, "SentryMode": "SentryModeStateArmed", "BMSState": "BMSStateDrive"}));
        frame(&mut e, "VA", t0 + 5100, json!({"Gear": "ShiftStateP"}));
        frame(&mut e, "VA", t0 + 9000, json!({"Gear": "ShiftStateR"}));
        let p = props(&e, "ParkSession", "closed");
        assert_eq!((p[1]["heater_seen"].clone(), p[1]["sentry_seen"].clone()), (json!(true), json!(true)));
        assert_eq!(e.graph_errors, 0);
    }

    #[test]
    fn mid_trip_weather_refreshes_every_10_km_and_trip_gets_nav_props() {
        use std::cell::Cell;
        use std::rc::Rc;
        let mut e = engine();
        let calls = Rc::new(Cell::new(0));
        let inner = std::mem::replace(&mut e.fetch, Box::new(|_, _, _| Err("x".into())));
        let c2 = calls.clone();
        e.fetch = Box::new(move |a, b, t| {
            c2.set(c2.get() + 1);
            inner(a, b, t)
        });
        let t0 = 1_797_048_000;
        trip_frames(&mut e, "VB", t0);
        let links = e.g.matching("MATCH (e:Trip {trip_id: $id}), (w:WeatherObservation").count();
        assert_eq!(links, 1 + 3, "start + 3 mid-trip refreshes");
        let (st, _) = e.load_state("VB").unwrap();
        assert!(st.trip_wx.is_some_and(|w| w.last_t > t0 + 600), "{:?}", st.trip_wx);
        frame(&mut e, "VB", t0 + 3200, json!({"Gear": "ShiftStateP"}));
        let fetched = calls.get();
        let t = props(&e, "Trip", "closed");
        assert_eq!(t.len(), 1);
        let t = t[0];
        assert_eq!(t["weather_obs_count"], json!(2), "{t:?}");
        assert!(t.get("avg_headwind_kmh").is_some());
        assert_eq!(t["destination_name"], json!("Home"));
        assert_eq!(t["planned_arrival_energy_pct"], json!(61.0));
        assert_eq!(t["last_arrival_energy_pct"], json!(58.6));
        assert_eq!(t["planned_distance_km"], json!(35.41));
        assert_eq!(t["planned_duration_min"], json!(40.0));
        assert_eq!(t["route_line"], json!("enc_polyline_1"));
        assert!(fetched <= 6, "close_trip re-uses weather_cache, fetched={fetched}");
        assert!(e.load_state("VB").unwrap().0.trip_wx.is_none());
        assert_eq!(e.graph_errors, 0);
    }

    #[test]
    fn mid_trip_weather_failure_never_breaks_ingestion() {
        let mut e = engine();
        e.fetch = Box::new(|_, _, _| Err("open-meteo 500".into()));
        let t0 = 1_797_048_000;
        trip_frames(&mut e, "VC", t0);
        let (st, _) = e.load_state("VC").unwrap();
        let w = st.trip_wx.unwrap();
        assert!(w.retry_at > 0 && w.last_t == t0 + 600, "{w:?}");
        frame(&mut e, "VC", t0 + 3200, json!({"Gear": "ShiftStateP"}));
        assert_eq!(props(&e, "Trip", "closed").len(), 1);
        assert_eq!(e.graph_errors, 0);
    }

    #[test]
    fn neutral_coast_down_keeps_the_trip_open() {
        let mut e = engine();
        frame(&mut e, "VD", 1000, json!({"Gear": "ShiftStateD", "Odometer": 10.0}));
        frame(&mut e, "VD", 1100, json!({"Gear": "ShiftStateN", "VehicleSpeed": 20.0}));
        let (st, _) = e.load_state("VD").unwrap();
        assert!(matches!(st.active, ActiveEpisode::Driving { .. }));
        frame(&mut e, "VD", 1200, json!({"Gear": "ShiftStateD"}));
        frame(&mut e, "VD", 1300, json!({"Gear": "ShiftStateP", "Odometer": 11.0}));
        assert_eq!(count(&e, "MERGE (e:Trip "), 2, "one open + one close write");
        assert_eq!(props(&e, "Trip", "closed").len(), 1);
        assert_eq!(props(&e, "ParkSession", "open").len(), 1);
    }

    #[test]
    fn recv_ts_is_stamped_on_insert() {
        let mut e = engine();
        let before = now_unix();
        frame(&mut e, "VE", 1000, json!({"Soc": 50.0}));
        let r: i64 = e.db.query_row("SELECT recv_ts FROM samples WHERE vin='VE'", [], |r| r.get(0)).unwrap();
        assert!(r >= before && r <= now_unix() + 1);
    }

    #[test]
    fn duplicate_and_resend_frames_only_touch_sqlite() {
        let mut e = engine();
        assert_eq!(frame(&mut e, "V7", 1000, json!({"Gear": "ShiftStateP"})), 1);
        let n = e.g.calls.len();
        assert_eq!(frame(&mut e, "V7", 1000, json!({"Gear": "ShiftStateP"})), 0);
        assert_eq!(e.g.calls.len(), n);
    }

    fn file_engine(path: &std::path::Path) -> Engine<FakeSink> {
        let db = store::open_db(path).unwrap();
        let mut e = Engine::new(db, FakeSink::default(), true, true);
        e.fetch = Box::new(|_, _, _| Err("offline".into()));
        e
    }

    fn num_of(p: &Map<String, Value>, k: &str) -> f64 {
        p.get(k).and_then(Value::as_f64).unwrap_or(f64::NAN)
    }

    #[test]
    fn dc_fast_charge_keeps_the_tail_and_the_counter_reset() {
        let path = std::env::temp_dir().join(format!("contactor-charge-{}-{}.db", std::process::id(), now_unix()));
        let vin = "SYNTHCHARGE0000001";
        let t0 = 1_700_000_000i64;
        let end = t0 + 2640;
        {
            let mut e = file_engine(&path);
            frame(&mut e, vin, t0 - 120, json!({"Gear": "ShiftStateP", "Soc": 22.6, "RatedRange": 80.0, "NominalFullPackEnergyKwh": 54.0, "ChargeState": "ChargeStateIdle", "PackVoltage": 390.0}));
            frame(&mut e, vin, t0, json!({"DetailedChargeState": "DetailedChargeStateStarting", "FastChargerPresent": true, "FastChargerType": "FastChargerTesla", "BatteryHeaterOn": 1.0, "DCChargingPower": 10.0, "Soc": 22.6, "ChargeState": "ChargeStateClearFaults"}));
            frame(&mut e, vin, t0 + 60, json!({"DetailedChargeState": "DetailedChargeStateCharging", "BatteryHeaterOn": 1.0, "DCChargingPower": 30.0, "DCChargingEnergyIn": 0.22, "Soc": 24.0}));
            frame(&mut e, vin, t0 + 120, json!({"BatteryHeaterOn": 0.0, "DCChargingPower": 120.0, "Soc": 30.0}));
            frame(&mut e, vin, t0 + 600, json!({"DCChargingPower": 100.0, "DCChargingEnergyIn": 10.0, "Soc": 40.0, "ChargeState": "ChargeStateIdle"}));
            frame(&mut e, vin, t0 + 1000, json!({"ChargeState": "ChargeStateClearFaults"}));
            frame(&mut e, vin, t0 + 1200, json!({"DCChargingPower": 80.0, "DCChargingEnergyIn": 22.0, "Soc": 55.0}));
            frame(&mut e, vin, t0 + 1500, json!({"ChargeState": "ChargeStateIdle"}));
            frame(&mut e, vin, t0 + 1800, json!({"DCChargingPower": 60.0, "DCChargingEnergyIn": 34.0, "Soc": 70.0}));
            frame(&mut e, vin, t0 + 2100, json!({"DCChargingPower": 50.0, "DCChargingEnergyIn": 40.0, "Soc": 85.0}));
            frame(&mut e, vin, t0 + 2200, json!({"DCChargingPower": 40.0, "Soc": 92.0}));
            frame(&mut e, vin, t0 + 2280, json!({"DCChargingPower": 20.0, "Soc": 98.6}));
            frame(&mut e, vin, end, json!({"DetailedChargeState": "DetailedChargeStateComplete", "DCChargingPower": 0.0, "Soc": 100.0, "RatedRange": 280.0}));
            assert_eq!(e.graph_errors, 0);
            let ch = props(&e, "ChargeSession", "closed");
            assert_eq!(ch.len(), 1);
            let c = ch[0];
            assert_eq!(c["end_state"], "Complete");
            assert_eq!(c["charger_kind"], "DC");
            assert_eq!(c["fast_charger_type"], "FastChargerTesla");
            assert_eq!(num_of(c, "duration_min"), 44.0);
            assert_eq!(num_of(c, "start_soc"), 22.6);
            assert_eq!(num_of(c, "end_soc"), 100.0);
            assert!((num_of(c, "energy_added_kwh") - 42.917).abs() < 0.01, "{}", c["energy_added_kwh"]);
            assert_eq!(c["energy_source"], "calculated");
            assert_eq!(num_of(c, "peak_kw"), 120.0);
            assert!((num_of(c, "avg_kw") - 68.75).abs() < 0.01, "{}", c["avg_kw"]);
            assert!((num_of(c, "rated_range_added_km") - 321.9).abs() < 0.05, "{}", c["rated_range_added_km"]);
            let from_soc = (100.0 - 22.6) / 100.0 * 54.0;
            assert!((num_of(c, "energy_added_kwh") - from_soc).abs() < 1.5);
            let ended = e.g.calls.iter().rev().find(|(q, p)| q.contains("MERGE (e:ChargeSession ") && p["props"]["status"] == "closed").unwrap().1["ended"].as_str().unwrap();
            assert_eq!(ended, iso(end));
        }
        let salt = std::env::temp_dir().join(format!("contactor-charge-salt-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&salt);
        let live = crate::dash::live::LiveSource::new(&path, Some(vin.into()), None, crate::dash::live::Clock::new(Some(end + 120)), &salt);
        let snap = live.snapshot().unwrap();
        let sessions = snap["charge_sessions"]["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        let s = &sessions[0];
        assert_eq!(s["ended_ts"], end);
        assert_eq!(s["end_soc"], 100.0);
        assert_eq!(s["start_soc"], 22.6);
        assert_eq!(s["fast_charger_type"], "FastChargerTesla");
        assert_eq!(s["energy_source"], "calculated");
        assert!((s["energy_added_kwh"].as_f64().unwrap() - 42.917).abs() < 0.01);
        assert!((s["avg_kw_raw"].as_f64().unwrap() - 68.75).abs() < 0.01);
        assert!((s["avg_kw_clean"].as_f64().unwrap() - 69.76).abs() < 0.02, "{}", s["avg_kw_clean"]);
        assert!(s["avg_kw_raw"] != s["avg_kw_clean"]);
        assert_eq!(s["duration_min"], 44.0);
        let from_soc = (100.0 - 22.6) / 100.0 * 54.0;
        assert!((s["energy_added_kwh"].as_f64().unwrap() - from_soc).abs() < 1.5);
        assert!(!snap.to_string().contains(vin));
        let drives = live.drives(None).unwrap().unwrap();
        let list = drives["drives"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["kind"], "charge");
        assert_eq!(list[0]["charger_kind"], "DC");
        assert_eq!(list[0]["end_soc"], 100.0);
        assert!(list[0]["summary"].as_str().unwrap().contains("Tesla"));
        assert!(list[0]["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap_or("").contains("battery-heater")));
        let one = live.drives(Some(list[0]["id"].as_str().unwrap())).unwrap().unwrap();
        assert_eq!(one["kind"], "charge");
        assert!(one["samples"].as_array().unwrap().is_empty());
        drop(live);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
        let _ = std::fs::remove_dir_all(&salt);
    }

    #[test]
    fn charge_state_alone_does_not_open_and_power_does() {
        let mut e = engine();
        let vin = "SYNTHCHARGE0000002";
        frame(&mut e, vin, 1_000, json!({"Gear": "ShiftStateP", "Soc": 40.0}));
        frame(&mut e, vin, 1_100, json!({"ChargeState": "ChargeStateCharging"}));
        frame(&mut e, vin, 1_150, json!({"ChargeState": "ChargeStateIdle"}));
        assert!(props(&e, "ChargeSession", "open").is_empty());
        frame(&mut e, vin, 1_200, json!({"DCChargingPower": 40.0, "Soc": 41.0}));
        assert_eq!(props(&e, "ChargeSession", "open").len(), 1);
        frame(&mut e, vin, 1_500, json!({"DetailedChargeState": "DetailedChargeStateNoPower", "Soc": 44.0, "DCChargingEnergyIn": 1.5}));
        let closed = props(&e, "ChargeSession", "closed");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0]["end_state"], "NoPower");
        assert_eq!(num_of(closed[0], "duration_min"), 5.0);
        assert_eq!(closed[0]["energy_source"], "reported");
        assert_eq!(num_of(closed[0], "energy_added_kwh"), 1.5);
        assert_eq!(num_of(closed[0], "end_soc"), 44.0);
    }
}
