use super::ingest::{self, HOME_TRIM_M};
use super::physics::{self, Trace};
use super::util::*;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

const DASH_BIAS: f64 = 1.029;
const SPEED_CAP_MS: f64 = 39.5;
const PLAYBACK_STEP_S: f64 = 1.0;
const MAX_SAMPLES: usize = 20_000;
const HARD_DECEL_MPS2: f64 = -3.5;
const AX_GLITCH_MPS2: f64 = -21.4;

#[derive(Clone)]
struct Raw {
    t_s: f64,
    v_ms: f64,
    p_w: f64,
    lat: Option<f64>,
    lon: Option<f64>,
    east: Option<f64>,
    north: Option<f64>,
    elev: Option<f64>,
    grade: Option<f64>,
    brake: bool,
    steer: Option<f64>,
    blink_l: bool,
    blink_r: bool,
    hvac_on: bool,
    heat: bool,
}

#[derive(Clone)]
struct Tick {
    t_s: f64,
    v_ms: f64,
    p_w: f64,
    east_m: f64,
    north_m: f64,
    z_m: f64,
    grade_pct: f64,
    brake: bool,
    steer: Option<f64>,
    blink_l: bool,
    blink_r: bool,
    hvac_on: bool,
    heat: bool,
    interpolated: bool,
}

struct Ev {
    t_s: f64,
    decel: f64,
    v_ms: f64,
}

pub struct Draft {
    id: String,
    started_ts: i64,
    ended_ts: i64,
    synthetic: bool,
    energy_kwh: Option<f64>,
    energy_source: String,
    avg_temp_c: Option<f64>,
    distance_m: f64,
    top_mps: f64,
    recorded_step_s: Option<f64>,
    ticks: Vec<Tick>,
    events: Vec<Ev>,
    blink_measured: bool,
    grade_measured: bool,
    signals: Vec<Signal>,
    headwind_kmh: Option<f64>,
}

struct Signal {
    id: &'static str,
    kind: &'static str,
    unit: &'static str,
    source: &'static str,
    held: bool,
    points: Vec<(f64, f64)>,
}

pub struct SeiFix {
    pub ts: i64,
    pub v_ms: Option<f64>,
    pub steer_deg: Option<f64>,
    pub brake: Option<bool>,
    pub blink_l: Option<bool>,
    pub blink_r: Option<bool>,
    pub east_m: Option<f64>,
    pub north_m: Option<f64>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
}

pub struct FleetSeries {
    pub speed_mph: Vec<(i64, f64)>,
    pub volts: Vec<(i64, f64)>,
    pub amps: Vec<(i64, f64)>,
    pub loc: Vec<(i64, f64, f64)>,
    pub grade_pct: Vec<(i64, f64)>,
    pub brake: Vec<(i64, bool)>,
    pub steer_deg: Vec<(i64, f64)>,
    pub blink_l: Vec<(i64, bool)>,
    pub blink_r: Vec<(i64, bool)>,
    pub hvac_on: Vec<(i64, bool)>,
    pub heat: Vec<(i64, bool)>,
    pub energy_kwh: Option<f64>,
    pub energy_source: String,
    pub avg_temp_c: Option<f64>,
    pub home: Option<(f64, f64)>,
    pub sei: Vec<SeiFix>,
    pub soc: Vec<(i64, f64)>,
    pub pedal: Vec<(i64, f64)>,
    pub pack_min_c: Vec<(i64, f64)>,
    pub pack_max_c: Vec<(i64, f64)>,
    pub inside_c: Vec<(i64, f64)>,
    pub outside_c: Vec<(i64, f64)>,
    pub heading_deg: Vec<(i64, f64)>,
    pub headwind_kmh: Option<f64>,
}

pub fn leaks(v: &Value) -> bool {
    crate::critical_events::leaks_identity(v) || banned_key(v)
}

pub fn canonical_id(list: &Value, want: &str) -> Option<String> {
    let rows = list.get("drives")?.as_array()?;
    if let Some(ts) = want.strip_prefix("d-").and_then(|s| s.parse::<i64>().ok()) {
        return rows.iter().find(|d| d["kind"] == "drive" && d["started_ts"].as_i64() == Some(ts)).and_then(|d| d["id"].as_str().map(str::to_string));
    }
    if let Some(ts) = want.strip_prefix("c-").and_then(|s| s.parse::<i64>().ok()) {
        return rows.iter().find(|d| d["kind"] == "charge" && d["started_ts"].as_i64() == Some(ts)).and_then(|d| d["id"].as_str().map(str::to_string));
    }
    rows.iter().any(|d| d["id"].as_str() == Some(want)).then(|| want.to_string())
}

pub fn from_fixture(fx: &Value, id: Option<&str>) -> Option<Value> {
    let drafts = fixture_drafts(fx);
    let charges = charges_of(fx.get("charge_sessions").and_then(|c| c.get("sessions")).unwrap_or(&json!([])));
    timeline(&drafts, &charges, id, "replay")
}

pub fn from_fleet(id: &str, t0: i64, t1: i64, synthetic: bool, series: FleetSeries) -> Draft {
    let (raws, blink_measured, grade_measured) = fleet_raws(&series, t0, t1);
    let signals = fleet_signals(&series, t0);
    let headwind_kmh = series.headwind_kmh;
    assemble(Built {
        id: id.to_string(),
        t0,
        t1,
        synthetic,
        source: series.energy_source,
        energy_kwh: series.energy_kwh,
        avg_temp_c: series.avg_temp_c,
        home: series.home,
        blink_measured,
        grade_measured,
        raws,
        signals,
        headwind_kmh,
    })
}

pub struct ChargeStop {
    pub id: String,
    pub started_ts: i64,
    pub ended_ts: i64,
    pub charger_kind: String,
    pub fast_charger_type: Option<String>,
    pub peak_kw: Option<f64>,
    pub avg_kw: Option<f64>,
    pub avg_kw_clean: Option<f64>,
    pub energy_added_kwh: Option<f64>,
    pub energy_source: Option<String>,
    pub start_soc: Option<f64>,
    pub end_soc: Option<f64>,
    pub rated_range_added_km: Option<f64>,
    pub synthetic: bool,
}

pub fn charges_of(sessions: &Value) -> Vec<ChargeStop> {
    sessions.as_array().map(|a| a.iter().filter_map(charge_stop).collect()).unwrap_or_default()
}

pub fn response(drafts: &[Draft], id: Option<&str>, mode: &str) -> Option<Value> {
    timeline(drafts, &[], id, mode)
}

pub fn timeline(drafts: &[Draft], charges: &[ChargeStop], id: Option<&str>, mode: &str) -> Option<Value> {
    let ordered = ordered(drafts);
    match id {
        None => Some(list_doc(&ordered, charges, mode)),
        Some(want) => {
            if let Some(c) = charges.iter().find(|c| c.id == want) {
                return Some(charge_detail(c, mode));
            }
            ordered.iter().copied().find(|d| d.id == want).map(|d| detail_doc(d, &ordered, mode))
        }
    }
}

pub fn sei_fix(ts: i64, body: &str) -> Option<SeiFix> {
    let v: Value = serde_json::from_str(body).ok()?;
    let obj = v.as_object()?;
    let blink_l = obj.get("blinker_on_left").and_then(as_flag);
    let blink_r = obj.get("blinker_on_right").and_then(as_flag);
    let v_ms = obj.get("vehicle_speed_mps").and_then(Value::as_f64).filter(|n| n.is_finite());
    let steer = obj.get("steering_wheel_angle").and_then(Value::as_f64).filter(|n| n.is_finite());
    let brake = obj.get("brake_applied").and_then(as_flag);
    let lat = first_num(obj, &["latitude_deg", "latitude", "lat"]);
    let lon = first_num(obj, &["longitude_deg", "longitude", "lon", "lng"]);
    let east = obj.get("east_m").and_then(Value::as_f64).filter(|n| n.is_finite());
    let north = obj.get("north_m").and_then(Value::as_f64).filter(|n| n.is_finite());
    if blink_l.is_none() && blink_r.is_none() && v_ms.is_none() && steer.is_none() && east.is_none() && lat.is_none() {
        return None;
    }
    Some(SeiFix { ts, v_ms, steer_deg: steer, brake, blink_l, blink_r, east_m: east, north_m: north, lat, lon })
}

fn as_flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "on" | "active" => Some(true),
            "0" | "false" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn first_num(obj: &Map<String, Value>, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| obj.get(*k).and_then(Value::as_f64).filter(|n| n.is_finite()))
}

