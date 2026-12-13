use serde_json::{Map, Value, json};
use std::fmt;

pub const HZ_MIN: f64 = 30.0;
pub const HZ_MAX: f64 = 36.0;
pub const NOMINAL_HZ: f64 = 36.0;
pub const EARTH_RADIUS_M: f64 = 6_371_000.0;
const MAX_FRAME: usize = 1 << 20;
const MAX_LINE: usize = 65_536;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeError {
    pub kind: &'static str,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind)
    }
}

impl std::error::Error for DecodeError {}

fn err(kind: &'static str) -> DecodeError {
    DecodeError { kind }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gear {
    Park,
    Drive,
    Reverse,
    Neutral,
    Other(i32),
}

impl Gear {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => Gear::Park,
            1 => Gear::Drive,
            2 => Gear::Reverse,
            3 => Gear::Neutral,
            n => Gear::Other(n),
        }
    }

    pub fn as_i32(self) -> i32 {
        match self {
            Gear::Park => 0,
            Gear::Drive => 1,
            Gear::Reverse => 2,
            Gear::Neutral => 3,
            Gear::Other(n) => n,
        }
    }

    pub fn parse(v: &Value) -> Self {
        if let Some(n) = v.as_i64() {
            return Gear::from_i32(i32::try_from(n).unwrap_or(i32::MIN));
        }
        let Some(s) = v.as_str() else {
            return Gear::Park;
        };
        if let Ok(n) = s.trim().parse::<i32>() {
            return Gear::from_i32(n);
        }
        match s.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "park" | "p" | "gear_park" | "shiftstatep" => Gear::Park,
            "drive" | "d" | "gear_drive" | "shiftstated" => Gear::Drive,
            "reverse" | "r" | "gear_reverse" | "shiftstater" => Gear::Reverse,
            "neutral" | "n" | "gear_neutral" | "shiftstaten" => Gear::Neutral,
            _ => Gear::Other(-1),
        }
    }

    pub fn to_json(self) -> Value {
        match self {
            Gear::Park => json!("park"),
            Gear::Drive => json!("drive"),
            Gear::Reverse => json!("reverse"),
            Gear::Neutral => json!("neutral"),
            Gear::Other(n) => json!(n),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutopilotState {
    Inactive,
    SelfDriving,
    Autosteer,
    Tacc,
    Other(i32),
}

impl AutopilotState {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => AutopilotState::Inactive,
            1 => AutopilotState::SelfDriving,
            2 => AutopilotState::Autosteer,
            3 => AutopilotState::Tacc,
            n => AutopilotState::Other(n),
        }
    }

    pub fn as_i32(self) -> i32 {
        match self {
            AutopilotState::Inactive => 0,
            AutopilotState::SelfDriving => 1,
            AutopilotState::Autosteer => 2,
            AutopilotState::Tacc => 3,
            AutopilotState::Other(n) => n,
        }
    }

    pub fn engaged(self) -> bool {
        match self {
            AutopilotState::Inactive => false,
            AutopilotState::Other(n) => n > 0,
            AutopilotState::SelfDriving | AutopilotState::Autosteer | AutopilotState::Tacc => true,
        }
    }

    pub fn parse(v: &Value) -> Self {
        if let Some(n) = v.as_i64() {
            return AutopilotState::from_i32(i32::try_from(n).unwrap_or(i32::MIN));
        }
        let Some(s) = v.as_str() else {
            return AutopilotState::Inactive;
        };
        if let Ok(n) = s.trim().parse::<i32>() {
            return AutopilotState::from_i32(n);
        }
        match s
            .trim()
            .to_ascii_lowercase()
            .replace(['-', ' '], "_")
            .as_str()
        {
            "none" | "off" | "inactive" | "manual" => AutopilotState::Inactive,
            "self_driving" | "selfdriving" | "fsd" => AutopilotState::SelfDriving,
            "autosteer" | "auto_steer" => AutopilotState::Autosteer,
            "tacc" => AutopilotState::Tacc,
            _ => AutopilotState::Other(-1),
        }
    }

    pub fn to_json(self) -> Value {
        match self {
            AutopilotState::Inactive => json!("none"),
            AutopilotState::SelfDriving => json!("self_driving"),
            AutopilotState::Autosteer => json!("autosteer"),
            AutopilotState::Tacc => json!("tacc"),
            AutopilotState::Other(n) => json!(n),
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct SeiMetadata {
    pub version: u32,
    pub gear_state: Gear,
    pub frame_seq_no: u64,
    pub vehicle_speed_mps: f32,
    pub accelerator_pedal_position: f32,
    pub steering_wheel_angle: f32,
    pub brake_applied: bool,
    pub autopilot_state: AutopilotState,
    pub linear_acceleration_mps2_x: f64,
    pub linear_acceleration_mps2_y: f64,
    pub linear_acceleration_mps2_z: f64,
    pub ax_known: bool,
    pub blinker_on_left: bool,
    pub blinker_on_right: bool,
    pub heading_deg: Option<f64>,
    pub t_s: Option<f64>,
    pub east_m: Option<f64>,
    pub north_m: Option<f64>,
    pub step_east_m: Option<f64>,
    pub step_north_m: Option<f64>,
    lat_deg: Option<f64>,
    lon_deg: Option<f64>,
}

impl fmt::Debug for SeiMetadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeiMetadata")
            .field("version", &self.version)
            .field("gear_state", &self.gear_state)
            .field("frame_seq_no", &self.frame_seq_no)
            .field("vehicle_speed_mps", &self.vehicle_speed_mps)
            .field(
                "accelerator_pedal_position",
                &self.accelerator_pedal_position,
            )
            .field("steering_wheel_angle", &self.steering_wheel_angle)
            .field("brake_applied", &self.brake_applied)
            .field("autopilot_state", &self.autopilot_state)
            .field(
                "linear_acceleration_mps2_x",
                &self.linear_acceleration_mps2_x,
            )
            .field(
                "linear_acceleration_mps2_y",
                &self.linear_acceleration_mps2_y,
            )
            .field(
                "linear_acceleration_mps2_z",
                &self.linear_acceleration_mps2_z,
            )
            .field("ax_known", &self.ax_known)
            .field("blinker_on_left", &self.blinker_on_left)
            .field("blinker_on_right", &self.blinker_on_right)
            .field("heading_deg", &self.heading_deg)
            .field("t_s", &self.t_s)
            .field("east_m", &self.east_m)
            .field("north_m", &self.north_m)
            .field("step_east_m", &self.step_east_m)
            .field("step_north_m", &self.step_north_m)
            .finish()
    }
}

impl Default for SeiMetadata {
    fn default() -> Self {
        SeiMetadata {
            version: 0,
            gear_state: Gear::Park,
            frame_seq_no: 0,
            vehicle_speed_mps: 0.0,
            accelerator_pedal_position: 0.0,
            steering_wheel_angle: 0.0,
            brake_applied: false,
            autopilot_state: AutopilotState::Inactive,
            linear_acceleration_mps2_x: 0.0,
            linear_acceleration_mps2_y: 0.0,
            linear_acceleration_mps2_z: 0.0,
            ax_known: false,
            blinker_on_left: false,
            blinker_on_right: false,
            heading_deg: None,
            t_s: None,
            east_m: None,
            north_m: None,
            step_east_m: None,
            step_north_m: None,
            lat_deg: None,
            lon_deg: None,
        }
    }
}

fn rnd(v: f64, n: usize) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    format!("{v:.n$}").parse().unwrap_or(v)
}

