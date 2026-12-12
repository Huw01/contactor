use serde_json::{Map, Value, json};

pub const DIVERGENCE_THRESHOLD: f64 = 0.25;
pub const NOISE_FLOOR_KWH: f64 = 0.25;
pub const PACK_CURRENT_DISCHARGE_SIGN: f64 = -1.0;
pub const CURRENT_SIGN_LABEL: &str = "negative_discharge_verified";
pub const INTEGRAL_MAX_GAP_S: i64 = 30;
pub const INTEGRAL_MAX_VOLTAGE_AGE_S: i64 = 10;
pub const ER_RESOLUTION_KWH: f64 = 0.25;
pub const CONFIDENT_KWH: f64 = 1.0;
pub const MIN_WINDOW_S: i64 = 60;
pub const POST_PARK_WINDOW_S: i64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confidence {
    High,
    Low,
    Unknown,
}

impl Confidence {
    pub const fn as_str(self) -> &'static str {
        match self {
            Confidence::High => "high",
            Confidence::Low => "low",
            Confidence::Unknown => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnergySource {
    EnergyRemaining,
    LifetimeEnergyUsed,
    PackIntegral,
}

impl EnergySource {
    pub const PRIORITY: [EnergySource; 3] = [EnergySource::EnergyRemaining, EnergySource::LifetimeEnergyUsed, EnergySource::PackIntegral];
    pub const CANONICAL: EnergySource = EnergySource::EnergyRemaining;

    pub const fn as_str(self) -> &'static str {
        match self {
            EnergySource::EnergyRemaining => "energy_remaining",
            EnergySource::LifetimeEnergyUsed => "lifetime_energy_used",
            EnergySource::PackIntegral => "pack_integral",
        }
    }

    pub fn is_canonical(self) -> bool {
        self == Self::CANONICAL
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnergyReadings {
    pub remaining: Option<f64>,
    pub lifetime: Option<f64>,
    pub integral: Option<f64>,
}

impl EnergyReadings {
    pub fn get(&self, s: EnergySource) -> Option<f64> {
        match s {
            EnergySource::EnergyRemaining => self.remaining,
            EnergySource::LifetimeEnergyUsed => self.lifetime,
            EnergySource::PackIntegral => self.integral,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divergence {
    pub max_pct: f64,
    pub low: EnergySource,
    pub high: EnergySource,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnergyVerdict {
    pub readings: EnergyReadings,
    pub kwh: Option<f64>,
    pub source: Option<EnergySource>,
    pub divergence: Option<Divergence>,
    pub window_s: Option<i64>,
    pub incomplete: bool,
    pub out_of_range: bool,
}

pub fn pack_power_w(volts: f64, amps: f64) -> f64 {
    PACK_CURRENT_DISCHARGE_SIGN * volts * amps
}

pub fn relative_divergence(a: f64, b: f64) -> Option<f64> {
    let hi = a.abs().max(b.abs());
    (hi >= NOISE_FLOOR_KWH).then(|| (a - b).abs() / hi)
}

pub fn resolve(readings: EnergyReadings) -> EnergyVerdict {
    let picked = EnergySource::PRIORITY.iter().find_map(|&s| readings.get(s).map(|v| (s, v)));
    let present: Vec<(EnergySource, f64)> = EnergySource::PRIORITY.iter().filter_map(|&s| readings.get(s).map(|v| (s, v))).collect();
    let mut worst: Option<Divergence> = None;
    for (i, &(sa, a)) in present.iter().enumerate() {
        for &(sb, b) in &present[i + 1..] {
            let Some(d) = relative_divergence(a, b) else { continue };
            if d > DIVERGENCE_THRESHOLD && worst.is_none_or(|w| d > w.max_pct) {
                let (low, high) = if a <= b { (sa, sb) } else { (sb, sa) };
                worst = Some(Divergence { max_pct: d, low, high });
            }
        }
    }
    EnergyVerdict { readings, kwh: picked.map(|p| p.1), source: picked.map(|p| p.0), divergence: worst, ..EnergyVerdict::default() }
}

pub fn common_window(spans: &[(i64, i64)]) -> Option<(i64, i64)> {
    let from = spans.iter().map(|s| s.0).max()?;
    let to = spans.iter().map(|s| s.1).min()?;
    (to - from >= MIN_WINDOW_S).then_some((from, to))
}

pub fn resolve_windowed(full: EnergyReadings, windowed: Option<(EnergyReadings, i64)>) -> EnergyVerdict {
    let base = resolve(full);
    match windowed {
        Some((w, secs)) => EnergyVerdict { divergence: resolve(w).divergence, window_s: Some(secs), ..base },
        None => EnergyVerdict { divergence: None, window_s: None, ..base },
    }
}

pub fn pack_integral_kwh(volts: &[(i64, f64)], amps: &[(i64, f64)]) -> Option<f64> {
    let mut pts: Vec<(i64, f64)> = Vec::with_capacity(amps.len());
    for &(t, i) in amps {
        let k = volts.partition_point(|&(vt, _)| vt <= t);
        if let Some(&(vt, v)) = k.checked_sub(1).and_then(|k| volts.get(k)) {
            if t - vt <= INTEGRAL_MAX_VOLTAGE_AGE_S {
                pts.push((t, pack_power_w(v, i)));
            }
        }
    }
    let mut joules = 0.0;
    let mut segments = 0usize;
    for w in pts.windows(2) {
        let dt = w[1].0 - w[0].0;
        if dt > 0 && dt <= INTEGRAL_MAX_GAP_S {
            joules += (w[0].1 + w[1].1) / 2.0 * dt as f64;
            segments += 1;
        }
    }
    (segments > 0).then(|| joules / 3.6e6)
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn opt3(v: Option<f64>) -> Value {
    v.map_or(Value::Null, |x| json!(round3(x)))
}

impl EnergyVerdict {
    pub fn canonical(&self) -> bool {
        self.source.is_some_and(EnergySource::is_canonical)
    }

    pub fn with_guards(mut self, cap_kwh: f64, incomplete: bool) -> Self {
        self.incomplete = incomplete;
        if self.kwh.is_some_and(|k| !k.is_finite() || k.abs() > cap_kwh) {
            self.kwh = None;
            self.out_of_range = true;
        }
        self
    }

    pub fn confidence(&self) -> Confidence {
        match self.kwh {
            None => Confidence::Unknown,
            Some(k) if k.abs() < CONFIDENT_KWH || self.incomplete => Confidence::Low,
            Some(_) => Confidence::High,
        }
    }

    pub fn counters_json(&self) -> Value {
        json!({
            "energy_remaining": opt3(self.readings.remaining),
            "lifetime_energy_used": opt3(self.readings.lifetime),
            "pack_integral": opt3(self.readings.integral),
        })
    }

    pub fn divergence_json(&self) -> Value {
        self.divergence.map_or(Value::Null, |d| {
            json!({
                "max_pct": (d.max_pct * 1000.0).round() / 10.0,
                "threshold_pct": DIVERGENCE_THRESHOLD * 100.0,
                "low_source": d.low.as_str(),
                "high_source": d.high.as_str(),
                "canonical_source": self.source.map(EnergySource::as_str),
            })
        })
    }

    pub fn insert_into(&self, m: &mut Map<String, Value>) {
        m.insert("energy_used_kwh".into(), opt3(self.kwh));
        m.insert("energy_source".into(), self.source.map_or(Value::Null, |s| json!(s.as_str())));
        m.insert("energy_canonical".into(), json!(self.canonical()));
        m.insert("energy_counters_kwh".into(), self.counters_json());
        m.insert("energy_counter_divergence".into(), self.divergence_json());
        m.insert("energy_divergence_window_s".into(), self.window_s.map_or(Value::Null, |w| json!(w)));
        m.insert("energy_incomplete".into(), json!(self.incomplete));
        m.insert("energy_out_of_range".into(), json!(self.out_of_range));
        m.insert("energy_confidence".into(), json!(self.confidence().as_str()));
        m.insert("energy_resolution_kwh".into(), if self.source == Some(EnergySource::EnergyRemaining) { json!(ER_RESOLUTION_KWH) } else { Value::Null });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(a: Option<f64>, b: Option<f64>, c: Option<f64>) -> EnergyReadings {
        EnergyReadings { remaining: a, lifetime: b, integral: c }
    }

    #[test]
    fn drive_one_flags_divergence_and_keeps_energy_remaining() {
        let v = resolve(r(Some(2.12), Some(2.67), Some(1.35)));
        assert_eq!(v.source, Some(EnergySource::EnergyRemaining));
        assert_eq!(v.kwh, Some(2.12));
        assert!(v.canonical());
        let d = v.divergence.expect("drive 1 must diverge");
        assert!(d.max_pct > 0.45 && d.max_pct < 0.55);
        assert_eq!((d.low, d.high), (EnergySource::PackIntegral, EnergySource::LifetimeEnergyUsed));
    }

    #[test]
    fn concordant_trip_is_not_flagged() {
        let v = resolve(r(Some(5.0), Some(5.2), Some(4.9)));
        assert!(v.divergence.is_none());
        assert_eq!(v.kwh, Some(5.0));
    }

    #[test]
    fn exactly_at_threshold_is_not_flagged() {
        let v = resolve(r(Some(4.0), Some(3.0), None));
        assert!((relative_divergence(4.0, 3.0).unwrap() - DIVERGENCE_THRESHOLD).abs() < 1e-12);
        assert!(v.divergence.is_none());
        assert!(resolve(r(Some(4.0), Some(2.9), None)).divergence.is_some());
    }

    #[test]
    fn noise_floor_suppresses_tiny_trips() {
        assert!(resolve(r(Some(0.02), Some(0.2), Some(-0.01))).divergence.is_none());
        assert!(relative_divergence(0.24, 0.0).is_none());
        assert!(relative_divergence(0.25, 0.0).is_some());
    }

    #[test]
    fn fallback_order_is_tagged_never_silent() {
        let v = resolve(r(None, Some(2.67), Some(1.35)));
        assert_eq!((v.source, v.kwh, v.canonical()), (Some(EnergySource::LifetimeEnergyUsed), Some(2.67), false));
        let v = resolve(r(None, None, Some(1.35)));
        assert_eq!((v.source, v.kwh, v.canonical()), (Some(EnergySource::PackIntegral), Some(1.35), false));
        let v = resolve(r(None, None, None));
        assert_eq!((v.source, v.kwh), (None, None));
        let mut m = Map::new();
        v.insert_into(&mut m);
        assert_eq!(m["energy_source"], Value::Null);
        assert_eq!(m["energy_canonical"], json!(false));
    }

    #[test]
    fn canonical_priority_is_pinned() {
        assert_eq!(EnergySource::CANONICAL, EnergySource::EnergyRemaining);
        assert_eq!(EnergySource::PRIORITY[0], EnergySource::CANONICAL);
        assert_eq!(DIVERGENCE_THRESHOLD, 0.25);
        assert_eq!(NOISE_FLOOR_KWH, 0.25);
    }

    #[test]
    fn divergence_only_counts_on_the_shared_window() {
        let full = r(Some(2.12), Some(2.67), Some(1.35));
        let windowed = r(Some(1.50), Some(1.62), Some(1.41));
        let v = resolve_windowed(full, Some((windowed, 600)));
        assert_eq!(v.kwh, Some(2.12));
        assert!(v.divergence.is_none(), "aligned counters agree within 15%");
        assert_eq!(v.window_s, Some(600));
        let v = resolve_windowed(full, None);
        assert!(v.divergence.is_none() && v.window_s.is_none());
        let v = resolve_windowed(full, Some((r(Some(2.0), Some(1.0), None), 900)));
        assert!(v.divergence.is_some());
    }

    #[test]
    fn common_window_needs_a_minute_of_overlap() {
        assert_eq!(common_window(&[(0, 600), (100, 900), (50, 500)]), Some((100, 500)));
        assert_eq!(common_window(&[(0, 100), (90, 200)]), None);
        assert_eq!(common_window(&[]), None);
    }

    #[test]
    fn guards_cap_energy_and_grade_confidence() {
        let v = resolve(r(Some(8.0e13), None, None)).with_guards(69.0, false);
        assert_eq!((v.kwh, v.out_of_range), (None, true));
        assert_eq!(v.confidence(), Confidence::Unknown);
        let v = resolve(r(Some(2.12), None, None)).with_guards(69.0, false);
        assert_eq!(v.confidence(), Confidence::High);
        let v = resolve(r(Some(0.6), None, None)).with_guards(69.0, false);
        assert_eq!(v.confidence(), Confidence::Low);
        let v = resolve(r(Some(2.12), None, None)).with_guards(69.0, true);
        assert_eq!(v.confidence(), Confidence::Low);
        let mut m = Map::new();
        v.insert_into(&mut m);
        assert_eq!((m["energy_incomplete"].clone(), m["energy_resolution_kwh"].clone()), (json!(true), json!(0.25)));
    }

    #[test]
    fn negative_current_is_discharge() {
        assert!(pack_power_w(350.0, -100.0) > 0.0);
        assert!(pack_power_w(350.0, 50.0) < 0.0);
        assert_eq!(PACK_CURRENT_DISCHARGE_SIGN, -1.0);
    }

    #[test]
    fn integral_counts_discharge_positive_and_skips_gaps() {
        let volts: Vec<(i64, f64)> = (0..=4).map(|k| (k * 5, 360.0)).collect();
        let amps: Vec<(i64, f64)> = vec![(0, -100.0), (5, -100.0), (10, -100.0), (15, -100.0), (20, -100.0)];
        let e = pack_integral_kwh(&volts, &amps).unwrap();
        assert!((e - 360.0 * 100.0 * 20.0 / 3.6e6).abs() < 1e-9);
        let gappy: Vec<(i64, f64)> = vec![(0, -100.0), (5, -100.0), (65, -100.0), (70, -100.0)];
        let volts2: Vec<(i64, f64)> = vec![(0, 360.0), (65, 360.0)];
        let e2 = pack_integral_kwh(&volts2, &gappy).unwrap();
        assert!((e2 - 360.0 * 100.0 * 10.0 / 3.6e6).abs() < 1e-9);
        assert!(pack_integral_kwh(&volts, &[(0, -100.0)]).is_none());
    }

    #[test]
    fn regen_reduces_the_integral() {
        let volts = vec![(0, 350.0), (5, 350.0), (10, 350.0)];
        let amps = vec![(0, -80.0), (5, 80.0), (10, 80.0)];
        let e = pack_integral_kwh(&volts, &amps).unwrap();
        assert!(e < 0.0);
    }

    #[test]
    fn stale_voltage_is_not_paired() {
        let volts = vec![(0, 350.0)];
        let amps = vec![(100, -50.0), (105, -50.0)];
        assert!(pack_integral_kwh(&volts, &amps).is_none());
    }
}
