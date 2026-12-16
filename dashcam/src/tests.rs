use crate::error::{ParseError, NO_SEI_EXPLANATION};
use crate::export::{to_csv, to_json, COLUMNS};
use crate::mp4::{self, AutopilotState, Frame, Gear, ParseOutput, SeiMetadata};
use crate::proto;
use crate::sei;
use serde_json::Value;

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

fn tag(out: &mut Vec<u8>, field: u32, wt: u32) {
    push_varint(out, u64::from((field << 3) | wt));
}

fn field_varint(out: &mut Vec<u8>, field: u32, v: u64) {
    tag(out, field, 0);
    push_varint(out, v);
}

fn field_f32(out: &mut Vec<u8>, field: u32, v: f32) {
    tag(out, field, 5);
    out.extend_from_slice(&v.to_le_bytes());
}

fn field_f64(out: &mut Vec<u8>, field: u32, v: f64) {
    tag(out, field, 1);
    out.extend_from_slice(&v.to_le_bytes());
}

fn field_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    tag(out, field, 2);
    push_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn insert_epb(data: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    let mut z = 0u8;
    for &b in data {
        if z >= 2 && b <= 0x03 {
            o.push(0x03);
            z = 0;
        }
        o.push(b);
        if b == 0 {
            z = z.saturating_add(1);
        } else {
            z = 0;
        }
    }
    o
}

fn rich_proto() -> Vec<u8> {
    let mut o = Vec::new();
    field_bytes(&mut o, 20, &[0x00, 0x00, 0x01]);
    field_varint(&mut o, 99, 7);
    field_varint(&mut o, 1, 3);
    field_varint(&mut o, 2, 1);
    field_varint(&mut o, 3, 1001);
    field_f32(&mut o, 4, 10.0);
    field_f32(&mut o, 5, 0.25);
    field_f32(&mut o, 6, -0.5);
    field_varint(&mut o, 7, 1);
    field_varint(&mut o, 9, 1);
    field_varint(&mut o, 10, 1);
    field_f64(&mut o, 11, 0.0);
    field_f64(&mut o, 12, 0.0);
    field_f64(&mut o, 13, 180.0);
    field_f64(&mut o, 14, 1.0);
    field_f64(&mut o, 15, 0.5);
    field_f64(&mut o, 16, -1.0);
    o
}

fn sparse_proto() -> Vec<u8> {
    let mut o = Vec::new();
    field_varint(&mut o, 2, 9);
    field_f32(&mut o, 4, 5.0);
    field_varint(&mut o, 10, 42);
    o
}

fn version_only() -> Vec<u8> {
    let mut o = Vec::new();
    field_varint(&mut o, 1, 1);
    o
}

fn be_box(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = 8 + payload.len();
    let mut v = Vec::with_capacity(size);
    v.extend_from_slice(&(size as u32).to_be_bytes());
    v.extend_from_slice(typ);
    v.extend_from_slice(payload);
    v
}

fn be_box_largesize(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = 16u64 + payload.len() as u64;
    let mut v = Vec::with_capacity(size as usize);
    v.extend_from_slice(&1u32.to_be_bytes());
    v.extend_from_slice(typ);
    v.extend_from_slice(&size.to_be_bytes());
    v.extend_from_slice(payload);
    v
}

fn be_box_to_eof(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&0u32.to_be_bytes());
    v.extend_from_slice(typ);
    v.extend_from_slice(payload);
    v
}

fn fullbox(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut p = vec![0, 0, 0, 0];
    p.extend_from_slice(body);
    be_box(typ, &p)
}

fn ftyp() -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(b"isom");
    p.extend_from_slice(&0u32.to_be_bytes());
    p.extend_from_slice(b"isom");
    be_box(b"ftyp", &p)
}