fn banned_key(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, child)| {
            matches!(
                k.as_str(),
                "home" | "destination" | "destination_name" | "poi" | "address" | "place" | "route_line" | "email" | "phone"
            ) || banned_key(child)
        }),
        Value::Array(a) => a.iter().any(banned_key),
        _ => false,
    }
}

fn ordered(drafts: &[Draft]) -> Vec<&Draft> {
    let mut v: Vec<&Draft> = drafts.iter().collect();
    v.sort_by(|a, b| b.started_ts.cmp(&a.started_ts).then(b.id.cmp(&a.id)));
    v
}

fn list_doc(drafts: &[&Draft], charges: &[ChargeStop], mode: &str) -> Value {
    let mut rows: Vec<Value> = drafts.iter().map(|d| drive_body(d, drafts)).chain(charges.iter().map(charge_body)).collect();
    rows.sort_by(|a, b| {
        let ka = (a["started_ts"].as_i64().unwrap_or(0), a["id"].as_str().unwrap_or(""));
        let kb = (b["started_ts"].as_i64().unwrap_or(0), b["id"].as_str().unwrap_or(""));
        kb.cmp(&ka)
    });
    json!({
        "privacy": true,
        "mode": mode,
        "coordinates": "relative_meters_only",
        "strip_m": HOME_TRIM_M,
        "drives": rows,
    })
}

fn detail_doc(d: &Draft, drafts: &[&Draft], mode: &str) -> Value {
    let (samples, columns, thinned, playback_step) = playback(d);
    json!({
        "privacy": true,
        "mode": mode,
        "coordinates": "relative_meters_only",
        "strip_m": HOME_TRIM_M,
        "ends_stripped": true,
        "thinned": thinned,
        "playback_step_s": num(playback_step, 3),
        "drive": drive_body(d, drafts),
        "columns": columns,
        "samples": samples,
        "signals": signal_doc(d, &samples),
    })
}

fn signal_doc(d: &Draft, samples: &[Value]) -> Vec<Value> {
    let lo = samples.first().and_then(|s| s.get("t_s")).and_then(Value::as_f64);
    let hi = samples.last().and_then(|s| s.get("t_s")).and_then(Value::as_f64);
    let Some((lo, hi)) = lo.zip(hi) else { return Vec::new() };
    let mut out = Vec::new();
    for s in &d.signals {
        if let Some(v) = one_signal(s, lo, hi) {
            out.push(v);
        }
    }
    if let Some(w) = d.headwind_kmh.filter(|n| n.is_finite()) {
        out.push(json!({
            "id": "headwind_kmh",
            "kind": "inferred",
            "unit": "km/h",
            "source": "weather",
            "held": true,
            "samples": [{"t_s": rnd(lo, 3), "v": rnd(w, 2)}, {"t_s": rnd(hi, 3), "v": rnd(w, 2)}],
        }));
    }
    out
}

fn one_signal(s: &Signal, lo: f64, hi: f64) -> Option<Value> {
    let samples: Vec<Value> = s
        .points
        .iter()
        .filter(|(t, v)| v.is_finite() && *t + 1e-6 >= lo && *t <= hi + 1e-6)
        .map(|(t, v)| json!({"t_s": rnd(*t, 3), "v": rnd(*v, 3)}))
        .collect();
    if samples.len() < 2 {
        return None;
    }
    let mut body = json!({
        "id": s.id,
        "kind": s.kind,
        "unit": s.unit,
        "held": s.held,
        "samples": samples,
    });
    if !s.source.is_empty() {
        body["source"] = json!(s.source);
    }
    Some(body)
}

fn fleet_signals(series: &FleetSeries, t0: i64) -> Vec<Signal> {
    let mut out = Vec::new();
    push_measured(&mut out, "soc_pct", "%", &series.soc, t0);
    push_measured(&mut out, "pedal_pct", "%", &series.pedal, t0);
    push_measured(&mut out, "pack_min_c", "C", &series.pack_min_c, t0);
    push_measured(&mut out, "pack_max_c", "C", &series.pack_max_c, t0);
    push_measured(&mut out, "inside_c", "C", &series.inside_c, t0);
    push_measured(&mut out, "outside_c", "C", &series.outside_c, t0);
    push_measured(&mut out, "heading_deg", "deg", &series.heading_deg, t0);
    out
}

fn push_measured(out: &mut Vec<Signal>, id: &'static str, unit: &'static str, pairs: &[(i64, f64)], t0: i64) {
    let points = rel_points(pairs, t0);
    if points.len() < 2 {
        return;
    }
    out.push(Signal { id, kind: "telemetry", unit, source: "", held: false, points });
}

fn rel_points(pairs: &[(i64, f64)], t0: i64) -> Vec<(f64, f64)> {
    let mut pts: Vec<(f64, f64)> = pairs.iter().filter(|p| p.1.is_finite()).map(|p| ((p.0 - t0) as f64, p.1)).collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    pts.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-4);
    pts
}

fn drive_body(d: &Draft, peers: &[&Draft]) -> Value {
    let dist_km = d.distance_m / 1000.0;
    let dur_min = (d.ended_ts - d.started_ts).max(0) as f64 / 60.0;
    let wh = ingest::per_km(d.energy_kwh, dist_km);
    let avg = (dur_min > 0.0 && d.distance_m > 0.0).then(|| d.distance_m / 1000.0 / (dur_min / 60.0));
    let (regen_j, friction_j) = brake_split(&d.ticks);
    let kept = strip_ends(&d.ticks);
    let (lo, hi) = (kept.first().map(|t| t.t_s), kept.last().map(|t| t.t_s));
    let events: Vec<Value> = d
        .events
        .iter()
        .map(|e| {
            let published = lo.zip(hi).is_some_and(|(a, b)| a - 1e-6 <= e.t_s && e.t_s <= b + 1e-6);
            json!({
                "kind": "hard_brake",
                "t_s": rnd(e.t_s, 2),
                "decel_mps2": rnd(e.decel, 2),
                "speed_kmh": rnd(e.v_ms * 3.6, 1),
                "published": published,
            })
        })
        .collect();
    let base = baseline(wh, d, peers);
    let loss = loss_view(&d.ticks);
    let notes = notes(d, wh, &base, &loss, regen_j, friction_j, &events);
    let summary = summary_line(dist_km, dur_min, wh, &base, events.len());
    json!({
        "id": d.id,
        "alias": crate::dash::lab::drive_alias(d.started_ts),
        "kind": "drive",
        "started_ts": d.started_ts,
        "ended_ts": d.ended_ts,
        "started_at": iso_local(d.started_ts),
        "distance_km": rnd(dist_km, 2),
        "duration_min": rnd(dur_min, 1),
        "energy_used_kwh": num_opt(d.energy_kwh, 3),
        "energy_source": d.energy_source,
        "wh_per_km": num_opt(wh, 1),
        "avg_temp_c": num_opt(d.avg_temp_c, 1),
        "top_speed_kmh": rnd(d.top_mps * 3.6, 1),
        "avg_speed_kmh": num_opt(avg, 1),
        "regen_kwh": rnd(regen_j / 3.6e6, 3),
        "friction_kwh": rnd(friction_j / 3.6e6, 3),
        "losses": loss,
        "baseline": base,
        "events": events,
        "notes": notes,
        "summary": summary,
        "track": if kept.len() >= 2 { "published" } else { "withheld" },
        "synthetic": d.synthetic,
        "recorded_step_s": num_opt(d.recorded_step_s, 3),
        "blinkers": if d.blink_measured { "telemetry" } else { "inferred" },
        "grade": if d.grade_measured { "telemetry" } else { "inferred" },
    })
}

fn playback(d: &Draft) -> (Vec<Value>, Value, bool, f64) {
    let kept = strip_ends(&d.ticks);
    let dense = densify(&kept, PLAYBACK_STEP_S);
    let (capped, thinned) = cap_samples(dense, MAX_SAMPLES);
    let samples = sample_json(&capped);
    let step = median_step(&capped).unwrap_or(0.0);
    let columns = columns(d, &capped);
    (samples, columns, thinned, step)
}

fn columns(d: &Draft, samples: &[Tick]) -> Value {
    let mut calculated = vec!["t_s", "v_dash_ms", "p_wheel_w", "x_m", "y_m", "z_m", "brake", "regen"];
    let mut inferred = vec!["heading_rad"];
    if d.grade_measured {
        calculated.push("grade_pct");
    } else {
        inferred.push("grade_pct");
    }
    if samples.iter().any(|s| s.steer.is_some()) {
        calculated.push("steering_deg");
    }
    if d.blink_measured {
        calculated.push("blinker_on_left");
        calculated.push("blinker_on_right");
    } else {
        inferred.push("blinker_on_left");
        inferred.push("blinker_on_right");
    }
    json!({"calculated": calculated, "inferred": inferred})
}

