use crate::dashcam_sei::{self, AutopilotState, SeiMetadata};
use crate::domain;
use crate::vehicle_key;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const HARD_DECEL_MPS2: f64 = -3.5;
pub const FRICTION_ENERGY_J: f64 = 40_000.0;
pub const PACK_CURRENT_ABS_A: f64 = 400.0;
pub const VOLTAGE_SAG_V: f64 = 20.0;
pub const DISENGAGE_MIN_SPEED_MPS: f64 = 1.0;
pub const DEFAULT_SEGMENT_MASS_KG: f64 = 2_100.0;
pub const REGEN_DECEL_CAP_MPS2: f64 = 2.5;
pub const PAD_BEFORE_S: f64 = 2.0;
pub const PAD_AFTER_S: f64 = 3.0;
pub const MERGE_GAP_S: f64 = 1.0;
pub const MPH_TO_MPS: f64 = crate::dash::util::MI / 3.6;

const SAG_LOAD_A: f64 = 50.0;
const SAG_TRAIL_S: f64 = 10.0;
const FRICTION_WINDOW_S: f64 = 4.0;
const MAX_DT_S: f64 = 2.0;
const INFER_MIN_DT_S: f64 = 0.2;
const CLOSED_BUS_V: f64 = domain::MIN_PACK_VOLTAGE_V;
const MAX_SCAN_ROWS: usize = 2_000_000;
const HOLD_SPEED_S: f64 = 3.0;
const HOLD_AX_S: f64 = 1.5;
const HOLD_BRAKE_S: f64 = 5.0;
const HOLD_PEDAL_S: f64 = 5.0;
const HOLD_AP_S: f64 = 10.0;
const HOLD_AMPS_S: f64 = 5.0;
const HOLD_VOLTS_S: f64 = 10.0;

const SIGNAL_NAMES: [&str; 11] = [
    "VehicleSpeed",
    "LongitudinalAcceleration",
    "LinearAccelerationX",
    "AccelLong",
    "BrakePedal",
    "BrakePedalPos",
    "PedalPosition",
    "AcceleratorPedalPosition",
    "AutopilotState",
    "PackCurrent",
    "PackVoltage",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Thresholds {
    pub hard_decel_mps2: f64,
    pub friction_energy_j: f64,
    pub pack_current_abs_a: f64,
    pub voltage_sag_v: f64,
    pub disengage_min_speed_mps: f64,
    pub pad_before_s: f64,
    pub pad_after_s: f64,
    pub merge_gap_s: f64,
    pub vehicle_mass_kg: f64,
    pub regen_decel_cap_mps2: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            hard_decel_mps2: HARD_DECEL_MPS2,
            friction_energy_j: FRICTION_ENERGY_J,
            pack_current_abs_a: PACK_CURRENT_ABS_A,
            voltage_sag_v: VOLTAGE_SAG_V,
            disengage_min_speed_mps: DISENGAGE_MIN_SPEED_MPS,
            pad_before_s: PAD_BEFORE_S,
            pad_after_s: PAD_AFTER_S,
            merge_gap_s: MERGE_GAP_S,
            vehicle_mass_kg: DEFAULT_SEGMENT_MASS_KG,
            regen_decel_cap_mps2: REGEN_DECEL_CAP_MPS2,
        }
    }
}

