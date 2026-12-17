use crate::canonical_json::float_repr;
use serde_json::Value;
use std::cell::RefCell;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use time::format_description::well_known::Rfc3339;
use time::format_description::parse as fd;
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset, Weekday};

pub use crate::engine::MI;
pub const HV_FLOOR_V: f64 = 330.0;

#[derive(Debug)]
pub struct DashError {
    pub kind: &'static str,
    pub msg: String,
}

impl DashError {
    pub fn new(kind: &'static str, msg: impl Into<String>) -> Self {
        DashError { kind, msg: msg.into() }
    }
}

impl From<rusqlite::Error> for DashError {
    fn from(e: rusqlite::Error) -> Self {
        DashError::new("DatabaseError", e.to_string())
    }
}

impl From<serde_json::Error> for DashError {
    fn from(e: serde_json::Error) -> Self {
        DashError::new("JSONDecodeError", e.to_string())
    }
}

impl From<std::io::Error> for DashError {
    fn from(e: std::io::Error) -> Self {
        DashError::new("OSError", e.to_string())
    }
}

pub type DR<T> = Result<T, DashError>;

pub fn rnd_opt(x: Option<f64>, n: usize) -> Option<f64> {
    x.map(|v| crate::domain::round_ties_even(v, n))
}

pub fn fsum<I: IntoIterator<Item = f64>>(it: I) -> f64 {
    let (mut total, mut comp) = (0.0_f64, 0.0_f64);
    for x in it {
        let t = total + x;
        comp += if total.abs() >= x.abs() { (total - t) + x } else { (x - t) + total };
        total = t;
    }
    if comp != 0.0 && comp.is_finite() { total + comp } else { total }
}

pub fn mean(xs: &[f64]) -> Option<f64> {
    if xs.is_empty() { None } else { Some(fsum(xs.iter().copied()) / xs.len() as f64) }
}

pub fn first_min_by<T, F: Fn(&T) -> f64>(xs: &[T], key: F) -> Option<&T> {
    let mut best: Option<(&T, f64)> = None;
    for x in xs {
        let k = key(x);
        if best.is_none_or(|(_, b)| k < b) {
            best = Some((x, k));
        }
    }
    best.map(|(x, _)| x)
}

pub fn first_max(xs: &[f64]) -> Option<(usize, f64)> {
    let mut best: Option<(usize, f64)> = None;
    for (i, &x) in xs.iter().enumerate() {
        if best.is_none_or(|(_, b)| x > b) {
            best = Some((i, x));
        }
    }
    best
}

pub fn stride<T: Clone>(xs: &[T], step: usize) -> Vec<T> {
    xs.iter().step_by(step.max(1)).cloned().collect()
}

pub fn on_num(v: Option<f64>) -> bool {
    v.is_some_and(|x| x != 0.0)
}

pub fn txt_off(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    let l = t.to_ascii_lowercase();
    matches!(l.as_str(), "off" | "false" | "0" | "none" | "unknown") || l.ends_with("stateoff") || l.contains("unknown")
}

pub fn on_txt(v: Option<&str>) -> bool {
    v.is_some_and(|s| !txt_off(s))
}

