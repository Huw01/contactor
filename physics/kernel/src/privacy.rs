use crate::const_set::{EARTH_R_M, STRIP_M};

pub struct RawLatLon {
    lat: f64,
    lon: f64,
}

impl RawLatLon {
    pub(crate) fn seal(lat: f64, lon: f64) -> Self {
        Self { lat, lon }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct LocalMeters {
    pub east_m: f64,
    pub north_m: f64,
}

pub fn relative_track_from_degrees(lat: &[f64], lon: &[f64]) -> Vec<LocalMeters> {
    if lat.len() != lon.len() || lat.is_empty() {
        return Vec::new();
    }
    let origin = RawLatLon::seal(lat[0], lon[0]);
    let local: Vec<LocalMeters> = lat
        .iter()
        .zip(lon)
        .map(|(la, lo)| project(&origin, &RawLatLon::seal(*la, *lo)))
        .collect();
    strip_local(&local)
}

pub fn kept_indices(local: &[LocalMeters]) -> Vec<usize> {
    if local.len() < 2 {
        return Vec::new();
    }
    let mut s = Vec::with_capacity(local.len());
    s.push(0.0);
    for i in 1..local.len() {
        let de = local[i].east_m - local[i - 1].east_m;
        let dn = local[i].north_m - local[i - 1].north_m;
        s.push(s[i - 1] + de.hypot(dn));
    }
    let total = s[s.len() - 1];
    if total < STRIP_M * 2.0 {
        return Vec::new();
    }
    (0..local.len()).filter(|&i| s[i] + 1e-6 >= STRIP_M && s[i] <= total - STRIP_M + 1e-6).collect()
}

pub fn strip_local(local: &[LocalMeters]) -> Vec<LocalMeters> {
    let idx = kept_indices(local);
    if idx.is_empty() {
        return Vec::new();
    }
    let e0 = local[idx[0]].east_m;
    let n0 = local[idx[0]].north_m;
    idx.into_iter()
        .map(|i| LocalMeters { east_m: local[i].east_m - e0, north_m: local[i].north_m - n0 })
        .collect()
}

fn project(origin: &RawLatLon, p: &RawLatLon) -> LocalMeters {
    let lat0 = origin.lat.to_radians();
    LocalMeters {
        east_m: (p.lon - origin.lon).to_radians() * EARTH_R_M * lat0.cos(),
        north_m: (p.lat - origin.lat).to_radians() * EARTH_R_M,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ends_are_stripped_and_rebased() {
        let n = 120;
        let mut pts = Vec::new();
        for i in 0..n {
            pts.push(LocalMeters { east_m: 0.0, north_m: i as f64 * 20.0 });
        }
        let kept = strip_local(&pts);
        assert!(!kept.is_empty());
        assert!(kept[0].east_m.abs() < 1e-9);
        assert!(kept[0].north_m.abs() < 1e-9);
        let span = kept.last().unwrap().north_m;
        assert!(span > 1_000.0);
        assert!(span < 1_500.0);
        let short = strip_local(&pts[..20]);
        assert!(short.is_empty());
    }

    #[test]
    fn degrees_never_come_back_out() {
        let n = 120;
        let mut lat = Vec::new();
        let mut lon = Vec::new();
        for i in 0..n {
            lat.push(10.0 + i as f64 * (20.0 / 111_320.0));
            lon.push(20.0);
        }
        let kept = relative_track_from_degrees(&lat, &lon);
        assert!(kept.len() > 10);
        assert!(kept[0].north_m.abs() < 1e-6);
        assert!(kept.last().unwrap().north_m > 1_000.0);
        assert!(kept.iter().all(|p| (p.east_m - 12.25).abs() > 0.5 && (p.north_m - 33.5).abs() > 0.5));
    }
}