fn plausible_fix(lat: f64, lon: f64) -> bool {
    lat.is_finite()
        && lon.is_finite()
        && (-90.0..=90.0).contains(&lat)
        && (-180.0..=180.0).contains(&lon)
}

fn displace(lat0: f64, lon0: f64, lat: f64, lon: f64) -> (f64, f64) {
    let north = (lat - lat0).to_radians() * EARTH_RADIUS_M;
    let east = (lon - lon0).to_radians() * EARTH_RADIUS_M * lat0.to_radians().cos();
    (rnd(east, 2), rnd(north, 2))
}

pub fn apply_relative_displacement(frames: &mut [SeiMetadata]) {
    let origin = frames.iter().find_map(|f| match (f.lat_deg, f.lon_deg) {
        (Some(lat), Some(lon)) if plausible_fix(lat, lon) => Some((lat, lon)),
        _ => None,
    });
    let mut prev: Option<(f64, f64)> = None;
    for f in frames.iter_mut() {
        if let (Some((lat0, lon0)), Some(lat), Some(lon)) = (origin, f.lat_deg, f.lon_deg) {
            if plausible_fix(lat, lon) {
                let (east, north) = displace(lat0, lon0, lat, lon);
                let (step_e, step_n) = match prev {
                    Some((pe, pn)) => (rnd(east - pe, 2), rnd(north - pn, 2)),
                    None => (0.0, 0.0),
                };
                f.east_m = Some(east);
                f.north_m = Some(north);
                f.step_east_m = Some(step_e);
                f.step_north_m = Some(step_n);
                prev = Some((east, north));
            }
        }
        f.lat_deg = None;
        f.lon_deg = None;
    }
}

pub fn rate_in_band(hz: f64) -> bool {
    hz.is_finite() && (HZ_MIN - 0.5..=HZ_MAX + 0.5).contains(&hz)
}

