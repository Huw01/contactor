use serde_json::Value;

pub fn detailed_charge_open(raw: &str) -> bool {
    matches!(detailed_name(raw), "Starting" | "Charging")
}

pub fn detailed_charge_close(raw: &str) -> bool {
    matches!(
        detailed_name(raw),
        "Stopped" | "Complete" | "Disconnected" | "NoPower"
    )
}

pub fn frame_power_open(sigs: &serde_json::Map<String, Value>) -> bool {
    positive_kw(sigs.get("DCChargingPower")) || positive_kw(sigs.get("ACChargingPower"))
}

pub fn time_weighted_kw(samples: &[(i64, f64)]) -> Option<f64> {
    time_weighted_kw_masked(samples, &vec![true; samples.len()])
}

pub fn time_weighted_kw_masked(samples: &[(i64, f64)], keep: &[bool]) -> Option<f64> {
    if samples.is_empty() || keep.len() != samples.len() {
        return None;
    }
    if samples.len() == 1 {
        return keep[0].then_some(samples[0].1);
    }
    let mut num = 0.0;
    let mut den = 0.0;
    for i in 0..samples.len() - 1 {
        if !keep[i] {
            continue;
        }
        let dt = (samples[i + 1].0 - samples[i].0) as f64;
        if dt <= 0.0 {
            continue;
        }
        num += 0.5 * (samples[i].1 + samples[i + 1].1) * dt;
        den += dt;
    }
    (den > 0.0).then_some(num / den)
}

pub struct SessionEnergy {
    pub kwh: Option<f64>,
    pub source: Option<&'static str>,
}

pub fn session_energy(counter: &[(i64, f64)], power: &[(i64, f64)], t_end: i64) -> SessionEnergy {
    let reported = counter_from_reset(counter);
    let tail_from = counter
        .last()
        .map(|p| p.0)
        .unwrap_or(power.first().map(|p| p.0).unwrap_or(t_end));
    let tail = integrate_kwh(power, tail_from, t_end);
    match reported {
        Some(kwh) if tail > 1e-4 => SessionEnergy {
            kwh: Some(kwh + tail),
            source: Some("calculated"),
        },
        Some(kwh) => SessionEnergy {
            kwh: Some(kwh),
            source: Some("reported"),
        },
        None if tail > 1e-4 => SessionEnergy {
            kwh: Some(tail),
            source: Some("calculated"),
        },
        None => SessionEnergy {
            kwh: None,
            source: None,
        },
    }
}

pub fn counter_from_reset(samples: &[(i64, f64)]) -> Option<f64> {
    samples.last().map(|p| p.1.max(0.0))
}

pub fn integrate_kwh(samples: &[(i64, f64)], t_from: i64, t_to: i64) -> f64 {
    if t_to <= t_from || samples.len() < 2 {
        return 0.0;
    }
    let mut acc = 0.0;
    for w in samples.windows(2) {
        let dt_full = (w[1].0 - w[0].0) as f64;
        if dt_full <= 0.0 {
            continue;
        }
        let a = w[0].0.max(t_from);
        let b = w[1].0.min(t_to);
        if b <= a {
            continue;
        }
        let p0 = w[0].1 + (w[1].1 - w[0].1) * ((a - w[0].0) as f64 / dt_full);
        let p1 = w[0].1 + (w[1].1 - w[0].1) * ((b - w[0].0) as f64 / dt_full);
        acc += 0.5 * (p0 + p1) * ((b - a) as f64) / 3600.0;
    }
    acc.max(0.0)
}

fn detailed_name(raw: &str) -> &str {
    raw.strip_prefix("DetailedChargeState").unwrap_or(raw)
}

fn positive_kw(v: Option<&Value>) -> bool {
    v.and_then(Value::as_f64)
        .or_else(|| v.and_then(Value::as_i64).map(|n| n as f64))
        .or_else(|| v.and_then(Value::as_str).and_then(|s| s.parse().ok()))
        .is_some_and(|n| n > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Series {
        power: Vec<(i64, f64)>,
        counter: Vec<(i64, f64)>,
        keep: Vec<bool>,
    }

    fn series() -> Series {
        let t0 = 1_700_000_000;
        Series {
            power: vec![
                (t0, 10.0),
                (t0 + 60, 30.0),
                (t0 + 120, 120.0),
                (t0 + 600, 100.0),
                (t0 + 1200, 80.0),
                (t0 + 1800, 60.0),
                (t0 + 2100, 50.0),
                (t0 + 2200, 40.0),
                (t0 + 2280, 20.0),
                (t0 + 2640, 0.0),
            ],
            counter: vec![
                (t0 + 60, 0.22),
                (t0 + 600, 10.0),
                (t0 + 1200, 22.0),
                (t0 + 1800, 34.0),
                (t0 + 2100, 40.0),
            ],
            keep: vec![false, false, true, true, true, true, true, true, true, true],
        }
    }

    #[test]
    fn counter_uses_plug_in_reset_not_the_first_positive_sample() {
        let series = series();
        assert_eq!(counter_from_reset(&series.counter), Some(40.0));
        let first = series.counter[0].1;
        assert!((counter_from_reset(&series.counter).unwrap() - (40.0 - first)).abs() > 0.2);
    }

    #[test]
    fn tail_after_the_last_counter_is_added_and_labelled_calculated() {
        let series = series();
        let t_end = 1_700_000_000 + 2640;
        let energy = session_energy(&series.counter, &series.power, t_end);
        let kwh = energy.kwh.unwrap();
        assert!((kwh - 42.916666).abs() < 1e-6, "{kwh}");
        assert_eq!(energy.source, Some("calculated"));
        assert_eq!(
            session_energy(
                &series.counter,
                &series.power,
                series.counter.last().unwrap().0
            )
            .source,
            Some("reported")
        );
    }

    #[test]
    fn averages_are_time_weighted_and_the_clean_one_is_separate() {
        let series = series();
        let raw = time_weighted_kw(&series.power).unwrap();
        let clean = time_weighted_kw_masked(&series.power, &series.keep).unwrap();
        assert!((raw - 68.75).abs() < 1e-9, "{raw}");
        assert!((clean - 69.7619047619).abs() < 1e-6, "{clean}");
        assert!(clean > raw);
    }

    #[test]
    fn detailed_charge_edges_ignore_charge_state() {
        assert!(detailed_charge_open("DetailedChargeStateStarting"));
        assert!(detailed_charge_open("DetailedChargeStateCharging"));
        assert!(detailed_charge_open("Charging"));
        for close in [
            "Stopped",
            "Complete",
            "Disconnected",
            "NoPower",
            "DetailedChargeStateStopped",
            "DetailedChargeStateNoPower",
        ] {
            assert!(detailed_charge_close(close), "{close}");
            assert!(!detailed_charge_open(close), "{close}");
        }
        for ignore in [
            "ChargeStateCharging",
            "ChargeStateIdle",
            "ChargeStateClearFaults",
            "Idle",
            "ClearFaults",
            "DetailedChargeStateUnknown",
        ] {
            assert!(!detailed_charge_open(ignore), "{ignore}");
            assert!(!detailed_charge_close(ignore), "{ignore}");
        }
    }

    #[test]
    fn soc_delta_times_usable_capacity_cross_checks_the_session() {
        let series = series();
        let added = session_energy(&series.counter, &series.power, 1_700_000_000 + 2640)
            .kwh
            .unwrap();
        let usable = 54.0;
        let from_soc = (100.0 - 22.6) / 100.0 * usable;
        assert!(
            (added - from_soc).abs() < 1.5,
            "added {added} soc {from_soc}"
        );
    }
}
