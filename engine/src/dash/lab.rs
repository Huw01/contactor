use super::util::{iso_local, rnd};
use serde_json::{Map, Value, json};

pub const STRIP_M: f64 = 500.0;
const EARTH_R_M: f64 = 6_378_137.0;

pub struct Fix {
    pub ts: i64,
    pub lat: f64,
    pub lon: f64,
    pub label: Option<String>,
}

pub struct CarIn<'a> {
    pub mode: &'a str,
    pub synthetic: bool,
    pub omit: bool,
    pub as_of_ts: i64,
    pub phase: &'a str,
    pub state_label: &'a str,
    pub gear: Option<&'a str>,
    pub soc_pct: Option<f64>,
    pub range_km: Option<f64>,
    pub inside_temp_c: Option<f64>,
    pub outside_temp_c: Option<f64>,
    pub charging: Option<ChargingIn>,
    pub fix: Option<Fix>,
    pub demo_label: Option<&'a str>,
}

pub struct ChargingIn {
    pub power_kw: Option<f64>,
    pub soc_now: Option<f64>,
    pub charger_kind: Option<String>,
    pub started_ts: i64,
}

pub enum TrackOut {
    Missing,
    Omitted,
    Ready(Value),
}

pub fn drive_alias(ts: i64) -> String {
    format!("d-{ts}")
}

pub fn charge_alias(ts: i64) -> String {
    format!("c-{ts}")
}

pub fn park_alias(ts: i64) -> String {
    format!("p-{ts}")
}

pub fn headline(phase: &str) -> &'static str {
    match phase {
        "Asleep" => "ASLEEP",
        "Waking" => "WAKING",
        "Driving" => "DRIVING",
        "Charging" => "CHARGING",
        _ => "PARKED",
    }
}

pub fn coordinates_policy(omit: bool, synthetic: bool) -> &'static str {
    if omit { "omitted" } else if synthetic { "synthetic" } else { "local" }
}

fn num(v: Option<f64>, n: usize) -> Value {
    match v.filter(|x| x.is_finite()) {
        Some(x) => json!(rnd(x, n)),
        None => Value::Null,
    }
}

fn prov(synthetic: bool, measured: bool) -> &'static str {
    if synthetic { "synthetic" } else if measured { "telemetry" } else { "derived" }
}

pub fn car_doc(c: &CarIn<'_>) -> Value {
    let policy = coordinates_policy(c.omit, c.synthetic);
    let location = if c.omit {
        Value::Null
    } else if let Some(f) = c.fix.as_ref() {
        json!({
            "lat": rnd(f.lat, 6),
            "lon": rnd(f.lon, 6),
            "as_of_ts": f.ts,
            "stale_sec": c.as_of_ts.saturating_sub(f.ts).max(0),
            "label": f.label,
        })
    } else {
        Value::Null
    };
    let charging = match &c.charging {
        Some(ch) => json!({
            "power_kw": num(ch.power_kw, 2),
            "soc_now": num(ch.soc_now, 1),
            "charger_kind": ch.charger_kind,
            "started_ts": ch.started_ts,
        }),
        None => Value::Null,
    };
    let loc_prov = if c.omit { "omitted" } else if c.fix.is_some() { prov(c.synthetic, true) } else { "omitted" };
    json!({
        "api_version": super::API_VERSION,
        "contract": super::CONTRACT,
        "mode": c.mode,
        "synthetic": c.synthetic,
        "coordinates": policy,
        "demo_label": c.demo_label,
        "as_of_ts": c.as_of_ts,
        "as_of": iso_local(c.as_of_ts),
        "phase": c.phase,
        "state_label": c.state_label,
        "headline": headline(c.phase),
        "gear": c.gear,
        "soc_pct": num(c.soc_pct, 1),
        "range_km": num(c.range_km, 1),
        "inside_temp_c": num(c.inside_temp_c, 1),
        "outside_temp_c": num(c.outside_temp_c, 1),
        "charging": charging,
        "location": location,
        "provenance": {
            "phase": prov(c.synthetic, false),
            "state_label": prov(c.synthetic, false),
            "gear": if c.gear.is_some() { prov(c.synthetic, true) } else { "omitted" },
            "soc_pct": if c.soc_pct.is_some() { prov(c.synthetic, true) } else { "omitted" },
            "range_km": if c.range_km.is_some() { prov(c.synthetic, true) } else { "omitted" },
            "inside_temp_c": if c.inside_temp_c.is_some() { prov(c.synthetic, true) } else { "omitted" },
            "outside_temp_c": if c.outside_temp_c.is_some() { prov(c.synthetic, true) } else { "omitted" },
            "charging": if c.charging.is_some() { prov(c.synthetic, false) } else { "none" },
            "location": loc_prov,
        },
    })
}