pub fn implied_hz(frames: &[SeiMetadata]) -> Option<f64> {
    let times: Vec<f64> = frames
        .iter()
        .filter_map(|f| f.t_s.filter(|t| t.is_finite()))
        .collect();
    if times.len() < 2 {
        return None;
    }
    let dt = times[times.len() - 1] - times[0];
    (dt > 1e-9).then(|| (times.len() - 1) as f64 / dt)
}

pub fn stamp_missing(frames: &mut [SeiMetadata], hz: f64, t0: f64) -> Result<(), DecodeError> {
    if !hz.is_finite() || !(HZ_MIN..=HZ_MAX).contains(&hz) || !t0.is_finite() {
        return Err(err("hz"));
    }
    let seq0 = frames.first().map(|f| f.frame_seq_no).unwrap_or(0);
    let monotonic = frames
        .windows(2)
        .all(|w| w[1].frame_seq_no >= w[0].frame_seq_no);
    let distinct = frames
        .windows(2)
        .any(|w| w[1].frame_seq_no != w[0].frame_seq_no);
    for (i, f) in frames.iter_mut().enumerate() {
        if f.t_s.is_none() {
            let ticks = if monotonic && distinct {
                f.frame_seq_no.saturating_sub(seq0)
            } else {
                i as u64
            };
            f.t_s = Some(t0 + ticks as f64 / hz);
        }
    }
    Ok(())
}

struct Cursor<'a> {
    buf: &'a [u8],
    i: usize,
}

impl<'a> Cursor<'a> {
    fn u8(&mut self) -> Result<u8, DecodeError> {
        let b = *self.buf.get(self.i).ok_or(err("truncated"))?;
        self.i += 1;
        Ok(b)
    }

    fn varint(&mut self) -> Result<u64, DecodeError> {
        let mut n = 0u64;
        let mut shift = 0u32;
        for _ in 0..10 {
            let b = self.u8()?;
            let piece = u64::from(b & 0x7f);
            if shift == 63 && piece > 1 {
                return Err(err("varint"));
            }
            n |= piece << shift;
            if b & 0x80 == 0 {
                return Ok(n);
            }
            shift += 7;
            if shift > 63 {
                return Err(err("varint"));
            }
        }
        Err(err("varint"))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let end = self.i.checked_add(n).ok_or(err("truncated"))?;
        if end > self.buf.len() {
            return Err(err("truncated"));
        }
        let s = &self.buf[self.i..end];
        self.i = end;
        Ok(s)
    }

    fn skip(&mut self, wt: u32) -> Result<(), DecodeError> {
        match wt {
            0 => {
                self.varint()?;
                Ok(())
            }
            1 => {
                self.take(8)?;
                Ok(())
            }
            2 => {
                let n = self.varint()?;
                if n > MAX_FRAME as u64 {
                    return Err(err("too_large"));
                }
                self.take(n as usize)?;
                Ok(())
            }
            5 => {
                self.take(4)?;
                Ok(())
            }
            _ => Err(err("wire_type")),
        }
    }
}

fn u32_of(n: u64) -> Result<u32, DecodeError> {
    u32::try_from(n).map_err(|_| err("varint"))
}

fn i32_of(n: u64) -> Result<i32, DecodeError> {
    i32::try_from(n).map_err(|_| err("varint"))
}

fn f32_of(c: &mut Cursor<'_>) -> Result<f32, DecodeError> {
    let b = c.take(4)?;
    let v = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    Ok(if v.is_finite() { v } else { 0.0 })
}

fn f64_of(c: &mut Cursor<'_>) -> Result<f64, DecodeError> {
    let b = c.take(8)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(b);
    Ok(f64::from_le_bytes(a))
}

fn wire_ok(num: u32, wt: u32) -> bool {
    match num {
        1 | 2 | 3 | 7 | 8 | 9 | 10 => wt == 0,
        4..=6 => wt == 5,
        11..=16 => wt == 1,
        _ => false,
    }
}

