use std::f64::consts::PI;

use crate::const_set::{G, MASS_KG, SPEED_GATE_MS, V_FLOOR_MS};
use serde_json::{json, Value};

const RHO_KG_M3: f64 = 7150.0;
const SOLIDITY: f64 = 0.68;
const VANE_FACTOR: f64 = 2.5;
const CP_A: f64 = 496.0;
const CP_B: f64 = 0.320;
const K_A: f64 = 50.0;
const K_B: f64 = -0.028;
const K_FLOOR: f64 = 22.0;
const H0: f64 = 12.0;
const H1: f64 = 7.5;
const H_EXP: f64 = 0.8;
const EMISSIVITY: f64 = 0.78;
const STEFAN_BOLTZMANN: f64 = 5.670374419e-8;
const KELVIN: f64 = 273.15;
const STREET_FADE_C: f64 = 350.0;
const SEVERE_FADE_C: f64 = 500.0;
const FADE_E_FOLD_C: f64 = 80.0;
const A_BRAKE_COLD_MS2: f64 = 11.0;
const BIAS_DEFAULT: f64 = 0.70;
const HIGHWAY_MS: f64 = 29.0;
const SUBSTEP_S: f64 = 0.25;
const HALF_LIFE_CAP_S: f64 = 6.0 * 3600.0;
const RISE_FLOOR_C: f64 = 0.05;
const MAX_SAMPLES: usize = 20_000;
const MAX_POWER_W: f64 = 1.0e6;
const MAX_DT_S: f64 = 30.0;
const MIN_DT_S: f64 = 1.0e-3;
const MAX_ABS_A_MS2: f64 = 50.0;
const UTIL_SAT: f64 = 1.0e3;
const AVAIL_FLOOR: f64 = 1.0e-9;
const HYST_V_MS: f64 = 20.0;
const HYST_EXP: f64 = 0.10;
const LOGISTIC_K: f64 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    DryAsphalt,
    ColdSaltedAsphalt,
    WetAsphalt,
    PackedSnow,
    BlackIce,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compound {
    Winter,
    AllSeason,
}

#[derive(Clone, Copy, Debug)]
pub struct DiscGeom {
    pub outer_diameter_m: f64,
    pub hat_radius_m: f64,
    pub rub_inner_radius_m: f64,
    pub thickness_m: f64,
    pub cheek_m: f64,
    pub rotors: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Axle {
    pub mass_kg: f64,
    pub a_conv_m2: f64,
    pub a_rad_m2: f64,
    pub a_swept_m2: f64,
    pub l_cond_m: f64,
}

#[derive(Clone, Copy, Debug)]
struct SurfaceLaw {
    mu_ref: f64,
    v_film_ms: f64,
    film_exp: f64,
    film: bool,
}

#[derive(Clone, Copy, Debug)]
struct CompoundLaw {
    t_g_c: f64,
    span_c: f64,
    glassy: f64,
    t_soft_c: f64,
    soft_span_c: f64,
    hot_floor: f64,
}

#[derive(Clone, Copy, Debug)]
struct Books {
    delta_f: f64,
    delta_r: f64,
    e_in: f64,
    e_conv: f64,
    e_rad: f64,
    max_step_residual: f64,
}

#[derive(Clone, Debug)]
pub struct ThermalTractionIn {
    pub dt_s: f64,
    pub t_amb_c: f64,
    pub bias_front: f64,
    pub mass_kg: f64,
    pub highway_ms: f64,
    pub surface: Surface,
    pub compound: Compound,
    pub p_fric_w: Vec<f64>,
    pub v_ms: Vec<f64>,
    pub t_road_c: Vec<f64>,
    pub a_req_ms2: Option<Vec<f64>>,
}

#[derive(Clone, Debug)]
pub struct EnergyBalance {
    pub e_in_friction_j: f64,
    pub delta_e_thermal_j: f64,
    pub delta_e_front_j: f64,
    pub delta_e_rear_j: f64,
    pub e_convected_j: f64,
    pub e_radiated_j: f64,
    pub residual_j: f64,
    pub max_step_residual_j: f64,
}

#[derive(Clone, Debug)]
pub struct ThermalTractionResult {
    pub n_substeps: u64,
    pub t_front_c: Vec<f64>,
    pub t_rear_c: Vec<f64>,
    pub t_pad_front_c: Vec<f64>,
    pub t_pad_rear_c: Vec<f64>,
    pub peak_front_c: f64,
    pub peak_rear_c: f64,
    pub delta_front_c: f64,
    pub delta_rear_c: f64,
    pub peak_pad_c: f64,
    pub fade_margin_street_c: f64,
    pub fade_margin_severe_c: f64,
    pub half_life_front_s: f64,
    pub half_life_rear_s: f64,
    pub energy: EnergyBalance,
    pub mu: Vec<f64>,
    pub a_tire_ms2: Vec<f64>,
    pub a_brake_ms2: Vec<f64>,
    pub a_avail_ms2: Vec<f64>,
    pub a_req_ms2: Vec<f64>,
    pub a_fric_ms2: Vec<f64>,
    pub util_ratio: Vec<f64>,
    pub abs_margin: Vec<f64>,
    pub abs_margin_ms2: Vec<f64>,
    pub grip_exceedances: u32,
}

impl DiscGeom {
    pub fn axle(self) -> Axle {
        let r_out = 0.5 * self.outer_diameter_m;
        let metal = annulus(r_out, self.hat_radius_m);
        let rub = annulus(r_out, self.rub_inner_radius_m);
        let faces = 2.0 * rub;
        let rim = 2.0 * PI * r_out * self.thickness_m;
        let n = f64::from(self.rotors);
        Axle {
            mass_kg: RHO_KG_M3 * metal * self.thickness_m * SOLIDITY * n,
            a_conv_m2: (VANE_FACTOR * faces + rim) * n,
            a_rad_m2: (faces + rim) * n,
            a_swept_m2: faces * n,
            l_cond_m: 0.5 * self.cheek_m,
        }
    }
}

impl Books {
    fn zero() -> Self {
        Self {
            delta_f: 0.0,
            delta_r: 0.0,
            e_in: 0.0,
            e_conv: 0.0,
            e_rad: 0.0,
            max_step_residual: 0.0,
        }
    }
}

pub fn front_disc() -> DiscGeom {
    DiscGeom {
        outer_diameter_m: 0.355,
        hat_radius_m: 0.092,
        rub_inner_radius_m: 0.118,
        thickness_m: 0.025,
        cheek_m: 0.007,
        rotors: 2,
    }
}

pub fn rear_disc() -> DiscGeom {
    DiscGeom {
        outer_diameter_m: 0.335,
        hat_radius_m: 0.086,
        rub_inner_radius_m: 0.112,
        thickness_m: 0.020,
        cheek_m: 0.006,
        rotors: 2,
    }
}

fn annulus(r_out: f64, r_in: f64) -> f64 {
    PI * (r_out * r_out - r_in * r_in)
}

pub fn cp_cast_iron(t_c: f64) -> f64 {
    CP_A + CP_B * t_c
}

pub fn k_cast_iron(t_c: f64) -> f64 {
    (K_A + K_B * t_c).max(K_FLOOR)
}

pub fn thermal_energy_j(mass_kg: f64, t_c: f64) -> f64 {
    mass_kg * (CP_A * t_c + 0.5 * CP_B * t_c * t_c)
}

pub fn temperature_from_energy_c(mass_kg: f64, energy_j: f64) -> Option<f64> {
    if !mass_kg.is_finite() || mass_kg <= 0.0 || !energy_j.is_finite() {
        return None;
    }
    let specific = energy_j / mass_kg;
    let disc = CP_A * CP_A + 2.0 * CP_B * specific;
    if disc < 0.0 {
        return None;
    }
    let t = (-CP_A + disc.sqrt()) / CP_B;
    t.is_finite().then_some(t)
}

pub fn h_conv(v_ms: f64) -> f64 {
    H0 + H1 * v_ms.abs().powf(H_EXP)
}

pub fn q_conv_w(axle: Axle, t_c: f64, t_amb_c: f64, v_ms: f64) -> f64 {
    h_conv(v_ms) * axle.a_conv_m2 * (t_c - t_amb_c)
}

pub fn q_rad_w(axle: Axle, t_c: f64, t_amb_c: f64) -> f64 {
    let tk = t_c + KELVIN;
    let ta = t_amb_c + KELVIN;
    EMISSIVITY * STEFAN_BOLTZMANN * axle.a_rad_m2 * (tk.powi(4) - ta.powi(4))
}

fn cooling_power_w(axle: Axle, t_c: f64, t_amb_c: f64, v_ms: f64) -> f64 {
    q_conv_w(axle, t_c, t_amb_c, v_ms) + q_rad_w(axle, t_c, t_amb_c)
}

pub fn pad_interface_c(axle: Axle, t_bulk_c: f64, p_axle_w: f64) -> f64 {
    let denom = k_cast_iron(t_bulk_c) * axle.a_swept_m2;
    if !denom.is_finite() || denom <= 0.0 {
        return t_bulk_c;
    }
    t_bulk_c + p_axle_w.max(0.0) * axle.l_cond_m / denom
}

fn logistic(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + (-x).exp())
    } else {
        let e = x.exp();
        e / (1.0 + e)
    }
}

