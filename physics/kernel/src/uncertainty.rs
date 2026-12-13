use crate::const_set::{CDA, G, GAMMA, RHO, SPEED_GATE_MS};
#[cfg(test)]
use crate::const_set::{CRR, ETA, MASS_KG};
use serde_json::{json, Value};

pub const QMC_MAX_N: usize = 4_096;
pub const QMC_MIN_N: usize = 16;
pub const NIS_CHI2_1_P99: f64 = 6.63489660102;
pub const QMC_DIMENSIONS: [&str; 7] = [
    "mass_kg",
    "headwind_ms",
    "crosswind_ms",
    "crr",
    "grade_rad",
    "mu",
    "eta",
];

const FACTORS: usize = 7;
const SOBOL_DIMS: usize = 16;
const QUAD_N: usize = 64;
const P_REGEN_W: f64 = 60_000.0;
const SMOOTH_MAX_N: usize = 8_192;

#[derive(Clone, Copy, Debug)]
pub struct DiscreteStep {
    pub phi: [[f64; 3]; 3],
    pub q: [[f64; 3]; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaternMeasure {
    Position,
    Speed,
}

#[derive(Clone, Copy, Debug)]
pub struct MaternConfig {
    pub length_s: f64,
    pub sigma: f64,
    pub sigma_meas: f64,
    pub measure: MaternMeasure,
}

#[derive(Clone, Debug)]
pub struct MaternSmooth {
    pub x_hat: Vec<f64>,
    pub v_hat: Vec<f64>,
    pub a_hat: Vec<f64>,
    pub sigma_x: Vec<f64>,
    pub sigma_v: Vec<f64>,
    pub sigma_a: Vec<f64>,
    pub nis: Vec<f64>,
    pub nis_mean: f64,
    pub nis_exceedances: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct QmcSpec {
    pub n: usize,
    pub v0_ms: f64,
    pub mass_kg: (f64, f64),
    pub headwind_ms: (f64, f64),
    pub crosswind_ms: (f64, f64),
    pub crr: (f64, f64),
    pub grade_rad: (f64, f64),
    pub mu: (f64, f64),
    pub eta: (f64, f64),
}

#[derive(Clone, Copy, Debug)]
pub struct Interval {
    pub p5: f64,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p95: f64,
    pub mean: f64,
    pub var: f64,
    pub s1: [f64; 7],
}

#[derive(Clone, Copy, Debug)]
pub struct QmcReport {
    pub n: usize,
    pub friction_brake_j: Interval,
    pub stopping_distance_m: Interval,
    pub power_balance_residual_j: Interval,
}

#[derive(Clone, Copy, Debug)]
struct StopCase {
    v0_ms: f64,
    mass_kg: f64,
    headwind_ms: f64,
    crosswind_ms: f64,
    crr: f64,
    grade_rad: f64,
    mu: f64,
    eta: f64,
    cda: f64,
}

#[derive(Clone, Copy, Debug)]
struct StopEnergies {
    friction_j: f64,
    distance_m: f64,
    residual_j: f64,
}

struct RunDiag {
    smooth: MaternSmooth,
    #[cfg(test)]
    v_filter: Vec<f64>,
    #[cfg(test)]
    var_v_filter: Vec<f64>,
    #[cfg(test)]
    var_v_smooth: Vec<f64>,
    #[cfg(test)]
    var_a_filter: Vec<f64>,
    #[cfg(test)]
    var_a_smooth: Vec<f64>,
}

pub fn matern52_discrete(length_s: f64, sigma: f64, dt: f64) -> Option<DiscreteStep> {
    if !(length_s > 0.0 && sigma > 0.0 && dt > 0.0) {
        return None;
    }
    if !(length_s.is_finite() && sigma.is_finite() && dt.is_finite()) {
        return None;
    }
    let lambda = 5.0_f64.sqrt() / length_s;
    let (phi, q) = discrete(lambda, sigma * sigma, dt);
    Some(DiscreteStep { phi, q })
}

pub fn matern_smooth(
    t_s: &[f64],
    observation: &[f64],
    cfg: MaternConfig,
) -> Result<MaternSmooth, &'static str> {
    Ok(run_matern(t_s, observation, cfg)?.smooth)
}

pub fn qmc_propagate(spec: &QmcSpec) -> Result<QmcReport, &'static str> {
    check_qmc(spec)?;
    let means = [
        spec.mass_kg.0,
        spec.headwind_ms.0,
        spec.crosswind_ms.0,
        spec.crr.0,
        spec.grade_rad.0,
        spec.mu.0,
        spec.eta.0,
    ];
    let stds = [
        spec.mass_kg.1,
        spec.headwind_ms.1,
        spec.crosswind_ms.1,
        spec.crr.1,
        spec.grade_rad.1,
        spec.mu.1,
        spec.eta.1,
    ];
    let v0 = spec.v0_ms;
    let study = sobol_study(spec.n, &means, &stds, |x| {
        let energies = stop_energies(&StopCase {
            v0_ms: v0,
            mass_kg: x[0],
            headwind_ms: x[1],
            crosswind_ms: x[2],
            crr: x[3],
            grade_rad: x[4],
            mu: x[5],
            eta: x[6],
            cda: CDA,
        });
        [
            energies.friction_j,
            energies.distance_m,
            energies.residual_j,
        ]
    });
    Ok(QmcReport {
        n: spec.n,
        friction_brake_j: study.channels[0],
        stopping_distance_m: study.channels[1],
        power_balance_residual_j: study.channels[2],
    })
}

pub fn solve_uncertainty_json(input_json: &str) -> String {
    let value = match serde_json::from_str::<Value>(input_json) {
        Ok(v) => v,
        Err(_) => return fail("unreadable request"),
    };
    if refuse_personal(&value) {
        return fail("personal fields refused");
    }
    let Some(root) = value.as_object() else {
        return fail("unreadable request");
    };
    if root.is_empty() {
        return fail("unreadable request");
    }
    let smooth = if root.contains_key("smooth") {
        match smooth_from_json(&value) {
            Ok(s) => Some(s),
            Err(e) => return fail(e),
        }
    } else {
        None
    };
    let qmc = if root.contains_key("qmc") {
        match qmc_from_json(&value) {
            Ok(s) => Some(s),
            Err(e) => return fail(e),
        }
    } else {
        None
    };
    if smooth.is_none() && qmc.is_none() {
        return fail("unreadable request");
    }
    let mut body = serde_json::Map::new();
    body.insert("ok".to_string(), Value::Bool(true));
    if let Some(s) = smooth {
        body.insert("smooth".to_string(), smooth_json(&s));
    }
    if let Some(q) = qmc {
        body.insert("qmc".to_string(), qmc_json(&q));
    }
    Value::Object(body).to_string()
}

fn fail(msg: &str) -> String {
    json!({ "ok": false, "error": msg }).to_string()
}

fn smooth_json(s: &MaternSmooth) -> Value {
    json!({
        "x_hat": s.x_hat,
        "v_hat": s.v_hat,
        "a_hat": s.a_hat,
        "sigma_x": s.sigma_x,
        "sigma_v": s.sigma_v,
        "sigma_a": s.sigma_a,
        "nis": s.nis,
        "nis_mean": s.nis_mean,
        "nis_exceedances": s.nis_exceedances,
        "nis_p99": NIS_CHI2_1_P99,
    })
}

fn qmc_json(q: &QmcReport) -> Value {
    json!({
        "n": q.n,
        "dimensions": QMC_DIMENSIONS,
        "friction_brake_j": interval_json(&q.friction_brake_j),
        "stopping_distance_m": interval_json(&q.stopping_distance_m),
        "power_balance_residual_j": interval_json(&q.power_balance_residual_j),
    })
}

fn interval_json(c: &Interval) -> Value {
    json!({
        "p5": c.p5,
        "p25": c.p25,
        "p50": c.p50,
        "p75": c.p75,
        "p95": c.p95,
        "mean": c.mean,
        "var": c.var,
        "s1": c.s1,
    })
}

fn smooth_from_json(root: &Value) -> Result<MaternSmooth, &'static str> {
    let block = root.get("smooth").ok_or("unreadable request")?;
    let t_s = num_array(block, "t_s")?;
    let speed = block.get("speed_ms");
    let position = block.get("position_m");
    let (observation, measure) = match (speed, position) {
        (Some(_), None) => (num_array(block, "speed_ms")?, MaternMeasure::Speed),
        (None, Some(_)) => (num_array(block, "position_m")?, MaternMeasure::Position),
        _ => return Err("unreadable request"),
    };
    let cfg = MaternConfig {
        length_s: req_f64(block, "length_s")?,
        sigma: req_f64(block, "sigma")?,
        sigma_meas: req_f64(block, "sigma_meas")?,
        measure,
    };
    matern_smooth(&t_s, &observation, cfg)
}