fn apply(
    m: &mut SeiMetadata,
    seen: &mut u32,
    num: u32,
    wt: u32,
    c: &mut Cursor<'_>,
) -> Result<(), DecodeError> {
    if (1..=16).contains(&num) && !wire_ok(num, wt) {
        return Err(err("wire_type"));
    }
    match num {
        1 => m.version = u32_of(c.varint()?)?,
        2 => m.gear_state = Gear::from_i32(i32_of(c.varint()?)?),
        3 => m.frame_seq_no = c.varint()?,
        4 => m.vehicle_speed_mps = f32_of(c)?,
        5 => m.accelerator_pedal_position = f32_of(c)?,
        6 => m.steering_wheel_angle = f32_of(c)?,
        7 => m.blinker_on_left = c.varint()? != 0,
        8 => m.blinker_on_right = c.varint()? != 0,
        9 => m.brake_applied = c.varint()? != 0,
        10 => m.autopilot_state = AutopilotState::from_i32(i32_of(c.varint()?)?),
        11 => {
            let v = f64_of(c)?;
            if v.is_finite() {
                m.lat_deg = Some(v);
            }
        }
        12 => {
            let v = f64_of(c)?;
            if v.is_finite() {
                m.lon_deg = Some(v);
            }
        }
        13 => {
            let v = f64_of(c)?;
            if v.is_finite() {
                m.heading_deg = Some(v);
            }
        }
        14 => {
            let v = f64_of(c)?;
            m.linear_acceleration_mps2_x = if v.is_finite() { v } else { 0.0 };
            m.ax_known = true;
        }
        15 => {
            let v = f64_of(c)?;
            m.linear_acceleration_mps2_y = if v.is_finite() { v } else { 0.0 };
            m.ax_known = true;
        }
        16 => {
            let v = f64_of(c)?;
            m.linear_acceleration_mps2_z = if v.is_finite() { v } else { 0.0 };
            m.ax_known = true;
        }
        _ => c.skip(wt)?,
    }
    if (1..=16).contains(&num) {
        *seen |= 1u32 << num;
    }
    Ok(())
}

fn decode_message(buf: &[u8]) -> Result<SeiMetadata, DecodeError> {
    if buf.is_empty() || buf.len() > MAX_FRAME {
        return Err(err(if buf.is_empty() { "empty" } else { "too_large" }));
    }
    let mut c = Cursor { buf, i: 0 };
    let mut m = SeiMetadata::default();
    let mut seen = 0u32;
    while c.i < c.buf.len() {
        let key = c.varint()?;
        let wt = (key & 7) as u32;
        let num = (key >> 3) as u32;
        if num == 0 {
            return Err(err("field"));
        }
        apply(&mut m, &mut seen, num, wt, &mut c)?;
    }
    if seen == 0 {
        return Err(err("empty"));
    }
    Ok(m)
}

fn unescape(rbsp: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(rbsp.len());
    let mut z = 0u8;
    for &b in rbsp {
        if z == 2 && b == 3 {
            z = 0;
            continue;
        }
        o.push(b);
        z = if b == 0 {
            z.saturating_add(1).min(2)
        } else {
            0
        };
    }
    o
}

fn sei_count(b: &[u8]) -> Option<(usize, usize)> {
    let mut v = 0usize;
    let mut n = 0usize;
    for &x in b {
        n += 1;
        v = v.saturating_add(usize::from(x));
        if x != 0xff {
            return Some((v, n));
        }
        if n > 8 {
            return None;
        }
    }
    None
}

fn nal_rbsp(buf: &[u8]) -> Option<&[u8]> {
    let body = if buf.starts_with(&[0, 0, 0, 1]) {
        &buf[4..]
    } else if buf.starts_with(&[0, 0, 1]) {
        &buf[3..]
    } else if buf.len() >= 5 {
        let n = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        if n + 4 == buf.len() { &buf[4..] } else { buf }
    } else {
        buf
    };
    if body.first().is_some_and(|b| b & 0x1f == 6) {
        Some(&body[1..])
    } else {
        None
    }
}

fn sei_candidates(buf: &[u8]) -> Vec<Vec<u8>> {
    let Some(raw) = nal_rbsp(buf) else {
        return Vec::new();
    };
    let rbsp = unescape(raw);
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < rbsp.len() {
        let rest = &rbsp[i..];
        if rest.first() == Some(&0x80) && rest[1..].iter().all(|b| *b == 0) {
            break;
        }
        let Some((pt, n1)) = sei_count(rest) else {
            break;
        };
        i += n1;
        if i >= rbsp.len() {
            break;
        }
        let Some((ps, n2)) = sei_count(&rbsp[i..]) else {
            break;
        };
        i += n2;
        if ps > MAX_FRAME || i + ps > rbsp.len() {
            break;
        }
        if pt == 5 && ps > 0 {
            let payload = &rbsp[i..i + ps];
            if payload.len() >= 16 {
                out.push(payload[16..].to_vec());
            }
            out.push(payload.to_vec());
        }
        i += ps;
    }
    out
}

pub fn decode(buf: &[u8]) -> Result<SeiMetadata, DecodeError> {
    if buf.len() > MAX_FRAME {
        return Err(err("too_large"));
    }
    if let Ok(m) = decode_message(buf) {
        return Ok(m);
    }
    for p in sei_candidates(buf) {
        if let Ok(m) = decode_message(&p) {
            return Ok(m);
        }
    }
    Err(err("sei_metadata"))
}

fn push_varint(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let mut b = (n & 0x7f) as u8;
        n >>= 7;
        if n != 0 {
            b |= 0x80;
        }
        out.push(b);
        if n == 0 {
            break;
        }
    }
}

fn push_key(out: &mut Vec<u8>, field: u32, wt: u32) {
    push_varint(out, u64::from((field << 3) | wt));
}