fn surface_law(surface: Surface) -> SurfaceLaw {
    match surface {
        Surface::DryAsphalt => SurfaceLaw {
            mu_ref: 0.98,
            v_film_ms: 40.0,
            film_exp: 2.0,
            film: false,
        },
        Surface::ColdSaltedAsphalt => SurfaceLaw {
            mu_ref: 0.74,
            v_film_ms: 36.0,
            film_exp: 2.4,
            film: true,
        },
        Surface::WetAsphalt => SurfaceLaw {
            mu_ref: 0.62,
            v_film_ms: 28.0,
            film_exp: 3.2,
            film: true,
        },
        Surface::PackedSnow => SurfaceLaw {
            mu_ref: 0.30,
            v_film_ms: 22.0,
            film_exp: 1.6,
            film: true,
        },
        Surface::BlackIce => SurfaceLaw {
            mu_ref: 0.10,
            v_film_ms: 15.0,
            film_exp: 2.0,
            film: true,
        },
    }
}

fn compound_law(compound: Compound) -> CompoundLaw {
    match compound {
        Compound::Winter => CompoundLaw {
            t_g_c: -48.0,
            span_c: 14.0,
            glassy: 0.78,
            t_soft_c: 30.0,
            soft_span_c: 10.0,
            hot_floor: 0.72,
        },
        Compound::AllSeason => CompoundLaw {
            t_g_c: -18.0,
            span_c: 10.0,
            glassy: 0.42,
            t_soft_c: 60.0,
            soft_span_c: 12.0,
            hot_floor: 0.92,
        },
    }
}

fn tread(compound: Compound, surface: Surface) -> f64 {
    match compound {
        Compound::AllSeason => 1.0,
        Compound::Winter => match surface {
            Surface::DryAsphalt => 0.94,
            Surface::ColdSaltedAsphalt => 1.06,
            Surface::WetAsphalt => 1.04,
            Surface::PackedSnow => 1.48,
            Surface::BlackIce => 1.65,
        },
    }
}

fn f_glass(t_c: f64, law: CompoundLaw) -> f64 {
    let x = (t_c - law.t_g_c) / law.span_c * LOGISTIC_K;
    law.glassy + (1.0 - law.glassy) * logistic(x)
}

fn f_hot(t_c: f64, law: CompoundLaw) -> f64 {
    let x = (law.t_soft_c - t_c) / law.soft_span_c * LOGISTIC_K;
    law.hot_floor + (1.0 - law.hot_floor) * logistic(x)
}

fn f_hyst(v_ms: f64) -> f64 {
    (1.0 + v_ms.abs() / HYST_V_MS).powf(-HYST_EXP)
}

fn f_film(v_ms: f64, law: SurfaceLaw) -> f64 {
    if !law.film {
        return 1.0;
    }
    let x = (v_ms.abs() / law.v_film_ms).powf(law.film_exp);
    1.0 / (1.0 + x)
}

pub fn mu(t_road_c: f64, surface: Surface, v_ms: f64, compound: Compound) -> f64 {
    let law = surface_law(surface);
    let rubber = compound_law(compound);
    (law.mu_ref
        * tread(compound, surface)
        * f_glass(t_road_c, rubber)
        * f_hot(t_road_c, rubber)
        * f_hyst(v_ms)
        * f_film(v_ms, law))
    .max(0.0)
}

fn pad_fade_factor(t_pad_c: f64) -> f64 {
    let over = t_pad_c - STREET_FADE_C;
    if over <= 0.0 {
        1.0
    } else {
        (-over / FADE_E_FOLD_C).exp()
    }
}

fn brake_authority_ms2(t_pad_f: f64, t_pad_r: f64, bias: f64) -> f64 {
    let factor = bias * pad_fade_factor(t_pad_f) + (1.0 - bias) * pad_fade_factor(t_pad_r);
    A_BRAKE_COLD_MS2 * factor
}

fn split_energy(bias: f64, e_step: f64) -> (f64, f64) {
    let front = bias * e_step;
    (front, e_step - front)
}

fn substep_count(dt_s: f64) -> usize {
    let n = (dt_s / SUBSTEP_S).ceil();
    if !n.is_finite() || n < 1.0 {
        1
    } else {
        n as usize
    }
}

fn peak(xs: &[f64]) -> f64 {
    let mut m = f64::NEG_INFINITY;
    for x in xs {
        m = m.max(*x);
    }
    m
}

pub fn cooldown_half_life_s(axle: Axle, t_peak_c: f64, t_amb_c: f64, v_ms: f64) -> f64 {
    let rise = t_peak_c - t_amb_c;
    if !axle.mass_kg.is_finite()
        || axle.mass_kg <= 0.0
        || !rise.is_finite()
        || !t_amb_c.is_finite()
        || !v_ms.is_finite()
        || v_ms < 0.0
        || rise <= RISE_FLOOR_C
    {
        return 0.0;
    }
    let e0 = thermal_energy_j(axle.mass_kg, t_peak_c);
    let target_e = thermal_energy_j(axle.mass_kg, t_amb_c + 0.5 * rise);
    let mut delta = 0.0;
    let mut t = t_peak_c;
    let mut elapsed = 0.0;
    while elapsed < HALF_LIFE_CAP_S {
        let remove = cooling_power_w(axle, t, t_amb_c, v_ms) * SUBSTEP_S;
        if e0 + delta - remove <= target_e {
            if !remove.is_finite() || remove <= 0.0 {
                return elapsed;
            }
            let frac = ((e0 + delta - target_e) / remove).clamp(0.0, 1.0);
            return elapsed + frac * SUBSTEP_S;
        }
        delta -= remove;
        elapsed += SUBSTEP_S;
        t = match temperature_from_energy_c(axle.mass_kg, e0 + delta) {
            Some(next) => next,
            None => return elapsed,
        };
    }
    elapsed
}

#[cfg(test)]
fn advance_coast(axle: Axle, t0: f64, t_amb: f64, v: f64, seconds: f64) -> Option<f64> {
    if seconds < 0.0 || !seconds.is_finite() || !axle.mass_kg.is_finite() || axle.mass_kg <= 0.0 {
        return None;
    }
    let e0 = thermal_energy_j(axle.mass_kg, t0);
    let mut delta = 0.0;
    let mut t = t0;
    let mut left = seconds;
    while left > 1.0e-12 {
        let h = SUBSTEP_S.min(left);
        delta -= cooling_power_w(axle, t, t_amb, v) * h;
        left -= h;
        t = temperature_from_energy_c(axle.mass_kg, e0 + delta)?;
    }
    Some(t)
}

fn validate(input: &ThermalTractionIn) -> Result<(), &'static str> {
    let n = input.p_fric_w.len();
    if n == 0 || n > MAX_SAMPLES || input.v_ms.len() != n || input.t_road_c.len() != n {
        return Err("bad sample");
    }
    if let Some(a) = &input.a_req_ms2 {
        if a.len() != n || a.iter().any(|x| !x.is_finite() || x.abs() > MAX_ABS_A_MS2) {
            return Err("bad sample");
        }
    }
    if !(input.dt_s.is_finite() && (MIN_DT_S..=MAX_DT_S).contains(&input.dt_s)) {
        return Err("bad step");
    }
    if !(input.bias_front.is_finite() && (0.0..=1.0).contains(&input.bias_front)) {
        return Err("bad bias");
    }
    if !(input.t_amb_c.is_finite() && (-80.0..=80.0).contains(&input.t_amb_c)) {
        return Err("bad temperature");
    }
    if input
        .t_road_c
        .iter()
        .any(|t| !t.is_finite() || !(-80.0..=80.0).contains(t))
    {
        return Err("bad temperature");
    }
    if !(input.mass_kg.is_finite() && (200.0..=5000.0).contains(&input.mass_kg)) {
        return Err("bad mass");
    }
    if !(input.highway_ms.is_finite() && (0.0..=SPEED_GATE_MS).contains(&input.highway_ms)) {
        return Err("bad highway speed");
    }
    if input.v_ms.iter().any(|v| !v.is_finite() || *v < 0.0)
        || input
            .p_fric_w
            .iter()
            .any(|p| !p.is_finite() || *p < 0.0 || *p > MAX_POWER_W)
    {
        return Err("bad sample");
    }
    if input.v_ms.iter().any(|v| *v > SPEED_GATE_MS) {
        return Err("above speed gate");
    }
    Ok(())
}

