use crate::const_set::{MU_COLD, SPEED_CAP_MS, STOP_V_MS};
use crate::ode::{self, DriveStep, Vehicle};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug)]
pub struct Anchor {
    pub s: f64,
    pub east: f64,
    pub north: f64,
    pub up: f64,
    pub sin_g: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct FrameIn {
    pub v0: f64,
    pub v1: f64,
    pub dt: f64,
    pub p_wheel: f64,
    pub sin_g: f64,
    pub f_brake: f64,
    pub brake: bool,
    pub s0: f64,
    pub s1: f64,
}

#[derive(Clone, Copy, Debug)]
struct Pose {
    east: f64,
    north: f64,
    up: f64,
    yaw: f64,
    sin_g: f64,
}

pub fn project(veh: &Vehicle, anchors: &[Anchor], frames: &[FrameIn]) -> Value {
    if frames.is_empty() || anchors.is_empty() {
        return json!({
            "mu_cold": MU_COLD,
            "speed_cap_ms": SPEED_CAP_MS,
            "observed_stop_m": 0.0,
            "scenarios": [],
        });
    }
    let capped = capped_ends(frames);
    let onset = frames.iter().position(|f| f.brake);
    let (regen_s, cold_s, cap_s, stop_obs, stop_regen, stop_cold, stop_cap) = match onset {
        None => {
            let observed: Vec<f64> = frames.iter().map(|f| f.s1).collect();
            (observed.clone(), observed, capped, 0.0, 0.0, 0.0, 0.0)
        }
        Some(onset) => {
            let stop_obs = observed_stop(frames, onset);
            let v_obs = frames[onset].v0.max(0.0);
            let (regen_rel, stop_regen) = roll_stop(veh, frames, onset, v_obs, demand_regen);
            let (cold_rel, stop_cold) =
                roll_stop(veh, frames, onset, v_obs, |f| demand_cold(veh, f));
            let v_cap = v_obs.min(SPEED_CAP_MS);
            let (cap_rel, stop_cap) = roll_stop(veh, frames, onset, v_cap, demand_as_driven);
            let s_brake = frames[onset].s0;
            let s_cap0 = if onset == 0 {
                frames[0].s0
            } else {
                capped[onset - 1]
            };
            let mut regen_s = Vec::with_capacity(frames.len());
            let mut cold_s = Vec::with_capacity(frames.len());
            let mut cap_s = Vec::with_capacity(frames.len());
            for k in 0..frames.len() {
                if k < onset {
                    regen_s.push(frames[k].s1);
                    cold_s.push(frames[k].s1);
                    cap_s.push(capped[k]);
                } else {
                    regen_s.push(s_brake + regen_rel[k]);
                    cold_s.push(s_brake + cold_rel[k]);
                    cap_s.push(s_cap0 + cap_rel[k]);
                }
            }
            (
                regen_s, cold_s, cap_s, stop_obs, stop_regen, stop_cold, stop_cap,
            )
        }
    };
    let s_brake = onset.map(|i| frames[i].s0).unwrap_or(0.0);
    json!({
        "mu_cold": MU_COLD,
        "speed_cap_ms": SPEED_CAP_MS,
        "observed_stop_m": r3(stop_obs),
        "scenarios": [
            scenario("regen-only", anchors, &regen_s, stop_regen, stop_obs, s_brake),
            scenario("cold-road", anchors, &cold_s, stop_cold, stop_obs, s_brake),
            scenario("speed-capped", anchors, &cap_s, stop_cap, stop_obs, s_brake),
        ],
    })
}

fn scenario(
    id: &str,
    anchors: &[Anchor],
    s_world: &[f64],
    stop_m: f64,
    stop_obs: f64,
    s_brake: f64,
) -> Value {
    let mut east = Vec::with_capacity(s_world.len());
    let mut north = Vec::with_capacity(s_world.len());
    let mut up = Vec::with_capacity(s_world.len());
    let mut yaw = Vec::with_capacity(s_world.len());
    let mut sin_g = Vec::with_capacity(s_world.len());
    for s in s_world {
        let p = locate(anchors, *s);
        east.push(r3(p.east));
        north.push(r3(p.north));
        up.push(r3(p.up));
        yaw.push(r3(p.yaw));
        sin_g.push(r3(p.sin_g));
    }
    let delta_m = stop_m - stop_obs;
    let (ribbon_east, ribbon_north, ribbon_up) = ribbon(
        anchors,
        s_brake + stop_obs.min(stop_m),
        s_brake + stop_obs.max(stop_m),
    );
    json!({
        "id": id,
        "stop_m": r3(stop_m),
        "delta_m": r3(delta_m),
        "east_m": east,
        "north_m": north,
        "up_m": up,
        "yaw": yaw,
        "sin_grade": sin_g,
        "ribbon_east_m": ribbon_east,
        "ribbon_north_m": ribbon_north,
        "ribbon_up_m": ribbon_up,
    })
}

fn ribbon(anchors: &[Anchor], a: f64, b: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    if (b - a).abs() < 0.25 {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let steps = ((b - a) / 1.0).ceil().clamp(1.0, 800.0) as usize;
    let mut east = Vec::with_capacity(steps + 1);
    let mut north = Vec::with_capacity(steps + 1);
    let mut up = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let s = a + (b - a) * (i as f64 / steps as f64);
        let p = locate(anchors, s);
        east.push(r3(p.east));
        north.push(r3(p.north));
        up.push(r3(p.up));
    }
    (east, north, up)
}

fn capped_ends(frames: &[FrameIn]) -> Vec<f64> {
    let mut s = frames[0].s0;
    let mut out = Vec::with_capacity(frames.len());
    for frame in frames {
        let ds = (frame.s1 - frame.s0).max(0.0);
        let v = frame.v1.max(0.0);
        let frac = if v > SPEED_CAP_MS {
            SPEED_CAP_MS / v
        } else {
            1.0
        };
        s += ds * frac;
        out.push(s);
    }
    out
}

fn observed_stop(frames: &[FrameIn], onset: usize) -> f64 {
    let mut end = &frames[onset];
    for frame in frames.iter().skip(onset) {
        end = frame;
        if frame.v1 <= STOP_V_MS {
            break;
        }
        let released = !frame.brake && frame.f_brake <= 1.0 && frame.v1 + 0.05 >= frame.v0;
        if released {
            break;
        }
    }
    (end.s1 - frames[onset].s0).max(0.0)
}

fn demand_regen(frame: &FrameIn) -> (f64, f64) {
    (frame.p_wheel.min(0.0), 0.0)
}

fn demand_cold(veh: &Vehicle, frame: &FrameIn) -> (f64, f64) {
    let s = frame.sin_g.clamp(-1.0, 1.0);
    let cos = (1.0 - s * s).sqrt();
    let f_mu = MU_COLD * veh.mass_kg * veh.g * cos;
    (frame.p_wheel.min(0.0), frame.f_brake.max(0.0).min(f_mu))
}

fn demand_as_driven(frame: &FrameIn) -> (f64, f64) {
    (frame.p_wheel, frame.f_brake.max(0.0))
}

fn roll_stop(
    veh: &Vehicle,
    frames: &[FrameIn],
    onset: usize,
    v0: f64,
    forces: impl Fn(&FrameIn) -> (f64, f64),
) -> (Vec<f64>, f64) {
    let mut v = v0.max(0.0);
    let mut s_rel = 0.0;
    let mut at = vec![0.0; frames.len()];
    let mut last_p = 0.0;
    let mut last_f = 0.0;
    let mut last_sin = 0.0;
    let mut held = false;
    for k in onset..frames.len() {
        if v <= STOP_V_MS {
            for slot in at.iter_mut().skip(k) {
                *slot = s_rel;
            }
            return (at, s_rel);
        }
        let (sample_p, sample_f) = forces(&frames[k]);
        let still = frames[k].v0 > STOP_V_MS && frames[k].v1 > STOP_V_MS;
        let live = ((frames[k].brake || frames[k].f_brake > 1.0) && still) || !held;
        if live {
            last_p = sample_p;
            last_f = sample_f;
            last_sin = frames[k].sin_g;
            held = true;
        }
        let (ds, v1) = step_speed(veh, v, frames[k].dt, last_p, last_sin, last_f);
        s_rel += ds;
        v = v1;
        at[k] = s_rel;
    }
    if held && v > STOP_V_MS {
        let mut t = 0.0;
        while v > STOP_V_MS && t < 90.0 && s_rel < 2_000.0 {
            let (ds, v1) = step_speed(veh, v, 0.25, last_p, last_sin, last_f);
            if ds <= 1e-6 && v1 >= v - 1e-6 {
                break;
            }
            s_rel += ds;
            v = v1;
            t += 0.25;
        }
    }
    (at, s_rel)
}

fn step_speed(veh: &Vehicle, v: f64, dt: f64, p: f64, sin_g: f64, f_brake: f64) -> (f64, f64) {
    if dt <= 0.0 || v <= STOP_V_MS {
        return (0.0, v.max(0.0));
    }
    let raw = ode::rk4(
        veh,
        DriveStep {
            v0: v,
            dt,
            p_wheel: p,
            v_wind: 0.0,
            sin_theta: sin_g,
            f_brake,
            shift_w: 0.0,
        },
    );
    if raw <= 0.0 {
        let a = (raw - v) / dt;
        let t_stop = if a < -1e-9 { (v / -a).min(dt) } else { dt };
        (0.5 * v * t_stop.max(0.0), 0.0)
    } else {
        (0.5 * (v + raw) * dt, raw)
    }
}

fn locate(anchors: &[Anchor], s: f64) -> Pose {
    let n = anchors.len();
    if s <= anchors[0].s {
        let yaw = if n > 1 {
            seg_yaw(&anchors[0], &anchors[1])
        } else {
            0.0
        };
        return pose_of(&anchors[0], yaw);
    }
    let last = n - 1;
    if s >= anchors[last].s {
        if last == 0 {
            return pose_of(&anchors[0], 0.0);
        }
        let de = anchors[last].east - anchors[last - 1].east;
        let dn = anchors[last].north - anchors[last - 1].north;
        let len = de.hypot(dn).max(1e-9);
        let extra = s - anchors[last].s;
        return Pose {
            east: anchors[last].east + de / len * extra,
            north: anchors[last].north + dn / len * extra,
            up: anchors[last].up,
            yaw: de.atan2(dn),
            sin_g: anchors[last].sin_g,
        };
    }
    let mut i = 1;
    while i < n && anchors[i].s < s {
        i += 1;
    }
    let a = &anchors[i - 1];
    let b = &anchors[i];
    let u = if b.s > a.s {
        (s - a.s) / (b.s - a.s)
    } else {
        0.0
    };
    let de = b.east - a.east;
    let dn = b.north - a.north;
    Pose {
        east: a.east + u * de,
        north: a.north + u * dn,
        up: a.up + u * (b.up - a.up),
        yaw: if de * de + dn * dn < 1e-12 {
            0.0
        } else {
            de.atan2(dn)
        },
        sin_g: a.sin_g + u * (b.sin_g - a.sin_g),
    }
}

fn seg_yaw(a: &Anchor, b: &Anchor) -> f64 {
    let de = b.east - a.east;
    let dn = b.north - a.north;
    if de * de + dn * dn < 1e-12 {
        0.0
    } else {
        de.atan2(dn)
    }
}

fn pose_of(a: &Anchor, yaw: f64) -> Pose {
    Pose {
        east: a.east,
        north: a.north,
        up: a.up,
        yaw,
        sin_g: a.sin_g,
    }
}

fn r3(v: f64) -> f64 {
    let x = (v * 1_000.0).round() / 1_000.0;
    if x == 0.0 {
        0.0
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(s: f64, east: f64, north: f64) -> Anchor {
        Anchor {
            s,
            east,
            north,
            up: 0.0,
            sin_g: 0.0,
        }
    }

    #[test]
    fn locate_is_the_polyline_in_meters() {
        let anchors = vec![
            anchor(0.0, 0.0, 0.0),
            anchor(10.0, 0.0, 10.0),
            anchor(20.0, 10.0, 10.0),
        ];
        let mid = locate(&anchors, 15.0);
        assert!((mid.east - 5.0).abs() < 1e-9);
        assert!((mid.north - 10.0).abs() < 1e-9);
        let past = locate(&anchors, 24.0);
        assert!((past.east - 14.0).abs() < 1e-9);
        assert!((past.north - 10.0).abs() < 1e-9);
        assert!((past.yaw - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    }

    #[test]
    fn cold_and_regen_stop_longer_than_the_capped_run() {
        let veh = Vehicle::champion();
        let mut anchors = Vec::new();
        for i in 0..=800 {
            let s = i as f64;
            anchors.push(anchor(s, 0.0, s));
        }
        let speeds = [29.0, 22.0, 15.0, 8.0, 1.0, 0.0];
        let mut s = 0.0;
        let mut frames = Vec::new();
        for w in speeds.windows(2) {
            let ds = 0.5 * (w[0] + w[1]);
            frames.push(FrameIn {
                v0: w[0],
                v1: w[1],
                dt: 1.0,
                p_wheel: -45_000.0,
                sin_g: 0.0,
                f_brake: 12_000.0,
                brake: true,
                s0: s,
                s1: s + ds,
            });
            s += ds;
        }
        let out = project(&veh, &anchors, &frames);
        let scenarios = out["scenarios"].as_array().unwrap();
        let stop = |id: &str| {
            scenarios.iter().find(|s| s["id"] == id).unwrap()["stop_m"]
                .as_f64()
                .unwrap()
        };
        let delta = |id: &str| {
            scenarios.iter().find(|s| s["id"] == id).unwrap()["delta_m"]
                .as_f64()
                .unwrap()
        };
        let regen = stop("regen-only");
        let cold = stop("cold-road");
        let cap = stop("speed-capped");
        assert!(regen > cold + 20.0, "regen {regen} cold {cold}");
        assert!(cold > cap + 5.0, "cold {cold} cap {cap}");
        assert!(delta("regen-only") > 0.0);
        assert!(delta("speed-capped") < 0.0);
        let ribbon = scenarios.iter().find(|s| s["id"] == "cold-road").unwrap();
        let re = ribbon["ribbon_east_m"].as_array().unwrap();
        let rn = ribbon["ribbon_north_m"].as_array().unwrap();
        let mut len = 0.0;
        for i in 1..re.len() {
            let de = re[i].as_f64().unwrap() - re[i - 1].as_f64().unwrap();
            let dn = rn[i].as_f64().unwrap() - rn[i - 1].as_f64().unwrap();
            len += de.hypot(dn);
        }
        assert!((len - delta("cold-road").abs()).abs() < 1.5, "ribbon {len}");
        let north = scenarios.iter().find(|s| s["id"] == "regen-only").unwrap()["north_m"]
            .as_array()
            .unwrap();
        assert_eq!(north.len(), frames.len());
        assert!(north.last().unwrap().as_f64().unwrap() > 50.0);
    }
}