fn sample_json(ticks: &[Tick]) -> Vec<Value> {
    let mut prev = (0.0_f64, 0.0_f64);
    ticks
        .iter()
        .map(|t| {
            let de = t.east_m - prev.0;
            let dn = t.north_m - prev.1;
            let heading = if de.hypot(dn) > 0.2 { de.atan2(dn) } else { 0.0 };
            prev = (t.east_m, t.north_m);
            let v = t.v_ms.clamp(0.0, SPEED_CAP_MS);
            json!({
                "t_s": rnd(t.t_s, 3),
                "v_dash_ms": rnd(v * DASH_BIAS, 4),
                "p_wheel_w": rnd(t.p_w, 2),
                "x_m": rnd(t.east_m, 2),
                "y_m": rnd(t.north_m, 2),
                "z_m": rnd(t.z_m, 2),
                "grade_pct": rnd(t.grade_pct, 3),
                "heading_rad": rnd(heading, 4),
                "steering_deg": num_opt(t.steer, 2),
                "brake": t.brake,
                "regen": t.p_w < -50.0,
                "accel": t.p_w > 500.0 && !t.brake,
                "blinker_on_left": t.blink_l,
                "blinker_on_right": t.blink_r,
                "interpolated": t.interpolated,
            })
        })
        .collect()
}

fn notes(d: &Draft, wh: Option<f64>, base: &Value, loss: &Value, regen_j: f64, friction_j: f64, events: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    if regen_j > 1.0 || friction_j > 1.0 {
        lines.push(format!("Regen returned {:.2} kWh to the pack and friction braking took {:.2} kWh.", regen_j / 3.6e6, friction_j / 3.6e6));
    } else if d.blink_measured || d.ticks.iter().any(|t| t.brake) {
        lines.push("Pedal samples are present and this drive did not put meaningful energy through the friction brakes.".into());
    } else {
        lines.push("No brake-pedal samples in this drive, so the friction share is only what the deceleration implies.".into());
    }
    if loss["aero_wh_km"].is_number() {
        lines.push(format!(
            "Aero used {} Wh/km, grade and kinetic change {} Wh/km, cabin and pack heat {} Wh/km.",
            shown(&loss["aero_wh_km"]),
            shown(&loss["grade_wh_km"]),
            shown(&loss["hvac_wh_km"])
        ));
    }
    if let Some(text) = base["note"].as_str() {
        lines.push(text.to_string());
    }
    if events.is_empty() {
        lines.push("No hard braking under 3.5 m/s².".into());
    } else {
        let worst = events.iter().min_by(|a, b| cmp_num(&a["decel_mps2"], &b["decel_mps2"]));
        if let Some(ev) = worst {
            lines.push(format!(
                "{} hard brake{}, strongest {} m/s² from {} km/h at {} into the drive.",
                events.len(),
                if events.len() == 1 { "" } else { "s" },
                shown(&ev["decel_mps2"]),
                shown(&ev["speed_kmh"]),
                clock(ev["t_s"].as_f64().unwrap_or(0.0))
            ));
        }
    }
    if wh.is_none() && d.distance_m < 1000.0 {
        lines.push("Distance is under 1 km, so Wh/km is withheld.".into());
    }
    lines
}

fn summary_line(dist_km: f64, dur_min: f64, wh: Option<f64>, base: &Value, brakes: usize) -> String {
    let wh_s = wh.map(|w| format!("{:.0} Wh/km", w)).unwrap_or_else(|| "Wh/km withheld".into());
    let cmp = base["verdict"].as_str().unwrap_or("no_baseline");
    let cmp_s = match cmp {
        "below_usual" => "under the usual",
        "above_usual" => "over the usual",
        "typical" => "in line with the usual",
        "thin_baseline" => "thin baseline",
        _ => "no baseline yet",
    };
    let brake_s = if brakes == 0 { "no hard braking".to_string() } else { format!("{brakes} hard brake{}", if brakes == 1 { "" } else { "s" }) };
    format!("{:.1} km in {:.0} min, {wh_s}, {cmp_s}, {brake_s}", dist_km, dur_min)
}

fn baseline(wh: Option<f64>, d: &Draft, peers: &[&Draft]) -> Value {
    let others: Vec<f64> = peers.iter().filter(|p| p.id != d.id).filter_map(|p| ingest::per_km(p.energy_kwh, p.distance_m / 1000.0)).collect();
    let (verdict, note, usual, delta) = match (wh, others.len()) {
        (_, 0) => ("no_baseline", "No other drive yet, so this one does not get a usual-efficiency comparison.".to_string(), None, None),
        (Some(w), 1) => {
            let u = others[0];
            ("thin_baseline", format!("Only one other drive ({:.0} Wh/km) is on file, so the comparison is thin.", u), Some(u), Some(w - u))
        }
        (Some(w), n) => {
            let mut xs = others.clone();
            let u = median(&mut xs).unwrap_or(w);
            let gap = w - u;
            let verdict = if gap < -8.0 { "below_usual" } else if gap > 8.0 { "above_usual" } else { "typical" };
            let note = match verdict {
                "below_usual" => format!("{:.0} Wh/km under the usual {:.0} Wh/km across {n} other drives.", gap.abs(), u),
                "above_usual" => format!("{:.0} Wh/km over the usual {:.0} Wh/km across {n} other drives.", gap, u),
                _ => format!("Within 8 Wh/km of the usual {:.0} Wh/km across {n} other drives.", u),
            };
            (verdict, note, Some(u), Some(gap))
        }
        (None, _) => ("no_baseline", "This drive has no Wh/km figure, so it is left out of the usual comparison.".to_string(), None, None),
    };
    json!({
        "usual_wh_per_km": num_opt(usual, 1),
        "delta_wh_per_km": num_opt(delta, 1),
        "verdict": verdict,
        "peers": others.len(),
        "note": note,
    })
}

fn loss_view(ticks: &[Tick]) -> Value {
    if ticks.len() < 3 {
        return json!({"aero_wh_km": null, "grade_wh_km": null, "hvac_wh_km": null, "rolling_wh_km": null});
    }
    let mut tr = Trace::default();
    for t in ticks {
        tr.t.push(t.t_s);
        tr.v.push(t.v_ms);
        tr.p.push(t.p_w);
        tr.h.push(t.z_m);
        tr.rho.push(physics::RHO_REF);
        tr.vw.push(0.0);
        tr.hvac.push(if t.hvac_on { "On".into() } else { "Off".into() });
        tr.heat.push(t.heat);
        tr.lat.push(0.0);
        tr.lon.push(0.0);
    }
    let hv: Vec<f64> = ticks.iter().map(|t| physics::est_aux_w(if t.hvac_on { "On" } else { "Off" }, t.heat)).collect();
    let (dec, _) = physics::decompose(&tr, &hv);
    let Some(dec) = dec else {
        return json!({"aero_wh_km": null, "grade_wh_km": null, "hvac_wh_km": null, "rolling_wh_km": null});
    };
    let aero = dec["aero_still_air_ref"].as_f64().unwrap_or(0.0) + dec["aero_air_density_delta"].as_f64().unwrap_or(0.0) + dec["aero_headwind_delta"].as_f64().unwrap_or(0.0);
    json!({
        "aero_wh_km": rnd(aero, 2),
        "grade_wh_km": dec["grade_kinetic_net"].clone(),
        "hvac_wh_km": dec["hvac_pack_heat"].clone(),
        "rolling_wh_km": dec["rolling"].clone(),
    })
}

fn brake_split(ticks: &[Tick]) -> (f64, f64) {
    let mut regen = 0.0;
    let mut friction = 0.0;
    for w in ticks.windows(2) {
        let dt = w[1].t_s - w[0].t_s;
        if dt <= 0.0 || dt > 120.0 {
            continue;
        }
        let p = 0.5 * (w[0].p_w + w[1].p_w);
        if p < 0.0 {
            regen += -p * dt;
        }
        let a = (w[1].v_ms - w[0].v_ms) / dt;
        if (w[0].brake || w[1].brake) && a < -0.3 {
            let demand = physics::MASS * (-a) * 0.5 * (w[0].v_ms + w[1].v_ms);
            friction += (demand - (-p).max(0.0)).max(0.0) * dt;
        }
    }
    (regen, friction)
}

struct Built {
    id: String,
    t0: i64,
    t1: i64,
    synthetic: bool,
    source: String,
    energy_kwh: Option<f64>,
    avg_temp_c: Option<f64>,
    home: Option<(f64, f64)>,
    blink_measured: bool,
    grade_measured: bool,
    raws: Vec<Raw>,
    signals: Vec<Signal>,
    headwind_kmh: Option<f64>,
}

