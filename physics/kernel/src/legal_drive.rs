use crate::const_set::{ETA, K_DASH};
use crate::ode::{self, DriveStep, Vehicle};
use serde_json::{json, Value};

const PEAK_KMH: f64 = 94.0;
const DT: f64 = 1.0;
const PACK_KWH: f64 = 75.0;
const V_START: f64 = 2.5;
const ACCEL_W: f64 = 48_000.0;
const BRAKE_W: f64 = -16_000.0;
const BRAKE_N: f64 = 9_500.0;
const RECOVER_W: f64 = 22_000.0;
const DEPART_MS: f64 = 8.0;
const BRAKE_AT_M: f64 = 980.0;
const TAIL_M: f64 = 680.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Accel,
    Cruise,
    Brake,
    Recover,
    Depart,
}

pub fn legal_drive_json() -> String {
    let veh = Vehicle::champion();
    let v_cap = PEAK_KMH / 3.6 / veh.k_dash;
    let mut v = V_START;
    let mut p_s = ACCEL_W;
    let mut east = 0.0;
    let mut north = 0.0;
    let mut yaw: f64 = 0.0;
    let mut dist = 0.0;
    let mut t = 0.0;
    let mut soc = 80.0;
    let mut mode = Mode::Accel;
    let mut stopped_at = 0.0;
    let mut samples = Vec::new();
        samples.push(sample(Shot { t, v_true: v, p_w: p_s, brake: false, accel: true, east, north, soc }));
    for _ in 0..900 {
        if mode == Mode::Depart && dist - stopped_at >= TAIL_M {
            break;
        }
        if mode == Mode::Accel && v >= v_cap - 0.12 {
            mode = Mode::Cruise;
        } else if mode == Mode::Cruise && dist >= BRAKE_AT_M {
            mode = Mode::Brake;
        } else if mode == Mode::Brake && v <= 0.35 {
            mode = Mode::Recover;
            stopped_at = dist;
        } else if mode == Mode::Recover && v >= DEPART_MS - 0.08 {
            mode = Mode::Depart;
        }
        let (p_cmd, f_brake, yaw_rate, brake, accel) = command(&veh, mode, v, v_cap);
        let (p_next, v1) = under_cap(&veh, v, p_s, p_cmd, f_brake, v_cap);
        let pwr = 0.5 * (p_s + p_next);
        let ds = 0.5 * (v + v1) * DT;
        east += ds * yaw.sin();
        north += ds * yaw.cos();
        yaw += yaw_rate * DT;
        dist += ds;
        t += DT;
        soc -= batt_w(pwr) * DT / (PACK_KWH * 3_600_000.0) * 100.0;
        v = v1;
        p_s = p_next;
        samples.push(sample(Shot { t, v_true: v, p_w: p_s, brake, accel, east, north, soc }));
    }
    let doc = json!({
        "synthetic": true,
        "generator": "contactor-physics",
        "model": "champion-rk4",
        "peak_cap_kmh": PEAK_KMH,
        "pack_kwh": PACK_KWH,
        "trace": "local-metres",
        "samples": samples,
    });
    let mut text = serde_json::to_string_pretty(&doc).unwrap_or_default();
    text.push('\n');
    text
}

fn command(veh: &Vehicle, mode: Mode, v: f64, v_cap: f64) -> (f64, f64, f64, bool, bool) {
    match mode {
        Mode::Accel => (ACCEL_W, 0.0, 0.0, false, true),
        Mode::Cruise => (hold_power(veh, v, v_cap), 0.0, 0.0016, false, true),
        Mode::Brake => (BRAKE_W, BRAKE_N, 0.0, true, false),
        Mode::Recover => (RECOVER_W, 0.0, 0.0, false, true),
        Mode::Depart => (hold_power(veh, v, DEPART_MS), 0.0, 0.0016, false, v + 0.05 < DEPART_MS),
    }
}

fn hold_power(veh: &Vehicle, v: f64, target: f64) -> f64 {
    let drag = ode::f_aero(veh, v) + ode::f_roll(veh);
    let a_cmd = (target - v).clamp(-0.35, 0.35);
    v.max(1.0) * (drag + veh.mass_eff() * a_cmd)
}