fn resolve_demand(input: &ThermalTractionIn) -> Result<Vec<f64>, &'static str> {
    if let Some(a) = &input.a_req_ms2 {
        return Ok(a.clone());
    }
    if input.v_ms.len() < 2 {
        return Ok(vec![0.0; input.v_ms.len()]);
    }
    let mut out: Vec<f64> = input
        .v_ms
        .windows(2)
        .map(|w| (w[0] - w[1]) / input.dt_s)
        .collect();
    if let Some(last) = out.last().copied() {
        out.push(last);
    }
    Ok(out)
}

fn result_finite(out: &ThermalTractionResult) -> bool {
    let scalars = [
        out.peak_front_c,
        out.peak_rear_c,
        out.delta_front_c,
        out.delta_rear_c,
        out.peak_pad_c,
        out.fade_margin_street_c,
        out.fade_margin_severe_c,
        out.half_life_front_s,
        out.half_life_rear_s,
        out.energy.e_in_friction_j,
        out.energy.delta_e_thermal_j,
        out.energy.delta_e_front_j,
        out.energy.delta_e_rear_j,
        out.energy.e_convected_j,
        out.energy.e_radiated_j,
        out.energy.residual_j,
        out.energy.max_step_residual_j,
    ];
    scalars.iter().all(|x| x.is_finite())
        && all_finite(&out.t_front_c)
        && all_finite(&out.t_rear_c)
        && all_finite(&out.t_pad_front_c)
        && all_finite(&out.t_pad_rear_c)
        && all_finite(&out.mu)
        && all_finite(&out.a_tire_ms2)
        && all_finite(&out.a_brake_ms2)
        && all_finite(&out.a_avail_ms2)
        && all_finite(&out.a_req_ms2)
        && all_finite(&out.a_fric_ms2)
        && all_finite(&out.util_ratio)
        && all_finite(&out.abs_margin)
        && all_finite(&out.abs_margin_ms2)
}

fn all_finite(xs: &[f64]) -> bool {
    xs.iter().all(|x| x.is_finite())
}

pub fn solve_thermal_traction(
    input: &ThermalTractionIn,
) -> Result<ThermalTractionResult, &'static str> {
    validate(input)?;
    let front = front_disc().axle();
    let rear = rear_disc().axle();
    let n = input.p_fric_w.len();
    let nsub = substep_count(input.dt_s);
    let hdt = input.dt_s / nsub as f64;
    let e_f0 = thermal_energy_j(front.mass_kg, input.t_amb_c);
    let e_r0 = thermal_energy_j(rear.mass_kg, input.t_amb_c);
    let demand = resolve_demand(input)?;
    let mut t_f = input.t_amb_c;
    let mut t_r = input.t_amb_c;
    let mut books = Books::zero();
    let mut t_front = Vec::with_capacity(n);
    let mut t_rear = Vec::with_capacity(n);
    let mut t_pad_f = Vec::with_capacity(n);
    let mut t_pad_r = Vec::with_capacity(n);
    let mut mu_v = Vec::with_capacity(n);
    let mut a_tire = Vec::with_capacity(n);
    let mut a_brake = Vec::with_capacity(n);
    let mut a_avail = Vec::with_capacity(n);
    let mut a_req = Vec::with_capacity(n);
    let mut a_fric = Vec::with_capacity(n);
    let mut util = Vec::with_capacity(n);
    let mut abs_margin = Vec::with_capacity(n);
    let mut abs_margin_ms2 = Vec::with_capacity(n);
    let mut grip_exceedances = 0u32;

    let rows = input
        .p_fric_w
        .iter()
        .zip(input.v_ms.iter())
        .zip(input.t_road_c.iter())
        .zip(demand.iter());
    for (((&p, &v), &t_road), &req) in rows {
        for _ in 0..nsub {
            let (share_f, share_r) = split_energy(input.bias_front, p * hdt);
            let qc_f = q_conv_w(front, t_f, input.t_amb_c, v) * hdt;
            let qr_f = q_rad_w(front, t_f, input.t_amb_c) * hdt;
            let qc_r = q_conv_w(rear, t_r, input.t_amb_c, v) * hdt;
            let qr_r = q_rad_w(rear, t_r, input.t_amb_c) * hdt;
            let de_f = share_f - qc_f - qr_f;
            let de_r = share_r - qc_r - qr_r;
            let gap = (share_f + share_r) - (de_f + de_r) - (qc_f + qc_r) - (qr_f + qr_r);
            books.delta_f += de_f;
            books.delta_r += de_r;
            books.e_in += share_f + share_r;
            books.e_conv += qc_f + qc_r;
            books.e_rad += qr_f + qr_r;
            if gap.abs() > books.max_step_residual {
                books.max_step_residual = gap.abs();
            }
            t_f = temperature_from_energy_c(front.mass_kg, e_f0 + books.delta_f)
                .ok_or("temperature inversion failed")?;
            t_r = temperature_from_energy_c(rear.mass_kg, e_r0 + books.delta_r)
                .ok_or("temperature inversion failed")?;
        }
        let (p_f, p_r) = split_energy(input.bias_front, p);
        let pad_f = pad_interface_c(front, t_f, p_f);
        let pad_r = pad_interface_c(rear, t_r, p_r);
        let grip = mu(t_road, input.surface, v, input.compound);
        let tire = grip * G;
        let brake = brake_authority_ms2(pad_f, pad_r, input.bias_front);
        let avail = tire.min(brake);
        let braking = req.max(0.0);
        let ratio = if avail > AVAIL_FLOOR {
            braking / avail
        } else if braking > 0.0 {
            UTIL_SAT
        } else {
            0.0
        };
        let fric = p / (input.mass_kg * v.max(V_FLOOR_MS));
        if fric > avail + 1.0e-6 {
            grip_exceedances = grip_exceedances.saturating_add(1);
        }
        t_front.push(t_f);
        t_rear.push(t_r);
        t_pad_f.push(pad_f);
        t_pad_r.push(pad_r);
        mu_v.push(grip);
        a_tire.push(tire);
        a_brake.push(brake);
        a_avail.push(avail);
        a_req.push(req);
        a_fric.push(fric);
        util.push(ratio);
        abs_margin.push(1.0 - ratio);
        abs_margin_ms2.push(avail - braking);
    }

    let peak_front = peak(&t_front);
    let peak_rear = peak(&t_rear);
    let peak_pad = peak(&t_pad_f).max(peak(&t_pad_r));
    let delta_e = books.delta_f + books.delta_r;
    let out = ThermalTractionResult {
        n_substeps: (n * nsub) as u64,
        t_front_c: t_front,
        t_rear_c: t_rear,
        t_pad_front_c: t_pad_f,
        t_pad_rear_c: t_pad_r,
        peak_front_c: peak_front,
        peak_rear_c: peak_rear,
        delta_front_c: peak_front - input.t_amb_c,
        delta_rear_c: peak_rear - input.t_amb_c,
        peak_pad_c: peak_pad,
        fade_margin_street_c: STREET_FADE_C - peak_pad,
        fade_margin_severe_c: SEVERE_FADE_C - peak_pad,
        half_life_front_s: cooldown_half_life_s(front, peak_front, input.t_amb_c, input.highway_ms),
        half_life_rear_s: cooldown_half_life_s(rear, peak_rear, input.t_amb_c, input.highway_ms),
        energy: EnergyBalance {
            e_in_friction_j: books.e_in,
            delta_e_thermal_j: delta_e,
            delta_e_front_j: books.delta_f,
            delta_e_rear_j: books.delta_r,
            e_convected_j: books.e_conv,
            e_radiated_j: books.e_rad,
            residual_j: books.e_in - delta_e - books.e_conv - books.e_rad,
            max_step_residual_j: books.max_step_residual,
        },
        mu: mu_v,
        a_tire_ms2: a_tire,
        a_brake_ms2: a_brake,
        a_avail_ms2: a_avail,
        a_req_ms2: a_req,
        a_fric_ms2: a_fric,
        util_ratio: util,
        abs_margin,
        abs_margin_ms2,
        grip_exceedances,
    };
    if result_finite(&out) {
        Ok(out)
    } else {
        Err("temperature inversion failed")
    }
}

