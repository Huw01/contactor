use crate::brake::{self, Ap, Obs};
use crate::const_set::{
    BRAKE_SIGMA_J, EARTH_R_M, ETA, FIELDS, FRAME_STRIDE, GLO30_SIGMA_PRIOR, K_DASH, RATE_CENTS_PER_KJ, SIG_AUX_W, SIG_TAU_W, SIGMA_TOTAL_PRIOR,
    SPEED_GATE_MS,
};
use crate::grade::rts_grade;
use crate::ode::{self, Vehicle};
use crate::privacy::{self, LocalMeters};
use crate::thermal::{self, Pack};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub struct Replay {
    pub frames: Vec<f32>,
    pub summary: String,
}

#[derive(Clone)]
struct Sample {
    t: f64,
    v_dash: f64,
    p_wheel: f64,
    brake: bool,
    accel: bool,
    ap: Ap,
    z: f64,
    grade_pct: f64,
    glo30_sigma: f64,
    sigma_total: f64,
    current_a: Option<f64>,
    east: f64,
    north: f64,
    lat: Option<f64>,
    lon: Option<f64>,
}

pub fn replay_json(text: &str) -> Replay {
    let value = match serde_json::from_str::<Value>(text) {
        Ok(v) => v,
        Err(_) => return fail("unreadable telemetry"),
    };
    if refuse_personal(&value) {
        return fail("personal fields refused");
    }
    let Some(arr) = value.get("samples").and_then(Value::as_array) else {
        return fail("unreadable telemetry");
    };
    if arr.is_empty() || arr.len() > 20_000 {
        return fail("unreadable telemetry");
    }
    let mut samples = Vec::with_capacity(arr.len());
    for item in arr {
        match parse_sample(item) {
            Some(s) => samples.push(s),
            None => return fail("unreadable telemetry"),
        }
    }
    if samples.iter().any(|s| (s.v_dash / K_DASH).abs() > SPEED_GATE_MS) {
        return fail("above speed gate");
    }
    if !anchor(&mut samples) {
        return fail("unreadable telemetry");
    }
    let local: Vec<LocalMeters> = samples.iter().map(|s| LocalMeters { east_m: s.east, north_m: s.north }).collect();
    let kept_xy = privacy::strip_local(&local);
    if kept_xy.is_empty() {
        return Replay {
            frames: Vec::new(),
            summary: json!({
                "ok": true,
                "n_in": samples.len(),
                "n_out": 0,
                "kept_m": 0.0,
                "friction_j": 0.0,
                "regen_j": 0.0,
                "peak_v_ms": 0.0,
                "stride": FRAME_STRIDE,
                "fields": FIELDS,
            })
            .to_string(),
        };
    }
    let idx = keep_index(&local);
    let mut kept: Vec<Sample> = idx.into_iter().map(|i| samples[i].clone()).collect();
    for (s, p) in kept.iter_mut().zip(&kept_xy) {
        s.east = p.east_m;
        s.north = p.north_m;
    }
    build(&kept)
}

fn fail(error: &str) -> Replay {
    Replay { frames: Vec::new(), summary: json!({"ok": false, "error": error}).to_string() }
}

fn refuse_personal(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            m.keys().any(|k| matches!(k.as_str(), "vin" | "home" | "email" | "phone" | "address" | "name"))
                || m.values().any(refuse_personal)
        }
        Value::Array(a) => a.iter().any(refuse_personal),
        _ => false,
    }
}

fn parse_sample(v: &Value) -> Option<Sample> {
    let t = finite(v, "t_s")?;
    let v_dash = finite(v, "v_dash_ms")?;
    let p_wheel = finite(v, "p_wheel_w")?;
    let z = opt_finite(v, "z_m").unwrap_or(0.0);
    let grade_pct = opt_finite(v, "grade_pct").unwrap_or(0.0);
    let glo30_sigma = opt_finite(v, "grade_glo30_sigma").unwrap_or(GLO30_SIGMA_PRIOR);
    let sigma_total = opt_finite(v, "sigma_total_ms2").unwrap_or(SIGMA_TOTAL_PRIOR);
    let current_a = opt_finite(v, "current_a");
    let (east, north, lat, lon) = if v.get("x_m").is_some() || v.get("y_m").is_some() {
        (finite(v, "x_m")?, finite(v, "y_m")?, None, None)
    } else {
        (0.0, 0.0, Some(finite(v, "lat")?), Some(finite(v, "lon")?))
    };
    let ap = match v.get("ap").and_then(Value::as_str).unwrap_or("off") {
        "on" => Ap::On,
        "unknown" => Ap::Unknown,
        _ => Ap::Off,
    };
    Some(Sample {
        t,
        v_dash,
        p_wheel,
        brake: flag(v, "brake"),
        accel: flag(v, "accel"),
        ap,
        z,
        grade_pct,
        glo30_sigma,
        sigma_total,
        current_a,
        east,
        north,
        lat,
        lon,
    })
}

