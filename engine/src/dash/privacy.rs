use super::util::{DR, DashError, haversine_m, rnd};
use serde_json::{Map, Value, json};
use std::io::Read;

pub struct Privacy {
    pub vin: String,
    home: Option<(f64, f64)>,
    dlat: f64,
    dlon: f64,
    fuzz_km: f64,
    pub vin_masked: String,
    home_f: Option<(f64, f64)>,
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

impl Privacy {
    pub fn new(vin: &str, home: Option<(f64, f64)>) -> Self {
        let mut rng = SplitMix(seed());
        let th = rng.uniform(0.0, 2.0 * std::f64::consts::PI);
        let d = rng.uniform(1.0, 2.0);
        let lat0 = home.map_or(45.0, |h| h.0);
        let dlat = d * th.cos() / 111.32;
        let dlon = d * th.sin() / (111.32 * lat0.to_radians().cos().max(0.2));
        let vin_masked = if vin.is_empty() { "***".to_string() } else { format!("{}{}", vin.chars().take(3).collect::<String>(), "*".repeat(14)) };
        let home_f = home.map(|h| (rnd(h.0 + dlat, 2), rnd(h.1 + dlon, 2)));
        Privacy { vin: vin.to_string(), home, dlat, dlon, fuzz_km: rnd(d, 2), vin_masked, home_f }
    }

    pub fn coord(&self, lat: f64, lon: f64, nd: usize) -> (f64, f64) {
        if let (Some(h), Some(hf)) = (self.home, self.home_f) {
            if haversine_m((lat, lon), h) < 500.0 {
                return hf;
            }
        }
        (rnd(lat + self.dlat, nd), rnd(lon + self.dlon, nd))
    }