fn fail(error: &str) -> String {
    json!({"ok": false, "error": error}).to_string()
}

fn personal_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "vin"
            | "home"
            | "email"
            | "phone"
            | "address"
            | "name"
            | "lat"
            | "lon"
            | "lng"
            | "latitude"
            | "longitude"
            | "gps"
    )
}

fn refuse_personal(v: &Value) -> bool {
    match v {
        Value::Object(map) => map
            .iter()
            .any(|(k, child)| personal_key(k) || refuse_personal(child)),
        Value::Array(items) => items.iter().any(refuse_personal),
        _ => false,
    }
}

fn req_f64(root: &Value, key: &str) -> Result<f64, &'static str> {
    match root.get(key) {
        Some(Value::Number(n)) => n.as_f64().filter(|x| x.is_finite()).ok_or("bad sample"),
        Some(_) => Err("bad sample"),
        None => Err("unreadable input"),
    }
}

fn opt_f64(root: &Value, key: &str) -> Result<Option<f64>, &'static str> {
    match root.get(key) {
        None => Ok(None),
        Some(Value::Number(n)) => n
            .as_f64()
            .filter(|x| x.is_finite())
            .map(Some)
            .ok_or("bad sample"),
        Some(_) => Err("bad sample"),
    }
}

fn f64_series(root: &Value, key: &str) -> Result<Vec<f64>, &'static str> {
    let Some(arr) = root.get(key).and_then(Value::as_array) else {
        return Err("unreadable input");
    };
    if arr.is_empty() || arr.len() > MAX_SAMPLES {
        return Err("bad sample");
    }
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let x = item
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or("bad sample")?;
        out.push(x);
    }
    Ok(out)
}

fn road_series(root: &Value, n: usize, t_amb: f64) -> Result<Vec<f64>, &'static str> {
    match root.get("t_road_c") {
        None => Ok(vec![t_amb; n]),
        Some(Value::Number(num)) => {
            let t = num
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or("bad temperature")?;
            Ok(vec![t; n])
        }
        Some(Value::Array(arr)) => {
            if arr.len() != n {
                return Err("bad sample");
            }
            let mut out = Vec::with_capacity(n);
            for item in arr {
                out.push(
                    item.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or("bad temperature")?,
                );
            }
            Ok(out)
        }
        Some(_) => Err("bad temperature"),
    }
}

fn demand_series(root: &Value, n: usize) -> Result<Option<Vec<f64>>, &'static str> {
    match root.get("a_req_ms2") {
        None => Ok(None),
        Some(Value::Array(arr)) => {
            if arr.len() != n {
                return Err("bad sample");
            }
            let mut out = Vec::with_capacity(n);
            for item in arr {
                out.push(
                    item.as_f64()
                        .filter(|x| x.is_finite())
                        .ok_or("bad sample")?,
                );
            }
            Ok(Some(out))
        }
        Some(_) => Err("bad sample"),
    }
}

fn parse_surface(s: &str) -> Result<Surface, &'static str> {
    match s {
        "dry_asphalt" => Ok(Surface::DryAsphalt),
        "cold_salted_asphalt" => Ok(Surface::ColdSaltedAsphalt),
        "wet_asphalt" => Ok(Surface::WetAsphalt),
        "packed_snow" => Ok(Surface::PackedSnow),
        "black_ice" => Ok(Surface::BlackIce),
        _ => Err("bad surface"),
    }
}

fn parse_compound(s: &str) -> Result<Compound, &'static str> {
    match s {
        "winter" => Ok(Compound::Winter),
        "all_season" => Ok(Compound::AllSeason),
        _ => Err("bad compound"),
    }
}

fn surface_key(s: Surface) -> &'static str {
    match s {
        Surface::DryAsphalt => "dry_asphalt",
        Surface::ColdSaltedAsphalt => "cold_salted_asphalt",
        Surface::WetAsphalt => "wet_asphalt",
        Surface::PackedSnow => "packed_snow",
        Surface::BlackIce => "black_ice",
    }
}

fn compound_key(c: Compound) -> &'static str {
    match c {
        Compound::Winter => "winter",
        Compound::AllSeason => "all_season",
    }
}

fn parse_input(root: &Value) -> Result<ThermalTractionIn, &'static str> {
    if !root.is_object() {
        return Err("unreadable input");
    }
    let dt_s = req_f64(root, "dt_s")?;
    let t_amb_c = req_f64(root, "t_amb_c")?;
    let p_fric_w = f64_series(root, "p_fric_w")?;
    let v_ms = f64_series(root, "v_ms")?;
    if p_fric_w.len() != v_ms.len() {
        return Err("bad sample");
    }
    let n = p_fric_w.len();
    let surface = match root.get("surface") {
        None => Surface::DryAsphalt,
        Some(Value::String(s)) => parse_surface(s)?,
        Some(_) => return Err("bad surface"),
    };
    let compound = match root.get("compound") {
        None => Compound::AllSeason,
        Some(Value::String(s)) => parse_compound(s)?,
        Some(_) => return Err("bad compound"),
    };
    Ok(ThermalTractionIn {
        dt_s,
        t_amb_c,
        bias_front: opt_f64(root, "bias_front")?.unwrap_or(BIAS_DEFAULT),
        mass_kg: opt_f64(root, "mass_kg")?.unwrap_or(MASS_KG),
        highway_ms: opt_f64(root, "highway_ms")?.unwrap_or(HIGHWAY_MS),
        surface,
        compound,
        t_road_c: road_series(root, n, t_amb_c)?,
        a_req_ms2: demand_series(root, n)?,
        p_fric_w,
        v_ms,
    })
}

fn render(input: &ThermalTractionIn, out: &ThermalTractionResult) -> String {
    json!({
        "ok": true,
        "model": "thermal-traction-2node",
        "dt_s": input.dt_s,
        "n": out.t_front_c.len(),
        "n_substeps": out.n_substeps,
        "bias_front": input.bias_front,
        "t_amb_c": input.t_amb_c,
        "mass_kg": input.mass_kg,
        "highway_ms": input.highway_ms,
        "surface": surface_key(input.surface),
        "compound": compound_key(input.compound),
        "thermal": {
            "t_front_c": &out.t_front_c,
            "t_rear_c": &out.t_rear_c,
            "t_pad_front_c": &out.t_pad_front_c,
            "t_pad_rear_c": &out.t_pad_rear_c,
            "peak_front_c": out.peak_front_c,
            "peak_rear_c": out.peak_rear_c,
            "delta_front_c": out.delta_front_c,
            "delta_rear_c": out.delta_rear_c,
            "peak_pad_c": out.peak_pad_c,
            "fade_margin_street_c": out.fade_margin_street_c,
            "fade_margin_severe_c": out.fade_margin_severe_c,
            "half_life_front_s": out.half_life_front_s,
            "half_life_rear_s": out.half_life_rear_s,
            "energy": {
                "e_in_friction_j": out.energy.e_in_friction_j,
                "delta_e_thermal_j": out.energy.delta_e_thermal_j,
                "delta_e_front_j": out.energy.delta_e_front_j,
                "delta_e_rear_j": out.energy.delta_e_rear_j,
                "e_convected_j": out.energy.e_convected_j,
                "e_radiated_j": out.energy.e_radiated_j,
                "residual_j": out.energy.residual_j,
                "max_step_residual_j": out.energy.max_step_residual_j
            }
        },
        "traction": {
            "mu": &out.mu,
            "a_tire_ms2": &out.a_tire_ms2,
            "a_brake_ms2": &out.a_brake_ms2,
            "a_avail_ms2": &out.a_avail_ms2,
            "a_req_ms2": &out.a_req_ms2,
            "a_fric_ms2": &out.a_fric_ms2,
            "util_ratio": &out.util_ratio,
            "abs_margin": &out.abs_margin,
            "abs_margin_ms2": &out.abs_margin_ms2,
            "grip_exceedances": out.grip_exceedances
        }
    })
    .to_string()
}

