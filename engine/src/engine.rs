use crate::canonical_json::dumps;
use crate::dash::util::json_truthy;
use crate::domain::*;
use crate::store::{self, Val};
use crate::vehicle_key;
use crate::weather::{self, wx_key};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use time::OffsetDateTime;

type SampleRow = (String, i64, String, Option<f64>, Option<String>, Option<f64>, Option<f64>, i64);

pub const MI: f64 = 1.609344;
pub const SYN: &str = "synthetic-";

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

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VehicleState {
    pub gear: Option<String>,
    pub active: ActiveEpisode,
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
            Ok(Some(Record { kind, vin: vin.or_else(|| nonempty_str(data.get("Vin"))), ts, sigs, resend: json_truthy(data.get("IsResend")) }))
        }
        other => {
            let mut sigs = Map::new();
            sigs.insert("_list".into(), other.cloned().unwrap_or(Value::Null));
            Ok(Some(Record { kind, vin, ts: now, sigs, resend: false }))
        }
    }
}

pub struct Engine {
    pub db: Connection,
    pub syn: bool,
    pub offline: bool,
    pub fetch: WxFetch,
    salt: Option<String>,
}

impl Engine {
    pub fn new(db: Connection, syn: bool, offline: bool) -> Self {
        Self {
            db,
            syn,
            offline,
            fetch: Box::new(|la, lo, ts| weather::fetch_weather(la, lo, ts, now_unix())),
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

    fn val(&self, vin: &str, name: &str, t: i64) -> R<Option<Val>> {
        store::val_at(&self.db, vin, name, t).s()
    }

    fn num(&self, vin: &str, name: &str, t: i64) -> R<Option<f64>> {
        Ok(self.val(vin, name, t)?.and_then(|v| v.num()))
    }

    fn odo_km(&self, vin: &str, t: i64) -> R<Option<f64>> {
        Ok(self.num(vin, "Odometer", t)?.map(|m| m * MI))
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
        let done = store::finish(&self.db, "contactor_record", out.is_ok()).s();
        let out = out?;
        done?;
        Ok(out)
    }

    fn handle_in_tx(&mut self, vin: &str, ts: i64, sigs: &Map<String, Value>, resend: bool) -> R<bool> {
        let new = store::store(&self.db, vin, ts, sigs, resend, now_unix()).s()?;
        if new.is_empty() || resend {
            return Ok(!new.is_empty());
        }
        let (mut st, before) = self.load_state_body(vin)?;
        if let Some(loc) = new.get("Location").and_then(loc_of) {
            st.loc = Some(loc);
        }
        self.process(vin, ts, &new, &mut st)?;
        self.save_state_if_changed(vin, &st, before.as_deref())?;
        Ok(true)
    }

    fn process(&mut self, vin: &str, ts: i64, sigs: &Map<String, Value>, st: &mut VehicleState) -> R<()> {
        if let Some(g) = sigs.get("Gear") {
            let raw = value_str(g);
            let g = norm_enum(&raw, "ShiftState");
            if let Some(gear) = Gear::parse(g) {
                let key = self.vehicle_key(vin)?;
                let at = At { vehicle_key: &key, ts };
                st.gear = Some(g.to_string());
                self.step(vin, ts, st, Event::Gear(gear), &at)?;
            }
        }
        let detailed = sigs.get("DetailedChargeState").map(|cs| {
            let raw = value_str(cs);
            norm_enum(&raw, "DetailedChargeState").to_string()
        });
        let closed = detailed.as_deref().is_some_and(crate::charge::detailed_charge_close);
        if let Some(s) = detailed {
            st.charge_state = Some(s.clone());
            let ev = ChargeEvent::parse(&s);
            let key = self.vehicle_key(vin)?;
            let at = At { vehicle_key: &key, ts };
            self.step(vin, ts, st, Event::Charge(ev), &at)?;
            if ev == ChargeEvent::Charging && st.active.episode(EpisodeKind::Charge).is_some() {
                st.last_charging_ts = Some(ts);
            }
        }
        if !closed && crate::charge::frame_power_open(sigs) {
            let key = self.vehicle_key(vin)?;
            let at = At { vehicle_key: &key, ts };
            self.step(vin, ts, st, Event::Charge(ChargeEvent::Charging), &at)?;
            if st.active.episode(EpisodeKind::Charge).is_some() {
                st.last_charging_ts = Some(ts);
            }
        }
        self.backfill_context(vin, ts, st)?;
        if sigs.contains_key("Location") {
            self.refresh_trip_weather(vin, ts, st)?;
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

    fn series_nums(&self, vin: &str, name: &str, t0: i64, t1: i64) -> R<Vec<(i64, f64)>> {
        let rows = store::series(&self.db, vin, name, t0, t1).s()?;
        Ok(rows.into_iter().filter_map(|r| r.num.map(|n| (r.ts, n))).collect())
    }

    fn record_charge_close(&self, vin: &str, charge_id: &str, start_ts: i64, end_ts: i64) -> R<()> {
        let dc = self.series_nums(vin, "DCChargingPower", start_ts, end_ts)?;
        let ac = self.series_nums(vin, "ACChargingPower", start_ts, end_ts)?;
        let (power, counter_name) = if dc.iter().any(|(_, kw)| *kw > 0.0) {
            (dc, "DCChargingEnergyIn")
        } else {
            (ac, "ACChargingEnergyIn")
        };
        let counter = self.series_nums(vin, counter_name, start_ts, end_ts)?;
        let energy = crate::charge::session_energy(&counter, &power, end_ts);
        let body = json!({
            "charge_id": charge_id,
            "start_ts": start_ts,
            "end_ts": end_ts,
            "energy_added_kwh": energy.kwh,
            "energy_source": energy.source,
        });
        self.db.execute("INSERT INTO events(vin,ts,kind,body) VALUES (?,?,?,?)", params![vin, end_ts, "charge_close", dumps(&body)]).s()?;
        Ok(())
    }

    fn apply(&mut self, vin: &str, ts: i64, st: &mut VehicleState, fx: Effect) -> R<()> {
        match fx {
            Effect::OpenTrip => {
                st.trip_wx = Some(TripWx { last_t: ts, last_odo_km: self.odo_km(vin, ts)?, retry_at: 0 });
                Ok(())
            }
            Effect::CloseTrip => {
                st.trip_wx = None;
                Ok(())
            }
            Effect::CloseCharge { charge_id, start_ts, end_ts } => self.record_charge_close(vin, &charge_id, start_ts, end_ts),
            Effect::BindContext(kind) => self.bind_context(kind, ts, st),
            Effect::Ignored { reason } => {
                log(&format!("ignored at {}: {reason}", iso(ts)));
                Ok(())
            }
        }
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
                    return Err("offline mode".into());
                }
                let mut w = (self.fetch)(loc.0, loc.1, ts)?;
                let oid = format!("{}{}", self.pfx(), w.get("obs_id").and_then(Value::as_str).unwrap_or(""));
                w.insert("obs_id".into(), Value::String(oid));
                self.db.execute("INSERT OR REPLACE INTO weather_cache VALUES (?,?)", params![key, dumps(&Value::Object(w.clone()))]).s()?;
                w
            }
        };
        Ok(w)
    }

    fn bind_context(&mut self, kind: EpisodeKind, ts: i64, st: &mut VehicleState) -> R<()> {
        let Some(loc) = st.loc else { return Ok(()) };
        let pfx = self.pfx();
        let Some(ep) = st.active.episode_mut(kind) else { return Ok(()) };
        let (next, fetch) = ep.ctx.clone().advance(Some(loc), ts, pfx);
        ep.ctx = next;
        if !fetch {
            return Ok(());
        }
        let start = ep.start;
        if let Some(w) = self.weather(loc, start) {
            let oid = w.get("obs_id").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(ep) = st.active.episode_mut(kind) {
                ep.ctx = std::mem::take(&mut ep.ctx).weather_bound(&oid);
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
        if let ActiveEpisode::Parked { charge: Some(c), .. } = &mut st.active {
            c.during = true;
        }
        Ok(())
    }

    fn refresh_trip_weather(&mut self, vin: &str, ts: i64, st: &mut VehicleState) -> R<()> {
        let (ActiveEpisode::Driving { trip }, Some(loc)) = (&st.active, st.loc) else { return Ok(()) };
        let t0 = trip.start;
        let w = match st.trip_wx {
            Some(w) => w,
            None => TripWx { last_t: t0, last_odo_km: self.odo_km(vin, t0)?, retry_at: 0 },
        };
        let odo = self.odo_km(vin, ts)?;
        st.trip_wx = Some(w);
        if ts < w.retry_at || !trip_wx_due(w.last_t, w.last_odo_km, ts, odo) {
            return Ok(());
        }
        if self.weather(loc, ts).is_some() {
            st.trip_wx = Some(TripWx { last_t: ts, last_odo_km: odo.or(w.last_odo_km), retry_at: 0 });
        } else {
            st.trip_wx = Some(TripWx { retry_at: ts + WX_RETRY_S, ..w });
        }
        Ok(())
    }

    pub fn load_state(&self, vin: &str) -> R<VehicleState> {
        self.load_state_body(vin).map(|(st, _)| st)
    }

    fn load_state_body(&self, vin: &str) -> R<(VehicleState, Option<String>)> {
        let body: Option<String> = self.db.prepare_cached("SELECT body FROM state WHERE vin=?").s()?.query_row([vin], |r| r.get(0)).optional().s()?;
        let Some(body) = body else { return Ok((VehicleState::default(), None)) };
        let st = state_from_json(&serde_json::from_str(&body).s()?);
        Ok((st, Some(body)))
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
        let done = store::finish(&self.db, "contactor_replay", out.is_ok()).s();
        let out = out?;
        done?;
        Ok(out)
    }
}

fn state_from_json(v: &Value) -> VehicleState {
    let trip = load_episode(&v["trip"]);
    let park = load_episode(&v["park"]);
    let charge = load_episode(&v["charge"]);
    let active = match (trip, park, charge) {
        (Some(trip), _, _) => ActiveEpisode::Driving { trip },
        (None, Some(park), charge) => ActiveEpisode::Parked { park, charge },
        (None, None, _) => ActiveEpisode::None,
    };
    let i = |x: &Value| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64));
    let loc = match (v["loc"].get(0).and_then(Value::as_f64), v["loc"].get(1).and_then(Value::as_f64)) {
        (Some(a), Some(b)) => Some((a, b)),
        _ => None,
    };
    VehicleState {
        gear: v["gear"].as_str().map(String::from),
        active,
        loc,
        charge_state: v["charge_state"].as_str().map(String::from),
        last_charging_ts: i(&v["last_charging_ts"]),
        trip_wx: v["trip_wx"]["last_t"].as_i64().map(|last_t| TripWx {
            last_t,
            last_odo_km: v["trip_wx"]["last_odo_km"].as_f64(),
            retry_at: v["trip_wx"]["retry_at"].as_i64().unwrap_or(0),
        }),
    }
}

fn load_episode(v: &Value) -> Option<Episode> {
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
        ContextBinding::default()
    };
    Some(Episode { id, start, ctx, during: v["during"].as_bool().unwrap_or(false) })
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

impl Engine {
    fn flush_states(&self, states: &[(String, Value)]) -> R<()> {
        for (vin, v) in states {
            self.db.execute("INSERT OR REPLACE INTO state(vin,body) VALUES (?,?)", params![vin, dumps(v)]).s()?;
        }
        Ok(())
    }