pub fn envelope(mode: &str, synthetic: bool, omit: bool, key: &str, rows: Vec<Value>) -> Value {
    json!({
        "api_version": super::API_VERSION,
        "contract": super::CONTRACT,
        "mode": mode,
        "synthetic": synthetic,
        "coordinates": coordinates_policy(omit, synthetic),
        "demo_label": synthetic.then_some("demo data, speed-rescaled"),
        key: rows,
    })
}

pub fn charge_view(session: &Value, alias: &str, location: Value, synthetic: bool) -> Value {
    let started = session.get("started_ts").and_then(Value::as_i64).unwrap_or(0);
    let ended = session.get("ended_ts").and_then(Value::as_i64);
    let dur = ended.map(|e| rnd((e - started).max(0) as f64 / 60.0, 1));
    let mut out = session.clone();
    if let Value::Object(ref mut m) = out {
        m.insert("id".into(), session.get("session_id").cloned().unwrap_or_else(|| json!(alias)));
        m.insert("alias".into(), json!(alias));
        m.insert("started_at".into(), json!(iso_local(started)));
        if let Some(e) = ended {
            m.insert("ended_at".into(), json!(iso_local(e)));
        }
        if m.get("duration_min").is_none() || m.get("duration_min").is_some_and(Value::is_null) {
            m.insert("duration_min".into(), num(dur, 1));
        }
        m.insert("duration_source".into(), json!("derived"));
        if !m.contains_key("energy_source") {
            m.insert("energy_source".into(), Value::Null);
        }
        m.insert("location".into(), location);
        m.insert("synthetic".into(), json!(synthetic || session.get("synthetic").and_then(Value::as_bool).unwrap_or(false)));
        m.retain(|k, _| k != "session_id");
    }
    out
}

pub fn place_label(name: &str) -> Option<String> {
    let t = name.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("car location") { None } else { Some(t.to_string()) }
}

pub fn nearest_label(places: &[(f64, f64, String)], lat: f64, lon: f64, within_m: f64) -> Option<String> {
    let mut best: Option<(f64, String)> = None;
    for (la, lo, name) in places {
        let d = hypot_m((*la, *lo), (lat, lon));
        if d <= within_m && best.as_ref().is_none_or(|(b, _)| d < *b) {
            if let Some(label) = place_label(name) {
                best = Some((d, label));
            }
        }
    }
    best.map(|(_, n)| n)
}

pub fn location_value(omit: bool, fix: Option<(f64, f64)>, label: Option<String>) -> Value {
    if omit {
        return Value::Null;
    }
    match fix {
        Some((lat, lon)) => json!({"lat": rnd(lat, 6), "lon": rnd(lon, 6), "label": label}),
        None => Value::Null,
    }
}

pub struct TrackPoint {
    pub lat: f64,
    pub lon: f64,
    pub t_s: f64,
}

pub fn kept_track(points: &[TrackPoint]) -> Vec<TrackPoint> {
    if points.len() < 2 {
        return Vec::new();
    }
    let origin = (points[0].lat, points[0].lon);
    let lat0 = origin.0.to_radians();
    let mut east = Vec::with_capacity(points.len());
    let mut north = Vec::with_capacity(points.len());
    for p in points {
        east.push((p.lon - origin.1).to_radians() * EARTH_R_M * lat0.cos());
        north.push((p.lat - origin.0).to_radians() * EARTH_R_M);
    }
    let mut s = Vec::with_capacity(points.len());
    s.push(0.0);
    for i in 1..points.len() {
        let de = east[i] - east[i - 1];
        let dn = north[i] - north[i - 1];
        s.push(s[i - 1] + de.hypot(dn));
    }
    let total = s[s.len() - 1];
    if total < STRIP_M * 2.0 {
        return Vec::new();
    }
    points
        .iter()
        .enumerate()
        .filter(|(i, _)| s[*i] + 1e-6 >= STRIP_M && s[*i] <= total - STRIP_M + 1e-6)
        .map(|(_, p)| TrackPoint { lat: p.lat, lon: p.lon, t_s: p.t_s })
        .collect()
}