pub fn validate(th: &Thresholds) -> Result<(), String> {
    if !(th.hard_decel_mps2.is_finite() && th.hard_decel_mps2 < 0.0) {
        return Err("decel must be a negative m/s^2".into());
    }
    if !(th.friction_energy_j.is_finite() && th.friction_energy_j >= 0.0) {
        return Err("friction-j must be >= 0".into());
    }
    if !(th.pack_current_abs_a.is_finite() && th.pack_current_abs_a >= 0.0) {
        return Err("current-a must be >= 0".into());
    }
    if !(th.voltage_sag_v.is_finite() && th.voltage_sag_v >= 0.0) {
        return Err("sag-v must be >= 0".into());
    }
    if !(th.disengage_min_speed_mps.is_finite()
        && (0.0..100.0).contains(&th.disengage_min_speed_mps))
    {
        return Err("disengage speed out of range".into());
    }
    if !(th.vehicle_mass_kg.is_finite() && (200.0..=10_000.0).contains(&th.vehicle_mass_kg)) {
        return Err("mass out of range".into());
    }
    if !(th.regen_decel_cap_mps2.is_finite() && (0.0..20.0).contains(&th.regen_decel_cap_mps2)) {
        return Err("regen cap out of range".into());
    }
    for (name, v) in [
        ("pad", th.pad_before_s),
        ("pad", th.pad_after_s),
        ("gap", th.merge_gap_s),
    ] {
        if !(v.is_finite() && (0.0..=60.0).contains(&v)) {
            return Err(format!("{name} out of range"));
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct SegmentQuery {
    pub from_s: Option<i64>,
    pub to_s: Option<i64>,
    pub thresholds: Thresholds,
}

impl SegmentQuery {
    pub fn from_query(get: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let mut th = Thresholds::default();
        if let Some(v) = q_f64(&get, "decel")? {
            th.hard_decel_mps2 = v;
        }
        if let Some(v) = q_f64(&get, "friction_j")? {
            th.friction_energy_j = v;
        }
        if let Some(v) = q_f64(&get, "current_a")? {
            th.pack_current_abs_a = v;
        }
        if let Some(v) = q_f64(&get, "sag_v")? {
            th.voltage_sag_v = v;
        }
        let from_s = q_i64(&get, "from")?;
        let to_s = q_i64(&get, "to")?;
        Self::from_parts(from_s, to_s, th)
    }

    pub fn from_parts(
        from_s: Option<i64>,
        to_s: Option<i64>,
        thresholds: Thresholds,
    ) -> Result<Self, String> {
        validate(&thresholds)?;
        if let (Some(a), Some(b)) = (from_s, to_s) {
            if b < a {
                return Err("from is after to".into());
            }
        }
        Ok(SegmentQuery {
            from_s,
            to_s,
            thresholds,
        })
    }
}

fn q_f64(get: &impl Fn(&str) -> Option<String>, key: &str) -> Result<Option<f64>, String> {
    let Some(s) = get(key) else { return Ok(None) };
    let s = s.trim();
    if s.is_empty() || s.len() > 32 {
        return Err(format!("bad {key}"));
    }
    let n: f64 = s.parse().map_err(|_| format!("bad {key}"))?;
    n.is_finite()
        .then_some(n)
        .ok_or_else(|| format!("bad {key}"))
        .map(Some)
}

fn q_i64(get: &impl Fn(&str) -> Option<String>, key: &str) -> Result<Option<i64>, String> {
    let Some(s) = get(key) else { return Ok(None) };
    let s = s.trim();
    if s.is_empty() || s.len() > 32 {
        return Err(format!("bad {key}"));
    }
    s.parse::<i64>().map(Some).map_err(|_| format!("bad {key}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    HardDecel = 0,
    FrictionBrake = 1,
    PackCurrent = 2,
    VoltageSag = 3,
    AutopilotDisengagement = 4,
    AutopilotIntervention = 5,
}

impl Reason {
    pub const ALL: [Reason; 6] = [
        Reason::HardDecel,
        Reason::FrictionBrake,
        Reason::PackCurrent,
        Reason::VoltageSag,
        Reason::AutopilotDisengagement,
        Reason::AutopilotIntervention,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Reason::HardDecel => "hard_decel",
            Reason::FrictionBrake => "friction_brake",
            Reason::PackCurrent => "pack_current",
            Reason::VoltageSag => "voltage_sag",
            Reason::AutopilotDisengagement => "autopilot_disengagement",
            Reason::AutopilotIntervention => "autopilot_intervention",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub t0_s: f64,
    pub t1_s: f64,
    pub reasons: Vec<Reason>,
    pub peak_decel_mps2: f64,
    pub peak_power_w: Option<f64>,
    pub peak_current_a: Option<f64>,
    pub min_voltage_v: Option<f64>,
    pub friction_energy_j: f64,
    pub severity: f64,
}

#[derive(Clone, Debug, Default)]
pub struct TelemetrySample {
    pub t_s: f64,
    pub speed_mps: Option<f64>,
    pub ax_mps2: Option<f64>,
    pub brake: Option<bool>,
    pub pedal: Option<f64>,
    pub autopilot: Option<AutopilotState>,
    pub pack_current_a: Option<f64>,
    pub pack_voltage_v: Option<f64>,
}

#[derive(Debug)]
pub enum ScanError {
    Bad(String),
    Db(String),
    TooLarge,
    Leak,
}

impl ScanError {
    pub fn message(&self) -> String {
        match self {
            ScanError::Bad(m) | ScanError::Db(m) => m.chars().take(200).collect(),
            ScanError::TooLarge => "window too large".into(),
            ScanError::Leak => "privacy check failed".into(),
        }
    }
}

pub fn from_sei(frames: &[SeiMetadata]) -> Vec<TelemetrySample> {
    frames
        .iter()
        .enumerate()
        .map(|(i, f)| TelemetrySample {
            t_s: f.t_s.unwrap_or(i as f64 / dashcam_sei::NOMINAL_HZ),
            speed_mps: Some(f64::from(f.vehicle_speed_mps)),
            ax_mps2: f.ax_known.then_some(f.linear_acceleration_mps2_x),
            brake: Some(f.brake_applied),
            pedal: Some(f64::from(f.accelerator_pedal_position)),
            autopilot: Some(f.autopilot_state),
            pack_current_a: None,
            pack_voltage_v: None,
        })
        .collect()
}

fn pedal_down(p: f64) -> bool {
    if !p.is_finite() || p <= 0.0 {
        return false;
    }
    if p > 1.5 { p >= 5.0 } else { p >= 0.05 }
}

fn speed_of(s: &TelemetrySample) -> Option<f64> {
    s.speed_mps.filter(|v| v.is_finite() && *v >= 0.0)
}

fn brake_on(num: Option<f64>, txt: Option<&str>) -> bool {
    match num {
        Some(n) if !n.is_finite() => false,
        Some(n) if n > 1.5 => n >= 5.0,
        Some(n) => n > 0.0,
        None => domain::signal_on(None, txt),
    }
}

fn parse_ap(num: Option<f64>, txt: Option<&str>) -> Option<AutopilotState> {
    if let Some(s) = txt.filter(|s| !s.trim().is_empty()) {
        return Some(AutopilotState::parse(&Value::String(s.trim().to_string())));
    }
    num.filter(|n| n.is_finite())
        .map(|n| AutopilotState::from_i32(n.round() as i32))
}

fn aged<T: Copy>(slot: Option<(f64, T)>, t: f64, max_age: f64) -> Option<T> {
    slot.and_then(|(ts, v)| (t + 1e-9 >= ts && t - ts <= max_age).then_some(v))
}

#[derive(Default)]
struct Held {
    speed: Option<(f64, f64)>,
    ax: Option<(f64, f64)>,
    brake: Option<(f64, bool)>,
    pedal: Option<(f64, f64)>,
    ap: Option<(f64, AutopilotState)>,
    amps: Option<(f64, f64)>,
    volts: Option<(f64, f64)>,
}

impl Held {
    fn apply(&mut self, t: f64, name: &str, num: Option<f64>, txt: Option<&str>) {
        let num = num.filter(|n| n.is_finite());
        match name {
            "VehicleSpeed" => {
                if let Some(mph) = num {
                    self.speed = Some((t, mph * MPH_TO_MPS));
                }
            }
            "LongitudinalAcceleration" | "LinearAccelerationX" | "AccelLong" => {
                if let Some(a) = num {
                    self.ax = Some((t, a));
                }
            }
            "BrakePedal" | "BrakePedalPos" => self.brake = Some((t, brake_on(num, txt))),
            "PedalPosition" | "AcceleratorPedalPosition" => {
                if let Some(p) = num.or_else(|| txt.and_then(|s| s.trim().parse().ok())) {
                    self.pedal = Some((t, p));
                }
            }
            "AutopilotState" => {
                if let Some(a) = parse_ap(num, txt) {
                    self.ap = Some((t, a));
                }
            }
            "PackCurrent" => {
                if let Some(a) = num {
                    self.amps = Some((t, a));
                }
            }
            "PackVoltage" => {
                if let Some(v) = num {
                    self.volts = Some((t, v));
                }
            }
            _ => {}
        }
    }

    fn sample(&self, t: f64) -> TelemetrySample {
        TelemetrySample {
            t_s: t,
            speed_mps: aged(self.speed, t, HOLD_SPEED_S),
            ax_mps2: aged(self.ax, t, HOLD_AX_S),
            brake: aged(self.brake, t, HOLD_BRAKE_S),
            pedal: aged(self.pedal, t, HOLD_PEDAL_S),
            autopilot: aged(self.ap, t, HOLD_AP_S),
            pack_current_a: aged(self.amps, t, HOLD_AMPS_S),
            pack_voltage_v: aged(self.volts, t, HOLD_VOLTS_S),
        }
    }
}

fn samples_from_rows(
    mut rows: Vec<(i64, String, Option<f64>, Option<String>)>,
) -> Vec<TelemetrySample> {
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut out = Vec::new();
    let mut hold = Held::default();
    let mut i = 0;
    while i < rows.len() {
        let t = rows[i].0;
        while i < rows.len() && rows[i].0 == t {
            hold.apply(t as f64, &rows[i].1, rows[i].2, rows[i].3.as_deref());
            i += 1;
        }
        out.push(hold.sample(t as f64));
    }
    out
}

pub fn load_sqlite(
    db: &Connection,
    vin: &str,
    t0: i64,
    t1: i64,
) -> Result<Vec<TelemetrySample>, ScanError> {
    let mut rows = Vec::new();
    for name in SIGNAL_NAMES {
        let mut st = db
            .prepare("SELECT ts, num, txt FROM samples WHERE vin=?1 AND name=?2 AND ts BETWEEN ?3 AND ?4 ORDER BY ts")
            .map_err(|e| ScanError::Db(e.to_string()))?;
        let iter = st
            .query_map(params![vin, name, t0, t1], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<f64>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(|e| ScanError::Db(e.to_string()))?;
        for row in iter {
            let (ts, num, txt) = row.map_err(|e| ScanError::Db(e.to_string()))?;
            rows.push((ts, name.to_string(), num, txt));
            if rows.len() > MAX_SCAN_ROWS {
                return Err(ScanError::TooLarge);
            }
        }
    }
    Ok(samples_from_rows(rows))
}

fn infer_ax(prev: &TelemetrySample, cur: &TelemetrySample) -> Option<f64> {
    if cur.ax_mps2.is_some() {
        return None;
    }
    let dt = cur.t_s - prev.t_s;
    if !dt.is_finite() || dt < INFER_MIN_DT_S || dt > MAX_DT_S {
        return None;
    }
    let v0 = speed_of(prev)?;
    let v1 = speed_of(cur)?;
    let a = (v1 - v0) / dt;
    a.is_finite().then_some(a)
}

fn fill_inferred_ax(samples: &mut [TelemetrySample]) {
    for i in 1..samples.len() {
        if samples[i].ax_mps2.is_some() {
            continue;
        }
        if let Some(a) = infer_ax(&samples[i - 1], &samples[i]) {
            samples[i].ax_mps2 = Some(a);
        }
    }
}

fn prepare(samples: &[TelemetrySample]) -> Vec<TelemetrySample> {
    let mut samples: Vec<TelemetrySample> = samples
        .iter()
        .filter(|s| s.t_s.is_finite())
        .cloned()
        .collect();
    samples.sort_by(|a, b| a.t_s.total_cmp(&b.t_s));
    fill_inferred_ax(&mut samples);
    samples
}

fn friction_step(prev: &TelemetrySample, cur: &TelemetrySample, th: &Thresholds) -> f64 {
    let dt = cur.t_s - prev.t_s;
    if !dt.is_finite() || dt <= 0.0 || dt > MAX_DT_S {
        return 0.0;
    }
    if !cur.brake.unwrap_or(false) {
        return 0.0;
    }
    let Some(ax) = cur.ax_mps2.filter(|a| a.is_finite() && *a < 0.0) else {
        return 0.0;
    };
    let Some(v0) = speed_of(prev) else { return 0.0 };
    let Some(v1) = speed_of(cur) else { return 0.0 };
    let a_fric = (-ax - th.regen_decel_cap_mps2).max(0.0);
    let v = (v0 + v1) * 0.5;
    if a_fric <= 0.0 || v <= 0.0 || !th.vehicle_mass_kg.is_finite() {
        return 0.0;
    }
    th.vehicle_mass_kg * a_fric * v * dt
}

fn window_friction(inc: &[f64], samples: &[TelemetrySample], i: usize, win: f64) -> f64 {
    let t = samples[i].t_s;
    let mut e = 0.0;
    for j in (1..=i).rev() {
        if samples[j].t_s < t - win {
            break;
        }
        e += inc[j];
    }
    e
}

fn power_w(s: &TelemetrySample, th: &Thresholds) -> Option<f64> {
    let elec = match (s.pack_voltage_v, s.pack_current_a) {
        (Some(v), Some(i)) if v >= CLOSED_BUS_V && v.is_finite() && i.is_finite() => {
            Some((v * i).abs())
        }
        _ => None,
    };
    let mech = match (s.ax_mps2, speed_of(s)) {
        (Some(a), Some(v)) if a.is_finite() && a < 0.0 => Some(th.vehicle_mass_kg * (-a) * v),
        _ => None,
    };
    match (elec, mech) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn sample_flags(
    samples: &[TelemetrySample],
    inc: &[f64],
    i: usize,
    th: &Thresholds,
    trail: &[(f64, f64)],
) -> [bool; 6] {
    let s = &samples[i];
    let mut f = [false; 6];
    if s.ax_mps2
        .is_some_and(|a| a.is_finite() && a < th.hard_decel_mps2)
    {
        f[Reason::HardDecel as usize] = true;
    }
    let friction = window_friction(inc, samples, i, FRICTION_WINDOW_S);
    if friction > 0.0 && friction >= th.friction_energy_j {
        f[Reason::FrictionBrake as usize] = true;
    }
    if let Some(amps) = s.pack_current_a.filter(|a| a.is_finite()) {
        let closed = s.pack_voltage_v.map(|v| v >= CLOSED_BUS_V).unwrap_or(true);
        if closed && amps.abs() > 0.0 && amps.abs() >= th.pack_current_abs_a {
            f[Reason::PackCurrent as usize] = true;
        }
    }
    if let Some(v) = s
        .pack_voltage_v
        .filter(|v| v.is_finite() && *v >= CLOSED_BUS_V)
    {
        let t = s.t_s;
        let prior = trail
            .iter()
            .filter(|p| p.0 <= t && t - p.0 <= SAG_TRAIL_S)
            .map(|p| p.1)
            .reduce(f64::max);
        let load = s.pack_current_a.unwrap_or(0.0).abs();
        if prior.is_some_and(|peak| peak - v >= th.voltage_sag_v) && load >= SAG_LOAD_A {
            f[Reason::VoltageSag as usize] = true;
        }
    }
    let speed = speed_of(s).unwrap_or(0.0);
    if speed >= th.disengage_min_speed_mps {
        if let Some(cur) = s.autopilot {
            let prev = if i == 0 {
                None
            } else {
                samples[i - 1].autopilot
            };
            if let Some(p) = prev {
                if p.engaged() && !cur.engaged() {
                    f[Reason::AutopilotDisengagement as usize] = true;
                }
                if p == AutopilotState::SelfDriving
                    && cur.engaged()
                    && cur != AutopilotState::SelfDriving
                {
                    f[Reason::AutopilotIntervention as usize] = true;
                }
            }
            if cur.engaged() && (s.brake.unwrap_or(false) || s.pedal.is_some_and(pedal_down)) {
                f[Reason::AutopilotIntervention as usize] = true;
            }
        }
    }
    f
}

fn severity(
    reasons: &[Reason],
    peak_decel: f64,
    friction: f64,
    peak_i: Option<f64>,
    th: &Thresholds,
) -> f64 {
    let mut s = 0.0;
    if reasons.contains(&Reason::HardDecel) {
        let excess = (-peak_decel) - (-th.hard_decel_mps2);
        s += (excess.max(0.0) / 6.0 * 40.0).clamp(0.0, 40.0);
    }
    if reasons.contains(&Reason::FrictionBrake) {
        s += (friction / th.friction_energy_j.max(1.0) * 20.0).clamp(0.0, 30.0);
    }
    if reasons.contains(&Reason::PackCurrent) {
        let amp = peak_i.unwrap_or(0.0).abs();
        s += ((amp / th.pack_current_abs_a.max(1.0) - 1.0).max(0.0) * 15.0 + 8.0).clamp(0.0, 15.0);
    }
    if reasons.contains(&Reason::VoltageSag) {
        s += 12.0;
    }
    if reasons.contains(&Reason::AutopilotDisengagement) {
        s += 25.0;
    }
    if reasons.contains(&Reason::AutopilotIntervention) {
        s += 20.0;
    }
    domain::round_ties_even(s.clamp(0.0, 100.0), 1)
}

fn detect_sorted(samples: &[TelemetrySample], th: &Thresholds) -> Vec<Segment> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut inc = vec![0.0; samples.len()];
    for i in 1..samples.len() {
        inc[i] = friction_step(&samples[i - 1], &samples[i], th);
    }
    let mut trail: Vec<(f64, f64)> = Vec::new();
    let mut flags = vec![[false; 6]; samples.len()];
    let mut marks = Vec::new();
    for i in 0..samples.len() {
        flags[i] = sample_flags(samples, &inc, i, th, &trail);
        if let Some(v) = samples[i]
            .pack_voltage_v
            .filter(|v| v.is_finite() && *v >= CLOSED_BUS_V)
        {
            trail.push((samples[i].t_s, v));
            let cut = samples[i].t_s - SAG_TRAIL_S;
            trail.retain(|p| p.0 >= cut);
        }
        if flags[i].iter().any(|x| *x) {
            marks.push(i);
        }
    }
    if marks.is_empty() {
        return Vec::new();
    }
    let lo = samples[0].t_s;
    let hi = samples[samples.len() - 1].t_s;
    let mut spans: Vec<(f64, f64)> = marks
        .iter()
        .map(|&i| {
            let t = samples[i].t_s;
            ((t - th.pad_before_s).max(lo), (t + th.pad_after_s).min(hi))
        })
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (a, b) in spans {
        if let Some(last) = merged.last_mut() {
            if a <= last.1 + th.merge_gap_s {
                last.1 = last.1.max(b);
                continue;
            }
        }
        merged.push((a, b));
    }
    merged
        .into_iter()
        .map(|(a, b)| aggregate(samples, &flags, &inc, a, b, th))
        .collect()
}

fn aggregate(
    samples: &[TelemetrySample],
    flags: &[[bool; 6]],
    inc: &[f64],
    a: f64,
    b: f64,
    th: &Thresholds,
) -> Segment {
    let mut bits = [false; 6];
    let mut peak_decel = 0.0;
    let mut peak_power = None;
    let mut peak_i = None;
    let mut min_v = None;
    let mut friction = 0.0;
    for i in 0..samples.len() {
        let t = samples[i].t_s;
        if t < a - 1e-9 || t > b + 1e-9 {
            continue;
        }
        for k in 0..6 {
            bits[k] |= flags[i][k];
        }
        if let Some(ax) = samples[i].ax_mps2.filter(|x| x.is_finite()) {
            if ax < peak_decel {
                peak_decel = ax;
            }
        }
        if let Some(p) = power_w(&samples[i], th) {
            peak_power = Some(peak_power.map_or(p, |q: f64| q.max(p)));
        }
        if let Some(amps) = samples[i].pack_current_a.filter(|x| x.is_finite()) {
            if peak_i.is_none_or(|p: f64| amps.abs() > p.abs()) {
                peak_i = Some(amps);
            }
        }
        if let Some(v) = samples[i]
            .pack_voltage_v
            .filter(|v| v.is_finite() && *v >= CLOSED_BUS_V)
        {
            min_v = Some(min_v.map_or(v, |m: f64| m.min(v)));
        }
        if i > 0 {
            friction += inc[i];
        }
    }
    let reasons = Reason::ALL
        .into_iter()
        .filter(|r| bits[*r as usize])
        .collect::<Vec<_>>();
    Segment {
        t0_s: domain::round_ties_even(a, 3),
        t1_s: domain::round_ties_even(b.max(a), 3),
        reasons,
        peak_decel_mps2: domain::round_ties_even(peak_decel, 3),
        peak_power_w: peak_power.map(|p| domain::round_ties_even(p, 1)),
        peak_current_a: peak_i.map(|p| domain::round_ties_even(p, 2)),
        min_voltage_v: min_v.map(|p| domain::round_ties_even(p, 2)),
        friction_energy_j: domain::round_ties_even(friction, 1),
        severity: severity(
            &Reason::ALL
                .into_iter()
                .filter(|r| bits[*r as usize])
                .collect::<Vec<_>>(),
            peak_decel,
            friction,
            peak_i,
            th,
        ),
    }
}

pub fn detect(samples: &[TelemetrySample], th: &Thresholds) -> Vec<Segment> {
    let samples = prepare(samples);
    detect_sorted(&samples, th)
}

fn sample_hz(samples: &[TelemetrySample]) -> Option<f64> {
    if samples.len() < 2 {
        return None;
    }
    let dt = samples[samples.len() - 1].t_s - samples[0].t_s;
    (dt > 1e-6).then(|| (samples.len() - 1) as f64 / dt)
}

fn opt_num(v: Option<f64>, nd: usize) -> Value {
    v.filter(|x| x.is_finite())
        .map(|x| json!(domain::round_ties_even(x, nd)))
        .unwrap_or(Value::Null)
}

fn segment_value(s: &Segment) -> Value {
    json!({
        "t0_s": s.t0_s,
        "t1_s": s.t1_s,
        "reasons": s.reasons.iter().map(|r| r.as_str()).collect::<Vec<_>>(),
        "peak_decel_mps2": s.peak_decel_mps2,
        "peak_power_w": opt_num(s.peak_power_w, 1),
        "peak_current_a": opt_num(s.peak_current_a, 2),
        "min_voltage_v": opt_num(s.min_voltage_v, 2),
        "friction_energy_j": s.friction_energy_j,
        "severity": s.severity,
    })
}

fn thresholds_value(th: &Thresholds) -> Value {
    json!({
        "hard_decel_mps2": domain::round_ties_even(th.hard_decel_mps2, 3),
        "friction_energy_j": domain::round_ties_even(th.friction_energy_j, 1),
        "pack_current_abs_a": domain::round_ties_even(th.pack_current_abs_a, 2),
        "voltage_sag_v": domain::round_ties_even(th.voltage_sag_v, 2),
        "disengage_min_speed_mps": domain::round_ties_even(th.disengage_min_speed_mps, 3),
        "vehicle_mass_kg": domain::round_ties_even(th.vehicle_mass_kg, 1),
        "regen_decel_cap_mps2": domain::round_ties_even(th.regen_decel_cap_mps2, 3),
    })
}

pub fn report(
    samples: &[TelemetrySample],
    th: &Thresholds,
    source: &str,
    vehicle_key: Option<&str>,
) -> Value {
    let samples = prepare(samples);
    let hz = sample_hz(&samples);
    let segments = detect_sorted(&samples, th);
    let mut doc = Map::new();
    doc.insert("privacy".into(), json!(true));
    doc.insert("coordinates".into(), json!("relative_displacement_only"));
    doc.insert("source".into(), json!(source));
    doc.insert(
        "vehicle_key".into(),
        vehicle_key.map(|k| json!(k)).unwrap_or(Value::Null),
    );
    doc.insert("sample_count".into(), json!(samples.len()));
    doc.insert(
        "sample_hz".into(),
        hz.map(|h| json!(domain::round_ties_even(h, 3)))
            .unwrap_or(Value::Null),
    );
    doc.insert(
        "rate_in_band".into(),
        json!(hz.is_some_and(dashcam_sei::rate_in_band)),
    );
    doc.insert("thresholds".into(), thresholds_value(th));
    doc.insert(
        "segments".into(),
        Value::Array(segments.iter().map(segment_value).collect()),
    );
    Value::Object(doc)
}

pub fn empty_report(source: &str, th: &Thresholds) -> Value {
    report(&[], th, source, None)
}

const BANNED_KEYS: [&str; 9] = [
    "lat",
    "lon",
    "lng",
    "latitude",
    "longitude",
    "latitude_deg",
    "longitude_deg",
    "vin",
    "gps",
];

pub fn leaks_identity(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, child)| {
            BANNED_KEYS.iter().any(|b| k.eq_ignore_ascii_case(b)) || leaks_identity(child)
        }),
        Value::Array(a) => a.iter().any(leaks_identity),
        _ => false,
    }
}

pub fn report_sqlite(
    db: &Connection,
    vin: &str,
    salt: Option<&str>,
    t0: i64,
    t1: i64,
    th: &Thresholds,
) -> Result<Value, ScanError> {
    validate(th).map_err(ScanError::Bad)?;
    if t1 < t0 {
        return Err(ScanError::Bad("from is after to".into()));
    }
    let samples = load_sqlite(db, vin, t0, t1)?;
    let key = salt.and_then(|s| {
        (!samples.is_empty() && !vin.is_empty()).then(|| vehicle_key::vehicle_key(s, vin))
    });
    let doc = report(&samples, th, "sqlite", key.as_deref());
    if leaks_identity(&doc) || (vin.len() >= 11 && doc.to_string().contains(vin)) {
        return Err(ScanError::Leak);
    }
    Ok(doc)
}

pub const USAGE: &str = "usage: contactor critical-segments (--db PATH | --jsonl PATH) [--from SEC] [--to SEC] [--vin VIN] [--salt SALT] [--decel MPS2] [--friction-j J] [--current-a A] [--sag-v V] [--mass KG] [--regen-cap MPS2] | --self-test";

struct Opts {
    db: Option<PathBuf>,
    jsonl: Option<PathBuf>,
    from_s: Option<i64>,
    to_s: Option<i64>,
    vin: Option<String>,
    salt: Option<String>,
    thresholds: Thresholds,
}

fn parse_opts(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        db: None,
        jsonl: None,
        from_s: None,
        to_s: None,
        vin: None,
        salt: None,
        thresholds: Thresholds::default(),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (arg.as_str(), None),
        };
        let value = match inline {
            Some(v) => v,
            None => it
                .next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))?,
        };
        match name {
            "--db" => o.db = Some(PathBuf::from(value)),
            "--jsonl" => o.jsonl = Some(PathBuf::from(value)),
            "--from" => o.from_s = Some(parse_i64(&value, "from")?),
            "--to" => o.to_s = Some(parse_i64(&value, "to")?),
            "--vin" => o.vin = Some(value),
            "--salt" => o.salt = Some(value),
            "--decel" => o.thresholds.hard_decel_mps2 = parse_f64(&value, "decel")?,
            "--friction-j" => o.thresholds.friction_energy_j = parse_f64(&value, "friction-j")?,
            "--current-a" => o.thresholds.pack_current_abs_a = parse_f64(&value, "current-a")?,
            "--sag-v" => o.thresholds.voltage_sag_v = parse_f64(&value, "sag-v")?,
            "--mass" => o.thresholds.vehicle_mass_kg = parse_f64(&value, "mass")?,
            "--regen-cap" => o.thresholds.regen_decel_cap_mps2 = parse_f64(&value, "regen-cap")?,
            _ => return Err(format!("unknown argument {arg}\n{USAGE}")),
        }
    }
    match (&o.db, &o.jsonl) {
        (Some(_), None) | (None, Some(_)) => {}
        _ => return Err(format!("pick exactly one of --db or --jsonl\n{USAGE}")),
    }
    validate(&o.thresholds)?;
    if let (Some(a), Some(b)) = (o.from_s, o.to_s) {
        if b < a {
            return Err("from is after to".into());
        }
    }
    Ok(o)
}