fn under_cap(veh: &Vehicle, v0: f64, p_prev: f64, p_hi: f64, f_brake: f64, v_cap: f64) -> (f64, f64) {
    let land = |p: f64| step(veh, v0, 0.5 * (p_prev + p), f_brake);
    let fast = land(p_hi);
    if fast * veh.k_dash * 3.6 <= PEAK_KMH + 1e-9 {
        return (p_hi, fast);
    }
    let mut lo = -40_000.0;
    let mut hi = p_hi;
    let mut best_p = lo;
    let mut best_v = land(lo).min(v_cap);
    for _ in 0..20 {
        let mid = 0.5 * (lo + hi);
        let vv = land(mid);
        if vv * veh.k_dash * 3.6 > PEAK_KMH {
            hi = mid;
        } else {
            lo = mid;
            best_p = mid;
            best_v = vv;
        }
    }
    (best_p, best_v.max(0.0))
}

fn step(veh: &Vehicle, v0: f64, pwr: f64, f_brake: f64) -> f64 {
    ode::rk4(
        veh,
        DriveStep {
            v0,
            dt: DT,
            p_wheel: pwr,
            v_wind: 0.0,
            sin_theta: 0.0,
            f_brake,
            shift_w: 0.0,
        },
    )
    .max(0.0)
}

fn batt_w(pwr: f64) -> f64 {
    if pwr >= 0.0 {
        pwr / ETA
    } else {
        pwr * ETA
    }
}

struct Shot {
    t: f64,
    v_true: f64,
    p_w: f64,
    brake: bool,
    accel: bool,
    east: f64,
    north: f64,
    soc: f64,
}

fn sample(s: Shot) -> Value {
    json!({
        "t_s": r(s.t, 1),
        "v_dash_ms": r(s.v_true * K_DASH, 4),
        "p_wheel_w": r(s.p_w, 2),
        "brake": s.brake,
        "accel": s.accel,
        "ap": "off",
        "z_m": 0.0,
        "grade_pct": 0.0,
        "x_m": r(s.east, 4),
        "y_m": r(s.north, 4),
        "soc_pct": r(s.soc, 3),
    })
}

fn r(x: f64, d: i32) -> f64 {
    let s = 10_f64.powi(d);
    let y = (x * s).round() / s;
    if y == 0.0 {
        0.0
    } else {
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::replay_json;

    fn committed() -> String {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../dashboard/replay/legal-speed.json");
        if std::env::var_os("LEGAL_WRITE").is_some() {
            std::fs::write(path, legal_drive_json()).unwrap();
        }
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn committed_legal_speed_file_is_the_kernel_drive() {
        let got = legal_drive_json();
        let disk = committed();
        assert_eq!(disk, got);
        for banned in ["lat", "lon", "vin", "home"] {
            assert!(!got.contains(banned), "{banned}");
        }
        assert!(got.contains("\"synthetic\": true"));
        assert!(got.contains("\"trace\": \"local-metres\""));
        let v: Value = serde_json::from_str(&got).unwrap();
        let samples = v["samples"].as_array().unwrap();
        let mut peak: f64 = 0.0;
        for s in samples {
            let kmh = s["v_dash_ms"].as_f64().unwrap() * 3.6;
            peak = peak.max(kmh);
            assert!(s["x_m"].is_f64() && s["y_m"].is_f64());
        }
        assert!(peak <= PEAK_KMH + 1e-6, "{peak}");
        assert!(peak >= 90.0, "{peak}");
        let out = replay_json(&got);
        let summary: Value = serde_json::from_str(&out.summary).unwrap();
        assert_eq!(summary["ok"], true);
        let fields: Vec<&str> = summary["fields"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        let vi = fields.iter().position(|n| *n == "v_real_ms").unwrap();
        let ci = fields.iter().position(|n| *n == "v_calc_ms").unwrap();
        let bi = fields.iter().position(|n| *n == "class_code").unwrap();
        let stride = summary["stride"].as_u64().unwrap() as usize;
        let mut worst: f64 = 0.0;
        for i in 0..(out.frames.len() / stride) {
            let cls = out.frames[i * stride + bi];
            if cls == 4.0 || cls == 5.0 {
                continue;
            }
            let dv = f64::from((out.frames[i * stride + vi] - out.frames[i * stride + ci]).abs());
            worst = worst.max(dv);
        }
        assert!(worst < 0.05, "{worst}");
    }
}