fn qmc_from_json(root: &Value) -> Result<QmcReport, &'static str> {
    let block = root.get("qmc").ok_or("unreadable request")?;
    let n = read_usize(block, "n")?;
    let spec = QmcSpec {
        n,
        v0_ms: req_f64(block, "v0_ms")?,
        mass_kg: mean_std(block, "mass_kg")?,
        headwind_ms: mean_std(block, "headwind_ms")?,
        crosswind_ms: mean_std(block, "crosswind_ms")?,
        crr: mean_std(block, "crr")?,
        grade_rad: mean_std(block, "grade_rad")?,
        mu: mean_std(block, "mu")?,
        eta: mean_std(block, "eta")?,
    };
    qmc_propagate(&spec)
}

fn req_f64(v: &Value, key: &str) -> Result<f64, &'static str> {
    let x = v
        .get(key)
        .and_then(Value::as_f64)
        .ok_or("unreadable request")?;
    if x.is_finite() {
        Ok(x)
    } else {
        Err("non-finite input")
    }
}

fn read_usize(v: &Value, key: &str) -> Result<usize, &'static str> {
    let n = v
        .get(key)
        .and_then(Value::as_u64)
        .ok_or("unreadable request")?;
    usize::try_from(n).map_err(|_| "unreadable request")
}

fn mean_std(v: &Value, key: &str) -> Result<(f64, f64), &'static str> {
    let arr = v
        .get(key)
        .and_then(Value::as_array)
        .ok_or("unreadable request")?;
    if arr.len() != 2 {
        return Err("unreadable request");
    }
    let mean = arr[0].as_f64().ok_or("unreadable request")?;
    let std = arr[1].as_f64().ok_or("unreadable request")?;
    if !mean.is_finite() || !std.is_finite() {
        return Err("non-finite input");
    }
    if std < 0.0 {
        return Err("parameter out of range");
    }
    Ok((mean, std))
}

fn num_array(v: &Value, key: &str) -> Result<Vec<f64>, &'static str> {
    let arr = v
        .get(key)
        .and_then(Value::as_array)
        .ok_or("unreadable request")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let x = item.as_f64().ok_or("unreadable request")?;
        if !x.is_finite() {
            return Err("non-finite input");
        }
        out.push(x);
    }
    Ok(out)
}

fn personal_key(k: &str) -> bool {
    matches!(
        k,
        "vin"
            | "home"
            | "email"
            | "phone"
            | "address"
            | "name"
            | "lat"
            | "lon"
            | "latitude"
            | "longitude"
            | "gps"
            | "plate"
    )
}

fn refuse_personal(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.keys().any(|k| personal_key(k)) || m.values().any(refuse_personal),
        Value::Array(a) => a.iter().any(refuse_personal),
        _ => false,
    }
}

fn run_matern(
    t_s: &[f64],
    observation: &[f64],
    cfg: MaternConfig,
) -> Result<RunDiag, &'static str> {
    if t_s.len() != observation.len() {
        return Err("unreadable request");
    }
    let n = t_s.len();
    if n < 2 {
        return Err("need at least two samples");
    }
    if n > SMOOTH_MAX_N {
        return Err("too many samples");
    }
    if !(cfg.length_s >= 0.05 && cfg.length_s <= 10_000.0) {
        return Err("length out of range");
    }
    if !(cfg.sigma > 0.0 && cfg.sigma < 1.0e7 && cfg.sigma_meas > 0.0 && cfg.sigma_meas < 1.0e4) {
        return Err("sigma out of range");
    }
    for i in 0..n {
        if !t_s[i].is_finite() || !observation[i].is_finite() {
            return Err("non-finite input");
        }
        if i > 0 {
            let dt = t_s[i] - t_s[i - 1];
            if !(dt > 0.0 && dt < 1.0e6) {
                return Err("times must increase");
            }
            if cfg.measure == MaternMeasure::Position {
                let speed = (observation[i] - observation[i - 1]).abs() / dt;
                if speed > SPEED_GATE_MS {
                    return Err("above speed gate");
                }
            }
        }
    }
    if cfg.measure == MaternMeasure::Speed && observation.iter().any(|v| v.abs() > SPEED_GATE_MS) {
        return Err("above speed gate");
    }
    let lambda = 5.0_f64.sqrt() / cfg.length_s;
    let sigma2 = cfg.sigma * cfg.sigma;
    let r = cfg.sigma_meas * cfg.sigma_meas;
    let h = match cfg.measure {
        MaternMeasure::Position => [1.0, 0.0, 0.0],
        MaternMeasure::Speed => [0.0, lambda, 0.0],
    };
    let d = [1.0, lambda, lambda * lambda];
    let mut state_f = vec![[0.0; 3]; n];
    let mut cov_f = vec![[[0.0; 3]; 3]; n];
    let mut state_p = vec![[0.0; 3]; n];
    let mut cov_p = vec![[[0.0; 3]; 3]; n];
    let mut phis = vec![[[0.0; 3]; 3]; n - 1];
    let mut nis = vec![0.0; n];
    let mut state = [0.0; 3];
    let mut cov = stationary_u(sigma2);
    for k in 0..n {
        if k > 0 {
            let dt = t_s[k] - t_s[k - 1];
            let (phi_x, q_x) = discrete(lambda, sigma2, dt);
            let (phi, q) = to_scaled(phi_x, q_x, lambda);
            phis[k - 1] = phi;
            state = mat_vec(phi, state_f[k - 1]);
            cov = symmetrize(add(mul(mul(phi, cov_f[k - 1]), transpose(phi)), q));
        }
        state_p[k] = state;
        cov_p[k] = cov;
        let (xn, pn, ni) = kalman(state, cov, h, observation[k], r);
        state_f[k] = xn;
        cov_f[k] = pn;
        nis[k] = ni;
        state = xn;
        cov = pn;
    }
    let mut state_s = state_f.clone();
    let mut cov_s = cov_f.clone();
    for k in (0..n - 1).rev() {
        let Some(g) = gain(cov_f[k], phis[k], cov_p[k + 1]) else {
            continue;
        };
        let dx = sub_vec(state_s[k + 1], state_p[k + 1]);
        state_s[k] = add_vec(state_f[k], mat_vec(g, dx));
        let dp = sub(cov_s[k + 1], cov_p[k + 1]);
        cov_s[k] = symmetrize(add(cov_f[k], mul(mul(g, dp), transpose(g))));
    }
    let mut x_hat = Vec::with_capacity(n);
    let mut v_hat = Vec::with_capacity(n);
    let mut a_hat = Vec::with_capacity(n);
    let mut sigma_x = Vec::with_capacity(n);
    let mut sigma_v = Vec::with_capacity(n);
    let mut sigma_a = Vec::with_capacity(n);
    #[cfg(test)]
    let mut v_filter = Vec::with_capacity(n);
    #[cfg(test)]
    let mut var_v_filter = Vec::with_capacity(n);
    #[cfg(test)]
    let mut var_v_smooth = Vec::with_capacity(n);
    #[cfg(test)]
    let mut var_a_filter = Vec::with_capacity(n);
    #[cfg(test)]
    let mut var_a_smooth = Vec::with_capacity(n);
    for k in 0..n {
        x_hat.push(state_s[k][0] * d[0]);
        v_hat.push(state_s[k][1] * d[1]);
        a_hat.push(state_s[k][2] * d[2]);
        sigma_x.push(cov_s[k][0][0].max(0.0).sqrt() * d[0]);
        sigma_v.push(cov_s[k][1][1].max(0.0).sqrt() * d[1]);
        sigma_a.push(cov_s[k][2][2].max(0.0).sqrt() * d[2]);
        #[cfg(test)]
        {
            v_filter.push(state_f[k][1] * d[1]);
            var_v_filter.push(cov_f[k][1][1] * d[1] * d[1]);
            var_v_smooth.push(cov_s[k][1][1] * d[1] * d[1]);
            var_a_filter.push(cov_f[k][2][2] * d[2] * d[2]);
            var_a_smooth.push(cov_s[k][2][2] * d[2] * d[2]);
        }
    }
    if x_hat
        .iter()
        .chain(v_hat.iter())
        .chain(a_hat.iter())
        .any(|v| !v.is_finite())
    {
        return Err("non-finite input");
    }
    let nis_mean = nis.iter().sum::<f64>() / n as f64;
    let nis_exceedances = nis.iter().filter(|v| **v > NIS_CHI2_1_P99).count();
    Ok(RunDiag {
        smooth: MaternSmooth {
            x_hat,
            v_hat,
            a_hat,
            sigma_x,
            sigma_v,
            sigma_a,
            nis,
            nis_mean,
            nis_exceedances,
        },
        #[cfg(test)]
        v_filter,
        #[cfg(test)]
        var_v_filter,
        #[cfg(test)]
        var_v_smooth,
        #[cfg(test)]
        var_a_filter,
        #[cfg(test)]
        var_a_smooth,
    })
}

fn discrete(lambda: f64, sigma2: f64, dt: f64) -> ([[f64; 3]; 3], [[f64; 3]; 3]) {
    if !(lambda > 0.0 && sigma2 > 0.0 && dt > 0.0) {
        return (eye(), [[0.0; 3]; 3]);
    }
    let z = lambda * dt;
    if z > 40.0 {
        return ([[0.0; 3]; 3], stationary_x(lambda, sigma2));
    }
    (phi_of(lambda, dt, z), q_of(lambda, sigma2, z))
}

