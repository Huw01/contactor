use super::ingest::HOME_TRIM_M;
use super::util::{DR, DashError, sha1_hex, within_m};
use crate::domain::round_ties_even;
use crate::vehicle_key::mask_vin;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::io::Read;

const LEAK_RADIUS_M: f64 = HOME_TRIM_M;
const ROUNDING_MARGIN_M: f64 = 150.0;

pub struct Privacy {
    pub vin: String,
    home: Option<(f64, f64)>,
    dlat: f64,
    dlon: f64,
    fuzz_km: f64,
    route_salt: String,
    pub vin_masked: String,
}

fn seed() -> u64 {
    let mut b = [0u8; 8];
    let got = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    if got.is_ok() {
        u64::from_le_bytes(b)
    } else {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0x9E37_79B9, |d| d.as_nanos() as u64)
    }
}

struct SplitMix(u64);

impl SplitMix {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }

    fn uniform(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.unit()
    }
}

fn number_at(s: &[u8], mut i: usize) -> Option<usize> {
    if s.get(i) == Some(&b'-') {
        i += 1;
    }
    let start = i;
    while s.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    if i == start || s.get(i) != Some(&b'.') {
        return None;
    }
    i += 1;
    let frac = i;
    while s.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    (i > frac).then_some(i)
}

fn coord_pair_at(s: &str, i: usize) -> Option<(usize, f64, f64, usize)> {
    let b = s.as_bytes();
    let e1 = number_at(b, i)?;
    if b.get(e1) != Some(&b'_') {
        return None;
    }
    let e2 = number_at(b, e1 + 1)?;
    Some((e1, s[i..e1].parse().ok()?, s[e1 + 1..e2].parse().ok()?, e2))
}

fn num_pair(o: &Value) -> Option<(f64, f64)> {
    Some((o.get("lat")?.as_f64()?, o.get("lon")?.as_f64()?))
}