pub fn py_str(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        Value::Number(n) => match (n.as_i64(), n.as_u64()) {
            (Some(i), _) => i.to_string(),
            (_, Some(u)) => u.to_string(),
            _ => float_repr(n.as_f64().unwrap_or(f64::NAN)),
        },
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

pub fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

pub fn json_truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x.is_finite() && x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Ser<T> {
    pub t: Vec<i64>,
    pub v: Vec<T>,
}

impl<T> Ser<T> {
    pub fn idx(&self, t: i64) -> Option<usize> {
        self.t.partition_point(|&x| x <= t).checked_sub(1)
    }

    pub fn at(&self, t: i64, max_age: Option<i64>) -> Option<&T> {
        let i = self.idx(t)?;
        if max_age.is_some_and(|m| t - self.t[i] > m) {
            return None;
        }
        Some(&self.v[i])
    }

    pub fn get(&self, t: i64) -> Option<&T> {
        self.at(t, None)
    }

    pub fn span(&self, a: i64, b: i64) -> std::ops::Range<usize> {
        let i = self.t.partition_point(|&x| x < a);
        let j = self.t.partition_point(|&x| x <= b);
        i..j.max(i)
    }

    pub fn between(&self, a: i64, b: i64) -> &[T] {
        &self.v[self.span(a, b)]
    }

    pub fn rows(&self, a: i64, b: i64) -> Vec<(i64, &T)> {
        self.span(a, b).map(|k| (self.t[k], &self.v[k])).collect()
    }

    pub fn len(&self) -> usize {
        self.t.len()
    }

    pub fn is_empty(&self) -> bool {
        self.t.is_empty()
    }
}

impl Ser<f64> {
    pub fn f(&self, t: i64, max_age: Option<i64>) -> Option<f64> {
        self.at(t, max_age).copied()
    }
}

impl Ser<String> {
    pub fn s(&self, t: i64, max_age: Option<i64>) -> Option<&str> {
        self.at(t, max_age).map(String::as_str)
    }
}

pub fn within_m(a: (f64, f64), b: (f64, f64), r: f64) -> bool {
    let far = a.0.abs() <= 90.0 && b.0.abs() <= 90.0 && (a.0 - b.0).abs() > r / 111_000.0 + 0.001;
    !far && haversine_m(a, b) < r
}

pub fn haversine_m(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (p1, p2) = (a.0.to_radians(), b.0.to_radians());
    let dl = (b.1 - a.1).to_radians();
    let dp = p2 - p1;
    let h = (dp / 2.0).sin().powf(2.0) + p1.cos() * p2.cos() * (dl / 2.0).sin().powf(2.0);
    6371000.0 * 2.0 * h.sqrt().asin()
}

pub fn bearing_deg(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (p1, p2, dl) = (a.0.to_radians(), b.0.to_radians(), (b.1 - a.1).to_radians());
    let y = dl.sin() * p2.cos();
    let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
    (y.atan2(x).to_degrees() + 360.0) % 360.0
}

pub fn band_of(v: Option<f64>) -> &'static str {
    match v {
        None => "unknown",
        Some(x) if crate::domain::PackVoltageReading::classify(x).contactors_open() => "collapsed",
        Some(x) if x < HV_FLOOR_V => "ramping",
        Some(_) => "nominal",
    }
}

pub fn sha1_hex(data: &[u8]) -> String {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bits = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (slot, x) in h.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(x);
        }
    }
    h.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:08x}");
        s
    })
}

