use crate::error::ParseError;
use crate::mp4::{
    AutopilotState, DurationSource, Frame, Gear, ParseOutput, SeiMetadata, VideoInfo,
};
use serde_json::{json, Map, Value};

/// One exported column. `source` is `measured` (as reported by the car) or
/// `calculated` (derived here). Units the Tesla spec does not state are
/// `unspecified by spec`.
pub struct Column {
    pub name: &'static str,
    pub source: &'static str,
    pub unit: &'static str,
    pub formula: &'static str,
    pub note: &'static str,
}

pub const COLUMNS: &[Column] = &[
    Column { name: "index", source: "calculated", unit: "1", formula: "zero-based order of IDR (nal_unit_type 5) and non-IDR slice (nal_unit_type 1) NAL units", note: "" },
    Column { name: "nal_type", source: "measured", unit: "1", formula: "", note: "H.264 nal_unit_type of this frame" },
    Column { name: "idr", source: "calculated", unit: "1", formula: "nal_type == 5", note: "" },
    Column { name: "t_s", source: "calculated", unit: "s", formula: "sum of preceding stts sample deltas / mdhd timescale", note: "" },
    Column { name: "dt_s", source: "calculated", unit: "s", formula: "this frame's stts sample delta / mdhd timescale", note: "one stts sample is consumed per IDR or slice NAL" },
    Column { name: "speed_kmh", source: "calculated", unit: "km/h", formula: "vehicle_speed_mps * 3.6", note: "" },
    Column { name: "distance_m", source: "calculated", unit: "m", formula: "sum over preceding frames of vehicle_speed_mps * dt_s", note: "a frame with no SEI contributes 0; a non-finite speed does not advance the sum" },
    Column { name: "version", source: "measured", unit: "1", formula: "", note: "as reported by the car" },
    Column { name: "gear_state", source: "measured", unit: "1", formula: "", note: "0 park, 1 drive, 2 reverse, 3 neutral; any other value is kept as that integer" },
    Column { name: "frame_seq_no", source: "measured", unit: "1", formula: "", note: "as reported by the car" },
    Column { name: "vehicle_speed_mps", source: "measured", unit: "m/s", formula: "", note: "as reported by the car" },
    Column { name: "accelerator_pedal_position", source: "measured", unit: "unspecified by spec", formula: "", note: "scale and range are unspecified by spec" },
    Column { name: "steering_wheel_angle", source: "measured", unit: "unspecified by spec", formula: "", note: "sign convention is unspecified by spec" },
    Column { name: "blinker_on_left", source: "measured", unit: "1", formula: "", note: "as reported by the car" },
    Column { name: "blinker_on_right", source: "measured", unit: "1", formula: "", note: "as reported by the car" },
    Column { name: "brake_applied", source: "measured", unit: "1", formula: "", note: "as reported by the car" },
    Column { name: "autopilot_state", source: "measured", unit: "1", formula: "", note: "0 none, 1 self_driving, 2 autosteer, 3 tacc; any other value is kept as that integer" },
    Column { name: "latitude_deg", source: "measured", unit: "deg", formula: "", note: "as reported by the car" },
    Column { name: "longitude_deg", source: "measured", unit: "deg", formula: "", note: "as reported by the car" },
    Column { name: "heading_deg", source: "measured", unit: "deg", formula: "", note: "as reported by the car" },
    Column { name: "linear_acceleration_mps2_x", source: "measured", unit: "m/s^2", formula: "", note: "axis frame is unspecified by spec" },
    Column { name: "linear_acceleration_mps2_y", source: "measured", unit: "m/s^2", formula: "", note: "axis frame is unspecified by spec" },
    Column { name: "linear_acceleration_mps2_z", source: "measured", unit: "m/s^2", formula: "", note: "axis frame is unspecified by spec" },
];

fn schema() -> Value {
    let fields: Vec<Value> = COLUMNS
        .iter()
        .map(|c| {
            let mut m = Map::new();
            m.insert("name".into(), json!(c.name));
            m.insert("source".into(), json!(c.source));
            m.insert("unit".into(), json!(c.unit));
            if !c.formula.is_empty() {
                m.insert("formula".into(), json!(c.formula));
            }
            if !c.note.is_empty() {
                m.insert("note".into(), json!(c.note));
            }
            Value::Object(m)
        })
        .collect();
    json!({ "fields": fields })
}

fn finite_f64(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        Value::Null
    }
}

fn finite_f32(v: f32) -> Value {
    if v.is_finite() {
        json!(f64::from(v))
    } else {
        Value::Null
    }
}