fn assemble(built: Built) -> Draft {
    let distance_m = speed_distance(&built.raws);
    let top_mps = built.raws.iter().map(|r| r.v_ms).fold(0.0_f64, f64::max);
    let recorded_step_s = median_raw(&built.raws);
    let events = hard_events(&built.raws);
    let kept: Vec<Raw> = built.raws.iter().filter(|r| outside_home(r, built.home)).cloned().collect();
    let mut ticks = to_ticks(&kept);
    if !built.blink_measured {
        infer_blinks(&mut ticks);
    }
    let (energy_kwh, energy_source) = match built.energy_kwh.filter(|e| e.is_finite()) {
        Some(e) => (Some(e), if built.source.is_empty() { "energy_remaining".to_string() } else { built.source }),
        None => (integral_kwh(&ticks).or_else(|| integral_raw(&built.raws)), "pack_integral".to_string()),
    };
    Draft {
        id: built.id,
        started_ts: built.t0,
        ended_ts: built.t1,
        synthetic: built.synthetic,
        energy_kwh,
        energy_source,
        avg_temp_c: built.avg_temp_c,
        distance_m,
        top_mps,
        recorded_step_s,
        ticks,
        events,
        blink_measured: built.blink_measured,
        grade_measured: built.grade_measured,
        signals: built.signals,
        headwind_kmh: built.headwind_kmh,
    }
}

fn outside_home(r: &Raw, home: Option<(f64, f64)>) -> bool {
    let Some(h) = home else { return true };
    match (r.lat, r.lon) {
        (Some(la), Some(lo)) => !within_m((la, lo), h, HOME_TRIM_M),
        _ => true,
    }
}

fn fleet_raws(s: &FleetSeries, t0: i64, t1: i64) -> (Vec<Raw>, bool, bool) {
    let sei_dt = median_i64(s.sei.iter().map(|x| x.ts));
    let fleet_dt = median_i64(s.speed_mph.iter().map(|x| x.0));
    let sei_n = s.sei.iter().filter(|x| x.v_ms.is_some() && (x.lat.is_some() || x.east_m.is_some())).count();
    let use_sei = sei_n >= 8 && sei_dt.is_some_and(|d| fleet_dt.is_none_or(|f| d < f * 0.8));
    let blink_measured = !s.blink_l.is_empty() || !s.blink_r.is_empty() || s.sei.iter().any(|x| x.blink_l.is_some() || x.blink_r.is_some());
    let grade_measured = !s.grade_pct.is_empty();
    let raws = if use_sei { raws_from_sei(s, t0, t1) } else { raws_from_fleet(s, t0, t1) };
    (raws, blink_measured, grade_measured)
}

fn raws_from_fleet(s: &FleetSeries, t0: i64, t1: i64) -> Vec<Raw> {
    let mut times = BTreeSet::new();
    for ts in s.speed_mph.iter().map(|p| p.0).chain(s.loc.iter().map(|p| p.0)).chain(s.brake.iter().map(|p| p.0)).chain(s.steer_deg.iter().map(|p| p.0)).chain(s.blink_l.iter().map(|p| p.0)).chain(s.blink_r.iter().map(|p| p.0)) {
        if (t0..=t1).contains(&ts) {
            times.insert(ts);
        }
    }
    let mut out = Vec::new();
    for ts in times {
        let Some(mph) = hold_f(&s.speed_mph, ts, 30) else { continue };
        let v_ms = mph * MI / 3.6;
        if !v_ms.is_finite() || v_ms < 0.0 {
            continue;
        }
        let p_w = pack_w(s, ts);
        let (lat, lon) = loc_at(&s.loc, ts).map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
        let sei = nearest_sei(&s.sei, ts);
        let blink_l = hold_b(&s.blink_l, ts, 5).unwrap_or(false) || sei.and_then(|f| f.blink_l).unwrap_or(false);
        let blink_r = hold_b(&s.blink_r, ts, 5).unwrap_or(false) || sei.and_then(|f| f.blink_r).unwrap_or(false);
        let steer = hold_f(&s.steer_deg, ts, 5).or_else(|| sei.and_then(|f| f.steer_deg));
        let brake = hold_b(&s.brake, ts, 5).unwrap_or(false) || sei.and_then(|f| f.brake).unwrap_or(false);
        out.push(Raw {
            t_s: (ts - t0) as f64,
            v_ms,
            p_w,
            lat,
            lon,
            east: None,
            north: None,
            elev: None,
            grade: hold_f(&s.grade_pct, ts, 30),
            brake,
            steer,
            blink_l,
            blink_r,
            hvac_on: hold_b(&s.hvac_on, ts, 180).unwrap_or(false),
            heat: hold_b(&s.heat, ts, 180).unwrap_or(false),
        });
    }
    out
}

fn raws_from_sei(s: &FleetSeries, t0: i64, t1: i64) -> Vec<Raw> {
    let mut out = Vec::new();
    for f in &s.sei {
        if f.ts < t0 || f.ts > t1 {
            continue;
        }
        let Some(v_ms) = f.v_ms.filter(|v| v.is_finite() && *v >= 0.0) else { continue };
        out.push(Raw {
            t_s: (f.ts - t0) as f64,
            v_ms,
            p_w: pack_w(s, f.ts),
            lat: f.lat,
            lon: f.lon,
            east: f.east_m,
            north: f.north_m,
            elev: None,
            grade: hold_f(&s.grade_pct, f.ts, 30),
            brake: f.brake.or_else(|| hold_b(&s.brake, f.ts, 5)).unwrap_or(false),
            steer: f.steer_deg.or_else(|| hold_f(&s.steer_deg, f.ts, 5)),
            blink_l: f.blink_l.unwrap_or(false),
            blink_r: f.blink_r.unwrap_or(false),
            hvac_on: hold_b(&s.hvac_on, f.ts, 180).unwrap_or(false),
            heat: hold_b(&s.heat, f.ts, 180).unwrap_or(false),
        });
    }
    out
}

fn pack_w(s: &FleetSeries, ts: i64) -> f64 {
    match (hold_f(&s.volts, ts, 30), hold_f(&s.amps, ts, 30)) {
        (Some(v), Some(a)) => crate::energy::pack_power_w(v, a),
        _ => 0.0,
    }
}

fn nearest_sei(sei: &[SeiFix], ts: i64) -> Option<&SeiFix> {
    if sei.is_empty() {
        return None;
    }
    let i = sei.partition_point(|s| s.ts <= ts);
    let mut best: Option<&SeiFix> = None;
    for cand in [i.checked_sub(1), Some(i)].into_iter().flatten() {
        if let Some(s) = sei.get(cand) {
            let age = (s.ts - ts).abs();
            if age <= 1 && best.is_none_or(|b| age < (b.ts - ts).abs()) {
                best = Some(s);
            }
        }
    }
    best
}

fn hold_f(xs: &[(i64, f64)], t: i64, max_age: i64) -> Option<f64> {
    let i = xs.partition_point(|p| p.0 <= t);
    let (ts, v) = *xs.get(i.checked_sub(1)?)?;
    (t - ts <= max_age && v.is_finite()).then_some(v)
}

fn hold_b(xs: &[(i64, bool)], t: i64, max_age: i64) -> Option<bool> {
    let i = xs.partition_point(|p| p.0 <= t);
    let (ts, v) = *xs.get(i.checked_sub(1)?)?;
    (t - ts <= max_age).then_some(v)
}

fn loc_at(xs: &[(i64, f64, f64)], t: i64) -> Option<(f64, f64)> {
    if xs.is_empty() {
        return None;
    }
    let i = xs.partition_point(|p| p.0 <= t);
    if i == 0 {
        let (ts, la, lo) = xs[0];
        return (ts >= t && ts - t <= 15).then_some((la, lo));
    }
    if i >= xs.len() {
        let (ts, la, lo) = xs[xs.len() - 1];
        return (t - ts <= 15).then_some((la, lo));
    }
    let (t0, a0, b0) = xs[i - 1];
    let (t1, a1, b1) = xs[i];
    if t1 - t0 > 60 {
        let age0 = t - t0;
        let age1 = t1 - t;
        if age0 <= 15 && age0 <= age1 {
            return Some((a0, b0));
        }
        if age1 <= 15 {
            return Some((a1, b1));
        }
        return None;
    }
    let dt = (t1 - t0) as f64;
    if dt <= 0.0 {
        return Some((a0, b0));
    }
    let u = ((t - t0) as f64 / dt).clamp(0.0, 1.0);
    Some((a0 + (a1 - a0) * u, b0 + (b1 - b0) * u))
}