fn mdhd(timescale: u32, duration: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&0u32.to_be_bytes());
    b.extend_from_slice(&0u32.to_be_bytes());
    b.extend_from_slice(&timescale.to_be_bytes());
    b.extend_from_slice(&duration.to_be_bytes());
    b.extend_from_slice(&0u16.to_be_bytes());
    b.extend_from_slice(&0u16.to_be_bytes());
    fullbox(b"mdhd", &b)
}

fn stts(count: u32, delta: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&1u32.to_be_bytes());
    b.extend_from_slice(&count.to_be_bytes());
    b.extend_from_slice(&delta.to_be_bytes());
    fullbox(b"stts", &b)
}

fn stts_huge_count(delta: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&u32::MAX.to_be_bytes());
    b.extend_from_slice(&1u32.to_be_bytes());
    b.extend_from_slice(&delta.to_be_bytes());
    fullbox(b"stts", &b)
}

fn avc1(width: u16, height: u16, length_size: u8) -> Vec<u8> {
    let mut p = vec![0u8; 78];
    p[24..26].copy_from_slice(&width.to_be_bytes());
    p[26..28].copy_from_slice(&height.to_be_bytes());
    let avcc_payload = vec![1, 0x64, 0x00, 0x1f, 0xfc | ((length_size - 1) & 0x03), 0xe1];
    p.extend(be_box(b"avcC", &avcc_payload));
    be_box(b"avc1", &p)
}

fn moov_with(stts_box: Vec<u8>, length_size: u8, timescale: u32, duration: u32) -> Vec<u8> {
    let stsd_body = {
        let mut b = Vec::new();
        b.extend_from_slice(&1u32.to_be_bytes());
        b.extend(avc1(64, 48, length_size));
        b
    };
    let stbl = be_box(b"stbl", &[fullbox(b"stsd", &stsd_body), stts_box].concat());
    let minf = be_box(b"minf", &stbl);
    let mdia = be_box(b"mdia", &[mdhd(timescale, duration), minf].concat());
    be_box(b"moov", &be_box(b"trak", &mdia))
}

fn prefix(length_size: usize, nal: &[u8]) -> Vec<u8> {
    let mut v = vec![0u8; length_size];
    let n = nal.len();
    for i in 0..length_size {
        v[length_size - 1 - i] = ((n >> (8 * i)) & 0xff) as u8;
    }
    v.extend_from_slice(nal);
    v
}

fn sei_nal(proto: &[u8]) -> Vec<u8> {
    let mut n = vec![0x06, 0x05, 0x11, 0x42, 0x42, 0x69];
    n.extend(insert_epb(proto));
    n.push(0x80);
    n
}

fn sps() -> Vec<u8> {
    vec![0x67, 0x64, 0x00]
}

fn pps() -> Vec<u8> {
    vec![0x68, 0xce]
}

fn idr() -> Vec<u8> {
    vec![0x65, 0x88, 0x84]
}

fn slice() -> Vec<u8> {
    vec![0x41, 0x9a]
}

#[derive(Clone, Copy)]
enum MdatKind {
    Normal,
    Large,
    ToEof,
}

fn assemble(
    length_size: u8,
    nals: &[Vec<u8>],
    kind: MdatKind,
    moov_after: bool,
    lie_stts: bool,
) -> Vec<u8> {
    let frames = nals.iter().filter(|n| matches!(n[0] & 0x1f, 1 | 5)).count() as u32;
    let timescale = 1000u32;
    let delta = 1000u32;
    let duration = delta.saturating_mul(frames.max(1));
    let stts_box = if lie_stts {
        stts_huge_count(delta)
    } else {
        stts(frames, delta)
    };
    let moov = moov_with(stts_box, length_size, timescale, duration);
    let mut payload = Vec::new();
    for nal in nals {
        payload.extend(prefix(length_size as usize, nal));
    }
    let mdat = match kind {
        MdatKind::Normal => be_box(b"mdat", &payload),
        MdatKind::Large => be_box_largesize(b"mdat", &payload),
        MdatKind::ToEof => be_box_to_eof(b"mdat", &payload),
    };
    let mut file = ftyp();
    if moov_after {
        file.extend(mdat);
        file.extend(moov);
    } else {
        file.extend(moov);
        file.extend(mdat);
    }
    file
}

