use rusqlite::Row;
use rusqlite::types::{Type, ValueRef};

pub const FUTURE_SKEW_S: i64 = 120;
pub const MIN_PLAUSIBLE_TS: i64 = 1_262_304_000;
pub const WAKE_LAG_S: i64 = 5;
pub const WAKE_FOLLOW_S: i64 = 15;
pub const WAKE_GAP_S: i64 = 300;
pub const PARKED_DRAIN_MAX_KW: f64 = 15.0;
pub const PARKED_DRAIN_MAX_DT_S: i64 = 120;
pub const ENERGY_CAP_FACTOR: f64 = 1.1;
pub const FALLBACK_PACK_KWH: f64 = 130.0;
pub const ODOMETER_ROLLBACK_MI: f64 = 0.05;
pub const HOME_TRIM_M: f64 = 500.0;

pub const BOUNDS: [(&str, f64, f64); 22] = [
    ("PackCurrent", -2000.0, 1000.0),
    ("PackVoltage", 0.0, 600.0),
    ("VehicleSpeed", 0.0, 200.0),
    ("Soc", 0.0, 100.0),
    ("BatteryLevel", 0.0, 100.0),
    ("ChargeLimitSoc", 0.0, 100.0),
    ("EnergyRemaining", 0.0, 200.0),
    ("NominalFullPackEnergyKwh", 0.0, 200.0),
    ("LifetimeEnergyUsed", 0.0, 1.0e7),
    ("Odometer", 0.0, 1.0e7),
    ("RatedRange", 0.0, 1000.0),
    ("OutsideTemp", -60.0, 70.0),
    ("InsideTemp", -60.0, 90.0),
    ("ModuleTempMax", -60.0, 100.0),
    ("ModuleTempMin", -60.0, 100.0),
    ("GradeEstimatePercent", -60.0, 60.0),
    ("GpsHeading", 0.0, 360.0),
    ("ACChargingPower", 0.0, 50.0),
    ("DCChargingPower", 0.0, 500.0),
    ("ExpectedEnergyPercentAtTripArrival", -100.0, 100.0),
    ("MilesToArrival", 0.0, 5000.0),
    ("MinutesToArrival", 0.0, 10000.0),
];

pub const UNBOUNDED_ABS_MAX: f64 = 1.0e12;

pub fn bounds(name: &str) -> (f64, f64) {
    BOUNDS.iter().find(|b| b.0 == name).map_or((-UNBOUNDED_ABS_MAX, UNBOUNDED_ABS_MAX), |b| (b.1, b.2))
}

pub fn in_range(name: &str, v: f64) -> bool {
    let (lo, hi) = bounds(name);
    v.is_finite() && (lo..=hi).contains(&v)
}

pub fn out_of_range_sql() -> String {
    let named: Vec<String> = BOUNDS.iter().map(|(n, lo, hi)| format!("(name='{n}' AND (num<{lo:?} OR num>{hi:?}))")).collect();
    let known: Vec<String> = BOUNDS.iter().map(|(n, _, _)| format!("'{n}'")).collect();
    format!(
        "typeof(num) IN ('integer','real') AND ({} OR (name NOT IN ({}) AND (num<{:?} OR num>{:?})))",
        named.join(" OR "),
        known.join(","),
        -UNBOUNDED_ABS_MAX,
        UNBOUNDED_ABS_MAX
    )
}

pub fn is_future(ts: i64, now: i64) -> bool {
    ts > now.saturating_add(FUTURE_SKEW_S)
}

pub fn age_s(now: i64, then: i64) -> i64 {
    now.saturating_sub(then).max(0)
}

pub fn int_at(r: &Row, i: usize) -> rusqlite::Result<i64> {
    match r.get_ref(i)? {
        ValueRef::Integer(x) => Ok(x),
        ValueRef::Real(f) if f.is_finite() && f.abs() < 9.0e18 => Ok(f.floor() as i64),
        ValueRef::Null => Err(rusqlite::Error::InvalidColumnType(i, "null".into(), Type::Null)),
        _ => Err(rusqlite::Error::InvalidColumnType(i, "not an integer".into(), Type::Text)),
    }
}