fn parse_f64(v: &str, name: &str) -> Result<f64, String> {
    let n: f64 = v.trim().parse().map_err(|_| format!("bad {name}"))?;
    n.is_finite()
        .then_some(n)
        .ok_or_else(|| format!("bad {name}"))
}

fn parse_i64(v: &str, name: &str) -> Result<i64, String> {
    v.trim().parse().map_err(|_| format!("bad {name}"))
}

fn open_readonly(path: &Path) -> Result<Connection, String> {
    if !path.is_file() {
        return Err(format!("no database at {}", path.display()));
    }
    let c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())?;
    c.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| e.to_string())?;
    c.execute_batch("PRAGMA query_only=1")
        .map_err(|e| e.to_string())?;
    Ok(c)
}

fn meta_salt(db: &Connection) -> Option<String> {
    db.query_row(
        "SELECT v FROM meta WHERE k=?1",
        [vehicle_key::SALT_META_KEY],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .filter(|s| s.len() >= 16)
}

fn latest_vin(db: &Connection) -> Result<Option<String>, ScanError> {
    db.query_row(
        "SELECT vin FROM samples ORDER BY ts DESC LIMIT 1",
        [],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(|e| ScanError::Db(e.to_string()))
}

fn latest_ts(db: &Connection, vin: &str) -> Result<i64, ScanError> {
    db.query_row(
        "SELECT COALESCE(MAX(ts), 0) FROM samples WHERE vin=?1",
        [vin],
        |r| r.get(0),
    )
    .map_err(|e| ScanError::Db(e.to_string()))
}

fn execute(args: &[String]) -> Result<Value, String> {
    let o = parse_opts(args)?;
    if let Some(path) = &o.jsonl {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let mut frames = dashcam_sei::import_jsonl(&text)?;
        dashcam_sei::stamp_missing(&mut frames, dashcam_sei::NOMINAL_HZ, 0.0)
            .map_err(|_| "missing timestamps need a 30-36 Hz stream".to_string())?;
        if let Some(a) = o.from_s {
            let a = a as f64;
            frames.retain(|f| f.t_s.unwrap_or(0.0) + 1e-9 >= a);
        }
        if let Some(b) = o.to_s {
            let b = b as f64;
            frames.retain(|f| f.t_s.unwrap_or(0.0) <= b + 1e-9);
        }
        let doc = report(&from_sei(&frames), &o.thresholds, "sei", None);
        if leaks_identity(&doc) {
            return Err("privacy check failed".into());
        }
        return Ok(doc);
    }
    let path = o.db.as_ref().ok_or_else(|| "missing --db".to_string())?;
    let db = open_readonly(path)?;
    let vin = match o.vin.clone().filter(|s| !s.is_empty()) {
        Some(v) => v,
        None => latest_vin(&db)
            .map_err(|e| e.message())?
            .unwrap_or_default(),
    };
    if vin.is_empty() {
        return Ok(empty_report("sqlite", &o.thresholds));
    }
    let t1 = o
        .to_s
        .unwrap_or(latest_ts(&db, &vin).map_err(|e| e.message())?);
    let t0 = o.from_s.unwrap_or(t1.saturating_sub(86_400));
    let salt = o.salt.clone().or_else(|| meta_salt(&db));
    report_sqlite(&db, &vin, salt.as_deref(), t0, t1, &o.thresholds).map_err(|e| e.message())
}

fn print_self_test() -> i32 {
    let mut checks = dashcam_sei::self_check();
    checks.extend(self_check());
    let ok = checks.iter().all(|c| c.1);
    for (name, pass, detail) in &checks {
        println!("{} {name} {detail}", if *pass { "PASS" } else { "FAIL" });
    }
    let n = checks.iter().filter(|c| c.1).count();
    println!(
        "SELF-TEST {} ({n}/{})",
        if ok { "PASSED" } else { "FAILED" },
        checks.len()
    );
    i32::from(!ok)
}

pub fn run_cli(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--self-test") {
        return print_self_test();
    }
    if args.is_empty() {
        println!("{USAGE}");
        return 2;
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return 0;
    }
    match execute(args) {
        Ok(v) => match serde_json::to_string_pretty(&v) {
            Ok(text) => {
                println!("{text}");
                0
            }
            Err(_) => 1,
        },
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

fn need(cond: bool, detail: &str) -> Result<(), String> {
    cond.then_some(()).ok_or_else(|| detail.to_string())
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.05
}

fn has(seg: &Segment, r: Reason) -> bool {
    seg.reasons.contains(&r)
}

fn check_hard_decel() -> Result<(), String> {
    let samples = vec![TelemetrySample {
        t_s: 0.0,
        speed_mps: Some(20.0),
        ax_mps2: Some(-6.0),
        brake: Some(false),
        ..TelemetrySample::default()
    }];
    let segs = detect(&samples, &Thresholds::default());
    need(segs.len() == 1, "expected one segment")?;
    need(segs[0].reasons == vec![Reason::HardDecel], "reason")?;
    need(
        near(segs[0].peak_decel_mps2, -6.0) && near(segs[0].severity, 16.7),
        &format!("{:?}", segs[0].severity),
    )?;
    need(segs[0].friction_energy_j == 0.0, "friction leaked")
}

fn check_exact_threshold() -> Result<(), String> {
    let samples = vec![TelemetrySample {
        t_s: 1.0,
        speed_mps: Some(20.0),
        ax_mps2: Some(-3.5),
        brake: Some(false),
        ..TelemetrySample::default()
    }];
    need(
        detect(&samples, &Thresholds::default()).is_empty(),
        "exactly -3.5 was flagged",
    )
}

fn check_high_rate_friction() -> Result<(), String> {
    let mut samples = Vec::new();
    for i in 0..37 {
        let t = i as f64 / 36.0;
        samples.push(TelemetrySample {
            t_s: t,
            speed_mps: Some(20.0 - 6.0 * t),
            ax_mps2: Some(-6.0),
            brake: Some(true),
            ..TelemetrySample::default()
        });
    }
    let segs = detect(&samples, &Thresholds::default());
    need(segs.len() == 1, "expected one window")?;
    need(
        has(&segs[0], Reason::HardDecel) && has(&segs[0], Reason::FrictionBrake),
        "reasons",
    )?;
    need(
        (100_000.0..150_000.0).contains(&segs[0].friction_energy_j),
        &format!("energy {}", segs[0].friction_energy_j),
    )?;
    need(
        near(segs[0].severity, 46.7),
        &format!("severity {}", segs[0].severity),
    )
}

fn check_merge() -> Result<(), String> {
    let samples = vec![
        TelemetrySample {
            t_s: 0.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(0.0),
            autopilot: Some(AutopilotState::Inactive),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 10.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(-6.0),
            brake: Some(false),
            autopilot: Some(AutopilotState::SelfDriving),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 12.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(0.0),
            autopilot: Some(AutopilotState::Inactive),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 40.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(-8.0),
            brake: Some(false),
            ..TelemetrySample::default()
        },
    ];
    let segs = detect(&samples, &Thresholds::default());
    need(segs.len() == 2, &format!("segments {}", segs.len()))?;
    need(
        near(segs[0].t0_s, 8.0) && near(segs[0].t1_s, 15.0),
        &format!("bounds {} {}", segs[0].t0_s, segs[0].t1_s),
    )?;
    need(
        has(&segs[0], Reason::HardDecel) && has(&segs[0], Reason::AutopilotDisengagement),
        "merged reasons",
    )?;
    need(
        has(&segs[1], Reason::HardDecel) && !has(&segs[1], Reason::AutopilotDisengagement),
        "second window",
    )
}

fn check_electrical() -> Result<(), String> {
    let samples = vec![
        TelemetrySample {
            t_s: 0.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(0.0),
            pack_voltage_v: Some(400.0),
            pack_current_a: Some(-10.0),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 1.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(0.0),
            pack_voltage_v: Some(360.0),
            pack_current_a: Some(-450.0),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 30.0,
            speed_mps: Some(0.0),
            pack_voltage_v: Some(60.0),
            pack_current_a: Some(0.0),
            ..TelemetrySample::default()
        },
    ];
    let segs = detect(&samples, &Thresholds::default());
    need(segs.len() == 1, "open bus created a segment")?;
    need(
        has(&segs[0], Reason::PackCurrent) && has(&segs[0], Reason::VoltageSag),
        "electrical reasons",
    )?;
    need(
        segs[0].min_voltage_v.is_some_and(|v| near(v, 360.0)),
        "min voltage",
    )?;
    need(
        segs[0].peak_current_a.is_some_and(|i| near(i, -450.0)),
        "peak current",
    )?;
    need(
        near(segs[0].severity, 21.9),
        &format!("severity {}", segs[0].severity),
    )
}

fn check_autopilot() -> Result<(), String> {
    let samples = vec![
        TelemetrySample {
            t_s: 0.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(0.0),
            autopilot: Some(AutopilotState::SelfDriving),
            brake: Some(false),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 1.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(-1.0),
            autopilot: Some(AutopilotState::SelfDriving),
            brake: Some(true),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 5.0,
            speed_mps: Some(15.0),
            ax_mps2: Some(0.0),
            autopilot: Some(AutopilotState::Inactive),
            brake: Some(false),
            ..TelemetrySample::default()
        },
    ];
    let segs = detect(&samples, &Thresholds::default());
    need(segs.len() == 1, "ap windows")?;
    need(
        has(&segs[0], Reason::AutopilotIntervention)
            && has(&segs[0], Reason::AutopilotDisengagement),
        "ap reasons",
    )?;
    need(
        !has(&segs[0], Reason::HardDecel) && !has(&segs[0], Reason::FrictionBrake),
        "brake was not friction",
    )?;
    need(
        near(segs[0].severity, 45.0),
        &format!("severity {}", segs[0].severity),
    )?;
    let downgrade = vec![
        TelemetrySample {
            t_s: 0.0,
            speed_mps: Some(15.0),
            autopilot: Some(AutopilotState::SelfDriving),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 1.0,
            speed_mps: Some(15.0),
            autopilot: Some(AutopilotState::Autosteer),
            brake: Some(false),
            ..TelemetrySample::default()
        },
    ];
    let d = detect(&downgrade, &Thresholds::default());
    need(
        d.len() == 1 && d[0].reasons == vec![Reason::AutopilotIntervention],
        "downgrade",
    )
}

fn check_inferred_speed() -> Result<(), String> {
    let samples = vec![
        TelemetrySample {
            t_s: 0.0,
            speed_mps: Some(22.0),
            brake: Some(false),
            ..TelemetrySample::default()
        },
        TelemetrySample {
            t_s: 2.0,
            speed_mps: Some(8.0),
            brake: Some(true),
            ..TelemetrySample::default()
        },
    ];
    let segs = detect(&samples, &Thresholds::default());
    need(segs.len() == 1, "inferred segment")?;
    need(
        has(&segs[0], Reason::HardDecel) && has(&segs[0], Reason::FrictionBrake),
        "inferred reasons",
    )?;
    need(segs[0].peak_decel_mps2 < -3.5, "inferred decel")
}

struct TempDb {
    path: PathBuf,
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", self.path.display()));
        }
    }
}

static TEMP_N: AtomicU64 = AtomicU64::new(0);

fn temp_db() -> Result<(Connection, TempDb), String> {
    let n = TEMP_N.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("contactor-crit-{}-{n}.db", std::process::id()));
    let db = crate::store::open_db(&path).map_err(|e| e.to_string())?;
    Ok((db, TempDb { path }))
}