fn anchor(samples: &mut [Sample]) -> bool {
    let degrees = samples.iter().filter(|s| s.lat.is_some()).count();
    if degrees == 0 {
        return true;
    }
    if degrees != samples.len() {
        return false;
    }
    let lat0 = samples[0].lat.unwrap_or(0.0);
    let lon0 = samples[0].lon.unwrap_or(0.0);
    for s in samples.iter_mut() {
        let lat = s.lat.unwrap_or(lat0);
        let lon = s.lon.unwrap_or(lon0);
        let north = (lat - lat0).to_radians() * EARTH_R_M;
        let east = (lon - lon0).to_radians() * EARTH_R_M * lat0.to_radians().cos();
        s.east = east;
        s.north = north;
        s.lat = None;
        s.lon = None;
    }
    true
}

fn finite(v: &Value, key: &str) -> Option<f64> {
    let n = v.get(key)?.as_f64()?;
    n.is_finite().then_some(n)
}

fn opt_finite(v: &Value, key: &str) -> Option<f64> {
    match v.get(key) {
        None | Some(Value::Null) => None,
        Some(other) => other.as_f64().filter(|n| n.is_finite()),
    }
}

fn flag(v: &Value, key: &str) -> bool {
    match v.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        _ => false,
    }
}

fn keep_index(local: &[LocalMeters]) -> Vec<usize> {
    let mut s = vec![0.0];
    for i in 1..local.len() {
        let de = local[i].east_m - local[i - 1].east_m;
        let dn = local[i].north_m - local[i - 1].north_m;
        s.push(s[i - 1] + de.hypot(dn));
    }
    let total = s[s.len() - 1];
    let mut idx = Vec::new();
    for (i, _) in local.iter().enumerate() {
        if s[i] + 1e-6 >= crate::const_set::STRIP_M && s[i] <= total - crate::const_set::STRIP_M + 1e-6 {
            idx.push(i);
        }
    }
    idx
}

