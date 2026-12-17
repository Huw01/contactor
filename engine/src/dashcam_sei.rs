use serde_json::{Map, Value, json};
use std::fmt;

pub const HZ_MIN: f64 = 30.0;
pub const HZ_MAX: f64 = 36.0;
pub const NOMINAL_HZ: f64 = 36.0;
pub const EARTH_RADIUS_M: f64 = 6_371_000.0;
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
        }
        if let Some(z) = a.get("z").and_then(json_f64) {
            m.linear_acceleration_mps2_z = z;
        }
    }
    if let Some(x) = obj.get("linear_acceleration_mps2_x").and_then(json_f64) {
        m.linear_acceleration_mps2_x = x;
        m.ax_known = true;
    }
    if let Some(y) = obj.get("linear_acceleration_mps2_y").and_then(json_f64) {
        m.linear_acceleration_mps2_y = y;
    }
    if let Some(z) = obj.get("linear_acceleration_mps2_z").and_then(json_f64) {
        m.linear_acceleration_mps2_z = z;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn self_check_passes() {
        let failed: Vec<_> = self_check().into_iter().filter(|c| !c.1).collect();
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn ax_known_only_when_x_is_present() {
        let y_only = frame_from_value(&json!({"linear_acceleration_mps2_y": 0.4})).unwrap();
        assert!(!y_only.ax_known);
        assert!((y_only.linear_acceleration_mps2_y - 0.4).abs() < 1e-12);
        assert_eq!(y_only.linear_acceleration_mps2_x, 0.0);
        let z_only = frame_from_value(&json!({"linear_acceleration_mps2": {"z": 9.8}})).unwrap();
        assert!(!z_only.ax_known);
        assert!((z_only.linear_acceleration_mps2_z - 9.8).abs() < 1e-12);
        let x = frame_from_value(&json!({"linear_acceleration_mps2_x": -3.5})).unwrap();
        assert!(x.ax_known);
        assert!((x.linear_acceleration_mps2_x + 3.5).abs() < 1e-12);
        let both = frame_from_value(&json!({
            "linear_acceleration_mps2": {"y": 0.2, "z": 9.8},
            "linear_acceleration_mps2_x": -1.0
        }))
        .unwrap();
        assert!(both.ax_known);
        assert!((both.linear_acceleration_mps2_y - 0.2).abs() < 1e-12);
        assert!((both.linear_acceleration_mps2_z - 9.8).abs() < 1e-12);
        assert!(
            !to_value(&y_only)
                .to_string()
                .contains("linear_acceleration")
        );
        assert!(
            to_value(&x)
                .to_string()
                .contains("linear_acceleration_mps2_x")
        );
    }
}
