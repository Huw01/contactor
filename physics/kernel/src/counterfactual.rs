use crate::const_set::{RK4_H_S, SPEED_GATE_MS, V_FLOOR_MS};
use crate::ode::{self, Vehicle};
use serde_json::{json, Map, Value};

const REGEN_PEAK_W: f64 = 85_000.0;
const REGEN_FORCE_N: f64 = 5_500.0;
const REGEN_TEMP_FULL_C: f64 = 20.0;
const REGEN_TEMP_ZERO_C: f64 = -15.0;
const REGEN_SOC_FULL: f64 = 0.85;
const REGEN_SOC_ZERO: f64 = 1.0;
const ISA_K: f64 = 288.15;
const ZERO_C_K: f64 = 273.15;
const T_CAP_S: f64 = 240.0;
const BAND_DV: f64 = 0.01;
const RK_DIV: f64 = 4.0;
const SYM_DIV: f64 = 50.0;

const PERSONAL: &[&str] = &[
    "vin",
    "home",
    "email",
    "phone",
    "address",
    "name",
    "gps",
    "lat",
    "lon",
    "latitude",
    "longitude",
    "lng",
];

const TOP_KEYS: &[&str] = &[
    "samples",
    "vehicle",
    "target_speed_ms",
    "soc",
    "pack_temp_c",
    "ambient_temp_c",
    "wind_ms",
    "entry_speed_scales",
    "entry_speeds_ms",
    "mu",
];

const VEHICLE_KEYS: &[&str] = &[
    "mass_kg",
    "gamma",
    "rho",
    "cda",
    "cd",
    "crr",
    "eta",
    "g",
    "regen_peak_w",
    "regen_force_n",
    "regen_temp_full_c",
    "regen_temp_zero_c",
    "regen_soc_full",
    "regen_soc_zero",
];

const SAMPLE_KEYS: &[&str] = &[
    "t_s",
    "v_ms",
    "voltage_v",
    "current_a",
    "pack_power_w",
    "grade_rad",
    "grade_pct",
    "sin_grade",
    "wind_ms",
    "ambient_temp_c",
    "pack_temp_c",
    "soc",
];

const SURFACES: [(f64, &str); 4] = [
    (0.25, "glare_ice"),
    (0.40, "packed_snow"),
    (0.60, "cold_wet_salted_asphalt"),
    (0.85, "dry_asphalt"),
];

const DEFAULT_SCALES: [f64; 3] = [0.9, 0.8, 0.7];

struct Car {
    mass_kg: f64,
    gamma: f64,
    rho_ref: f64,
    cda: f64,
    cd: f64,
    crr: f64,
    eta: f64,
    g: f64,
}

struct RegenMap {
    peak_w: f64,
    force_n: f64,
    temp_full_c: f64,
    temp_zero_c: f64,
    soc_full: f64,
    soc_zero: f64,
}

struct Series {
    t: Vec<f64>,
    v: Vec<f64>,
    p: Vec<f64>,
    theta: Vec<f64>,
    wind: Vec<f64>,
    ambient: Vec<f64>,
    pack_temp: Vec<f64>,
    soc: Vec<f64>,
}

struct Road {
    s: Vec<f64>,
    theta: Vec<f64>,
    wind: Vec<f64>,
    rho: Vec<f64>,
}

struct Baseline {
    duration_s: f64,
    distance_m: f64,
    v_entry_ms: f64,
    v_exit_ms: f64,
    kinetic_delta_j: f64,
    aero_drag_j: f64,
    rolling_j: f64,
    grade_potential_j: f64,
    regen_pack_j: f64,
    regen_wheel_j: f64,
    trac_wheel_j: f64,
    drivetrain_loss_j: f64,
    friction_brake_j: f64,
    raw_residual_j: f64,
    balance_residual_j: f64,
    closure_j: f64,
}

struct RegenOut {
    reached: bool,
    distance_m: f64,
    time_s: f64,
    distance_closed_m: Option<f64>,
    time_closed_s: Option<f64>,
    distance_symplectic_m: f64,
    time_symplectic_s: f64,
    observed_distance_m: f64,
    observed_time_s: f64,
    observed_reached_target: bool,
    extra_distance_m: f64,
    kinetic_delta_j: f64,
    aero_drag_j: f64,
    rolling_j: f64,
    grade_potential_j: f64,
    regen_wheel_j: f64,
    regen_pack_j: f64,
    friction_brake_j: f64,
    closure_j: f64,
    temp_derate: f64,
    soc_derate: f64,
    pack_temp_c: f64,
    soc: f64,
}

struct CapOut {
    entry_speed_ms: f64,
    scale: f64,
    reached: bool,
    distance_m: f64,
    time_s: f64,
    friction_brake_j: f64,
    regen_wheel_j: f64,
    time_margin_s: Option<f64>,
    distance_margin_m: Option<f64>,
}

struct TractionOut {
    mu: f64,
    surface: String,
    exceeded: bool,
    peak_observed_decel_mps2: f64,
    min_margin_mps2: f64,
    a_max_entry_mps2: f64,
    reached: bool,
    stopping_distance_m: f64,
    stopping_time_s: f64,
    stopping_distance_closed_m: Option<f64>,
    stopping_time_closed_s: Option<f64>,
    distance_margin_m: Option<f64>,
}

struct Solved {
    car: Car,
    map: RegenMap,
    target: f64,
    baseline: Baseline,
    regen: RegenOut,
    caps: Vec<CapOut>,
    traction: Vec<TractionOut>,
}

enum Fail {
    Personal,
    Speed,
    Unreadable,
}

struct Stop {
    distance_m: f64,
    time_s: f64,
    reached: bool,
}

#[derive(Clone, Copy)]
enum StepKind {
    Rk4,
    Symplectic,
}

pub fn solve_counterfactual_json(input_json: &str) -> String {
    if input_json.len() > 2_000_000 {
        return fail_json(Fail::Unreadable);
    }
    match solve(input_json) {
        Ok(solved) => solved.to_json().to_string(),
        Err(fail) => fail_json(fail),
    }
}

fn fail_json(fail: Fail) -> String {
    let error = match fail {
        Fail::Personal => "personal fields refused",
        Fail::Speed => "above speed gate",
        Fail::Unreadable => "unreadable telemetry",
    };
    json!({"ok": false, "error": error}).to_string()
}

fn solve(text: &str) -> Result<Solved, Fail> {
    let value: Value = serde_json::from_str(text).map_err(|_| Fail::Unreadable)?;
    if personal(&value) {
        return Err(Fail::Personal);
    }
    let obj = value.as_object().ok_or(Fail::Unreadable)?;
    if !known_keys(obj, TOP_KEYS) {
        return Err(Fail::Unreadable);
    }
    let car = parse_car(obj.get("vehicle"))?;
    let map = parse_map(obj.get("vehicle"))?;
    let target = match obj.get("target_speed_ms") {
        None => 0.0,
        Some(v) => finite_value(v).ok_or(Fail::Unreadable)?,
    };
    if !(0.0..SPEED_GATE_MS).contains(&target) && target != SPEED_GATE_MS {
        if target > SPEED_GATE_MS {
            return Err(Fail::Speed);
        }
        return Err(Fail::Unreadable);
    }
    let soc0 = opt_key(obj, "soc", 0.60)?;
    let pack0 = opt_key(obj, "pack_temp_c", REGEN_TEMP_FULL_C)?;
    let amb0 = opt_key(obj, "ambient_temp_c", 15.0)?;
    let wind0 = opt_key(obj, "wind_ms", 0.0)?;
    if !(0.0..=1.0).contains(&soc0)
        || !(-40.0..=80.0).contains(&pack0)
        || !(-60.0..=60.0).contains(&amb0)
        || !(-40.0..=40.0).contains(&wind0)
    {
        return Err(Fail::Unreadable);
    }
    let samples = obj
        .get("samples")
        .and_then(Value::as_array)
        .ok_or(Fail::Unreadable)?;
    if samples.len() < 2 || samples.len() > 20_000 {
        return Err(Fail::Unreadable);
    }
    let series = parse_series(samples, soc0, pack0, amb0, wind0)?;
    if series.v.iter().any(|v| *v > SPEED_GATE_MS) {
        return Err(Fail::Speed);
    }
    let scales = parse_scales(obj, series.v[0])?;
    let mus = parse_mu(obj)?;
    let road = road_of(&car, &series);
    let baseline = baseline(&car, &series);
    let (obs_s, obs_t, obs_hit) = observed_reach(&series, target);
    let seen = Seen {
        distance_m: obs_s,
        time_s: obs_t,
        reached: obs_hit,
    };
    let regen = regen_only(&car, &map, &series, &road, target, seen);
    let caps = speed_caps(&car, &map, &series, &road, target, &scales, &seen);
    let traction = traction_sweep(&car, &series, &road, target, &mus, obs_s, obs_hit);
    Ok(Solved {
        car,
        map,
        target,
        baseline,
        regen,
        caps,
        traction,
    })
}

fn personal(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            m.keys()
                .any(|k| PERSONAL.iter().any(|p| k.eq_ignore_ascii_case(p)))
                || m.values().any(personal)
        }
        Value::Array(a) => a.iter().any(personal),
        _ => false,
    }
}

fn known_keys(obj: &Map<String, Value>, allow: &[&str]) -> bool {
    obj.keys().all(|k| allow.iter().any(|a| a == k))
}