fn to_ticks(rows: &[Raw]) -> Vec<Tick> {
    let origin = rows.iter().find_map(|r| r.lat.zip(r.lon));
    let elev0 = rows.iter().find_map(|r| r.elev);
    let mut z = 0.0;
    let mut prev: Option<(f64, f64, f64)> = None;
    let mut out: Vec<Tick> = Vec::new();
    for r in rows {
        let placed = place(r, origin);
        let Some((east, north)) = placed else { continue };
        let grade = if let Some(g) = r.grade {
            g
        } else if let (Some(e0), Some(e1), Some((t0, e_prev, n_prev))) = (elev0, r.elev, prev) {
            let ds = (east - e_prev).hypot(north - n_prev);
            if ds > 1.0 && r.t_s > t0 { (e1 - e0 - z) / ds * 100.0 } else { 0.0 }
        } else {
            0.0
        };
        if let Some((t0, e0, n0)) = prev {
            let ds = (east - e0).hypot(north - n0);
            if r.elev.is_some() {
                z = r.elev.unwrap_or(elev0.unwrap_or(0.0)) - elev0.unwrap_or(0.0);
            } else if r.t_s > t0 {
                z += grade / 100.0 * ds;
            }
        }
        prev = Some((r.t_s, east, north));
        if let Some(last) = out.last() {
            if r.t_s <= last.t_s + 1e-4 {
                continue;
            }
        }
        out.push(Tick {
            t_s: r.t_s,
            v_ms: r.v_ms,
            p_w: if r.p_w.is_finite() { r.p_w } else { 0.0 },
            east_m: east,
            north_m: north,
            z_m: z,
            grade_pct: if grade.is_finite() { grade } else { 0.0 },
            brake: r.brake,
            steer: r.steer.filter(|s| s.is_finite()),
            blink_l: r.blink_l,
            blink_r: r.blink_r,
            hvac_on: r.hvac_on,
            heat: r.heat,
            interpolated: false,
        });
    }
    out
}

fn place(r: &Raw, origin: Option<(f64, f64)>) -> Option<(f64, f64)> {
    if let (Some(o), Some(la), Some(lo)) = (origin, r.lat, r.lon) {
        return Some(enu(o, (la, lo)));
    }
    match (r.east, r.north) {
        (Some(e), Some(n)) if e.is_finite() && n.is_finite() => Some((e, n)),
        _ => None,
    }
}

fn enu(origin: (f64, f64), p: (f64, f64)) -> (f64, f64) {
    const R: f64 = 6_378_137.0;
    let lat0 = origin.0.to_radians();
    let east = (p.1 - origin.1).to_radians() * R * lat0.cos();
    let north = (p.0 - origin.0).to_radians() * R;
    (east, north)
}

fn strip_ends(ticks: &[Tick]) -> Vec<Tick> {
    if ticks.len() < 2 {
        return Vec::new();
    }
    let s = arc(ticks);
    let total = *s.last().unwrap_or(&0.0);
    if total < HOME_TRIM_M * 2.0 {
        return Vec::new();
    }
    let mut kept: Vec<Tick> = ticks
        .iter()
        .enumerate()
        .filter(|(i, _)| s[*i] + 1e-6 >= HOME_TRIM_M && s[*i] <= total - HOME_TRIM_M + 1e-6)
        .map(|(_, t)| t.clone())
        .collect();
    if let Some(first) = kept.first().cloned() {
        for t in &mut kept {
            t.east_m -= first.east_m;
            t.north_m -= first.north_m;
            t.z_m -= first.z_m;
        }
    }
    kept
}

fn arc(ticks: &[Tick]) -> Vec<f64> {
    let mut s = Vec::with_capacity(ticks.len());
    s.push(0.0);
    for i in 1..ticks.len() {
        let de = ticks[i].east_m - ticks[i - 1].east_m;
        let dn = ticks[i].north_m - ticks[i - 1].north_m;
        s.push(s[i - 1] + de.hypot(dn));
    }
    s
}

fn densify(ticks: &[Tick], step: f64) -> Vec<Tick> {
    if ticks.len() < 2 || median_step(ticks).is_none_or(|d| d <= step * 1.25) {
        return ticks.to_vec();
    }
    let mut out = vec![ticks[0].clone()];
    for w in ticks.windows(2) {
        let dt = w[1].t_s - w[0].t_s;
        if dt <= step * 1.25 {
            push_later(&mut out, w[1].clone());
            continue;
        }
        let n = (dt / step).floor() as i32;
        for k in 1..n {
            let u = (k as f64) * step / dt;
            if u >= 1.0 {
                break;
            }
            push_later(&mut out, lerp(&w[0], &w[1], u));
        }
        push_later(&mut out, w[1].clone());
    }
    out
}

fn push_later(out: &mut Vec<Tick>, t: Tick) {
    if out.last().is_none_or(|p| t.t_s > p.t_s + 1e-4) {
        out.push(t);
    }
}

fn lerp(a: &Tick, b: &Tick, u: f64) -> Tick {
    let mix = |x: f64, y: f64| x + (y - x) * u;
    Tick {
        t_s: mix(a.t_s, b.t_s),
        v_ms: mix(a.v_ms, b.v_ms),
        p_w: mix(a.p_w, b.p_w),
        east_m: mix(a.east_m, b.east_m),
        north_m: mix(a.north_m, b.north_m),
        z_m: mix(a.z_m, b.z_m),
        grade_pct: mix(a.grade_pct, b.grade_pct),
        brake: a.brake,
        steer: match (a.steer, b.steer) {
            (Some(x), Some(y)) => Some(mix(x, y)),
            (Some(x), None) => Some(x),
            (None, Some(y)) => Some(y),
            _ => None,
        },
        blink_l: a.blink_l,
        blink_r: a.blink_r,
        hvac_on: a.hvac_on,
        heat: a.heat,
        interpolated: true,
    }
}

fn cap_samples(ticks: Vec<Tick>, max: usize) -> (Vec<Tick>, bool) {
    if ticks.len() <= max || max < 2 {
        return (ticks, false);
    }
    let last = ticks.len() - 1;
    let mut out = Vec::with_capacity(max);
    for i in 0..max {
        let idx = i * last / (max - 1);
        push_later(&mut out, ticks[idx].clone());
    }
    (out, true)
}

fn infer_blinks(ticks: &mut [Tick]) {
    if ticks.len() < 3 {
        return;
    }
    let mut yaw = vec![0.0; ticks.len()];
    for i in 1..ticks.len() {
        let de = ticks[i].east_m - ticks[i - 1].east_m;
        let dn = ticks[i].north_m - ticks[i - 1].north_m;
        yaw[i] = if de.hypot(dn) > 0.5 { de.atan2(dn) } else { yaw[i - 1] };
    }
    for i in 1..ticks.len() {
        let dt = (ticks[i].t_s - ticks[i - 1].t_s).max(1e-3);
        let mut d = yaw[i] - yaw[i - 1];
        while d > std::f64::consts::PI {
            d -= 2.0 * std::f64::consts::PI;
        }
        while d < -std::f64::consts::PI {
            d += 2.0 * std::f64::consts::PI;
        }
        let rate = d / dt;
        if ticks[i].v_ms < 4.0 || (rate.abs() < 0.08 && d.abs() < 0.18) {
            continue;
        }
        let until = ticks[i].t_s + 2.0;
        let right = rate > 0.0;
        for t in ticks.iter_mut().skip(i) {
            if t.t_s > until {
                break;
            }
            if right {
                t.blink_r = true;
            } else {
                t.blink_l = true;
            }
        }
    }
}

fn speed_distance(raws: &[Raw]) -> f64 {
    let mut d = 0.0;
    for w in raws.windows(2) {
        let dt = w[1].t_s - w[0].t_s;
        if dt > 0.0 && dt < 120.0 {
            d += 0.5 * (w[0].v_ms + w[1].v_ms) * dt;
        }
    }
    d
}

fn integral_kwh(ticks: &[Tick]) -> Option<f64> {
    let mut j = 0.0;
    let mut n = 0;
    for w in ticks.windows(2) {
        let dt = w[1].t_s - w[0].t_s;
        if dt <= 0.0 || dt > 120.0 {
            continue;
        }
        j += 0.5 * (w[0].p_w + w[1].p_w) * dt;
        n += 1;
    }
    (n > 0 && j.is_finite()).then_some(j / 3.6e6)
}

fn integral_raw(raws: &[Raw]) -> Option<f64> {
    let mut j = 0.0;
    let mut n = 0;
    for w in raws.windows(2) {
        let dt = w[1].t_s - w[0].t_s;
        if dt <= 0.0 || dt > 120.0 {
            continue;
        }
        j += 0.5 * (w[0].p_w + w[1].p_w) * dt;
        n += 1;
    }
    (n > 0 && j.is_finite()).then_some(j / 3.6e6)
}

