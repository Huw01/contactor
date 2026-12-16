use crate::error::{ParseError, NO_SEI_EXPLANATION};
use crate::sei;

const MAX_ATOMS: usize = 10_000;
const MAX_STTS_ENTRIES: usize = 8_192;
const MAX_FRAMES: usize = 50_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Gear {
    #[default]
    Park,
    Drive,
    Reverse,
    Neutral,
    Unknown(i32),
}

impl Gear {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => Gear::Park,
            1 => Gear::Drive,
            2 => Gear::Reverse,
            3 => Gear::Neutral,
            n => Gear::Unknown(n),
        }
    }

    pub fn as_i32(self) -> i32 {
        match self {
            Gear::Park => 0,
            Gear::Drive => 1,
            Gear::Reverse => 2,
            Gear::Neutral => 3,
            Gear::Unknown(n) => n,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AutopilotState {
    #[default]
    None,
    SelfDriving,
    Autosteer,
    Tacc,
    Unknown(i32),
}

impl AutopilotState {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => AutopilotState::None,
            1 => AutopilotState::SelfDriving,
            2 => AutopilotState::Autosteer,
            3 => AutopilotState::Tacc,
            n => AutopilotState::Unknown(n),
        }
    }

    pub fn as_i32(self) -> i32 {
        match self {
            AutopilotState::None => 0,
            AutopilotState::SelfDriving => 1,
            AutopilotState::Autosteer => 2,
            AutopilotState::Tacc => 3,
            AutopilotState::Unknown(n) => n,
        }
    }
}

/// One decoded `SeiMetadata` message. Absent proto3 fields are the zero value
/// of their type (`Park`, `None`, `0`, `false`). That is not distinguishable
/// from the car having reported the zero.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SeiMetadata {
    pub version: u32,
    pub gear_state: Gear,
    pub frame_seq_no: u64,
    pub vehicle_speed_mps: f32,
    pub accelerator_pedal_position: f32,
    pub steering_wheel_angle: f32,
    pub blinker_on_left: bool,
    pub blinker_on_right: bool,
    pub brake_applied: bool,
    pub autopilot_state: AutopilotState,
    pub latitude_deg: f64,
    pub longitude_deg: f64,
    pub heading_deg: f64,
    pub linear_acceleration_mps2_x: f64,
    pub linear_acceleration_mps2_y: f64,
    pub linear_acceleration_mps2_z: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DurationSource {
    /// `mdhd` duration divided by `mdhd` timescale.
    Mdhd,
    /// Sum of `stts` (`sample_count * sample_delta`) divided by `mdhd` timescale.
    Stts,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub timescale: Option<u32>,
    pub frame_count: u32,
    pub duration_s: Option<f64>,
    pub duration_source: Option<DurationSource>,
    pub nal_length_size: u8,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub index: u32,
    /// H.264 nal_unit_type. `5` is an IDR picture, `1` is a non-IDR slice.
    pub nal_type: u8,
    /// Presentation time in seconds. Sum of preceding `stts` deltas / timescale.
    pub t_s: Option<f64>,
    /// This frame's `stts` sample delta / timescale.
    pub dt_s: Option<f64>,
    /// `vehicle_speed_mps * 3.6` when this frame has SEI and the speed is finite.
    pub speed_kmh: Option<f64>,
    /// Integral of speed over preceding frames. See [`apply_distance`].
    pub distance_m: f64,
    pub sei: Option<SeiMetadata>,
}

impl Frame {
    pub fn idr(&self) -> bool {
        self.nal_type == 5
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub video: VideoInfo,
    pub frames: Vec<Frame>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParseOutput {
    Clip(Clip),
    NoSei {
        video: VideoInfo,
        frames: Vec<Frame>,
        explanation: &'static str,
    },
}

impl ParseOutput {
    pub fn video(&self) -> &VideoInfo {
        match self {
            ParseOutput::Clip(c) => &c.video,
            ParseOutput::NoSei { video, .. } => video,
        }
    }

    pub fn frames(&self) -> &[Frame] {
        match self {
            ParseOutput::Clip(c) => &c.frames,
            ParseOutput::NoSei { frames, .. } => frames,
        }
    }
}

struct Atom<'a> {
    typ: [u8; 4],
    payload: &'a [u8],
    span: usize,
}

fn next_atom(data: &[u8]) -> Result<Atom<'_>, ParseError> {
    if data.len() < 8 {
        return Err(ParseError::Truncated);
    }
    let size32 = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
    let typ = [data[4], data[5], data[6], data[7]];
    let (header, total) = if size32 == 1 {
        if data.len() < 16 {
            return Err(ParseError::Truncated);
        }
        let large = u64::from_be_bytes([
            data[8], data[9], data[10], data[11], data[12], data[13], data[14], data[15],
        ]);
        if large < 16 {
            return Err(ParseError::BadBoxSize);
        }
        (16usize, large)
    } else if size32 == 0 {
        (8usize, data.len() as u64)
    } else if size32 < 8 {
        return Err(ParseError::BadBoxSize);
    } else {
        (8usize, u64::from(size32))
    };
    let total = usize::try_from(total).map_err(|_| ParseError::BadBoxSize)?;
    if total < header || total > data.len() {
        return Err(ParseError::Truncated);
    }
    Ok(Atom {
        typ,
        payload: &data[header..total],
        span: total,
    })
}