fn sample_nals() -> Vec<Vec<u8>> {
    vec![
        sps(),
        pps(),
        sei_nal(&rich_proto()),
        idr(),
        sei_nal(&sparse_proto()),
        slice(),
        slice(),
    ]
}

fn clip_of(nals: &[Vec<u8>]) -> Vec<u8> {
    assemble(4, nals, MdatKind::Normal, false, false)
}

fn as_clip(bytes: &[u8]) -> (mp4::VideoInfo, Vec<Frame>) {
    match mp4::parse(bytes).unwrap() {
        ParseOutput::Clip(c) => (c.video, c.frames),
        ParseOutput::NoSei { .. } => panic!("expected sei"),
    }
}

fn expect_rich(m: &SeiMetadata) {
    assert_eq!(m.version, 3);
    assert_eq!(m.gear_state, Gear::Drive);
    assert_eq!(m.frame_seq_no, 1001);
    assert_eq!(m.vehicle_speed_mps.to_bits(), 10.0f32.to_bits());
    assert_eq!(m.accelerator_pedal_position.to_bits(), 0.25f32.to_bits());
    assert_eq!(m.steering_wheel_angle.to_bits(), (-0.5f32).to_bits());
    assert!(m.blinker_on_left);
    assert!(!m.blinker_on_right);
    assert!(m.brake_applied);
    assert_eq!(m.autopilot_state, AutopilotState::SelfDriving);
    assert_eq!(m.latitude_deg.to_bits(), 0.0f64.to_bits());
    assert_eq!(m.longitude_deg.to_bits(), 0.0f64.to_bits());
    assert_eq!(m.heading_deg.to_bits(), 180.0f64.to_bits());
    assert_eq!(m.linear_acceleration_mps2_x.to_bits(), 1.0f64.to_bits());
    assert_eq!(m.linear_acceleration_mps2_y.to_bits(), 0.5f64.to_bits());
    assert_eq!(m.linear_acceleration_mps2_z.to_bits(), (-1.0f64).to_bits());
}

fn expect_sparse(m: &SeiMetadata) {
    assert_eq!(m.version, 0);
    assert_eq!(m.gear_state, Gear::Unknown(9));
    assert_eq!(m.gear_state.as_i32(), 9);
    assert_eq!(m.frame_seq_no, 0);
    assert_eq!(m.vehicle_speed_mps.to_bits(), 5.0f32.to_bits());
    assert_eq!(m.accelerator_pedal_position, 0.0);
    assert_eq!(m.steering_wheel_angle, 0.0);
    assert!(!m.blinker_on_left);
    assert!(!m.blinker_on_right);
    assert!(!m.brake_applied);
    assert_eq!(m.autopilot_state, AutopilotState::Unknown(42));
    assert_eq!(m.latitude_deg, 0.0);
    assert_eq!(m.longitude_deg, 0.0);
    assert_eq!(m.heading_deg, 0.0);
    assert_eq!(m.linear_acceleration_mps2_x, 0.0);
    assert_eq!(m.linear_acceleration_mps2_y, 0.0);
    assert_eq!(m.linear_acceleration_mps2_z, 0.0);
}

#[test]
fn emulation_prevention_round_trip_and_literal_pattern() {
    let raw = rich_proto();
    assert_eq!(sei::strip_epb(&insert_epb(&raw)), raw);
    let literal = [
        0x71, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x00, 0xf0, 0x3f,
    ];
    let plain = [0x71, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf0, 0x3f];
    assert_eq!(sei::strip_epb(&literal), plain);
    let decoded = proto::decode(&plain).unwrap();
    assert_eq!(
        decoded.linear_acceleration_mps2_x.to_bits(),
        1.0f64.to_bits()
    );
}