fn hard_events(raws: &[Raw]) -> Vec<Ev> {
    let mut peaks: Vec<Ev> = Vec::new();
    for w in raws.windows(2) {
        let dt = w[1].t_s - w[0].t_s;
        if dt <= 0.0 || dt > 15.0 {
            continue;
        }
        let a = (w[1].v_ms - w[0].v_ms) / dt;
        if a >= HARD_DECEL_MPS2 || (a - AX_GLITCH_MPS2).abs() <= 0.05 {
            continue;
        }
        let ev = Ev { t_s: w[1].t_s, decel: a, v_ms: w[0].v_ms };
        if let Some(prev) = peaks.last_mut() {
            if ev.t_s - prev.t_s <= 2.5 {
                if ev.decel < prev.decel {
                    *prev = ev;
                }
                continue;
            }
        }
        peaks.push(ev);
    }
    peaks
}

fn median_step(ticks: &[Tick]) -> Option<f64> {
    let mut xs: Vec<f64> = ticks.windows(2).map(|w| w[1].t_s - w[0].t_s).filter(|d| *d > 0.0).collect();
    median(&mut xs)
}

fn median_raw(raws: &[Raw]) -> Option<f64> {
    let mut xs: Vec<f64> = raws.windows(2).map(|w| w[1].t_s - w[0].t_s).filter(|d| *d > 0.0).collect();
    median(&mut xs)
}

fn median_i64(it: impl Iterator<Item = i64>) -> Option<f64> {
    let mut xs: Vec<i64> = it.collect();
    xs.sort_unstable();
    xs.dedup();
    if xs.len() < 2 {
        return None;
    }
    let mut d: Vec<f64> = xs.windows(2).map(|w| (w[1] - w[0]) as f64).filter(|d| *d > 0.0).collect();
    median(&mut d)
}

fn median(xs: &mut [f64]) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = xs.len();
    if n % 2 == 1 { Some(xs[n / 2]) } else { Some(0.5 * (xs[n / 2 - 1] + xs[n / 2])) }
}

fn charge_stop(v: &Value) -> Option<ChargeStop> {
    let id = v.get("session_id").and_then(Value::as_str)?.to_string();
    let started_ts = v.get("started_ts").and_then(Value::as_i64)?;
    let ended_ts = v.get("ended_ts").and_then(Value::as_i64).unwrap_or(started_ts);
    let num = |k: &str| v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
    Some(ChargeStop {
        id,
        started_ts,
        ended_ts,
        charger_kind: v.get("charger_kind").and_then(Value::as_str).unwrap_or("AC").to_string(),
        fast_charger_type: v.get("fast_charger_type").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string),
        peak_kw: num("peak_kw"),
        avg_kw: num("avg_kw").or_else(|| num("avg_kw_raw")),
        avg_kw_clean: num("avg_kw_clean"),
        energy_added_kwh: num("energy_added_kwh"),
        energy_source: v.get("energy_source").and_then(Value::as_str).map(str::to_string),
        start_soc: num("start_soc"),
        end_soc: num("end_soc"),
        rated_range_added_km: num("rated_range_added_km"),
        synthetic: v.get("synthetic").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn charge_body(c: &ChargeStop) -> Value {
    let dur = (c.ended_ts - c.started_ts).max(0) as f64 / 60.0;
    json!({
        "id": c.id,
        "alias": crate::dash::lab::charge_alias(c.started_ts),
        "kind": "charge",
        "started_ts": c.started_ts,
        "ended_ts": c.ended_ts,
        "started_at": iso_local(c.started_ts),
        "duration_min": rnd(dur, 1),
        "charger_kind": c.charger_kind,
        "fast_charger_type": c.fast_charger_type,
        "peak_kw": num_opt(c.peak_kw, 2),
        "avg_kw": num_opt(c.avg_kw, 2),
        "avg_kw_clean": num_opt(c.avg_kw_clean, 2),
        "energy_added_kwh": num_opt(c.energy_added_kwh, 3),
        "energy_source": c.energy_source,
        "start_soc": num_opt(c.start_soc, 1),
        "end_soc": num_opt(c.end_soc, 1),
        "rated_range_added_km": num_opt(c.rated_range_added_km, 1),
        "summary": charge_summary(c, dur),
        "notes": charge_notes(c, dur),
        "synthetic": c.synthetic,
    })
}

fn charge_detail(c: &ChargeStop, mode: &str) -> Value {
    json!({
        "privacy": true,
        "mode": mode,
        "kind": "charge",
        "coordinates": "relative_meters_only",
        "strip_m": HOME_TRIM_M,
        "ends_stripped": false,
        "charge": charge_body(c),
        "samples": [],
    })
}

fn charger_label(raw: &str) -> &str {
    raw.strip_prefix("FastCharger").filter(|s| !s.is_empty()).unwrap_or(raw)
}

fn charge_summary(c: &ChargeStop, dur_min: f64) -> String {
    let typ = c.fast_charger_type.as_deref().map(charger_label).unwrap_or("");
    let type_bit = if typ.is_empty() { String::new() } else { format!(" {typ}") };
    let soc = match (c.start_soc, c.end_soc) {
        (Some(a), Some(b)) => format!("{a:.1}% to {b:.1}%"),
        _ => "session".into(),
    };
    let kwh = c.energy_added_kwh.map(|k| format!("{k:.1} kWh")).unwrap_or_else(|| "energy withheld".into());
    let avg = c.avg_kw.map(|k| format!(", {k:.0} kW average")).unwrap_or_default();
    format!("{}{type_bit} charge, {soc}, {kwh} in {dur_min:.0} min{avg}", c.charger_kind)
}

fn charge_notes(c: &ChargeStop, dur_min: f64) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("{} charge from {} to {}, {:.0} min.", c.charger_kind, iso_local(c.started_ts), iso_local(c.ended_ts), dur_min));
    if let (Some(a), Some(b)) = (c.start_soc, c.end_soc) {
        lines.push(format!("State of charge {a:.1}% to {b:.1}%."));
    }
    match c.energy_source.as_deref() {
        Some("reported") => lines.push("Energy is the charging counter from its plug-in reset, baseline 0, through the last counter reading.".into()),
        Some("calculated") => lines.push("Energy is the charging counter from its plug-in reset, baseline 0, plus power integrated after the last counter reading.".into()),
        _ => {
            if c.energy_added_kwh.is_some() {
                lines.push(format!("Energy added {} kWh.", shown(&json!(c.energy_added_kwh.unwrap_or(0.0)))));
            }
        }
    }
    if let Some(k) = c.peak_kw {
        let avg = c.avg_kw.map(|a| format!(", time-weighted average {a:.1} kW")).unwrap_or_default();
        lines.push(format!("Peak {k:.1} kW{avg}. The average includes battery-heater samples."));
    }
    if let Some(clean) = c.avg_kw_clean {
        lines.push(format!("Clean average {clean:.1} kW excludes battery-heater samples."));
    }
    if let Some(kind) = c.fast_charger_type.as_deref() {
        lines.push(format!("Charger type {}.", charger_label(kind)));
    }
    if let Some(km) = c.rated_range_added_km {
        lines.push(format!("Rated range added {km:.1} km."));
    }
    lines
}

fn fixture_drafts(fx: &Value) -> Vec<Draft> {
    let trips = fx.get("physics_trips").and_then(|p| p.get("trips")).and_then(Value::as_array);
    let Some(trips) = trips else { return Vec::new() };
    trips.iter().filter_map(fixture_trip).collect()
}