fn build(samples: &[Sample]) -> Replay {
    let n = samples.len();
    let veh = Vehicle::champion();
    let pack = Pack::champion();
    let s_dist = cum_s(samples);
    let z: Vec<f64> = samples.iter().map(|s| s.z).collect();
    let grade_pct: Vec<f64> = samples.iter().map(|s| s.grade_pct).collect();
    let smooth = rts_grade(&s_dist, &z, &grade_pct);
    let mut up = vec![0.0; n];
    for i in 1..n {
        let ds = s_dist[i] - s_dist[i - 1];
        up[i] = up[i - 1] + smooth.sin_theta[i] * ds;
    }
    let east: Vec<f64> = samples.iter().map(|s| s.east).collect();
    let north: Vec<f64> = samples.iter().map(|s| s.north).collect();
    let mut frames = Vec::with_capacity((n - 1) * FRAME_STRIDE);
    let mut tf = 20.0;
    let mut ts = 20.0;
    let mut ghost_s = 0.0;
    let mut friction = 0.0;
    let mut regen = 0.0;
    let mut peak = 0.0_f64;
    let mut counts = [0_u32; 6];
    for i in 1..n {
        let dt = samples[i].t - samples[i - 1].t;
        if dt <= 0.0 {
            return fail("unreadable telemetry");
        }
        let v0 = samples[i - 1].v_dash / veh.k_dash;
        let v1_meas = samples[i].v_dash / veh.k_dash;
        peak = peak.max(v0.abs()).max(v1_meas.abs());
        let sin_g = 0.5 * (smooth.sin_theta[i - 1] + smooth.sin_theta[i]);
        let sd = 0.5 * (smooth.sd[i - 1] + smooth.sd[i]);
        let pwr = 0.5 * (samples[i - 1].p_wheel + samples[i].p_wheel);
        let v1_pred = ode::rk4(&veh, ode::DriveStep { v0, dt, p_wheel: pwr, v_wind: 0.0, sin_theta: sin_g, f_brake: 0.0, shift_w: 0.0 }).max(0.0);
        let a_pred = ode::dash_accel(samples[i - 1].v_dash, v1_pred, dt, veh.k_dash);
        let a_plus = ode::dash_accel(
            samples[i - 1].v_dash,
            ode::rk4(&veh, ode::DriveStep { v0, dt, p_wheel: pwr, v_wind: 0.0, sin_theta: sin_g, f_brake: 0.0, shift_w: SIG_TAU_W }),
            dt,
            veh.k_dash,
        );
        let a_minus = ode::dash_accel(
            samples[i - 1].v_dash,
            ode::rk4(&veh, ode::DriveStep { v0, dt, p_wheel: pwr, v_wind: 0.0, sin_theta: sin_g, f_brake: 0.0, shift_w: -SIG_TAU_W }),
            dt,
            veh.k_dash,
        );
        let s_lat = ode::lateral_sigma(a_plus, a_minus);
        let v_mid_pred = 0.5 * (v0 + v1_pred);
        let glo = 0.5 * (samples[i - 1].glo30_sigma + samples[i].glo30_sigma);
        let sigma_total = 0.5 * (samples[i - 1].sigma_total + samples[i].sigma_total);
        let sig = ode::sigma_ms2(
            &veh,
            &ode::SigmaIn {
                sigma_total,
                glo30_sigma: glo,
                rts_sd: sd,
                s_lat,
                sig_aux_w: SIG_AUX_W,
                v_mid: v_mid_pred,
                swap: true,
            },
        );
        let v_mid = 0.5 * (v0 + v1_meas).max(0.0);
        let ke = 0.5 * veh.mass_eff() * (v0 * v0 - v1_meas * v1_meas);
        let trac = pwr.max(0.0) * dt;
        let regen_j = (-pwr).max(0.0) * dt;
        let aero_j = ode::f_aero(&veh, v_mid) * v_mid * dt;
        let roll_j = ode::f_roll(&veh) * v_mid * dt;
        let grade_j = ode::f_grade(&veh, sin_g) * v_mid * dt;
        let obs = Obs {
            brake: samples[i].brake,
            accel: samples[i].accel,
            ap: samples[i].ap,
            ke_j: ke,
            regen_j,
            aero_j,
            roll_j,
            grade_j,
            trac_j: trac,
        };
        let booked = brake::books(&obs, BRAKE_SIGMA_J, RATE_CENTS_PER_KJ);
        friction += booked.friction_j;
        regen += regen_j;
        counts[booked.class as usize] += 1;
        let mut heat = (1.0 - ETA) * pwr.abs();
        if let Some(amps) = samples[i].current_a {
            heat = amps * amps * (thermal::r_int_milliohm(tf) / 1_000.0);
        }
        (tf, ts) = pack.step(tf, ts, heat, dt);
        ghost_s += 0.5 * (v0 + v1_pred) * dt;
        let (ge, gn, gu) = sample_poly(&east, &north, &up, &s_dist, ghost_s);
        let de = samples[i].east - samples[i - 1].east;
        let dn = samples[i].north - samples[i - 1].north;
        let yaw = if de * de + dn * dn < 1e-8 { 0.0 } else { de.atan2(dn) };
        let a_meas = (samples[i].v_dash - samples[i - 1].v_dash) / dt;
        let f_brake = if v_mid * dt > 1.0 { booked.friction_j / (v_mid * dt) } else { 0.0 };
        let row = [
            samples[i].t,
            s_dist[i],
            v1_meas,
            v1_pred,
            samples[i].east,
            samples[i].north,
            yaw,
            up[i],
            sin_g,
            ode::f_aero(&veh, v_mid),
            ode::f_roll(&veh),
            ode::f_grade(&veh, sin_g),
            f_brake,
            if v_mid > 0.0 { pwr / v_mid.max(1.0) } else { 0.0 },
            a_meas - a_pred,
            pwr,
            regen_j,
            booked.friction_j,
            ke,
            sig,
            tf,
            ts,
            f64::from(booked.class as u8),
            ge,
            gn,
            gu,
        ];
        debug_assert_eq!(row.len(), FRAME_STRIDE);
        frames.extend(row.into_iter().map(|x| x as f32));
    }
    let kept_m = s_dist.last().copied().unwrap_or(0.0);
    let summary = json!({
        "ok": true,
        "n_in": n,
        "n_out": n.saturating_sub(1),
        "kept_m": round_to(kept_m, 1000.0),
        "friction_j": round_to(friction, 10.0),
        "regen_j": round_to(regen, 10.0),
        "peak_v_ms": round_to(peak, 1000.0),
        "class_counts": counts,
        "stride": FRAME_STRIDE,
        "fields": FIELDS,
    })
    .to_string();
    Replay { frames, summary }
}

