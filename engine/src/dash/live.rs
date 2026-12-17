use super::ingest::{self, Sample, int_at, opt_int_at};
use super::physics::{self, Raw, Trace, TripMeta};
use crate::vehicle_key;
use crate::energy;
use super::statechart::{self, Observed};
use super::util::*;
use crate::canonical_json::float_repr;
use crate::domain::{PackVoltageReading, iso, round_ties_even};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Params, Row};
use serde_json::{Map, Value, json};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use time::{Duration, PrimitiveDateTime, Time};

const DAY: i64 = 86400;
const LOOKBACK: i64 = 172800;
const GEAR_DRIVE: [&str; 2] = ["ShiftStateD", "ShiftStateR"];
pub const REASONS: [&str; 11] = [
    "open_contactor_bus", "ramping_bus", "heater_on", "hvac_active", "charge_frame_while_not_parked", "resend_duplicate",
    "not_steady_state", "stale_frame", "defrost_on", "brake_applied", "sentry_on",
];
const BUCKETS: [(&str, &str, &str); 8] = [
    ("clean", "Clean passive window", "counted in the drain number"),
    ("open_bus", "Open contactor at an endpoint (~60 V wake)", "a ~60 V wake sample sits at an endpoint (rejected, not averaged)"),
    ("trip", "Driving in window", "gear moved off P inside the window"),
    ("charging", "Charging in window", "charging inside the window"),
    ("heater", "Battery heater on", "battery heater or Sentry on"),
    ("latched_preconditioning", "Preconditioning latched", "PreconditioningEnabled latched on"),
    ("defrost", "Defrost on", "defrost on"),
    ("energy_rose", "Energy rose (not passive)", "EnergyRemaining rose: not a passive soak"),
];

#[derive(Clone, Debug)]
pub struct Ep {
    pub kind: &'static str,
    pub start: i64,
    pub end: Option<i64>,
    pub id: String,
}

impl Ep {
    fn new(kind: &'static str, prefix: &str, vehicle_key: &str, ts: i64) -> Self {
        Ep { kind, start: ts, end: None, id: format!("{prefix}-{vehicle_key}-{}", iso(ts)) }
    }

    fn contains(&self, t: i64) -> bool {
        self.start <= t && self.end.is_none_or(|e| t < e)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Eps {
    pub trips: Vec<Ep>,
    pub parks: Vec<Ep>,
    pub charges: Vec<Ep>,
}

impl Eps {
    fn all(&self) -> impl Iterator<Item = &Ep> {
        self.trips.iter().chain(&self.parks).chain(&self.charges)
    }
}

struct StateInputs {
    gear: Ser<String>,
    volt: Ser<f64>,
    conn: Ser<String>,
    frames: Vec<i64>,
    chg: Ser<String>,
}

struct StateAt {
    phase: &'static str,
    link: &'static str,
    episode: &'static str,
    eid: Option<String>,
    band: &'static str,
}

struct Interval {
    start: i64,
    end: i64,
    sid: &'static str,
    phase: &'static str,
    link: &'static str,
    episode: &'static str,
    eid: Option<String>,
    band: &'static str,
}

struct GateSample {
    ts: i64,
    signal: &'static str,
    num: Option<f64>,
    txt: Option<String>,
    reason: Option<&'static str>,
    gate: Option<&'static str>,
    detail: String,
    resend: bool,
    used: &'static [&'static str],
}

impl GateSample {
    fn accepted(&self) -> bool {
        self.reason.is_none()
    }

    fn pinned_reject(&self) -> bool {
        self.signal == "PackVoltage" && matches!(self.reason, Some("open_contactor_bus") | Some("ramping_bus"))
    }

    fn to_json(&self) -> Value {
        json!({"ts": self.ts, "signal": self.signal, "value_num": self.num, "value_text": self.txt, "accepted": self.accepted(), "reason": self.reason,
               "gate_id": self.gate, "detail": self.detail, "resend": self.resend, "used_by": self.used})
    }
}

struct Gates {
    json: Value,
    samples: Vec<Value>,
    accepted: usize,
    rejected: usize,
}

struct SoakWin {
    t0: i64,
    hours: f64,
    e0: f64,
    e1: f64,
    s0: Option<f64>,
    s1: Option<f64>,
    bucket: &'static str,
    sentry: bool,
}

pub struct Clock {
    frozen: Option<f64>,
}

impl Clock {
    pub fn new(frozen: Option<i64>) -> Self {
        Clock { frozen: frozen.map(|f| f as f64) }
    }

    pub fn now(&self) -> f64 {
        self.frozen.unwrap_or_else(now_ts)
    }
}

type TripOut = Option<(Value, Raw)>;

pub struct LiveSource {
    path: PathBuf,
    vin: Option<String>,
    pub home: Option<(f64, f64)>,
    pub clock: Clock,
    file_salt: String,
    cache: Mutex<HashMap<(String, i64, i64), TripOut>>,
}

fn txt_of(v: ValueRef) -> Option<String> {
    match v {
        ValueRef::Null => None,
        ValueRef::Integer(i) => Some(i.to_string()),
        ValueRef::Real(f) => Some(float_repr(f)),
        ValueRef::Text(b) | ValueRef::Blob(b) => Some(String::from_utf8_lossy(b).into_owned()),
    }
}

fn num_of(v: ValueRef) -> Option<f64> {
    match v {
        ValueRef::Integer(i) => Some(i as f64),
        ValueRef::Real(f) => Some(f),
        ValueRef::Text(b) => std::str::from_utf8(b).ok().and_then(|s| s.trim().parse().ok()),
        _ => None,
    }
}

fn rows<T, P: Params, F: FnMut(&Row) -> rusqlite::Result<T>>(c: &Connection, sql: &str, p: P, f: F) -> DR<Vec<T>> {
    let mut st = c.prepare(sql)?;
    let mut out = Vec::new();
    for row in st.query_map(p, f)? {
        out.push(row?);
    }
    Ok(out)
}

struct CarName {
    label: String,
    model: String,
    factory: String,
    hw: &'static str,
}

fn car_name(vin: &str) -> CarName {
    let decoded = crate::vin::decode(vin);
    let model = decoded.model.filter(|m| !m.is_empty()).unwrap_or_else(|| "Tesla".into());
    let factory = decoded.plant.filter(|p| !p.is_empty()).unwrap_or_else(|| "unknown".into());
    CarName { label: model.clone(), model, factory, hw: "unknown" }
}

fn spread_baseline(samples: &[Value]) -> Value {
    let Some(s) = samples.iter().find(|s| s["gate_ok"] == true && s["load"] == "rest") else {
        return Value::Null;
    };
    let ts = s["ts"].as_i64().unwrap_or(0);
    let date = local_date(ts);
    json!({
        "ts": ts,
        "date_label": format!("{:04}-{:02}-{:02}", date.year(), date.month() as u8, date.day()),
        "spread_mv": s["spread_mv"].clone(),
        "source": "measured",
    })
}

fn count<P: Params>(c: &Connection, sql: &str, p: P) -> DR<i64> {
    Ok(c.query_row(sql, p, |r| opt_int_at(r, 0))?.unwrap_or(0))
}

fn charging(s: &str) -> bool {
    s.ends_with("Charging") || s.ends_with("Starting")
}

impl LiveSource {
    pub fn new(path: &Path, vin: Option<String>, home: Option<(f64, f64)>, clock: Clock, salt_dir: &Path) -> Self {
        let file_salt = vehicle_key::file_salt(salt_dir);
        LiveSource { path: std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()), vin, home, clock, file_salt, cache: Mutex::new(HashMap::new()) }
    }

    fn key(&self, c: &Connection, vin: &str) -> String {
        let meta: Option<String> = c
            .query_row("SELECT v FROM meta WHERE k=?", [vehicle_key::SALT_META_KEY], |r| Ok(txt_of(r.get_ref(0)?)))
            .optional()
            .ok()
            .flatten()
            .flatten()
            .filter(|s| s.len() >= 16);
        vehicle_key::vehicle_key(meta.as_deref().unwrap_or(&self.file_salt), vin)
    }

    pub fn check_db(&self) -> DR<()> {
        let unavailable = |e: DashError| DashError::new("DbUnavailable", &e.msg);
        let c = self.conn().map_err(unavailable)?;
        c.query_row("SELECT count(*) FROM (SELECT vin, ts, name, num, txt, lat, lon, resend, recv_ts FROM samples LIMIT 0)", [], |_| Ok(()))
            .map_err(|e| unavailable(e.into()))?;
        c.query_row("SELECT count(*) FROM (SELECT vin, ts, kind, body FROM events LIMIT 0)", [], |_| Ok(())).map_err(|e| unavailable(e.into()))?;
        Ok(())
    }

    pub fn db_exists(&self) -> bool {
        self.path.is_file()
    }

    pub fn critical_segments(&self, q: &crate::critical_events::SegmentQuery) -> DR<Value> {
        let c = self.conn().map_err(|e| DashError::new("DbUnavailable", e.msg))?;
        let now = self.clock.now() as i64;
        let vin = if let Some(v) = &self.vin { v.clone() } else { self.pick_vin(&c, now)? };
        let t1 = q.to_s.unwrap_or(now.saturating_add(ingest::FUTURE_SKEW_S));
        let t0 = q.from_s.unwrap_or(t1.saturating_sub(86_400));
        if t1 < t0 {
            return Err(DashError::new("BadRequest", "from is after to"));
        }
        let salt = c
            .query_row("SELECT v FROM meta WHERE k=?1", [crate::vehicle_key::SALT_META_KEY], |r| r.get::<_, String>(0))
            .ok()
            .filter(|s| s.len() >= 16)
            .unwrap_or_else(|| self.file_salt.clone());
        crate::critical_events::report_sqlite(&c, &vin, Some(salt.as_str()), t0, t1, &q.thresholds).map_err(|e| {
            let msg = e.message();
            match e {
                crate::critical_events::ScanError::TooLarge | crate::critical_events::ScanError::Bad(_) => DashError::new("BadRequest", msg),
                crate::critical_events::ScanError::Leak => DashError::new("PrivacyLeak", "critical-segments redaction failed"),
                crate::critical_events::ScanError::Db(_) => DashError::new("DatabaseError", msg),
            }
        })
    }

    fn conn(&self) -> DR<Connection> {
        let c = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        c.busy_timeout(std::time::Duration::from_secs(10))?;
        c.execute_batch("PRAGMA query_only=1")?;
        Ok(c)
    }

    fn pick_vin(&self, c: &Connection, now: i64) -> DR<String> {
        if let Some(v) = &self.vin {
            return Ok(v.clone());
        }
        let v: Option<String> = c
            .query_row("SELECT vin FROM samples WHERE ts<=? GROUP BY vin ORDER BY max(ts) DESC LIMIT 1", [now.saturating_add(ingest::FUTURE_SKEW_S)], |r| Ok(txt_of(r.get_ref(0)?)))
            .optional()?
            .flatten();
        Ok(v.unwrap_or_else(|| "UNKNOWN".into()))
    }

    pub fn trip_count(&self) -> usize {
        let go = || -> DR<usize> {
            let c = self.conn()?;
            let now = self.clock.now() as i64;
            let vin = self.pick_vin(&c, now)?;
            Ok(self.episodes(&c, &vin, now)?.trips.len())
        };
        go().unwrap_or(0)
    }

    fn samples(&self, c: &Connection, vin: &str, name: &str, t0: i64, t1: i64, lookback: i64) -> DR<(Vec<Sample>, usize)> {
        let rs = rows(
            c,
            "SELECT ts, COALESCE(recv_ts, ts), resend, num FROM samples WHERE vin=? AND name=? AND ts BETWEEN ? AND ? AND num IS NOT NULL ORDER BY ts",
            rusqlite::params![vin, name, t0.saturating_sub(lookback), t1],
            |r| Ok((int_at(r, 0)?, opt_int_at(r, 1).ok().flatten(), opt_int_at(r, 2).ok().flatten().unwrap_or(0) != 0, num_of(r.get_ref(3)?))),
        )?;
        let kept: Vec<Sample> = rs
            .into_iter()
            .filter_map(|(ts, recv, resend, v)| v.filter(|v| ingest::in_range(name, *v)).map(|v| Sample { ts, recv: recv.unwrap_or(ts), resend, v }))
            .collect();
        let wake = ingest::wake_snapshots(&kept);
        let quarantined = wake.iter().filter(|w| **w).count();
        Ok((kept.into_iter().zip(wake).filter(|(_, w)| !w).map(|(s, _)| s).collect(), quarantined))
    }

    fn num(&self, c: &Connection, vin: &str, name: &str, t0: i64, t1: i64, lookback: i64) -> DR<Ser<f64>> {
        Ok(ser_of(&self.samples(c, vin, name, t0, t1, lookback)?.0))
    }

    fn txt(&self, c: &Connection, vin: &str, name: &str, t0: i64, t1: i64, lookback: i64) -> DR<Ser<String>> {
        let rs = rows(
            c,
            "SELECT ts, txt FROM samples WHERE vin=? AND name=? AND ts BETWEEN ? AND ? AND txt IS NOT NULL ORDER BY ts",
            rusqlite::params![vin, name, t0 - lookback, t1],
            |r| Ok((int_at(r, 0)?, txt_of(r.get_ref(1)?))),
        )?;
        let (t, v): (Vec<i64>, Vec<String>) = rs.into_iter().filter_map(|(t, v)| v.map(|v| (t, v))).unzip();
        Ok(Ser { t, v })
    }

    fn loc_ser(&self, c: &Connection, vin: &str, t0: i64, t1: i64, lookback: i64) -> DR<Ser<(f64, f64)>> {
        let rs = rows(
            c,
            "SELECT ts, lat, lon FROM samples WHERE vin=? AND name='Location' AND ts BETWEEN ? AND ? AND lat IS NOT NULL ORDER BY ts",
            rusqlite::params![vin, t0 - lookback, t1],
            |r| Ok((int_at(r, 0)?, num_of(r.get_ref(1)?), num_of(r.get_ref(2)?))),
        )?;
        let (t, v): (Vec<i64>, Vec<(f64, f64)>) = rs.into_iter().filter_map(|(t, a, b)| Some((t, (a?, b?)))).unzip();
        Ok(Ser { t, v })
    }

