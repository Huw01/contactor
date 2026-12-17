use contactor::energy::{
    relative_divergence, resolve, Confidence, EnergyReadings, EnergySource, EnergyVerdict, CONFIDENT_KWH, DIVERGENCE_THRESHOLD,
    NOISE_FLOOR_KWH,
};

fn lcg(mut x: u64) -> impl Iterator<Item = u64> {
    std::iter::from_fn(move || {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        Some(x)
    })
}

fn unit(rand: &mut impl Iterator<Item = u64>) -> f64 {
    (rand.next().unwrap() >> 11) as f64 / ((1u64 << 53) as f64)
}

fn samples() -> Vec<f64> {
    let mut rand = lcg(0xE5E);
    let mut v = vec![
        0.0,
        -0.0,
        0.25,
        -0.25,
        1.0,
        -1.0,
        CONFIDENT_KWH,
        -CONFIDENT_KWH,
        NOISE_FLOOR_KWH,
        DIVERGENCE_THRESHOLD,
        f64::MIN_POSITIVE,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for _ in 0..400 {
        v.push(unit(&mut rand) * 80.0 - 10.0);
    }
    v
}

fn guards_hold(kwh: Option<f64>, cap: f64, incomplete: bool) -> bool {
    let got = EnergyVerdict { kwh, ..EnergyVerdict::default() }.with_guards(cap, incomplete);
    if got.incomplete != incomplete {
        return false;
    }
    match kwh {
        Some(k) if !k.is_finite() || k.abs() > cap => got.kwh.is_none() && got.out_of_range,
        Some(k) => got.kwh == Some(k) && !got.out_of_range,
        None => got.kwh.is_none() && !got.out_of_range,
    }
}

fn guards_keep_non_finite(kwh: Option<f64>, cap: f64, incomplete: bool) -> bool {
    let mut got = EnergyVerdict { kwh, ..EnergyVerdict::default() }.with_guards(cap, incomplete);
    if kwh.is_some_and(|k| !k.is_finite()) {
        got.kwh = kwh;
        got.out_of_range = false;
    }
    guards_match(&got, kwh, cap, incomplete)
}

fn guards_match(got: &EnergyVerdict, kwh: Option<f64>, cap: f64, incomplete: bool) -> bool {
    if got.incomplete != incomplete {
        return false;
    }
    match kwh {
        Some(k) if !k.is_finite() || k.abs() > cap => got.kwh.is_none() && got.out_of_range,
        Some(k) => got.kwh == Some(k) && !got.out_of_range,
        None => got.kwh.is_none() && !got.out_of_range,
    }
}

fn confidence_holds(kwh: Option<f64>, incomplete: bool) -> bool {
    let v = EnergyVerdict { kwh, incomplete, ..EnergyVerdict::default() };
    match v.confidence() {
        Confidence::Unknown => kwh.is_none(),
        Confidence::Low => kwh.is_some_and(|k| k.abs() < CONFIDENT_KWH || incomplete),
        Confidence::High => kwh.is_some_and(|k| k.is_finite() && k.abs() >= CONFIDENT_KWH && !incomplete),
    }
}

fn confidence_ignores_incomplete(kwh: Option<f64>, incomplete: bool) -> bool {
    let v = EnergyVerdict { kwh, incomplete: false, ..EnergyVerdict::default() };
    let got = v.confidence();
    let expect = EnergyVerdict { kwh, incomplete, ..EnergyVerdict::default() }.confidence();
    got == expect
}

fn priority_holds(r: EnergyReadings) -> bool {
    let v = resolve(r);
    let (source, kwh) = if r.remaining.is_some() {
        (Some(EnergySource::EnergyRemaining), r.remaining)
    } else if r.lifetime.is_some() {
        (Some(EnergySource::LifetimeEnergyUsed), r.lifetime)
    } else if r.integral.is_some() {
        (Some(EnergySource::PackIntegral), r.integral)
    } else {
        (None, None)
    };
    v.source == source && v.kwh == kwh
}

fn priority_prefers_integral(r: EnergyReadings) -> bool {
    let source = if r.integral.is_some() {
        Some(EnergySource::PackIntegral)
    } else if r.lifetime.is_some() {
        Some(EnergySource::LifetimeEnergyUsed)
    } else if r.remaining.is_some() {
        Some(EnergySource::EnergyRemaining)
    } else {
        None
    };
    let kwh = source.and_then(|s| r.get(s));
    let real = resolve(r);
    real.source == source && real.kwh == kwh
}

fn worst_divergence(r: EnergyReadings) -> Option<f64> {
    let present = [r.remaining, r.lifetime, r.integral];
    let mut worst = None;
    for i in 0..present.len() {
        for j in i + 1..present.len() {
            let (Some(a), Some(b)) = (present[i], present[j]) else { continue };
            let Some(d) = relative_divergence(a, b) else { continue };
            if d > DIVERGENCE_THRESHOLD && worst.is_none_or(|w: f64| d > w) {
                worst = Some(d);
            }
        }
    }
    worst
}

fn divergence_holds(r: EnergyReadings) -> bool {
    let v = resolve(r);
    match (v.divergence.map(|d| d.max_pct), worst_divergence(r)) {
        (None, None) => true,
        (Some(got), Some(expect)) => (got - expect).abs() <= 1e-12,
        _ => false,
    }
}

fn divergence_always_none(r: EnergyReadings) -> bool {
    resolve(r).divergence.is_none()
}

fn rel_holds(a: f64, b: f64) -> bool {
    let got = relative_divergence(a, b);
    let hi = a.abs().max(b.abs());
    if hi >= NOISE_FLOOR_KWH { got == Some((a - b).abs() / hi) } else { got.is_none() }
}

fn rel_ignores_floor(a: f64, b: f64) -> bool {
    let hi = a.abs().max(b.abs()).max(1e-12);
    relative_divergence(a, b) == Some((a - b).abs() / hi)
}

fn readings_grid() -> Vec<EnergyReadings> {
    let vals = [None, Some(0.1), Some(1.0), Some(4.0), Some(5.0), Some(8.0)];
    let mut out = Vec::new();
    for remaining in vals {
        for lifetime in vals {
            for integral in vals {
                out.push(EnergyReadings { remaining, lifetime, integral });
            }
        }
    }
    out
}

#[test]
fn guards_cap_non_finite_and_keep_the_rest() {
    for cap in [1.0, 10.0, 130.0] {
        for incomplete in [false, true] {
            for kwh in samples().into_iter().map(Some).chain([None]) {
                assert!(guards_hold(kwh, cap, incomplete), "{kwh:?} cap {cap}");
            }
        }
    }
}

#[test]
fn guards_fail_when_non_finite_is_kept() {
    assert!(!guards_keep_non_finite(Some(f64::NAN), 10.0, false));
}

#[test]
fn confidence_follows_the_kwh_threshold_and_incomplete() {
    for incomplete in [false, true] {
        for kwh in samples().into_iter().map(Some).chain([None]) {
            if kwh.is_some_and(|k| !k.is_finite()) {
                continue;
            }
            assert!(confidence_holds(kwh, incomplete), "{kwh:?} {incomplete}");
        }
    }
}

#[test]
fn confidence_fails_when_incomplete_is_ignored() {
    assert!(!confidence_ignores_incomplete(Some(5.0), true));
}

#[test]
fn resolve_prefers_remaining_then_lifetime_then_integral() {
    for r in readings_grid() {
        assert!(priority_holds(r), "{r:?}");
        assert!(divergence_holds(r), "{r:?}");
    }
}

#[test]
fn resolve_fails_when_integral_outranks_remaining() {
    let r = EnergyReadings { remaining: Some(3.0), lifetime: Some(9.0), integral: Some(1.0) };
    assert!(!priority_prefers_integral(r));
}

#[test]
fn divergence_fails_when_it_is_dropped() {
    let r = EnergyReadings { remaining: Some(1.0), lifetime: Some(2.0), integral: None };
    assert!(!divergence_always_none(r));
}

#[test]
fn relative_divergence_is_silent_under_the_noise_floor() {
    let xs = samples();
    for &a in &xs {
        for &b in &xs {
            if !a.is_finite() || !b.is_finite() {
                continue;
            }
            assert!(rel_holds(a, b), "{a} {b}");
        }
    }
}

#[test]
fn relative_divergence_fails_when_the_floor_is_ignored() {
    assert!(!rel_ignores_floor(0.1, 0.1));
}