fn fixture_trip(trip: &Value) -> Option<Draft> {
    let id = trip.get("trip_id").and_then(Value::as_str)?;
    let t0 = trip.get("started_ts").and_then(Value::as_i64).unwrap_or(0);
    let series = trip.get("series")?;
    let n = series.get("t_s").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
    let mut raws = Vec::new();
    for i in 0..n {
        let t_s = at(series, "t_s", i)?;
        let v_ms = at(series, "speed_kmh", i).unwrap_or(0.0) / 3.6;
        let p_w = at(series, "power_kw", i).unwrap_or(0.0) * 1000.0;
        let lat = at(series, "lat", i);
        let lon = at(series, "lon", i);
        let elev = at(series, "elevation_m", i);
        let heat = series.get("heater_on").and_then(|v| v.get(i)).and_then(Value::as_bool).unwrap_or(false);
        raws.push(Raw {
            t_s,
            v_ms: v_ms.max(0.0),
            p_w,
            lat,
            lon,
            east: None,
            north: None,
            elev,
            grade: None,
            brake: false,
            steer: None,
            blink_l: false,
            blink_r: false,
            hvac_on: heat,
            heat,
        });
    }
    let t1 = trip.get("ended_ts").and_then(Value::as_i64).unwrap_or(t0 + raws.last().map(|r| r.t_s as i64).unwrap_or(0));
    let energy = trip.get("energy_used_kwh").and_then(Value::as_f64);
    let temp = trip.get("avg_temp_c").and_then(Value::as_f64);
    let grade_measured = raws.iter().any(|r| r.elev.is_some());
    let mut signals = Vec::new();
    if let Some(points) = paired(series, "t_s", "soc_pct") {
        signals.push(Signal { id: "soc_pct", kind: "telemetry", unit: "%", source: "", held: false, points });
    }
    let headwind = trip.get("avg_headwind_kmh").and_then(Value::as_f64).filter(|n| n.is_finite());
    Some(assemble(Built {
        id: id.to_string(),
        t0,
        t1,
        synthetic: true,
        source: "fixture".into(),
        energy_kwh: energy,
        avg_temp_c: temp,
        home: None,
        blink_measured: false,
        grade_measured,
        raws,
        signals,
        headwind_kmh: headwind,
    }))
}

fn paired(series: &Value, t_key: &str, v_key: &str) -> Option<Vec<(f64, f64)>> {
    let ts = series.get(t_key)?.as_array()?;
    let vs = series.get(v_key)?.as_array()?;
    if ts.len() != vs.len() || ts.len() < 2 {
        return None;
    }
    let mut out = Vec::new();
    for i in 0..ts.len() {
        let (Some(t), Some(v)) = (ts[i].as_f64(), vs[i].as_f64()) else { continue };
        if t.is_finite() && v.is_finite() {
            out.push((t, v));
        }
    }
    (out.len() >= 2).then_some(out)
}

fn at(series: &Value, key: &str, i: usize) -> Option<f64> {
    series.get(key)?.get(i)?.as_f64().filter(|n| n.is_finite())
}

fn num(x: f64, n: usize) -> Value {
    if x.is_finite() { json!(rnd(x, n)) } else { Value::Null }
}

fn num_opt(x: Option<f64>, n: usize) -> Value {
    match x.filter(|v| v.is_finite()) {
        Some(v) => json!(rnd(v, n)),
        None => Value::Null,
    }
}

fn shown(v: &Value) -> String {
    v.as_f64().map(|n| format!("{n:.1}")).unwrap_or_else(|| "—".into())
}