fn push_f32(out: &mut Vec<u8>, field: u32, v: f32) {
    if v.is_finite() && v != 0.0 {
        push_key(out, field, 5);
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn push_f64(out: &mut Vec<u8>, field: u32, v: f64) {
    if v.is_finite() && v != 0.0 {
        push_key(out, field, 1);
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn push_enum(out: &mut Vec<u8>, field: u32, v: i32) {
    if v > 0 {
        push_key(out, field, 0);
        push_varint(out, u64::from(v as u32));
    }
}

pub fn encode(m: &SeiMetadata) -> Vec<u8> {
    let mut o = Vec::new();
    if m.version != 0 {
        push_key(&mut o, 1, 0);
        push_varint(&mut o, u64::from(m.version));
    }
    push_enum(&mut o, 2, m.gear_state.as_i32());
    if m.frame_seq_no != 0 {
        push_key(&mut o, 3, 0);
        push_varint(&mut o, m.frame_seq_no);
    }
    push_f32(&mut o, 4, m.vehicle_speed_mps);
    push_f32(&mut o, 5, m.accelerator_pedal_position);
    push_f32(&mut o, 6, m.steering_wheel_angle);
    if m.blinker_on_left {
        push_key(&mut o, 7, 0);
        push_varint(&mut o, 1);
    }
    if m.blinker_on_right {
        push_key(&mut o, 8, 0);
        push_varint(&mut o, 1);
    }
    if m.brake_applied {
        push_key(&mut o, 9, 0);
        push_varint(&mut o, 1);
    }
    push_enum(&mut o, 10, m.autopilot_state.as_i32());
    if let Some(h) = m.heading_deg.filter(|h| h.is_finite()) {
        push_key(&mut o, 13, 1);
        o.extend_from_slice(&h.to_le_bytes());
    }
    push_f64(&mut o, 14, m.linear_acceleration_mps2_x);
    push_f64(&mut o, 15, m.linear_acceleration_mps2_y);
    push_f64(&mut o, 16, m.linear_acceleration_mps2_z);
    o
}

fn json_f64(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_i64().map(|n| n as f64))
        .or_else(|| v.as_u64().map(|n| n as f64))
        .filter(|n| n.is_finite())
}

fn json_u32(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|n| u32::try_from(n).ok()).or_else(|| {
        json_f64(v).and_then(|n| (n >= 0.0 && n <= f64::from(u32::MAX)).then_some(n as u32))
    })
}

fn json_u64(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| {
        json_f64(v).and_then(|n| (n >= 0.0 && n < (1u64 << 53) as f64).then_some(n as u64))
    })
}

fn json_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn num_key(obj: &Map<String, Value>, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| obj.get(*k).and_then(json_f64))
}

fn fix_from(obj: &Map<String, Value>) -> (Option<f64>, Option<f64>) {
    let mut lat = num_key(obj, &["latitude_deg", "latitude", "lat"]);
    let mut lon = num_key(obj, &["longitude_deg", "longitude", "lon", "lng"]);
    for nest in ["gps", "location", "position"] {
        if let Some(g) = obj.get(nest).and_then(Value::as_object) {
            lat = lat.or_else(|| num_key(g, &["latitude_deg", "latitude", "lat"]));
            lon = lon.or_else(|| num_key(g, &["longitude_deg", "longitude", "lon", "lng"]));
        }
    }
    (lat.filter(|v| v.is_finite()), lon.filter(|v| v.is_finite()))
}