fn finite_value(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn opt_key(obj: &Map<String, Value>, key: &str, default: f64) -> Result<f64, Fail> {
    match obj.get(key) {
        None => Ok(default),
        Some(v) => finite_value(v).ok_or(Fail::Unreadable),
    }
}

fn req_key(obj: &Map<String, Value>, key: &str) -> Result<f64, Fail> {
    finite_value(obj.get(key).ok_or(Fail::Unreadable)?).ok_or(Fail::Unreadable)
}

fn in_range(v: f64, lo: f64, hi: f64) -> Result<f64, Fail> {
    if v.is_finite() && v >= lo && v <= hi {
        Ok(v)
    } else {
        Err(Fail::Unreadable)
    }
}

fn champion() -> Vehicle {
    Vehicle::champion()
}

fn parse_car(vehicle: Option<&Value>) -> Result<Car, Fail> {
    let base = champion();
    let Some(v) = vehicle else {
        return Ok(Car {
            mass_kg: base.mass_kg,
            gamma: base.gamma,
            rho_ref: base.rho,
            cda: base.cda,
            cd: base.cd,
            crr: base.crr,
            eta: base.eta,
            g: base.g,
        });
    };
    let obj = v.as_object().ok_or(Fail::Unreadable)?;
    if !known_keys(obj, VEHICLE_KEYS) {
        return Err(Fail::Unreadable);
    }
    let mass_kg = match obj.get("mass_kg") {
        None => base.mass_kg,
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 400.0, 8_000.0)?,
    };
    let gamma = match obj.get("gamma") {
        None => base.gamma,
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 0.3)?,
    };
    let rho_ref = match obj.get("rho") {
        None => base.rho,
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.6, 1.6)?,
    };
    let cd = match obj.get("cd") {
        None => base.cd,
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.05, 1.5)?,
    };
    let cda = match obj.get("cda") {
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 4.0)?,
        None if obj.get("cd").is_some() => cd * (base.cda / base.cd),
        None => base.cda,
    };
    let crr = match obj.get("crr") {
        None => base.crr,
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 0.05)?,
    };
    let eta = match obj.get("eta") {
        None => base.eta,
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.4, 1.0)?,
    };
    let g = match obj.get("g") {
        None => base.g,
        Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 9.0, 10.0)?,
    };
    Ok(Car {
        mass_kg,
        gamma,
        rho_ref,
        cda,
        cd,
        crr,
        eta,
        g,
    })
}

fn parse_map(vehicle: Option<&Value>) -> Result<RegenMap, Fail> {
    let mut map = RegenMap {
        peak_w: REGEN_PEAK_W,
        force_n: REGEN_FORCE_N,
        temp_full_c: REGEN_TEMP_FULL_C,
        temp_zero_c: REGEN_TEMP_ZERO_C,
        soc_full: REGEN_SOC_FULL,
        soc_zero: REGEN_SOC_ZERO,
    };
    let Some(v) = vehicle else {
        return Ok(map);
    };
    let obj = v.as_object().ok_or(Fail::Unreadable)?;
    if let Some(n) = obj.get("regen_peak_w") {
        map.peak_w = in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 1_000_000.0)?;
    }
    if let Some(n) = obj.get("regen_force_n") {
        map.force_n = in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 80_000.0)?;
    }
    if let Some(n) = obj.get("regen_temp_full_c") {
        map.temp_full_c = in_range(finite_value(n).ok_or(Fail::Unreadable)?, -40.0, 80.0)?;
    }
    if let Some(n) = obj.get("regen_temp_zero_c") {
        map.temp_zero_c = in_range(finite_value(n).ok_or(Fail::Unreadable)?, -60.0, 40.0)?;
    }
    if let Some(n) = obj.get("regen_soc_full") {
        map.soc_full = in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 1.0)?;
    }
    if let Some(n) = obj.get("regen_soc_zero") {
        map.soc_zero = in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 1.0)?;
    }
    if map.temp_full_c <= map.temp_zero_c || map.soc_zero < map.soc_full {
        return Err(Fail::Unreadable);
    }
    Ok(map)
}

fn parse_series(
    samples: &[Value],
    soc0: f64,
    pack0: f64,
    amb0: f64,
    wind0: f64,
) -> Result<Series, Fail> {
    let mut t = Vec::with_capacity(samples.len());
    let mut v = Vec::with_capacity(samples.len());
    let mut p = Vec::with_capacity(samples.len());
    let mut theta = Vec::with_capacity(samples.len());
    let mut wind = Vec::with_capacity(samples.len());
    let mut ambient = Vec::with_capacity(samples.len());
    let mut pack_temp = Vec::with_capacity(samples.len());
    let mut soc = Vec::with_capacity(samples.len());
    for sample in samples {
        let obj = sample.as_object().ok_or(Fail::Unreadable)?;
        if !known_keys(obj, SAMPLE_KEYS) {
            return Err(Fail::Unreadable);
        }
        let ti = req_key(obj, "t_s")?;
        let vi = req_key(obj, "v_ms")?;
        if vi < 0.0 {
            return Err(Fail::Unreadable);
        }
        if vi > SPEED_GATE_MS {
            return Err(Fail::Speed);
        }
        let pi = pack_power(obj)?;
        let th = theta_of(obj)?;
        let wi = match obj.get("wind_ms") {
            None => wind0,
            Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, -40.0, 40.0)?,
        };
        let ai = match obj.get("ambient_temp_c") {
            None => amb0,
            Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, -60.0, 60.0)?,
        };
        let tp = match obj.get("pack_temp_c") {
            None => pack0,
            Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, -40.0, 80.0)?,
        };
        let so = match obj.get("soc") {
            None => soc0,
            Some(n) => in_range(finite_value(n).ok_or(Fail::Unreadable)?, 0.0, 1.0)?,
        };
        if let Some(prev) = t.last() {
            if ti <= *prev || ti - t[0] > 3_600.0 {
                return Err(Fail::Unreadable);
            }
        }
        t.push(ti);
        v.push(vi);
        p.push(pi);
        theta.push(th);
        wind.push(wi);
        ambient.push(ai);
        pack_temp.push(tp);
        soc.push(so);
    }
    Ok(Series {
        t,
        v,
        p,
        theta,
        wind,
        ambient,
        pack_temp,
        soc,
    })
}

fn pack_power(obj: &Map<String, Value>) -> Result<f64, Fail> {
    let has_v = obj.contains_key("voltage_v");
    let has_i = obj.contains_key("current_a");
    if has_v || has_i {
        if !(has_v && has_i) {
            return Err(Fail::Unreadable);
        }
        let volts = in_range(req_key(obj, "voltage_v")?, 0.0, 1_000.0)?;
        let amps = in_range(req_key(obj, "current_a")?, -2_000.0, 2_000.0)?;
        return Ok(-volts * amps);
    }
    if obj.contains_key("pack_power_w") {
        return in_range(req_key(obj, "pack_power_w")?, -1_000_000.0, 1_000_000.0);
    }
    Err(Fail::Unreadable)
}

fn theta_of(obj: &Map<String, Value>) -> Result<f64, Fail> {
    if obj.contains_key("sin_grade") {
        let s = in_range(req_key(obj, "sin_grade")?, -0.5, 0.5)?;
        return Ok(s.asin());
    }
    if obj.contains_key("grade_rad") {
        return in_range(req_key(obj, "grade_rad")?, -0.6, 0.6);
    }
    if obj.contains_key("grade_pct") {
        let pct = in_range(req_key(obj, "grade_pct")?, -30.0, 30.0)?;
        return Ok((pct / 100.0).atan());
    }
    Ok(0.0)
}

fn parse_scales(obj: &Map<String, Value>, v_entry: f64) -> Result<Vec<f64>, Fail> {
    if let Some(speeds) = obj.get("entry_speeds_ms") {
        let arr = speeds.as_array().ok_or(Fail::Unreadable)?;
        if arr.is_empty() || arr.len() > 16 {
            return Err(Fail::Unreadable);
        }
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let speed = finite_value(item).ok_or(Fail::Unreadable)?;
            if speed < 0.0 {
                return Err(Fail::Unreadable);
            }
            if speed > SPEED_GATE_MS {
                return Err(Fail::Speed);
            }
            out.push(speed);
        }
        return Ok(out);
    }
    let scales = if let Some(raw) = obj.get("entry_speed_scales") {
        let arr = raw.as_array().ok_or(Fail::Unreadable)?;
        if arr.is_empty() || arr.len() > 16 {
            return Err(Fail::Unreadable);
        }
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            out.push(in_range(
                finite_value(item).ok_or(Fail::Unreadable)?,
                1e-6,
                1.5,
            )?);
        }
        out
    } else {
        DEFAULT_SCALES.to_vec()
    };
    if scales.iter().any(|s| s * v_entry > SPEED_GATE_MS) {
        return Err(Fail::Speed);
    }
    Ok(scales.iter().map(|s| s * v_entry).collect())
}

fn parse_mu(obj: &Map<String, Value>) -> Result<Vec<f64>, Fail> {
    if let Some(raw) = obj.get("mu") {
        let arr = raw.as_array().ok_or(Fail::Unreadable)?;
        if arr.is_empty() || arr.len() > 12 {
            return Err(Fail::Unreadable);
        }
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            out.push(in_range(
                finite_value(item).ok_or(Fail::Unreadable)?,
                0.02,
                1.5,
            )?);
        }
        return Ok(out);
    }
    Ok(SURFACES.iter().map(|(mu, _)| *mu).collect())
}