    fn charge_name(&self, c: &Connection, vin: &str) -> DR<&'static str> {
        let has = c.query_row("SELECT 1 FROM samples WHERE vin=? AND name='DetailedChargeState' LIMIT 1", [vin], |_| Ok(())).optional()?.is_some();
        Ok(if has { "DetailedChargeState" } else { "ChargeState" })
    }

    fn episodes(&self, c: &Connection, vin: &str, now: i64) -> DR<Eps> {
        self.episodes_since(c, vin, now, now - 60 * DAY)
    }

    fn episodes_since(&self, c: &Connection, vin: &str, now: i64, t0: i64) -> DR<Eps> {
        let horizon = now.saturating_add(ingest::FUTURE_SKEW_S);
        let key = self.key(c, vin);
        let gear = rows(c, "SELECT ts, txt FROM samples WHERE vin=? AND name='Gear' AND ts BETWEEN ? AND ? AND txt IS NOT NULL ORDER BY ts", rusqlite::params![vin, t0, horizon], |r| {
            Ok((int_at(r, 0)?, txt_of(r.get_ref(1)?).unwrap_or_default()))
        })?;
        let mut e = Eps::default();
        let (mut cur_trip, mut cur_park): (Option<Ep>, Option<Ep>) = (None, None);
        for (ts, g) in &gear {
            let ts = *ts;
            if GEAR_DRIVE.contains(&g.as_str()) {
                if cur_trip.is_none() {
                    if let Some(mut p) = cur_park.take() {
                        p.end = Some(ts);
                        e.parks.push(p);
                    }
                    cur_trip = Some(Ep::new("Trip", "trip", &key, ts));
                }
            } else if g == "ShiftStateP" {
                if let Some(mut t) = cur_trip.take() {
                    t.end = Some(ts);
                    e.trips.push(t);
                }
                if cur_park.is_none() {
                    cur_park = Some(Ep::new("ParkSession", "park", &key, ts));
                }
            }
        }
        e.trips.extend(cur_trip);
        e.parks.extend(cur_park);
        let detailed = rows(
            c,
            "SELECT ts, txt FROM samples WHERE vin=? AND name='DetailedChargeState' AND ts BETWEEN ? AND ? AND txt IS NOT NULL ORDER BY ts",
            rusqlite::params![vin, t0, horizon],
            |r| Ok((int_at(r, 0)?, txt_of(r.get_ref(1)?).unwrap_or_default())),
        )?;
        let dc = self.num(c, vin, "DCChargingPower", t0, horizon, 0)?;
        let ac = self.num(c, vin, "ACChargingPower", t0, horizon, 0)?;
        let mut state_at: HashMap<i64, String> = HashMap::new();
        let mut times: BTreeSet<i64> = BTreeSet::new();
        for (ts, txt) in &detailed {
            state_at.insert(*ts, txt.clone());
            times.insert(*ts);
        }
        let mut power_on: HashSet<i64> = HashSet::new();
        for (ts, kw) in dc.rows(t0, horizon).into_iter().chain(ac.rows(t0, horizon)) {
            if *kw > 0.0 {
                power_on.insert(ts);
                times.insert(ts);
            }
        }
        for (ts, g) in &gear {
            if GEAR_DRIVE.contains(&g.as_str()) {
                times.insert(*ts);
            }
        }
        let gear_drive = |ts: i64| gear.iter().rev().find(|(t, _)| *t <= ts).is_some_and(|(_, g)| GEAR_DRIVE.contains(&g.as_str()));
        let mut cur: Option<Ep> = None;
        for ts in times {
            let state = state_at.get(&ts).map(String::as_str);
            let close_state = state.is_some_and(crate::charge::detailed_charge_close);
            let open_state = state.is_some_and(crate::charge::detailed_charge_open);
            let driving = gear_drive(ts);
            if cur.is_some() && (driving || close_state) {
                if let Some(mut ch) = cur.take() {
                    ch.end = Some(ts);
                    e.charges.push(ch);
                }
            }
            if cur.is_none() && !driving && !close_state && (open_state || power_on.contains(&ts)) {
                cur = Some(Ep::new("ChargeSession", "charge", &key, ts));
            }
        }
        e.charges.extend(cur);
        Ok(e)
    }

    fn weather_obs(&self, c: &Connection, t0: i64, t1: i64) -> DR<Vec<(i64, Map<String, Value>)>> {
        let all = rows(c, "SELECT obs_id, body FROM weather_cache", [], |r| r.get::<_, Option<String>>(1))?;
        let mut out: Vec<(i64, Map<String, Value>)> = all
            .into_iter()
            .flatten()
            .filter_map(|body| match serde_json::from_str::<Value>(&body) {
                Ok(Value::Object(m)) => Some(m),
                _ => None,
            })
            .filter_map(|w| {
                let ts = w.get("ts").and_then(Value::as_str).and_then(parse_iso_ts)?;
                (t0 - 7200 <= ts && ts <= t1 + 7200).then_some((ts, w))
            })
            .collect();
        out.sort_by_key(|x| x.0);
        Ok(out)
    }

    fn physics_trip(&self, c: &Connection, vin: &str, tr: &Ep, now: i64) -> DR<TripOut> {
        let key = (vin.to_string(), tr.start, tr.end.unwrap_or(i64::MIN));
        if tr.end.is_some() {
            if let Some(hit) = self.cache.lock().ok().and_then(|m| m.get(&key).cloned()) {
                return Ok(hit);
            }
        }
        let (t0, t1) = (tr.start, tr.end.unwrap_or(now));
        let spd = self.num(c, vin, "VehicleSpeed", t0, t1, 120)?;
        let vol = self.num(c, vin, "PackVoltage", t0, t1, 300)?;
        let cur = self.num(c, vin, "PackCurrent", t0, t1, 300)?;
        let hdg = self.num(c, vin, "GpsHeading", t0, t1, 300)?;
        let grd = self.num(c, vin, "GradeEstimatePercent", t0, t1, 300)?;
        let soc = self.num(c, vin, "Soc", t0, t1, 3600)?;
        let outs = self.num(c, vin, "OutsideTemp", t0, t1, 3600)?;
        let hv = self.txt(c, vin, "HvacPower", t0, t1, 3600)?;
        let hot = self.num(c, vin, "BatteryHeaterOn", t0, t1, 3600)?;
        let mtmax = self.num(c, vin, "ModuleTempMax", t0, t1, 3600)?;
        let mtmin = self.num(c, vin, "ModuleTempMin", t0, t1, 3600)?;
        let loc = self.loc_ser(c, vin, t0, t1, 900)?;
        let (er_raw, q_er) = self.samples(c, vin, "EnergyRemaining", t0, t1, 600)?;
        let drain = ingest::parked_drain_spikes(&er_raw, t0);
        let q_drain = drain.iter().filter(|d| **d).count();
        let er_s: Vec<Sample> = er_raw.into_iter().zip(drain).filter(|(_, d)| !d).map(|(s, _)| s).collect();
        let er = ser_of(&er_s);
        let (life_s, q_life) = self.samples(c, vin, "LifetimeEnergyUsed", t0, t1, 600)?;
        let life = ser_of(&life_s);
        let (_, q_soc) = self.samples(c, vin, "Soc", t0, t1, 3600)?;
        let quarantined = q_er + q_drain + q_life + q_soc;
        let wx = self.weather_obs(c, t0, t1)?;
        let mut x = Trace::default();
        let mut pts: Vec<Option<f64>> = Vec::new();
        let mut h = 0.0;
        let mut prev_v: Option<f64> = None;
        for t in (t0..=t1).step_by(10) {
            let Some(s) = spd.f(t, Some(120)) else { continue };
            let v_ms = s * MI / 3.6;
            let (pv, pi) = (vol.f(t, Some(300)), cur.f(t, Some(300)));
            let Some(&(la, lo)) = loc.at(t, Some(900)) else { continue };
            x.t.push((t - t0) as f64);
            x.v.push(v_ms);
            x.p.push(match (pv, pi) {
                (Some(a), Some(b)) => energy::pack_power_w(a, b),
                _ => f64::NAN,
            });
            if let (Some(p), Some(g)) = (prev_v, grd.f(t, Some(300))) {
                h += g / 100.0 * (v_ms + p) / 2.0 * 10.0;
            }
            prev_v = Some(v_ms);
            x.h.push(h);
            let ot = outs.f(t, Some(3600));
            let w = first_min_by(&wx, |o| (o.0 - t).abs() as f64).map(|o| &o.1).filter(|m| !m.is_empty());
            let air = w.and_then(|m| num(m.get("air_density_kg_m3"))).filter(|a| *a != 0.0);
            let rho = air.unwrap_or_else(|| ot.map_or(physics::RHO_REF, |o| 101000.0 / (287.05 * (o + 273.15))));
            let hd = hdg.f(t, Some(300));
            let vw = match (w, hd) {
                (Some(m), Some(hd)) => match (num(m.get("wind_speed_kmh")), num(m.get("wind_direction_deg"))) {
                    (Some(ws), Some(wd)) => ws * (wd - hd).to_radians().cos() / 3.6,
                    _ => 0.0,
                },
                _ => 0.0,
            };
            x.rho.push(rho);
            x.vw.push(vw);
            x.hvac.push(hv.s(t, Some(3600)).filter(|s| !s.is_empty()).unwrap_or("Off").to_string());
            x.heat.push(on_num(hot.f(t, Some(3600))));
            x.lat.push(la);
            x.lon.push(lo);
            x.soc.push(soc.f(t, Some(3600)));
            pts.push(match (mtmax.f(t, Some(3600)), mtmin.f(t, Some(3600))) {
                (Some(a), Some(b)) => Some((a + b) / 2.0),
                _ => None,
            });
        }
        let n = x.t.len();
        let mut have_p = n > 0 && x.p.iter().all(|p| !p.is_nan());
        let (e0, e1) = (er.f(t0, Some(600)), er.f(t1, Some(600)));
        let span = x.t.last().copied().unwrap_or(0.0);
        if let (true, false, Some(a), Some(b), true) = (n >= 3, have_p, e0, e1, span > 0.0) {
            x.p = vec![(a - b) * 3.6e6 / span; n];
            have_p = true;
        }
        let out = if n < 3 || !have_p {
            None
        } else {
            let volts: Vec<(i64, f64)> = vol.rows(t0, t1).into_iter().map(|(t, v)| (t, *v)).collect();
            let amps: Vec<(i64, f64)> = cur.rows(t0, t1).into_iter().map(|(t, v)| (t, *v)).collect();
            let full = energy::EnergyReadings {
                remaining: e0.zip(e1).map(|(a, b)| a - b),
                lifetime: life.f(t0, Some(600)).zip(life.f(t1, Some(600))).map(|(a, b)| b - a),
                integral: energy::pack_integral_kwh(&volts, &amps),
            };
            let span = |xs: &[Sample]| -> Option<(i64, i64)> {
                let (first, last) = (xs.first()?, xs.last()?);
                Some((first.ts.max(t0), last.ts.min(t1)))
            };
            let int_span = amps.first().zip(amps.last()).map(|(a, b)| (a.0, b.0));
            let spans: Vec<(i64, i64)> = [span(&er_s), span(&life_s), int_span].into_iter().flatten().collect();
            let windowed = (spans.len() >= 2).then(|| energy::common_window(&spans)).flatten().map(|(a, b)| {
                let inside: Vec<(i64, f64)> = amps.iter().filter(|r| a <= r.0 && r.0 <= b).copied().collect();
                let w = energy::EnergyReadings {
                    remaining: span(&er_s).and(er.f(a, Some(600)).zip(er.f(b, Some(600))).map(|(x, y)| x - y)),
                    lifetime: span(&life_s).and(life.f(a, Some(600)).zip(life.f(b, Some(600))).map(|(x, y)| y - x)),
                    integral: int_span.and(energy::pack_integral_kwh(&volts, &inside)),
                };
                (w, b - a)
            });
            let post_park = match tr.end {
                Some(e) => {
                    count(c, "SELECT count(*) FROM samples WHERE vin=? AND name='EnergyRemaining' AND ts BETWEEN ? AND ? AND num IS NOT NULL", rusqlite::params![vin, e, e.saturating_add(energy::POST_PARK_WINDOW_S)])? > 0
                }
                None => false,
            };
            let nominal = self.num(c, vin, "NominalFullPackEnergyKwh", t1 - 60 * DAY, t1, 0)?.v.last().copied();
            let energy = energy::resolve_windowed(full, windowed).with_guards(ingest::energy_cap_kwh(nominal), !post_park);
            let nav = |nm: &str| -> DR<Vec<(i64, f64)>> {
                Ok(self.num(c, vin, nm, t0 - 300, t1, 0)?.rows(t0 - 300, t1).into_iter().map(|(t, v)| (t, *v)).collect())
            };
            let (ne, nmiles, nmin) = (nav("ExpectedEnergyPercentAtTripArrival")?, nav("MilesToArrival")?, nav("MinutesToArrival")?);
            let dn: Option<String> = c
                .query_row(
                    "SELECT txt FROM samples WHERE vin=? AND name='DestinationName' AND ts BETWEEN ? AND ? AND txt<>'' ORDER BY ts DESC LIMIT 1",
                    rusqlite::params![vin, t0 - 300, t1],
                    |r| Ok(txt_of(r.get_ref(0)?)),
                )
                .optional()?
                .flatten();
            let meta = TripMeta {
                avg_temp_c: rnd_opt(mean(outs.between(t0, t1)), 1),
                destination_name: dn,
                weather_obs_count: wx.len(),
                planned_arrival_energy_pct: ne.first().map(|r| round_ties_even(r.1, 2)),
                last_arrival_energy_pct: ne.last().map(|r| round_ties_even(r.1, 2)),
                planned_distance_km: nmiles.first().map(|r| round_ties_even(r.1 * MI, 2)),
                planned_duration_min: nmin.first().map(|r| round_ties_even(r.1, 1)),
                energy,
                wake_frames_quarantined: quarantined,
            };
            x.pack_temp = pts.iter().any(Option::is_some).then_some(pts);
            Some(physics::build_physics_trip(&tr.id, t0, x, &meta))
        };
        if tr.end.is_some() {
            if let Ok(mut m) = self.cache.lock() {
                m.insert(key, out.clone());
            }
        }
        Ok(out)
    }

    fn state_inputs(&self, c: &Connection, vin: &str, t0: i64, t1: i64) -> DR<StateInputs> {
        let nm = self.charge_name(c, vin)?;
        let conn_rows = rows(
            c,
            "SELECT ts, body FROM events WHERE vin=? AND kind='connectivity' AND ts BETWEEN ? AND ? ORDER BY ts, id",
            rusqlite::params![vin, t0 - DAY, t1],
            |r| Ok((int_at(r, 0)?, txt_of(r.get_ref(1)?).unwrap_or_default())),
        )?;
        let (ct, cv): (Vec<i64>, Vec<String>) = conn_rows
            .into_iter()
            .filter_map(|(ts, body)| match serde_json::from_str::<Value>(&body) {
                Ok(Value::Object(m)) => Some((ts, m.get("Status").map_or(String::new(), py_str).to_uppercase())),
                _ => None,
            })
            .unzip();
        Ok(StateInputs {
            gear: self.txt(c, vin, "Gear", t0, t1, LOOKBACK)?,
            chg: self.txt(c, vin, nm, t0, t1, LOOKBACK)?,
            volt: self.num(c, vin, "PackVoltage", t0, t1, 14 * DAY)?,
            conn: Ser { t: ct, v: cv },
            frames: rows(
                c,
                "SELECT DISTINCT ts FROM samples WHERE vin=? AND name IN ('PackVoltage','Gear','Soc','VehicleSpeed') AND ts BETWEEN ? AND ? ORDER BY ts",
                rusqlite::params![vin, t0 - DAY, t1],
                |r| int_at(r, 0),
            )?,
        })
    }

    fn state_at(d: &StateInputs, eps: &Eps, t: i64) -> StateAt {
        let i = d.frames.partition_point(|&x| x <= t);
        let gap = if i > 0 { t - d.frames[i - 1] } else { 1_000_000_000 };
        let band = band_of(d.volt.f(t, None));
        let link = match d.conn.s(t, None) {
            Some(c) => if c == "CONNECTED" { "Connected" } else { "Disconnected" },
            None => if gap <= 120 { "Connected" } else { "Disconnected" },
        };
        let trip = eps.trips.iter().find(|x| x.contains(t));
        let park = eps.parks.iter().find(|x| x.contains(t));
        let chg = eps.charges.iter().find(|x| x.contains(t));
        let park_ep = if park.is_some() { "Park" } else { "None" };
        let park_id = park.map(|p| p.id.clone());
        let mk = |phase, link, episode, eid| StateAt { phase, link, episode, eid, band };
        if trip.is_none() && chg.is_none() && (gap > 900 || (link == "Disconnected" && gap > 120)) {
            return mk("Asleep", "Disconnected", park_ep, park_id);
        }
        if let Some(tr) = trip {
            return mk("Driving", link, "Trip", Some(tr.id.clone()));
        }
        if let Some(ch) = chg {
            return mk("Charging", link, "ParkCharge", Some(ch.id.clone()));
        }
        if band == "collapsed" {
            return mk("Waking", link, park_ep, park_id);
        }
        mk("Parked", link, "Park", park_id)
    }

    fn timeline(&self, c: &Connection, vin: &str, now: i64, eps: &Eps) -> DR<(Value, Vec<Value>, StateInputs)> {
        let t0 = now - DAY;
        let d = self.state_inputs(c, vin, t0, now)?;
        let mut pts: BTreeSet<i64> = BTreeSet::from([t0, now]);
        for ts in d.gear.t.iter().chain(&d.chg.t).chain(&d.conn.t) {
            if t0 <= *ts && *ts <= now {
                pts.insert(*ts);
            }
        }
        let mut prev_b = band_of(d.volt.f(t0, None));
        for (ts, v) in d.volt.rows(t0, now) {
            let b = band_of(Some(*v));
            if b != prev_b {
                pts.insert(ts);
                prev_b = b;
            }
        }
        let fr = &d.frames;
        let mut add = |xs: &[i64]| xs.iter().filter(|x| t0 <= **x && **x <= now).for_each(|x| {
            pts.insert(*x);
        });
        for w in fr.windows(2) {
            let (a, b) = (w[0], w[1]);
            if b - a > 120 && b >= t0 {
                add(&[a + 121, a + 901, b]);
            }
        }
        if let Some(&last) = fr.last() {
            if now - last > 120 {
                add(&[last + 121, last + 901]);
            }
        }
        let mut ivs: Vec<Interval> = Vec::new();
        for &t in &pts {
            let s = Self::state_at(&d, eps, t);
            let (phase, link, sid) = match statechart::state_id(s.phase, s.link) {
                Some(id) => (s.phase, s.link, id),
                None => (s.phase, "Disconnected", statechart::state_id(s.phase, "Disconnected").unwrap_or("s0")),
            };
            if ivs.last().is_some_and(|l| l.sid == sid && l.eid == s.eid) {
                continue;
            }
            if let Some(l) = ivs.last_mut() {
                l.end = t;
            }
            ivs.push(Interval { start: t, end: now, sid, phase, link, episode: s.episode, eid: s.eid, band: s.band });
        }
        let mut trans = Vec::new();
        for w in ivs.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if a.sid == b.sid {
                continue;
            }
            let path = statechart::edge_path(a.sid, b.sid);
            let held: Vec<Value> = statechart::eval_invariants(&Observed { phase: b.phase, episode: b.episode, band: b.band, context: "Bound" }, "server_from_sqlite", false)
                .into_iter()
                .filter(|x| x["status"] == "hold")
                .map(|x| x["id"].clone())
                .collect();
            let (action, note) = match &path {
                Some(p) if p.len() > 1 => (p.join(">"), "inferred multi-step: intermediate frames not observed"),
                Some(p) => (p.join(">"), "single modelled step"),
                None => ("Unmodelled".to_string(), "no modelled path"),
            };
            trans.push(json!({"ts": b.start, "action": action, "from_state_id": a.sid, "to_state_id": b.sid, "invariants_held": held, "note": note}));
        }
        let cov = match fr.first() {
            Some(&f) if f <= t0 => 100.0,
            Some(&f) if f < now => 100.0 * (now - f) as f64 / 86400.0,
            _ => 0.0,
        };
        let intervals: Vec<Value> = ivs
            .iter()
            .map(|x| json!({"start_ts": x.start, "end_ts": x.end, "state_id": x.sid, "phase": x.phase, "link": x.link, "episode": x.episode, "episode_id": x.eid, "label": statechart::state_label(x.sid)}))
            .collect();
        let tl = json!({"from_ts": t0, "to_ts": now, "coverage_pct": round_ties_even(cov.clamp(0.0, 100.0), 1), "intervals": intervals, "transitions": trans.clone()});
        Ok((tl, trans, d))
    }

    fn live_section(&self, c: &Connection, vin: &str, now: i64, eps: &Eps, d: &StateInputs, trans: &[Value]) -> DR<Value> {
        let s = Self::state_at(d, eps, now);
        let sid = statechart::state_id(s.phase, s.link).or_else(|| statechart::state_id(s.phase, "Disconnected")).unwrap_or("s0");
        let v = d.volt.f(now, None);
        let vts = v.and_then(|_| d.volt.idx(now)).map(|i| d.volt.t[i]);
        let last: Option<i64> = c
            .query_row(
                "SELECT max(ts), max(COALESCE(recv_ts, ts)) FROM samples WHERE vin=? AND ts BETWEEN ? AND ? AND COALESCE(recv_ts, ts) BETWEEN ? AND ?",
                rusqlite::params![vin, ingest::MIN_PLAUSIBLE_TS, now.saturating_add(ingest::FUTURE_SKEW_S), ingest::MIN_PLAUSIBLE_TS, now.saturating_add(ingest::FUTURE_SKEW_S)],
                |r| opt_int_at(r, 1),
            )
            .optional()?
            .flatten()
            .filter(|x| *x != 0);
        let synced = count(c, "SELECT count(DISTINCT name) FROM samples WHERE vin=? AND ts>=?", rusqlite::params![vin, now - DAY])?;
        let cfg = c
            .query_row("SELECT v FROM meta WHERE k='fields_configured'", [], |r| Ok(txt_of(r.get_ref(0)?)))
            .optional()
            .ok()
            .map_or(Some(58), |m| m.map_or(Some(58), |v| v.and_then(|s| s.trim().parse::<i64>().ok())))
            .unwrap_or(58);
        let st: Option<Value> = c
            .query_row("SELECT body FROM state WHERE vin=?", [vin], |r| Ok(txt_of(r.get_ref(0)?)))
            .optional()
            .ok()
            .flatten()
            .flatten()
            .and_then(|b| serde_json::from_str(&b).ok());
        let ctx = match &st {
            None => "Unknown",
            Some(stv) => {
                let open: Vec<&Value> = if json_truthy(Some(stv)) { ["trip", "park", "charge"].iter().filter_map(|k| stv.get(*k)).filter(|e| json_truthy(Some(e))).collect() } else { Vec::new() };
                if open.is_empty() {
                    "None"
                } else if open.iter().all(|e| json_truthy(e.get("place")) && json_truthy(e.get("wx"))) {
                    "Bound"
                } else {
                    "Pending"
                }
            }
        };
        let sv = |n: &str| -> DR<Option<f64>> { Ok(self.num(c, vin, n, now - 7 * DAY, now, 0)?.f(now, None)) };
        let gear = d.gear.s(now, None).unwrap_or("").replace("ShiftState", "");
        let hv = self.txt(c, vin, "HvacPower", now - DAY, now, LOOKBACK)?.s(now, None).map(str::to_string);
        let rr = sv("RatedRange")?;
        let soc = match sv("Soc")? {
            Some(x) => Some(x),
            None => sv("BatteryLevel")?,
        };
        let bms = self.txt(c, vin, "BMSState", now - DAY, now, LOOKBACK)?.s(now, None).map(str::to_string);
        let both_open = eps.trips.iter().any(|e| e.end.is_none()) && eps.parks.iter().any(|e| e.end.is_none());
        let started = s.eid.as_ref().filter(|e| !e.is_empty()).and_then(|eid| eps.all().find(|e| &e.id == eid)).map(|e| e.start);
        let hv_ok = v.is_some_and(|x| x >= HV_FLOOR_V) && matches!(bms.as_deref(), Some("Support" | "Active" | "Normal" | "Enable"));
        let invariants = statechart::eval_invariants(&Observed { phase: s.phase, episode: s.episode, band: s.band, context: ctx }, "server_from_sqlite", both_open);
        let last_t = trans.last().map(|t| json!({"ts": t["ts"], "action": t["action"], "from_state_id": t["from_state_id"], "to_state_id": t["to_state_id"]}));
        Ok(json!({
            "ts": now, "phase": s.phase, "link": s.link, "state_id": sid, "state_label": statechart::state_label(sid), "episode": s.episode, "episode_id": s.eid,
            "episode_started_ts": started, "context": ctx, "invariants": invariants,
            "voltage_band": {"band": s.band, "latest_v": rnd_opt(v, 2), "age_sec": vts.map(|t| ingest::age_s(now, t)), "live_floor_v": crate::domain::MIN_PACK_VOLTAGE_V, "hv_floor_v": HV_FLOOR_V,
                             "bms_state": bms, "hv_layer_ok": hv_ok},
            "staleness_sec": last.map(|l| ingest::age_s(now, l)), "synced_fields_count": synced, "configured_fields_count": cfg,
            "gear": if gear.is_empty() { None } else { Some(gear) },
            "hvac_power": hv.as_deref().map(physics::hvac_leaf).filter(|h| matches!(*h, "Off" | "On" | "Precondition" | "OverheatProtect")),
            "soc_pct": rnd_opt(soc, 1), "range_km": rnd_opt(rr.map(|r| r * MI), 1), "inside_temp_c": rnd_opt(sv("InsideTemp")?, 1), "outside_temp_c": rnd_opt(sv("OutsideTemp")?, 1),
            "last_transition": last_t,
        }))
    }

    fn gate_section(&self, c: &Connection, vin: &str, now: i64, d: &StateInputs, since: Option<i64>) -> DR<Gates> {
        let (limit_acc, limit_rej) = (120usize, 300usize);
        let t0 = since.unwrap_or(now - DAY);
        let volt = &d.volt;
        let heat = self.num(c, vin, "BatteryHeaterOn", t0, now, LOOKBACK)?;
        let spd = self.num(c, vin, "VehicleSpeed", t0, now, 600)?;
        let hv = self.txt(c, vin, "HvacPower", t0, now, LOOKBACK)?;
        let dfr = self.txt(c, vin, "DefrostMode", t0, now, LOOKBACK)?;
        let brk = self.num(c, vin, "BrakePedal", t0, now, LOOKBACK)?;
        let sen = self.txt(c, vin, "SentryMode", t0, now, LOOKBACK)?;
        let gear = &d.gear;
        let mut out: Vec<GateSample> = Vec::new();
        let mut counts = [0usize; 11];
        let mut acc = 0usize;
        let bump = |counts: &mut [usize; 11], r: &str| {
            if let Some(i) = REASONS.iter().position(|x| *x == r) {
                counts[i] += 1;
            }
        };
        let pv = rows(
            c,
            "SELECT ts, COALESCE(recv_ts, ts), num, resend FROM samples WHERE vin=? AND name='PackVoltage' AND ts BETWEEN ? AND ? AND num IS NOT NULL ORDER BY ts",
            rusqlite::params![vin, t0, now],
            |r| Ok((int_at(r, 0)?, opt_int_at(r, 1)?.unwrap_or(0), num_of(r.get_ref(2)?).unwrap_or(f64::NAN), opt_int_at(r, 3)?.unwrap_or(0) != 0)),
        )?;
        for (ts, rec, num, resend) in pv.into_iter().filter(|r| ingest::in_range("PackVoltage", r.2)) {
            let (reason, gate, det): (Option<&'static str>, Option<&'static str>, String) = if resend {
                (Some("resend_duplicate"), Some("G-RESEND"), "IsResend frame: SQLite only, graph untouched".into())
            } else if rec - ts > 300 {
                (Some("stale_frame"), Some("G-FRESH"), "recv_ts - CreatedAt > 300 s".into())
            } else if PackVoltageReading::classify(num).contactors_open() {
                (Some("open_contactor_bus"), Some("G-BUS"), format!("{num:.2} V < {} V: contactors open, raw reading kept in SQLite only", crate::domain::MIN_PACK_VOLTAGE_V as i64))
            } else if num < HV_FLOOR_V {
                (Some("ramping_bus"), Some("G-BUS-HV"), format!("{num:.2} V in the 200-330 V ramp: closed for the live floor, not for the HV layer"))
            } else {
                (None, None, "closed bus >= 330 V".into())
            };
            match reason {
                Some(r) => bump(&mut counts, r),
                None => acc += 1,
            }
            let used: &'static [&'static str] = if reason.is_none() { &["snapshots", "lfp_health", "charge_curve"] } else { &[] };
            out.push(GateSample { ts, signal: "PackVoltage", num: Some(num), txt: None, reason, gate, detail: det, resend, used });
        }
        let pc = rows(
            c,
            "SELECT ts, num, resend FROM samples WHERE vin=? AND name='PackCurrent' AND ts BETWEEN ? AND ? AND num IS NOT NULL ORDER BY ts",
            rusqlite::params![vin, t0, now],
            |r| Ok((int_at(r, 0)?, num_of(r.get_ref(1)?).unwrap_or(f64::NAN), opt_int_at(r, 2)?.unwrap_or(0) != 0)),
        )?;
        for (ts, num, resend) in pc.into_iter().filter(|r| ingest::in_range("PackCurrent", r.1)) {
            let v = volt.f(ts, Some(300));
            let s = spd.f(ts, Some(600));
            let g = gear.s(ts, None);
            let hvs = hv.s(ts, None);
            let (reason, gate, det): (Option<&'static str>, Option<&'static str>, String) = if resend {
                (Some("resend_duplicate"), Some("G-RESEND"), "IsResend frame".into())
            } else if v.is_none_or(|x| x < HV_FLOOR_V) {
                let r = if v.is_none_or(|x| PackVoltageReading::classify(x).contactors_open()) { "open_contactor_bus" } else { "ramping_bus" };
                (Some(r), Some("G-BUS"), format!("bus {} V not nominal", v.map_or("None".to_string(), |x| float_repr(round_ties_even(x, 1)))))
            } else if on_num(heat.f(ts, None)) {
                (Some("heater_on"), Some("G-AERO"), "BatteryHeaterOn latched: excluded from CdA/Crr fits".into())
            } else if on_txt(dfr.s(ts, None)) {
                (Some("defrost_on"), Some("G-AERO"), "DefrostMode on: excluded from CdA/Crr fits".into())
            } else if on_txt(hvs) {
                (Some("hvac_active"), Some("G-AERO"), format!("HvacPower={}: excluded from CdA/Crr fits", hvs.unwrap_or("None")))
            } else if on_num(brk.f(ts, None)) {
                (Some("brake_applied"), Some("G-AERO"), "BrakePedal pressed".into())
            } else if g == Some("ShiftStateP") && on_txt(sen.s(ts, None)) {
                (Some("sentry_on"), Some("G-SOAK"), "SentryMode on while parked".into())
            } else if g.is_some_and(|g| GEAR_DRIVE.contains(&g)) && s.is_none_or(|s| !(70.0..=120.0).contains(&(s * MI))) {
                (Some("not_steady_state"), Some("G-AERO"), "speed outside the 70-120 km/h steady band".into())
            } else {
                (None, None, "usable for physics fits".into())
            };
            match reason {
                Some(r) => bump(&mut counts, r),
                None => acc += 1,
            }
            let used: &'static [&'static str] = if reason.is_none() { &["physics_trips"] } else { &[] };
            out.push(GateSample { ts, signal: "PackCurrent", num: Some(num), txt: None, reason, gate, detail: det, resend, used });
        }
        let cf = rows(
            c,
            "SELECT ts, txt FROM samples WHERE vin=? AND name IN ('DetailedChargeState','ChargeState') AND ts BETWEEN ? AND ? AND txt IS NOT NULL ORDER BY ts",
            rusqlite::params![vin, t0, now],
            |r| Ok((int_at(r, 0)?, txt_of(r.get_ref(1)?).unwrap_or_default())),
        )?;
        for (ts, txt) in cf {
            if charging(&txt) && gear.s(ts, None).is_some_and(|g| GEAR_DRIVE.contains(&g)) {
                bump(&mut counts, "charge_frame_while_not_parked");
                out.push(GateSample {
                    ts,
                    signal: "DetailedChargeState",
                    num: None,
                    txt: Some(txt),
                    reason: Some("charge_frame_while_not_parked"),
                    gate: Some("G-EPISODE"),
                    detail: "ChargeFrameWhileNotParked: ignored, graph untouched".into(),
                    resend: false,
                    used: &[],
                });
            }
        }
        let (rej, mut ok): (Vec<GateSample>, Vec<GateSample>) = out.into_iter().partition(|x| !x.accepted());
        let truncated = rej.len() > limit_rej || ok.len() > limit_acc;
        if ok.len() > limit_acc {
            let rej_v: Vec<i64> = rej.iter().filter(|x| x.pinned_reject()).map(|x| x.ts).collect();
            let pin = |x: &GateSample| x.signal == "PackVoltage" && rej_v.iter().any(|r| (0..=30).contains(&(x.ts - r)));
            let (pinned, rest): (Vec<GateSample>, Vec<GateSample>) = ok.into_iter().partition(pin);
            let room = limit_acc.saturating_sub(pinned.len()).max(1);
            let step = (rest.len() / room).max(1);
            let mut kept = pinned;
            kept.extend(rest.into_iter().step_by(step).take(room));
            ok = kept;
        }
        let (keep, others): (Vec<GateSample>, Vec<GateSample>) = rej.into_iter().partition(GateSample::pinned_reject);
        let tail = limit_rej.saturating_sub(keep.len()).max(1);
        let skip = others.len().saturating_sub(tail);
        let mut samples: Vec<GateSample> = keep.into_iter().chain(others.into_iter().skip(skip)).chain(ok).collect();
        samples.sort_by_key(|x| x.ts);
        let rejected: usize = counts.iter().sum();
        let by_reason: Map<String, Value> = REASONS.iter().zip(counts).map(|(k, n)| (k.to_string(), json!(n))).collect();
        let sj: Vec<Value> = samples.iter().map(GateSample::to_json).collect();
        let json = json!({
            "from_ts": t0, "to_ts": now,
            "scope": "PackVoltage + PackCurrent + charge frames, last 24 h (counts are exact, samples are capped: all recent rejects + an even sample of accepts)",
            "truncated": truncated, "counts": {"accepted": acc, "rejected": rejected, "by_reason": by_reason}, "samples": sj.clone(),
        });
        Ok(Gates { json, samples: sj, accepted: acc, rejected })
    }

    fn soak(&self, c: &Connection, vin: &str, t_from: i64, t_to: i64) -> DR<Vec<SoakWin>> {
        let er = self.num(c, vin, "EnergyRemaining", t_from, t_to, 0)?;
        let volt = self.num(c, vin, "PackVoltage", t_from, t_to, 900)?;
        let soc = self.num(c, vin, "Soc", t_from, t_to, 900)?;
        let gear = self.txt(c, vin, "Gear", t_from, t_to, LOOKBACK)?;
        let chg = self.txt(c, vin, "DetailedChargeState", t_from, t_to, LOOKBACK)?;
        let heat = self.num(c, vin, "BatteryHeaterOn", t_from, t_to, LOOKBACK)?;
        let pre = self.num(c, vin, "PreconditioningEnabled", t_from, t_to, LOOKBACK)?;
        let dfr = self.txt(c, vin, "DefrostMode", t_from, t_to, LOOKBACK)?;
        let sen = self.txt(c, vin, "SentryMode", t_from, t_to, LOOKBACK)?;
        let rs = er.rows(t_from, t_to);
        let mut wins = Vec::new();
        for w in rs.windows(2) {
            let ((a, &e0), (b, &e1)) = (w[0], w[1]);
            if b - a < 3600 {
                continue;
            }
            let (v0, v1) = (volt.f(a, Some(300)), volt.f(b, Some(300)));
            let nonp = gear.between(a, b).iter().any(|g| g != "ShiftStateP");
            let any_num = |s: &Ser<f64>| on_num(s.f(a, None)) || s.between(a, b).iter().any(|x| on_num(Some(*x)));
            let any_txt = |s: &Ser<String>| on_txt(s.s(a, None)) || s.between(a, b).iter().any(|x| on_txt(Some(x)));
            let bucket = if v0.is_none_or(|v| PackVoltageReading::classify(v).contactors_open()) || v1.is_none_or(|v| PackVoltageReading::classify(v).contactors_open()) {
                "open_bus"
            } else if gear.s(a, None) != Some("ShiftStateP") || nonp {
                "trip"
            } else if chg.s(a, None).is_some_and(charging) || chg.between(a, b).iter().any(|x| charging(x)) {
                "charging"
            } else if any_num(&heat) || on_txt(sen.s(a, None)) {
                "heater"
            } else if any_num(&pre) {
                "latched_preconditioning"
            } else if any_txt(&dfr) {
                "defrost"
            } else if e1 > e0 + 0.05 {
                "energy_rose"
            } else {
                "clean"
            };
            wins.push(SoakWin { t0: a, hours: (b - a) as f64 / 3600.0, e0, e1, s0: soc.f(a, None), s1: soc.f(b, None), bucket, sentry: on_txt(sen.s(a, None)) });
        }
        Ok(wins)
    }

    fn morning(&self, c: &Connection, vin: &str, now: i64, live: &Value, gates: &Gates, trips: &[Value]) -> DR<Value> {
        let loc = local(now);
        let mut cut = PrimitiveDateTime::new(loc.date(), Time::from_hms(21, 0, 0).unwrap_or(Time::MIDNIGHT));
        if from_local(cut) > now {
            cut -= Duration::days(1);
        }
        let t_from = from_local(cut);
        let wins = self.soak(c, vin, t_from, now)?;
        let base_wins = self.soak(c, vin, now - 30 * DAY, t_from)?;
        let cl: Vec<&SoakWin> = wins.iter().filter(|w| w.bucket == "clean").collect();
        let hrs = fsum(cl.iter().map(|w| w.hours));
        let kwh = fsum(cl.iter().map(|w| w.e0 - w.e1));
        let bcl: Vec<&SoakWin> = base_wins.iter().filter(|w| w.bucket == "clean").collect();
        let bh = fsum(bcl.iter().map(|w| w.hours));
        let base = (bh > 0.0).then(|| fsum(bcl.iter().map(|w| w.e0 - w.e1)) / bh * 1000.0);
        let nights = bcl.iter().map(|w| local_date(w.t0)).collect::<HashSet<_>>().len();
        let wph = (hrs > 0.0).then(|| kwh / hrs * 1000.0);
        let verdict = match (cl.is_empty(), base, wph) {
            (true, _, _) => "no_clean_window",
            (false, None, _) => "thin_baseline",
            _ if nights < 5 => "thin_baseline",
            (false, Some(b), Some(w)) if w > b * 1.2 => "above_baseline",
            (false, Some(b), Some(w)) if w < b * 0.8 => "below_baseline",
            _ => "typical",
        };
        let dirty = |f: &dyn Fn(&SoakWin) -> bool| fsum(wins.iter().filter(|w| f(w)).map(|w| (w.e0 - w.e1).max(0.0)));
        let attr = json!([
            {"id": "baseline", "label": "Passive baseline (clean windows)", "kwh": round_ties_even(kwh, 3)},
            {"id": "sentry", "label": "Sentry on", "kwh": round_ties_even(dirty(&|w| w.sentry), 3)},
            {"id": "hvac", "label": "Heater / preconditioning / defrost", "kwh": round_ties_even(dirty(&|w| matches!(w.bucket, "heater" | "latched_preconditioning" | "defrost") && !w.sentry), 3)},
            {"id": "wakes", "label": "Wake windows (open-bus endpoint)", "kwh": round_ties_even(dirty(&|w| w.bucket == "open_bus"), 3)},
            {"id": "unexplained", "label": "Other / unexplained", "kwh": round_ties_even(dirty(&|w| matches!(w.bucket, "trip" | "charging" | "energy_rose") && !w.sentry), 3)},
        ]);
        let buckets: Vec<Value> = BUCKETS
            .iter()
            .map(|(id, label, note)| {
                let ws: Vec<&SoakWin> = wins.iter().filter(|w| w.bucket == *id).collect();
                json!({"id": id, "label": label, "windows": ws.len(), "minutes": round_ties_even(fsum(ws.iter().map(|w| w.hours * 60.0)), 1), "note": note})
            })
            .collect();
        let (first, lastw) = (cl.first(), cl.last());
        let funnel = json!({
            "from_ts": t_from, "to_ts": now, "start_soc_pct": rnd_opt(first.and_then(|w| w.s0), 1), "end_soc_pct": rnd_opt(lastw.and_then(|w| w.s1), 1),
            "start_energy_kwh": first.map(|w| round_ties_even(w.e0, 3)), "end_energy_kwh": lastw.map(|w| round_ties_even(w.e1, 3)), "drain_kwh": (!cl.is_empty()).then(|| round_ties_even(kwh, 3)),
            "drain_wh_per_h": rnd_opt(wph, 1), "baseline_30d_wh_per_h": rnd_opt(base, 1), "baseline_n_nights": nights, "verdict": verdict, "windows_total": wins.len(),
            "buckets": buckets, "attribution": attr,
        });
        let ylo = from_local(PrimitiveDateTime::new(loc.date() - Duration::days(1), Time::MIDNIGHT));
        let yhi = from_local(PrimitiveDateTime::new(loc.date(), Time::MIDNIGHT));
        let yt: Vec<Value> = trips
            .iter()
            .filter(|t| t["started_ts"].as_i64().is_some_and(|s| ylo <= s && s < yhi))
            .map(|t| physics::trip_vs_baseline(t, trips))
            .collect();
        let chips = self.anomalies(c, vin, now, gates, live)?;
        let all_clear = chips["all_clear"].as_bool().unwrap_or(false);
        let sc_w = match verdict {
            "typical" => "typical",
            "above_baseline" => "above baseline",
            "below_baseline" => "below baseline",
            "thin_baseline" => "thin baseline",
            _ => "no clean window",
        };
        let soc_v = live["soc_pct"].as_f64().map_or("--".to_string(), |s| format!("{s:.0}"));
        let wph_v = wph.map_or("--".to_string(), |w| format!("{w:.0}"));
        let y_v = yt.first().and_then(|t| t["wh_per_km"].as_f64()).filter(|w| *w != 0.0).map_or("--".to_string(), |w| format!("{w:.0}"));
        let headline = json!([
            {"label": "Battery", "value": soc_v, "unit": "%"},
            {"label": "Overnight soak", "value": wph_v, "unit": format!("Wh/h ({sc_w})")},
            {"label": "Yesterday", "value": y_v, "unit": "Wh/km"},
        ]);
        let ymd = format!("{:04}-{:02}-{:02}", loc.year(), loc.month() as u8, loc.day());
        Ok(json!({
            "generated_ts": now,
            "window": {"from_ts": t_from, "to_ts": now, "label": format!("21:00 -> now, {}", civil_zone_name())},
            "state_now": {"phase": live["phase"], "link": live["link"], "soc_pct": live["soc_pct"], "range_km": live["range_km"], "inside_temp_c": live["inside_temp_c"],
                          "outside_temp_c": live["outside_temp_c"], "band": live["voltage_band"]["band"], "age_sec": live["staleness_sec"]},
            "soak_funnel": funnel, "yesterday_trips": yt, "anomalies_24h": chips,
            "share_card": {
                "title": "Zero-Wake Morning Brief", "subtitle": format!("{} {} {:02}, {}", loc.weekday(), loc.month(), loc.day(), loc.year()), "date_label": ymd,
                "width": 1080, "height": 1350, "filename": format!("contactor-morning-brief-{}.png", ymd.replace('-', "")),
                "alt_text": format!("Morning brief: battery {soc_v}%, overnight soak {sc_w}, {} trip(s) yesterday, {}.", yt.len(), if all_clear { "all clear" } else { "anomalies flagged" }),
                "privacy": {"redacted": true, "vin_display": vehicle_key::mask_vin(vin), "location_label": "Home area hidden", "gps_precision_decimals": 3, "fuzz_radius_km": 0.0},
                "headline": headline,
            },
        }))
    }

    fn anomalies(&self, c: &Connection, vin: &str, now: i64, gates: &Gates, live: &Value) -> DR<Value> {
        let t0 = now - DAY;
        let mut chips: Vec<Value> = Vec::new();
        let mut chip = |id: &str, sev: &str, label: &str, n: i64, detail: String, gate: Option<&str>| {
            chips.push(json!({"id": id, "severity": sev, "label": label, "count": n, "detail": detail, "gate_id": gate}));
        };
        let moving = count(
            c,
            "SELECT count(*) FROM samples v WHERE v.vin=? AND v.name='PackVoltage' AND v.num<200 AND v.ts>? AND COALESCE((SELECT s.num FROM samples s WHERE s.vin=v.vin AND s.name='VehicleSpeed' AND s.ts BETWEEN v.ts-30 AND v.ts ORDER BY s.ts DESC LIMIT 1),0)>1",
            rusqlite::params![vin, t0],
        )?;
        if moving > 0 {
            chip("open_bus_while_moving", "warn", "Open bus while moving", moving, "PackVoltage < 200 V within 30 s of VehicleSpeed > 1".into(), Some("G-BUS"));
        }
        let rs = count(c, "SELECT count(*) FROM samples WHERE vin=? AND name='PackVoltage' AND resend=1 AND ts>?", rusqlite::params![vin, t0])?;
        if rs >= 200 {
            chip("resend_burst", "warn", "Resend burst", rs, "buffered backfill after a link loss (IsResend rows, last 24 h)".into(), Some("G-RESEND"));
        }
        let ev = rows(c, "SELECT ts, body FROM events WHERE vin=? AND kind='connectivity' AND ts>? ORDER BY ts, id", rusqlite::params![vin, t0], |r| {
            Ok((int_at(r, 0)?, txt_of(r.get_ref(1)?).unwrap_or_default()))
        })?;
        let parsed: Option<Vec<(i64, String)>> = ev
            .into_iter()
            .map(|(ts, b)| match serde_json::from_str::<Value>(&b) {
                Ok(Value::Object(m)) => Some((ts, m.get("Status").map_or(String::new(), py_str).to_uppercase())),
                _ => None,
            })
            .collect();
        let blips = parsed.map_or(0, |ev| ev.windows(2).filter(|w| w[0].1 == "CONNECTED" && w[1].1 == "DISCONNECTED" && w[1].0 - w[0].0 <= 5).count() as i64);
        if blips > 0 {
            chip("link_blips_le_5s", "warn", "Link blips (<= 5 s)", blips, "CONNECTED then DISCONNECTED within 5 s".into(), None);
        }
        let unsup = count(c, "SELECT count(*) FROM events WHERE vin=? AND kind='errors' AND ts>? AND body LIKE '%unsupported_field%'", rusqlite::params![vin, t0])?;
        if unsup > 0 {
            chip("unsupported_field_errors", "info", "Unsupported fields", unsup, "the car rejected a configured field".into(), None);
        }
        let n24 = count(c, "SELECT count(*) FROM samples WHERE vin=? AND ts>?", rusqlite::params![vin, t0])?;
        let budget = 10.0 / 30.0 * 0.5 * 150_000.0;
        chip(
            "signals_24h",
            if n24 as f64 > budget { "warn" } else { "info" },
            "Signals stored (24 h)",
            n24,
            format!("vs daily budget {}", budget as i64),
            None,
        );
        if gates.rejected > 0 {
            chip("gate_rejects", "info", "Gate-rejected ticks", gates.rejected as i64, format!("kept {} / rejected {} (see gate_samples)", gates.accepted, gates.rejected), Some("G-BUS"));
        }
        let bad: Vec<String> = live["invariants"].as_array().map_or(Vec::new(), |a| {
            a.iter().filter(|x| x["status"] == "violated").filter_map(|x| x["id"].as_str().map(str::to_string)).collect()
        });
        if !bad.is_empty() {
            chip("invariant_violated", "warn", "Invariant violated", bad.len() as i64, bad.join(", "), None);
        }
        let odo = self.num(c, vin, "Odometer", now - 60 * DAY, now, 0)?;
        let rollbacks = ingest::odometer_rollbacks(&pairs_of(&odo));
        if rollbacks > 0 {
            chip("odometer_rollback", "warn", "Odometer rollback", rollbacks as i64, "Odometer decreased between consecutive samples (last 60 days)".into(), None);
        }
        let warn = chips.iter().any(|x| x["severity"] == "warn");
        if !warn {
            chips.insert(0, json!({"id": "all_clear", "severity": "ok", "label": "All clear", "count": 0, "detail": "no HV/telemetry anomaly in the last 24 h", "gate_id": null}));
        }
        Ok(json!({"all_clear": !warn, "chips": chips}))
    }

    fn charge_section(&self, c: &Connection, vin: &str, now: i64, eps: &Eps, cap: Option<usize>) -> DR<Value> {
        let mut sessions = Vec::new();
        let slice: &[Ep] = match cap {
            Some(n) => {
                let skip = eps.charges.len().saturating_sub(n);
                &eps.charges[skip..]
            }
            None => eps.charges.as_slice(),
        };
        for ch in slice {
            let (t0, t1) = (ch.start, ch.end.unwrap_or(now));
            let ac = self.num(c, vin, "ACChargingPower", t0, t1, 0)?;
            let dc = self.num(c, vin, "DCChargingPower", t0, t1, 0)?;
            let kind = if dc.between(t0, t1).iter().any(|x| *x > 0.0) { "DC" } else { "AC" };
            let rs: Vec<(i64, f64)> = if kind == "DC" { &dc } else { &ac }.rows(t0, t1).into_iter().map(|(t, v)| (t, *v)).collect();
            let soc = self.num(c, vin, "Soc", t0, t1, 3600)?;
            let heat = self.num(c, vin, "BatteryHeaterOn", t0, t1, 3600)?;
            let mx = self.num(c, vin, "ModuleTempMax", t0, t1, 3600)?;
            let mn = self.num(c, vin, "ModuleTempMin", t0, t1, 3600)?;
            let volt = self.num(c, vin, "PackVoltage", t0, t1, 900)?;
            let outs = self.num(c, vin, "OutsideTemp", t0, t1, 3600)?;
            struct S {
                ts: i64,
                soc: Option<f64>,
                kw: f64,
                pack: Option<f64>,
                pre: bool,
                reason: Option<&'static str>,
            }
            let smp: Vec<S> = rs
                .iter()
                .map(|&(t, kw)| {
                    let pre = on_num(heat.f(t, None));
                    let v = volt.f(t, Some(900));
                    let reason = if pre { Some("heater_on") } else if v.is_some_and(|v| PackVoltageReading::classify(v).contactors_open()) { Some("open_contactor_bus") } else { None };
                    let pack = match (mx.f(t, Some(3600)), mn.f(t, Some(3600))) {
                        (Some(a), Some(b)) => Some(round_ties_even((a + b) / 2.0, 1)),
                        _ => None,
                    };
                    S { ts: t, soc: rnd_opt(soc.f(t, Some(3600)), 1), kw: round_ties_even(kw, 2), pack, pre, reason }
                })
                .collect();
            let kws: Vec<f64> = smp.iter().map(|s| s.kw).collect();
            let keep: Vec<bool> = smp.iter().map(|s| s.reason.is_none()).collect();
            let mut dts: Vec<i64> = rs.windows(2).map(|w| w[1].0 - w[0].0).collect();
            dts.sort();
            let dt = if dts.is_empty() { 0 } else { dts[dts.len() / 2] } as f64;
            let pre_s: Vec<&S> = smp.iter().filter(|s| s.pre).collect();
            let peak = first_max(&kws);
            let knee = peak.filter(|(_, p)| *p != 0.0).and_then(|(pi, p)| smp[pi..].iter().find(|s| s.kw < 0.8 * p && s.soc.is_some()).and_then(|s| s.soc));
            let en = self.num(c, vin, if kind == "DC" { "DCChargingEnergyIn" } else { "ACChargingEnergyIn" }, t0, t1, 0)?;
            let counter: Vec<(i64, f64)> = en.rows(t0, t1).into_iter().map(|(t, v)| (t, *v)).collect();
            let added = crate::charge::session_energy(&counter, &rs, t1);
            let lim = self.num(c, vin, "ChargeLimitSoc", t0, t1, DAY)?.f(t1, None);
            let ftypes = self.txt(c, vin, "FastChargerType", t0, t1, 3600)?;
            let fast = ftypes.s(t1, Some((t1 - t0).saturating_add(3600))).filter(|s| !s.is_empty()).map(str::to_string);
            let rated = self.num(c, vin, "RatedRange", t0, t1, 3600)?;
            let r0 = rated.f(t0, Some(3600));
            let r1 = rated.rows(t0, t1).last().map(|(_, v)| **v).or(rated.f(t1, Some(3600)));
            let rated_added = match (r0, r1) {
                (Some(a), Some(b)) => Some(round_ties_even((b - a) * MI, 1)),
                _ => None,
            };
            let soc_rows = soc.rows(t0, t1);
            let start_soc = soc.f(t0, Some(3600)).or(soc_rows.first().map(|(_, v)| **v));
            let end_soc = soc_rows.last().map(|(_, v)| **v).or(soc.f(t1, Some(3600)));
            let raw_avg = crate::charge::time_weighted_kw(&rs);
            let clean_avg = crate::charge::time_weighted_kw_masked(&rs, &keep);
            let preconditioned = !pre_s.is_empty();
            let preheat_minutes = if preconditioned { round_ties_even(pre_s.len() as f64 * dt / 60.0, 1) } else { 0.0 };
            let preheat_kwh = if preconditioned { round_ties_even(fsum(pre_s.iter().map(|s| s.kw)) * dt / 3600.0, 3) } else { 0.0 };
            let smp: Vec<&S> = if smp.len() > 300 { smp.iter().step_by((smp.len() / 300).max(1)).collect() } else { smp.iter().collect() };
            let reached = soc_rows.iter().any(|(_, s)| **s >= 99.5) || end_soc.is_some_and(|s| s >= 99.5);
            sessions.push(json!({
                "session_id": ch.id, "started_ts": t0, "ended_ts": t1, "duration_min": round_ties_even((t1 - t0) as f64 / 60.0, 1),
                "charger_kind": kind, "fast_charger_type": fast,
                "start_soc": rnd_opt(start_soc, 1), "end_soc": rnd_opt(end_soc, 1),
                "energy_added_kwh": added.kwh.map(|v| round_ties_even(v, 3)), "energy_source": added.source,
                "rated_range_added_km": rated_added, "peak_kw": peak.map(|p| round_ties_even(p.1, 2)),
                "avg_kw_raw": rnd_opt(raw_avg, 2), "avg_kw_clean": rnd_opt(clean_avg, 2), "preconditioned": preconditioned,
                "preheat_minutes": preheat_minutes, "preheat_kwh": preheat_kwh, "pack_temp_start_c": smp.iter().find_map(|s| s.pack),
                "outside_temp_c": rnd_opt(outs.f(t0, Some(3600)), 1), "charge_limit_soc": lim, "taper_knee_soc": knee,
                "reached_100": reached, "synthetic": false,
                "samples": smp.iter().map(|s| json!({"ts": s.ts, "t_min": round_ties_even((s.ts - t0) as f64 / 60.0, 2), "soc_pct": s.soc, "power_kw": s.kw, "pack_temp_c": s.pack,
                                                     "preheat": s.pre, "gate_accepted": s.reason.is_none(), "reason": s.reason})).collect::<Vec<_>>(),
            }));
        }
        let full = self.num(c, vin, "Soc", now - 120 * DAY, now, 0)?;
        let t100: Vec<i64> = full.t.iter().zip(&full.v).filter(|(_, v)| **v >= 99.5).map(|(t, _)| *t).collect();
        let last100 = t100.last().copied().filter(|t| *t != 0);
        let days = last100.map(|l| round_ties_even((now - l) as f64 / 86400.0, 2));
        let nom = self.num(c, vin, "NominalFullPackEnergyKwh", now - 60 * DAY, now, 0)?;
        let mut trend: Vec<(i64, f64, Option<f64>)> = Vec::new();
        let mut seen: HashSet<i64> = HashSet::new();
        for (&t, &v) in nom.t.iter().zip(&nom.v) {
            let day = t.div_euclid(DAY);
            if seen.contains(&day) {
                trend.retain(|x| x.0.div_euclid(DAY) != day);
            }
            seen.insert(day);
            let prior = t100.iter().rev().find(|x| **x <= t);
            trend.push((t, round_ties_even(v, 3), prior.map(|p| round_ties_even((t - p) as f64 / 86400.0, 2))));
        }
        let skip = trend.len().saturating_sub(60);
        let status = match days {
            None => "unknown",
            Some(d) if d <= 7.0 => "ok",
            Some(d) if d <= 14.0 => "due",
            Some(_) => "overdue",
        };
        Ok(json!({"sessions": sessions, "lfp_calibration": {
            "last_100pct_ts": last100, "days_since_100pct": days, "recommended_every_days": 7, "status": status,
            "nominal_full_pack_trend": trend[skip..].iter().map(|(t, k, d)| json!({"ts": t, "kwh": k, "days_since_100pct": d})).collect::<Vec<_>>(),
        }}))
    }

    fn lfp_section(&self, c: &Connection, vin: &str, now: i64, raws: &[Raw], volt: &Ser<f64>) -> DR<Value> {
        let t0 = now - 7 * DAY;
        let mx = self.num(c, vin, "BrickVoltageMax", t0, now, 0)?;
        let mn = self.num(c, vin, "BrickVoltageMin", t0, now, 0)?;
        let soc = self.num(c, vin, "Soc", t0, now, 3600)?;
        let cur = self.num(c, vin, "PackCurrent", t0, now, 60)?;
        let pa = self.num(c, vin, "ModuleTempMax", t0, now, 3600)?;
        let pb = self.num(c, vin, "ModuleTempMin", t0, now, 3600)?;
        let outs = self.num(c, vin, "OutsideTemp", t0, now, 3600)?;
        let mnd: HashMap<i64, f64> = mn.t.iter().copied().zip(mn.v.iter().copied()).collect();
        let mut bs: Vec<Value> = Vec::new();
        for (&t, &hi) in mx.t.iter().zip(&mx.v) {
            let (Some(&lo), Some(s), Some(v)) = (mnd.get(&t), soc.f(t, Some(3600)), volt.f(t, Some(300))) else { continue };
            let pack = match (pa.f(t, Some(3600)), pb.f(t, Some(3600))) {
                (Some(a), Some(b)) => Some(round_ties_even((a + b) / 2.0, 1)),
                _ => None,
            };
            let i = cur.f(t, Some(60));
            bs.push(json!({"ts": t, "soc_pct": round_ties_even(s, 1), "pack_temp_c": pack, "outside_temp_c": rnd_opt(outs.f(t, Some(3600)), 1),
                           "spread_mv": round_ties_even((hi - lo) * 1000.0, 2), "load": if i.is_none_or(|i| i.abs() < 2.0) { "rest" } else { "load" }, "bus_v": round_ties_even(v, 1), "gate_ok": v >= HV_FLOOR_V}));
        }
        if bs.len() > 400 {
            bs = stride(&bs, bs.len() / 400);
        }
        let pairs = rows(
            c,
            "SELECT v.ts, v.num, i.num FROM samples v JOIN samples i ON i.vin=v.vin AND i.ts=v.ts AND i.name='PackCurrent' WHERE v.vin=? AND v.name='PackVoltage' AND v.ts>? ORDER BY v.ts LIMIT 40000",
            rusqlite::params![vin, t0],
            |r| Ok((int_at(r, 0)?, num_of(r.get_ref(1)?), num_of(r.get_ref(2)?))),
        )?;
        let mut flat: Vec<(f64, f64, Option<f64>)> = Vec::new();
        let mut prev: Option<(i64, f64, f64)> = None;
        for (ts, v, i) in pairs {
            let (Some(v), Some(i)) = (v.filter(|x| ingest::in_range("PackVoltage", *x)), i.filter(|x| ingest::in_range("PackCurrent", *x))) else {
                prev = None;
                continue;
            };
            if let Some((pt, pv, pi)) = prev {
                if ts - pt <= 10 {
                    flat.push((pv, pi, outs.f(pt, Some(3600))));
                    flat.push((v, i, outs.f(ts, Some(3600))));
                }
            }
            prev = Some((ts, v, i));
        }
        let nom = self.num(c, vin, "NominalFullPackEnergyKwh", t0, now, 30 * DAY)?.f(now, None);
        let wins = physics::regen_windows(raws);
        Ok(json!({
            "baseline": spread_baseline(&bs), "brick_spread": bs,
            "cold_regen": {"windows": wins.iter().map(physics::RegenWindow::to_json).collect::<Vec<_>>(), "by_pack_temp_band": physics::regen_bands(&wins)},
            "nominal_full_pack_kwh": rnd_opt(nom, 3), "pack_resistance": physics::resistance_bands(&flat),
        }))
    }

    fn park_props(&self, c: &Connection, vin: &str, p: &Ep, now: i64, charges: &[Ep]) -> DR<Value> {
        let (t0, t1) = (p.start, p.end.unwrap_or(now));
        let er = self.num(c, vin, "EnergyRemaining", t0, t1, 3600)?;
        let soc = self.num(c, vin, "Soc", t0, t1, 3600)?;
        let vol = self.num(c, vin, "PackVoltage", t0, t1, 3600)?;
        let outs = self.num(c, vin, "OutsideTemp", t0, t1, 3600)?;
        let heat = self.num(c, vin, "BatteryHeaterOn", t0, t1, 3600)?;
        let hv = self.txt(c, vin, "HvacPower", t0, t1, 3600)?;
        let sen = self.txt(c, vin, "SentryMode", t0, t1, 3600)?;
        let inc = charges.iter().any(|ch| ch.start < t1 && ch.end.unwrap_or(now) > t0);
        let (e0, e1) = (er.f(t0, Some(3600)), er.f(t1, Some(3600)));
        let (v0, v1) = (vol.f(t0, Some(3600)), vol.f(t1, Some(3600)));
        let drain = match (e0, e1, inc) {
            (Some(a), Some(b), false) => Some(a - b),
            _ => None,
        };
        let hrs = (t1 - t0) as f64 / 3600.0;
        let (s0, s1) = (soc.f(t0, Some(3600)), soc.f(t1, Some(3600)));
        let seen_num = |s: &Ser<f64>| s.between(t0, t1).iter().any(|x| on_num(Some(*x))) || on_num(s.f(t0, None));
        let seen_txt = |s: &Ser<String>| s.between(t0, t1).iter().any(|x| on_txt(Some(x))) || on_txt(s.s(t0, None));
        Ok(json!({
            "park_id": p.id, "status": if p.end.is_none() { "open" } else { "closed" }, "duration_min": round_ties_even(hrs * 60.0, 1), "start_soc": rnd_opt(s0, 1), "end_soc": rnd_opt(s1, 1),
            "included_charging": inc, "energy_drain_kwh": rnd_opt(drain, 3), "phantom_drain_kwh_per_day": drain.filter(|_| hrs >= 1.0).map(|d| round_ties_even(d / hrs * 24.0, 3)),
            "soc_drop_pct": match (s0, s1) { (Some(a), Some(b)) => Some(round_ties_even(a - b, 1)), _ => None },
            "avg_outside_temp_c": rnd_opt(mean(outs.between(t0, t1)), 1), "pack_voltage_start_v": rnd_opt(v0, 2), "pack_voltage_end_v": rnd_opt(v1, 2),
            "contactor_closed_start": v0.map(|v| !PackVoltageReading::classify(v).contactors_open()), "contactor_closed_end": v1.map(|v| !PackVoltageReading::classify(v).contactors_open()),
            "heater_seen": seen_num(&heat), "hvac_seen": seen_txt(&hv), "sentry_seen": seen_txt(&sen),
        }))
    }

    fn metagraph(&self, c: &Connection, vin: &str, now: i64, eps: &Eps, trips: &HashMap<String, &Value>, charges: &HashMap<String, &Value>) -> DR<Value> {
        let mut nodes: Vec<Value> = Vec::new();
        let mut ids: HashSet<String> = HashSet::new();
        let mut edges: Vec<Value> = Vec::new();
        let add = |nodes: &mut Vec<Value>, ids: &mut HashSet<String>, id: Value, typ: &str, label: String, props: Value, s: Option<i64>, e: Option<i64>| {
            if let Some(sid) = id.as_str() {
                ids.insert(sid.to_string());
            }
            nodes.push(json!({"id": id, "type": typ, "label": label, "started_ts": s, "ended_ts": e, "props": props}));
        };
        let edge = |edges: &mut Vec<Value>, a: &Value, b: &Value, t: &str| edges.push(json!({"from": a, "to": b, "type": t}));
        let vid = json!(format!("vehicle-{}", self.key(c, vin)));
        let car = car_name(vin);
        add(&mut nodes, &mut ids, vid.clone(), "Vehicle", car.label, json!({"vin": vehicle_key::mask_vin(vin), "model": car.model, "factory": car.factory, "hw_version": car.hw}), None, None);
        let fw = rows(c, "SELECT txt, min(ts) FROM samples WHERE vin=? AND name='Version' AND txt IS NOT NULL GROUP BY txt ORDER BY min(ts)", [vin], |r| {
            Ok((txt_of(r.get_ref(0)?).unwrap_or_default(), int_at(r, 1)?))
        })?;
        for (v, ts) in &fw {
            add(&mut nodes, &mut ids, json!(format!("fw-{v}")), "Firmware", v.clone(), json!({"version": v, "first_seen_ts": ts}), Some(*ts), None);
        }
        if let Some((v, _)) = fw.last() {
            edge(&mut edges, &vid, &json!(format!("fw-{v}")), "ON_FIRMWARE");
        }
        let loc = self.loc_ser(c, vin, now - 15 * DAY, now, 0)?;
        let obs = self.weather_obs(c, now - 15 * DAY, now)?;
        let skip = obs.len().saturating_sub(40);
        for (w_ts, w) in &obs[skip..] {
            let oid = w.get("obs_id").cloned().unwrap_or_else(|| json!(format!("wx-{w_ts}")));
            let g = |k: &str| w.get(k).cloned().unwrap_or(Value::Null);
            let label = format!("{} C", py_str(&g("temp_c")));
            let source = w.get("source").map_or("open-meteo".to_string(), py_str);
            let props = json!({"obs_id": oid, "ts": w_ts, "temp_c": g("temp_c"), "apparent_temp_c": g("apparent_temp_c"), "relative_humidity_pct": g("relative_humidity_pct"),
                               "wind_speed_kmh": g("wind_speed_kmh"), "wind_direction_deg": g("wind_direction_deg"), "air_density_kg_m3": g("air_density_kg_m3"),
                               "surface_pressure_hpa": g("surface_pressure_hpa"), "freezing_risk": g("freezing_risk"), "source": source});
            add(&mut nodes, &mut ids, oid.clone(), "WeatherObs", label, props, Some(*w_ts), None);
        }
        let mut allep: Vec<&Ep> = eps.all().filter(|e| e.start >= now - 14 * DAY).collect();
        allep.sort_by_key(|e| e.start);
        let allep: Vec<&Ep> = allep[allep.len().saturating_sub(150)..].to_vec();
        let mut loc_nodes: HashSet<String> = HashSet::new();
        let mut prev: Option<Value> = None;
        for e in &allep {
            let (typ, rel) = match e.kind {
                "Trip" => ("Trip", "TOOK_TRIP"),
                "ParkSession" => ("ParkSession", "PARKED"),
                _ => ("ChargeSession", "CHARGED"),
            };
            let status = if e.end.is_none() { "open" } else { "closed" };
            let props = match typ {
                "Trip" => {
                    let empty = json!({});
                    let t = trips.get(&e.id).copied().unwrap_or(&empty);
                    let g = |k: &str| t.get(k).cloned().unwrap_or(Value::Null);
                    let max_speed = t.get("series").and_then(|s| s.get("speed_kmh")).and_then(Value::as_array).filter(|a| !a.is_empty()).map(|a| {
                        a.iter().filter_map(Value::as_f64).fold(f64::NEG_INFINITY, f64::max)
                    });
                    json!({"trip_id": e.id, "status": status, "distance_km": g("distance_km"), "duration_min": g("duration_min"), "start_soc": g("start_soc"), "end_soc": g("end_soc"),
                           "energy_used_kwh": g("energy_used_kwh"), "energy_source": g("energy_source"), "energy_canonical": t.get("energy_canonical").cloned().unwrap_or(json!(false)),
                           "energy_counters_kwh": g("energy_counters_kwh"), "energy_counter_divergence": g("energy_counter_divergence"), "wh_per_km": g("wh_per_km"), "avg_speed_kmh": g("avg_speed_kmh"), "max_speed_kmh": max_speed,
                           "avg_temp_c": g("avg_temp_c"), "avg_headwind_kmh": g("avg_headwind_kmh"), "avg_crosswind_kmh": null, "planned_arrival_energy_pct": g("planned_arrival_energy_pct"),
                           "last_arrival_energy_pct": g("last_arrival_energy_pct"), "planned_distance_km": g("planned_distance_km"), "planned_duration_min": g("planned_duration_min"),
                           "destination_name": g("destination_name"), "route_line": null, "weather_obs_count": t.get("weather_obs_count").cloned().unwrap_or(json!(0)),
                           "fsd_share": null, "micro": null, "partial_end": null})
                }
                "ParkSession" => self.park_props(c, vin, e, now, &eps.charges)?,
                _ => {
                    let empty = json!({});
                    let s = charges.get(&e.id).copied().unwrap_or(&empty);
                    let g = |k: &str| s.get(k).cloned().unwrap_or(Value::Null);
                    let duration = g("duration_min");
                    let duration_min = if duration.is_null() { json!(round_ties_even((e.end.unwrap_or(now) - e.start) as f64 / 60.0, 1)) } else { duration };
                    json!({"session_id": e.id, "status": status, "end_state": null, "charger_kind": g("charger_kind"), "fast_charger_type": g("fast_charger_type"),
                           "duration_min": duration_min, "start_soc": g("start_soc"), "end_soc": g("end_soc"),
                           "energy_added_kwh": g("energy_added_kwh"), "energy_source": g("energy_source"), "rated_range_added_km": g("rated_range_added_km"),
                           "peak_kw": g("peak_kw"), "avg_kw": g("avg_kw_raw"), "preconditioned": g("preconditioned"),
                           "charge_limit_soc": g("charge_limit_soc")})
                }
            };
            let iso = iso_local(e.start);
            let label = format!("{} {}", e.id.split('-').next().unwrap_or(""), &iso[5..16]);
            let eid = json!(e.id);
            add(&mut nodes, &mut ids, eid.clone(), typ, label, props, Some(e.start), e.end);
            edge(&mut edges, &vid, &eid, rel);
            if let Some(&(la, lo)) = loc.at(e.start, Some(6 * 3600)) {
                let pid = format!("loc-{la:.3}_{lo:.3}");
                if loc_nodes.insert(pid.clone()) {
                    add(&mut nodes, &mut ids, json!(pid), "Location", "Car location".into(), json!({"place_id": pid, "name": "Car location", "kind": "waypoint", "lat": la, "lon": lo, "radius_m": 500.0}), None, None);
                }
                edge(&mut edges, &eid, &json!(pid), if typ == "Trip" { "STARTED_AT" } else { "AT_PLACE" });
            }
            if let Some((wts, w)) = first_min_by(&obs, |o| (o.0 - e.start).abs() as f64) {
                let oid = w.get("obs_id").and_then(Value::as_str);
                if (wts - e.start).abs() <= 7200 && oid.is_some_and(|o| ids.contains(o)) {
                    edge(&mut edges, &eid, &json!(oid), "EXPERIENCED_WEATHER");
                }
            }
            if let Some(p) = &prev {
                edge(&mut edges, &eid, p, "PRECEDED_BY");
            }
            prev = Some(eid);
        }
        for ch in allep.iter().filter(|e| e.kind == "ChargeSession") {
            if let Some(pk) = allep.iter().find(|p| p.kind == "ParkSession" && p.start <= ch.start && p.end.is_none_or(|end| ch.start <= end)) {
                edge(&mut edges, &json!(ch.id), &json!(pk.id), "DURING");
            }
        }
        let types = ["Vehicle", "Firmware", "Location", "WeatherObs", "BatterySnapshot", "ParkSession", "Trip", "ChargeSession"];
        let by_type: Map<String, Value> = types.iter().map(|t| (t.to_string(), json!(nodes.iter().filter(|n| n["type"] == *t).count()))).collect();
        let counts = json!({"nodes": nodes.len(), "edges": edges.len(), "by_type": by_type});
        Ok(json!({
            "scope": "derived from SQLite (episodes re-derived from Gear, DetailedChargeState and charging power, weather_cache, Version); BatterySnapshot nodes are absent in live mode",
            "nodes": nodes, "edges": edges, "counts": counts,
        }))
    }

    fn data_quality(&self, c: &Connection, vin: &str, now: i64, trips: &[Value]) -> DR<Value> {
        let t0 = now - 60 * DAY;
        let horizon = now.saturating_add(ingest::FUTURE_SKEW_S);
        let out_of_range = count(c, &format!("SELECT count(*) FROM samples WHERE vin=? AND ts BETWEEN ? AND ? AND {}", ingest::out_of_range_sql()), rusqlite::params![vin, t0, horizon])?;
        let texts = rows(c, "SELECT num FROM samples WHERE vin=? AND typeof(num) IN ('text','blob') LIMIT 100000", [vin], |r| Ok(num_of(r.get_ref(0)?)))?;
        let non_numeric = texts.iter().filter(|v| v.is_none_or(|x| !x.is_finite())).count();
        let future = count(c, "SELECT count(*) FROM samples WHERE vin=? AND typeof(ts)='integer' AND (ts>? OR ts<?)", rusqlite::params![vin, horizon, ingest::MIN_PLAUSIBLE_TS])?;
        let bad_ts = count(c, "SELECT count(*) FROM samples WHERE vin=? AND typeof(ts)<>'integer'", [vin])?;
        let odo = self.num(c, vin, "Odometer", t0, now, 0)?;
        let quarantined: i64 = trips.iter().filter_map(|t| t["wake_frames_quarantined"].as_i64()).sum();
        Ok(json!({
            "rows_out_of_range": out_of_range, "rows_non_numeric": non_numeric, "rows_implausible_ts": future, "rows_non_integer_ts": bad_ts,
            "wake_frames_quarantined": quarantined, "odometer_rollbacks": ingest::odometer_rollbacks(&pairs_of(&odo)),
            "future_skew_s": ingest::FUTURE_SKEW_S,
        }))
    }

    pub fn snapshot(&self) -> DR<Value> {
        self.check_db()?;
        let now = self.clock.now() as i64;
        let c = self.conn()?;
        let vin = self.pick_vin(&c, now)?;
        let eps = self.episodes(&c, &vin, now)?;
        let (tl, trans, d) = self.timeline(&c, &vin, now, &eps)?;
        let live = self.live_section(&c, &vin, now, &eps, &d, &trans)?;
        let gates = self.gate_section(&c, &vin, now, &d, None)?;
        let mut trips: Vec<Value> = Vec::new();
        let mut raws: Vec<Raw> = Vec::new();
        let skip = eps.trips.len().saturating_sub(25);
        for tr in &eps.trips[skip..] {
            if let Some((t, rw)) = self.physics_trip(&c, &vin, tr, now)? {
                trips.push(t);
                raws.push(rw);
            }
        }
        let cells = physics::repeat_cells(&raws);
        let charge = self.charge_section(&c, &vin, now, &eps, Some(6))?;
        let lfp = self.lfp_section(&c, &vin, now, &raws, &d.volt)?;
        let trips_by: HashMap<String, &Value> = trips.iter().map(|t| (t["trip_id"].as_str().unwrap_or("").to_string(), t)).collect();
        let empty = Vec::new();
        let sess = charge["sessions"].as_array().unwrap_or(&empty);
        let charge_by: HashMap<String, &Value> = sess.iter().map(|s| (s["session_id"].as_str().unwrap_or("").to_string(), s)).collect();
        let mg = self.metagraph(&c, &vin, now, &eps, &trips_by, &charge_by)?;
        let mb = self.morning(&c, &vin, now, &live, &gates, &trips)?;
        let fwv: Option<String> = c
            .query_row("SELECT txt FROM samples WHERE vin=? AND name='Version' AND txt IS NOT NULL ORDER BY ts DESC LIMIT 1", [&vin], |r| Ok(txt_of(r.get_ref(0)?)))
            .optional()?
            .flatten();
        let home = self.home.or_else(|| most_visited(&mg));
        let phys = json!({
            "model": {"mass_kg": physics::MASS, "g": physics::GRAV, "rho_ref_kg_m3": physics::RHO_REF, "drivetrain_eff": physics::ETA, "base_aux_kw": physics::BASE_AUX_W / 1000.0,
                      "fit_method": "least squares on steady gated ticks: P_pack/v = Crr*m*g/eta + 0.5*rho*CdA/eta * v_air^2 (clean = HvacPower Off and BatteryHeaterOn off)",
                      "current_sign": energy::CURRENT_SIGN_LABEL,
                      "notes": "PackCurrent sign is verified on a real drive: negative is discharge, positive is regen. Trip energy is the BMS EnergyRemaining delta; other counters only back it up and trigger the energy_counter_divergence flag. HvacPower is an enum: aux watts are estimates (guess), not measurements."},
            "trips": trips, "repeat_cells": cells, "winter_stack": (-20..25).step_by(5).map(|t| physics::model_stack_wh_km(t as f64)).collect::<Vec<_>>(),
        });
        let quality = self.data_quality(&c, &vin, now, phys["trips"].as_array().map_or(&[][..], Vec::as_slice))?;
        let basename = self.path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let car = car_name(&vin);
        Ok(json!({
            "api_version": super::API_VERSION, "contract": super::CONTRACT, "generated_ts": now, "generated_at": iso_local(now), "tz": civil_zone_name(),
            "source": {"mode": "live", "engine": super::ENGINE, "privacy": true, "synthetic": false, "db_basename": basename, "replay_anchor_ts": null, "data_quality": quality,
                       "vehicle": {"vin": vehicle_key::mask_vin(&vin), "label": car.label, "model": car.model, "firmware": fwv, "home_label": "Home",
                                   "home": home.map(|h| json!({"lat": h.0, "lon": h.1}))},
                       "provenance": {"live": "sqlite", "statechart": "static", "morning_brief": "sqlite_derived", "timeline_24h": "sqlite_derived", "gate_samples": "sqlite",
                                      "physics_trips": "sqlite_derived", "charge_sessions": "sqlite_derived", "lfp_health": "sqlite_derived", "metagraph": "sqlite_derived"}},
            "live": live, "statechart": statechart::statechart(), "morning_brief": mb, "timeline_24h": tl, "gate_samples": gates.json, "physics_trips": phys,
            "charge_sessions": charge, "lfp_health": lfp, "metagraph": mg,
        }))
    }

    pub fn live_tick(&self, since: Option<i64>) -> DR<(Value, Vec<Value>, Vec<Value>)> {
        self.check_db()?;
        let now = self.clock.now() as i64;
        let c = self.conn()?;
        let vin = self.pick_vin(&c, now)?;
        let eps = self.episodes(&c, &vin, now)?;
        let (_, trans, d) = self.timeline(&c, &vin, now, &eps)?;
        let live = self.live_section(&c, &vin, now, &eps, &d, &trans)?;
        let gs = match since {
            Some(s) => self.gate_section(&c, &vin, now, &d, Some(s))?.samples,
            None => Vec::new(),
        };
        let tr = trans.into_iter().filter(|t| since.is_none_or(|s| t["ts"].as_i64().unwrap_or(0) > s)).collect();
        Ok((live, gs, tr))
    }

    pub fn drives(&self, id: Option<&str>) -> DR<Option<Value>> {
        let c = self.conn().map_err(|e| DashError::new("DbUnavailable", e.msg))?;
        let now = self.clock.now() as i64;
        let vin = self.pick_vin(&c, now)?;
        let eps = self.episodes(&c, &vin, now)?;
        let mut drafts = Vec::new();
        for tr in &eps.trips {
            let t1 = tr.end.unwrap_or(now);
            if t1 < tr.start {
                continue;
            }
            let series = self.fleet_series(&c, &vin, tr.start, t1)?;
            drafts.push(super::drives::from_fleet(&tr.id, tr.start, t1, false, series));
        }
        let charge = self.charge_section(&c, &vin, now, &eps, Some(6))?;
        let charges = super::drives::charges_of(charge.get("sessions").unwrap_or(&json!([])));
        let doc = super::drives::timeline(&drafts, &charges, id, "live");
        if let Some(ref d) = doc {
            let text = d.to_string();
            if super::drives::leaks(d) || (vin.len() >= 11 && text.contains(&vin)) {
                return Err(DashError::new("PrivacyLeak", "drives redaction failed"));
            }
        }
        Ok(doc)
    }

    fn fleet_series(&self, c: &Connection, vin: &str, t0: i64, t1: i64) -> DR<super::drives::FleetSeries> {
        let speed = pairs_of(&self.num(c, vin, "VehicleSpeed", t0, t1, 0)?);
        let volts = pairs_of(&self.num(c, vin, "PackVoltage", t0, t1, 0)?);
        let amps = pairs_of(&self.num(c, vin, "PackCurrent", t0, t1, 0)?);
        let grade = pairs_of(&self.num(c, vin, "GradeEstimatePercent", t0, t1, 0)?);
        let loc_ser = self.loc_ser(c, vin, t0, t1, 0)?;
        let loc = loc_ser.t.iter().copied().zip(loc_ser.v.iter().copied()).map(|(ts, (la, lo))| (ts, la, lo)).collect();
        let brake = self.flag_any(c, vin, &["BrakePedal", "BrakePedalPos"], t0, t1)?;
        let steer = self.num_any(c, vin, &["SteeringWheelAngle", "SteeringAngle", "steering_wheel_angle"], t0, t1)?;
        let blink_l = self.flag_any(c, vin, &["BlinkerOnLeft", "LeftBlinker", "TurnSignalLeft", "blinker_on_left"], t0, t1)?;
        let blink_r = self.flag_any(c, vin, &["BlinkerOnRight", "RightBlinker", "TurnSignalRight", "blinker_on_right"], t0, t1)?;
        let hvac = self.txt(c, vin, "HvacPower", t0, t1, 0)?;
        let hvac_on = hvac.t.iter().copied().zip(hvac.v.iter()).map(|(ts, s)| (ts, physics::hvac_heating(s))).collect();
        let heat_n = self.num(c, vin, "BatteryHeaterOn", t0, t1, 0)?;
        let heat = heat_n.t.iter().copied().zip(heat_n.v.iter()).map(|(ts, v)| (ts, *v != 0.0)).collect();
        let er = self.num(c, vin, "EnergyRemaining", t0, t1, 0)?;
        let energy = match (er.v.first().copied(), er.v.last().copied()) {
            (Some(a), Some(b)) if er.v.len() >= 2 && a >= b => Some(a - b),
            _ => None,
        };
        let outs = self.num(c, vin, "OutsideTemp", t0, t1, 0)?;
        let soc = pairs_of(&self.num(c, vin, "Soc", t0, t1, 0)?);
        let pedal = self.num_any(c, vin, &["AcceleratorPedalPosition", "PedalPosition"], t0, t1)?;
        let pack_min = pairs_of(&self.num(c, vin, "ModuleTempMin", t0, t1, 0)?);
        let pack_max = pairs_of(&self.num(c, vin, "ModuleTempMax", t0, t1, 0)?);
        let inside = pairs_of(&self.num(c, vin, "InsideTemp", t0, t1, 0)?);
        let heading = pairs_of(&self.num(c, vin, "GpsHeading", t0, t1, 0)?);
        Ok(super::drives::FleetSeries {
            speed_mph: speed,
            volts,
            amps,
            loc,
            grade_pct: grade,
            brake,
            steer_deg: steer,
            blink_l,
            blink_r,
            hvac_on,
            heat,
            energy_kwh: energy,
            energy_source: if energy.is_some() { "energy_remaining" } else { "pack_integral" }.into(),
            avg_temp_c: mean(&outs.v),
            home: self.home,
            soc,
            pedal,
            pack_min_c: pack_min,
            pack_max_c: pack_max,
            inside_c: inside,
            outside_c: pairs_of(&outs),
            heading_deg: heading,
            headwind_kmh: None,
        })
    }

    fn num_any(&self, c: &Connection, vin: &str, names: &[&str], t0: i64, t1: i64) -> DR<Vec<(i64, f64)>> {
        let mut out = Vec::new();
        for name in names {
            out.extend(pairs_of(&self.num(c, vin, name, t0, t1, 0)?));
        }
        out.sort_by_key(|p| p.0);
        Ok(out)
    }

    fn flag_any(&self, c: &Connection, vin: &str, names: &[&str], t0: i64, t1: i64) -> DR<Vec<(i64, bool)>> {
        let mut out = Vec::new();
        for name in names {
            let rs = rows(
                c,
                "SELECT ts, num, txt FROM samples WHERE vin=? AND name=? AND ts BETWEEN ? AND ? ORDER BY ts",
                rusqlite::params![vin, name, t0, t1],
                |r| Ok((int_at(r, 0)?, num_of(r.get_ref(1)?), txt_of(r.get_ref(2)?))),
            )?;
            for (ts, num, txt) in rs {
                let on = match (num, txt.as_deref()) {
                    (Some(n), _) => n != 0.0,
                    (None, Some(s)) => matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "active"),
                    _ => continue,
                };
                out.push((ts, on));
            }
        }
        out.sort_by_key(|p| p.0);
        Ok(out)
    }

    pub fn consumer_car(&self, omit: bool) -> DR<Value> {
        self.check_db()?;
        let now = self.clock.now() as i64;
        let c = self.conn()?;
        let vin = self.pick_vin(&c, now)?;
        let eps = self.episodes(&c, &vin, now)?;
        let (_, trans, d) = self.timeline(&c, &vin, now, &eps)?;
        let live = self.live_section(&c, &vin, now, &eps, &d, &trans)?;
        let fix = self.latest_fix(&c, &vin, now)?;
        let charging = self.charging_now(&c, &vin, now, &eps, &live)?;
        Ok(super::lab::car_doc(&super::lab::CarIn {
            mode: "live",
            synthetic: false,
            omit,
            as_of_ts: now,
            phase: live["phase"].as_str().unwrap_or("Parked"),
            state_label: live["state_label"].as_str().unwrap_or("Parked"),
            gear: live["gear"].as_str(),
            soc_pct: live["soc_pct"].as_f64(),
            range_km: live["range_km"].as_f64(),
            inside_temp_c: live["inside_temp_c"].as_f64(),
            outside_temp_c: live["outside_temp_c"].as_f64(),
            charging,
            fix: fix.map(|(ts, lat, lon)| super::lab::Fix { ts, lat, lon, label: None }),
            demo_label: None,
        }))
    }

    pub fn consumer_charges(&self, id: Option<&str>, omit: bool) -> DR<Option<Value>> {
        self.check_db()?;
        let now = self.clock.now() as i64;
        let c = self.conn()?;
        let vin = self.pick_vin(&c, now)?;
        let eps = self.episodes(&c, &vin, now)?;
        let charge = self.charge_section(&c, &vin, now, &eps, None)?;
        let mut rows = Vec::new();
        let sessions = charge.get("sessions").and_then(Value::as_array).cloned().unwrap_or_default();
        for session in sessions.iter().rev() {
            let started = session.get("started_ts").and_then(Value::as_i64).unwrap_or(0);
            let alias = super::lab::charge_alias(started);
            let sid = session.get("session_id").and_then(Value::as_str).unwrap_or("");
            if let Some(want) = id {
                let ts = want.strip_prefix("c-").and_then(|s| s.parse::<i64>().ok());
                if want != sid && want != alias && ts != Some(started) {
                    continue;
                }
            }
            let ended = session.get("ended_ts").and_then(Value::as_i64).unwrap_or(now);
            let park = eps.parks.iter().find(|p| p.start <= started && ended <= p.end.unwrap_or(now));
            let (w0, w1) = match park {
                Some(p) => (p.start.min(started), p.end.unwrap_or(ended).max(ended)),
                None => (started, ended),
            };
            let loc = self.loc_ser(&c, &vin, w0.saturating_sub(CHARGE_LOC_SLACK_S), w1.saturating_add(CHARGE_LOC_SLACK_S), 0)?;
            let mid = started + ended.saturating_sub(started) / 2;
            let fix = nearest_fix(&loc.t, &loc.v, mid, started, ended)
                .or_else(|| nearest_fix(&loc.t, &loc.v, mid, w0, w1))
                .or_else(|| slack_fix(&loc.t, &loc.v, started, ended, CHARGE_LOC_SLACK_S));
            let location = super::lab::location_value(omit, fix, None);
            rows.push(super::lab::charge_view(session, &alias, location, false));
        }
        if id.is_some() {
            return Ok(rows.into_iter().next());
        }
        Ok(Some(super::lab::envelope("live", false, omit, "sessions", rows)))
    }

    pub fn consumer_timeline(&self, days: i64, omit: bool) -> DR<Value> {
        self.check_db()?;
        let now = self.clock.now() as i64;
        let c = self.conn()?;
        let vin = self.pick_vin(&c, now)?;
        let cutoff = now - days.saturating_mul(DAY);
        let eps = self.episodes_since(&c, &vin, now, cutoff)?;
        let mut episodes = Vec::new();
        for tr in &eps.trips {
            let end = tr.end.unwrap_or(now);
            if end < cutoff && tr.start < cutoff {
                continue;
            }
            let series = self.fleet_series(&c, &vin, tr.start, end)?;
            let draft = super::drives::from_fleet(&tr.id, tr.start, end, false, series);
            let body = super::drives::response(std::slice::from_ref(&draft), Some(&tr.id), "live").unwrap_or(json!({}));
            let drive = body.get("drive").cloned().unwrap_or(json!({}));
            let mut fields = serde_json::Map::new();
            for k in ["distance_km", "duration_min", "wh_per_km", "top_speed_kmh", "avg_speed_kmh", "start_soc", "end_soc"] {
                if let Some(v) = drive.get(k) {
                    fields.insert(k.to_string(), v.clone());
                }
            }
            if let Some(v) = drive.get("energy_used_kwh") {
                fields.insert("energy_kwh".into(), v.clone());
            }
            fields.insert("energy_source".into(), drive.get("energy_source").cloned().unwrap_or(Value::Null));
            let alias = super::lab::drive_alias(tr.start);
            episodes.push(super::lab::episode(super::lab::Episode { kind: "drive", id: &tr.id, alias: &alias, started: tr.start, ended: tr.end, title: "Drive", place: None, fields, synthetic: false }));
        }
        let charge = self.charge_section(&c, &vin, now, &eps, None)?;
        if let Some(sessions) = charge.get("sessions").and_then(Value::as_array) {
            for session in sessions {
                let started = session.get("started_ts").and_then(Value::as_i64).unwrap_or(0);
                if started < cutoff {
                    continue;
                }
                let ended = session.get("ended_ts").and_then(Value::as_i64);
                let mut fields = serde_json::Map::new();
                for k in ["energy_added_kwh", "energy_source", "start_soc", "end_soc", "peak_kw", "avg_kw_raw", "avg_kw_clean", "charger_kind", "fast_charger_type", "duration_min", "preconditioned", "preheat_minutes"] {
                    if let Some(v) = session.get(k) {
                        fields.insert(k.to_string(), v.clone());
                    }
                }
                let alias = super::lab::charge_alias(started);
                let id = session.get("session_id").and_then(Value::as_str).unwrap_or("").to_string();
                episodes.push(super::lab::episode(super::lab::Episode { kind: "charge", id: &id, alias: &alias, started, ended, title: "Charge", place: None, fields, synthetic: false }));
            }
        }
        for p in &eps.parks {
            let end = p.end.unwrap_or(now);
            if end < cutoff && p.start < cutoff {
                continue;
            }
            let props = self.park_props(&c, &vin, p, now, &eps.charges)?;
            let mut fields = serde_json::Map::new();
            for k in ["duration_min", "start_soc", "end_soc", "energy_drain_kwh", "included_charging"] {
                if let Some(v) = props.get(k) {
                    fields.insert(k.to_string(), v.clone());
                }
            }
            let alias = super::lab::park_alias(p.start);
            episodes.push(super::lab::episode(super::lab::Episode { kind: "park", id: &p.id, alias: &alias, started: p.start, ended: p.end, title: "Parked", place: None, fields, synthetic: false }));
        }
        Ok(super::lab::timeline_doc("live", false, omit, days, episodes))
    }

    pub fn consumer_track(&self, id: &str, omit: bool) -> DR<super::lab::TrackOut> {
        if omit {
            return Ok(super::lab::TrackOut::Omitted);
        }
        self.check_db()?;
        let now = self.clock.now() as i64;
        let c = self.conn()?;
        let vin = self.pick_vin(&c, now)?;
        let eps = self.episodes(&c, &vin, now)?;
        let want_ts = id.strip_prefix("d-").and_then(|s| s.parse::<i64>().ok());
        let Some(tr) = eps.trips.iter().find(|t| t.id == id || want_ts == Some(t.start)) else {
            return Ok(super::lab::TrackOut::Missing);
        };
        let end = tr.end.unwrap_or(now);
        let series = self.fleet_series(&c, &vin, tr.start, end)?;
        let points: Vec<super::lab::TrackPoint> = series
            .loc
            .iter()
            .map(|(ts, la, lo)| super::lab::TrackPoint { lat: *la, lon: *lo, t_s: (*ts - tr.start) as f64 })
            .collect();
        let kept = super::lab::kept_track(&points);
        Ok(super::lab::TrackOut::Ready(super::lab::track_doc("live", false, &tr.id, &super::lab::drive_alias(tr.start), &kept)))
    }

    fn latest_fix(&self, c: &Connection, vin: &str, now: i64) -> DR<Option<(i64, f64, f64)>> {
        let row = c
            .query_row(
                "SELECT ts, lat, lon FROM samples WHERE vin=? AND name='Location' AND lat IS NOT NULL AND lon IS NOT NULL AND ts<=? ORDER BY ts DESC LIMIT 1",
                rusqlite::params![vin, now.saturating_add(ingest::FUTURE_SKEW_S)],
                |r| Ok((int_at(r, 0)?, num_of(r.get_ref(1)?), num_of(r.get_ref(2)?))),
            )
            .optional()?;
        Ok(row.and_then(|(ts, la, lo)| Some((ts, la?, lo?))))
    }

    fn charging_now(&self, c: &Connection, vin: &str, now: i64, eps: &Eps, live: &Value) -> DR<Option<super::lab::ChargingIn>> {
        if live["phase"] != "Charging" {
            return Ok(None);
        }
        let Some(ch) = eps.charges.iter().rev().find(|e| e.contains(now) || e.end.is_none()) else {
            return Ok(None);
        };
        let t1 = ch.end.unwrap_or(now);
        let ac = self.num(c, vin, "ACChargingPower", ch.start, t1, 0)?.f(now, Some(900));
        let dc = self.num(c, vin, "DCChargingPower", ch.start, t1, 0)?.f(now, Some(900));
        let (kind, power) = match (dc.filter(|n| *n > 0.0), ac.filter(|n| *n > 0.0)) {
            (Some(d), _) => ("DC", Some(d)),
            (None, Some(a)) => ("AC", Some(a)),
            _ => {
                if dc.is_some() { ("DC", dc) } else { ("AC", ac) }
            }
        };
        Ok(Some(super::lab::ChargingIn {
            power_kw: power,
            soc_now: live["soc_pct"].as_f64(),
            charger_kind: Some(kind.into()),
            started_ts: ch.start,
        }))
    }
}