fn u64_json(n: u64) -> Value {
    const EXACT: u64 = 1 << 53;
    if n <= EXACT {
        json!(n)
    } else {
        json!(n.to_string())
    }
}

fn gear_json(g: Gear) -> Value {
    match g {
        Gear::Park => json!("park"),
        Gear::Drive => json!("drive"),
        Gear::Reverse => json!("reverse"),
        Gear::Neutral => json!("neutral"),
        Gear::Unknown(n) => json!(n),
    }
}

fn ap_json(a: AutopilotState) -> Value {
    match a {
        AutopilotState::None => json!("none"),
        AutopilotState::SelfDriving => json!("self_driving"),
        AutopilotState::Autosteer => json!("autosteer"),
        AutopilotState::Tacc => json!("tacc"),
        AutopilotState::Unknown(n) => json!(n),
    }
}

fn sei_json(m: &SeiMetadata) -> Value {
    json!({
        "version": m.version,
        "gear_state": gear_json(m.gear_state),
        "frame_seq_no": u64_json(m.frame_seq_no),
        "vehicle_speed_mps": finite_f32(m.vehicle_speed_mps),
        "accelerator_pedal_position": finite_f32(m.accelerator_pedal_position),
        "steering_wheel_angle": finite_f32(m.steering_wheel_angle),
        "blinker_on_left": m.blinker_on_left,
        "blinker_on_right": m.blinker_on_right,
        "brake_applied": m.brake_applied,
        "autopilot_state": ap_json(m.autopilot_state),
        "latitude_deg": finite_f64(m.latitude_deg),
        "longitude_deg": finite_f64(m.longitude_deg),
        "heading_deg": finite_f64(m.heading_deg),
        "linear_acceleration_mps2_x": finite_f64(m.linear_acceleration_mps2_x),
        "linear_acceleration_mps2_y": finite_f64(m.linear_acceleration_mps2_y),
        "linear_acceleration_mps2_z": finite_f64(m.linear_acceleration_mps2_z),
    })
}

fn video_json(v: &VideoInfo) -> Value {
    json!({
        "width": v.width,
        "height": v.height,
        "timescale": v.timescale,
        "frame_count": v.frame_count,
        "duration_s": v.duration_s.map(finite_f64).unwrap_or(Value::Null),
        "duration_source": match v.duration_source {
            Some(DurationSource::Mdhd) => json!("mdhd"),
            Some(DurationSource::Stts) => json!("stts"),
            None => Value::Null,
        },
        "nal_length_size": v.nal_length_size,
        "truncated": v.truncated,
    })
}

fn frame_json(f: &Frame) -> Value {
    json!({
        "index": f.index,
        "nal_type": f.nal_type,
        "idr": f.idr(),
        "t_s": f.t_s.map(finite_f64).unwrap_or(Value::Null),
        "dt_s": f.dt_s.map(finite_f64).unwrap_or(Value::Null),
        "speed_kmh": f.speed_kmh.map(finite_f64).unwrap_or(Value::Null),
        "distance_m": finite_f64(f.distance_m),
        "sei": f.sei.as_ref().map(sei_json),
    })
}

fn output_body(out: &ParseOutput) -> Value {
    match out {
        ParseOutput::Clip(c) => json!({
            "result": "clip",
            "video": video_json(&c.video),
            "frames": c.frames.iter().map(frame_json).collect::<Vec<_>>(),
        }),
        ParseOutput::NoSei {
            video,
            frames,
            explanation,
        } => json!({
            "result": "no_sei_metadata",
            "explanation": explanation,
            "video": video_json(video),
            "frames": frames.iter().map(frame_json).collect::<Vec<_>>(),
        }),
    }
}

pub fn document(out: &ParseOutput) -> Value {
    let mut body = output_body(out);
    if let Some(obj) = body.as_object_mut() {
        obj.insert("schema".into(), schema());
    }
    body
}