fn collect_pairs(v: &Value, out: &mut Vec<(f64, f64)>) {
    match v {
        Value::Object(m) => {
            if let Some(p) = num_pair(v) {
                out.push(p);
            }
            if let (Some(Value::Array(a)), Some(Value::Array(b))) = (m.get("lat"), m.get("lon")) {
                out.extend(a.iter().zip(b).filter_map(|(x, y)| Some((x.as_f64()?, y.as_f64()?))));
            }
            m.values().for_each(|x| collect_pairs(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| collect_pairs(x, out)),
        _ => {}
    }
}

impl Privacy {
    pub fn new(vin: &str, home: Option<(f64, f64)>) -> Self {
        let mut rng = SplitMix(seed());
        let th = rng.uniform(0.0, 2.0 * std::f64::consts::PI);
        let d = rng.uniform(1.0, 2.0);
        let lat0 = home.map_or(45.0, |h| h.0);
        let dlat = d * th.cos() / 111.32;
        let dlon = d * th.sin() / (111.32 * lat0.to_radians().cos().max(0.2));
        let route_salt = format!("{:016x}", rng.0);
        Privacy { vin: vin.to_string(), home, dlat, dlon, fuzz_km: round_ties_even(d, 2), route_salt, vin_masked: mask_vin(vin) }
    }

    fn near_home(&self, lat: f64, lon: f64) -> bool {
        let shifted = (lat + self.dlat, lon + self.dlon);
        self.home.is_some_and(|h| within_m((lat, lon), h, HOME_TRIM_M) || within_m(shifted, h, HOME_TRIM_M + ROUNDING_MARGIN_M))
    }

    fn anchored_near_home(&self, v: &Value) -> bool {
        let near = |x: &Value| num_pair(x).is_some_and(|(a, b)| self.near_home(a, b));
        near(v) || v.as_object().is_some_and(|m| m.values().any(near))
    }

    pub fn coord(&self, lat: f64, lon: f64, nd: usize) -> Option<(f64, f64)> {
        (!self.near_home(lat, lon)).then(|| (round_ties_even(lat + self.dlat, nd), round_ties_even(lon + self.dlon, nd)))
    }

    fn sub_coords(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        while i < s.len() {
            let rest = &s[i..];
            let prefix = ["loc-", "place-"].into_iter().find(|p| rest.starts_with(p));
            if let Some(p) = prefix {
                if let Some((_, la, lo, end)) = coord_pair_at(s, i + p.len()) {
                    match self.coord(la, lo, 2) {
                        Some((a, b)) => out.push_str(&format!("{p}{a:.2}_{b:.2}")),
                        None => out.push_str(&format!("{p}home")),
                    }
                    i = end;
                    continue;
                }
            }
            if rest.starts_with("wx-") {
                if let Some((_, la, lo, end)) = coord_pair_at(s, i + 3) {
                    if s.as_bytes().get(end) == Some(&b'-') {
                        match self.coord(la, lo, 2) {
                            Some((a, b)) => out.push_str(&format!("wx-{a:.2}_{b:.2}-")),
                            None => out.push_str("wx-home-"),
                        }
                        i = end + 1;
                        continue;
                    }
                }
            }
            let ch = rest.chars().next().unwrap_or(' ');
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    fn scrub(&self, s: String) -> String {
        let s = if self.vin.is_empty() || self.vin == self.vin_masked || !s.contains(&self.vin) { s } else { s.replace(&self.vin, &self.vin_masked) };
        if ["loc-", "place-", "wx-"].iter().any(|p| s.contains(p)) { self.sub_coords(&s) } else { s }
    }

    fn fuzz_latlon(&self, o: &mut Map<String, Value>) {
        let (la, lo) = (o.get("lat").cloned().unwrap_or(Value::Null), o.get("lon").cloned().unwrap_or(Value::Null));
        match (&la, &lo) {
            (Value::Array(a), Value::Array(b)) => {
                let pairs: Vec<(f64, f64)> = a.iter().zip(b).filter_map(|(x, y)| self.coord(x.as_f64()?, y.as_f64()?, 3)).collect();
                o.insert("lat".into(), Value::Array(pairs.iter().map(|p| json!(p.0)).collect()));
                o.insert("lon".into(), Value::Array(pairs.iter().map(|p| json!(p.1)).collect()));
            }
            _ => {
                let (x, y) = match (la.as_f64(), lo.as_f64()) {
                    (Some(a), Some(b)) => self.coord(a, b, 3).map_or((Value::Null, Value::Null), |(x, y)| (json!(x), json!(y))),
                    _ => (la.clone(), lo.clone()),
                };
                o.insert("lat".into(), x);
                o.insert("lon".into(), y);
            }
        }
    }

    fn trim_series(&self, series: &mut Map<String, Value>) {
        let (Some(Value::Array(la)), Some(Value::Array(lo))) = (series.get("lat"), series.get("lon")) else { return };
        let keep: Vec<bool> = la.iter().zip(lo).map(|(a, b)| a.as_f64().zip(b.as_f64()).is_none_or(|(a, b)| !self.near_home(a, b))).collect();
        if keep.iter().all(|k| *k) {
            return;
        }
        for v in series.values_mut() {
            if let Value::Array(a) = v {
                if a.len() == keep.len() {
                    *a = a.iter().zip(&keep).filter(|(_, k)| **k).map(|(x, _)| x.clone()).collect();
                }
            }
        }
    }

    fn trim_metagraph(&self, mg: &mut Value) {
        let Some(nodes) = mg.get("nodes").and_then(Value::as_array) else { return };
        let gone: HashSet<String> = nodes
            .iter()
            .filter(|n| n["type"] == "Location" && num_pair(&n["props"]).is_some_and(|(a, b)| self.near_home(a, b)))
            .filter_map(|n| n["id"].as_str().map(str::to_string))
            .collect();
        if gone.is_empty() {
            return;
        }
        let keep_node = |n: &Value| n["id"].as_str().is_none_or(|i| !gone.contains(i));
        let keep_edge = |e: &Value| [&e["from"], &e["to"]].iter().all(|x| x.as_str().is_none_or(|i| !gone.contains(i)));
        let nodes: Vec<Value> = nodes.iter().filter(|n| keep_node(n)).cloned().collect();
        let edges: Vec<Value> = mg["edges"].as_array().map_or(Vec::new(), |a| a.iter().filter(|e| keep_edge(e)).cloned().collect());
        let locations = nodes.iter().filter(|n| n["type"] == "Location").count();
        mg["counts"]["nodes"] = json!(nodes.len());
        mg["counts"]["edges"] = json!(edges.len());
        if mg["counts"]["by_type"].get("Location").is_some() {
            mg["counts"]["by_type"]["Location"] = json!(locations);
        }
        mg["nodes"] = Value::Array(nodes);
        mg["edges"] = Value::Array(edges);
    }

    pub fn walk(&self, o: &Value, key: Option<&str>) -> Value {
        self.walk_owned(o.clone(), key)
    }

    pub fn walk_owned(&self, o: Value, key: Option<&str>) -> Value {
        match o {
            Value::Object(mut m) => {
                if let Some(Value::Object(series)) = m.get_mut("series") {
                    self.trim_series(series);
                }
                if m.contains_key("lat") && m.contains_key("lon") {
                    self.fuzz_latlon(&mut m);
                }
                for (k, v) in m.iter_mut() {
                    *v = self.walk_owned(std::mem::take(v), Some(k));
                }
                Value::Object(m)
            }
            Value::Array(mut a) => {
                a.retain(|v| !self.anchored_near_home(v));
                for v in a.iter_mut() {
                    *v = self.walk_owned(std::mem::take(v), key);
                }
                Value::Array(a)
            }
            Value::String(s) => Value::String(self.walk_str(s, key)),
            other => other,
        }
    }

    fn walk_str(&self, s: String, key: Option<&str>) -> String {
        match key {
            Some("route_line") => return "[redacted]".into(),
            Some("route_key") => return format!("rk-{}", &sha1_hex(format!("{}{s}", self.route_salt).as_bytes())[..8]),
            Some("destination_name") => {
                let b = s.as_bytes();
                let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let address = digits > 0 && s[digits..].chars().next().is_some_and(char::is_whitespace);
                if address || matches!(s.trim().to_lowercase().as_str(), "home" | "maison" | "domicile") {
                    return if b.first().is_some_and(u8::is_ascii_digit) { "Address redacted".into() } else { "Home (hidden)".into() };
                }
            }
            Some("vin") | Some("vin_display") => return self.vin_masked.clone(),
            _ => {}
        }
        self.scrub(s)
    }

    fn leaks(&self, out: &Value) -> Option<&'static str> {
        let text = out.to_string();
        if self.vin.len() >= 11 && self.vin != self.vin_masked && text.contains(&self.vin) {
            return Some("VIN present after redaction");
        }
        let h = self.home?;
        if text.contains(&format!("{:.4}", h.0)) && text.contains(&format!("{:.4}", h.1)) {
            return Some("exact home coordinates present after redaction");
        }
        let mut pairs = Vec::new();
        collect_pairs(out, &mut pairs);
        pairs
            .iter()
            .any(|&(la, lo)| within_m((la, lo), h, LEAK_RADIUS_M) || within_m((la - self.dlat, lo - self.dlon), h, HOME_TRIM_M - ROUNDING_MARGIN_M))
            .then_some("a coordinate within the home geofence survived redaction")
    }

    pub fn apply(&self, mut pre: Value) -> DR<Value> {
        if let Some(mg) = pre.get_mut("metagraph") {
            self.trim_metagraph(mg);
        }
        let mut out = self.walk_owned(pre, None);
        out["source"]["privacy"] = json!(true);
        out["source"]["vehicle"]["vin"] = json!(self.vin_masked);
        out["source"]["vehicle"]["home_label"] = json!("Home (hidden)");
        out["source"]["vehicle"]["home"] = Value::Null;
        out["morning_brief"]["share_card"]["privacy"] = json!({
            "redacted": true, "vin_display": self.vin_masked, "location_label": format!("Home hidden ({HOME_TRIM_M:.0} m geofence), other points fuzzed ~{:.0} km", self.fuzz_km),
            "gps_precision_decimals": 3, "fuzz_radius_km": self.fuzz_km,
        });
        match self.leaks(&out) {
            Some(why) => Err(DashError::new("PrivacyLeak", why)),
            None => Ok(out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::util::haversine_m;

    const VIN: &str = "SYNTHETIC00TEST001";
    const HOME: (f64, f64) = (12.5, 34.6);

    #[test]
    fn ids_vins_and_routes_are_scrubbed() {
        let p = Privacy::new(VIN, Some(HOME));
        let v = json!({"vin": VIN, "id": "loc-12.501_34.601", "far": "loc-13.50_34.60", "obs": "wx-12.50_34.60-2025", "route_line": "abc", "note": format!("car {VIN}"),
                       "destination_name": "123 Main St", "lat": 13.0, "lon": 35.0, "route_key": "rk-12345678"});
        let w = p.walk(&v, None);
        let text = w.to_string();
        assert!(!text.contains(VIN));
        assert!(!text.contains("12.501"));
        assert_eq!(w["id"], "loc-home");
        assert_eq!(w["obs"], "wx-home-2025");
        assert_eq!(w["route_line"], "[redacted]");
        assert_ne!(w["route_key"], "rk-12345678");
        assert_eq!(w["destination_name"], "Address redacted");
        assert_ne!(w["far"], "loc-13.50_34.60");
        let shifted = (w["lat"].as_f64().unwrap(), w["lon"].as_f64().unwrap());
        let moved_km = haversine_m((13.0, 35.0), shifted) / 1000.0;
        assert!((0.9..2.2).contains(&moved_km), "{moved_km}");
    }

    #[test]
    fn home_geofence_points_are_dropped_not_rounded() {
        let p = Privacy::new(VIN, Some(HOME));
        assert_eq!(p.coord(12.5001, 34.6001, 3), None);
        let far = p.coord(13.5, 34.6, 3).expect("far point survives");
        let km = haversine_m((13.5, 34.6), far) / 1000.0;
        assert!((0.9..2.2).contains(&km), "{km}");
        let track = json!([{"lat": 12.5, "lon": 34.6}, {"lat": 12.502, "lon": 34.601}, {"lat": 12.6, "lon": 34.7}]);
        assert_eq!(p.walk(&track, Some("track")).as_array().map(Vec::len), Some(1));
        let cells = json!([{"center": {"lat": 12.5, "lon": 34.6}, "n": 3}, {"center": {"lat": 12.6, "lon": 34.7}, "n": 2}]);
        assert_eq!(p.walk(&cells, None).as_array().map(Vec::len), Some(1));
        let landing = (12.5 - p.dlat, 34.6 - p.dlon);
        assert_eq!(p.coord(landing.0, landing.1, 3), None, "a far point whose fuzzed position lands on home is dropped too");
    }

    #[test]
    fn series_are_trimmed_in_lockstep() {
        let p = Privacy::new(VIN, Some(HOME));
        let trip = json!({"series": {"t_s": [0, 10, 20], "speed_kmh": [0.0, 30.0, 50.0], "lat": [12.5, 12.55, 12.6], "lon": [34.6, 34.65, 34.7]}});
        let w = p.walk(&trip, None);
        assert_eq!(w["series"]["t_s"], json!([10, 20]));
        assert_eq!(w["series"]["speed_kmh"], json!([30.0, 50.0]));
        assert_eq!(w["series"]["lat"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn apply_strips_home_and_metagraph_home_nodes() {
        let p = Privacy::new("*************T001", Some(HOME));
        let snap = json!({
            "source": {"vehicle": {"vin": "*************T001", "home": {"lat": 12.5, "lon": 34.6}}},
            "morning_brief": {"share_card": {"privacy": {}}},
            "metagraph": {"nodes": [{"id": "loc-12.500_34.600", "type": "Location", "props": {"lat": 12.5, "lon": 34.6}}, {"id": "trip-x", "type": "Trip", "props": {}}],
                          "edges": [{"from": "trip-x", "to": "loc-12.500_34.600", "type": "STARTED_AT"}], "counts": {"nodes": 2, "edges": 1, "by_type": {"Location": 1}}},
        });
        let out = p.apply(snap).expect("no leak");
        assert_eq!(out["source"]["vehicle"]["home"], Value::Null);
        assert_eq!(out["metagraph"]["nodes"].as_array().map(Vec::len), Some(1));
        assert_eq!(out["metagraph"]["counts"]["edges"], json!(0));
        assert_eq!(out["morning_brief"]["share_card"]["privacy"]["vin_display"], "*************T001");
        assert!(!out.to_string().contains("12.5"));
    }

    #[test]
    fn coordinate_ids_need_a_full_decimal_pair() {
        assert!(coord_pair_at("12.5_-34.6", 0).is_some());
        assert!(coord_pair_at("12_-34.6", 0).is_none());
        assert!(coord_pair_at("12.5-34.6", 0).is_none());
    }
}