const CHARGE_LOC_SLACK_S: i64 = 15 * 60;

fn slack_fix(times: &[i64], vals: &[(f64, f64)], started: i64, ended: i64, slack: i64) -> Option<(f64, f64)> {
    let mut before: Option<(i64, (f64, f64))> = None;
    let mut after: Option<(i64, (f64, f64))> = None;
    for (i, ts) in times.iter().enumerate() {
        if *ts < started && started - ts <= slack && before.as_ref().is_none_or(|(gap, _)| started - ts < *gap) {
            before = Some((started - ts, vals[i]));
        } else if *ts > ended && ts - ended <= slack && after.as_ref().is_none_or(|(gap, _)| ts - ended < *gap) {
            after = Some((*ts - ended, vals[i]));
        }
    }
    before.or(after).map(|(_, v)| v)
}

fn nearest_fix(times: &[i64], vals: &[(f64, f64)], mid: i64, a: i64, b: i64) -> Option<(f64, f64)> {
    let mut best: Option<(i64, (f64, f64))> = None;
    for (i, ts) in times.iter().enumerate() {
        if *ts < a || *ts > b {
            continue;
        }
        let d = (ts - mid).abs();
        if best.as_ref().is_none_or(|(bd, _)| d < *bd) {
            best = Some((d, vals[i]));
        }
    }
    best.map(|(_, v)| v)
}