    fn replay_db_in_tx(&mut self) -> R<usize> {
        self.db.execute("DELETE FROM state", []).s()?;
        let rows: Vec<SampleRow> = {
            let mut q = self.db.prepare("SELECT vin, ts, name, num, txt, lat, lon, COALESCE(resend, 0) FROM samples ORDER BY ts, vin").s()?;
            let it = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?))).s()?;
            it.collect::<Result<_, _>>().s()?
        };
        let mut n = 0;
        let mut i = 0;
        let mut states: Vec<(String, Value)> = Vec::new();
        while i < rows.len() {
            let (vin, ts) = (rows[i].0.clone(), rows[i].1);
            let mut sigs = Map::new();
            while i < rows.len() && rows[i].0 == vin && rows[i].1 == ts {
                let (_, _, name, num, txt, lat, lon, resend) = &rows[i];
                i += 1;
                if *resend != 0 {
                    continue;
                }
                let v = match (lat, txt, num) {
                    (Some(a), _, _) => json!({"latitude": a, "longitude": lon}),
                    (None, Some(t), _) => json!(t),
                    (None, None, Some(x)) => json!(x),
                    _ => Value::Null,
                };
                sigs.insert(name.clone(), v);
            }
            if sigs.is_empty() {
                continue;
            }
            let saved = states.iter().position(|(v, _)| *v == vin);
            let mut st = match saved {
                Some(k) => state_from_json(&states[k].1),
                None => VehicleState::default(),
            };
            if let Some(loc) = sigs.get("Location").and_then(loc_of) {
                st.loc = Some(loc);
            }
            self.process(&vin, ts, &sigs, &mut st)?;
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

    fn engine() -> Engine {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(store::SCHEMA_SQL).unwrap();
        let mut e = Engine::new(db, false, false);
        e.fetch = Box::new(|lat, lon, ts| {
            let (la, lo, hour) = wx_key(lat, lon, ts);
            let row = json!({"time": &iso(hour)[..16], "temperature_2m": 1.0, "apparent_temperature": -1.0, "relative_humidity_2m": 80.0,
                "dew_point_2m": -2.0, "surface_pressure": 1000.0, "wind_speed_10m": 10.0, "wind_direction_10m": 90.0, "wind_gusts_10m": 15.0,
                "precipitation": 0.0, "rain": 0.0, "snowfall": 0.0, "weather_code": 3});
            Ok(weather::normalize_weather(row.as_object().unwrap(), la, lo, json!(100.0), "test-stub"))
        });
        e
    }

    fn frame(e: &mut Engine, vin: &str, t: i64, sig: Value) -> u32 {
        frame_resend(e, vin, t, sig, false)
    }

    fn frame_resend(e: &mut Engine, vin: &str, t: i64, sig: Value, resend: bool) -> u32 {
        let mut d = obj(sig);
        d.insert("Vin".into(), json!(vin));
        d.insert("CreatedAt".into(), json!(iso(t).replace("+00:00", "Z")));
        d.insert("IsResend".into(), json!(resend));
        let line = json!({"data": d, "metadata": {"txtype": "V", "vin": vin}, "msg": "record_payload", "vin": vin});
        e.feed(&line.to_string()).unwrap()
    }

    fn body(e: &Engine, vin: &str) -> Value {
        let s: String = e.db.query_row("SELECT body FROM state WHERE vin=?", [vin], |r| r.get(0)).unwrap();
        serde_json::from_str(&s).unwrap()
    }

    fn wx_rows(e: &Engine) -> i64 {
        e.db.query_row("SELECT count(*) FROM weather_cache", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn replay_db_state_cache_matches_the_per_timestamp_sqlite_round_trip() {
        let mut e = engine();
        for (k, vin) in ["VA", "VB"].into_iter().enumerate() {
            for l in crate::selftest::synth_lines(vin, 1_765_000_000 + k as i64 * 977) {
                e.feed(&l).unwrap();
            }
        }
        let state_rows = |e: &Engine| -> Vec<(String, String)> {
            e.db.prepare("SELECT vin, body FROM state ORDER BY rowid").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        assert!(e.replay_db().unwrap() > 50);
        let got_state = state_rows(&e);
        e.db.execute("DELETE FROM state", []).unwrap();
        let rows: Vec<SampleRow> = e
            .db
            .prepare("SELECT vin, ts, name, num, txt, lat, lon, COALESCE(resend, 0) FROM samples ORDER BY ts, vin")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut i = 0;
        while i < rows.len() {
            let (vin, ts) = (rows[i].0.clone(), rows[i].1);
            let mut sigs = Map::new();
            while i < rows.len() && rows[i].0 == vin && rows[i].1 == ts {
                let (_, _, name, num, txt, lat, lon, resend) = &rows[i];
                i += 1;
                if *resend != 0 {
                    continue;
                }
                let v = match (lat, txt, num) {
                    (Some(a), _, _) => json!({"latitude": a, "longitude": lon}),
                    (None, Some(t), _) => json!(t),
                    (None, None, Some(x)) => json!(x),
                    _ => Value::Null,
                };
                sigs.insert(name.clone(), v);
            }
            if sigs.is_empty() {
                continue;
            }
            let mut st = e.load_state(&vin).unwrap();
            if let Some(loc) = sigs.get("Location").and_then(loc_of) {
                st.loc = Some(loc);
            }
            e.process(&vin, ts, &sigs, &mut st).unwrap();
            e.save_state(&vin, &st).unwrap();
        }
        assert_eq!(got_state, state_rows(&e));
        assert_eq!(got_state.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(), vec!["VA", "VB"]);
    }

    #[test]
    fn deferred_context_binds_place_and_weather_once() {
        let mut e = engine();
        let t0 = 1_797_048_000;
        frame(&mut e, "V2", t0, json!({"Gear": "ShiftStateP", "Soc": 70.0}));
        frame(&mut e, "V2", t0 + 60, json!({"DetailedChargeState": "DetailedChargeStateCharging"}));
        let st = e.load_state("V2").unwrap();
        assert!(st.active.episode(EpisodeKind::Charge).is_some_and(|c| c.during));
        assert_eq!(wx_rows(&e), 0, "no GPS yet: weather stays uncached");
        frame(&mut e, "V2", t0 + 120, json!({"Location": {"latitude": 12.5, "longitude": 34.6}}));
        frame(&mut e, "V2", t0 + 180, json!({"Location": {"latitude": 12.5, "longitude": 34.6}, "Soc": 70.5}));
        let st = e.load_state("V2").unwrap();
        assert!(st.active.episode(EpisodeKind::Park).unwrap().ctx.is_bound());
        assert!(st.active.episode(EpisodeKind::Charge).unwrap().ctx.is_bound());
        assert_eq!(wx_rows(&e), 1, "one observation cached for the shared hour");
        frame(&mut e, "V2", t0 + 600, json!({"Gear": "ShiftStateD"}));
        let st = e.load_state("V2").unwrap();
        assert!(matches!(&st.active, ActiveEpisode::Driving { trip } if trip.ctx.is_bound()));
    }

    #[test]
    fn weather_failure_retries_after_300s_only() {
        let mut e = engine();
        e.offline = true;
        let t0 = 1_797_048_000;
        frame(&mut e, "V3", t0, json!({"Gear": "ShiftStateP", "Location": {"latitude": 12.5, "longitude": 34.6}}));
        frame(&mut e, "V3", t0 + 100, json!({"Soc": 1.0}));
        let st = e.load_state("V3").unwrap();
        assert_eq!(st.active.episode(EpisodeKind::Park).unwrap().ctx, ContextBinding::Pending { place: Some("loc-12.500_34.600".into()), wx_retry_at: t0 + 300 });
        e.offline = false;
        frame(&mut e, "V3", t0 + 200, json!({"Soc": 2.0}));
        assert_eq!(wx_rows(&e), 0);
        frame(&mut e, "V3", t0 + 300, json!({"Soc": 3.0}));
        assert_eq!(wx_rows(&e), 1);
        let st = e.load_state("V3").unwrap();
        assert!(st.active.episode(EpisodeKind::Park).unwrap().ctx.is_bound());
    }

    #[test]
    fn cold_start_charge_never_orphans_and_driving_charge_is_ignored() {
        let mut e = engine();
        frame(&mut e, "V4", 1000, json!({"DetailedChargeState": "DetailedChargeStateCharging"}));
        let b = body(&e, "V4");
        assert!(b["park"].is_object());
        assert!(b["charge"].is_object());
        frame(&mut e, "V4", 2000, json!({"Gear": "ShiftStateD"}));
        let before = body(&e, "V4");
        frame(&mut e, "V4", 2100, json!({"DetailedChargeState": "DetailedChargeStateCharging"}));
        let st = e.load_state("V4").unwrap();
        assert!(matches!(st.active, ActiveEpisode::Driving { .. }));
        assert_eq!(body(&e, "V4")["charge"], before["charge"]);
    }

    #[test]
    fn open_contactor_voltage_stays_in_sqlite() {
        let mut e = engine();
        frame(&mut e, "V5", 100_000, json!({"PackVoltage": 359.59, "NominalFullPackEnergyKwh": 62.78}));
        frame(&mut e, "V5", 100_000 + 6 * 3600, json!({"PackVoltage": 60.46, "NominalFullPackEnergyKwh": 62.78}));
        let raw: f64 = e.db.query_row("SELECT num FROM samples WHERE vin='V5' AND name='PackVoltage' AND ts=?", [100_000 + 6 * 3600], |r| r.get(0)).unwrap();
        assert_eq!(raw, 60.46);
        assert_eq!(PackVoltageReading::classify(raw).snapshot_voltage(), None);
    }

    #[test]
    fn legacy_state_ignores_unknown_keys_and_drops_them_on_save() {
        let e = engine();
        let legacy = r#"{"gear": "P", "trip": null, "park": {"id": "park-V6-2025-12-13T04:10:43+00:00", "start": 1765599043}, "charge": null, "prev": {"label": "ParkSession", "idkey": "park_id", "id": "park-V6-2025-12-13T04:10:43+00:00"}, "last_snapshot": 1765599043, "loc": [12.5, 34.6], "charge_state": "Disconnected", "extra": true}"#;
        e.db.execute("INSERT INTO state VALUES ('V6', ?)", [legacy]).unwrap();
        let st = e.load_state("V6").unwrap();
        assert!(matches!(st.active.episode(EpisodeKind::Park).unwrap().ctx, ContextBinding::Pending { place: None, .. }));
        assert_eq!(st.gear.as_deref(), Some("P"));
        assert_eq!(st.loc, Some((12.5, 34.6)));
        assert_eq!(st.charge_state.as_deref(), Some("Disconnected"));
        e.save_state("V6", &st).unwrap();
        let saved = body(&e, "V6");
        assert!(saved.get("prev").is_none());
        assert!(saved.get("last_snapshot").is_none());
        assert!(saved.get("extra").is_none());
        assert_eq!(saved["loc"], json!([12.5, 34.6]));
        let st2 = e.load_state("V6").unwrap();
        assert_eq!(st2, st);
        let both = r#"{"gear":"D","trip":{"id":"trip-V6-2025-12-13T04:10:43+00:00","start":1765599043},"park":{"id":"park-old","start":1},"charge":{"id":"charge-old","start":1,"during":true},"prev":{"label":"Trip"},"last_snapshot":1}"#;
        e.db.execute("INSERT OR REPLACE INTO state VALUES ('V6', ?)", [both]).unwrap();
        let st = e.load_state("V6").unwrap();
        assert!(matches!(st.active, ActiveEpisode::Driving { .. }));
        assert!(st.active.episode(EpisodeKind::Park).is_none());
        assert!(st.active.episode(EpisodeKind::Charge).is_none());
        let orphan = r#"{"charge":{"id":"charge-only","start":1},"prev":null,"last_snapshot":0}"#;
        e.db.execute("INSERT OR REPLACE INTO state VALUES ('V6', ?)", [orphan]).unwrap();
        let st = e.load_state("V6").unwrap();
        assert!(matches!(st.active, ActiveEpisode::None));
    }

    #[test]
    fn a_failed_record_rolls_the_savepoint_back() {
        let mut e = engine();
        e.db.execute_batch("CREATE TEMP TRIGGER boom BEFORE INSERT ON state BEGIN SELECT RAISE(ABORT, 'boom'); END;").unwrap();
        let mut d = Map::new();
        d.insert("Vin".into(), json!("V8"));
        d.insert("CreatedAt".into(), json!("2025-12-13T04:10:43Z"));
        d.insert("IsResend".into(), json!(false));
        d.insert("Gear".into(), json!("ShiftStateP"));
        d.insert("Soc".into(), json!(50.0));
        let line = json!({"data": d, "metadata": {"txtype": "V", "vin": "V8"}, "msg": "record_payload", "vin": "V8"});
        let err = e.feed(&line.to_string()).unwrap_err();
        assert!(err.contains("boom"), "{err}");
        let n: i64 = e.db.query_row("SELECT count(*) FROM samples", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
        assert!(e.db.is_autocommit());
        e.db.execute_batch("DROP TRIGGER boom").unwrap();
        assert_eq!(frame(&mut e, "V8", 1_797_048_000, json!({"Gear": "ShiftStateP", "Soc": 50.0})), 1);
        let n: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE vin='V8'", [], |r| r.get(0)).unwrap();
        assert!(n > 0);
    }

    #[test]
    fn mid_trip_weather_refreshes_and_a_failure_does_not_drop_the_sample() {
        let mut e = engine();
        let t0 = 1_797_048_000;
        frame(&mut e, "VB", t0, json!({"Gear": "ShiftStateP", "Odometer": 1000.0, "Location": {"latitude": 12.5, "longitude": 34.6}}));
        frame(&mut e, "VB", t0 + 600, json!({"Gear": "ShiftStateD", "DestinationName": "Home", "Odometer": 1000.0, "Location": {"latitude": 12.5, "longitude": 34.6}}));
        let cached = wx_rows(&e);
        frame(&mut e, "VB", t0 + 600 + 100, json!({"VehicleSpeed": 55.0, "Odometer": 1010.0, "Location": {"latitude": 12.6, "longitude": 34.7}}));
        let st = e.load_state("VB").unwrap();
        assert!(st.trip_wx.is_some_and(|w| w.last_t > t0 + 600), "{:?}", st.trip_wx);
        assert!(wx_rows(&e) >= cached);
        e.fetch = Box::new(|_, _, _| Err("open-meteo 500".into()));
        frame(&mut e, "VB", t0 + 600 + 200, json!({"Odometer": 1020.0, "Location": {"latitude": 12.7, "longitude": 34.8}}));
        let st = e.load_state("VB").unwrap();
        assert!(st.trip_wx.unwrap().retry_at > 0);
        let name: String = e.db.query_row("SELECT txt FROM samples WHERE vin='VB' AND name='DestinationName'", [], |r| r.get(0)).unwrap();
        assert_eq!(name, "Home");
    }

    #[test]
    fn neutral_coast_down_keeps_the_trip_open() {
        let mut e = engine();
        frame(&mut e, "VD", 1000, json!({"Gear": "ShiftStateD", "Odometer": 10.0}));
        frame(&mut e, "VD", 1100, json!({"Gear": "ShiftStateN", "VehicleSpeed": 20.0}));
        let st = e.load_state("VD").unwrap();
        assert!(matches!(st.active, ActiveEpisode::Driving { .. }));
        frame(&mut e, "VD", 1200, json!({"Gear": "ShiftStateD"}));
        frame(&mut e, "VD", 1300, json!({"Gear": "ShiftStateP", "Odometer": 11.0}));
        let st = e.load_state("VD").unwrap();
        assert!(matches!(st.active, ActiveEpisode::Parked { .. }));
        assert!(body(&e, "VD")["trip"].is_null());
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
    fn resend_stays_in_sqlite_and_replay_does_not_apply_it() {
        let mut e = engine();
        let t0 = 1_797_048_000;
        assert_eq!(frame_resend(&mut e, "VR", t0, json!({"Gear": "ShiftStateP", "Location": {"latitude": 12.5, "longitude": 34.6}}), true), 1);
        let parked: i64 = e.db.query_row("SELECT count(*) FROM state WHERE vin='VR'", [], |r| r.get(0)).unwrap();
        assert_eq!(parked, 0);
        let stored: i64 = e.db.query_row("SELECT resend FROM samples WHERE vin='VR' AND name='Gear'", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 1);
        assert_eq!(frame(&mut e, "VR", t0 + 10, json!({"Gear": "ShiftStateP"})), 1);
        let before = body(&e, "VR");
        assert!(before["park"].is_object());
        assert!(before["trip"].is_null());
        assert_eq!(frame_resend(&mut e, "VR", t0 + 20, json!({"Gear": "ShiftStateD", "Odometer": 10.0}), true), 1);
        assert_eq!(body(&e, "VR"), before);
        assert_eq!(frame(&mut e, "VR", t0 + 30, json!({"Soc": 40.0})), 1);
        e.replay_db().unwrap();
        assert_eq!(body(&e, "VR"), before);
        let soc: f64 = e.db.query_row("SELECT num FROM samples WHERE vin='VR' AND name='Soc'", [], |r| r.get(0)).unwrap();
        assert_eq!(soc, 40.0);
        let drive: i64 = e.db.query_row("SELECT count(*) FROM samples WHERE vin='VR' AND name='Gear' AND txt='ShiftStateD'", [], |r| r.get(0)).unwrap();
        assert_eq!(drive, 1);
    }

    #[test]
    fn numeric_isresend_follows_the_finite_nonzero_rule() {
        let now = 1_797_048_000;
        let line = |flag: Value| json!({"data": {"Vin": "VR", "CreatedAt": now, "IsResend": flag, "Soc": 1.0}, "metadata": {"txtype": "V"}, "msg": "record_payload"}).to_string();
        let resend = |flag: Value| parse_line(&line(flag), now).unwrap().unwrap().resend;
        assert!(!resend(json!(0)));
        assert!(!resend(json!(0.0)));
        assert!(!resend(json!(false)));
        assert!(resend(json!(1)));
        assert!(resend(json!(-2.5)));
        assert!(resend(json!(true)));
    }

    #[test]
    fn a_failed_replay_restores_the_saved_episode() {
        let mut e = engine();
        frame(&mut e, "VF", 1_797_048_000, json!({"Gear": "ShiftStateP", "Soc": 50.0}));
        let before = body(&e, "VF");
        e.salt = None;
        e.db.execute("DELETE FROM meta", []).unwrap();
        e.db.execute_batch("CREATE TEMP TRIGGER boom BEFORE INSERT ON meta BEGIN SELECT RAISE(ABORT, 'boom'); END;").unwrap();
        let err = e.replay_db().unwrap_err();
        assert!(err.contains("boom"), "{err}");
        assert!(e.db.is_autocommit());
        assert_eq!(body(&e, "VF"), before);
    }

    #[test]
    fn duplicate_and_resend_frames_only_touch_sqlite() {
        let mut e = engine();
        assert_eq!(frame(&mut e, "V7", 1000, json!({"Gear": "ShiftStateP"})), 1);
        let n: i64 = e.db.query_row("SELECT count(*) FROM samples", [], |r| r.get(0)).unwrap();
        assert_eq!(frame(&mut e, "V7", 1000, json!({"Gear": "ShiftStateP"})), 0);
        let n2: i64 = e.db.query_row("SELECT count(*) FROM samples", [], |r| r.get(0)).unwrap();
        assert_eq!(n, n2);
    }

    #[test]
    fn breakaway_records_a_charge_close_event() {
        let path = std::env::temp_dir().join(format!("contactor-breakaway-{}-{}.db", std::process::id(), now_unix()));
        let vin = "SYNTHBREAK";
        let t0 = 1_700_100_000i64;
        let drive = t0 + 180;
        {
            let mut e = Engine::new(store::open_db(&path).unwrap(), true, true);
            e.fetch = Box::new(|_, _, _| Err("offline".into()));
            frame(&mut e, vin, t0, json!({"Gear": "ShiftStateP", "Soc": 40.0, "PackVoltage": 390.0}));
            frame(&mut e, vin, t0 + 60, json!({"DetailedChargeState": "DetailedChargeStateCharging", "DCChargingPower": 10.0, "DCChargingEnergyIn": 1.0, "Soc": 42.0}));
            frame(&mut e, vin, t0 + 120, json!({"DCChargingPower": 20.0, "DCChargingEnergyIn": 2.0, "Soc": 48.0}));
            frame(&mut e, vin, drive, json!({"Gear": "ShiftStateD", "Soc": 50.0}));
            let (kind, body): (String, String) = e.db.query_row("SELECT kind, body FROM events WHERE vin=? AND kind='charge_close'", [vin], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert_eq!(kind, "charge_close");
            let doc: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(doc["end_ts"], drive);
            assert_eq!(doc["start_ts"], t0 + 60);
            let power = [(t0 + 60, 10.0), (t0 + 120, 20.0)];
            let counter = [(t0 + 60, 1.0), (t0 + 120, 2.0)];
            let expect = crate::charge::session_energy(&counter, &power, drive);
            assert_eq!(doc["energy_source"], expect.source.unwrap());
            assert!((doc["energy_added_kwh"].as_f64().unwrap() - expect.kwh.unwrap()).abs() < 1e-9);
            let n: i64 = e.db.query_row("SELECT count(*) FROM events WHERE vin=? AND kind='charge_close'", [vin], |r| r.get(0)).unwrap();
            assert_eq!(n, 1);
        }
        let salt = std::env::temp_dir().join(format!("contactor-breakaway-salt-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&salt);
        let live = crate::dash::live::LiveSource::new(&path, Some(vin.into()), None, crate::dash::live::Clock::new(Some(drive + 60)), &salt);
        let snap = live.snapshot().unwrap();
        let sessions = snap["charge_sessions"]["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0]["ended_ts"], drive);
        assert_eq!(sessions[0]["started_ts"], t0 + 60);
        assert_eq!(sessions[0]["energy_source"], "reported");
        assert!((sessions[0]["energy_added_kwh"].as_f64().unwrap() - 2.0).abs() < 1e-9);
        drop(live);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
        let _ = std::fs::remove_dir_all(&salt);
    }

    #[test]
    fn dc_fast_charge_is_rebuilt_by_the_dashboard_from_sqlite() {
        let path = std::env::temp_dir().join(format!("contactor-charge-{}-{}.db", std::process::id(), now_unix()));
        let vin = "SYNTHCHARGE0000001";
        let t0 = 1_700_000_000i64;
        let end = t0 + 2640;
        {
            let mut e = Engine::new(store::open_db(&path).unwrap(), true, true);
            e.fetch = Box::new(|_, _, _| Err("offline".into()));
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
}