fn mass_eff(car: &Car) -> f64 {
    Vehicle {
        mass_kg: car.mass_kg,
        gamma: car.gamma,
        ..champion()
    }
    .mass_eff()
}

fn drag_n(rho: f64, cda: f64, va: f64) -> f64 {
    ode::f_aero(
        &Vehicle {
            rho,
            cda,
            ..champion()
        },
        va,
    )
}

fn roll_n(car: &Car, cos_g: f64) -> f64 {
    ode::f_roll(&Vehicle {
        mass_kg: car.mass_kg,
        crr: car.crr,
        g: car.g,
        ..champion()
    }) * cos_g
}

fn grade_n(car: &Car, sin_g: f64) -> f64 {
    ode::f_grade(
        &Vehicle {
            mass_kg: car.mass_kg,
            g: car.g,
            ..champion()
        },
        sin_g,
    )
}

fn rho_of(car: &Car, ambient_c: f64) -> f64 {
    car.rho_ref * ISA_K / (ZERO_C_K + ambient_c)
}

fn temp_derate(temp_c: f64, map: &RegenMap) -> f64 {
    let span = map.temp_full_c - map.temp_zero_c;
    if span <= 0.0 {
        1.0
    } else {
        ((temp_c - map.temp_zero_c) / span).clamp(0.0, 1.0)
    }
}

fn soc_derate(soc: f64, map: &RegenMap) -> f64 {
    if soc <= map.soc_full {
        1.0
    } else {
        let span = map.soc_zero - map.soc_full;
        if span <= 0.0 {
            0.0
        } else {
            ((map.soc_zero - soc) / span).clamp(0.0, 1.0)
        }
    }
}

fn derate_of(temp_c: f64, soc: f64, map: &RegenMap) -> f64 {
    temp_derate(temp_c, map) * soc_derate(soc, map)
}

fn regen_force(v: f64, derate: f64, map: &RegenMap) -> f64 {
    if v <= 0.0 || derate <= 0.0 {
        return 0.0;
    }
    let f_power = map.peak_w * derate / v.max(V_FLOOR_MS);
    (map.force_n * derate).min(f_power)
}

fn road_of(car: &Car, series: &Series) -> Road {
    let n = series.t.len();
    let mut s = Vec::with_capacity(n);
    s.push(0.0);
    for i in 1..n {
        let dt = series.t[i] - series.t[i - 1];
        s.push(s[i - 1] + 0.5 * (series.v[i - 1] + series.v[i]) * dt);
    }
    let rho = series.ambient.iter().map(|a| rho_of(car, *a)).collect();
    Road {
        s,
        theta: series.theta.clone(),
        wind: series.wind.clone(),
        rho,
    }
}