fn most_visited(mg: &Value) -> Option<(f64, f64)> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for e in mg["edges"].as_array()? {
        let Some(to) = e["to"].as_str().filter(|t| t.starts_with("loc-")) else { continue };
        match counts.iter_mut().find(|(k, _)| *k == to) {
            Some(slot) => slot.1 += 1,
            None => counts.push((to, 1)),
        }
    }
    let mut best: Option<(&str, usize)> = None;
    for (k, n) in counts {
        if best.is_none_or(|(_, b)| n > b) {
            best = Some((k, n));
        }
    }
    let top = best?.0;
    let node = mg["nodes"].as_array()?.iter().find(|n| n["id"] == top)?;
    Some((node["props"]["lat"].as_f64()?, node["props"]["lon"].as_f64()?))
}

fn ser_of(xs: &[Sample]) -> Ser<f64> {
    Ser { t: xs.iter().map(|s| s.ts).collect(), v: xs.iter().map(|s| s.v).collect() }
}

fn pairs_of(s: &Ser<f64>) -> Vec<(i64, f64)> {
    s.t.iter().copied().zip(s.v.iter().copied()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    #[test]
    fn charge_location_comes_from_the_park_and_privacy_omits_it() {
        let path = std::env::temp_dir().join(format!("contactor-lab-loc-{}-1700000000.db", std::process::id()));
        let salt = std::env::temp_dir().join(format!("contactor-lab-loc-salt-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&salt);
        let vin = "LABLOC000000001";
        {
            let db = rusqlite::Connection::open(&path).unwrap();
            crate::store::init_schema(&db).unwrap();
            let put = |ts: i64, name: &str, num: Option<f64>, txt: Option<&str>, lat: Option<f64>, lon: Option<f64>| {
                db.execute(
                    "INSERT INTO samples(vin, ts, name, num, txt, lat, lon, resend, recv_ts) VALUES (?1,?2,?3,?4,?5,?6,?7,0,?2)",
                    params![vin, ts, name, num, txt, lat, lon],
                )
                .unwrap();
            };
            put(1_000, "Gear", None, Some("ShiftStateP"), None, None);
            put(1_100, "Location", None, None, Some(49.5), Some(-84.5));
            put(2_000, "DetailedChargeState", None, Some("DetailedChargeStateCharging"), None, None);
            put(2_000, "DCChargingPower", Some(40.0), None, None, None);
            put(2_000, "Soc", Some(40.0), None, None, None);
            put(2_600, "DetailedChargeState", None, Some("DetailedChargeStateComplete"), None, None);
            put(2_600, "DCChargingPower", Some(0.0), None, None, None);
            put(2_600, "Soc", Some(60.0), None, None, None);
        }
        let live = LiveSource::new(&path, Some(vin.into()), None, Clock::new(Some(3_000)), &salt);
        let doc = live.consumer_charges(None, false).unwrap().unwrap();
        let sessions = doc["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        let loc = &sessions[0]["location"];
        assert!((loc["lat"].as_f64().unwrap() - 49.5).abs() < 1e-6);
        assert!((loc["lon"].as_f64().unwrap() - -84.5).abs() < 1e-6);
        let hidden = live.consumer_charges(None, true).unwrap().unwrap();
        assert!(hidden["sessions"][0]["location"].is_null());
        let body = hidden.to_string();
        assert!(!body.contains("\"lat\""));
        assert!(!body.contains("\"lon\""));
        drop(live);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&salt);
    }

    #[test]
    fn charge_location_uses_the_fix_thirteen_seconds_before_start() {
        let path = std::env::temp_dir().join(format!("contactor-lab-slack-{}-1700000000.db", std::process::id()));
        let salt = std::env::temp_dir().join(format!("contactor-lab-slack-salt-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&salt);
        let vin = "LABSLACK00000001";
        let started = 2_000i64;
        let ended = 2_600i64;
        {
            let db = rusqlite::Connection::open(&path).unwrap();
            crate::store::init_schema(&db).unwrap();
            let put = |ts: i64, name: &str, num: Option<f64>, txt: Option<&str>, lat: Option<f64>, lon: Option<f64>| {
                db.execute(
                    "INSERT INTO samples(vin, ts, name, num, txt, lat, lon, resend, recv_ts) VALUES (?1,?2,?3,?4,?5,?6,?7,0,?2)",
                    params![vin, ts, name, num, txt, lat, lon],
                )
                .unwrap();
            };
            put(1_000, "Gear", None, Some("ShiftStateD"), None, None);
            put(started - 13, "Location", None, None, Some(49.5), Some(-84.5));
            put(started, "Gear", None, Some("ShiftStateP"), None, None);
            put(started, "DetailedChargeState", None, Some("DetailedChargeStateCharging"), None, None);
            put(started, "DCChargingPower", Some(40.0), None, None, None);
            put(started, "Soc", Some(40.0), None, None, None);
            put(ended, "DetailedChargeState", None, Some("DetailedChargeStateComplete"), None, None);
            put(ended, "DCChargingPower", Some(0.0), None, None, None);
            put(ended, "Soc", Some(60.0), None, None, None);
            put(ended + 57, "Location", None, None, Some(49.51), Some(-84.2));
        }
        let live = LiveSource::new(&path, Some(vin.into()), None, Clock::new(Some(ended + 120)), &salt);
        let doc = live.consumer_charges(None, false).unwrap().unwrap();
        let sessions = doc["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 1);
        let loc = &sessions[0]["location"];
        assert!((loc["lat"].as_f64().unwrap() - 49.5).abs() < 1e-6);
        assert!((loc["lon"].as_f64().unwrap() - -84.5).abs() < 1e-6);
        let hidden = live.consumer_charges(None, true).unwrap().unwrap();
        assert!(hidden["sessions"][0]["location"].is_null());
        assert!(!hidden.to_string().contains("\"lat\""));
        drop(live);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&salt);
    }

    #[test]
    fn vehicle_label_comes_from_the_vin_decoder() {
        let vin = crate::vin::synthetic("7SAYGDET", 'V', 'A');
        let named = car_name(&vin);
        assert_eq!(named.model, "Model Y");
        assert_eq!(named.label, "Model Y");
        assert!(named.factory.contains("Austin"));
        assert_eq!(named.hw, "unknown");
        let blank = car_name("not-a-vin");
        assert_eq!(blank.model, "Tesla");
        assert_eq!(blank.label, "Tesla");
        assert_eq!(blank.factory, "unknown");
        assert_eq!(blank.hw, "unknown");
        assert!(spread_baseline(&[]).is_null());
        let _pin = crate::dash::util::pin_zone(crate::dash::util::CivilZone::toronto());
        let measured = spread_baseline(&[json!({"ts": 1_765_552_020_i64, "gate_ok": true, "load": "rest", "spread_mv": 2.0})]);
        assert_eq!(measured["source"], "measured");
        assert_eq!(measured["spread_mv"], json!(2.0));
        assert_eq!(measured["date_label"], "2025-12-12");
        assert_ne!(measured["source"], "brief_dec11");
    }

    #[test]
    fn implausible_timestamps_are_counted_for_the_selected_vehicle_only() {
        let path = std::env::temp_dir().join(format!("contactor-lab-ts-{}.db", std::process::id()));
        let salt = std::env::temp_dir().join(format!("contactor-lab-ts-salt-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&salt);
        let now = 1_700_000_000_i64;
        let mine = "LABTS0000000001";
        let other = "LABTS0000000002";
        {
            let db = rusqlite::Connection::open(&path).unwrap();
            crate::store::init_schema(&db).unwrap();
            let put = |vin: &str, ts: i64, name: &str| {
                db.execute("INSERT INTO samples(vin, ts, name, num, txt, lat, lon, resend, recv_ts) VALUES (?1,?2,?3,1,NULL,NULL,NULL,0,?2)", params![vin, ts, name]).unwrap();
            };
            put(mine, now, "Gear");
            put(mine, 100, "Odometer");
            put(mine, now + 1_000, "Soc");
            put(other, 50, "PackVoltage");
            put(other, 60, "PackCurrent");
            put(other, now + 100_000, "Soc");
        }
        let live = LiveSource::new(&path, Some(mine.into()), None, Clock::new(Some(now)), &salt);
        let snap = live.snapshot().unwrap();
        assert_eq!(snap["source"]["data_quality"]["rows_implausible_ts"], json!(2));
        assert!(snap["morning_brief"].get("wake_cost_usd").is_none());
        drop(live);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&salt);
    }
}