#[test]
fn marker_requires_a_42_run() {
    assert!(sei::sei_from_nal(&[0x06, 0x05, 0x00, 0x69, 0x00, 0x80]).is_none());
    let empty = sei::sei_from_nal(&[0x06, 0x05, 0x00, 0x42, 0x69, 0x80]).unwrap();
    assert_eq!(empty, SeiMetadata::default());
}

#[test]
fn synthetic_clip_round_trips_measured_and_calculated() {
    let bytes = clip_of(&sample_nals());
    let (video, frames) = as_clip(&bytes);
    assert_eq!(video.width, Some(64));
    assert_eq!(video.height, Some(48));
    assert_eq!(video.timescale, Some(1000));
    assert_eq!(video.frame_count, 3);
    assert_eq!(video.duration_s, Some(3.0));
    assert_eq!(video.duration_source, Some(mp4::DurationSource::Mdhd));
    assert_eq!(video.nal_length_size, 4);
    assert!(!video.truncated);
    assert_eq!(frames.len(), 3);

    assert!(frames[0].idr());
    assert_eq!(frames[0].nal_type, 5);
    assert_eq!(frames[0].t_s, Some(0.0));
    assert_eq!(frames[0].dt_s, Some(1.0));
    assert_eq!(frames[0].speed_kmh, Some(36.0));
    assert_eq!(frames[0].distance_m, 0.0);
    expect_rich(frames[0].sei.as_ref().unwrap());

    assert!(!frames[1].idr());
    assert_eq!(frames[1].nal_type, 1);
    assert_eq!(frames[1].t_s, Some(1.0));
    assert_eq!(frames[1].dt_s, Some(1.0));
    assert_eq!(frames[1].speed_kmh, Some(18.0));
    assert_eq!(frames[1].distance_m, 10.0);
    expect_sparse(frames[1].sei.as_ref().unwrap());

    assert!(frames[2].sei.is_none());
    assert_eq!(frames[2].t_s, Some(2.0));
    assert_eq!(frames[2].speed_kmh, None);
    assert_eq!(frames[2].distance_m, 15.0);

    let doc: Value = serde_json::from_str(&to_json(&ParseOutput::Clip(mp4::Clip {
        video: video.clone(),
        frames: frames.clone(),
    })))
    .unwrap();
    assert_eq!(doc["result"], "clip");
    assert_eq!(doc["frames"][0]["sei"]["gear_state"], "drive");
    assert_eq!(doc["frames"][1]["sei"]["gear_state"], 9);
    assert_eq!(doc["frames"][1]["sei"]["autopilot_state"], 42);
    assert_eq!(doc["frames"][0]["sei"]["latitude_deg"], 0.0);
    assert_eq!(doc["frames"][0]["speed_kmh"], 36.0);
    let fields = doc["schema"]["fields"].as_array().unwrap();
    assert!(fields
        .iter()
        .any(|f| f["source"] == "measured" && f["unit"] == "unspecified by spec"));
    assert!(fields.iter().any(|f| {
        f["name"] == "speed_kmh"
            && f["source"] == "calculated"
            && f["formula"] == "vehicle_speed_mps * 3.6"
    }));
    assert!(fields.iter().any(|f| {
        f["name"] == "linear_acceleration_mps2_x"
            && f["note"] == "axis frame is unspecified by spec"
    }));
    let csv = to_csv(&[(
        "clip.mp4",
        Ok(ParseOutput::Clip(mp4::Clip { video, frames })),
    )]);
    assert!(csv.contains("source,unit,formula"));
    assert!(csv.contains("unspecified by spec"));
    assert!(csv.contains("vehicle_speed_mps * 3.6"));
    assert!(csv
        .lines()
        .any(|l| l.starts_with("clip.mp4,0,5,true,0.0,1.0,36.0,0.0,3,drive,1001")));
}