fn at_road(road: &Road, dist: f64) -> (f64, f64, f64) {
    let last = road.s.len() - 1;
    if dist <= road.s[0] {
        return (road.theta[0], road.wind[0], road.rho[0]);
    }
    if dist >= road.s[last] {
        return (road.theta[last], road.wind[last], road.rho[last]);
    }
    let mut lo = 0;
    let mut hi = last;
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if road.s[mid] <= dist {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let span = road.s[hi] - road.s[lo];
    let u = if span > 0.0 {
        (dist - road.s[lo]) / span
    } else {
        0.0
    };
    (
        road.theta[lo] + u * (road.theta[hi] - road.theta[lo]),
        road.wind[lo] + u * (road.wind[hi] - road.wind[lo]),
        road.rho[lo] + u * (road.rho[hi] - road.rho[lo]),
    )
}

fn aero_drag_energy(c2: f64, v0: f64, v1: f64, wind: f64, dt: f64) -> f64 {
    if dt <= 0.0 || c2 == 0.0 {
        return 0.0;
    }
    let u0 = v0 + wind;
    let u1 = v1 + wind;
    if u0 * u1 < 0.0 {
        let slope = (v1 - v0) / dt;
        if slope.abs() > 1e-15 {
            let t_root = -(v0 + wind) / slope;
            if t_root > 1e-12 && t_root < dt - 1e-12 {
                let v_root = -wind;
                return aero_drag_energy(c2, v0, v_root, wind, t_root)
                    + aero_drag_energy(c2, v_root, v1, wind, dt - t_root);
            }
        }
    }
    let signed = if u0 + u1 >= 0.0 { 1.0 } else { -1.0 };
    let slope = (v1 - v0) / dt;
    let integ = if slope.abs() < 1e-14 {
        u0 * u0 * v0 * dt
    } else {
        ((u1.powi(4) - u0.powi(4)) / 4.0 - wind * (u1.powi(3) - u0.powi(3)) / 3.0) / slope
    };
    c2 * signed * integ
}

fn pack_split(p0: f64, p1: f64, dt: f64) -> (f64, f64) {
    if p0 >= 0.0 && p1 >= 0.0 {
        return (0.5 * (p0 + p1) * dt, 0.0);
    }
    if p0 <= 0.0 && p1 <= 0.0 {
        return (0.0, -0.5 * (p0 + p1) * dt);
    }
    let tz = p0 / (p0 - p1) * dt;
    if p0 > 0.0 {
        (0.5 * p0 * tz, 0.5 * (-p1) * (dt - tz))
    } else {
        (0.5 * p1 * (dt - tz), 0.5 * (-p0) * tz)
    }
}

fn baseline(car: &Car, series: &Series) -> Baseline {
    let m = mass_eff(car);
    let mut distance = 0.0;
    let mut kinetic = 0.0;
    let mut aero = 0.0;
    let mut rolling = 0.0;
    let mut grade = 0.0;
    let mut discharge = 0.0;
    let mut regen_pack = 0.0;
    for i in 1..series.t.len() {
        let dt = series.t[i] - series.t[i - 1];
        let v0 = series.v[i - 1];
        let v1 = series.v[i];
        let ds = 0.5 * (v0 + v1) * dt;
        let theta = 0.5 * (series.theta[i - 1] + series.theta[i]);
        let wind = 0.5 * (series.wind[i - 1] + series.wind[i]);
        let rho = 0.5 * (rho_of(car, series.ambient[i - 1]) + rho_of(car, series.ambient[i]));
        let c2 = 0.5 * rho * car.cda;
        distance += ds;
        kinetic += 0.5 * m * (v0 * v0 - v1 * v1);
        aero += aero_drag_energy(c2, v0, v1, wind, dt);
        rolling += roll_n(car, theta.cos()) * ds;
        grade += grade_n(car, theta.sin()) * ds;
        let (dis, reg) = pack_split(series.p[i - 1], series.p[i], dt);
        discharge += dis;
        regen_pack += reg;
    }
    let regen_wheel = regen_pack / car.eta;
    let trac_wheel = car.eta * discharge;
    let raw = kinetic + trac_wheel - regen_wheel - aero - rolling - grade;
    let friction = raw.max(0.0);
    let balance = raw - friction;
    let closure = kinetic + trac_wheel - regen_wheel - aero - rolling - grade - friction - balance;
    let loss = (discharge - trac_wheel) + (regen_wheel - regen_pack);
    Baseline {
        duration_s: series.t[series.t.len() - 1] - series.t[0],
        distance_m: distance,
        v_entry_ms: series.v[0],
        v_exit_ms: series.v[series.v.len() - 1],
        kinetic_delta_j: kinetic,
        aero_drag_j: aero,
        rolling_j: rolling,
        grade_potential_j: grade,
        regen_pack_j: regen_pack,
        regen_wheel_j: regen_wheel,
        trac_wheel_j: trac_wheel,
        drivetrain_loss_j: loss,
        friction_brake_j: friction,
        raw_residual_j: raw,
        balance_residual_j: balance,
        closure_j: closure,
    }
}

fn observed_reach(series: &Series, target: f64) -> (f64, f64, bool) {
    let mut s = 0.0;
    let mut t_acc = 0.0;
    for i in 1..series.t.len() {
        let dt = series.t[i] - series.t[i - 1];
        let v0 = series.v[i - 1];
        let v1 = series.v[i];
        if v0 <= target {
            return (s, t_acc, true);
        }
        if v1 <= target {
            let frac = if (v0 - v1).abs() > 1e-15 {
                ((v0 - target) / (v0 - v1)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let th = frac * dt;
            s += 0.5 * (v0 + target) * th;
            t_acc += th;
            return (s, t_acc, true);
        }
        s += 0.5 * (v0 + v1) * dt;
        t_acc += dt;
    }
    let hit = series.v[series.v.len() - 1] <= target + 1e-9;
    (s, t_acc, hit)
}

fn quad_factors(v_hi: f64, v_lo: f64, a0: f64, k: f64, wind: f64) -> Option<(f64, f64)> {
    if !(v_hi.is_finite()
        && v_lo.is_finite()
        && a0.is_finite()
        && k.is_finite()
        && wind.is_finite())
    {
        return None;
    }
    if v_hi + 1e-12 < v_lo {
        return None;
    }
    if v_hi - v_lo < 1e-12 {
        return Some((0.0, 0.0));
    }
    if k.abs() <= 1e-18 {
        if a0 <= 1e-12 {
            return None;
        }
        let t = (v_hi - v_lo) / a0;
        let d = (v_hi * v_hi - v_lo * v_lo) / (2.0 * a0);
        return Some((t, d));
    }
    if k < 0.0 {
        return None;
    }
    let u_hi = v_hi + wind;
    let u_lo = v_lo + wind;
    if u_hi < -1e-9 || u_lo < -1e-9 {
        return None;
    }
    let u_near = if u_lo * u_hi <= 0.0 {
        0.0
    } else if u_lo.abs() <= u_hi.abs() {
        u_lo
    } else {
        u_hi
    };
    let d_near = a0 + k * u_near * u_near;
    let d_hi = a0 + k * u_hi * u_hi;
    let d_lo = a0 + k * u_lo * u_lo;
    if d_near <= 1e-12 || d_hi <= 1e-12 || d_lo <= 1e-12 {
        return None;
    }
    let ln = (d_hi / d_lo).ln() / (2.0 * k);
    let t = if a0 > 1e-10 {
        let sk = (k / a0).sqrt();
        ((u_hi * sk).atan() - (u_lo * sk).atan()) / (a0 * k).sqrt()
    } else if a0.abs() <= 1e-10 {
        if u_lo.abs() < 1e-8 || u_hi.abs() < 1e-8 {
            return None;
        }
        (1.0 / u_lo - 1.0 / u_hi) / k
    } else {
        let b = -a0;
        let sk = k.sqrt();
        let sb = b.sqrt();
        let ratio = |u: f64| {
            let den = sk * u + sb;
            let num = sk * u - sb;
            if den.abs() < 1e-15 {
                None
            } else {
                Some((num / den).abs().ln())
            }
        };
        (ratio(u_hi)? - ratio(u_lo)?) / (2.0 * (k * b).sqrt())
    };
    let d = ln - wind * t;
    if t < -1e-7 || d < -1e-6 {
        return None;
    }
    Some((t.max(0.0), d.max(0.0)))
}

struct Air {
    theta: f64,
    wind: f64,
    rho: f64,
}

#[derive(Clone, Copy)]
struct Seen {
    distance_m: f64,
    time_s: f64,
    reached: bool,
}

struct ClosedLeg {
    distance_m: f64,
    time_s: f64,
    kinetic_j: f64,
    aero_j: f64,
    rolling_j: f64,
    grade_j: f64,
    regen_j: f64,
}

fn closed_regen(
    car: &Car,
    map: &RegenMap,
    derate: f64,
    v0: f64,
    target: f64,
    air: Air,
) -> Option<ClosedLeg> {
    let theta = air.theta;
    let wind = air.wind;
    let rho = air.rho;
    if v0 <= target + 1e-12 {
        return Some(ClosedLeg {
            distance_m: 0.0,
            time_s: 0.0,
            kinetic_j: 0.0,
            aero_j: 0.0,
            rolling_j: 0.0,
            grade_j: 0.0,
            regen_j: 0.0,
        });
    }
    let f_cap = map.force_n * derate;
    let p_cap = map.peak_w * derate;
    let v_corner = if f_cap > 1e-9 { p_cap / f_cap } else { 0.0 };
    let c2 = 0.5 * rho * car.cda;
    let f_roll = roll_n(car, theta.cos());
    let f_grade = grade_n(car, theta.sin());
    let m = mass_eff(car);
    let mut v = v0;
    let mut leg = ClosedLeg {
        distance_m: 0.0,
        time_s: 0.0,
        kinetic_j: 0.0,
        aero_j: 0.0,
        rolling_j: 0.0,
        grade_j: 0.0,
        regen_j: 0.0,
    };
    let mut guard = 0;
    while v > target + 1e-10 {
        guard += 1;
        if guard > 200_000 {
            return None;
        }
        let v_next = if v > v_corner + 1e-12 {
            (v - BAND_DV).max(target).max(v_corner)
        } else {
            target
        };
        if v_next >= v {
            return None;
        }
        let f_regen = if v <= v_corner + 1e-9 {
            f_cap
        } else {
            let v_mid = 0.5 * (v + v_next);
            regen_force(v_mid, derate, map)
        };
        let f_const = f_regen + f_roll + f_grade;
        let (t_fac, d_fac) = quad_factors(v, v_next, f_const, c2, wind)?;
        let d = m * d_fac;
        let ke = 0.5 * m * (v * v - v_next * v_next);
        leg.distance_m += d;
        leg.time_s += m * t_fac;
        leg.kinetic_j += ke;
        leg.regen_j += f_regen * d;
        leg.rolling_j += f_roll * d;
        leg.grade_j += f_grade * d;
        leg.aero_j += ke - f_const * d;
        v = v_next;
    }
    Some(leg)
}

fn step_state(
    kind: StepKind,
    s: f64,
    v: f64,
    h: f64,
    accel: &impl Fn(f64, f64) -> f64,
) -> (f64, f64) {
    match kind {
        StepKind::Rk4 => {
            let a1 = accel(s, v);
            let v2 = v + 0.5 * h * a1;
            let s2 = s + 0.5 * h * v;
            let a2 = accel(s2, v2);
            let v3 = v + 0.5 * h * a2;
            let s3 = s + 0.5 * h * v2;
            let a3 = accel(s3, v3);
            let v4 = v + h * a3;
            let s4 = s + h * v3;
            let a4 = accel(s4, v4);
            let s_n = s + h / 6.0 * (v + 2.0 * v2 + 2.0 * v3 + v4);
            let v_n = v + h / 6.0 * (a1 + 2.0 * a2 + 2.0 * a3 + a4);
            (s_n, v_n)
        }
        StepKind::Symplectic => {
            let v_n = v + h * accel(s, v);
            (s + h * v_n, v_n)
        }
    }
}

fn integrate_stop(
    v0: f64,
    target: f64,
    h: f64,
    kind: StepKind,
    accel: &impl Fn(f64, f64) -> f64,
) -> Stop {
    if v0 <= target + 1e-12 {
        return Stop {
            distance_m: 0.0,
            time_s: 0.0,
            reached: true,
        };
    }
    let mut s = 0.0;
    let mut v = v0;
    let mut t = 0.0;
    while t < T_CAP_S - 1e-12 && s < 20_000.0 {
        let a0 = accel(s, v);
        if !a0.is_finite() || (a0 >= -1e-8 && v > target) {
            break;
        }
        let hh = h.min(T_CAP_S - t);
        let (s_full, v_full) = step_state(kind, s, v, hh, accel);
        if v_full > target {
            s = s_full;
            v = v_full;
            t += hh;
            continue;
        }
        let mut lo = 0.0;
        let mut hi = hh;
        for _ in 0..48 {
            let mid = 0.5 * (lo + hi);
            let (_, vm) = step_state(kind, s, v, mid, accel);
            if vm > target {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let (s_hit, _) = step_state(kind, s, v, hi, accel);
        s = s_hit;
        t += hi;
        return Stop {
            distance_m: s.max(0.0),
            time_s: t.max(0.0),
            reached: true,
        };
    }
    Stop {
        distance_m: s.max(0.0),
        time_s: t.max(0.0),
        reached: v <= target + 1e-8,
    }
}

fn regen_only(
    car: &Car,
    map: &RegenMap,
    series: &Series,
    road: &Road,
    target: f64,
    seen: Seen,
) -> RegenOut {
    let obs_s = seen.distance_m;
    let obs_t = seen.time_s;
    let obs_hit = seen.reached;
    let derate = derate_of(series.pack_temp[0], series.soc[0], map);
    let theta0 = series.theta[0];
    let wind0 = series.wind[0];
    let rho0 = rho_of(car, series.ambient[0]);
    let constant = road_is_constant(road);
    let v0 = series.v[0];
    let accel = |s: f64, v: f64| {
        let (theta, wind, rho) = if constant {
            (theta0, wind0, rho0)
        } else {
            at_road(road, s)
        };
        let f = regen_force(v, derate, map)
            + drag_n(rho, car.cda, v + wind)
            + roll_n(car, theta.cos())
            + grade_n(car, theta.sin());
        if v <= 0.0 {
            0.0
        } else {
            -f / mass_eff(car)
        }
    };
    let rk = integrate_stop(v0, target, RK4_H_S / RK_DIV, StepKind::Rk4, &accel);
    let sym = integrate_stop(v0, target, RK4_H_S / SYM_DIV, StepKind::Symplectic, &accel);
    let closed = if constant {
        closed_regen(
            car,
            map,
            derate,
            v0,
            target,
            Air {
                theta: theta0,
                wind: wind0,
                rho: rho0,
            },
        )
    } else {
        None
    };
    let (ke, aero, roll, grade, regen_w, closure, d_closed, t_closed) = if let Some(leg) = closed {
        let closure = leg.kinetic_j - leg.aero_j - leg.rolling_j - leg.grade_j - leg.regen_j;
        (
            leg.kinetic_j,
            leg.aero_j,
            leg.rolling_j,
            leg.grade_j,
            leg.regen_j,
            closure,
            Some(leg.distance_m),
            Some(leg.time_s),
        )
    } else {
        (
            0.5 * mass_eff(car) * (v0 * v0 - target * target),
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            None,
            None,
        )
    };
    RegenOut {
        reached: rk.reached,
        distance_m: rk.distance_m,
        time_s: rk.time_s,
        distance_closed_m: d_closed,
        time_closed_s: t_closed,
        distance_symplectic_m: sym.distance_m,
        time_symplectic_s: sym.time_s,
        observed_distance_m: obs_s,
        observed_time_s: obs_t,
        observed_reached_target: obs_hit,
        extra_distance_m: rk.distance_m - obs_s,
        kinetic_delta_j: ke,
        aero_drag_j: aero,
        rolling_j: roll,
        grade_potential_j: grade,
        regen_wheel_j: regen_w,
        regen_pack_j: regen_w * car.eta,
        friction_brake_j: 0.0,
        closure_j: closure,
        temp_derate: temp_derate(series.pack_temp[0], map),
        soc_derate: soc_derate(series.soc[0], map),
        pack_temp_c: series.pack_temp[0],
        soc: series.soc[0],
    }
}

fn road_is_constant(road: &Road) -> bool {
    let t0 = road.theta[0];
    let w0 = road.wind[0];
    let r0 = road.rho[0];
    road.theta.iter().all(|t| (t - t0).abs() < 1e-12)
        && road.wind.iter().all(|w| (w - w0).abs() < 1e-12)
        && road.rho.iter().all(|r| (r - r0).abs() < 1e-12)
}

fn gl4(a: f64, b: f64, f: &impl Fn(f64) -> f64) -> f64 {
    let mid = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let nodes = [0.339_981_043_584_856_3, 0.861_136_311_594_052_6];
    let weights = [0.652_145_154_862_546_1, 0.347_854_845_137_453_85];
    let mut sum = 0.0;
    for i in 0..2 {
        sum += weights[i] * (f(mid + half * nodes[i]) + f(mid - half * nodes[i]));
    }
    sum * half
}

fn speed_caps(
    car: &Car,
    map: &RegenMap,
    series: &Series,
    road: &Road,
    target: f64,
    entries: &[f64],
    seen: &Seen,
) -> Vec<CapOut> {
    let obs_s = seen.distance_m;
    let obs_t = seen.time_s;
    let obs_hit = seen.reached;
    let derate = derate_of(series.pack_temp[0], series.soc[0], map);
    let v_entry = series.v[0];
    entries
        .iter()
        .map(|entry| {
            let (distance, time, reached, friction, regen) =
                demand_stop(car, map, series, road, *entry, target, derate);
            let scale = if v_entry > 1e-9 { entry / v_entry } else { 0.0 };
            let time_margin = if reached && obs_hit {
                Some(obs_t - time)
            } else {
                None
            };
            let distance_margin = if reached && obs_hit {
                Some(obs_s - distance)
            } else {
                None
            };
            CapOut {
                entry_speed_ms: *entry,
                scale,
                reached,
                distance_m: distance,
                time_s: time,
                friction_brake_j: friction,
                regen_wheel_j: regen,
                time_margin_s: time_margin,
                distance_margin_m: distance_margin,
            }
        })
        .collect()
}

fn demand_stop(
    car: &Car,
    map: &RegenMap,
    series: &Series,
    road: &Road,
    v_entry: f64,
    target: f64,
    derate: f64,
) -> (f64, f64, bool, f64, f64) {
    if v_entry <= target + 1e-12 {
        return (0.0, 0.0, true, 0.0, 0.0);
    }
    let m = mass_eff(car);
    let mut v = v_entry;
    let mut s = 0.0;
    let mut t_acc = 0.0;
    let mut friction = 0.0;
    let mut regen = 0.0;
    for i in 1..series.t.len() {
        if v <= target + 1e-12 {
            return (s, t_acc, true, friction, regen);
        }
        let dt = series.t[i] - series.t[i - 1];
        let a = (series.v[i] - series.v[i - 1]) / dt;
        let mut t_use = dt;
        let mut hit = false;
        if a < -1e-12 {
            let t_hit = (target - v) / a;
            if t_hit <= dt + 1e-12 {
                t_use = t_hit.clamp(0.0, dt);
                hit = true;
            }
        } else if v <= target {
            return (s, t_acc, true, friction, regen);
        }
        let v0 = v;
        let s0 = s;
        let p0 = series.p[i - 1];
        let p1 = series.p[i];
        let panels = 8;
        let h = t_use / f64::from(panels);
        for k in 0..panels {
            let ta = f64::from(k) * h;
            let tb = ta + h;
            let act = Act {
                car,
                map,
                road,
                m,
                v0,
                a,
                s0,
                p0,
                p1,
                dt,
                derate,
            };
            friction += gl4(ta, tb, &|tau| actuator_power(&act, tau, true));
            regen += gl4(ta, tb, &|tau| actuator_power(&act, tau, false));
        }
        s += v0 * t_use + 0.5 * a * t_use * t_use;
        t_acc += t_use;
        v = if hit { target } else { v0 + a * t_use };
        if hit {
            return (s.max(0.0), t_acc, true, friction, regen);
        }
    }
    (s.max(0.0), t_acc, v <= target + 1e-8, friction, regen)
}

#[derive(Clone, Copy)]
struct Act<'a> {
    car: &'a Car,
    map: &'a RegenMap,
    road: &'a Road,
    m: f64,
    v0: f64,
    a: f64,
    s0: f64,
    p0: f64,
    p1: f64,
    dt: f64,
    derate: f64,
}

fn actuator_power(act: &Act<'_>, tau: f64, friction: bool) -> f64 {
    let Act {
        car,
        map,
        road,
        m,
        v0,
        a,
        s0,
        p0,
        p1,
        dt,
        derate,
    } = *act;
    let v = v0 + a * tau;
    if v <= 1e-9 {
        return 0.0;
    }
    let s = s0 + v0 * tau + 0.5 * a * tau * tau;
    let (theta, wind, rho) = at_road(road, s.max(0.0));
    let f_aero = drag_n(rho, car.cda, v + wind);
    let f_act = -m * a - f_aero - roll_n(car, theta.cos()) - grade_n(car, theta.sin());
    let p_act = f_act * v;
    let u = if dt > 0.0 {
        (tau / dt).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let p_pack = p0 + (p1 - p0) * u;
    let p_cmd = if p_pack < 0.0 { -p_pack / car.eta } else { 0.0 };
    let p_avail = regen_force(v, derate, map) * v;
    if p_act <= 0.0 {
        return 0.0;
    }
    let p_regen = p_cmd.max(0.0).min(p_avail).min(p_act);
    if friction {
        (p_act - p_regen).max(0.0)
    } else {
        p_regen
    }
}

fn traction_limit(mu: f64, g: f64, theta: f64, f_aero: f64, mass: f64) -> f64 {
    mu * g * theta.cos() + g * theta.sin() + f_aero / mass
}

fn traction_sweep(
    car: &Car,
    series: &Series,
    road: &Road,
    target: f64,
    mus: &[f64],
    obs_s: f64,
    obs_hit: bool,
) -> Vec<TractionOut> {
    let v0 = series.v[0];
    let theta0 = series.theta[0];
    let wind0 = series.wind[0];
    let rho0 = rho_of(car, series.ambient[0]);
    let constant = road_is_constant(road);
    mus.iter()
        .map(|mu| {
            let (peak_mu, min_margin) = margins_for_mu(car, series, *mu);
            let a_entry = traction_limit(
                *mu,
                car.g,
                theta0,
                drag_n(rho0, car.cda, v0 + wind0),
                car.mass_kg,
            );
            let accel = |s: f64, v: f64| {
                let (theta, wind, rho) = if constant {
                    (theta0, wind0, rho0)
                } else {
                    at_road(road, s)
                };
                -traction_limit(
                    *mu,
                    car.g,
                    theta,
                    drag_n(rho, car.cda, v + wind),
                    car.mass_kg,
                )
            };
            let rk = integrate_stop(v0, target, RK4_H_S / RK_DIV, StepKind::Rk4, &accel);
            let c2 = 0.5 * rho0 * car.cda;
            let a0 = *mu * car.g * theta0.cos() + car.g * theta0.sin();
            let closed = if constant {
                quad_factors(v0, target.max(0.0), a0, c2 / car.mass_kg, wind0)
            } else {
                None
            };
            let (d_closed, t_closed) = match closed {
                Some((t, d)) => (Some(d), Some(t)),
                None => (None, None),
            };
            let distance_margin = if rk.reached && obs_hit {
                Some(obs_s - rk.distance_m)
            } else {
                None
            };
            TractionOut {
                mu: *mu,
                surface: surface_name(*mu),
                exceeded: min_margin < -1e-5,
                peak_observed_decel_mps2: peak_mu,
                min_margin_mps2: min_margin,
                a_max_entry_mps2: a_entry,
                reached: rk.reached,
                stopping_distance_m: rk.distance_m,
                stopping_time_s: rk.time_s,
                stopping_distance_closed_m: d_closed,
                stopping_time_closed_s: t_closed,
                distance_margin_m: distance_margin,
            }
        })
        .collect()
}

fn margins_for_mu(car: &Car, series: &Series, mu: f64) -> (f64, f64) {
    let mut peak: f64 = 0.0;
    let mut min_margin = f64::INFINITY;
    for i in 1..series.t.len() {
        let dt = series.t[i] - series.t[i - 1];
        let v0 = series.v[i - 1];
        let v1 = series.v[i];
        let a_obs = (v0 - v1) / dt;
        peak = peak.max(a_obs);
        for (v, theta, wind, ambient) in [
            (
                v0,
                series.theta[i - 1],
                series.wind[i - 1],
                series.ambient[i - 1],
            ),
            (
                0.5 * (v0 + v1),
                0.5 * (series.theta[i - 1] + series.theta[i]),
                0.5 * (series.wind[i - 1] + series.wind[i]),
                0.5 * (series.ambient[i - 1] + series.ambient[i]),
            ),
            (v1, series.theta[i], series.wind[i], series.ambient[i]),
        ] {
            let rho = rho_of(car, ambient);
            let a_lim = traction_limit(
                mu,
                car.g,
                theta,
                drag_n(rho, car.cda, v + wind),
                car.mass_kg,
            );
            min_margin = min_margin.min(a_lim - a_obs);
        }
    }
    if !min_margin.is_finite() {
        min_margin = 0.0;
    }
    (peak, min_margin)
}

fn surface_name(mu: f64) -> String {
    for (value, name) in SURFACES {
        if (mu - value).abs() < 1e-9 {
            return name.to_string();
        }
    }
    "custom".to_string()
}

fn num(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        Value::Null
    }
}

fn opt_num(v: Option<f64>) -> Value {
    v.filter(|n| n.is_finite())
        .map(|n| json!(n))
        .unwrap_or(Value::Null)
}

impl Solved {
    fn to_json(&self) -> Value {
        let car = &self.car;
        let map = &self.map;
        let b = &self.baseline;
        let r = &self.regen;
        json!({
            "ok": true,
            "method": {
                "baseline": "closed_form",
                "trajectory": "rk4",
                "cross_check": "symplectic_euler",
                "pack_power_sign": "positive_discharge",
                "current_sign": "positive_regen"
            },
            "target_speed_ms": self.target,
            "vehicle": {
                "mass_kg": car.mass_kg,
                "gamma": car.gamma,
                "mass_eff_kg": mass_eff(car),
                "rho_ref": car.rho_ref,
                "cda_m2": car.cda,
                "cd": car.cd,
                "crr": car.crr,
                "eta": car.eta,
                "g": car.g,
                "regen_peak_w": map.peak_w,
                "regen_force_n": map.force_n,
                "regen_temp_full_c": map.temp_full_c,
                "regen_temp_zero_c": map.temp_zero_c,
                "regen_soc_full": map.soc_full,
                "regen_soc_zero": map.soc_zero
            },
            "baseline": {
                "duration_s": b.duration_s,
                "distance_m": b.distance_m,
                "v_entry_ms": b.v_entry_ms,
                "v_exit_ms": b.v_exit_ms,
                "kinetic_delta_j": b.kinetic_delta_j,
                "aero_drag_j": b.aero_drag_j,
                "rolling_j": b.rolling_j,
                "grade_potential_j": b.grade_potential_j,
                "regen_pack_j": b.regen_pack_j,
                "regen_wheel_j": b.regen_wheel_j,
                "trac_wheel_j": b.trac_wheel_j,
                "drivetrain_loss_j": b.drivetrain_loss_j,
                "friction_brake_j": b.friction_brake_j,
                "raw_residual_j": b.raw_residual_j,
                "balance_residual_j": b.balance_residual_j,
                "closure_j": b.closure_j
            },
            "regen_only": {
                "reached": r.reached,
                "distance_m": r.distance_m,
                "time_s": r.time_s,
                "distance_closed_m": opt_num(r.distance_closed_m),
                "time_closed_s": opt_num(r.time_closed_s),
                "distance_symplectic_m": r.distance_symplectic_m,
                "time_symplectic_s": r.time_symplectic_s,
                "observed_distance_m": r.observed_distance_m,
                "observed_time_s": r.observed_time_s,
                "observed_reached_target": r.observed_reached_target,
                "extra_distance_m": r.extra_distance_m,
                "kinetic_delta_j": r.kinetic_delta_j,
                "aero_drag_j": r.aero_drag_j,
                "rolling_j": r.rolling_j,
                "grade_potential_j": r.grade_potential_j,
                "regen_wheel_j": r.regen_wheel_j,
                "regen_pack_j": r.regen_pack_j,
                "friction_brake_j": r.friction_brake_j,
                "closure_j": r.closure_j,
                "temp_derate": r.temp_derate,
                "soc_derate": r.soc_derate,
                "pack_temp_c": r.pack_temp_c,
                "soc": r.soc
            },
            "speed_cap": self.caps.iter().map(|c| json!({
                "entry_speed_ms": c.entry_speed_ms,
                "scale": c.scale,
                "reached": c.reached,
                "distance_m": c.distance_m,
                "time_s": c.time_s,
                "friction_brake_j": c.friction_brake_j,
                "regen_wheel_j": c.regen_wheel_j,
                "time_margin_s": opt_num(c.time_margin_s),
                "distance_margin_m": opt_num(c.distance_margin_m)
            })).collect::<Vec<_>>(),
            "traction_sweep": self.traction.iter().map(|t| json!({
                "mu": t.mu,
                "surface": t.surface,
                "exceeded": t.exceeded,
                "peak_observed_decel_mps2": t.peak_observed_decel_mps2,
                "min_margin_mps2": t.min_margin_mps2,
                "a_max_entry_mps2": num(t.a_max_entry_mps2),
                "reached": t.reached,
                "stopping_distance_m": t.stopping_distance_m,
                "stopping_time_s": t.stopping_time_s,
                "stopping_distance_closed_m": opt_num(t.stopping_distance_closed_m),
                "stopping_time_closed_s": opt_num(t.stopping_time_closed_s),
                "distance_margin_m": opt_num(t.distance_margin_m)
            })).collect::<Vec<_>>()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::const_set::{CD, CDA, CRR, ETA, G, GAMMA, MASS_KG, RHO};

    fn solve_val(text: &str) -> Value {
        let out = solve_counterfactual_json(text);
        serde_json::from_str(&out).unwrap()
    }

    fn num(v: &Value, key: &str) -> f64 {
        v[key].as_f64().unwrap_or_else(|| panic!("{key} in {v}"))
    }

    fn linear_stop(v0: f64, v1: f64, t_end: f64, n: i32, fields: Value) -> String {
        let mut samples = Vec::new();
        for i in 0..=n {
            let t = t_end * f64::from(i) / f64::from(n);
            let v = v0 + (v1 - v0) * (t / t_end);
            let mut sample = json!({"t_s": t, "v_ms": v, "pack_power_w": -40_000.0, "grade_pct": 0.0, "wind_ms": 0.0, "ambient_temp_c": 15.0, "pack_temp_c": 25.0, "soc": 0.55});
            if let (Some(obj), Some(extra)) = (sample.as_object_mut(), fields.as_object()) {
                for (k, val) in extra {
                    obj.insert(k.clone(), val.clone());
                }
            }
            samples.push(sample);
        }
        json!({"target_speed_ms": v1, "samples": samples}).to_string()
    }

    #[test]
    fn champion_defaults_match_the_kernel() {
        let text = linear_stop(20.0, 10.0, 2.0, 4, json!({}));
        let v = solve_val(&text);
        assert_eq!(v["ok"], true);
        let veh = &v["vehicle"];
        assert!((num(veh, "mass_kg") - MASS_KG).abs() < 1e-12);
        assert!((num(veh, "gamma") - GAMMA).abs() < 1e-12);
        assert!((num(veh, "rho_ref") - RHO).abs() < 1e-12);
        assert!((num(veh, "cda_m2") - CDA).abs() < 1e-12);
        assert!((num(veh, "cd") - CD).abs() < 1e-12);
        assert!((num(veh, "crr") - CRR).abs() < 1e-12);
        assert!((num(veh, "eta") - ETA).abs() < 1e-12);
        assert!((num(veh, "g") - G).abs() < 1e-12);
        assert!((num(veh, "mass_eff_kg") - MASS_KG * (1.0 + GAMMA)).abs() < 1e-9);
        assert!((num(veh, "regen_peak_w") - REGEN_PEAK_W).abs() < 1e-9);
        assert!((num(veh, "regen_force_n") - REGEN_FORCE_N).abs() < 1e-9);
        let flat = Vehicle::champion();
        assert!((drag_n(RHO, CDA, 12.0) - ode::f_aero(&flat, 12.0)).abs() < 1e-12);
        assert!(
            (roll_n(
                &Car {
                    mass_kg: MASS_KG,
                    gamma: GAMMA,
                    rho_ref: RHO,
                    cda: CDA,
                    cd: CD,
                    crr: CRR,
                    eta: ETA,
                    g: G
                },
                1.0
            ) - ode::f_roll(&flat))
            .abs()
                < 1e-12
        );
        let speed = 15.0;
        let f_reg = 2_000.0;
        let a_ode = ode::accel(&flat, -f_reg * speed, speed, 0.0, 0.0, 0.0);
        let a_ours = -(f_reg + ode::f_aero(&flat, speed) + ode::f_roll(&flat)) / flat.mass_eff();
        assert!((a_ode - a_ours).abs() < 1e-9);
    }

    #[test]
    fn replay_display_reads_curb_mass_from_the_champion_vehicle() {
        let text = r#"{"target_speed_ms":10,"samples":[{"t_s":0,"v_ms":10,"pack_power_w":0,"grade_pct":0},{"t_s":1,"v_ms":10,"pack_power_w":0,"grade_pct":0}]}"#;
        let v = solve_val(text);
        assert_eq!(v["ok"], true);
        let veh = &v["vehicle"];
        assert!((num(veh, "mass_kg") - MASS_KG).abs() < 1e-12);
        assert!((num(veh, "gamma") - GAMMA).abs() < 1e-12);
        assert!((num(veh, "mass_eff_kg") - MASS_KG * (1.0 + GAMMA)).abs() < 1e-9);
    }

    #[test]
    fn highway_brake_books_close_and_match_the_cube_integral() {
        let v0 = 100.0 / 3.6;
        let v1 = 50.0 / 3.6;
        let t_end = 4.0;
        let mut samples = Vec::new();
        let n = 16;
        for i in 0..=n {
            let t = t_end * f64::from(i) / f64::from(n);
            let v = v0 + (v1 - v0) * (t / t_end);
            samples.push(json!({
                "t_s": t,
                "v_ms": v,
                "voltage_v": 400.0,
                "current_a": 100.0,
                "grade_pct": 0.0,
                "wind_ms": 0.0,
                "ambient_temp_c": 15.0,
                "pack_temp_c": 25.0,
                "soc": 0.55
            }));
        }
        let text = json!({"target_speed_ms": v1, "entry_speed_scales": [1.0, 0.9, 0.8, 0.7], "samples": samples}).to_string();
        let v = solve_val(&text);
        assert_eq!(v["ok"], true);
        assert_eq!(v["method"]["pack_power_sign"], "positive_discharge");
        let b = &v["baseline"];
        let m = MASS_KG * (1.0 + GAMMA);
        let ke = 0.5 * m * (v0 * v0 - v1 * v1);
        let distance = 0.5 * (v0 + v1) * t_end;
        let c2 = 0.5 * RHO * CDA;
        let aero = c2 * t_end * (v0.powi(3) + v0 * v0 * v1 + v0 * v1 * v1 + v1.powi(3)) / 4.0;
        let roll = CRR * MASS_KG * G * distance;
        let regen_pack = 40_000.0 * t_end;
        let regen_wheel = regen_pack / ETA;
        let raw = ke - regen_wheel - aero - roll;
        assert!((num(b, "distance_m") - distance).abs() < 1e-8);
        assert!((num(b, "kinetic_delta_j") - ke).abs() < 1e-6);
        assert!((num(b, "aero_drag_j") - aero).abs() < 1e-6);
        assert!((num(b, "rolling_j") - roll).abs() < 1e-6);
        assert!(num(b, "grade_potential_j").abs() < 1e-9);
        assert!((num(b, "regen_pack_j") - regen_pack).abs() < 1e-6);
        assert!((num(b, "regen_wheel_j") - regen_wheel).abs() < 1e-6);
        assert!(num(b, "trac_wheel_j").abs() < 1e-9);
        assert!((num(b, "drivetrain_loss_j") - (regen_wheel - regen_pack)).abs() < 1e-6);
        assert!((num(b, "friction_brake_j") - raw).abs() < 1e-4);
        assert!(num(b, "friction_brake_j") > 1.0e5);
        assert!(num(b, "balance_residual_j").abs() < 1e-4);
        assert!(num(b, "closure_j").abs() < 1e-4);
        assert!(
            (num(b, "raw_residual_j") - num(b, "friction_brake_j") - num(b, "balance_residual_j"))
                .abs()
                < 1e-4
        );

        let same = solve_val(&linear_stop(
            v0,
            v1,
            t_end,
            n,
            json!({"pack_power_w": -40_000.0}),
        ));
        assert!((num(&same["baseline"], "regen_pack_j") - regen_pack).abs() < 1e-4);
        assert!(
            (num(&same["baseline"], "friction_brake_j") - num(b, "friction_brake_j")).abs() < 1e-3
        );

        let caps = v["speed_cap"].as_array().unwrap();
        assert_eq!(caps.len(), 4);
        let obs_t = t_end;
        for cap in caps {
            let scale = num(cap, "scale");
            let t = obs_t * (scale * v0 - v1) / (v0 - v1);
            let d = 0.5 * (scale * v0 + v1) * t;
            assert!(cap["reached"].as_bool().unwrap());
            assert!((num(cap, "time_s") - t).abs() < 1e-8, "scale {scale}");
            assert!((num(cap, "distance_m") - d).abs() < 1e-6, "scale {scale}");
            assert!((num(cap, "time_margin_s") - (obs_t - t)).abs() < 1e-8);
            assert!((num(cap, "distance_margin_m") - (distance - d)).abs() < 1e-6);
            assert!(num(cap, "friction_brake_j") > 0.0);
        }
        assert!((num(&caps[0], "friction_brake_j") - num(b, "friction_brake_j")).abs() < 1e-2);
        assert!(num(&caps[0], "time_margin_s").abs() < 1e-8);
        assert!(num(&caps[3], "time_margin_s") > num(&caps[1], "time_margin_s"));
        assert!(num(&caps[3], "distance_m") < num(&caps[1], "distance_m"));

        let regen = &v["regen_only"];
        assert!(regen["reached"].as_bool().unwrap());
        assert_eq!(regen["friction_brake_j"], 0.0);
        assert!(num(regen, "extra_distance_m") > 5.0);
        assert!(num(regen, "distance_m") > num(b, "distance_m"));
        assert!((num(regen, "temp_derate") - 1.0).abs() < 1e-12);
        assert!((num(regen, "soc_derate") - 1.0).abs() < 1e-12);
        let closed = num(regen, "distance_closed_m");
        let rk = num(regen, "distance_m");
        let sym = num(regen, "distance_symplectic_m");
        assert!((rk - closed).abs() / closed < 2.0e-3);
        assert!((sym - closed).abs() / closed < 2.0e-3);
        assert!(num(regen, "closure_j").abs() < 1.0);
        assert!(num(regen, "regen_wheel_j") > num(b, "regen_wheel_j"));
    }

    #[test]
    fn torque_limited_stop_matches_constant_deceleration() {
        let v0 = 20.0;
        let v1 = 10.0;
        let text = json!({
            "target_speed_ms": v1,
            "vehicle": {"cda": 0.0, "crr": 0.0, "regen_peak_w": 1_000_000.0},
            "samples": [
                {"t_s": 0.0, "v_ms": v0, "pack_power_w": 0.0, "pack_temp_c": 25.0, "soc": 0.5},
                {"t_s": 2.0, "v_ms": v1, "pack_power_w": 0.0, "pack_temp_c": 25.0, "soc": 0.5}
            ]
        })
        .to_string();
        let v = solve_val(&text);
        let m = num(&v["vehicle"], "mass_eff_kg");
        let f = num(&v["vehicle"], "regen_force_n");
        let d = m * (v0 * v0 - v1 * v1) / (2.0 * f);
        let t = m * (v0 - v1) / f;
        let regen = &v["regen_only"];
        assert!((num(regen, "distance_closed_m") - d).abs() < 1e-6);
        assert!((num(regen, "time_closed_s") - t).abs() < 1e-6);
        assert!((num(regen, "distance_m") - d).abs() < 1e-4);
        assert!((num(regen, "time_s") - t).abs() < 1e-4);
        assert!((num(regen, "distance_symplectic_m") - d).abs() / d < 2.0e-3);
        assert!(num(regen, "aero_drag_j").abs() < 1e-3);
        assert!(num(regen, "rolling_j").abs() < 1e-3);
        assert!((num(regen, "regen_wheel_j") - 0.5 * m * (v0 * v0 - v1 * v1)).abs() < 1e-2);
        assert!(num(regen, "closure_j").abs() < 1e-3);
        assert_eq!(regen["friction_brake_j"], 0.0);
    }

    #[test]
    fn derate_scales_torque_limited_distance() {
        let v0 = 20.0;
        let v1 = 10.0;
        let body = |temp: f64, soc: f64| {
            json!({
                "target_speed_ms": v1,
                "pack_temp_c": temp,
                "soc": soc,
                "vehicle": {"cda": 0.0, "crr": 0.0, "regen_peak_w": 1_000_000.0},
                "samples": [
                    {"t_s": 0.0, "v_ms": v0, "pack_power_w": 0.0},
                    {"t_s": 1.0, "v_ms": v1, "pack_power_w": 0.0}
                ]
            })
            .to_string()
        };
        let warm = solve_val(&body(25.0, 0.5));
        let half = solve_val(&body(2.5, 0.925));
        assert!((num(&half["regen_only"], "temp_derate") - 0.5).abs() < 1e-12);
        assert!((num(&half["regen_only"], "soc_derate") - 0.5).abs() < 1e-12);
        let d_warm = num(&warm["regen_only"], "distance_closed_m");
        let d_half = num(&half["regen_only"], "distance_closed_m");
        assert!((d_half / d_warm - 4.0).abs() < 1e-6);
        assert!(num(&half["regen_only"], "distance_m") > num(&warm["regen_only"], "distance_m"));
    }

    #[test]
    fn wind_grade_and_pack_sign_follow_the_closed_form() {
        let v0: f64 = 20.0;
        let v1: f64 = 10.0;
        let dt: f64 = 2.0;
        let wind: f64 = 3.0;
        let text = json!({
            "target_speed_ms": v1,
            "samples": [
                {"t_s": 0.0, "v_ms": v0, "pack_power_w": 0.0, "wind_ms": wind, "grade_pct": 0.0, "ambient_temp_c": 15.0},
                {"t_s": dt, "v_ms": v1, "pack_power_w": 0.0, "wind_ms": wind, "grade_pct": 0.0, "ambient_temp_c": 15.0}
            ]
        })
        .to_string();
        let v = solve_val(&text);
        let c2 = 0.5 * RHO * CDA;
        let slope = (v1 - v0) / dt;
        let u0 = v0 + wind;
        let u1 = v1 + wind;
        let integ =
            ((u1.powi(4) - u0.powi(4)) / 4.0 - wind * (u1.powi(3) - u0.powi(3)) / 3.0) / slope;
        let aero = c2 * integ;
        let calm = c2 * dt * (v0.powi(3) + v0 * v0 * v1 + v0 * v1 * v1 + v1.powi(3)) / 4.0;
        assert!((num(&v["baseline"], "aero_drag_j") - aero).abs() < 1e-6);
        assert!(aero > calm);

        let grade_pct: f64 = 5.0;
        let theta = (grade_pct / 100.0).atan();
        let uphill = solve_val(
            &json!({
                "target_speed_ms": 10.0,
                "samples": [
                    {"t_s": 0.0, "v_ms": 10.0, "pack_power_w": 8_000.0, "grade_pct": grade_pct},
                    {"t_s": 2.0, "v_ms": 10.0, "pack_power_w": 8_000.0, "grade_pct": grade_pct}
                ]
            })
            .to_string(),
        );
        let ds = 10.0 * 2.0;
        let pe = MASS_KG * G * theta.sin() * ds;
        assert!((num(&uphill["baseline"], "grade_potential_j") - pe).abs() < 1e-6);
        assert!(num(&uphill["baseline"], "grade_potential_j") > 0.0);
        assert!((num(&uphill["baseline"], "trac_wheel_j") - ETA * 8_000.0 * 2.0).abs() < 1e-6);
        assert!(num(&uphill["baseline"], "regen_pack_j").abs() < 1e-9);

        let regen_i = solve_val(
            &json!({
                "samples": [
                    {"t_s": 0.0, "v_ms": 15.0, "voltage_v": 360.0, "current_a": 10.0},
                    {"t_s": 1.0, "v_ms": 15.0, "voltage_v": 360.0, "current_a": 10.0}
                ]
            })
            .to_string(),
        );
        assert!((num(&regen_i["baseline"], "regen_pack_j") - 3_600.0).abs() < 1e-6);
        assert!((num(&regen_i["baseline"], "regen_wheel_j") - 3_600.0 / ETA).abs() < 1e-6);
        assert_eq!(regen_i["baseline"]["friction_brake_j"], 0.0);
        assert!(num(&regen_i["baseline"], "balance_residual_j") < 0.0);
        assert!(num(&regen_i["baseline"], "closure_j").abs() < 1e-6);

        let discharge = solve_val(
            &json!({
                "samples": [
                    {"t_s": 0.0, "v_ms": 15.0, "voltage_v": 360.0, "current_a": -10.0},
                    {"t_s": 1.0, "v_ms": 15.0, "voltage_v": 360.0, "current_a": -10.0}
                ]
            })
            .to_string(),
        );
        assert!(num(&discharge["baseline"], "regen_pack_j").abs() < 1e-9);
        assert!((num(&discharge["baseline"], "trac_wheel_j") - ETA * 3_600.0).abs() < 1e-6);
    }

    #[test]
    fn wet_ramp_traction_envelope_flags_ice_and_shrinks_with_mu() {
        let v0: f64 = 80.0 / 3.6;
        let v1: f64 = 40.0 / 3.6;
        let t_end: f64 = 5.0;
        let wind: f64 = 2.0;
        let ambient: f64 = 2.0;
        let grade_pct: f64 = -4.0;
        let mut samples = Vec::new();
        let n = 10;
        for i in 0..=n {
            let t = t_end * f64::from(i) / f64::from(n);
            let v = v0 + (v1 - v0) * (t / t_end);
            samples.push(json!({
                "t_s": t,
                "v_ms": v,
                "pack_power_w": -20_000.0,
                "grade_pct": grade_pct,
                "wind_ms": wind,
                "ambient_temp_c": ambient,
                "pack_temp_c": 8.0,
                "soc": 0.9
            }));
        }
        let v = solve_val(&json!({"target_speed_ms": v1, "samples": samples}).to_string());
        assert!(num(&v["baseline"], "grade_potential_j") < 0.0);
        assert!((num(&v["baseline"], "distance_m") - 0.5 * (v0 + v1) * t_end).abs() < 1e-6);
        let regen = &v["regen_only"];
        assert!(
            (num(regen, "temp_derate")
                - (8.0 - REGEN_TEMP_ZERO_C) / (REGEN_TEMP_FULL_C - REGEN_TEMP_ZERO_C))
                .abs()
                < 1e-12
        );
        assert!(
            (num(regen, "soc_derate") - (REGEN_SOC_ZERO - 0.9) / (REGEN_SOC_ZERO - REGEN_SOC_FULL))
                .abs()
                < 1e-12
        );
        let sweep = v["traction_sweep"].as_array().unwrap();
        assert_eq!(sweep.len(), 4);
        assert_eq!(sweep[0]["surface"], "glare_ice");
        assert_eq!(sweep[1]["surface"], "packed_snow");
        assert_eq!(sweep[2]["surface"], "cold_wet_salted_asphalt");
        assert_eq!(sweep[3]["surface"], "dry_asphalt");
        assert_eq!(sweep[0]["exceeded"], true);
        assert_eq!(sweep[1]["exceeded"], false);
        assert_eq!(sweep[2]["exceeded"], false);
        assert_eq!(sweep[3]["exceeded"], false);
        let theta = (grade_pct / 100.0).atan();
        let rho = RHO * ISA_K / (ZERO_C_K + ambient);
        let a_obs = (v0 - v1) / t_end;
        for row in sweep {
            let mu = num(row, "mu");
            let a0 = mu * G * theta.cos() + G * theta.sin();
            let k = 0.5 * rho * CDA / MASS_KG;
            let a_entry = a0 + drag_n(rho, CDA, v0 + wind) / MASS_KG;
            assert!((num(row, "a_max_entry_mps2") - a_entry).abs() < 1e-9);
            let closed = envelope(v0, v1, a0, k, wind);
            assert!((num(row, "stopping_distance_closed_m") - closed).abs() < 1e-6);
            let textbook = ((a0 + k * v0 * v0) / (a0 + k * v1 * v1)).ln() / (2.0 * k);
            assert!((envelope(v0, v1, a0, k, 0.0) - textbook).abs() < 1e-12);
            let rk = num(row, "stopping_distance_m");
            assert!((rk - closed).abs() / closed < 2.0e-3);
            assert!(row["reached"].as_bool().unwrap());
            let slow = a0 + drag_n(rho, CDA, v1 + wind) / MASS_KG;
            assert_eq!(row["exceeded"].as_bool().unwrap(), a_obs > slow + 1e-5);
        }
        assert!(num(&sweep[0], "min_margin_mps2") < 0.0);
        assert!(num(&sweep[3], "min_margin_mps2") > 1.0);
        assert!(num(&sweep[0], "stopping_distance_m") > num(&sweep[1], "stopping_distance_m"));
        assert!(num(&sweep[1], "stopping_distance_m") > num(&sweep[2], "stopping_distance_m"));
        assert!(num(&sweep[2], "stopping_distance_m") > num(&sweep[3], "stopping_distance_m"));
        assert!(num(&sweep[0], "distance_margin_m") < 0.0);
        assert!(num(&sweep[3], "distance_margin_m") > 0.0);
        let names: Vec<_> = sweep
            .iter()
            .map(|row| row["surface"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "glare_ice",
                "packed_snow",
                "cold_wet_salted_asphalt",
                "dry_asphalt"
            ]
        );
    }

    fn envelope(v0: f64, v1: f64, a0: f64, k: f64, wind: f64) -> f64 {
        let u0 = v0 + wind;
        let u1 = v1 + wind;
        let ln = ((a0 + k * u0 * u0) / (a0 + k * u1 * u1)).ln() / (2.0 * k);
        let sk = (k / a0).sqrt();
        let t = ((u0 * sk).atan() - (u1 * sk).atan()) / (a0 * k).sqrt();
        ln - wind * t
    }

    #[test]
    fn caller_mu_and_entry_speeds_and_refusals() {
        let text = json!({
            "target_speed_ms": 10.0,
            "mu": [0.3, 0.85],
            "entry_speeds_ms": [18.0, 12.0],
            "samples": [
                {"t_s": 0.0, "v_ms": 20.0, "pack_power_w": -10_000.0},
                {"t_s": 2.0, "v_ms": 10.0, "pack_power_w": -10_000.0}
            ]
        })
        .to_string();
        let v = solve_val(&text);
        assert_eq!(v["traction_sweep"].as_array().unwrap().len(), 2);
        assert_eq!(v["traction_sweep"][0]["surface"], "custom");
        assert_eq!(v["traction_sweep"][1]["surface"], "dry_asphalt");
        assert!((num(&v["speed_cap"][0], "entry_speed_ms") - 18.0).abs() < 1e-12);
        assert!((num(&v["speed_cap"][0], "scale") - 0.9).abs() < 1e-12);
        let personal = solve_counterfactual_json(r#"{"vin":"nope","samples":[]}"#);
        assert!(personal.contains("personal fields refused"));
        assert!(!personal.contains("nope"));
        let located = solve_counterfactual_json(
            r#"{"samples":[{"t_s":0,"v_ms":10,"pack_power_w":0,"lat":1.0},{"t_s":1,"v_ms":10,"pack_power_w":0}]}"#,
        );
        assert!(located.contains("personal fields refused"));
        assert!(!located.contains("lat"));
        let gated = solve_counterfactual_json(
            r#"{"samples":[{"t_s":0,"v_ms":45,"pack_power_w":0},{"t_s":1,"v_ms":45,"pack_power_w":0}]}"#,
        );
        assert!(gated.contains("above speed gate"));
        assert!(!gated.contains("45"));
        let bad = solve_counterfactual_json(r#"{"samples":[]}"#);
        assert!(bad.contains("unreadable telemetry"));
        let twice = solve_counterfactual_json(&text);
        assert_eq!(twice, v.to_string());
    }
}