pub fn solve_thermal_traction_json(input_json: &str) -> String {
    let root = match serde_json::from_str::<Value>(input_json) {
        Ok(v) => v,
        Err(_) => return fail("unreadable input"),
    };
    if refuse_personal(&root) {
        return fail("personal fields refused");
    }
    let input = match parse_input(&root) {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    match solve_thermal_traction(&input) {
        Ok(out) => render(&input, &out),
        Err(e) => fail(e),
    }
}

#[cfg(test)]
mod tests {
    use super::{advance_coast, pad_fade_factor, AVAIL_FLOOR, UTIL_SAT, *};
    use crate::const_set::{G, MASS_KG, SPEED_GATE_MS};
    use serde_json::{json, Value};
    use std::f64::consts::PI;

    fn drive(t_amb: f64, p: Vec<f64>, v: Vec<f64>) -> ThermalTractionIn {
        let n = p.len();
        ThermalTractionIn {
            dt_s: 0.5,
            t_amb_c: t_amb,
            bias_front: 0.7,
            mass_kg: MASS_KG,
            highway_ms: 29.0,
            surface: Surface::DryAsphalt,
            compound: Compound::Winter,
            p_fric_w: p,
            v_ms: v,
            t_road_c: vec![t_amb; n],
            a_req_ms2: None,
        }
    }

    fn ulp_tol(scale: f64, steps: u64) -> f64 {
        (steps.max(1) as f64) * f64::EPSILON * scale.max(1.0) * 256.0
    }

    fn assert_closed(out: &ThermalTractionResult) {
        let b = &out.energy;
        let scale = b
            .e_in_friction_j
            .abs()
            .max(b.delta_e_thermal_j.abs())
            .max(b.e_convected_j.abs())
            .max(b.e_radiated_j.abs())
            .max(1.0);
        let tol = ulp_tol(scale, out.n_substeps);
        let closed = b.e_in_friction_j
            - b.delta_e_thermal_j
            - b.e_convected_j
            - b.e_radiated_j
            - b.residual_j;
        assert!(
            b.residual_j.abs() <= tol,
            "residual {} tol {} scale {}",
            b.residual_j,
            tol,
            scale
        );
        assert!(
            b.max_step_residual_j <= tol,
            "step residual {} tol {}",
            b.max_step_residual_j,
            tol
        );
        assert!(closed.abs() <= tol, "closure {} tol {}", closed, tol);
        assert!((b.delta_e_front_j + b.delta_e_rear_j - b.delta_e_thermal_j).abs() <= tol);
        let n = out.t_front_c.len();
        assert!(n > 0);
        assert_eq!(out.t_rear_c.len(), n);
        assert_eq!(out.t_pad_front_c.len(), n);
        assert_eq!(out.t_pad_rear_c.len(), n);
        assert_eq!(out.mu.len(), n);
        assert_eq!(out.a_avail_ms2.len(), n);
        assert_eq!(out.a_req_ms2.len(), n);
        assert_eq!(out.util_ratio.len(), n);
        assert_eq!(out.abs_margin.len(), n);
        for i in 0..n {
            assert!(out.t_pad_front_c[i] + 1e-9 >= out.t_front_c[i]);
            assert!(out.t_pad_rear_c[i] + 1e-9 >= out.t_rear_c[i]);
            let expect = out.a_tire_ms2[i].min(out.a_brake_ms2[i]);
            assert!((out.a_avail_ms2[i] - expect).abs() <= 1e-9);
            assert!((out.a_tire_ms2[i] - out.mu[i] * G).abs() <= 1e-9);
            let braking = out.a_req_ms2[i].max(0.0);
            let ratio = if out.a_avail_ms2[i] > AVAIL_FLOOR {
                braking / out.a_avail_ms2[i]
            } else if braking > 0.0 {
                UTIL_SAT
            } else {
                0.0
            };
            assert!((out.util_ratio[i] - ratio).abs() <= 1e-9);
            assert!((out.abs_margin[i] - (1.0 - out.util_ratio[i])).abs() <= 1e-9);
            assert!((out.abs_margin_ms2[i] - (out.a_avail_ms2[i] - braking)).abs() <= 1e-9);
        }
    }

    fn solved(input: &ThermalTractionIn) -> ThermalTractionResult {
        let out = solve_thermal_traction(input).expect("solve");
        assert_closed(&out);
        out
    }

    #[test]
    fn cast_iron_cp_matches_its_energy_integral() {
        assert!((cp_cast_iron(0.0) - 496.0).abs() < 1e-12);
        assert!((cp_cast_iron(250.0) - 576.0).abs() < 1e-9);
        assert!(cp_cast_iron(400.0) > cp_cast_iron(0.0));
        let mass = 14.0;
        for t in [-40.0, -5.0, 0.0, 18.0, 120.0, 350.0, 620.0] {
            let back = temperature_from_energy_c(mass, thermal_energy_j(mass, t)).expect("invert");
            assert!((back - t).abs() < 1e-8, "t={t} back={back}");
        }
        let m = 11.0;
        let t = 80.0;
        let d = 1.0e-3;
        let num = (thermal_energy_j(m, t + d) - thermal_energy_j(m, t)) / d;
        let mid = m * cp_cast_iron(t + 0.5 * d);
        assert!((num - mid).abs() < 1e-5);
    }

    #[test]
    fn conductivity_falls_with_temperature_and_floors() {
        assert!((k_cast_iron(0.0) - 50.0).abs() < 1e-12);
        assert!((k_cast_iron(100.0) - (50.0 - 0.028 * 100.0)).abs() < 1e-12);
        assert!(k_cast_iron(0.0) > k_cast_iron(400.0));
        assert!((k_cast_iron(5000.0) - 22.0).abs() < 1e-12);
    }

    #[test]
    fn convection_is_h0_plus_h1_times_speed_to_the_0_8() {
        assert!((h_conv(0.0) - 12.0).abs() < 1e-15);
        let v = 16.0_f64;
        let expect = 12.0 + 7.5 * v.powf(0.8);
        assert!((h_conv(v) - expect).abs() < 1e-12);
        assert!(h_conv(29.0) > h_conv(10.0) && h_conv(10.0) > h_conv(0.0));
        let axle = front_disc().axle();
        let q = q_conv_w(axle, 90.0, 10.0, v);
        assert!((q - expect * axle.a_conv_m2 * 80.0).abs() < 1e-8);
        assert!(q_conv_w(axle, 10.0, 10.0, v).abs() < 1e-12);
    }

    #[test]
    fn radiation_is_stefan_boltzmann_on_the_external_area() {
        let axle = front_disc().axle();
        let t = 180.0;
        let tamb = -10.0;
        let q = q_rad_w(axle, t, tamb);
        let tk = t + 273.15;
        let ta = tamb + 273.15;
        let expect = 0.78 * 5.670374419e-8 * axle.a_rad_m2 * (tk.powi(4) - ta.powi(4));
        assert!((q - expect).abs() <= 1e-8 * expect.abs().max(1.0));
        assert!(q > 0.0);
        assert!(q_rad_w(axle, tamb, tamb).abs() < 1e-9);
    }

    #[test]
    fn vented_355_and_335_pairs_follow_the_annulus() {
        let check = |g: DiscGeom| {
            let r_out = 0.5 * g.outer_diameter_m;
            assert!(
                g.hat_radius_m > 0.0
                    && g.hat_radius_m < g.rub_inner_radius_m
                    && g.rub_inner_radius_m < r_out
            );
            assert!(g.cheek_m > 0.0 && g.cheek_m < g.thickness_m);
            assert_eq!(g.rotors, 2);
            let metal = PI * (r_out * r_out - g.hat_radius_m * g.hat_radius_m);
            let rub = PI * (r_out * r_out - g.rub_inner_radius_m * g.rub_inner_radius_m);
            let faces = 2.0 * rub;
            let rim = 2.0 * PI * r_out * g.thickness_m;
            let n = f64::from(g.rotors);
            let axle = g.axle();
            assert!((axle.mass_kg - 7150.0 * metal * g.thickness_m * 0.68 * n).abs() < 1e-8);
            assert!((axle.a_conv_m2 - (2.5 * faces + rim) * n).abs() < 1e-8);
            assert!((axle.a_rad_m2 - (faces + rim) * n).abs() < 1e-8);
            assert!((axle.a_swept_m2 - faces * n).abs() < 1e-8);
            assert!((axle.l_cond_m - 0.5 * g.cheek_m).abs() < 1e-15);
            assert!(axle.a_conv_m2 > axle.a_rad_m2);
        };
        let front = front_disc();
        let rear = rear_disc();
        assert!((front.outer_diameter_m - 0.355).abs() < 1e-15);
        assert!((rear.outer_diameter_m - 0.335).abs() < 1e-15);
        check(front);
        check(rear);
        let fa = front.axle();
        let ra = rear.axle();
        assert!(fa.mass_kg > 14.0 && fa.mass_kg < 24.0);
        assert!(ra.mass_kg > 10.0 && ra.mass_kg < 16.0);
        assert!(fa.mass_kg > ra.mass_kg);
    }

    #[test]
    fn pad_interface_rises_only_while_power_flows() {
        let axle = front_disc().axle();
        assert!((pad_interface_c(axle, 40.0, 0.0) - 40.0).abs() < 1e-12);
        let p = 80_000.0;
        let rise_cold = pad_interface_c(axle, 20.0, p) - 20.0;
        let rise_hot = pad_interface_c(axle, 400.0, p) - 400.0;
        assert!(rise_cold > 0.0);
        assert!(rise_hot > rise_cold);
    }

    #[test]
    fn fade_holds_until_350_c_and_folds_above_it() {
        assert!((pad_fade_factor(200.0) - 1.0).abs() < 1e-15);
        assert!((pad_fade_factor(350.0) - 1.0).abs() < 1e-15);
        assert!((pad_fade_factor(430.0) - (-80.0 / 80.0_f64).exp()).abs() < 1e-12);
        assert!(pad_fade_factor(500.0) < pad_fade_factor(360.0));
        assert!((pad_fade_factor(500.0) - (-(150.0_f64 / 80.0)).exp()).abs() < 1e-12);
    }

    #[test]
    fn first_step_from_ambient_splits_friction_by_bias_with_zero_cooling() {
        let mut input = drive(5.0, vec![50_000.0], vec![10.0]);
        input.dt_s = 0.2;
        input.bias_front = 0.7;
        let out = solved(&input);
        assert_eq!(out.n_substeps, 1);
        assert!(out.energy.e_convected_j.abs() < 1e-12);
        assert!(out.energy.e_radiated_j.abs() < 1e-12);
        let e_step = 50_000.0 * 0.2;
        let share_f = 0.7 * e_step;
        let share_r = e_step - share_f;
        assert!((out.energy.delta_e_front_j - share_f).abs() < 1e-8);
        assert!((out.energy.delta_e_rear_j - share_r).abs() < 1e-8);
        assert!((out.energy.delta_e_front_j / out.energy.delta_e_rear_j - 0.7 / 0.3).abs() < 1e-9);
        let front = front_disc().axle();
        let rear = rear_disc().axle();
        let t_f = temperature_from_energy_c(
            front.mass_kg,
            thermal_energy_j(front.mass_kg, 5.0) + share_f,
        )
        .unwrap();
        let t_r =
            temperature_from_energy_c(rear.mass_kg, thermal_energy_j(rear.mass_kg, 5.0) + share_r)
                .unwrap();
        assert!((out.t_front_c[0] - t_f).abs() < 1e-8);
        assert!((out.t_rear_c[0] - t_r).abs() < 1e-8);
        assert!(out.t_front_c[0] > out.t_rear_c[0]);
        assert!(out.t_pad_front_c[0] > out.t_front_c[0]);
    }

    #[test]
    fn bias_moves_heat_between_the_axles() {
        let mut hi = drive(8.0, vec![40_000.0], vec![12.0]);
        hi.dt_s = 0.2;
        hi.bias_front = 0.85;
        let mut lo = hi.clone();
        lo.bias_front = 0.4;
        let hot_front = solved(&hi);
        let more_rear = solved(&lo);
        assert!(hot_front.t_front_c[0] > more_rear.t_front_c[0]);
        assert!(hot_front.t_rear_c[0] < more_rear.t_rear_c[0]);
        let mut only = hi.clone();
        only.bias_front = 1.0;
        let front_only = solved(&only);
        assert!(front_only.energy.delta_e_rear_j.abs() < 1e-8);
        assert!((front_only.t_rear_c[0] - 8.0).abs() < 1e-6);
        assert!(front_only.peak_front_c > 8.0);
    }

    #[test]
    fn highway_speed_cools_the_rotor_faster_than_a_stop() {
        let n = 60;
        let p = vec![50_000.0; n];
        let mut slow = drive(0.0, p.clone(), vec![0.0; n]);
        let mut fast = drive(0.0, p, vec![29.0; n]);
        slow.dt_s = 0.5;
        fast.dt_s = 0.5;
        let parked = solved(&slow);
        let highway = solved(&fast);
        let t_park = *parked.t_front_c.last().unwrap();
        let t_hwy = *highway.t_front_c.last().unwrap();
        assert!(t_hwy < t_park - 1.0);
        assert!(highway.energy.e_convected_j > parked.energy.e_convected_j);
    }

    #[test]
    fn a_power_off_step_cools_and_still_closes() {
        let mut input = drive(10.0, vec![80_000.0, 0.0], vec![12.0, 12.0]);
        input.dt_s = 0.5;
        let out = solved(&input);
        assert!(out.t_front_c[1] < out.t_front_c[0]);
        assert!(out.t_rear_c[1] < out.t_rear_c[0]);
        assert!(out.energy.e_convected_j > 0.0);
        assert!(out.energy.e_radiated_j > 0.0);
        assert!((out.t_pad_front_c[1] - out.t_front_c[1]).abs() < 1e-9);
    }

    #[test]
    fn constant_step_residual_stays_near_machine_precision() {
        let n = 500;
        let mut p = Vec::with_capacity(n);
        let mut v = Vec::with_capacity(n);
        for i in 0..n {
            p.push(if i % 40 < 15 { 60_000.0 } else { 0.0 });
            v.push(12.0 + (i % 25) as f64 * 0.4);
        }
        assert!(v.iter().all(|s| *s <= 33.0));
        let mut input = drive(-15.0, p, v);
        input.dt_s = 0.5;
        input.bias_front = 0.7;
        input.surface = Surface::PackedSnow;
        input.compound = Compound::Winter;
        input.t_road_c = vec![-12.0; n];
        let out = solved(&input);
        assert!(out.energy.e_in_friction_j > 1.0e6);
        assert!(out.energy.delta_e_thermal_j > 0.0);
        assert!(out.energy.e_convected_j > out.energy.e_radiated_j);
        assert!(out.energy.e_radiated_j > 100.0);
        assert!(out.delta_front_c > 40.0);
        assert!(out.peak_front_c > out.peak_rear_c);
        assert!(
            (out.half_life_front_s
                - cooldown_half_life_s(front_disc().axle(), out.peak_front_c, -15.0, 29.0))
            .abs()
                < 1e-6
        );
        assert!(
            (out.half_life_rear_s
                - cooldown_half_life_s(rear_disc().axle(), out.peak_rear_c, -15.0, 29.0))
            .abs()
                < 1e-6
        );
        assert!(out.half_life_front_s > 1.0);
        let booked = input.p_fric_w.iter().sum::<f64>() * input.dt_s;
        let scale = booked.max(1.0);
        assert!((out.energy.e_in_friction_j - booked).abs() <= ulp_tol(scale, out.n_substeps));
    }

    #[test]
    fn cold_margins_are_the_street_and_severe_onsets() {
        let out = solved(&drive(10.0, vec![0.0, 0.0], vec![8.0, 8.0]));
        assert!((out.peak_pad_c - 10.0).abs() < 1e-6);
        assert!((out.fade_margin_street_c - (350.0 - out.peak_pad_c)).abs() < 1e-9);
        assert!((out.fade_margin_severe_c - (500.0 - out.peak_pad_c)).abs() < 1e-9);
        assert!((out.fade_margin_severe_c - out.fade_margin_street_c - 150.0).abs() < 1e-9);
        assert!(out.half_life_front_s.abs() < 1e-12);
        assert!(out.energy.e_in_friction_j.abs() < 1e-12);
        assert!((out.a_brake_ms2[0] - 11.0).abs() < 1e-12);
    }

    #[test]
    fn a_sustained_legal_speed_brake_consumes_street_fade_margin() {
        let n = 100;
        let mut input = drive(20.0, vec![200_000.0; n], vec![20.0; n]);
        input.dt_s = 0.5;
        input.compound = Compound::AllSeason;
        input.surface = Surface::DryAsphalt;
        input.a_req_ms2 = Some(vec![3.0; n]);
        let hot = solved(&input);
        assert!(hot.peak_pad_c > 380.0, "peak pad {}", hot.peak_pad_c);
        assert!(hot.peak_front_c < 2200.0, "peak front {}", hot.peak_front_c);
        assert!(hot.fade_margin_street_c < 0.0);
        assert!((hot.fade_margin_street_c - (350.0 - hot.peak_pad_c)).abs() < 1e-9);
        assert!((hot.fade_margin_severe_c - (500.0 - hot.peak_pad_c)).abs() < 1e-9);
        let last = n - 1;
        assert!(hot.a_brake_ms2[last] < hot.a_tire_ms2[last]);
        assert!((hot.a_avail_ms2[last] - hot.a_brake_ms2[last]).abs() < 1e-9);
        let cold = solved(&drive(20.0, vec![0.0], vec![20.0]));
        assert!(hot.a_avail_ms2[last] < cold.a_avail_ms2[0] - 1.0);
    }

    #[test]
    fn cooldown_half_life_hits_half_the_rise_and_shrinks_with_speed() {
        let axle = front_disc().axle();
        let t_amb = 0.0;
        let t_peak = 180.0;
        let highway = cooldown_half_life_s(axle, t_peak, t_amb, 29.0);
        let mid_speed = cooldown_half_life_s(axle, t_peak, t_amb, 10.0);
        let parked = cooldown_half_life_s(axle, t_peak, t_amb, 0.0);
        assert!(highway > 5.0 && highway < 3600.0);
        assert!(parked > mid_speed && mid_speed > highway);
        assert!(parked > 2.0 * highway);
        let at_half = advance_coast(axle, t_peak, t_amb, 29.0, highway).unwrap();
        assert!((at_half - 90.0).abs() < 1e-3, "landed at {at_half}");
        let early = advance_coast(axle, t_peak, t_amb, 29.0, 0.5 * highway).unwrap();
        assert!(early > 90.0 + 5.0, "early {early}");
        assert!(cooldown_half_life_s(axle, t_amb + 0.01, t_amb, 29.0).abs() < 1e-15);
    }

    #[test]
    fn winter_compound_resists_the_cold_that_stiffens_all_season() {
        let dry = Surface::DryAsphalt;
        let snow = Surface::PackedSnow;
        let ice = Surface::BlackIce;
        let w_cold = mu(-25.0, dry, 10.0, Compound::Winter);
        let a_cold = mu(-25.0, dry, 10.0, Compound::AllSeason);
        assert!(w_cold > a_cold * 1.5);
        let w_warm = mu(15.0, dry, 0.0, Compound::Winter);
        let a_warm = mu(15.0, dry, 0.0, Compound::AllSeason);
        assert!(a_warm > w_warm);
        assert!(w_warm > 0.8 && a_warm < 1.15);
        let w_m5 = mu(-5.0, dry, 0.0, Compound::Winter);
        let w_m25 = mu(-25.0, dry, 0.0, Compound::Winter);
        assert!((w_m5 - w_m25).abs() / w_m5 < 0.03);
        let a5 = mu(-5.0, dry, 0.0, Compound::AllSeason);
        let a15 = mu(-15.0, dry, 0.0, Compound::AllSeason);
        let a25 = mu(-25.0, dry, 0.0, Compound::AllSeason);
        let a35 = mu(-35.0, dry, 0.0, Compound::AllSeason);
        assert!(a5 > a15 && a15 > a25 && a25 > a35);
        assert!(mu(0.0, dry, 0.0, Compound::Winter) * 0.85 > mu(45.0, dry, 0.0, Compound::Winter));
        let as0 = mu(0.0, dry, 0.0, Compound::AllSeason);
        let as45 = mu(45.0, dry, 0.0, Compound::AllSeason);
        assert!(as45 > as0 * 0.97);
        assert!(
            mu(-10.0, snow, 8.0, Compound::Winter)
                > mu(-10.0, snow, 8.0, Compound::AllSeason) * 1.25
        );
        assert!(
            mu(-8.0, ice, 6.0, Compound::Winter) > mu(-8.0, ice, 6.0, Compound::AllSeason) * 1.4
        );
    }

    #[test]
    fn cold_road_mu_orders_dry_above_salt_wet_snow_and_ice() {
        let t = -5.0;
        let v = 8.0;
        let c = Compound::Winter;
        let dry = mu(t, Surface::DryAsphalt, v, c);
        let salt = mu(t, Surface::ColdSaltedAsphalt, v, c);
        let wet = mu(t, Surface::WetAsphalt, v, c);
        let snow = mu(t, Surface::PackedSnow, v, c);
        let ice = mu(t, Surface::BlackIce, v, c);
        assert!(dry > salt + 0.02);
        assert!(salt > wet + 0.02);
        assert!(wet > snow + 0.02);
        assert!(snow > ice + 0.02);
        assert!(dry > 0.7);
        assert!(ice < 0.25);
        assert!(ice > 0.02);
    }

    #[test]
    fn wet_film_decays_faster_with_speed_than_dry_hysteresis() {
        let slow = 5.0;
        let fast = 32.0;
        let wet_ratio = mu(8.0, Surface::WetAsphalt, slow, Compound::AllSeason)
            / mu(8.0, Surface::WetAsphalt, fast, Compound::AllSeason);
        let dry_ratio = mu(8.0, Surface::DryAsphalt, slow, Compound::AllSeason)
            / mu(8.0, Surface::DryAsphalt, fast, Compound::AllSeason);
        assert!(wet_ratio > 2.0);
        assert!(dry_ratio < 1.3);
        assert!(wet_ratio > dry_ratio * 1.5);
        assert!(fast <= 33.0);
    }

    #[test]
    fn demand_sign_sets_the_utilized_friction_ratio() {
        let mut braking = drive(
            12.0,
            vec![5_000.0, 5_000.0, 5_000.0],
            vec![20.0, 18.0, 16.0],
        );
        braking.dt_s = 0.5;
        let out = solved(&braking);
        assert!((out.a_req_ms2[0] - 4.0).abs() < 1e-12);
        assert!((out.a_req_ms2[1] - 4.0).abs() < 1e-12);
        assert!((out.a_req_ms2[2] - 4.0).abs() < 1e-12);
        assert!(out.util_ratio[0] > 0.0 && out.abs_margin[0] < 1.0);
        let mut accel = drive(12.0, vec![0.0, 0.0], vec![10.0, 12.0]);
        accel.dt_s = 0.5;
        let up = solved(&accel);
        assert!((up.a_req_ms2[0] + 4.0).abs() < 1e-12);
        assert!(up.util_ratio[0].abs() < 1e-12);
        assert!((up.abs_margin[0] - 1.0).abs() < 1e-12);
    }

    #[test]
    fn explicit_demand_is_independent_of_friction_power() {
        let mut input = drive(15.0, vec![30_000.0], vec![16.0]);
        input.a_req_ms2 = Some(vec![1.5]);
        input.compound = Compound::AllSeason;
        let out = solved(&input);
        assert!((out.a_req_ms2[0] - 1.5).abs() < 1e-12);
        assert!((out.a_fric_ms2[0] - 30_000.0 / (1992.0 * 16.0)).abs() < 1e-9);
        assert!((out.a_fric_ms2[0] - 1.5).abs() > 0.2);
        assert!((out.util_ratio[0] - 1.5 / out.a_avail_ms2[0]).abs() < 1e-12);
        assert!(out.util_ratio[0] < 0.3);
        assert!(out.abs_margin[0] > 0.7);
        assert!((out.a_brake_ms2[0] - 11.0).abs() < 1e-9);
        assert_eq!(out.grip_exceedances, 0);
    }

    #[test]
    fn black_ice_demand_has_negative_abs_margin_and_the_tire_binds() {
        let mut input = drive(-5.0, vec![4_000.0], vec![12.0]);
        input.surface = Surface::BlackIce;
        input.compound = Compound::Winter;
        input.t_road_c = vec![-5.0];
        input.a_req_ms2 = Some(vec![4.0]);
        let out = solved(&input);
        assert!(out.util_ratio[0] > 1.5);
        assert!(out.abs_margin[0] < 0.0);
        assert!(out.abs_margin_ms2[0] < 0.0);
        assert!((out.a_avail_ms2[0] - out.a_tire_ms2[0]).abs() < 1e-12);
        assert!(out.a_brake_ms2[0] > out.a_tire_ms2[0] + 5.0);
        assert!(out.a_avail_ms2[0] < 2.5);
        let mut over = input.clone();
        over.p_fric_w = vec![149_400.0];
        over.v_ms = vec![15.0];
        over.a_req_ms2 = Some(vec![1.0]);
        let forced = solved(&over);
        assert!((forced.a_fric_ms2[0] - 5.0).abs() < 1e-9);
        assert!(forced.a_fric_ms2[0] > forced.a_avail_ms2[0]);
        assert_eq!(forced.grip_exceedances, 1);
    }

    #[test]
    fn speed_gate_and_bad_inputs_are_refused() {
        let mut over = drive(0.0, vec![0.0], vec![SPEED_GATE_MS + 1.0]);
        assert_eq!(
            solve_thermal_traction(&over).unwrap_err(),
            "above speed gate"
        );
        over.v_ms = vec![SPEED_GATE_MS];
        assert!(solve_thermal_traction(&over).is_ok());
        assert_eq!(
            solve_thermal_traction(&drive(0.0, vec![], vec![])).unwrap_err(),
            "bad sample"
        );
        assert_eq!(
            solve_thermal_traction(&drive(0.0, vec![1.0], vec![1.0, 1.0])).unwrap_err(),
            "bad sample"
        );
        let mut neg_p = drive(0.0, vec![-1.0], vec![5.0]);
        assert_eq!(solve_thermal_traction(&neg_p).unwrap_err(), "bad sample");
        neg_p.p_fric_w = vec![1.0e6 + 1.0];
        assert_eq!(solve_thermal_traction(&neg_p).unwrap_err(), "bad sample");
        let mut neg_v = drive(0.0, vec![0.0], vec![-0.1]);
        assert_eq!(solve_thermal_traction(&neg_v).unwrap_err(), "bad sample");
        neg_v.v_ms = vec![f64::NAN];
        assert_eq!(solve_thermal_traction(&neg_v).unwrap_err(), "bad sample");
        let mut step = drive(0.0, vec![0.0], vec![5.0]);
        step.dt_s = 0.0;
        assert_eq!(solve_thermal_traction(&step).unwrap_err(), "bad step");
        step.dt_s = 31.0;
        assert_eq!(solve_thermal_traction(&step).unwrap_err(), "bad step");
        let mut bias = drive(0.0, vec![0.0], vec![5.0]);
        bias.bias_front = 1.1;
        assert_eq!(solve_thermal_traction(&bias).unwrap_err(), "bad bias");
        bias.bias_front = -0.01;
        assert_eq!(solve_thermal_traction(&bias).unwrap_err(), "bad bias");
        let mut temp = drive(90.0, vec![0.0], vec![5.0]);
        assert_eq!(
            solve_thermal_traction(&temp).unwrap_err(),
            "bad temperature"
        );
        temp.t_amb_c = 0.0;
        temp.t_road_c = vec![-90.0];
        assert_eq!(
            solve_thermal_traction(&temp).unwrap_err(),
            "bad temperature"
        );
        let mut mass = drive(0.0, vec![0.0], vec![5.0]);
        mass.mass_kg = 10.0;
        assert_eq!(solve_thermal_traction(&mass).unwrap_err(), "bad mass");
        let mut hwy = drive(0.0, vec![0.0], vec![5.0]);
        hwy.highway_ms = 50.0;
        assert_eq!(
            solve_thermal_traction(&hwy).unwrap_err(),
            "bad highway speed"
        );
        let mut demand = drive(0.0, vec![0.0], vec![5.0]);
        demand.a_req_ms2 = Some(vec![80.0]);
        assert_eq!(solve_thermal_traction(&demand).unwrap_err(), "bad sample");
        let mut big = drive(0.0, vec![0.0; 20_001], vec![0.0; 20_001]);
        big.t_road_c = vec![0.0; 20_001];
        assert_eq!(solve_thermal_traction(&big).unwrap_err(), "bad sample");
    }

    #[test]
    fn json_synthetic_stop_closes_the_balance_and_defaults_the_chassis() {
        let speeds = vec![24.0, 22.0, 20.0, 18.0, 16.0, 14.0, 12.0, 12.0];
        assert!(speeds.iter().all(|s| *s <= 33.0));
        let body = json!({
            "dt_s": 0.5,
            "t_amb_c": -6.0,
            "t_road_c": -8.0,
            "bias_front": 0.7,
            "surface": "cold_salted_asphalt",
            "compound": "winter",
            "v_ms": speeds,
            "p_fric_w": [0.0, 45_000.0, 70_000.0, 80_000.0, 60_000.0, 30_000.0, 5_000.0, 0.0]
        })
        .to_string();
        let text = solve_thermal_traction_json(&body);
        assert!(!text.contains("vin"));
        assert!(!text.contains("lat"));
        assert!(!text.contains("lon"));
        assert!(!text.contains("home"));
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["model"], "thermal-traction-2node");
        assert_eq!(v["n"], 8);
        assert_eq!(v["surface"], "cold_salted_asphalt");
        assert_eq!(v["compound"], "winter");
        assert!((v["bias_front"].as_f64().unwrap() - 0.7).abs() < 1e-15);
        assert!((v["highway_ms"].as_f64().unwrap() - 29.0).abs() < 1e-15);
        assert!((v["mass_kg"].as_f64().unwrap() - 1992.0).abs() < 1e-9);
        let e = &v["thermal"]["energy"];
        let e_in = e["e_in_friction_j"].as_f64().unwrap();
        let delta = e["delta_e_thermal_j"].as_f64().unwrap();
        let conv = e["e_convected_j"].as_f64().unwrap();
        let rad = e["e_radiated_j"].as_f64().unwrap();
        let residual = e["residual_j"].as_f64().unwrap();
        let scale = e_in
            .abs()
            .max(delta.abs())
            .max(conv.abs())
            .max(rad.abs())
            .max(1.0);
        let steps = v["n_substeps"].as_u64().unwrap();
        assert!(
            residual.abs() <= ulp_tol(scale, steps),
            "residual {residual}"
        );
        let closed = e_in - delta - conv - rad - residual;
        assert!(closed.abs() <= ulp_tol(scale, 8));
        assert!(v["thermal"]["peak_front_c"].as_f64().unwrap() > -6.0);
        assert!(v["thermal"]["delta_front_c"].as_f64().unwrap() > 0.0);
        assert_eq!(v["thermal"]["t_front_c"].as_array().unwrap().len(), 8);
        assert_eq!(v["traction"]["a_avail_ms2"].as_array().unwrap().len(), 8);
        let util = v["traction"]["util_ratio"].as_array().unwrap();
        assert!(util.iter().any(|u| u.as_f64().unwrap() > 0.2));
        assert!(util.iter().all(|u| u.as_f64().unwrap().is_finite()));
        let bare =
            json!({"dt_s": 0.5, "t_amb_c": 0, "p_fric_w": [0.0], "v_ms": [10.0]}).to_string();
        let defaults: Value = serde_json::from_str(&solve_thermal_traction_json(&bare)).unwrap();
        assert_eq!(defaults["ok"], true);
        assert!((defaults["bias_front"].as_f64().unwrap() - 0.7).abs() < 1e-15);
        assert!((defaults["highway_ms"].as_f64().unwrap() - 29.0).abs() < 1e-15);
        assert!((defaults["mass_kg"].as_f64().unwrap() - 1992.0).abs() < 1e-9);
        assert_eq!(defaults["surface"], "dry_asphalt");
        assert_eq!(defaults["compound"], "all_season");
    }

    #[test]
    fn json_refuses_personal_fields_speed_and_unknown_enums() {
        let personal = json!({"vin": "refused", "dt_s": 1.0, "t_amb_c": 0.0, "p_fric_w": [0.0], "v_ms": [5.0]}).to_string();
        let v: Value = serde_json::from_str(&solve_thermal_traction_json(&personal)).unwrap();
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"], "personal fields refused");
        let coord =
            json!({"latitude": 1.0, "dt_s": 1.0, "t_amb_c": 0.0, "p_fric_w": [0.0], "v_ms": [5.0]})
                .to_string();
        let c: Value = serde_json::from_str(&solve_thermal_traction_json(&coord)).unwrap();
        assert_eq!(c["error"], "personal fields refused");
        let fast =
            json!({"dt_s": 0.5, "t_amb_c": 0.0, "p_fric_w": [0.0], "v_ms": [SPEED_GATE_MS + 5.0]})
                .to_string();
        let f: Value = serde_json::from_str(&solve_thermal_traction_json(&fast)).unwrap();
        assert_eq!(f["error"], "above speed gate");
        let surface = json!({"dt_s": 0.5, "t_amb_c": 0.0, "surface": "ice", "p_fric_w": [0.0], "v_ms": [5.0]}).to_string();
        let s: Value = serde_json::from_str(&solve_thermal_traction_json(&surface)).unwrap();
        assert_eq!(s["error"], "bad surface");
        let compound = json!({"dt_s": 0.5, "t_amb_c": 0.0, "compound": "summer", "p_fric_w": [0.0], "v_ms": [5.0]}).to_string();
        let k: Value = serde_json::from_str(&solve_thermal_traction_json(&compound)).unwrap();
        assert_eq!(k["error"], "bad compound");
        let junk: Value = serde_json::from_str(&solve_thermal_traction_json("not-json")).unwrap();
        assert_eq!(junk["error"], "unreadable input");
        let empty: Value = serde_json::from_str(&solve_thermal_traction_json("{}")).unwrap();
        assert_eq!(empty["error"], "unreadable input");
    }
}