#[test]
fn container_variants_keep_the_same_values() {
    let nals = sample_nals();
    for (kind, after) in [
        (MdatKind::Large, false),
        (MdatKind::ToEof, false),
        (MdatKind::Normal, true),
    ] {
        let bytes = assemble(4, &nals, kind, after, false);
        let (_, frames) = as_clip(&bytes);
        expect_rich(frames[0].sei.as_ref().unwrap());
        assert_eq!(frames[0].t_s, Some(0.0));
        assert_eq!(frames[1].distance_m, 10.0);
    }
    let short = assemble(2, &nals, MdatKind::Normal, false, false);
    let (video, frames) = as_clip(&short);
    assert_eq!(video.nal_length_size, 2);
    expect_rich(frames[0].sei.as_ref().unwrap());
    expect_sparse(frames[1].sei.as_ref().unwrap());
}

#[test]
fn absent_fields_and_malformed_sei() {
    let only = proto::decode(&version_only()).unwrap();
    assert_eq!(only.version, 1);
    assert_eq!(only.gear_state, Gear::Park);
    assert_eq!(only.autopilot_state, AutopilotState::None);
    assert_eq!(only.vehicle_speed_mps, 0.0);
    assert!(!only.brake_applied);

    let bad = vec![0x06, 0x05, 0x00, 0x42, 0x69, 0xff, 0x80];
    let bytes = clip_of(&[sps(), bad, idr(), sei_nal(&version_only()), slice()]);
    let (_, frames) = as_clip(&bytes);
    assert!(frames[0].sei.is_none());
    assert_eq!(frames[1].sei.as_ref().unwrap().version, 1);
    assert_eq!(frames[1].sei.as_ref().unwrap().gear_state, Gear::Park);

    let none = clip_of(&[sps(), pps(), idr(), slice()]);
    match mp4::parse(&none).unwrap() {
        ParseOutput::NoSei {
            video,
            frames,
            explanation,
        } => {
            assert_eq!(explanation, NO_SEI_EXPLANATION);
            assert!(explanation.contains("2025.44.25"));
            assert!(explanation.contains("parked"));
            assert_eq!(video.frame_count, 2);
            assert!(frames.iter().all(|f| f.sei.is_none()));
            assert_eq!(frames[0].t_s, Some(0.0));
            assert_eq!(frames[1].t_s, Some(1.0));
        }
        ParseOutput::Clip(_) => panic!("expected no sei"),
    }
}

#[test]
fn hostile_inputs_do_not_panic_or_allocate_declared_sizes() {
    assert_eq!(mp4::parse(b"").unwrap_err(), ParseError::Truncated);
    assert_eq!(mp4::parse(b"nope").unwrap_err(), ParseError::Truncated);
    assert!(mp4::parse(b"free").is_err());
    let huge = [0xff, 0xff, 0xff, 0xff, b'm', b'd', b'a', b't'];
    assert_eq!(mp4::parse(&huge).unwrap_err(), ParseError::Truncated);
    let mut large = Vec::new();
    large.extend_from_slice(&1u32.to_be_bytes());
    large.extend_from_slice(b"mdat");
    large.extend_from_slice(&u64::MAX.to_be_bytes());
    large.extend_from_slice(&[0u8; 4]);
    assert_eq!(mp4::parse(&large).unwrap_err(), ParseError::Truncated);
    let mut undersized = Vec::new();
    undersized.extend_from_slice(&1u32.to_be_bytes());
    undersized.extend_from_slice(b"mdat");
    undersized.extend_from_slice(&8u64.to_be_bytes());
    assert_eq!(mp4::parse(&undersized).unwrap_err(), ParseError::BadBoxSize);

    let mut boxes = Vec::new();
    for _ in 0..10_001 {
        boxes.extend(be_box(b"free", &[]));
    }
    assert_eq!(mp4::parse(&boxes).unwrap_err(), ParseError::TooManyBoxes);

    let lie = assemble(4, &[idr()], MdatKind::Normal, false, true);
    match mp4::parse(&lie).unwrap() {
        ParseOutput::NoSei { video, frames, .. } => {
            assert!(video.truncated);
            assert_eq!(frames[0].t_s, Some(0.0));
            assert_eq!(frames[0].dt_s, Some(1.0));
        }
        ParseOutput::Clip(_) => panic!("idr without sei"),
    }

    let mut junk = clip_of(&[idr()]);
    junk.truncate(12);
    assert!(mp4::parse(&junk).is_err());

    let mut nal = vec![0x00, 0x00, 0x00, 0x04];
    nal.extend_from_slice(&huge);
    let wrapped = {
        let moov = moov_with(stts(1, 1000), 4, 1000, 1000);
        let mut file = ftyp();
        file.extend(moov);
        file.extend(be_box(b"mdat", &nal));
        file
    };
    let parsed = mp4::parse(&wrapped).unwrap();
    assert!(parsed.video().truncated);
    assert!(parsed.frames().is_empty());

    let mut state = 0x1234_5678u32;
    for _ in 0..200 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = (state % 80) as usize;
        let mut buf = vec![0u8; n];
        for b in &mut buf {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *b = (state >> 16) as u8;
        }
        let _ = mp4::parse(&buf);
    }
}