fn phi_of(lambda: f64, dt: f64, z: f64) -> [[f64; 3]; 3] {
    let e = (-z).exp();
    let z2 = z * z;
    let l2 = lambda * lambda;
    [
        [
            e * (1.0 + z + 0.5 * z2),
            e * dt * (1.0 + z),
            e * 0.5 * dt * dt,
        ],
        [
            e * (-0.5 * lambda * z2),
            e * (1.0 + z - z2),
            e * dt * (1.0 - 0.5 * z),
        ],
        [
            e * l2 * (-z + 0.5 * z2),
            e * lambda * (-3.0 * z + z2),
            e * (1.0 - 2.0 * z + 0.5 * z2),
        ],
    ]
}

fn q_of(lambda: f64, sigma2: f64, z: f64) -> [[f64; 3]; 3] {
    let i0 = integ_power_exp(0, z);
    let i1 = integ_power_exp(1, z);
    let i2 = integ_power_exp(2, z);
    let i3 = integ_power_exp(3, z);
    let i4 = integ_power_exp(4, z);
    let scale = sigma2 * (16.0 / 3.0);
    let l2 = lambda * lambda;
    let l3 = l2 * lambda;
    let l4 = l2 * l2;
    let q00 = scale / 4.0 * i4;
    let q01 = scale * lambda / 2.0 * (i3 - 0.5 * i4);
    let q02 = scale * l2 / 2.0 * (i2 - 2.0 * i3 + 0.5 * i4);
    let q11 = scale * l2 * (i2 - i3 + 0.25 * i4);
    let q12 = scale * l3 * (i1 - 2.5 * i2 + 1.5 * i3 - 0.25 * i4);
    let q22 = scale * l4 * (i0 - 4.0 * i1 + 5.0 * i2 - 2.0 * i3 + 0.25 * i4);
    [[q00, q01, q02], [q01, q11, q12], [q02, q12, q22]]
}

fn integ_power_exp(n: usize, z: f64) -> f64 {
    if z <= 0.0 {
        return 0.0;
    }
    if z < 0.08 {
        let nf = n as f64;
        let mut term = z.powi(n as i32 + 1) / (nf + 1.0);
        let mut sum = term;
        for k in 1..=28 {
            let kf = f64::from(k);
            term *= -2.0 * z / kf * (nf + kf) / (nf + kf + 1.0);
            sum += term;
        }
        return sum;
    }
    let e = (-2.0 * z).exp();
    let z2 = z * z;
    match n {
        0 => (1.0 - e) / 2.0,
        1 => (1.0 - e * (1.0 + 2.0 * z)) / 4.0,
        2 => (1.0 - e * (2.0 * z2 + 2.0 * z + 1.0)) / 4.0,
        3 => {
            let z3 = z2 * z;
            (3.0 - e * (4.0 * z3 + 6.0 * z2 + 6.0 * z + 3.0)) / 8.0
        }
        _ => {
            let z3 = z2 * z;
            let z4 = z2 * z2;
            (3.0 - e * (2.0 * z4 + 4.0 * z3 + 6.0 * z2 + 6.0 * z + 3.0)) / 4.0
        }
    }
}

fn stationary_x(lambda: f64, sigma2: f64) -> [[f64; 3]; 3] {
    let l2 = lambda * lambda;
    let l4 = l2 * l2;
    [
        [sigma2, 0.0, -sigma2 * l2 / 3.0],
        [0.0, sigma2 * l2 / 3.0, 0.0],
        [-sigma2 * l2 / 3.0, 0.0, sigma2 * l4],
    ]
}

fn stationary_u(sigma2: f64) -> [[f64; 3]; 3] {
    [
        [sigma2, 0.0, -sigma2 / 3.0],
        [0.0, sigma2 / 3.0, 0.0],
        [-sigma2 / 3.0, 0.0, sigma2],
    ]
}

fn to_scaled(phi: [[f64; 3]; 3], q: [[f64; 3]; 3], lambda: f64) -> ([[f64; 3]; 3], [[f64; 3]; 3]) {
    let d = [1.0, lambda, lambda * lambda];
    let mut ps = [[0.0; 3]; 3];
    let mut qs = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            ps[i][j] = phi[i][j] * d[j] / d[i];
            qs[i][j] = q[i][j] / (d[i] * d[j]);
        }
    }
    (ps, qs)
}

fn kalman(
    x: [f64; 3],
    p: [[f64; 3]; 3],
    h: [f64; 3],
    y: f64,
    r: f64,
) -> ([f64; 3], [[f64; 3]; 3], f64) {
    let pht = mat_vec(p, h);
    let s = dot(h, pht) + r;
    if s <= 0.0 || !s.is_finite() {
        return (x, p, 0.0);
    }
    let innov = y - dot(h, x);
    let k = [pht[0] / s, pht[1] / s, pht[2] / s];
    let xn = [
        x[0] + k[0] * innov,
        x[1] + k[1] * innov,
        x[2] + k[2] * innov,
    ];
    let ikh = sub(eye(), outer(k, h));
    let pn = add(mul(mul(ikh, p), transpose(ikh)), outer_scale(k, r));
    (xn, symmetrize(pn), innov * innov / s)
}

fn gain(pf: [[f64; 3]; 3], phi: [[f64; 3]; 3], pp: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let mt = transpose(mul(pf, transpose(phi)));
    let mut gt = [[0.0; 3]; 3];
    for col in 0..3 {
        let y = solve3(pp, [mt[0][col], mt[1][col], mt[2][col]])?;
        gt[0][col] = y[0];
        gt[1][col] = y[1];
        gt[2][col] = y[2];
    }
    Some(transpose(gt))
}

fn eye() -> [[f64; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}

fn add(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut c = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = a[i][j] + b[i][j];
        }
    }
    c
}

fn sub(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut c = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = a[i][j] - b[i][j];
        }
    }
    c
}

fn mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut c = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            c[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    c
}

fn transpose(a: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [
        [a[0][0], a[1][0], a[2][0]],
        [a[0][1], a[1][1], a[2][1]],
        [a[0][2], a[1][2], a[2][2]],
    ]
}

fn mat_vec(a: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        a[0][0] * v[0] + a[0][1] * v[1] + a[0][2] * v[2],
        a[1][0] * v[0] + a[1][1] * v[1] + a[1][2] * v[2],
        a[2][0] * v[0] + a[2][1] * v[1] + a[2][2] * v[2],
    ]
}