fn atoms(mut data: &[u8]) -> Result<Vec<Atom<'_>>, ParseError> {
    let mut out = Vec::new();
    while !data.is_empty() {
        if out.len() >= MAX_ATOMS {
            return Err(ParseError::TooManyBoxes);
        }
        let atom = next_atom(data)?;
        let span = atom.span;
        out.push(atom);
        data = &data[span..];
    }
    Ok(out)
}

fn payload_of<'a>(list: &[Atom<'a>], typ: &[u8; 4]) -> Option<&'a [u8]> {
    list.iter().find(|a| a.typ == *typ).map(|a| a.payload)
}

#[derive(Clone, Debug, Default)]
struct Track {
    found_avc1: bool,
    width: Option<u32>,
    height: Option<u32>,
    timescale: Option<u32>,
    mdhd_duration: Option<u64>,
    stts: Vec<(u32, u32)>,
    nal_length_size: u8,
    stts_truncated: bool,
}

fn prefer(best: &mut Option<Track>, next: Track) {
    match best {
        Some(prev) if prev.found_avc1 => {}
        None => *best = Some(next),
        Some(_) if next.found_avc1 => *best = Some(next),
        Some(_) => {}
    }
}

fn read_mdhd(p: &[u8]) -> Option<(u32, u64)> {
    let version = *p.first()?;
    if version == 0 {
        if p.len() < 20 {
            return None;
        }
        let timescale = u32::from_be_bytes([p[12], p[13], p[14], p[15]]);
        let duration = u32::from_be_bytes([p[16], p[17], p[18], p[19]]);
        Some((timescale, u64::from(duration)))
    } else if version == 1 {
        if p.len() < 32 {
            return None;
        }
        let timescale = u32::from_be_bytes([p[20], p[21], p[22], p[23]]);
        let duration = u64::from_be_bytes([p[24], p[25], p[26], p[27], p[28], p[29], p[30], p[31]]);
        Some((timescale, duration))
    } else {
        None
    }
}

fn read_stts(p: &[u8]) -> (Vec<(u32, u32)>, bool) {
    if p.len() < 8 {
        return (Vec::new(), true);
    }
    let declared = u32::from_be_bytes([p[4], p[5], p[6], p[7]]) as usize;
    let available = (p.len() - 8) / 8;
    let n = declared.min(available).min(MAX_STTS_ENTRIES);
    let mut v = Vec::with_capacity(n);
    for i in 0..n {
        let o = 8 + i * 8;
        let count = u32::from_be_bytes([p[o], p[o + 1], p[o + 2], p[o + 3]]);
        let delta = u32::from_be_bytes([p[o + 4], p[o + 5], p[o + 6], p[o + 7]]);
        v.push((count, delta));
    }
    (v, declared > n)
}

fn nal_length_size(avc1: &[u8]) -> u8 {
    if avc1.len() < 78 {
        return 4;
    }
    let Ok(children) = atoms(&avc1[78..]) else {
        return 4;
    };
    for c in &children {
        if c.typ == *b"avcC" && c.payload.len() >= 5 {
            return (c.payload[4] & 0x03) + 1;
        }
    }
    4
}

fn read_stsd(stsd: &[u8], track: &mut Track) -> Result<(), ParseError> {
    if stsd.len() < 8 {
        return Ok(());
    }
    let entries = atoms(&stsd[8..])?;
    for e in &entries {
        if e.typ != *b"avc1" {
            continue;
        }
        track.found_avc1 = true;
        if e.payload.len() >= 28 {
            let w = u16::from_be_bytes([e.payload[24], e.payload[25]]);
            let h = u16::from_be_bytes([e.payload[26], e.payload[27]]);
            if w > 0 {
                track.width = Some(u32::from(w));
            }
            if h > 0 {
                track.height = Some(u32::from(h));
            }
        }
        track.nal_length_size = nal_length_size(e.payload);
        break;
    }
    Ok(())
}