fn frame_from_value(v: &Value) -> Result<SeiMetadata, String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "expected an object".to_string())?;
    let mut m = SeiMetadata::default();
    if let Some(n) = obj.get("version").and_then(json_u32) {
        m.version = n;
    }
    if let Some(g) = obj.get("gear_state") {
        m.gear_state = Gear::parse(g);
    }
    if let Some(n) = obj.get("frame_seq_no").and_then(json_u64) {
        m.frame_seq_no = n;
    }
    if let Some(n) = obj.get("vehicle_speed_mps").and_then(json_f64) {
        m.vehicle_speed_mps = n as f32;
    }
    if let Some(n) = obj.get("accelerator_pedal_position").and_then(json_f64) {
        m.accelerator_pedal_position = n as f32;
    }
    if let Some(n) = obj.get("steering_wheel_angle").and_then(json_f64) {
        m.steering_wheel_angle = n as f32;
    }
    if let Some(b) = obj.get("brake_applied").and_then(json_bool) {
        m.brake_applied = b;
    }
    if let Some(a) = obj.get("autopilot_state") {
        m.autopilot_state = AutopilotState::parse(a);
    }
    if let Some(a) = obj
        .get("linear_acceleration_mps2")
        .and_then(Value::as_object)
    {
        if let Some(x) = a.get("x").and_then(json_f64) {
            m.linear_acceleration_mps2_x = x;
            m.ax_known = true;
        }
        if let Some(y) = a.get("y").and_then(json_f64) {
            m.linear_acceleration_mps2_y = y;
            m.ax_known = true;
        }
        if let Some(z) = a.get("z").and_then(json_f64) {
            m.linear_acceleration_mps2_z = z;
            m.ax_known = true;
        }
    }
    if let Some(x) = obj.get("linear_acceleration_mps2_x").and_then(json_f64) {
        m.linear_acceleration_mps2_x = x;
        m.ax_known = true;
    }
    if let Some(y) = obj.get("linear_acceleration_mps2_y").and_then(json_f64) {
        m.linear_acceleration_mps2_y = y;
        m.ax_known = true;
    }
    if let Some(z) = obj.get("linear_acceleration_mps2_z").and_then(json_f64) {
        m.linear_acceleration_mps2_z = z;
        m.ax_known = true;
    }
    if let Some(b) = obj.get("blinker_on_left").and_then(json_bool) {
        m.blinker_on_left = b;
    }
    if let Some(b) = obj.get("blinker_on_right").and_then(json_bool) {
        m.blinker_on_right = b;
    }
    m.heading_deg = obj.get("heading_deg").and_then(json_f64);
    m.t_s = obj.get("t_s").and_then(json_f64).or_else(|| {
        obj.get("t_us")
            .and_then(json_f64)
            .map(|us| us / 1_000_000.0)
    });
    m.east_m = obj.get("east_m").and_then(json_f64);
    m.north_m = obj.get("north_m").and_then(json_f64);
    m.step_east_m = obj.get("step_east_m").and_then(json_f64);
    m.step_north_m = obj.get("step_north_m").and_then(json_f64);
    let (lat, lon) = fix_from(obj);
    m.lat_deg = lat;
    m.lon_deg = lon;
    Ok(m)
}

fn push_opt(map: &mut Map<String, Value>, key: &str, v: Option<f64>, digits: usize) {
    if let Some(x) = v.filter(|x| x.is_finite()) {
        map.insert(key.into(), json!(rnd(x, digits)));
    }
}

pub fn to_value(m: &SeiMetadata) -> Value {
    let mut o = Map::new();
    o.insert("version".into(), json!(m.version));
    o.insert("gear_state".into(), m.gear_state.to_json());
    o.insert("frame_seq_no".into(), json!(m.frame_seq_no));
    o.insert(
        "vehicle_speed_mps".into(),
        json!(rnd(f64::from(m.vehicle_speed_mps), 3)),
    );
    o.insert(
        "accelerator_pedal_position".into(),
        json!(rnd(f64::from(m.accelerator_pedal_position), 4)),
    );
    o.insert(
        "steering_wheel_angle".into(),
        json!(rnd(f64::from(m.steering_wheel_angle), 3)),
    );
    o.insert("brake_applied".into(), json!(m.brake_applied));
    o.insert("autopilot_state".into(), m.autopilot_state.to_json());
    if m.ax_known {
        o.insert(
            "linear_acceleration_mps2_x".into(),
            json!(rnd(m.linear_acceleration_mps2_x, 4)),
        );
        o.insert(
            "linear_acceleration_mps2_y".into(),
            json!(rnd(m.linear_acceleration_mps2_y, 4)),
        );
        o.insert(
            "linear_acceleration_mps2_z".into(),
            json!(rnd(m.linear_acceleration_mps2_z, 4)),
        );
    }
    o.insert("blinker_on_left".into(), json!(m.blinker_on_left));
    o.insert("blinker_on_right".into(), json!(m.blinker_on_right));
    push_opt(&mut o, "heading_deg", m.heading_deg, 1);
    push_opt(&mut o, "t_s", m.t_s, 6);
    push_opt(&mut o, "east_m", m.east_m, 2);
    push_opt(&mut o, "north_m", m.north_m, 2);
    push_opt(&mut o, "step_east_m", m.step_east_m, 2);
    push_opt(&mut o, "step_north_m", m.step_north_m, 2);
    Value::Object(o)
}

fn forbidden_line(text: &str) -> bool {
    let l = text.to_ascii_lowercase();
    [
        "\"latitude",
        "\"longitude",
        "\"lat\"",
        "\"lon\"",
        "\"lng\"",
        "\"gps\"",
        "\"vin\"",
    ]
    .iter()
    .any(|k| l.contains(k))
}

pub fn export_jsonl(frames: &mut [SeiMetadata]) -> String {
    apply_relative_displacement(frames);
    let mut s = String::new();
    for f in frames.iter() {
        let line = to_value(f).to_string();
        if forbidden_line(&line) {
            s.push_str("{}\n");
        } else {
            s.push_str(&line);
            s.push('\n');
        }
    }
    s
}