fn add_vec(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub_vec(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn outer(k: [f64; 3], h: [f64; 3]) -> [[f64; 3]; 3] {
    [
        [k[0] * h[0], k[0] * h[1], k[0] * h[2]],
        [k[1] * h[0], k[1] * h[1], k[1] * h[2]],
        [k[2] * h[0], k[2] * h[1], k[2] * h[2]],
    ]
}

fn outer_scale(k: [f64; 3], r: f64) -> [[f64; 3]; 3] {
    [
        [r * k[0] * k[0], r * k[0] * k[1], r * k[0] * k[2]],
        [r * k[1] * k[0], r * k[1] * k[1], r * k[1] * k[2]],
        [r * k[2] * k[0], r * k[2] * k[1], r * k[2] * k[2]],
    ]
}

fn sym(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let a = 0.5 * (m[0][1] + m[1][0]);
    let b = 0.5 * (m[0][2] + m[2][0]);
    let c = 0.5 * (m[1][2] + m[2][1]);
    [[m[0][0], a, b], [a, m[1][1], c], [b, c, m[2][2]]]
}

fn floor_dust(v: f64) -> f64 {
    if v < 0.0 && v > -1.0e-9 {
        0.0
    } else {
        v
    }
}

fn symmetrize(m: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = sym(m);
    out[0][0] = floor_dust(out[0][0]);
    out[1][1] = floor_dust(out[1][1]);
    out[2][2] = floor_dust(out[2][2]);
    out
}

fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let mut m = a;
    let mut x = b;
    for col in 0..3 {
        let mut piv = col;
        let mut best = m[col][col].abs();
        for (row, row_m) in m.iter().enumerate().skip(col + 1) {
            let v = row_m[col].abs();
            if v > best {
                best = v;
                piv = row;
            }
        }
        if best < 1e-18 || !best.is_finite() {
            return None;
        }
        if piv != col {
            m.swap(piv, col);
            x.swap(piv, col);
        }
        let div = m[col][col];
        for row in col + 1..3 {
            let f = m[row][col] / div;
            for c in col..3 {
                m[row][c] -= f * m[col][c];
            }
            x[row] -= f * x[col];
        }
    }
    let mut y = [0.0; 3];
    for i in (0..3).rev() {
        let mut s = x[i];
        for c in i + 1..3 {
            s -= m[i][c] * y[c];
        }
        if !m[i][i].is_finite() || m[i][i].abs() < 1e-18 {
            return None;
        }
        y[i] = s / m[i][i];
    }
    Some(y)
}

pub fn inverse_normal(u: f64) -> f64 {
    ack_inv(u.clamp(1.0e-12, 1.0 - 1.0e-12))
}

pub fn inverse_normal_moro(u: f64) -> f64 {
    moro_inv(u.clamp(1.0e-12, 1.0 - 1.0e-12))
}

fn bits(x: u64) -> f64 {
    f64::from_bits(x)
}

fn ack_inv(u: f64) -> f64 {
    let a = [
        bits(0xc043_d931_bc1e_0525),
        bits(0x406b_9e46_7034_039b),
        bits(0xc071_3edb_2dc5_3b99),
        bits(0x4061_4b72_b40b_401b),
        bits(0xc03e_aa30_34c0_8bcd),
        bits(0x4004_0d93_2057_5479),
    ];
    let b = [
        bits(0xc04b_3cf0_ce30_04c4),
        bits(0x4064_32bf_2cf0_4277),
        bits(0xc063_765e_0b02_d8d2),
        bits(0x4050_b348_b1a7_e9be),
        bits(0xc02a_8fb5_7e14_7826),
    ];
    let c = [
        bits(0xbf7f_e30d_924a_cfe0),
        bits(0xbfd4_a224_c0e8_81b8),
        bits(0xc003_34c0_c170_1758),
        bits(0xc004_65da_2c70_3a1a),
        bits(0x4011_7fa7_f4ea_4dc7),
        bits(0x4007_815c_1e3f_cfa2),
    ];
    let d = [
        bits(0x3f7f_e2d8_57ac_9fd4),
        bits(0x3fd4_a34d_2b59_0364),
        bits(0x4003_8fa2_7c8a_e616),
        bits(0x400e_0907_6895_b119),
    ];
    let plow = 0.02425;
    if u < plow {
        let q = (-2.0 * u.ln()).sqrt();
        return horner6(c, q) / horner4(d, q);
    }
    if u > 1.0 - plow {
        let q = (-2.0 * (1.0 - u).ln()).sqrt();
        return -horner6(c, q) / horner4(d, q);
    }
    let q = u - 0.5;
    let r = q * q;
    horner6(a, r) * q / horner5(b, r)
}

fn moro_inv(u: f64) -> f64 {
    let a0 = bits(0x4004_0d93_1b28_620d);
    let a1 = bits(0xc032_9d70_ae54_a3de);
    let a2 = bits(0x4044_b212_c473_c6fc);
    let a3 = bits(0xc039_70e9_5737_7778);
    let b0 = bits(0xc020_f270_0655_072d);
    let b1 = bits(0x4037_1557_9181_502c);
    let b2 = bits(0xc035_0fef_0701_e57d);
    let b3 = bits(0x4009_0bf0_2055_8a47);
    let c = [
        bits(0x3fd5_9932_c3e4_0368),
        bits(0x3fef_3cc6_cf8b_c12d),
        bits(0x3fc4_9506_d1f6_df63),
        bits(0x3f9c_4ead_73e4_4237),
        bits(0x3f6f_7643_e53e_6785),
        bits(0x3f39_e62e_a0a9_8846),
        bits(0x3f00_deb2_05f5_8208),
        bits(0x3e93_61d5_709b_7b56),
        bits(0x3e9a_93c5_0a02_d5ad),
    ];
    let y = u - 0.5;
    if y.abs() < 0.42 {
        let r = y * y;
        return y * (((a3 * r + a2) * r + a1) * r + a0)
            / ((((b3 * r + b2) * r + b1) * r + b0) * r + 1.0);
    }
    let tail = if u > 0.5 { 1.0 - u } else { u };
    let r = (-tail.ln()).ln();
    let mut x = c[8];
    for ck in [c[7], c[6], c[5], c[4], c[3], c[2], c[1], c[0]] {
        x = x * r + ck;
    }
    if u >= 0.5 {
        x
    } else {
        -x
    }
}

fn horner6(c: [f64; 6], q: f64) -> f64 {
    ((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5]
}

fn horner5(c: [f64; 5], q: f64) -> f64 {
    ((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + 1.0
}

fn horner4(c: [f64; 4], q: f64) -> f64 {
    (((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + 1.0
}

const fn dir_from_poly(s: usize, a: u32, init: &[u32]) -> [u32; 32] {
    let mut m = [0u32; 32];
    let mut i = 0;
    while i < s {
        m[i] = init[i];
        i += 1;
    }
    while i < 32 {
        let mut acc = m[i - s] as u64;
        acc ^= (m[i - s] as u64) << s;
        let mut k = 1;
        while k < s {
            let shift = s - 1 - k;
            if ((a >> shift) & 1) == 1 {
                acc ^= (m[i - k] as u64) << k;
            }
            k += 1;
        }
        if i + 1 < 32 {
            acc &= (1u64 << (i + 1)) - 1;
        } else {
            acc &= 0xffff_ffff;
        }
        m[i] = acc as u32;
        i += 1;
    }
    let mut dir = [0u32; 32];
    let mut j = 0;
    while j < 32 {
        dir[j] = m[j] << (31 - j);
        j += 1;
    }
    dir
}

const fn directions() -> [[u32; 32]; SOBOL_DIMS] {
    let mut v = [[0u32; 32]; SOBOL_DIMS];
    let mut i = 0;
    while i < 32 {
        v[0][i] = 1u32 << (31 - i);
        i += 1;
    }
    v[1] = dir_from_poly(1, 0, &[1, 0, 0, 0, 0, 0]);
    v[2] = dir_from_poly(2, 1, &[1, 3, 0, 0, 0, 0]);
    v[3] = dir_from_poly(3, 1, &[1, 3, 1, 0, 0, 0]);
    v[4] = dir_from_poly(3, 2, &[1, 1, 1, 0, 0, 0]);
    v[5] = dir_from_poly(4, 1, &[1, 1, 3, 3, 0, 0]);
    v[6] = dir_from_poly(4, 4, &[1, 3, 5, 13, 0, 0]);
    v[7] = dir_from_poly(5, 2, &[1, 1, 5, 5, 17, 0]);
    v[8] = dir_from_poly(5, 4, &[1, 1, 5, 5, 5, 0]);
    v[9] = dir_from_poly(5, 7, &[1, 1, 7, 11, 19, 0]);
    v[10] = dir_from_poly(5, 11, &[1, 1, 5, 1, 1, 0]);
    v[11] = dir_from_poly(5, 13, &[1, 1, 1, 3, 11, 0]);
    v[12] = dir_from_poly(5, 14, &[1, 3, 5, 5, 31, 0]);
    v[13] = dir_from_poly(6, 1, &[1, 3, 3, 9, 7, 49]);
    v[14] = dir_from_poly(6, 13, &[1, 1, 1, 15, 21, 21]);
    v[15] = dir_from_poly(6, 16, &[1, 3, 1, 13, 27, 49]);
    v
}

const DIRECTIONS: [[u32; 32]; SOBOL_DIMS] = directions();

pub fn sobol_unit(index: u32, dim: usize) -> Option<f64> {
    if index == 0 || dim >= SOBOL_DIMS {
        return None;
    }
    let mut gray = index ^ (index >> 1);
    let mut x = 0u32;
    let mut bit = 0;
    while gray != 0 {
        if gray & 1 == 1 {
            x ^= DIRECTIONS[dim][bit];
        }
        gray >>= 1;
        bit += 1;
    }
    Some(f64::from(x) * (1.0 / ((1u64 << 32) as f64)))
}

fn sobol_point(index: u32, out: &mut [f64]) {
    for (dim, slot) in out.iter_mut().enumerate() {
        *slot = sobol_unit(index, dim).unwrap_or(0.5);
    }
}

struct Study {
    channels: [Interval; 3],
}

fn sobol_study<F>(n: usize, means: &[f64; FACTORS], stds: &[f64; FACTORS], mut model: F) -> Study
where
    F: FnMut(&[f64; FACTORS]) -> [f64; 3],
{
    let mut y_a = vec![[0.0; 3]; n];
    let mut y_b = vec![[0.0; 3]; n];
    let mut point = [0.0; FACTORS * 2];
    for j in 0..n {
        sobol_point(j as u32 + 1, &mut point);
        let a = map_factors(&point[..FACTORS], means, stds);
        let b = map_factors(&point[FACTORS..], means, stds);
        y_a[j] = model(&a);
        y_b[j] = model(&b);
    }
    let mut channels = [Interval {
        p5: 0.0,
        p25: 0.0,
        p50: 0.0,
        p75: 0.0,
        p95: 0.0,
        mean: 0.0,
        var: 0.0,
        s1: [0.0; 7],
    }; 3];
    let nf = n as f64;
    for out_i in 0..3 {
        let mut mean = 0.0;
        let mut mom2 = 0.0;
        let mut col = Vec::with_capacity(n);
        for row in &y_a {
            mean += row[out_i];
            mom2 += row[out_i] * row[out_i];
            col.push(row[out_i]);
        }
        mean /= nf;
        let mut var = mom2 / nf - mean * mean;
        if var <= 0.0 || !var.is_finite() {
            var = 0.0;
        }
        col.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
        channels[out_i].mean = mean;
        channels[out_i].var = var;
        channels[out_i].p5 = quantile(&col, 0.05);
        channels[out_i].p25 = quantile(&col, 0.25);
        channels[out_i].p50 = quantile(&col, 0.50);
        channels[out_i].p75 = quantile(&col, 0.75);
        channels[out_i].p95 = quantile(&col, 0.95);
    }
    for factor in 0..FACTORS {
        let mut vi = [0.0; 3];
        for j in 0..n {
            sobol_point(j as u32 + 1, &mut point);
            let mut mixed = map_factors(&point[..FACTORS], means, stds);
            let b = map_factors(&point[FACTORS..], means, stds);
            mixed[factor] = b[factor];
            let y_ab = model(&mixed);
            for out_i in 0..3 {
                vi[out_i] += y_b[j][out_i] * (y_ab[out_i] - y_a[j][out_i]);
            }
        }
        for out_i in 0..3 {
            channels[out_i].s1[factor] = if channels[out_i].var > 0.0 {
                (vi[out_i] / nf) / channels[out_i].var
            } else {
                0.0
            };
        }
    }
    Study { channels }
}

fn map_factors(u: &[f64], means: &[f64; FACTORS], stds: &[f64; FACTORS]) -> [f64; FACTORS] {
    let mut x = [0.0; FACTORS];
    for i in 0..FACTORS {
        x[i] = if stds[i] == 0.0 {
            means[i]
        } else {
            means[i] + stds[i] * inverse_normal(u[i])
        };
    }
    x
}

fn quantile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let x = p * (sorted.len() - 1) as f64;
    let i = x.floor() as usize;
    let f = x - i as f64;
    if i + 1 >= sorted.len() {
        sorted[sorted.len() - 1]
    } else {
        sorted[i] * (1.0 - f) + sorted[i + 1] * f
    }
}

fn check_qmc(spec: &QmcSpec) -> Result<(), &'static str> {
    if spec.n < QMC_MIN_N {
        return Err("sample count below 16");
    }
    if spec.n > QMC_MAX_N {
        return Err("sample count above 4096");
    }
    if !(spec.v0_ms >= 1.0 && spec.v0_ms <= SPEED_GATE_MS) {
        return Err("above speed gate");
    }
    let means = [
        spec.mass_kg.0,
        spec.headwind_ms.0,
        spec.crosswind_ms.0,
        spec.crr.0,
        spec.grade_rad.0,
        spec.mu.0,
        spec.eta.0,
    ];
    let stds = [
        spec.mass_kg.1,
        spec.headwind_ms.1,
        spec.crosswind_ms.1,
        spec.crr.1,
        spec.grade_rad.1,
        spec.mu.1,
        spec.eta.1,
    ];
    if means.iter().any(|v| !v.is_finite()) || stds.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return Err("non-finite input");
    }
    if !(means[0] >= 400.0 && means[0] <= 6_000.0 && stds[0] <= 500.0) {
        return Err("parameter out of range");
    }
    if !(means[1].abs() <= 40.0 && means[2].abs() <= 40.0 && stds[1] <= 20.0 && stds[2] <= 20.0) {
        return Err("parameter out of range");
    }
    if !(means[3] >= 0.0 && means[3] <= 0.08 && stds[3] <= 0.02) {
        return Err("parameter out of range");
    }
    if !(means[4].abs() <= 0.3 && stds[4] <= 0.05) {
        return Err("parameter out of range");
    }
    if !(means[5] >= 0.05 && means[5] <= 1.6 && stds[5] <= 0.4) {
        return Err("parameter out of range");
    }
    if !(means[6] >= 0.2 && means[6] <= 1.05 && stds[6] <= 0.3) {
        return Err("parameter out of range");
    }
    Ok(())
}

struct Phys {
    m_eff: f64,
    f_adh: f64,
    f_roll: f64,
    f_grade: f64,
    head: f64,
    cross: f64,
    cda: f64,
}

fn stop_energies(case: &StopCase) -> StopEnergies {
    let mass = case.mass_kg.clamp(800.0, 4_000.0);
    let head = case.headwind_ms.clamp(-25.0, 25.0);
    let cross = case.crosswind_ms.clamp(-25.0, 25.0);
    let crr = case.crr.clamp(0.002, 0.03);
    let grade = case.grade_rad.clamp(-0.12, 0.12);
    let mu = case.mu.clamp(0.25, 1.2);
    let eta = case.eta.clamp(0.4, 1.0);
    let cda = case.cda.clamp(0.0, 2.0);
    let cos_t = grade.cos();
    let sin_t = grade.sin();
    let normal = mass * G * cos_t;
    let phys = Phys {
        m_eff: mass * (1.0 + GAMMA),
        f_adh: mu * normal,
        f_roll: crr * normal,
        f_grade: mass * G * sin_t,
        head,
        cross,
        cda,
    };
    let acc = integrate_stop(case.v0_ms.max(0.0), &phys);
    let ke = 0.5 * phys.m_eff * case.v0_ms.max(0.0) * case.v0_ms.max(0.0);
    let residual = ke - acc.aero - acc.roll - acc.grade - acc.friction - eta * acc.regen;
    StopEnergies {
        friction_j: acc.friction,
        distance_m: acc.distance,
        residual_j: residual,
    }
}

struct Accum {
    distance: f64,
    friction: f64,
    regen: f64,
    aero: f64,
    roll: f64,
    grade: f64,
}

fn integrate_stop(v0: f64, phys: &Phys) -> Accum {
    let mut acc = Accum {
        distance: 0.0,
        friction: 0.0,
        regen: 0.0,
        aero: 0.0,
        roll: 0.0,
        grade: 0.0,
    };
    if v0 <= 0.0 || !v0.is_finite() {
        return acc;
    }
    let vc = if phys.f_adh > 1.0 {
        P_REGEN_W / phys.f_adh
    } else {
        v0
    };
    let mut prev = v0;
    for k in 1..=QUAD_N {
        let v = v0 * (1.0 - k as f64 / QUAD_N as f64);
        let crosses = vc > 0.0 && vc < v0 && (prev - vc) * (v - vc) < 0.0;
        if crosses {
            add_segment(prev, vc, phys, &mut acc);
            add_segment(vc, v, phys, &mut acc);
        } else {
            add_segment(prev, v, phys, &mut acc);
        }
        prev = v;
    }
    acc
}

fn add_segment(v_hi: f64, v_lo: f64, phys: &Phys, acc: &mut Accum) {
    if v_hi <= v_lo {
        return;
    }
    let a_hi = phys_decel(phys, v_hi).max(0.05);
    let a_lo = phys_decel(phys, v_lo).max(0.05);
    let dv = v_hi - v_lo;
    acc.distance += 0.5 * (v_hi / a_hi + v_lo / a_lo) * dv;
    let regen_hi = regen_force(phys, v_hi);
    let regen_lo = regen_force(phys, v_lo);
    acc.friction +=
        0.5 * ((phys.f_adh - regen_hi) * v_hi / a_hi + (phys.f_adh - regen_lo) * v_lo / a_lo) * dv;
    acc.regen += 0.5 * (regen_hi * v_hi / a_hi + regen_lo * v_lo / a_lo) * dv;
    acc.aero +=
        0.5 * (aero_force(phys, v_hi) * v_hi / a_hi + aero_force(phys, v_lo) * v_lo / a_lo) * dv;
    acc.roll += 0.5 * phys.f_roll * (v_hi / a_hi + v_lo / a_lo) * dv;
    acc.grade += 0.5 * phys.f_grade * (v_hi / a_hi + v_lo / a_lo) * dv;
}

fn phys_decel(phys: &Phys, v: f64) -> f64 {
    (phys.f_adh + phys.f_roll + phys.f_grade + aero_force(phys, v)) / phys.m_eff
}

fn aero_force(phys: &Phys, v: f64) -> f64 {
    let vx = v + phys.head;
    0.5 * RHO * phys.cda * vx.hypot(phys.cross) * vx
}

fn regen_force(phys: &Phys, v: f64) -> f64 {
    if v <= 1.0e-9 {
        phys.f_adh
    } else {
        phys.f_adh.min(P_REGEN_W / v)
    }
}

#[cfg(test)]
fn champion_spec(n: usize) -> QmcSpec {
    QmcSpec {
        n,
        v0_ms: 22.0,
        mass_kg: (MASS_KG, 25.0),
        headwind_ms: (0.0, 1.5),
        crosswind_ms: (0.0, 1.5),
        crr: (CRR, 0.0006),
        grade_rad: (0.0, 0.003),
        mu: (0.8, 0.04),
        eta: (ETA, 0.02),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale(a: [[f64; 3]; 3], s: f64) -> [[f64; 3]; 3] {
        let mut c = [[0.0; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                c[i][j] = a[i][j] * s;
            }
        }
        c
    }

    fn companion(lambda: f64) -> [[f64; 3]; 3] {
        let l2 = lambda * lambda;
        let l3 = l2 * lambda;
        [
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [-l3, -3.0 * l2, -3.0 * lambda],
        ]
    }

    fn max_abs(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> f64 {
        let mut m = 0.0_f64;
        for i in 0..3 {
            for j in 0..3 {
                m = m.max((a[i][j] - b[i][j]).abs());
            }
        }
        m
    }

    fn det3(m: [[f64; 3]; 3]) -> f64 {
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    fn rmse(a: &[f64], b: &[f64]) -> f64 {
        let n = a.len().min(b.len());
        let mut s = 0.0;
        for i in 0..n {
            let d = a[i] - b[i];
            s += d * d;
        }
        (s / n as f64).sqrt()
    }

    fn expm_series(f: [[f64; 3]; 3], dt: f64) -> [[f64; 3]; 3] {
        let a = scale(f, dt);
        let mut term = eye();
        let mut sum = eye();
        for k in 1..18 {
            term = mul(term, a);
            term = scale(term, 1.0 / f64::from(k));
            sum = add(sum, term);
        }
        sum
    }

    #[test]
    fn phi_matches_the_matrix_exponential() {
        let lambda = 0.7;
        let dt = 0.4;
        let (phi, _) = discrete(lambda, 1.0, dt);
        let series = expm_series(companion(lambda), dt);
        assert!(max_abs(phi, series) < 1.0e-10, "{}", max_abs(phi, series));
        let (small, _) = discrete(1.2, 1.0, 1.0e-3);
        let taylor = add(
            add(eye(), scale(companion(1.2), 1.0e-3)),
            scale(mul(companion(1.2), companion(1.2)), 0.5e-6),
        );
        assert!(max_abs(small, taylor) < 1.0e-8);
        assert!(matern52_discrete(0.0, 1.0, 1.0).is_none());
    }

    #[test]
    fn discrete_lyapunov_holds_across_step_sizes() {
        let lambda = 0.8;
        let sigma2 = 2.5;
        let prior = stationary_x(lambda, sigma2);
        for dt in [1.0e-4, 0.07, 0.09, 0.5, 2.0, 12.0, 100.0] {
            let (phi, q) = discrete(lambda, sigma2, dt);
            let got = add(mul(mul(phi, prior), transpose(phi)), q);
            let err = max_abs(got, prior);
            assert!(err < 1.0e-8, "dt {dt} err {err}");
            assert!((q[0][1] - q[1][0]).abs() < 1.0e-12);
            assert!(q[0][0] >= -1.0e-12);
            let minor = q[0][0] * q[1][1] - q[0][1] * q[1][0];
            assert!(minor >= -1.0e-9, "{minor}");
            assert!(det3(q) >= -1.0e-8, "{}", det3(q));
        }
        let solved = solve3(stationary_u(4.0), [1.0, 0.0, 0.0]).unwrap();
        let back = mat_vec(stationary_u(4.0), solved);
        assert!((back[0] - 1.0).abs() < 1.0e-12);
        assert!(back[1].abs() < 1.0e-12 && back[2].abs() < 1.0e-12);
    }

    #[test]
    fn first_innovation_is_unit_chi_square() {
        let length = 8.0;
        let sigma = 40.0;
        let sm = 0.3;
        let lambda = 5.0_f64.sqrt() / length;
        let y = (sigma * sigma * lambda * lambda / 3.0 + sm * sm).sqrt();
        assert!(y < SPEED_GATE_MS);
        let diag = run_matern(
            &[0.0, 1.0],
            &[y, y],
            MaternConfig {
                length_s: length,
                sigma,
                sigma_meas: sm,
                measure: MaternMeasure::Speed,
            },
        )
        .unwrap();
        let out = &diag.smooth;
        let filtered = y * (1.0 - sm * sm / (y * y));
        assert!((out.nis[0] - 1.0).abs() < 1.0e-9, "{}", out.nis[0]);
        assert!((diag.v_filter[0] - filtered).abs() < 1.0e-8, "{}", diag.v_filter[0]);
        let last = out.v_hat.len() - 1;
        assert!((out.v_hat[last] - diag.v_filter[last]).abs() < 1.0e-9);
    }

    #[test]
    fn position_derivatives_and_variance_order() {
        let n = 73;
        let mut t = Vec::with_capacity(n);
        let mut x = Vec::with_capacity(n);
        let mut v = Vec::with_capacity(n);
        let mut a = Vec::with_capacity(n);
        let w = 0.4;
        for i in 0..n {
            let ti = i as f64 * 0.5;
            t.push(ti);
            x.push(10.0 * (w * ti).sin() + 0.02 * (3.0 * ti).sin());
            v.push(10.0 * w * (w * ti).cos());
            a.push(-10.0 * w * w * (w * ti).sin());
        }
        let diag = run_matern(
            &t,
            &x,
            MaternConfig {
                length_s: 4.0,
                sigma: 30.0,
                sigma_meas: 0.05,
                measure: MaternMeasure::Position,
            },
        )
        .unwrap();
        let sl = 12..n - 12;
        assert!(rmse(&diag.smooth.v_hat[sl.clone()], &v[sl.clone()]) < 0.08);
        assert!(rmse(&diag.smooth.a_hat[sl.clone()], &a[sl]) < 0.25);
        let mid = n / 2;
        assert!(diag.smooth.sigma_v[mid] < 0.7 * diag.smooth.sigma_v[0]);
        assert!((diag.var_v_smooth[n - 1] - diag.var_v_filter[n - 1]).abs() < 1.0e-12);
        for i in 0..n {
            assert!(diag.var_v_smooth[i] >= -1.0e-8, "{}", diag.var_v_smooth[i]);
            assert!(diag.var_a_smooth[i] >= -1.0e-8);
            assert!(
                diag.var_v_smooth[i]
                    <= diag.var_v_filter[i] + 1.0e-7 * (1.0 + diag.var_v_filter[i])
            );
            assert!(diag.smooth.sigma_v[i].is_finite() && diag.smooth.sigma_a[i].is_finite());
        }
    }

    #[test]
    fn irregular_dt_recovers_speed_and_stays_stable() {
        let pattern = [0.25, 1.7, 0.4, 2.6, 0.15, 1.05];
        let mut t = Vec::new();
        let mut cursor = 0.0;
        while cursor <= 36.0 {
            t.push(cursor);
            cursor += pattern[t.len() % pattern.len()];
        }
        let omega = std::f64::consts::TAU / 16.0;
        let mut z = Vec::with_capacity(t.len());
        let mut truth = Vec::with_capacity(t.len());
        for (i, &ti) in t.iter().enumerate() {
            let v = 12.0 + 1.8 * (omega * ti).sin();
            truth.push(v);
            z.push(v + 0.08 * (i as f64 * 1.3).sin());
        }
        assert!(z.iter().all(|v| v.abs() < SPEED_GATE_MS));
        let diag = run_matern(
            &t,
            &z,
            MaternConfig {
                length_s: 5.0,
                sigma: 80.0,
                sigma_meas: 0.15,
                measure: MaternMeasure::Speed,
            },
        )
        .unwrap();
        assert!(
            rmse(&diag.smooth.v_hat, &truth) < 0.15,
            "{}",
            rmse(&diag.smooth.v_hat, &truth)
        );
        for i in 0..t.len() {
            assert!(diag.var_v_smooth[i] >= -1.0e-8);
            assert!(diag.var_a_smooth[i] >= -1.0e-8);
            assert!(diag.var_v_smooth[i] <= diag.var_v_filter[i] + 1.0e-6);
            assert!(diag.var_a_smooth[i] <= diag.var_a_filter[i] + 1.0e-6 * (1.0 + diag.var_a_filter[i].abs()));
            assert!(diag.smooth.v_hat[i].is_finite() && diag.smooth.a_hat[i].is_finite());
        }
        let mid = t.len() / 2;
        assert!(diag.smooth.a_hat[mid].abs() < 1.5);
    }

    #[test]
    fn braking_impulse_exceeds_quantization_jitter() {
        let mut t = Vec::new();
        let mut z = Vec::new();
        let mut truth = Vec::new();
        for i in 0..16 {
            let ti = i as f64;
            let v = if ti < 5.0 {
                18.27
            } else if ti < 8.0 {
                18.27 - 3.1 * (ti - 5.0)
            } else {
                8.97
            };
            t.push(ti);
            truth.push(v);
            let dither = 0.18 * (i as f64 * 2.2).sin();
            z.push(((v + dither) / 0.5).round() * 0.5);
        }
        let out = matern_smooth(
            &t,
            &z,
            MaternConfig {
                length_s: 10.0,
                sigma: 160.0,
                sigma_meas: 0.35,
                measure: MaternMeasure::Speed,
            },
        )
        .unwrap();
        assert!(
            out.a_hat[6] < -2.8 && out.a_hat[7] < -2.8,
            "{:?}",
            &out.a_hat[5..9]
        );
        assert!(
            out.a_hat[11].abs() < 0.15 && out.a_hat[12].abs() < 0.15 && out.a_hat[13].abs() < 0.15
        );
        let chatter = out.a_hat[..5].iter().map(|a| a.abs()).fold(0.0, f64::max);
        assert!(chatter < 1.4, "{chatter}");
        assert!(out.a_hat[6].min(out.a_hat[7]) < chatter - 1.5);
        assert_eq!(out.nis_exceedances, 0);
        assert!(rmse(&out.v_hat, &truth) < 0.25);
        let mut imin = 0;
        for (i, a) in out.a_hat.iter().enumerate() {
            if *a < out.a_hat[imin] {
                imin = i;
            }
        }
        assert!((6..=8).contains(&imin), "{imin}");
    }

    #[test]
    fn single_sample_glitch_spikes_nis_and_is_rejected() {
        let t: Vec<f64> = (0..24).map(|i| i as f64).collect();
        let mut z = vec![14.0; 24];
        z[12] = 20.0;
        let out = matern_smooth(
            &t,
            &z,
            MaternConfig {
                length_s: 20.0,
                sigma: 12.0,
                sigma_meas: 0.35,
                measure: MaternMeasure::Speed,
            },
        )
        .unwrap();
        let peak = out.nis.iter().cloned().fold(0.0_f64, f64::max);
        assert!((out.nis[12] - peak).abs() < 1.0e-12);
        assert!(out.nis[12] > 100.0, "{}", out.nis[12]);
        assert!((out.v_hat[12] - 14.0).abs() < 1.5, "{}", out.v_hat[12]);
        assert!((out.v_hat[12] - 20.0).abs() > 4.0);
        assert!((out.v_hat[4] - 14.0).abs() < 0.5, "{}", out.v_hat[4]);
        assert!(out.nis_exceedances >= 1);
    }

    #[test]
    fn speed_gate_and_time_order_are_enforced() {
        let cfg = MaternConfig {
            length_s: 5.0,
            sigma: 40.0,
            sigma_meas: 0.2,
            measure: MaternMeasure::Speed,
        };
        assert_eq!(
            matern_smooth(&[0.0, 1.0], &[10.0, 41.0], cfg).unwrap_err(),
            "above speed gate"
        );
        assert_eq!(
            matern_smooth(&[0.0, 0.0], &[10.0, 10.0], cfg).unwrap_err(),
            "times must increase"
        );
        assert_eq!(
            matern_smooth(&[1.0, 0.0], &[10.0, 10.0], cfg).unwrap_err(),
            "times must increase"
        );
        let pos = MaternConfig {
            measure: MaternMeasure::Position,
            ..cfg
        };
        assert_eq!(
            matern_smooth(&[0.0, 1.0], &[0.0, 50.0], pos).unwrap_err(),
            "above speed gate"
        );
        assert!(matern_smooth(&[0.0, 1.0], &[39.0, 38.0], cfg).is_ok());
    }

    #[test]
    fn inverse_normals_match_published_quantiles() {
        assert!(inverse_normal(0.5).abs() < 1.0e-15);
        assert!((inverse_normal(0.975) - 1.95996398454).abs() < 1.0e-8);
        assert!((inverse_normal(0.025) + 1.95996398454).abs() < 1.0e-8);
        assert!((inverse_normal(0.84134474607) - 1.0).abs() < 1.0e-6);
        for k in 1..20 {
            let u = k as f64 / 20.0;
            assert!((inverse_normal(u) + inverse_normal(1.0 - u)).abs() < 1.0e-12);
            assert!(inverse_normal(u) < inverse_normal(u + 0.02));
        }
        assert!((inverse_normal_moro(0.975) - 1.95996398454).abs() < 5.0e-6);
        assert!((inverse_normal(0.99) - inverse_normal_moro(0.99)).abs() < 2.0e-6);
    }

    #[test]
    fn sobol_matches_the_gray_code_sequence() {
        let d1 = [0.5, 0.75, 0.25, 0.375, 0.875, 0.625, 0.125, 0.1875];
        let d2 = [0.5, 0.25, 0.75, 0.375, 0.875, 0.125, 0.625, 0.3125];
        for i in 0..d1.len() {
            let p1 = sobol_unit(i as u32 + 1, 0).unwrap();
            let p2 = sobol_unit(i as u32 + 1, 1).unwrap();
            assert!((p1 - d1[i]).abs() < 1.0e-15, "{i} {p1}");
            assert!((p2 - d2[i]).abs() < 1.0e-15, "{i} {p2}");
        }
        assert!((sobol_unit(4, 2).unwrap() - 0.625).abs() < 1.0e-15);
        assert!(sobol_unit(0, 0).is_none());
        assert!(sobol_unit(1, SOBOL_DIMS).is_none());
    }

    #[test]
    fn sobol_indices_match_the_linear_gaussian() {
        let n = 1024;
        let means = [0.0; 7];
        let mut stds = [0.0; 7];
        stds[0] = 1.0;
        stds[1] = 1.0;
        stds[2] = 1.0;
        let study = sobol_study(n, &means, &stds, |x| {
            let y = x[0] + 2.0 * x[1] + 3.0 * x[2];
            [y, y, y]
        });
        let expect = [1.0 / 14.0, 4.0 / 14.0, 9.0 / 14.0];
        for i in 0..3 {
            assert!(
                (study.channels[0].s1[i] - expect[i]).abs() < 0.02,
                "{:?}",
                study.channels[0].s1
            );
        }
        for s in study.channels[0].s1.iter().skip(3) {
            assert!(s.abs() < 1.0e-12);
        }
        let sum: f64 = study.channels[0].s1.iter().sum();
        assert!((sum - 1.0).abs() < 0.03, "{sum}");
        assert!((study.channels[0].var - 14.0).abs() < 0.5);
        assert!(study.channels[0].p50.abs() < 0.05);
    }

    #[test]
    fn sobol_normal_quantiles_converge() {
        let n = 1024;
        let means = [0.0; 7];
        let mut stds = [0.0; 7];
        stds[0] = 1.0;
        let study = sobol_study(n, &means, &stds, |x| [x[0], x[0], x[0]]);
        let c = study.channels[0];
        assert!(c.p5 <= c.p25 && c.p25 <= c.p50 && c.p50 <= c.p75 && c.p75 <= c.p95);
        assert!(c.p50.abs() < 0.02, "{}", c.p50);
        assert!((c.p95 - 1.64485362695).abs() < 0.03, "{}", c.p95);
        assert!((c.p5 + 1.64485362695).abs() < 0.03, "{}", c.p5);
        assert!((c.s1[0] - 1.0).abs() < 0.02);
    }

    fn analytic_stop(
        v0: f64,
        mass: f64,
        crr: f64,
        theta: f64,
        mu: f64,
        eta: f64,
    ) -> (f64, f64, f64) {
        let m_eff = mass * (1.0 + GAMMA);
        let cos_t = theta.cos();
        let sin_t = theta.sin();
        let normal = mass * G * cos_t;
        let f_adh = mu * normal;
        let f_roll = crr * normal;
        let f_grade = mass * G * sin_t;
        let a = (f_adh + f_roll + f_grade) / m_eff;
        let dist = v0 * v0 / (2.0 * a);
        let vc = P_REGEN_W / f_adh;
        let e_regen = if v0 <= vc {
            f_adh * dist
        } else {
            P_REGEN_W * (v0 - 0.5 * vc) / a
        };
        let e_fric = f_adh * dist - e_regen;
        (dist, e_fric, e_regen * (1.0 - eta))
    }

    #[test]
    fn stop_matches_the_closed_form_without_aero() {
        let case = StopCase {
            v0_ms: 20.0,
            mass_kg: 1_800.0,
            headwind_ms: 0.0,
            crosswind_ms: 0.0,
            crr: 0.01,
            grade_rad: 0.01,
            mu: 0.75,
            eta: 0.85,
            cda: 0.0,
        };
        let got = stop_energies(&case);
        let (dist, fric, resid) = analytic_stop(20.0, 1_800.0, 0.01, 0.01, 0.75, 0.85);
        assert!(
            (got.distance_m - dist).abs() / dist < 1.0e-8,
            "{} vs {dist}",
            got.distance_m
        );
        assert!((got.friction_j - fric).abs() / fric.max(1.0) < 1.0e-8);
        assert!(
            (got.residual_j - resid).abs() / resid.max(1.0) < 1.0e-6,
            "{} vs {resid}",
            got.residual_j
        );
        let covered = StopCase {
            v0_ms: 3.0,
            mu: 0.9,
            eta: 0.7,
            ..case
        };
        let slow = stop_energies(&covered);
        let (d2, f2, r2) = analytic_stop(3.0, 1_800.0, 0.01, 0.01, 0.9, 0.7);
        assert!(f2.abs() < 1.0e-6);
        assert!(slow.friction_j.abs() < 1.0e-4, "{}", slow.friction_j);
        assert!((slow.distance_m - d2).abs() / d2 < 1.0e-8);
        assert!((slow.residual_j - r2).abs() / r2 < 1.0e-6);
    }

    #[test]
    fn wind_grade_mass_and_adhesion_move_the_stop() {
        let base = StopCase {
            v0_ms: 22.0,
            mass_kg: MASS_KG,
            headwind_ms: 0.0,
            crosswind_ms: 0.0,
            crr: CRR,
            grade_rad: 0.0,
            mu: 0.8,
            eta: ETA,
            cda: CDA,
        };
        let base_e = stop_energies(&base);
        let head = stop_energies(&StopCase {
            headwind_ms: 6.0,
            ..base
        });
        let tail = stop_energies(&StopCase {
            headwind_ms: -6.0,
            ..base
        });
        assert!(head.distance_m < base_e.distance_m && base_e.distance_m < tail.distance_m);
        let cross = stop_energies(&StopCase {
            crosswind_ms: 12.0,
            ..base
        });
        assert!(cross.distance_m < base_e.distance_m);
        let up = stop_energies(&StopCase {
            grade_rad: 0.04,
            ..base
        });
        let down = stop_energies(&StopCase {
            grade_rad: -0.04,
            ..base
        });
        assert!(up.distance_m < base_e.distance_m && base_e.distance_m < down.distance_m);
        let slick = stop_energies(&StopCase { mu: 0.55, ..base });
        let sticky = stop_energies(&StopCase { mu: 1.05, ..base });
        assert!(sticky.distance_m < base_e.distance_m && base_e.distance_m < slick.distance_m);
        let light = stop_energies(&StopCase {
            mass_kg: 1_600.0,
            ..base
        });
        let heavy = stop_energies(&StopCase {
            mass_kg: 2_400.0,
            ..base
        });
        assert!(light.distance_m < heavy.distance_m);
        let low_crr = stop_energies(&StopCase { crr: 0.004, ..base });
        let high_crr = stop_energies(&StopCase { crr: 0.02, ..base });
        assert!(high_crr.distance_m < low_crr.distance_m);
        let lossy = stop_energies(&StopCase { eta: 0.7, ..base });
        let ideal = stop_energies(&StopCase { eta: 1.0, ..base });
        assert!((lossy.distance_m - ideal.distance_m).abs() < 1.0e-9);
        assert!(lossy.residual_j > ideal.residual_j + 1_000.0);
        assert!(ideal.residual_j.abs() < lossy.residual_j.abs() * 0.05 + 50.0);
    }

    #[test]
    fn mu_and_eta_sobol_indices_attribute_variance() {
        let mut spec = champion_spec(512);
        spec.mass_kg.1 = 0.0;
        spec.headwind_ms.1 = 0.0;
        spec.crosswind_ms.1 = 0.0;
        spec.crr.1 = 0.0;
        spec.grade_rad.1 = 0.0;
        spec.eta.1 = 0.0;
        spec.mu.1 = 0.04;
        let mu_only = qmc_propagate(&spec).unwrap();
        assert!(
            mu_only.stopping_distance_m.s1[5] > 0.92,
            "{:?}",
            mu_only.stopping_distance_m.s1
        );
        for (i, s) in mu_only.stopping_distance_m.s1.iter().enumerate() {
            if i != 5 {
                assert!(s.abs() < 0.05, "{i} {s}");
            }
        }
        assert!(mu_only.stopping_distance_m.p5 <= mu_only.stopping_distance_m.p50);
        assert!(mu_only.stopping_distance_m.p50 <= mu_only.stopping_distance_m.p95);
        spec.mu.1 = 0.0;
        spec.eta.1 = 0.03;
        let eta_only = qmc_propagate(&spec).unwrap();
        assert!(
            eta_only.stopping_distance_m.var < 1.0e-6,
            "{}",
            eta_only.stopping_distance_m.var
        );
        assert!(
            eta_only.friction_brake_j.var < 1.0,
            "{}",
            eta_only.friction_brake_j.var
        );
        assert!(
            eta_only.power_balance_residual_j.s1[6] > 0.92,
            "{:?}",
            eta_only.power_balance_residual_j.s1
        );
        assert!(eta_only.power_balance_residual_j.var > 1.0);
    }

    #[test]
    fn sample_cap_runs_and_orders_percentiles() {
        let report = qmc_propagate(&champion_spec(QMC_MAX_N)).unwrap();
        assert_eq!(report.n, QMC_MAX_N);
        for channel in [
            report.friction_brake_j,
            report.stopping_distance_m,
            report.power_balance_residual_j,
        ] {
            assert!(channel.p5 <= channel.p25 && channel.p25 <= channel.p50);
            assert!(channel.p50 <= channel.p75 && channel.p75 <= channel.p95);
            assert!(channel.var >= 0.0 && channel.mean.is_finite());
            assert!(channel.s1.iter().all(|s| s.is_finite()));
        }
        assert!(report.stopping_distance_m.p50 > 10.0 && report.stopping_distance_m.p50 < 80.0);
        let again = qmc_propagate(&champion_spec(256)).unwrap();
        let once = qmc_propagate(&champion_spec(256)).unwrap();
        assert_eq!(
            once.stopping_distance_m.p50.to_bits(),
            again.stopping_distance_m.p50.to_bits()
        );
        assert_eq!(
            once.friction_brake_j.s1[0].to_bits(),
            again.friction_brake_j.s1[0].to_bits()
        );
        let mut low = champion_spec(8);
        low.n = 8;
        assert_eq!(qmc_propagate(&low).unwrap_err(), "sample count below 16");
        let mut high = champion_spec(16);
        high.n = QMC_MAX_N + 1;
        assert_eq!(qmc_propagate(&high).unwrap_err(), "sample count above 4096");
        high.v0_ms = 41.0;
        high.n = 32;
        assert_eq!(qmc_propagate(&high).unwrap_err(), "above speed gate");
    }

    #[test]
    fn json_entrypoint_is_deterministic_and_refuses_personal_data() {
        let raw = r#"{"smooth":{"t_s":[0,1,2,3,4],"speed_ms":[12.0,12.2,11.5,10.0,10.1],"length_s":6.0,"sigma":80.0,"sigma_meas":0.25},"qmc":{"n":64,"v0_ms":20.0,"mass_kg":[1992.0,20.0],"headwind_ms":[0.0,1.0],"crosswind_ms":[0.0,1.0],"crr":[0.0095,0.0004],"grade_rad":[0.0,0.002],"mu":[0.8,0.03],"eta":[0.9,0.02]}}"#;
        let a = solve_uncertainty_json(raw);
        let b = solve_uncertainty_json(raw);
        assert_eq!(a, b);
        let v: Value = serde_json::from_str(&a).unwrap();
        assert_eq!(v["ok"].as_bool(), Some(true));
        assert_eq!(v["smooth"]["v_hat"].as_array().unwrap().len(), 5);
        assert_eq!(v["smooth"]["a_hat"].as_array().unwrap().len(), 5);
        assert_eq!(v["smooth"]["sigma_v"].as_array().unwrap().len(), 5);
        assert!(v["smooth"]["nis_mean"].as_f64().unwrap().is_finite());
        assert_eq!(v["qmc"]["n"].as_u64(), Some(64));
        assert_eq!(v["qmc"]["dimensions"].as_array().unwrap().len(), 7);
        assert!(v["qmc"]["stopping_distance_m"]["p50"].as_f64().unwrap() > 0.0);
        assert!(
            v["qmc"]["friction_brake_j"]["p5"].as_f64().unwrap()
                <= v["qmc"]["friction_brake_j"]["p95"].as_f64().unwrap()
        );
        let fast = r#"{"smooth":{"t_s":[0,1],"speed_ms":[10,55],"length_s":5,"sigma":40,"sigma_meas":0.2}}"#;
        let refused: Value = serde_json::from_str(&solve_uncertainty_json(fast)).unwrap();
        assert_eq!(refused["error"].as_str(), Some("above speed gate"));
        let personal = r#"{"smooth":{"t_s":[0,1],"speed_ms":[10,11],"length_s":5,"sigma":40,"sigma_meas":0.2},"vin":"nope"}"#;
        let blocked: Value = serde_json::from_str(&solve_uncertainty_json(personal)).unwrap();
        assert_eq!(blocked["error"].as_str(), Some("personal fields refused"));
        let located = r#"{"qmc":{"n":32,"v0_ms":18,"mass_kg":[1992,10],"headwind_ms":[0,1],"crosswind_ms":[0,1],"crr":[0.0095,0.0002],"grade_rad":[0,0.001],"mu":[0.8,0.02],"eta":[0.9,0.01]},"lat":1.0}"#;
        let geo: Value = serde_json::from_str(&solve_uncertainty_json(located)).unwrap();
        assert_eq!(geo["error"].as_str(), Some("personal fields refused"));
        assert!(solve_uncertainty_json("[]").contains("unreadable request"));
        assert!(!a.contains("vin"));
        assert!(!a.to_ascii_lowercase().contains("latitude"));
    }
}