fn read_trak(payload: &[u8]) -> Result<Track, ParseError> {
    let boxes = atoms(payload)?;
    let Some(mdia) = payload_of(&boxes, b"mdia") else {
        return Ok(Track::default());
    };
    let mdia_boxes = atoms(mdia)?;
    let mut track = Track {
        nal_length_size: 4,
        ..Track::default()
    };
    if let Some(mdhd) = payload_of(&mdia_boxes, b"mdhd") {
        if let Some((ts, dur)) = read_mdhd(mdhd) {
            track.timescale = Some(ts);
            track.mdhd_duration = Some(dur);
        }
    }
    if let Some(minf) = payload_of(&mdia_boxes, b"minf") {
        let minf_boxes = atoms(minf)?;
        if let Some(stbl) = payload_of(&minf_boxes, b"stbl") {
            let stbl_boxes = atoms(stbl)?;
            if let Some(stsd) = payload_of(&stbl_boxes, b"stsd") {
                read_stsd(stsd, &mut track)?;
            }
            if let Some(stts) = payload_of(&stbl_boxes, b"stts") {
                let (entries, trunc) = read_stts(stts);
                track.stts = entries;
                track.stts_truncated = trunc;
            }
        }
    }
    Ok(track)
}

fn read_moov(payload: &[u8]) -> Result<Track, ParseError> {
    let boxes = atoms(payload)?;
    let mut best = None;
    for b in &boxes {
        if b.typ == *b"trak" {
            prefer(&mut best, read_trak(b.payload)?);
        }
    }
    Ok(best.unwrap_or_default())
}

fn read_be(data: &[u8]) -> usize {
    let mut v = 0usize;
    for &b in data {
        v = (v << 8) | usize::from(b);
    }
    v
}

struct SttsCursor {
    entries: Vec<(u32, u32)>,
    entry: usize,
    left: u32,
}

impl SttsCursor {
    fn next_delta(&mut self) -> Option<u32> {
        loop {
            if self.left > 0 {
                self.left -= 1;
                let delta = self.entries[self.entry].1;
                if self.left == 0 {
                    self.entry += 1;
                }
                return Some(delta);
            }
            if self.entry >= self.entries.len() {
                return None;
            }
            self.left = self.entries[self.entry].0;
            if self.left == 0 {
                self.entry += 1;
            }
        }
    }
}

struct Clock {
    ticks: u64,
    dead: bool,
    cursor: SttsCursor,
    timescale: Option<u32>,
}

impl Clock {
    fn next(&mut self) -> (Option<f64>, Option<f64>) {
        let Some(ts) = self.timescale.filter(|t| *t > 0) else {
            return (None, None);
        };
        if self.dead {
            return (None, None);
        }
        let Some(d) = self.cursor.next_delta() else {
            return (None, None);
        };
        let t_s = self.ticks as f64 / f64::from(ts);
        let dt_s = f64::from(d) / f64::from(ts);
        match self.ticks.checked_add(u64::from(d)) {
            Some(n) => self.ticks = n,
            None => self.dead = true,
        }
        (Some(t_s), Some(dt_s))
    }
}

fn is_frame(nal_type: u8) -> bool {
    nal_type == 1 || nal_type == 5
}

fn walk_mdat(
    mdat: &[u8],
    length_size: usize,
    clock: &mut Clock,
    frames: &mut Vec<Frame>,
    pending: &mut Option<SeiMetadata>,
    saw_sei: &mut bool,
) -> Result<bool, ParseError> {
    let mut i = 0usize;
    let mut zero_run = 0u32;
    while i + length_size <= mdat.len() {
        let len = read_be(&mdat[i..i + length_size]);
        i += length_size;
        if len == 0 {
            zero_run += 1;
            if zero_run > 8 {
                return Ok(true);
            }
            continue;
        }
        zero_run = 0;
        if len > mdat.len() - i {
            return Ok(true);
        }
        let nal = &mdat[i..i + len];
        i += len;
        let Some(&header) = nal.first() else {
            continue;
        };
        let nal_type = header & 0x1f;
        if nal_type == 6 {
            if let Some(meta) = sei::sei_from_nal(nal) {
                *pending = Some(meta);
                *saw_sei = true;
            }
        } else if is_frame(nal_type) {
            if frames.len() >= MAX_FRAMES {
                return Err(ParseError::TooManyFrames);
            }
            let (t_s, dt_s) = clock.next();
            let sei = pending.take();
            let speed_kmh = sei.as_ref().and_then(|m| {
                let v = f64::from(m.vehicle_speed_mps);
                v.is_finite().then_some(v * 3.6)
            });
            frames.push(Frame {
                index: frames.len() as u32,
                nal_type,
                t_s,
                dt_s,
                speed_kmh,
                distance_m: 0.0,
                sei,
            });
        }
    }
    Ok(i < mdat.len())
}

