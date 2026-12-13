use crate::const_set::{CDA, CD, CRR, ETA, G, GAMMA, K_DASH, MASS_KG, RHO, RK4_H_S, V_FLOOR_MS};

#[derive(Clone, Copy, Debug)]
pub struct Vehicle {
    pub mass_kg: f64,
    pub gamma: f64,
    pub rho: f64,
    pub cda: f64,
    pub cd: f64,
    pub crr: f64,
    pub g: f64,
    pub k_dash: f64,
    pub eta: f64,
}

impl Vehicle {
    pub fn champion() -> Self {
        Self { mass_kg: MASS_KG, gamma: GAMMA, rho: RHO, cda: CDA, cd: CD, crr: CRR, g: G, k_dash: K_DASH, eta: ETA }
    }

    pub fn mass_eff(self) -> f64 {
        self.mass_kg * (1.0 + self.gamma)
    }
}

pub fn f_aero(v: &Vehicle, va: f64) -> f64 {
    0.5 * v.rho * v.cda * va * va.abs()
}

pub fn f_roll(v: &Vehicle) -> f64 {
    v.crr * v.mass_kg * v.g
}

pub fn f_grade(v: &Vehicle, sin_theta: f64) -> f64 {
    v.mass_kg * v.g * sin_theta
}

pub fn f_resist(v: &Vehicle, speed: f64, v_wind: f64, sin_theta: f64, f_brake: f64) -> f64 {
    f_aero(v, speed + v_wind) + f_roll(v) + f_grade(v, sin_theta) + f_brake
}

pub fn accel(v: &Vehicle, p_wheel: f64, speed: f64, v_wind: f64, sin_theta: f64, f_brake: f64) -> f64 {
    let denom = speed.max(V_FLOOR_MS);
    (p_wheel / denom - f_resist(v, speed, v_wind, sin_theta, f_brake)) / v.mass_eff()
}

pub struct DriveStep {
    pub v0: f64,
    pub dt: f64,
    pub p_wheel: f64,
    pub v_wind: f64,
    pub sin_theta: f64,
    pub f_brake: f64,
    pub shift_w: f64,
}

pub fn rk4(v: &Vehicle, step: DriveStep) -> f64 {
    if step.dt <= 0.0 {
        return step.v0;
    }
    let n = ((step.dt / RK4_H_S).round() as i32).max(1);
    let h = step.dt / f64::from(n);
    let p = step.p_wheel + step.shift_w;
    let mut speed = step.v0;
    for _ in 0..n {
        let k1 = accel(v, p, speed, step.v_wind, step.sin_theta, step.f_brake);
        let k2 = accel(v, p, speed + 0.5 * h * k1, step.v_wind, step.sin_theta, step.f_brake);
        let k3 = accel(v, p, speed + 0.5 * h * k2, step.v_wind, step.sin_theta, step.f_brake);
        let k4 = accel(v, p, speed + h * k3, step.v_wind, step.sin_theta, step.f_brake);
        speed += h / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
    }
    speed
}

pub fn dash_accel(v0_dash: f64, v1_true: f64, dt: f64, k: f64) -> f64 {
    if dt == 0.0 {
        0.0
    } else {
        k * (v1_true - v0_dash / k) / dt
    }
}

pub struct SigmaIn {
    pub sigma_total: f64,
    pub glo30_sigma: f64,
    pub rts_sd: f64,
    pub s_lat: f64,
    pub sig_aux_w: f64,
    pub v_mid: f64,
    pub swap: bool,
}

pub fn sigma_ms2(v: &Vehicle, s: &SigmaIn) -> f64 {
    let f = v.k_dash / (1.0 + v.gamma);
    let mut base2 = (f * s.sigma_total).powi(2);
    if s.swap {
        let drop = (f * v.g * s.glo30_sigma).powi(2);
        let add = (f * v.g * s.rts_sd).powi(2);
        base2 = (base2 - drop).max(0.0) + add;
    }
    let v_mid = s.v_mid.abs().max(V_FLOOR_MS);
    let s_aux = f * v.eta * s.sig_aux_w / (v.mass_kg * v_mid);
    (base2 + s.s_lat.powi(2) + s_aux.powi(2)).sqrt()
}