fn put(
    db: &Connection,
    vin: &str,
    ts: i64,
    name: &str,
    num: Option<f64>,
    txt: Option<&str>,
) -> Result<(), String> {
    db.execute(
        "INSERT INTO samples(vin, ts, name, num, txt, resend, recv_ts) VALUES (?1,?2,?3,?4,?5,0,?2)",
        params![vin, ts, name, num, txt],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

fn check_sqlite_privacy() -> Result<(), String> {
    const VIN: &str = "SYNTHETIC00TEST001";
    let (db, _guard) = temp_db()?;
    let t0 = 1_700_000_000i64;
    let mph = 20.0 / MPH_TO_MPS;
    put(&db, VIN, t0, "VehicleSpeed", Some(mph), None)?;
    put(&db, VIN, t0, "PackVoltage", Some(400.0), None)?;
    put(&db, VIN, t0, "PackCurrent", Some(-20.0), None)?;
    put(&db, VIN, t0, "AutopilotState", None, Some("SelfDriving"))?;
    put(&db, VIN, t0, "LongitudinalAcceleration", Some(0.0), None)?;
    put(&db, VIN, t0 + 1, "VehicleSpeed", Some(mph), None)?;
    put(&db, VIN, t0 + 1, "PackVoltage", Some(350.0), None)?;
    put(&db, VIN, t0 + 1, "PackCurrent", Some(-500.0), None)?;
    put(
        &db,
        VIN,
        t0 + 1,
        "LongitudinalAcceleration",
        Some(-6.0),
        None,
    )?;
    put(&db, VIN, t0 + 1, "BrakePedal", Some(1.0), None)?;
    put(&db, VIN, t0 + 1, "AutopilotState", None, Some("none"))?;
    let doc = report_sqlite(
        &db,
        VIN,
        Some("synthetic-salt-sei"),
        t0,
        t0 + 5,
        &Thresholds::default(),
    )
    .map_err(|e| e.message())?;
    let text = doc.to_string();
    need(!text.contains(VIN), "vin leaked")?;
    need(!leaks_identity(&doc), "position key")?;
    let key = vehicle_key::vehicle_key("synthetic-salt-sei", VIN);
    need(doc["vehicle_key"] == json!(key), "vehicle key")?;
    need(
        doc["source"] == "sqlite" && doc["privacy"] == true,
        "header",
    )?;
    let segs = doc["segments"]
        .as_array()
        .ok_or_else(|| "segments".to_string())?;
    need(segs.len() == 1, "sqlite segment count")?;
    let reasons = segs[0]["reasons"].to_string();
    for r in [
        "hard_decel",
        "friction_brake",
        "pack_current",
        "voltage_sag",
        "autopilot_disengagement",
    ] {
        need(reasons.contains(r), r)?;
    }
    need(
        !reasons.contains("autopilot_intervention"),
        "intervention while already off",
    )
}

fn check_query_parser() -> Result<(), String> {
    let q = SegmentQuery::from_query(|k| match k {
        "decel" => Some("-4.25".into()),
        "friction_j" => Some("1000".into()),
        "from" => Some("10".into()),
        "to" => Some("20".into()),
        _ => None,
    })?;
    need(
        near(q.thresholds.hard_decel_mps2, -4.25) && q.from_s == Some(10),
        "parsed",
    )?;
    need(
        SegmentQuery::from_query(|k| (k == "decel").then(|| "2".into())).is_err(),
        "positive decel accepted",
    )?;
    let planted = json!({"lat": 1.0});
    need(
        leaks_identity(&planted)
            && !leaks_identity(&empty_report("replay", &Thresholds::default())),
        "leak detector",
    )
}

fn record(out: &mut Vec<(&'static str, bool, String)>, name: &'static str, r: Result<(), String>) {
    match r {
        Ok(()) => out.push((name, true, String::new())),
        Err(e) => out.push((name, false, e)),
    }
}

pub fn self_check() -> Vec<(&'static str, bool, String)> {
    let mut out = Vec::new();
    record(
        &mut out,
        "hard deceleration below -3.5 m/s^2 opens a segment",
        check_hard_decel(),
    );
    record(
        &mut out,
        "deceleration of exactly -3.5 does not",
        check_exact_threshold(),
    );
    record(
        &mut out,
        "a 36 Hz brake integrates friction energy",
        check_high_rate_friction(),
    );
    record(
        &mut out,
        "nearby triggers merge into one window",
        check_merge(),
    );
    record(
        &mut out,
        "pack current and voltage sag flag and open bus does not",
        check_electrical(),
    );
    record(
        &mut out,
        "autopilot disengagement and intervention",
        check_autopilot(),
    );
    record(
        &mut out,
        "a sparse speed drop infers hard deceleration",
        check_inferred_speed(),
    );
    record(
        &mut out,
        "sqlite scan reports segments without the vin",
        check_sqlite_privacy(),
    );
    record(
        &mut out,
        "query parser rejects a positive decel",
        check_query_parser(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_mass_default_stays_apart_from_the_dashboard_mass() {
        assert_eq!(DEFAULT_SEGMENT_MASS_KG, 2_100.0);
        assert_eq!(crate::dash::physics::MASS, 2_000.0);
        assert_eq!(Thresholds::default().vehicle_mass_kg, DEFAULT_SEGMENT_MASS_KG);
        assert_ne!(DEFAULT_SEGMENT_MASS_KG, crate::dash::physics::MASS);
    }

    #[test]
    fn self_check_passes() {
        let failed: Vec<_> = self_check().into_iter().filter(|c| !c.1).collect();
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn jsonl_cli_report_has_no_position() {
        let dir = std::env::temp_dir().join(format!("contactor-jsonl-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("frames.jsonl");
        let mut text = String::new();
        for i in 0..37u64 {
            let t = i as f64 / 36.0;
            let speed = 20.0 - 6.0 * t;
            text.push_str(&format!(
                "{{\"frame_seq_no\":{i},\"vehicle_speed_mps\":{speed},\"brake_applied\":true,\"linear_acceleration_mps2_x\":-6.0,\"t_s\":{t},\"latitude_deg\":12.345,\"longitude_deg\":7.654}}\n"
            ));
        }
        std::fs::write(&path, &text).unwrap();
        let doc = execute(&["--jsonl".into(), path.display().to_string()]).unwrap();
        assert_eq!(doc["source"], "sei");
        assert_eq!(doc["privacy"], true);
        assert!(doc["rate_in_band"] == true);
        assert!(!leaks_identity(&doc));
        assert!(!doc.to_string().contains("12.345"));
        let segs = doc["segments"].as_array().unwrap();
        assert_eq!(segs.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