pub fn to_json(out: &ParseOutput) -> String {
    document(out).to_string()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn error_document(err: ParseError) -> Value {
    json!({
        "result": "error",
        "error": err.code(),
        "message": err.message(),
        "schema": schema(),
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn clips_document(files: &[(&str, Result<ParseOutput, ParseError>)]) -> Value {
    let clips: Vec<Value> = files
        .iter()
        .map(|(name, result)| {
            let mut body = match result {
                Ok(out) => output_body(out),
                Err(err) => json!({
                    "result": "error",
                    "error": err.code(),
                    "message": err.message(),
                }),
            };
            if let Some(obj) = body.as_object_mut() {
                obj.shift_insert(0, "file".into(), json!(name));
            }
            body
        })
        .collect();
    json!({ "schema": schema(), "clips": clips })
}

fn csv_cell(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

fn cell_f64(v: Option<f64>) -> String {
    match v {
        Some(n) if n.is_finite() => serde_json::to_string(&n).unwrap_or_default(),
        _ => String::new(),
    }
}

fn cell_f32(v: f32) -> String {
    if v.is_finite() {
        serde_json::to_string(&f64::from(v)).unwrap_or_default()
    } else {
        String::new()
    }
}

fn gear_cell(g: Gear) -> String {
    match g {
        Gear::Park => "park".into(),
        Gear::Drive => "drive".into(),
        Gear::Reverse => "reverse".into(),
        Gear::Neutral => "neutral".into(),
        Gear::Unknown(n) => n.to_string(),
    }
}

fn ap_cell(a: AutopilotState) -> String {
    match a {
        AutopilotState::None => "none".into(),
        AutopilotState::SelfDriving => "self_driving".into(),
        AutopilotState::Autosteer => "autosteer".into(),
        AutopilotState::Tacc => "tacc".into(),
        AutopilotState::Unknown(n) => n.to_string(),
    }
}

fn row(file: &str, f: &Frame) -> String {
    let mut cells = Vec::with_capacity(1 + COLUMNS.len());
    cells.push(csv_cell(file));
    cells.push(f.index.to_string());
    cells.push(f.nal_type.to_string());
    cells.push(if f.idr() {
        "true".into()
    } else {
        "false".into()
    });
    cells.push(cell_f64(f.t_s));
    cells.push(cell_f64(f.dt_s));
    cells.push(cell_f64(f.speed_kmh));
    cells.push(cell_f64(Some(f.distance_m)));
    if let Some(m) = &f.sei {
        cells.push(m.version.to_string());
        cells.push(gear_cell(m.gear_state));
        cells.push(m.frame_seq_no.to_string());
        cells.push(cell_f32(m.vehicle_speed_mps));
        cells.push(cell_f32(m.accelerator_pedal_position));
        cells.push(cell_f32(m.steering_wheel_angle));
        cells.push(m.blinker_on_left.to_string());
        cells.push(m.blinker_on_right.to_string());
        cells.push(m.brake_applied.to_string());
        cells.push(ap_cell(m.autopilot_state));
        cells.push(cell_f64(Some(m.latitude_deg)));
        cells.push(cell_f64(Some(m.longitude_deg)));
        cells.push(cell_f64(Some(m.heading_deg)));
        cells.push(cell_f64(Some(m.linear_acceleration_mps2_x)));
        cells.push(cell_f64(Some(m.linear_acceleration_mps2_y)));
        cells.push(cell_f64(Some(m.linear_acceleration_mps2_z)));
    } else {
        for _ in 0..16 {
            cells.push(String::new());
        }
    }
    cells.join(",")
}

pub fn to_csv(files: &[(&str, Result<ParseOutput, ParseError>)]) -> String {
    let mut out = String::new();
    out.push_str(
        "# Contactor dashcam export. Local only: this file can contain GPS from the clip.\n",
    );
    out.push_str("# name,source,unit,formula,note\n");
    for c in COLUMNS {
        out.push_str("# ");
        out.push_str(&csv_cell(c.name));
        out.push(',');
        out.push_str(c.source);
        out.push(',');
        out.push_str(&csv_cell(c.unit));
        out.push(',');
        out.push_str(&csv_cell(c.formula));
        out.push(',');
        out.push_str(&csv_cell(c.note));
        out.push('\n');
    }
    for (name, result) in files {
        match result {
            Ok(ParseOutput::NoSei { explanation, .. }) => {
                out.push_str("# result: no_sei_metadata\n# file: ");
                out.push_str(&csv_cell(name));
                out.push_str("\n# explanation: ");
                out.push_str(&csv_cell(explanation));
                out.push('\n');
            }
            Err(err) => {
                out.push_str("# result: error\n# file: ");
                out.push_str(&csv_cell(name));
                out.push_str("\n# error: ");
                out.push_str(err.code());
                out.push_str("\n# message: ");
                out.push_str(&csv_cell(err.message()));
                out.push('\n');
            }
            Ok(ParseOutput::Clip(_)) => {}
        }
    }
    out.push_str("file,");
    out.push_str(&COLUMNS.iter().map(|c| c.name).collect::<Vec<_>>().join(","));
    out.push('\n');
    for (name, result) in files {
        if let Ok(parsed) = result {
            for frame in parsed.frames() {
                out.push_str(&row(name, frame));
                out.push('\n');
            }
        }
    }
    out
}