/// `distance_m` at frame i is the sum, over preceding frames that have a finite
/// speed and a finite `dt_s`, of `vehicle_speed_mps * dt_s`. A frame with no
/// SEI contributes 0. A non-finite speed does not advance the integral.
fn apply_distance(frames: &mut [Frame]) {
    let mut dist = 0.0f64;
    for frame in frames {
        frame.distance_m = dist;
        let Some(dt) = frame.dt_s.filter(|d| d.is_finite()) else {
            continue;
        };
        let Some(speed) = frame.sei.as_ref().map(|m| f64::from(m.vehicle_speed_mps)) else {
            continue;
        };
        if speed.is_finite() {
            dist += speed * dt;
        }
    }
}

fn stts_ticks(entries: &[(u32, u32)]) -> Option<u64> {
    let mut t = 0u64;
    for &(count, delta) in entries {
        let step = u64::from(count).checked_mul(u64::from(delta))?;
        t = t.checked_add(step)?;
    }
    Some(t)
}

fn duration_of(track: &Track) -> (Option<f64>, Option<DurationSource>) {
    let Some(ts) = track.timescale.filter(|t| *t > 0) else {
        return (None, None);
    };
    if let Some(d) = track.mdhd_duration.filter(|d| *d > 0) {
        return (Some(d as f64 / f64::from(ts)), Some(DurationSource::Mdhd));
    }
    match stts_ticks(&track.stts) {
        Some(ticks) if ticks > 0 => (
            Some(ticks as f64 / f64::from(ts)),
            Some(DurationSource::Stts),
        ),
        _ => (None, None),
    }
}

/// Parse one MP4. SEI that does not match the Tesla user-data framing, or whose
/// protobuf does not decode, is skipped. A clip whose container parses and that
/// contains no decodable SEI is [`ParseOutput::NoSei`], not an error.
pub fn parse(bytes: &[u8]) -> Result<ParseOutput, ParseError> {
    if bytes.is_empty() {
        return Err(ParseError::Truncated);
    }
    let top = atoms(bytes)?;
    let mut mdats: Vec<&[u8]> = Vec::new();
    let mut track: Option<Track> = None;
    for atom in &top {
        if atom.typ == *b"mdat" {
            mdats.push(atom.payload);
        } else if atom.typ == *b"moov" {
            prefer(&mut track, read_moov(atom.payload)?);
        }
    }
    if mdats.is_empty() {
        return Err(ParseError::NoMdat);
    }
    let track = track.unwrap_or(Track {
        nal_length_size: 4,
        ..Track::default()
    });
    let length_size = usize::from(match track.nal_length_size {
        1..=4 => track.nal_length_size,
        _ => 4,
    });
    let (duration_s, duration_source) = duration_of(&track);
    let mut clock = Clock {
        ticks: 0,
        dead: false,
        cursor: SttsCursor {
            entries: track.stts,
            entry: 0,
            left: 0,
        },
        timescale: track.timescale,
    };
    let mut frames = Vec::new();
    let mut pending = None;
    let mut saw_sei = false;
    let mut truncated = track.stts_truncated;
    for mdat in &mdats {
        if walk_mdat(
            mdat,
            length_size,
            &mut clock,
            &mut frames,
            &mut pending,
            &mut saw_sei,
        )? {
            truncated = true;
        }
    }
    apply_distance(&mut frames);
    let video = VideoInfo {
        width: track.width,
        height: track.height,
        timescale: track.timescale,
        frame_count: frames.len() as u32,
        duration_s,
        duration_source,
        nal_length_size: length_size as u8,
        truncated,
    };
    if saw_sei {
        Ok(ParseOutput::Clip(Clip { video, frames }))
    } else {
        Ok(ParseOutput::NoSei {
            video,
            frames,
            explanation: NO_SEI_EXPLANATION,
        })
    }
}