pub fn now_ts() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn utc(ts: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(ts).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

fn nth_sunday(year: i32, month: Month, n: u8) -> Date {
    let first = Date::from_calendar_date(year, month, 1).unwrap_or(Date::MIN);
    let lead = (7 + 6 - first.weekday().number_days_from_sunday() as i64 + 1) % 7;
    first + Duration::days(lead + 7 * (n as i64 - 1))
}

fn last_sunday(year: i32, month: Month) -> Date {
    let (dy, next) = match month {
        Month::December => (1, Month::January),
        other => (0, Month::try_from(other as u8 + 1).unwrap_or(Month::January)),
    };
    let first_next = Date::from_calendar_date(year + dy, next, 1).unwrap_or(Date::MAX);
    let last = first_next - Duration::days(1);
    last - Duration::days(last.weekday().number_days_from_sunday() as i64)
}

fn na_window(year: i32, std_off: i32) -> (i64, i64) {
    let start = PrimitiveDateTime::new(nth_sunday(year, Month::March, 2), Time::from_hms(2, 0, 0).unwrap_or(Time::MIDNIGHT));
    let end = PrimitiveDateTime::new(nth_sunday(year, Month::November, 1), Time::from_hms(1, 0, 0).unwrap_or(Time::MIDNIGHT));
    (start.assume_utc().unix_timestamp() - i64::from(std_off), end.assume_utc().unix_timestamp() - i64::from(std_off))
}

fn eu_window(year: i32) -> (i64, i64) {
    let start = PrimitiveDateTime::new(last_sunday(year, Month::March), Time::from_hms(1, 0, 0).unwrap_or(Time::MIDNIGHT));
    let end = PrimitiveDateTime::new(last_sunday(year, Month::October), Time::from_hms(1, 0, 0).unwrap_or(Time::MIDNIGHT));
    (start.assume_utc().unix_timestamp(), end.assume_utc().unix_timestamp())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DstRule {
    NorthAmerica,
    Europe,
    None,
    Posix,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PosixWhen {
    month: u8,
    week: u8,
    wday: u8,
    secs: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PosixRule {
    dst_offset_secs: i32,
    start: PosixWhen,
    end: PosixWhen,
}

impl PosixRule {
    fn covers(&self, std_off: i32, ts: i64) -> bool {
        let year = utc(ts).year();
        let start = when_utc(year, &self.start, std_off);
        let end = when_utc(year, &self.end, self.dst_offset_secs);
        if start <= end { start <= ts && ts < end } else { ts < end || ts >= start }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CivilZone {
    pub name: String,
    pub std_offset_secs: i32,
    pub dst: DstRule,
    rule: Option<PosixRule>,
}

thread_local! {
    static PINNED: RefCell<Option<CivilZone>> = const { RefCell::new(None) };
}

static HOST: OnceLock<CivilZone> = OnceLock::new();
static INSTALLED: Mutex<Option<CivilZone>> = Mutex::new(None);

pub struct ZonePin {
    prev: Option<CivilZone>,
}

impl Drop for ZonePin {
    fn drop(&mut self) {
        let prev = self.prev.take();
        PINNED.with(|p| *p.borrow_mut() = prev);
    }
}

pub fn pin_zone(zone: CivilZone) -> ZonePin {
    ZonePin { prev: PINNED.with(|p| p.borrow_mut().replace(zone)) }
}

fn installed_slot() -> std::sync::MutexGuard<'static, Option<CivilZone>> {
    INSTALLED.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn install_zone(zone: CivilZone) {
    *installed_slot() = Some(zone.clone());
    PINNED.with(|p| *p.borrow_mut() = Some(zone));
}

fn active_zone() -> CivilZone {
    if let Some(z) = PINNED.with(|p| p.borrow().clone()) {
        return z;
    }
    if let Some(z) = installed_slot().as_ref().cloned() {
        return z;
    }
    HOST.get_or_init(CivilZone::host).clone()
}

pub fn civil_zone_name() -> String {
    active_zone().name
}

impl CivilZone {
    fn bare(name: &str, std_offset_secs: i32, dst: DstRule) -> Self {
        CivilZone { name: name.into(), std_offset_secs, dst, rule: None }
    }

    pub fn utc() -> Self {
        Self::bare("UTC", 0, DstRule::None)
    }

    pub fn toronto() -> Self {
        Self::bare("America/Toronto", -5 * 3600, DstRule::NorthAmerica)
    }

    pub fn host() -> Self {
        system_host_zone()
    }

    pub fn parse(spec: &str) -> Result<Self, String> {
        let spec = spec.trim();
        if spec == "America/Toronto" {
            return Ok(Self::toronto());
        }
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        if parts.len() != 3 {
            return Err(format!("time zone must be an IANA name or name,±HH:MM,north_america|europe|none (got {spec:?})"));
        }
        let name = parts[0];
        if !iana_ok(name) {
            return Err(format!("time zone name must be an IANA token (got {name:?})"));
        }
        let dst = match parts[2] {
            "north_america" => DstRule::NorthAmerica,
            "europe" => DstRule::Europe,
            "none" => DstRule::None,
            other => return Err(format!("dst rule must be north_america, europe, or none (got {other:?})")),
        };
        Ok(Self::bare(name, parse_offset(parts[1])?, dst))
    }

    fn daylight_offset_secs(&self) -> i32 {
        if let Some(rule) = &self.rule {
            return rule.dst_offset_secs;
        }
        match self.dst {
            DstRule::None | DstRule::Posix => self.std_offset_secs,
            DstRule::NorthAmerica | DstRule::Europe => self.std_offset_secs + 3600,
        }
    }

    pub fn offset_secs(&self, ts: i64) -> i32 {
        if let Some(rule) = &self.rule {
            return if rule.covers(self.std_offset_secs, ts) { rule.dst_offset_secs } else { self.std_offset_secs };
        }
        let year = utc(ts).year();
        let inside = match self.dst {
            DstRule::None | DstRule::Posix => false,
            DstRule::NorthAmerica => {
                let (a, b) = na_window(year, self.std_offset_secs);
                a <= ts && ts < b
            }
            DstRule::Europe => {
                let (a, b) = eu_window(year);
                a <= ts && ts < b
            }
        };
        if inside { self.std_offset_secs + 3600 } else { self.std_offset_secs }
    }

    pub fn local(&self, ts: i64) -> OffsetDateTime {
        utc(ts).to_offset(UtcOffset::from_whole_seconds(self.offset_secs(ts)).unwrap_or(UtcOffset::UTC))
    }

    pub fn from_local(&self, wall: PrimitiveDateTime) -> i64 {
        let naive = wall.assume_utc().unix_timestamp();
        let dst_off = self.daylight_offset_secs();
        let dst_ts = naive - i64::from(dst_off);
        if self.offset_secs(dst_ts) == dst_off { dst_ts } else { naive - i64::from(self.std_offset_secs) }
    }

    pub fn iso_local(&self, ts: i64) -> String {
        let d = self.local(ts);
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
            d.year(),
            d.month() as u8,
            d.day(),
            d.hour(),
            d.minute(),
            d.second(),
            offset_str(d.offset().whole_seconds())
        )
    }

    pub fn local_date(&self, ts: i64) -> Date {
        self.local(ts).date()
    }

    pub fn parse_iso_ts(&self, s: &str) -> Option<i64> {
        let s = s.trim();
        if let Ok(d) = OffsetDateTime::parse(s, &Rfc3339) {
            return Some(d.unix_timestamp());
        }
        let with_offset = fd("[year]-[month]-[day]T[hour]:[minute][optional [:[second]]][optional [.[subsecond]]][offset_hour sign:mandatory]:[offset_minute]").ok()?;
        if let Ok(d) = OffsetDateTime::parse(&s.replacen(' ', "T", 1), &with_offset) {
            return Some(d.unix_timestamp());
        }
        let naive = fd("[year]-[month]-[day]T[hour]:[minute][optional [:[second]]][optional [.[subsecond]]]").ok()?;
        if let Ok(d) = PrimitiveDateTime::parse(&s.replacen(' ', "T", 1), &naive) {
            return Some(self.from_local(d));
        }
        let date_only = fd("[year]-[month]-[day]").ok()?;
        Date::parse(s, &date_only).ok().map(|d| self.from_local(PrimitiveDateTime::new(d, Time::MIDNIGHT)))
    }
}

fn iana_ok(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.contains('/') && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
}

fn parse_offset(s: &str) -> Result<i32, String> {
    let (sign, rest) = if let Some(r) = s.strip_prefix('+') {
        (1i32, r)
    } else if let Some(r) = s.strip_prefix('-') {
        (-1, r)
    } else {
        return Err(format!("standard offset must look like ±HH:MM (got {s:?})"));
    };
    let (hs, ms) = if let Some((h, m)) = rest.split_once(':') {
        (h, m)
    } else if rest.len() == 4 && rest.chars().all(|c| c.is_ascii_digit()) {
        (&rest[..2], &rest[2..])
    } else if (rest.len() == 1 || rest.len() == 2) && rest.chars().all(|c| c.is_ascii_digit()) {
        (rest, "00")
    } else {
        return Err(format!("standard offset must look like ±HH:MM (got {s:?})"));
    };
    let h: i32 = hs.parse().map_err(|_| format!("standard offset must look like ±HH:MM (got {s:?})"))?;
    let m: i32 = ms.parse().map_err(|_| format!("standard offset must look like ±HH:MM (got {s:?})"))?;
    if !(0..=18).contains(&h) || !(0..60).contains(&m) || (h == 18 && m != 0) {
        return Err(format!("standard offset must be within ±18:00 (got {s:?})"));
    }
    Ok(sign * (h * 3600 + m * 60))
}

fn nth_wday(year: i32, month: Month, week: u8, wday: u8) -> Date {
    let first = Date::from_calendar_date(year, month, 1).unwrap_or(Date::MIN);
    let lead = (i64::from(wday) + 7 - i64::from(first.weekday().number_days_from_sunday())) % 7;
    let mut date = first + Duration::days(lead + 7 * (i64::from(week) - 1));
    if date.month() != month {
        date -= Duration::days(7);
    }
    date
}

fn when_utc(year: i32, when: &PosixWhen, offset_before: i32) -> i64 {
    let month = Month::try_from(when.month).unwrap_or(Month::January);
    let midnight = PrimitiveDateTime::new(nth_wday(year, month, when.week, when.wday), Time::MIDNIGHT).assume_utc().unix_timestamp();
    midnight + i64::from(when.secs) - i64::from(offset_before)
}

struct Px<'a> {
    s: &'a str,
}

impl<'a> Px<'a> {
    fn eat(&mut self, c: char) -> bool {
        if let Some(rest) = self.s.strip_prefix(c) {
            self.s = rest;
            true
        } else {
            false
        }
    }

    fn digits(&mut self, max: usize) -> Option<i32> {
        let n = self.s.chars().take_while(|c| c.is_ascii_digit()).count();
        if n == 0 || n > max {
            return None;
        }
        let v = self.s[..n].parse().ok()?;
        self.s = &self.s[n..];
        Some(v)
    }

    fn name(&mut self) -> Option<&'a str> {
        if let Some(rest) = self.s.strip_prefix('<') {
            let end = rest.find('>')?;
            if end == 0 {
                return None;
            }
            let name = &rest[..end];
            self.s = &rest[end + 1..];
            return Some(name);
        }
        let n = self.s.find(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | ','))?;
        if n < 3 {
            return None;
        }
        let name = &self.s[..n];
        self.s = &self.s[n..];
        Some(name)
    }

    fn has_hms(&self) -> bool {
        let s = self.s.strip_prefix('+').or_else(|| self.s.strip_prefix('-')).unwrap_or(self.s);
        s.chars().next().is_some_and(|c| c.is_ascii_digit())
    }

    fn hms_secs(&mut self) -> Option<i32> {
        let neg = self.eat('-');
        if !neg {
            self.eat('+');
        }
        let h = self.digits(3)?;
        if h > 167 {
            return None;
        }
        let mut secs = h * 3600;
        if self.eat(':') {
            let m = self.digits(2)?;
            if m > 59 {
                return None;
            }
            secs += m * 60;
            if self.eat(':') {
                let s = self.digits(2)?;
                if s > 59 {
                    return None;
                }
                secs += s;
            }
        }
        Some(if neg { -secs } else { secs })
    }

    fn trans(&mut self) -> Option<PosixWhen> {
        if !self.eat('M') {
            return None;
        }
        let month = self.digits(2)?;
        if !self.eat('.') {
            return None;
        }
        let week = self.digits(1)?;
        if !self.eat('.') {
            return None;
        }
        let wday = self.digits(1)?;
        let secs = if self.eat('/') { self.hms_secs()? } else { 2 * 3600 };
        if !(1..=12).contains(&month) || !(1..=5).contains(&week) || !(0..=6).contains(&wday) {
            return None;
        }
        Some(PosixWhen { month: month as u8, week: week as u8, wday: wday as u8, secs })
    }
}

fn parse_posix(text: &str) -> Option<(i32, Option<PosixRule>)> {
    let mut p = Px { s: text.trim() };
    let _std_name = p.name()?;
    let std_off = -p.hms_secs()?;
    if p.s.is_empty() {
        return Some((std_off, None));
    }
    let _dst_name = p.name()?;
    let dst_off = if p.has_hms() { -p.hms_secs()? } else { std_off + 3600 };
    if !p.eat(',') {
        return None;
    }
    let start = p.trans()?;
    if !p.eat(',') {
        return None;
    }
    let end = p.trans()?;
    if !p.s.is_empty() {
        return None;
    }
    Some((std_off, Some(PosixRule { dst_offset_secs: dst_off, start, end })))
}

fn fits_na(std_off: i32, rule: &PosixRule) -> bool {
    rule.dst_offset_secs == std_off + 3600
        && rule.start.month == 3
        && rule.start.week == 2
        && rule.start.wday == 0
        && rule.start.secs == 7200
        && rule.end.month == 11
        && rule.end.week == 1
        && rule.end.wday == 0
        && rule.end.secs == 7200
}

fn fits_eu(std_off: i32, rule: &PosixRule) -> bool {
    rule.dst_offset_secs == std_off + 3600
        && rule.start.month == 3
        && rule.start.week == 5
        && rule.start.wday == 0
        && rule.start.secs == 3600 + std_off
        && rule.end.month == 10
        && rule.end.week == 5
        && rule.end.wday == 0
        && rule.end.secs == 3600 + rule.dst_offset_secs
}

fn zone_from_posix_text(name: &str, posix: &str) -> Option<CivilZone> {
    let (std_off, rule) = parse_posix(posix)?;
    match rule {
        None => Some(CivilZone::bare(name, std_off, DstRule::None)),
        Some(r) if fits_na(std_off, &r) => Some(CivilZone::bare(name, std_off, DstRule::NorthAmerica)),
        Some(r) if fits_eu(std_off, &r) => Some(CivilZone::bare(name, std_off, DstRule::Europe)),
        Some(r) => Some(CivilZone { name: name.into(), std_offset_secs: std_off, dst: DstRule::Posix, rule: Some(r) }),
    }
}

fn tzif_posix(bytes: &[u8]) -> Option<&str> {
    let line = bytes.rsplit(|b| *b == b'\n').find(|part| !part.is_empty())?;
    let text = std::str::from_utf8(line).ok()?;
    if text.starts_with("TZif") { None } else { Some(text) }
}

fn is_utc_name(name: &str) -> bool {
    matches!(name, "UTC" | "GMT" | "GMT0" | "Etc/UTC" | "Etc/GMT" | "Etc/GMT0")
}

fn safe_zone_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.contains("..")
        && !name.starts_with('/')
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
}

fn zoneinfo_name(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    let mut rest = text.rsplit_once("zoneinfo/")?.1;
    if let Some(r) = rest.strip_prefix("posix/") {
        rest = r;
    }
    if let Some(r) = rest.strip_prefix("right/") {
        rest = r;
    }
    if !safe_zone_name(rest) {
        return None;
    }
    Some(rest.to_string())
}

fn zone_from_iana(name: &str, read: &impl Fn(&Path) -> Option<Vec<u8>>) -> Option<CivilZone> {
    if !safe_zone_name(name) {
        return None;
    }
    if name == "America/Toronto" {
        return Some(CivilZone::toronto());
    }
    if is_utc_name(name) {
        return Some(CivilZone::bare(name, 0, DstRule::None));
    }
    let bytes = read(&Path::new("/usr/share/zoneinfo").join(name))?;
    zone_from_posix_text(name, tzif_posix(&bytes)?)
}

fn zone_from_path(path: &Path, read: &impl Fn(&Path) -> Option<Vec<u8>>) -> Option<CivilZone> {
    let name = zoneinfo_name(path)?;
    if name == "America/Toronto" {
        return Some(CivilZone::toronto());
    }
    if is_utc_name(&name) {
        return Some(CivilZone::bare(&name, 0, DstRule::None));
    }
    let bytes = read(path).or_else(|| read(&Path::new("/usr/share/zoneinfo").join(&name)))?;
    zone_from_posix_text(&name, tzif_posix(&bytes)?)
}

fn zone_from_tz_value(spec: &str, read: &impl Fn(&Path) -> Option<Vec<u8>>) -> Option<CivilZone> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Some(CivilZone::utc());
    }
    if let Some(rest) = spec.strip_prefix(':') {
        let rest = rest.trim();
        if rest.starts_with('/') {
            return zone_from_path(Path::new(rest), read);
        }
        return zone_from_iana(rest, read);
    }
    if safe_zone_name(spec) && (spec.contains('/') || is_utc_name(spec)) {
        return zone_from_iana(spec, read);
    }
    zone_from_posix_text(spec, spec)
}