#[test]
fn column_catalogue_is_only_measured_or_calculated() {
    assert!(COLUMNS
        .iter()
        .all(|c| c.source == "measured" || c.source == "calculated"));
    assert!(COLUMNS
        .iter()
        .any(|c| c.name == "steering_wheel_angle" && c.note.contains("sign convention")));
    assert!(COLUMNS
        .iter()
        .any(|c| c.name == "t_s" && c.source == "calculated"));
}

#[test]
fn cli_exports_json_and_csv_from_a_temp_file() {
    struct Tmp(std::path::PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("contactor-dashcam-{}", std::process::id()));
    let _tmp = Tmp(dir.clone());
    std::fs::create_dir_all(&dir).unwrap();
    let mp4 = dir.join("synthetic.mp4");
    std::fs::write(&mp4, clip_of(&sample_nals())).unwrap();
    let json_path = dir.join("out.json");
    let code = crate::run_cli(&[
        mp4.display().to_string(),
        "--format".into(),
        "json".into(),
        "--out".into(),
        json_path.display().to_string(),
    ]);
    assert_eq!(code, 0);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(doc["clips"][0]["result"], "clip");
    assert_eq!(
        doc["clips"][0]["frames"][0]["sei"]["vehicle_speed_mps"],
        10.0
    );
    assert!(doc["clips"][0]["file"]
        .as_str()
        .unwrap()
        .ends_with("synthetic.mp4"));

    let csv_path = dir.join("out.csv");
    let code = crate::run_cli(&[
        mp4.display().to_string(),
        "--format=csv".into(),
        "--out".into(),
        csv_path.display().to_string(),
    ]);
    assert_eq!(code, 0);
    let csv = std::fs::read_to_string(&csv_path).unwrap();
    assert!(csv.contains("vehicle_speed_mps * 3.6"));
    assert!(csv.contains(",drive,"));

    let bare = dir.join("nosei.mp4");
    std::fs::write(&bare, clip_of(&[idr()])).unwrap();
    let nosei = dir.join("nosei.json");
    let code = crate::run_cli(&[
        bare.display().to_string(),
        "--out".into(),
        nosei.display().to_string(),
    ]);
    assert_eq!(code, 0);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&nosei).unwrap()).unwrap();
    assert_eq!(doc["clips"][0]["result"], "no_sei_metadata");
    assert!(doc["clips"][0]["explanation"]
        .as_str()
        .unwrap()
        .contains("HW3"));

    assert_eq!(crate::run_cli(&[]), 2);
    assert_eq!(
        crate::run_cli(&["--format".into(), "yaml".into(), mp4.display().to_string()]),
        2
    );
    let missing = dir.join("missing.mp4");
    let err_out = dir.join("err.json");
    assert_eq!(
        crate::run_cli(&[
            missing.display().to_string(),
            "--out".into(),
            err_out.display().to_string()
        ]),
        1
    );
}