pub fn track_doc(mode: &str, synthetic: bool, id: &str, alias: &str, kept: &[TrackPoint]) -> Value {
    let reason = if kept.is_empty() { Some("shorter_than_strip") } else { None };
    let points: Vec<Value> = kept.iter().map(|p| json!({"lat": rnd(p.lat, 6), "lon": rnd(p.lon, 6), "t_s": rnd(p.t_s, 3)})).collect();
    json!({
        "api_version": super::API_VERSION,
        "contract": super::CONTRACT,
        "mode": mode,
        "synthetic": synthetic,
        "coordinates": "absolute",
        "strip_m": STRIP_M as i64,
        "id": id,
        "alias": alias,
        "demo_label": synthetic.then_some("demo data, speed-rescaled"),
        "reason": reason,
        "points": points,
    })
}

pub fn omitted_track() -> Value {
    json!({"error": "location_omitted", "reason": "privacy"})
}

pub fn timeline_doc(mode: &str, synthetic: bool, omit: bool, days: i64, mut episodes: Vec<Value>) -> Value {
    episodes.sort_by(|a, b| {
        let ka = a.get("started_ts").and_then(Value::as_i64).unwrap_or(0);
        let kb = b.get("started_ts").and_then(Value::as_i64).unwrap_or(0);
        kb.cmp(&ka)
    });
    json!({
        "api_version": super::API_VERSION,
        "contract": super::CONTRACT,
        "mode": mode,
        "synthetic": synthetic,
        "coordinates": coordinates_policy(omit, synthetic),
        "demo_label": synthetic.then_some("demo data, speed-rescaled"),
        "days": days,
        "episodes": episodes,
    })
}

pub struct Episode<'a> {
    pub kind: &'a str,
    pub id: &'a str,
    pub alias: &'a str,
    pub started: i64,
    pub ended: Option<i64>,
    pub title: &'a str,
    pub place: Option<String>,
    pub fields: Map<String, Value>,
    pub synthetic: bool,
}

pub fn episode(e: Episode<'_>) -> Value {
    let mut m = Map::new();
    m.insert("kind".into(), json!(e.kind));
    m.insert("id".into(), json!(e.id));
    m.insert("alias".into(), json!(e.alias));
    m.insert("started_ts".into(), json!(e.started));
    m.insert("ended_ts".into(), e.ended.map_or(Value::Null, |t| json!(t)));
    m.insert("started_at".into(), json!(iso_local(e.started)));
    m.insert("ended_at".into(), e.ended.map_or(Value::Null, |t| json!(iso_local(t))));
    m.insert("open".into(), json!(e.ended.is_none()));
    m.insert("title".into(), json!(e.title));
    m.insert("place_label".into(), e.place.map_or(Value::Null, |p| json!(p)));
    m.insert("synthetic".into(), json!(e.synthetic));
    for (k, v) in e.fields {
        m.insert(k, v);
    }
    Value::Object(m)
}

pub fn hypot_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let lat0 = a.0.to_radians();
    let east = (b.1 - a.1).to_radians() * EARTH_R_M * lat0.cos();
    let north = (b.0 - a.0).to_radians() * EARTH_R_M;
    east.hypot(north)
}

pub fn has_coord_key(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.keys().any(|k| k == "lat" || k == "lon" || k == "latitude" || k == "longitude") || m.values().any(has_coord_key),
        Value::Array(a) => a.iter().any(has_coord_key),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_drops_both_ends_and_keeps_the_middle() {
        let mut pts = Vec::new();
        for i in 0..120 {
            pts.push(TrackPoint { lat: 10.0 + i as f64 * (20.0 / 111_320.0), lon: 20.0, t_s: i as f64 });
        }
        let kept = kept_track(&pts);
        assert!(kept.len() > 10);
        assert!(kept[0].t_s >= 20.0);
        assert!(kept.last().unwrap().t_s <= 100.0);
        let short: Vec<TrackPoint> = pts.into_iter().take(10).collect();
        assert!(kept_track(&short).is_empty());
    }

    #[test]
    fn privacy_car_has_no_coordinate_keys() {
        let doc = car_doc(&CarIn {
            mode: "live",
            synthetic: false,
            omit: true,
            as_of_ts: 1_700_000_000,
            phase: "Parked",
            state_label: "Parked",
            gear: Some("P"),
            soc_pct: Some(50.0),
            range_km: Some(200.0),
            inside_temp_c: Some(20.0),
            outside_temp_c: Some(1.0),
            charging: None,
            fix: Some(Fix { ts: 1_700_000_000, lat: 12.0, lon: 34.0, label: Some("Home".into()) }),
            demo_label: None,
        });
        assert_eq!(doc["location"], Value::Null);
        assert_eq!(doc["coordinates"], "omitted");
        assert!(!has_coord_key(&doc));
        assert!(!doc.to_string().contains("12.0"));
    }
}