fn host_zone(tz_env: Option<&str>, localtime: Option<&Path>, read: &impl Fn(&Path) -> Option<Vec<u8>>) -> CivilZone {
    if let Some(spec) = tz_env {
        return zone_from_tz_value(spec, read).unwrap_or_else(CivilZone::utc);
    }
    if let Some(path) = localtime {
        return zone_from_path(path, read).unwrap_or_else(CivilZone::utc);
    }
    CivilZone::utc()
}

fn system_host_zone() -> CivilZone {
    let tz = std::env::var("TZ").ok();
    let link = std::fs::read_link("/etc/localtime").ok().map(|p| if p.is_absolute() { p } else { PathBuf::from("/etc").join(p) });
    host_zone(tz.as_deref(), link.as_deref(), &|p| std::fs::read(p).ok())
}

pub fn local(ts: i64) -> OffsetDateTime {
    active_zone().local(ts)
}

pub fn from_local(wall: PrimitiveDateTime) -> i64 {
    active_zone().from_local(wall)
}

fn offset_str(secs: i32) -> String {
    let sign = if secs < 0 { '-' } else { '+' };
    let a = secs.abs();
    format!("{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60)
}

pub fn iso_local(ts: i64) -> String {
    active_zone().iso_local(ts)
}

pub fn local_date(ts: i64) -> Date {
    active_zone().local_date(ts)
}

pub fn is_weekday(d: Weekday) -> bool {
    d.number_days_from_monday() < 5
}

pub fn parse_iso_ts(s: &str) -> Option<i64> {
    active_zone().parse_iso_ts(s)
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{iso, round_ties_even};
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn on_txt_treats_stateoff_and_unknown_as_off() {
        assert!(!on_txt(Some("HvacPowerStateOff")));
        assert!(on_txt(Some("HvacPowerStateOn")));
        assert!(on_txt(Some("HvacPowerStatePrecondition")));
        assert!(!on_txt(Some("DefrostModeStateOff")));
        assert!(!on_txt(Some("Off")));
        assert!(!on_txt(Some("off")));
        assert!(!on_txt(Some("HvacPowerStateUnknown")));
        assert!(!on_txt(Some("Unknown")));
        assert!(!on_txt(Some("")));
        assert!(!on_txt(None));
        assert!(on_txt(Some("DefrostModeStateMax")));
        assert!(on_txt(Some("HvacPowerStateOverheatProtect")));
        assert!(!on_txt(Some("false")));
        assert!(!on_txt(Some("0")));
        assert!(!on_txt(Some("none")));
    }

    #[test]
    fn fsum_matches_compensated_python_sum() {
        assert_eq!(super::fsum(std::iter::repeat_n(0.1, 10)), 1.0);
        assert_eq!(super::fsum([1e100, 1.0, -1e100]), 1.0);
    }

    #[test]
    fn python_round_is_half_even_on_the_exact_binary_value() {
        assert_eq!(round_ties_even(0.125, 2), 0.12);
        assert_eq!(round_ties_even(2.675, 2), 2.67);
        assert_eq!(round_ties_even(2.5, 0), 2.0);
        assert!(round_ties_even(f64::NAN, 2).is_nan());
    }

    #[test]
    fn rnd_matches_the_heap_format_round_trip_everywhere() {
        let mut z: u64 = 0x2545_F491_4F6C_DD1D;
        let mut xs = vec![0.0, -0.0, 1e300, -1e300, f64::MAX, f64::MIN_POSITIVE, 5e-324, 0.5, 1.5, -2.5, 49.50049999999999];
        for _ in 0..20_000 {
            z ^= z << 13;
            z ^= z >> 7;
            z ^= z << 17;
            xs.push(f64::from_bits(z));
            xs.push((z % 2_000_000) as f64 / 7919.0 - 126.0);
        }
        for x in xs.into_iter().filter(|x| x.is_finite()) {
            for n in 0..9 {
                let want: f64 = format!("{x:.n$}").parse().unwrap_or(x);
                assert_eq!(round_ties_even(x, n).to_bits(), want.to_bits(), "{x:e} {n}");
            }
        }
    }

    #[test]
    fn within_m_agrees_with_raw_haversine() {
        let home = (49.5, -84.5);
        let mut z: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut pts = vec![(f64::NAN, -84.5), (f64::INFINITY, -84.5), (409.5, -84.5), (49.5 + 360.0, -84.5), (49.5045, -84.5), (49.5055, -84.5), (49.5, f64::NAN)];
        for _ in 0..50_000 {
            z ^= z << 13;
            z ^= z >> 7;
            z ^= z << 17;
            let dlat = ((z % 40_000) as f64 - 20_000.0) * 1e-6;
            let dlon = (((z >> 20) % 40_000) as f64 - 20_000.0) * 1e-6;
            pts.push((home.0 + dlat, home.1 + dlon));
            pts.push((home.0 + dlat * 100.0, home.1 + dlon * 100.0));
        }
        for p in pts {
            for r in [350.0, 500.0, 650.0] {
                assert_eq!(within_m(p, home, r), haversine_m(p, home) < r, "{p:?} {r}");
            }
        }
    }

    #[test]
    fn sha1_matches_the_fips_vector() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn toronto_local_time_follows_north_american_dst() {
        let z = CivilZone::toronto();
        let _pin = pin_zone(z.clone());
        assert_eq!(z, CivilZone::parse("America/Toronto").unwrap());
        assert_eq!(z, CivilZone::parse("America/Toronto,-05:00,north_america").unwrap());
        assert!(CivilZone::parse("").is_err());
        for ts in [1765552020, 1752336000, 1741503600, 1741503599] {
            assert_eq!(iso_local(ts), z.iso_local(ts));
        }
        assert_eq!(z.iso_local(1765552020), "2025-12-12T10:07:00-05:00");
        assert_eq!(z.iso_local(1752336000), "2025-07-12T12:00:00-04:00");
        assert_eq!(z.iso_local(1741503600), "2025-03-09T03:00:00-04:00");
        assert_eq!(z.iso_local(1741503599), "2025-03-09T01:59:59-05:00");
        assert_eq!(iso(0), "1970-01-01T00:00:00+00:00");
        assert_eq!(z.parse_iso_ts("2025-12-13T04:00:00+00:00"), Some(1765598400));
        assert_eq!(parse_iso_ts("not a time"), None);
        let la = CivilZone::parse("America/Los_Angeles,-08:00,north_america").unwrap();
        assert_eq!(la.iso_local(1752336000), "2025-07-12T09:00:00-07:00");
        assert_eq!(la.iso_local(1765552020), "2025-12-12T07:07:00-08:00");
        let berlin = CivilZone::parse("Europe/Berlin,+01:00,europe").unwrap();
        assert_eq!(berlin.iso_local(1752336000), "2025-07-12T18:00:00+02:00");
        assert_eq!(berlin.iso_local(1765552020), "2025-12-12T16:07:00+01:00");
        let shanghai = CivilZone::parse("Asia/Shanghai,+08:00,none").unwrap();
        assert_eq!(shanghai.iso_local(1752336000), "2025-07-13T00:00:00+08:00");
        assert_eq!(shanghai.iso_local(1765552020), "2025-12-12T23:07:00+08:00");
        assert!(CivilZone::parse("Europe/Berlin").is_err());
        assert!(CivilZone::parse("Europe/Berlin,+01:00,moon").is_err());
        assert_eq!(percent_decode("a%2Fb%20c%zz"), "a/b c%zz");
        assert_eq!(band_of(Some(199.99)), "collapsed");
        assert_eq!(band_of(Some(crate::domain::MIN_PACK_VOLTAGE_V)), "ramping");
        assert!(crate::domain::PackVoltageReading::classify(199.99).contactors_open());
        assert!(!crate::domain::PackVoltageReading::classify(crate::domain::MIN_PACK_VOLTAGE_V).contactors_open());
    }

    #[test]
    fn host_zone_reads_tz_then_the_localtime_symlink_then_utc() {
        let none = |_: &Path| None;
        assert_eq!(host_zone(None, None, &none), CivilZone::utc());
        assert_eq!(host_zone(Some(""), None, &none), CivilZone::utc());
        assert_eq!(host_zone(Some("America/Toronto"), None, &none), CivilZone::toronto());
        assert_eq!(host_zone(None, Some(Path::new("/usr/share/zoneinfo/America/Toronto")), &none), CivilZone::toronto());
        assert_eq!(host_zone(None, Some(Path::new("/usr/share/zoneinfo/posix/America/Toronto")), &none), CivilZone::toronto());
        assert_eq!(host_zone(Some("Etc/UTC"), None, &none).name, "Etc/UTC");
        assert_eq!(host_zone(Some("Etc/UTC"), None, &none).std_offset_secs, 0);
        assert_eq!(host_zone(Some("not a zone"), None, &none), CivilZone::utc());
        assert_eq!(host_zone(None, Some(Path::new("/etc/localtime")), &none), CivilZone::utc());
        let berlin_file = b"\nCET-1CEST,M3.5.0,M10.5.0/3\n";
        let berlin = host_zone(Some("Europe/Berlin"), None, &|p| {
            assert_eq!(p, Path::new("/usr/share/zoneinfo/Europe/Berlin"));
            Some(berlin_file.to_vec())
        });
        assert_eq!(berlin, CivilZone::parse("Europe/Berlin,+01:00,europe").unwrap());
        assert_eq!(zone_from_posix_text("America/Toronto", "EST5EDT,M3.2.0,M11.1.0").unwrap(), CivilZone::toronto());
        assert_eq!(
            zone_from_posix_text("America/Los_Angeles", "PST8PDT,M3.2.0,M11.1.0").unwrap(),
            CivilZone::parse("America/Los_Angeles,-08:00,north_america").unwrap()
        );
        assert_eq!(
            zone_from_posix_text("Europe/London", "GMT0BST,M3.5.0/1,M10.5.0/2").unwrap(),
            CivilZone::parse("Europe/London,+00:00,europe").unwrap()
        );
        assert_eq!(zone_from_posix_text("Asia/Shanghai", "CST-8").unwrap(), CivilZone::parse("Asia/Shanghai,+08:00,none").unwrap());
        let sydney = zone_from_posix_text("Australia/Sydney", "AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(sydney.name, "Australia/Sydney");
        assert_eq!(sydney.dst, DstRule::Posix);
        assert_eq!(sydney.iso_local(1752336000), "2025-07-13T02:00:00+10:00");
        assert_eq!(sydney.iso_local(1736899200), "2025-01-15T11:00:00+11:00");
        assert_eq!(sydney.iso_local(1759593599), "2025-10-05T01:59:59+10:00");
        assert_eq!(sydney.iso_local(1759593600), "2025-10-05T03:00:00+11:00");
        assert_eq!(sydney.iso_local(1743868799), "2025-04-06T02:59:59+11:00");
        assert_eq!(sydney.iso_local(1743868800), "2025-04-06T02:00:00+10:00");
        let _la = pin_zone(CivilZone::parse("America/Los_Angeles,-08:00,north_america").unwrap());
        assert_eq!(iso_local(1752336000), "2025-07-12T09:00:00-07:00");
        assert_eq!(civil_zone_name(), "America/Los_Angeles");
    }

    #[test]
    fn json_truthy_counts_only_a_finite_nonzero_number() {
        assert!(!json_truthy(None));
        assert!(!json_truthy(Some(&Value::Null)));
        assert!(!json_truthy(Some(&json!(false))));
        assert!(json_truthy(Some(&json!(true))));
        assert!(!json_truthy(Some(&json!(0))));
        assert!(!json_truthy(Some(&json!(0.0))));
        assert!(json_truthy(Some(&json!(1))));
        assert!(json_truthy(Some(&json!(-2.5))));
        assert!(!json_truthy(Some(&json!(""))));
        assert!(json_truthy(Some(&json!("on"))));
        assert!(!json_truthy(Some(&json!([]))));
        assert!(json_truthy(Some(&json!([0]))));
        assert!(!json_truthy(Some(&json!({}))));
        assert!(json_truthy(Some(&json!({"a": 1}))));
        assert_eq!(MI, 1.609344);
    }

    #[test]
    fn ser_lookups_match_bisect_semantics() {
        let s = Ser { t: vec![10, 20, 30], v: vec![1.0, 2.0, 3.0] };
        assert_eq!(s.f(5, None), None);
        assert_eq!(s.f(20, None), Some(2.0));
        assert_eq!(s.f(29, Some(5)), None);
        assert_eq!(s.between(15, 30), &[2.0, 3.0]);
        assert_eq!(s.between(31, 40), &[] as &[f64]);
    }
}