pub fn import_jsonl(text: &str) -> Result<Vec<SeiMetadata>, String> {
    let mut frames = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.len() > MAX_LINE {
            return Err(format!("line {}: too long", n + 1));
        }
        let v: Value = serde_json::from_str(line).map_err(|e| format!("line {}: {e}", n + 1))?;
        frames.push(frame_from_value(&v).map_err(|e| format!("line {}: {e}", n + 1))?);
    }
    apply_relative_displacement(&mut frames);
    Ok(frames)
}

fn record(out: &mut Vec<(&'static str, bool, String)>, name: &'static str, r: Result<(), String>) {
    match r {
        Ok(()) => out.push((name, true, String::new())),
        Err(e) => out.push((name, false, e)),
    }
}

fn need(cond: bool, detail: &str) -> Result<(), String> {
    cond.then_some(()).ok_or_else(|| detail.to_string())
}

fn sample_frame() -> SeiMetadata {
    SeiMetadata {
        version: 1,
        gear_state: Gear::Drive,
        frame_seq_no: 100,
        vehicle_speed_mps: 10.0,
        accelerator_pedal_position: 0.2,
        steering_wheel_angle: -4.5,
        brake_applied: true,
        autopilot_state: AutopilotState::SelfDriving,
        linear_acceleration_mps2_x: -4.0,
        linear_acceleration_mps2_y: 0.25,
        linear_acceleration_mps2_z: 9.8,
        ax_known: true,
        blinker_on_left: true,
        blinker_on_right: false,
        heading_deg: Some(90.0),
        ..SeiMetadata::default()
    }
}

fn check_roundtrip() -> Result<(), String> {
    let m = sample_frame();
    let back = decode(&encode(&m)).map_err(|e| e.kind.to_string())?;
    need(
        back.version == 1 && back.gear_state == Gear::Drive && back.frame_seq_no == 100,
        "identity fields",
    )?;
    need((back.vehicle_speed_mps - 10.0).abs() < 1e-6, "speed")?;
    need(
        (back.accelerator_pedal_position - 0.2).abs() < 1e-6,
        "pedal",
    )?;
    need((back.steering_wheel_angle + 4.5).abs() < 1e-5, "steer")?;
    need(
        back.brake_applied && back.blinker_on_left && !back.blinker_on_right,
        "flags",
    )?;
    need(
        back.autopilot_state == AutopilotState::SelfDriving,
        "autopilot",
    )?;
    need(
        (back.linear_acceleration_mps2_x + 4.0).abs() < 1e-12 && back.ax_known,
        "ax",
    )?;
    need(
        back.heading_deg.is_some_and(|h| (h - 90.0).abs() < 1e-9),
        "heading",
    )?;
    need(
        back.lat_deg.is_none() && back.lon_deg.is_none(),
        "encode wrote coordinates",
    )
}

fn check_bytes() -> Result<(), String> {
    let m = SeiMetadata {
        version: 1,
        gear_state: Gear::Drive,
        frame_seq_no: 100,
        vehicle_speed_mps: 10.0,
        brake_applied: true,
        linear_acceleration_mps2_x: -4.0,
        ax_known: true,
        ..SeiMetadata::default()
    };
    let mut expect = vec![0x08, 0x01, 0x10, 0x01, 0x18, 0x64, 0x25];
    expect.extend_from_slice(&10.0f32.to_le_bytes());
    expect.push(0x48);
    expect.push(0x01);
    expect.push(0x71);
    expect.extend_from_slice(&(-4.0f64).to_le_bytes());
    need(encode(&m) == expect, "field numbers drifted")
}

fn check_nal() -> Result<(), String> {
    let raw = encode(&sample_frame());
    let wrapped = wrap_sei(&raw);
    let back = decode(&wrapped).map_err(|e| e.kind.to_string())?;
    need(
        back.frame_seq_no == 100 && back.gear_state == Gear::Drive && back.brake_applied,
        "sei unwrap",
    )?;
    need(
        (back.linear_acceleration_mps2_x + 4.0).abs() < 1e-9,
        "sei ax",
    )
}

fn check_jsonl_privacy() -> Result<(), String> {
    let lat = 12.345;
    let lon = 7.654;
    let line = format!(
        "{{\"version\":1,\"gear_state\":\"drive\",\"frame_seq_no\":1,\"vehicle_speed_mps\":12.5,\"latitude_deg\":{lat},\"longitude_deg\":{lon},\"linear_acceleration_mps2_x\":-0.2}}"
    );
    let line2 = format!(
        "{{\"version\":1,\"gear_state\":\"drive\",\"frame_seq_no\":2,\"vehicle_speed_mps\":12.5,\"latitude_deg\":{},\"longitude_deg\":{lon},\"linear_acceleration_mps2_x\":-0.2}}",
        lat + 0.001
    );
    let text = format!("{line}\n{line2}\n");
    let mut frames = import_jsonl(&text)?;
    need(frames.len() == 2, "two frames")?;
    need(
        frames
            .iter()
            .all(|f| f.lat_deg.is_none() && f.lon_deg.is_none()),
        "fix retained",
    )?;
    let north = frames[1].north_m.unwrap_or(0.0);
    need((100.0..130.0).contains(&north), &format!("north {north}"))?;
    let exported = export_jsonl(&mut frames);
    need(
        !exported.contains("12.345") && !exported.contains("7.654"),
        "absolute coordinates survived",
    )?;
    need(!forbidden_line(&exported), "position key survived")?;
    need(
        exported.contains("\"north_m\"") && exported.contains("\"east_m\""),
        "displacement missing",
    )
}

fn check_rate() -> Result<(), String> {
    let mut frames = Vec::new();
    for i in 0..37u64 {
        frames.push(SeiMetadata {
            frame_seq_no: i,
            vehicle_speed_mps: 12.0,
            ..SeiMetadata::default()
        });
    }
    stamp_missing(&mut frames, NOMINAL_HZ, 0.0).map_err(|e| e.kind.to_string())?;
    let hz = implied_hz(&frames).ok_or_else(|| "no rate".to_string())?;
    need((hz - 36.0).abs() < 1e-6, &format!("hz {hz}"))?;
    need(
        rate_in_band(hz) && rate_in_band(30.0) && !rate_in_band(1.0),
        "band",
    )?;
    need(
        stamp_missing(&mut frames, 1.0, 0.0).is_err(),
        "1 Hz accepted",
    )
}

pub fn self_check() -> Vec<(&'static str, bool, String)> {
    let mut out = Vec::new();
    record(
        &mut out,
        "sei protobuf roundtrip",
        check_roundtrip().and(check_bytes()),
    );
    record(&mut out, "sei nal unwrap", check_nal());
    record(
        &mut out,
        "jsonl drops absolute coordinates",
        check_jsonl_privacy(),
    );
    record(
        &mut out,
        "stamped stream sits in the 30-36 Hz band",
        check_rate(),
    );
    out
}

fn wrap_sei(proto: &[u8]) -> Vec<u8> {
    let mut payload = vec![0x11u8; 16];
    payload.extend_from_slice(proto);
    let mut rbsp = vec![5u8, u8::try_from(payload.len()).unwrap_or(0)];
    rbsp.extend_from_slice(&payload);
    rbsp.push(0x80);
    let mut nal = vec![0x00, 0x00, 0x00, 0x01, 0x06];
    nal.extend_from_slice(&escape_rbsp(&rbsp));
    nal
}

fn escape_rbsp(src: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    let mut z = 0u8;
    for &b in src {
        if z == 2 && b <= 3 {
            o.push(3);
            z = 0;
        }
        o.push(b);
        z = if b == 0 {
            z.saturating_add(1).min(2)
        } else {
            0
        };
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_check_passes() {
        let failed: Vec<_> = self_check().into_iter().filter(|c| !c.1).collect();
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn field_16_and_unknown_fields_roundtrip() {
        let m = SeiMetadata {
            linear_acceleration_mps2_z: 9.8,
            ax_known: true,
            version: 1,
            ..SeiMetadata::default()
        };
        let mut b = encode(&m);
        assert_eq!(&b[..2], &[0x08, 0x01]);
        assert_eq!(&b[2..4], &[0x81, 0x01]);
        b.extend_from_slice(&[0xA0, 0x01, 0x01]);
        let back = decode(&b).unwrap();
        assert!((back.linear_acceleration_mps2_z - 9.8).abs() < 1e-12);
        assert!(back.lat_deg.is_none());
    }

    #[test]
    fn gps_on_the_wire_never_comes_back_out() {
        let mut raw = encode(&sample_frame());
        raw.push(0x59);
        raw.extend_from_slice(&12.345f64.to_le_bytes());
        raw.push(0x61);
        raw.extend_from_slice(&7.654f64.to_le_bytes());
        let decoded = decode(&raw).unwrap();
        assert_eq!(decoded.lat_deg, Some(12.345));
        assert_eq!(decoded.lon_deg, Some(7.654));
        let again = decode(&encode(&decoded)).unwrap();
        assert!(again.lat_deg.is_none() && again.lon_deg.is_none());
        let text = to_value(&decoded).to_string();
        assert!(!text.contains("12.345") && !text.contains("7.654"));
        assert!(!forbidden_line(&text));
    }

    #[test]
    fn truncated_and_empty_buffers_fail() {
        assert_eq!(decode(&[]).unwrap_err().kind, "sei_metadata");
        assert_eq!(decode(&[0x08]).unwrap_err().kind, "sei_metadata");
        assert!(decode(&[0x08, 0x01]).is_ok());
    }
}