pub fn opt_int_at(r: &Row, i: usize) -> rusqlite::Result<Option<i64>> {
    match r.get_ref(i)? {
        ValueRef::Null => Ok(None),
        _ => int_at(r, i).map(Some),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub ts: i64,
    pub recv: i64,
    pub resend: bool,
    pub v: f64,
}

pub fn wake_snapshots(rows: &[Sample]) -> Vec<bool> {
    (0..rows.len())
        .map(|i| {
            let r = rows[i];
            let lagged = !r.resend && r.recv.saturating_sub(r.ts) >= WAKE_LAG_S;
            let opens_burst = i == 0 || r.ts.saturating_sub(rows[i - 1].ts) >= WAKE_GAP_S;
            let superseded = rows.get(i + 1).is_some_and(|n| n.ts > r.ts && n.ts - r.ts <= WAKE_FOLLOW_S);
            lagged && opens_burst && superseded
        })
        .collect()
}

pub fn parked_drain_spikes(energy: &[Sample], parked_until: i64) -> Vec<bool> {
    let mut out = vec![false; energy.len()];
    for i in 0..energy.len().saturating_sub(1) {
        let (a, b) = (energy[i], energy[i + 1]);
        let dt = b.ts - a.ts;
        if b.ts > parked_until || dt <= 0 || dt > PARKED_DRAIN_MAX_DT_S {
            continue;
        }
        let kw = (a.v - b.v) * 3600.0 / dt as f64;
        if kw > PARKED_DRAIN_MAX_KW {
            out[i] = true;
        }
    }
    out
}

pub fn odometer_rollbacks(odo: &[(i64, f64)]) -> usize {
    odo.windows(2).filter(|w| w[1].1 < w[0].1 - ODOMETER_ROLLBACK_MI).count()
}

pub fn per_km(energy_kwh: Option<f64>, dist_km: f64) -> Option<f64> {
    let e = energy_kwh.filter(|e| e.is_finite())?;
    let r = e * 1000.0 / dist_km;
    (dist_km.is_finite() && dist_km >= 1.0 && r.is_finite()).then_some(r)
}

pub fn energy_cap_kwh(nominal_pack_kwh: Option<f64>) -> f64 {
    ENERGY_CAP_FACTOR * nominal_pack_kwh.filter(|p| in_range("NominalFullPackEnergyKwh", *p) && *p > 0.0).unwrap_or(FALLBACK_PACK_KWH)
}

pub fn parse_home(s: &str) -> Result<(f64, f64), String> {
    let parts: Vec<&str> = s.split(',').map(str::trim).collect();
    let [a, b] = parts[..] else { return Err(format!("--home must be LAT,LON (got {s:?})")) };
    let (lat, lon): (f64, f64) = match (a.parse(), b.parse()) {
        (Ok(x), Ok(y)) => (x, y),
        _ => return Err(format!("--home must be two numbers LAT,LON (got {s:?})")),
    };
    if !lat.is_finite() || !lon.is_finite() || !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err(format!("--home must be finite, lat in [-90, 90] and lon in [-180, 180] (got {s:?})"));
    }
    Ok((lat, lon))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(ts: i64, recv: i64, v: f64) -> Sample {
        Sample { ts, recv, resend: false, v }
    }

    #[test]
    fn drive_one_wake_frame_is_quarantined_and_baseline_is_56_00() {
        let t = 1_797_097_626;
        let er = vec![s(t, t + 7, 56.12), s(t + 7, t + 7, 56.00), s(t + 300, t + 301, 55.75)];
        let q = wake_snapshots(&er);
        assert_eq!(q, vec![true, false, false]);
        let first_live = er.iter().zip(&q).find(|(_, q)| !**q).map(|(r, _)| r.v);
        assert_eq!(first_live, Some(56.00));
        let cabin = vec![s(t, t + 7, 5.1), s(t + 7, t + 8, 14.6)];
        assert_eq!(wake_snapshots(&cabin), vec![true, false]);
    }

    #[test]
    fn live_frames_and_resends_are_never_quarantined() {
        let t = 1000;
        assert_eq!(wake_snapshots(&[s(t, t + 1, 1.0), s(t + 5, t + 6, 2.0)]), vec![false, false]);
        let resend = Sample { ts: t, recv: t + 900, resend: true, v: 1.0 };
        assert_eq!(wake_snapshots(&[resend, s(t + 5, t + 905, 2.0)]), vec![false, false]);
        assert_eq!(wake_snapshots(&[s(t, t + 9, 1.0)]), vec![false], "an unsuperseded frame is the only value and stays");
    }

    #[test]
    fn parked_drain_over_15_kw_flags_the_stale_sample() {
        let t = 0;
        let er = vec![s(t, t, 56.12), s(t + 7, t + 7, 56.00), s(t + 600, t + 600, 55.99)];
        assert_eq!(parked_drain_spikes(&er, t + 1000), vec![true, false, false]);
        assert_eq!(parked_drain_spikes(&er, t + 5), vec![false, false, false], "driving drain is not checked");
        let slow = vec![s(0, 0, 56.0), s(60, 60, 55.99)];
        assert_eq!(parked_drain_spikes(&slow, 100), vec![false, false]);
    }

    #[test]
    fn range_bounds_reject_fuzz_values() {
        assert!(!in_range("PackCurrent", -1.0e9));
        assert!(in_range("PackCurrent", -659.0));
        assert!(!in_range("VehicleSpeed", -50.0));
        assert!(!in_range("VehicleSpeed", 1.0e308));
        assert!(!in_range("Soc", -412.0));
        assert!(!in_range("Soc", f64::NAN));
        assert!(in_range("PackVoltage", 60.46), "open-contactor wake voltage is real data");
        assert!(!in_range("SomethingElse", f64::INFINITY));
        assert!(out_of_range_sql().contains("name='PackCurrent' AND (num<-2000.0 OR num>1000.0)"));
    }

    #[test]
    fn per_km_is_none_never_zero_or_huge_on_bad_distance() {
        assert_eq!(per_km(Some(2.12), 8.79).map(|x| x.round()), Some(241.0));
        assert_eq!(per_km(Some(2.0), 0.0), None);
        assert_eq!(per_km(Some(2.0), f64::INFINITY), None);
        assert_eq!(per_km(Some(2.0), f64::NAN), None);
        assert_eq!(per_km(Some(f64::INFINITY), 10.0), None);
        assert_eq!(per_km(None, 10.0), None);
    }

    #[test]
    fn time_guards_clamp_and_reject() {
        assert!(is_future(1_000_121, 1_000_000));
        assert!(!is_future(1_000_120, 1_000_000));
        assert!(is_future(i64::MAX, i64::MAX - 10) || !is_future(i64::MAX, i64::MAX));
        assert_eq!(age_s(100, 200), 0);
        assert_eq!(age_s(100, i64::MIN), i64::MAX);
        assert_eq!(age_s(100, 40), 60);
        assert_eq!(odometer_rollbacks(&[(0, 500.0), (5, 500.04), (10, 400.0), (15, 400.1)]), 1);
        assert_eq!(odometer_rollbacks(&[(0, 500.0), (5, 499.99)]), 0);
    }

    #[test]
    fn home_parse_rejects_non_finite_and_out_of_range() {
        assert_eq!(parse_home("45.5, -73.6"), Ok((45.5, -73.6)));
        for bad in ["NaN,NaN", "inf,0", "0,-inf", "91,0", "0,181", "1", "a,b", "1,2,3"] {
            assert!(parse_home(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn energy_cap_uses_nominal_pack_or_fallback() {
        assert!((energy_cap_kwh(Some(62.78)) - 69.058).abs() < 1e-9);
        assert_eq!(energy_cap_kwh(None), 143.0);
        assert_eq!(energy_cap_kwh(Some(f64::NAN)), 143.0);
    }
}