    fn sub_coords(&self, s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut i = 0;
        while i < s.len() {
            let rest = &s[i..];
            let prefix = ["loc-", "place-"].into_iter().find(|p| rest.starts_with(p));
            if let Some(p) = prefix {
                if let Some((_, la, lo, end)) = coord_pair_at(s, i + p.len()) {
                    let (a, b) = self.coord(la, lo, 2);
                    out.push_str(&format!("{}{a:.2}_{b:.2}", p));
                    i = end;
                    continue;
                }
            }
            if rest.starts_with("wx-") {
                if let Some((_, la, lo, end)) = coord_pair_at(s, i + 3) {
                    if s.as_bytes().get(end) == Some(&b'-') {
                        let (a, b) = self.coord(la, lo, 2);
                        out.push_str(&format!("wx-{a:.2}_{b:.2}-"));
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

    fn scrub(&self, s: &str) -> String {
        let s = if self.vin.is_empty() { s.to_string() } else { s.replace(&self.vin, &self.vin_masked) };
        self.sub_coords(&s)
    }

    fn fuzz_latlon(&self, o: &mut Map<String, Value>) {
        let (la, lo) = (o.get("lat").cloned().unwrap_or(Value::Null), o.get("lon").cloned().unwrap_or(Value::Null));
        match (&la, &lo) {
            (Value::Array(a), Value::Array(b)) => {
                let pairs: Vec<(Value, Value)> = a.iter().zip(b).map(|(x, y)| self.coord_value(x, y)).collect();
                o.insert("lat".into(), Value::Array(pairs.iter().map(|p| p.0.clone()).collect()));
                o.insert("lon".into(), Value::Array(pairs.into_iter().map(|p| p.1).collect()));
            }
            _ => {
                let (x, y) = self.coord_value(&la, &lo);
                o.insert("lat".into(), x);
                o.insert("lon".into(), y);
            }
        }
    }

    fn coord_value(&self, la: &Value, lo: &Value) -> (Value, Value) {
        match (la.as_f64(), lo.as_f64()) {
            (Some(a), Some(b)) => {
                let (x, y) = self.coord(a, b, 3);
                (json!(x), json!(y))
            }
            _ => (la.clone(), lo.clone()),
        }
    }

    pub fn walk(&self, o: &Value, key: Option<&str>) -> Value {
        match o {
            Value::Object(m) => {
                let mut m = m.clone();
                if m.contains_key("lat") && m.contains_key("lon") {
                    self.fuzz_latlon(&mut m);
                }
                Value::Object(m.iter().map(|(k, v)| (k.clone(), self.walk(v, Some(k)))).collect())
            }
            Value::Array(a) => Value::Array(a.iter().map(|v| self.walk(v, key)).collect()),
            Value::String(s) => Value::String(self.walk_str(s, key)),
            other => other.clone(),
        }
    }

    fn walk_str(&self, s: &str, key: Option<&str>) -> String {
        match key {
            Some("route_line") => return "[redacted]".into(),
            Some("destination_name") => {
                let b = s.as_bytes();
                let digits = b.iter().take_while(|c| c.is_ascii_digit()).count();
                let address = digits > 0 && s[digits..].chars().next().is_some_and(char::is_whitespace);
                if address || matches!(s.trim().to_lowercase().as_str(), "home" | "maison" | "domicile") {
                    return if b.first().is_some_and(u8::is_ascii_digit) { "Address redacted".into() } else { "Home (approx.)".into() };
                }
            }
            Some("vin") | Some("vin_display") => return self.vin_masked.clone(),
            _ => {}
        }
        self.scrub(s)
    }

    pub fn apply(&self, snap: &Value) -> DR<Value> {
        let mut out = self.walk(snap, None);
        out["source"]["privacy"] = json!(true);
        out["source"]["vehicle"]["vin"] = json!(self.vin_masked);
        out["source"]["vehicle"]["home_label"] = json!("Home (approx.)");
        out["source"]["vehicle"]["home"] = self.home_f.map_or(Value::Null, |h| json!({"lat": h.0, "lon": h.1}));
        out["morning_brief"]["share_card"]["privacy"] = json!({
            "redacted": true, "vin_display": self.vin_masked, "location_label": format!("Home area (fuzzed ~{:.0} km)", self.fuzz_km),
            "gps_precision_decimals": 3, "fuzz_radius_km": self.fuzz_km,
        });
        let text = out.to_string();
        if !self.vin.is_empty() && text.contains(&self.vin) {
            return Err(DashError::new("PrivacyLeak", "VIN present after redaction"));
        }
        if let Some(h) = self.home {
            if text.contains(&format!("{:.4}", h.0)) {
                return Err(DashError::new("PrivacyLeak", "exact home latitude present after redaction"));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIN: &str = "SYNTHETIC00TEST001";

    #[test]
    fn ids_vins_and_routes_are_scrubbed() {
        let p = Privacy::new(VIN, Some((12.5, 34.6)));
        let v = json!({"vin": VIN, "id": "loc-12.501_34.601", "obs": "wx-12.50_34.60-2025", "route_line": "abc", "note": format!("car {VIN}"),
                       "destination_name": "123 Main St", "lat": 13.0, "lon": 35.0});
        let w = p.walk(&v, None);
        let text = w.to_string();
        assert!(!text.contains(VIN));
        assert!(!text.contains("12.501"));
        assert_eq!(w["route_line"], "[redacted]");
        assert_eq!(w["destination_name"], "Address redacted");
        assert_eq!(w["id"].as_str().map(|s| s.starts_with("loc-")), Some(true));
        assert_ne!(w["lat"], json!(13.0));
    }

    #[test]
    fn home_snaps_to_the_fuzzed_home_point() {
        let p = Privacy::new(VIN, Some((12.5, 34.6)));
        assert_eq!(Some(p.coord(12.5001, 34.6001, 3)), p.home_f);
        let far = p.coord(13.5, 34.6, 3);
        let km = haversine_m((13.5, 34.6), far) / 1000.0;
        assert!((0.9..2.2).contains(&km), "{km}");
    }

    #[test]
    fn coordinate_ids_need_a_full_decimal_pair() {
        assert!(coord_pair_at("12.5_-34.6", 0).is_some());
        assert!(coord_pair_at("12_-34.6", 0).is_none());
        assert!(coord_pair_at("12.5-34.6", 0).is_none());
    }
}