pub fn lateral_sigma(a_plus: f64, a_minus: f64) -> f64 {
    (a_plus - a_minus).abs() * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dash_aero_scales_by_k2_and_power_by_k3() {
        let v = Vehicle::champion();
        let speed = 12.0;
        let k = v.k_dash;
        let base = f_aero(&v, speed);
        let scaled = f_aero(&v, k * speed);
        assert!((scaled - k * k * base).abs() < 1e-9);
        assert!((scaled * (k * speed) - k.powi(3) * base * speed).abs() < 1e-6);
        assert!(k > 1.0);
        assert!(scaled > base);
    }

    #[test]
    fn signs_match_the_force_balance() {
        let v = Vehicle::champion();
        let p = 8_000.0;
        let speed = 15.0;
        let coast = accel(&v, 0.0, speed, 0.0, 0.0, 0.0);
        assert!(accel(&v, p, speed, 0.0, 0.0, 0.0) > coast);
        assert!(accel(&v, -p, speed, 0.0, 0.0, 0.0) < coast);
        assert!(accel(&v, p, speed, 0.0, 0.04, 0.0) < accel(&v, p, speed, 0.0, 0.0, 0.0));
        assert!(accel(&v, p, speed, 0.0, -0.04, 0.0) > accel(&v, p, speed, 0.0, 0.0, 0.0));
        assert!(accel(&v, p, speed, 4.0, 0.0, 0.0) < accel(&v, p, speed, 0.0, 0.0, 0.0));
        assert!(accel(&v, p, speed, 0.0, 0.0, 400.0) < accel(&v, p, speed, 0.0, 0.0, 0.0));
        assert!(f_roll(&v) > 0.0);
        assert!(f_aero(&v, 10.0) > 0.0);
    }

    #[test]
    fn rk4_matches_the_closed_form_without_drag() {
        let mut v = Vehicle::champion();
        v.cda = 0.0;
        v.crr = 0.0;
        let v0 = 10.0;
        let p = 20_000.0;
        let dt = 1.0;
        let got = rk4(&v, DriveStep { v0, dt, p_wheel: p, v_wind: 0.0, sin_theta: 0.0, f_brake: 0.0, shift_w: 0.0 });
        let exact = (v0 * v0 + 2.0 * (p / v.mass_eff()) * dt).sqrt();
        assert!((got - exact).abs() < 1e-4, "{got} vs {exact}");
    }

    #[test]
    fn sigma_swap_matches_the_graft_algebra() {
        let v = Vehicle::champion();
        let f = v.k_dash / (1.0 + v.gamma);
        let sigma_total = 0.2;
        let glo = 0.01;
        let sd = 0.005;
        let s_lat = 0.01;
        let sig_aux = 100.0;
        let v_mid = 15.0;
        let got = sigma_ms2(
            &v,
            &SigmaIn { sigma_total, glo30_sigma: glo, rts_sd: sd, s_lat, sig_aux_w: sig_aux, v_mid, swap: true },
        );
        let mut base2 = (f * sigma_total).powi(2);
        base2 = (base2 - (f * v.g * glo).powi(2)).max(0.0) + (f * v.g * sd).powi(2);
        let s_aux = f * v.eta * sig_aux / (v.mass_kg * v_mid);
        let expect = (base2 + s_lat * s_lat + s_aux * s_aux).sqrt();
        assert!((got - expect).abs() < 1e-12);
        let kept = sigma_ms2(
            &v,
            &SigmaIn { sigma_total, glo30_sigma: glo, rts_sd: sd, s_lat, sig_aux_w: sig_aux, v_mid, swap: false },
        );
        assert!(got < kept);
    }
}