fn clock(t_s: f64) -> String {
    let s = t_s.max(0.0) as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn cmp_num(a: &Value, b: &Value) -> std::cmp::Ordering {
    a.as_f64().partial_cmp(&b.as_f64()).unwrap_or(std::cmp::Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn northbound(t0: i64, n: i64, dt: i64, mph: f64, lat0: f64) -> FleetSeries {
        let v_ms = mph * MI / 3.6;
        let mut speed = Vec::new();
        let mut loc = Vec::new();
        let mut volts = Vec::new();
        let mut amps = Vec::new();
        for i in 0..=n {
            let t = t0 + i * dt;
            speed.push((t, mph));
            let north = i as f64 * v_ms * dt as f64;
            loc.push((t, lat0 + north / 111_320.0, 7.654));
            volts.push((t, 350.0));
            amps.push((t, -40.0));
        }
        FleetSeries {
            speed_mph: speed,
            volts,
            amps,
            loc,
            grade_pct: Vec::new(),
            brake: Vec::new(),
            steer_deg: Vec::new(),
            blink_l: Vec::new(),
            blink_r: Vec::new(),
            hvac_on: Vec::new(),
            heat: Vec::new(),
            energy_kwh: Some(1.5),
            energy_source: "energy_remaining".into(),
            avg_temp_c: Some(4.0),
            home: None,
            sei: Vec::new(),
            soc: Vec::new(),
            pedal: Vec::new(),
            pack_min_c: Vec::new(),
            pack_max_c: Vec::new(),
            inside_c: Vec::new(),
            outside_c: Vec::new(),
            heading_deg: Vec::new(),
            headwind_kmh: None,
        }
    }

    #[test]
    fn full_rate_samples_keep_one_second_steps_and_drop_both_ends() {
        let t0 = 1_700_000_000;
        let mut series = northbound(t0, 130, 1, 67.0, 12.345);
        series.blink_l = (40..52).map(|i| (t0 + i, true)).collect();
        series.brake = vec![(t0 + 80, true), (t0 + 81, true), (t0 + 82, true)];
        series.speed_mph[80].1 = 67.0;
        series.speed_mph[81].1 = 30.0;
        series.speed_mph[82].1 = 10.0;
        let draft = from_fleet("trip-vk0123abcd5678-demo", t0, t0 + 130, false, series);
        let doc = response(std::slice::from_ref(&draft), Some(&draft.id), "live").unwrap();
        let text = doc.to_string();
        assert!(!leaks(&doc), "{text}");
        assert!(!text.contains("12.345"));
        assert!(!text.contains("7.654"));
        assert!(!text.contains("\"lat\""));
        assert!(!text.contains("\"lon\""));
        assert!(!text.contains("latitude"));
        assert!(!text.contains("longitude"));
        let samples = doc["samples"].as_array().unwrap();
        assert!(samples.len() > 50, "{}", samples.len());
        assert!(samples.len() < 130, "{}", samples.len());
        assert_eq!(samples[0]["x_m"], 0.0);
        assert_eq!(samples[0]["y_m"], 0.0);
        let y_end = samples.last().unwrap()["y_m"].as_f64().unwrap();
        assert!(y_end > 2500.0 && y_end < 3300.0, "{y_end}");
        let mut gaps: Vec<f64> = samples.windows(2).map(|w| w[1]["t_s"].as_f64().unwrap() - w[0]["t_s"].as_f64().unwrap()).collect();
        let step = median(&mut gaps).unwrap();
        assert!(step > 0.9 && step < 1.2, "{step}");
        assert!(doc["drive"]["recorded_step_s"].as_f64().unwrap() < 1.2);
        assert!(samples.iter().any(|s| s["blinker_on_left"] == true));
        let events = doc["drive"]["events"].as_array().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["published"], true);
        assert!(events[0]["decel_mps2"].as_f64().unwrap() < -3.5);
    }

    #[test]
    fn a_short_drive_publishes_stats_and_no_coordinates() {
        let t0 = 1_700_000_000;
        let series = northbound(t0, 20, 1, 11.0, 12.345);
        let draft = from_fleet("trip-short", t0, t0 + 20, false, series);
        let doc = response(std::slice::from_ref(&draft), Some("trip-short"), "live").unwrap();
        let text = doc.to_string();
        assert!(doc["samples"].as_array().unwrap().is_empty());
        assert_eq!(doc["drive"]["track"], "withheld");
        assert!(doc["drive"]["distance_km"].as_f64().unwrap() < 1.0);
        assert!(!text.contains("12.345"));
        assert!(!text.contains("7.654"));
        assert!(!leaks(&doc));
    }

    #[test]
    fn usual_baseline_compares_peers_and_a_planted_coordinate_key_is_a_leak() {
        let t0 = 1_700_000_000;
        let mut low = northbound(t0, 100, 1, 44.7, 11.0);
        low.energy_kwh = Some(0.2);
        let mut mid = northbound(t0 + 500, 100, 1, 44.7, 11.2);
        mid.energy_kwh = Some(0.3);
        let mut high = northbound(t0 + 1000, 100, 1, 44.7, 11.5);
        high.energy_kwh = Some(0.4);
        let a = from_fleet("trip-a", t0, t0 + 100, false, low);
        let m = from_fleet("trip-m", t0 + 500, t0 + 600, false, mid);
        let b = from_fleet("trip-b", t0 + 1000, t0 + 1100, false, high);
        let doc = response(&[a, m, b], None, "live").unwrap();
        let drives = doc["drives"].as_array().unwrap();
        assert_eq!(drives[0]["id"], "trip-b");
        assert_eq!(drives[0]["baseline"]["verdict"], "above_usual");
        assert_eq!(drives[1]["id"], "trip-m");
        assert_eq!(drives[1]["baseline"]["verdict"], "typical");
        assert_eq!(drives[2]["baseline"]["verdict"], "below_usual");
        let mut planted = doc.clone();
        planted["drives"][0]["lat"] = json!(12.345);
        assert!(leaks(&planted));
        assert!(!leaks(&doc));
    }

    #[test]
    fn fixture_drives_strip_the_recorded_coordinates() {
        let fx: Value = serde_json::from_slice(include_bytes!("../../../dashboard/api/replay-fixture.json")).unwrap();
        let list = from_fixture(&fx, None).unwrap();
        let text = list.to_string();
        assert!(!leaks(&list));
        assert!(!text.contains("49.5"));
        assert!(!text.contains("-84.5"));
        assert!(!text.contains("Central Market"));
        assert!(!text.contains("\"lat\""));
        let drives = list["drives"].as_array().unwrap();
        assert_eq!(drives.iter().filter(|d| d["kind"] == "drive").count(), 3);
        let charge = drives.iter().find(|d| d["kind"] == "charge").unwrap();
        assert_eq!(charge["charger_kind"], "AC");
        assert!(charge["duration_min"].as_f64().unwrap() > 300.0);
        assert!(charge["start_soc"].as_f64().unwrap() < charge["end_soc"].as_f64().unwrap());
        assert!(charge["notes"].as_array().unwrap().iter().any(|n| n.as_str().unwrap_or("").contains("battery-heater")));
        let charge_doc = from_fixture(&fx, Some(charge["id"].as_str().unwrap())).unwrap();
        assert_eq!(charge_doc["kind"], "charge");
        assert!(charge_doc["samples"].as_array().unwrap().is_empty());
        assert!(!charge_doc.to_string().contains("\"lat\""));
        let id = drives.iter().find(|d| d["kind"] == "drive").unwrap()["id"].as_str().unwrap();
        let one = from_fixture(&fx, Some(id)).unwrap();
        let samples = one["samples"].as_array().unwrap();
        assert!(samples.len() > 100, "{}", samples.len());
        assert_eq!(samples[0]["x_m"], 0.0);
        assert_eq!(samples[0]["y_m"], 0.0);
        assert_eq!(one["ends_stripped"].as_bool(), Some(true));
        assert!(one["columns"]["calculated"].as_array().unwrap().iter().any(|c| c == "v_dash_ms"));
        assert!(one["columns"]["inferred"].as_array().unwrap().iter().any(|c| c == "blinker_on_left"));
        let body = one.to_string();
        assert!(!body.contains("\"lat\""));
        assert!(!body.contains("latitude"));
        assert!(!leaks(&one));
        assert!(from_fixture(&fx, Some("missing")).is_none());
        let signals = one["signals"].as_array().unwrap();
        assert!(signals.iter().any(|s| s["id"] == "soc_pct" && s["kind"] == "telemetry"));
        assert!(signals.iter().any(|s| s["id"] == "headwind_kmh" && s["kind"] == "inferred" && s["source"] == "weather"));
        assert!(samples.iter().any(|s| s["interpolated"] == true));
        assert!(samples.iter().any(|s| s["interpolated"] == false));
        let spec: Value = serde_json::from_slice(include_bytes!("../../../dashboard/replay/juniper.json")).unwrap();
        assert_eq!(spec["default_variant"], "standard");
        let standard = &spec["variants"]["standard"];
        assert_eq!(standard["length_mm"], 4794);
        assert_eq!(standard["width_excl_mirrors_mm"], 1920);
        assert_eq!(standard["height_mm"], 1621);
        assert_eq!(standard["wheelbase_mm"], 2890);
        assert_eq!(standard["overhang_front_mm"], 893);
        assert_eq!(standard["overhang_rear_mm"], 1011);
        assert_eq!(
            standard["overhang_front_mm"].as_i64().unwrap() + standard["wheelbase_mm"].as_i64().unwrap() + standard["overhang_rear_mm"].as_i64().unwrap(),
            4794
        );
        assert_eq!(standard["track_front_mm"], 1655);
        assert_eq!(standard["track_rear_mm"], 1655);
        assert_eq!(standard["ground_clearance_mm"], 152);
        assert_eq!(standard["tire"], "235/55R18");
        assert_eq!(standard["tire_od_mm"], 716.6);
        assert_eq!(standard["tire_width_mm"], 235);
        assert_eq!(standard["front_light_bar"], false);
        let premium = &spec["variants"]["premium"];
        assert_eq!(premium["length_mm"], 4797);
        assert_eq!(premium["height_mm"], 1624);
        assert_eq!(premium["track_mm"], 1636);
        assert_eq!(premium["front_light_bar"], true);
        let app = include_str!("../../../dashboard/replay/app.js");
        let glb = include_str!("../../../dashboard/replay/glb.js");
        assert!(app.contains("setScalar(1)"));
        assert!(!app.contains("1.04"));
        assert!(app.contains("kg curb, no occupants"));
        assert!(app.contains("solve_counterfactual_json"));
        assert!(app.contains("mass_kg"));
        assert!(app.contains("mass_eff_kg"));
        assert!(!app.contains("CURB_MASS_KG"));
        assert!(!app.contains("1992"));
        assert!(app.contains("scene.environment"));
        assert!(app.contains("ACESFilmicToneMapping"));
        assert!(app.contains("PCFSoftShadowMap"));
        assert!(app.contains("f_aero_n") && app.contains("f_roll_n"));
        assert!(!app.contains("CDA_PRIOR"));
        assert!(glb.contains("sidewall_m = (section_mm / 1000) * (aspect / 100)"));
        assert!(glb.contains("OD = rim_m + 2 * sidewall_m"));
        assert!(glb.contains("placeContract"));
        assert!(!glb.contains("0.75, 0.78, 0.82"));
        assert!(include_str!("../../../.gitignore").contains("*.glb"));
    }

    #[test]
    fn glitch_decel_is_not_published_as_a_hard_brake() {
        let t0 = 1_700_000_000;
        let mut series = northbound(t0, 80, 1, 50.0, 11.0);
        let mph0 = 60.0;
        series.speed_mph[40].1 = mph0;
        series.speed_mph[41].1 = mph0 + AX_GLITCH_MPS2 * 3.6 / MI;
        series.speed_mph[60].1 = 40.0;
        series.speed_mph[61].1 = 40.0 + (-6.0) * 3.6 / MI;
        let draft = from_fleet("trip-glitch", t0, t0 + 80, false, series);
        let doc = response(std::slice::from_ref(&draft), Some("trip-glitch"), "live").unwrap();
        let events = doc["drive"]["events"].as_array().unwrap();
        assert!(events.iter().all(|e| (e["decel_mps2"].as_f64().unwrap() - AX_GLITCH_MPS2).abs() > 0.2));
        assert!(events.iter().any(|e| e["decel_mps2"].as_f64().unwrap() < -3.5));
    }

    #[test]
    fn ten_second_samples_are_marked_when_filled_to_one_second() {
        let t0 = 1_700_000_000;
        let series = northbound(t0, 40, 10, 40.0, 11.0);
        let draft = from_fleet("trip-sparse", t0, t0 + 400, false, series);
        let doc = response(std::slice::from_ref(&draft), Some("trip-sparse"), "live").unwrap();
        let samples = doc["samples"].as_array().unwrap();
        assert!(samples.iter().any(|s| s["interpolated"] == true));
        assert!(samples.iter().any(|s| s["interpolated"] == false));
        let raw: Vec<f64> = samples.iter().filter(|s| s["interpolated"] == false).map(|s| s["t_s"].as_f64().unwrap()).collect();
        assert!(raw.len() >= 3, "{}", raw.len());
        let gap = raw[1] - raw[0];
        assert!(gap > 8.0 && gap < 12.0, "{gap}");
    }

    #[test]
    fn sei_frames_drive_full_rate_motion_without_emitting_degrees() {
        let t0 = 1_700_000_000;
        let mut series = northbound(t0, 2, 10, 20.0, 12.345);
        series.sei = (0..90)
            .map(|i| SeiFix {
                ts: t0 + i,
                v_ms: Some(25.0),
                steer_deg: Some(4.0),
                brake: Some(false),
                blink_l: Some(i > 30 && i < 40),
                blink_r: Some(false),
                east_m: None,
                north_m: None,
                lat: Some(12.345 + i as f64 * 25.0 / 111_320.0),
                lon: Some(7.654),
            })
            .collect();
        let draft = from_fleet("trip-sei", t0, t0 + 89, false, series);
        let doc = response(std::slice::from_ref(&draft), Some("trip-sei"), "live").unwrap();
        let text = doc.to_string();
        assert!(doc["drive"]["recorded_step_s"].as_f64().unwrap() < 1.5);
        assert_eq!(doc["drive"]["blinkers"].as_str(), Some("telemetry"));
        assert!(doc["samples"].as_array().unwrap().len() > 20);
        assert!(!text.contains("12.345"));
        assert!(!text.contains("\"lat\""));
        assert!(!leaks(&doc));
    }
}