fn round_to(v: f64, scale: f64) -> f64 {
    (v * scale).round() / scale
}

fn cum_s(samples: &[Sample]) -> Vec<f64> {
    let mut s = Vec::with_capacity(samples.len());
    s.push(0.0);
    for i in 1..samples.len() {
        let de = samples[i].east - samples[i - 1].east;
        let dn = samples[i].north - samples[i - 1].north;
        s.push(s[i - 1] + de.hypot(dn));
    }
    s
}

fn sample_poly(east: &[f64], north: &[f64], up: &[f64], s: &[f64], dist: f64) -> (f64, f64, f64) {
    if dist <= 0.0 {
        return (east[0], north[0], up[0]);
    }
    let total = s[s.len() - 1];
    if dist >= total {
        let i = east.len() - 1;
        return (east[i], north[i], up[i]);
    }
    let mut i = 1;
    while i < s.len() && s[i] < dist {
        i += 1;
    }
    let u = if s[i] > s[i - 1] { (dist - s[i - 1]) / (s[i] - s[i - 1]) } else { 0.0 };
    (
        east[i - 1] + u * (east[i] - east[i - 1]),
        north[i - 1] + u * (north[i] - north[i - 1]),
        up[i - 1] + u * (up[i] - up[i - 1]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_track_and_personal_fields_and_speed_gate() {
        let short = replay_json(r#"{"samples":[{"t_s":0,"v_dash_ms":10,"p_wheel_w":1,"x_m":0,"y_m":0},{"t_s":1,"v_dash_ms":10,"p_wheel_w":1,"x_m":0,"y_m":10}]}"#);
        let v: Value = serde_json::from_str(&short.summary).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["n_out"], 0);
        assert!(short.frames.is_empty());
        let personal = replay_json(r#"{"vin":"nope","samples":[]}"#);
        assert!(personal.summary.contains("personal fields refused"));
        assert!(!personal.summary.contains("nope"));
        let fast = r#"{"samples":[{"t_s":0,"v_dash_ms":50,"p_wheel_w":0,"x_m":0,"y_m":0},{"t_s":1,"v_dash_ms":50,"p_wheel_w":0,"x_m":0,"y_m":20}]}"#.to_string();
        let gated = replay_json(&fast);
        assert!(gated.summary.contains("above speed gate"));
        assert!(!gated.summary.contains("50"));
    }

    #[test]
    fn degrees_are_stripped_from_the_summary() {
        let mut samples = Vec::new();
        for i in 0..130 {
            let lat = 10.0 + i as f64 * (20.0 / 111_320.0);
            samples.push(json!({
                "t_s": i,
                "v_dash_ms": 15.0,
                "p_wheel_w": 4000.0,
                "brake": false,
                "accel": true,
                "ap": "off",
                "z_m": 0.0,
                "grade_pct": 0.0,
                "lat": lat,
                "lon": 20.0
            }));
        }
        let text = json!({"samples": samples}).to_string();
        assert!(text.contains("20.0"));
        let out = replay_json(&text);
        assert!(!out.summary.contains("\"lat\""));
        assert!(!out.summary.contains("\"lon\""));
        let v: Value = serde_json::from_str(&out.summary).unwrap();
        assert_eq!(v["ok"], true);
        assert!(v["n_out"].as_u64().unwrap() > 10);
        assert!(!out.summary.contains("10.0"));
    }
}
