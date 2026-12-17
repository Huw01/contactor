use serde_json::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub const MIN_PACK_VOLTAGE_V: f64 = 200.0;
pub const WX_RETRY_S: i64 = 300;
pub const TRIP_WX_EVERY_S: i64 = 30 * 60;
pub const TRIP_WX_EVERY_KM: f64 = 10.0;

pub fn trip_wx_due(last_t: i64, last_odo_km: Option<f64>, t: i64, odo_km: Option<f64>) -> bool {
    t - last_t >= TRIP_WX_EVERY_S || matches!((last_odo_km, odo_km), (Some(a), Some(b)) if b - a >= TRIP_WX_EVERY_KM)
}

pub fn signal_on(num: Option<f64>, txt: Option<&str>) -> bool {
    match (num, txt) {
        (Some(n), _) => n > 0.0,
        (None, Some(s)) => {
            let s = s.trim();
            !(s.is_empty() || s.eq_ignore_ascii_case("false") || s.ends_with("Off") || s.eq_ignore_ascii_case("off") || s.contains("Unknown"))
        }
        _ => false,
    }
}

pub fn round_ties_even(v: f64, nd: usize) -> f64 {
    if !v.is_finite() {
        return v;
    }
    format!("{v:.nd$}").parse().unwrap_or(v)
}

pub fn iso(ts: i64) -> String {
    let d = OffsetDateTime::from_unix_timestamp(ts).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute(),
        d.second()
    )
}

pub fn now_unix() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

pub fn norm_enum<'a>(s: &'a str, prefix: &str) -> &'a str {
    s.strip_prefix(prefix).unwrap_or(s)
}

pub fn place_id(pfx: &str, lat: f64, lon: f64) -> String {
    format!("{pfx}loc-{lat:.3}_{lon:.3}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreatedAt(pub i64);

#[derive(Debug, Clone, PartialEq)]
pub enum CreatedAtError {
    Bool,
    NotFinite,
    Unparseable(String),
}

impl std::fmt::Display for CreatedAtError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bool => write!(f, "bad CreatedAt: bool"),
            Self::NotFinite => write!(f, "bad CreatedAt: not finite"),
            Self::Unparseable(s) => write!(f, "bad CreatedAt: {s:.80}"),
        }
    }
}

impl CreatedAt {
    pub fn parse(v: Option<&Value>, now: i64) -> Result<Self, CreatedAtError> {
        let x = match v {
            None | Some(Value::Null) => return Ok(Self(now)),
            Some(Value::Bool(_)) => return Err(CreatedAtError::Bool),
            Some(Value::Number(n)) => n.as_f64().ok_or_else(|| CreatedAtError::Unparseable(n.to_string()))?,
            Some(Value::String(s)) => {
                let s = s.trim();
                if s.is_empty() {
                    return Ok(Self(now));
                }
                match s.parse::<f64>() {
                    Ok(x) => x,
                    Err(_) => {
                        return parse_iso(s).map(Self).ok_or_else(|| CreatedAtError::Unparseable(s.to_string()));
                    }
                }
            }
            Some(other) => return Err(CreatedAtError::Unparseable(other.to_string())),
        };
        if !x.is_finite() {
            return Err(CreatedAtError::NotFinite);
        }
        Ok(Self(scale_epoch(x)))
    }
}

fn scale_epoch(mut x: f64) -> i64 {
    for div in [1e18, 1e15, 1e12] {
        if x >= div {
            x /= div / 1e9;
            break;
        }
    }
    x as i64
}

fn parse_iso(s: &str) -> Option<i64> {
    OffsetDateTime::parse(s, &Rfc3339)
        .or_else(|_| OffsetDateTime::parse(&format!("{s}Z"), &Rfc3339))
        .ok()
        .map(|d| d.unix_timestamp())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PackVoltageReading {
    OpenContactor(f64),
    ClosedContactor(f64),
}

impl PackVoltageReading {
    pub fn classify(v: f64) -> Self {
        if v < MIN_PACK_VOLTAGE_V { Self::OpenContactor(v) } else { Self::ClosedContactor(v) }
    }
    pub fn snapshot_voltage(self) -> Option<f64> {
        match self {
            Self::ClosedContactor(v) => Some(v),
            Self::OpenContactor(_) => None,
        }
    }
    pub fn contactors_open(self) -> bool {
        matches!(self, Self::OpenContactor(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ContextBinding {
    Pending { place: Option<String>, wx_retry_at: i64 },
    Bound { place_id: String, weather_id: String },
}

impl Default for ContextBinding {
    fn default() -> Self {
        Self::Pending { place: None, wx_retry_at: 0 }
    }
}

impl ContextBinding {
    pub fn is_bound(&self) -> bool {
        matches!(self, Self::Bound { .. })
    }

    pub fn place(&self) -> Option<&str> {
        match self {
            Self::Pending { place, .. } => place.as_deref(),
            Self::Bound { place_id, .. } => Some(place_id),
        }
    }

    pub fn advance(self, loc: Option<(f64, f64)>, now: i64, pfx: &str) -> (Self, bool) {
        match (self, loc) {
            (Self::Pending { place, wx_retry_at }, Some((lat, lon))) => {
                let place = place.unwrap_or_else(|| place_id(pfx, lat, lon));
                let fetch = now >= wx_retry_at;
                let retry = if fetch { now + WX_RETRY_S } else { wx_retry_at };
                (Self::Pending { place: Some(place), wx_retry_at: retry }, fetch)
            }
            (other, _) => (other, false),
        }
    }

    pub fn weather_bound(self, obs_id: &str) -> Self {
        match self {
            Self::Pending { place: Some(p), .. } => Self::Bound { place_id: p, weather_id: obs_id.to_string() },
            other => other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodeKind {
    Trip,
    Park,
    Charge,
}

impl EpisodeKind {
    pub const ALL: [EpisodeKind; 3] = [EpisodeKind::Trip, EpisodeKind::Park, EpisodeKind::Charge];
    fn id_prefix(self) -> &'static str {
        match self {
            Self::Trip => "trip",
            Self::Park => "park",
            Self::Charge => "charge",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    pub id: String,
    pub start: i64,
    pub ctx: ContextBinding,
    pub during: bool,
}

impl Episode {
    pub fn open(kind: EpisodeKind, vehicle_key: &str, ts: i64) -> Self {
        Self { id: format!("{}-{vehicle_key}-{}", kind.id_prefix(), iso(ts)), start: ts, ctx: ContextBinding::default(), during: false }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum ActiveEpisode {
    #[default]
    None,
    Parked { park: Episode, charge: Option<Episode> },
    Driving { trip: Episode },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gear {
    Drive,
    Reverse,
    Park,
    Neutral,
}

impl Gear {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "D" => Some(Self::Drive),
            "R" => Some(Self::Reverse),
            "P" => Some(Self::Park),
            "N" => Some(Self::Neutral),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeEnd {
    Complete,
    Stopped,
    Disconnected,
    NoPower,
}

impl ChargeEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "Complete",
            Self::Stopped => "Stopped",
            Self::Disconnected => "Disconnected",
            Self::NoPower => "NoPower",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeEvent {
    Charging,
    End(ChargeEnd),
    Other,
}

impl ChargeEvent {
    pub fn parse(s: &str) -> Self {
        match norm_enum(s, "DetailedChargeState") {
            "Starting" | "Charging" => Self::Charging,
            "Complete" => Self::End(ChargeEnd::Complete),
            "Stopped" => Self::End(ChargeEnd::Stopped),
            "Disconnected" => Self::End(ChargeEnd::Disconnected),
            "NoPower" => Self::End(ChargeEnd::NoPower),
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Gear(Gear),
    Charge(ChargeEvent),
}

pub struct At<'a> {
    pub vehicle_key: &'a str,
    pub ts: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    OpenTrip,
    CloseTrip,
    CloseCharge { charge_id: String, start_ts: i64, end_ts: i64 },
    BindContext(EpisodeKind),
    Ignored { reason: &'static str },
}

impl ActiveEpisode {
    pub fn episode(&self, kind: EpisodeKind) -> Option<&Episode> {
        match (self, kind) {
            (Self::Driving { trip }, EpisodeKind::Trip) => Some(trip),
            (Self::Parked { park, .. }, EpisodeKind::Park) => Some(park),
            (Self::Parked { charge, .. }, EpisodeKind::Charge) => charge.as_ref(),
            _ => None,
        }
    }

    pub fn episode_mut(&mut self, kind: EpisodeKind) -> Option<&mut Episode> {
        match (self, kind) {
            (Self::Driving { trip }, EpisodeKind::Trip) => Some(trip),
            (Self::Parked { park, .. }, EpisodeKind::Park) => Some(park),
            (Self::Parked { charge, .. }, EpisodeKind::Charge) => charge.as_mut(),
            _ => None,
        }
    }

    pub fn step(self, ev: Event, at: &At) -> (Self, Vec<Effect>) {
        use EpisodeKind::{Charge, Park, Trip};
        let open = |k| Episode::open(k, at.vehicle_key, at.ts);
        match (self, ev) {
            (s @ Self::Driving { .. }, Event::Gear(Gear::Drive | Gear::Reverse)) => (s, vec![]),
            (Self::Parked { charge: Some(charge), .. }, Event::Gear(Gear::Drive | Gear::Reverse)) => {
                let close = Effect::CloseCharge { charge_id: charge.id.clone(), start_ts: charge.start, end_ts: at.ts };
                let trip = open(Trip);
                (Self::Driving { trip }, vec![close, Effect::OpenTrip, Effect::BindContext(Trip)])
            }
            (Self::Parked { charge: None, .. }, Event::Gear(Gear::Drive | Gear::Reverse)) => {
                let trip = open(Trip);
                (Self::Driving { trip }, vec![Effect::OpenTrip, Effect::BindContext(Trip)])
            }
            (Self::None, Event::Gear(Gear::Drive | Gear::Reverse)) => {
                let trip = open(Trip);
                (Self::Driving { trip }, vec![Effect::OpenTrip, Effect::BindContext(Trip)])
            }
            (Self::Driving { .. }, Event::Gear(Gear::Park)) => {
                let park = open(Park);
                (Self::Parked { park, charge: None }, vec![Effect::CloseTrip, Effect::BindContext(Park)])
            }
            (Self::None, Event::Gear(Gear::Park)) => {
                let park = open(Park);
                (Self::Parked { park, charge: None }, vec![Effect::BindContext(Park)])
            }
            (s @ Self::Parked { .. }, Event::Gear(Gear::Park)) => (s, vec![]),
            (s, Event::Gear(Gear::Neutral)) => (s, vec![]),
            (s @ Self::Driving { .. }, Event::Charge(ChargeEvent::Charging)) => {
                (s, vec![Effect::Ignored { reason: "charging reported while driving: a Trip never overlaps a ChargeSession" }])
            }
            (Self::None, Event::Charge(ChargeEvent::Charging)) => {
                let park = open(Park);
                let mut charge = open(Charge);
                charge.during = true;
                (Self::Parked { park, charge: Some(charge) }, vec![Effect::BindContext(Park), Effect::BindContext(Charge)])
            }
            (Self::Parked { park, charge: None }, Event::Charge(ChargeEvent::Charging)) => {
                let mut charge = open(Charge);
                charge.during = true;
                (Self::Parked { park, charge: Some(charge) }, vec![Effect::BindContext(Charge)])
            }
            (Self::Parked { park, charge: Some(_) }, Event::Charge(ChargeEvent::End(_))) => (Self::Parked { park, charge: None }, vec![]),
            (s, _) => (s, vec![]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_797_050_000;

    fn ca(v: Value) -> Result<i64, CreatedAtError> {
        CreatedAt::parse(Some(&v), NOW).map(|c| c.0)
    }

    #[test]
    fn created_at_accepts_every_tesla_shape() {
        assert_eq!(ca(json!("2025-12-13T04:10:43Z")), Ok(1765599043));
        assert_eq!(ca(json!("2025-12-13T04:10:43.517+00:00")), Ok(1765599043));
        assert_eq!(ca(json!("2025-12-13T04:10:43")), Ok(1765599043));
        assert_eq!(ca(json!(1765599045)), Ok(1765599045));
        assert_eq!(ca(json!(1765599045395u64)), Ok(1765599045));
        assert_eq!(ca(json!(1765599045395123u64)), Ok(1765599045));
        assert_eq!(ca(json!(1765599045395000000u64)), Ok(1765599045));
        assert_eq!(ca(json!("1765599045")), Ok(1765599045));
        assert_eq!(ca(json!(" 1765599045395 ")), Ok(1765599045));
        assert_eq!(ca(json!(1765599045.9)), Ok(1765599045));
        assert_eq!(CreatedAt::parse(None, NOW), Ok(CreatedAt(NOW)));
        assert_eq!(ca(json!("")), Ok(NOW));
    }

    #[test]
    fn created_at_rejects_garbage() {
        assert_eq!(ca(json!(true)), Err(CreatedAtError::Bool));
        assert!(matches!(ca(json!("yesterday")), Err(CreatedAtError::Unparseable(_))));
        assert!(matches!(ca(json!({"a": 1})), Err(CreatedAtError::Unparseable(_))));
        assert_eq!(ca(json!("NaN")), Err(CreatedAtError::NotFinite));
        assert_eq!(ca(json!("inf")), Err(CreatedAtError::NotFinite));
    }

    #[test]
    fn open_contactor_voltage_never_reaches_a_snapshot() {
        let r = PackVoltageReading::classify(60.46);
        assert_eq!(r, PackVoltageReading::OpenContactor(60.46));
        assert_eq!(r.snapshot_voltage(), None);
        assert!(r.contactors_open());
        assert_eq!(PackVoltageReading::classify(199.99).snapshot_voltage(), None);
    }

    #[test]
    fn closed_contactor_voltage_is_kept() {
        let r = PackVoltageReading::classify(359.59);
        assert_eq!(r.snapshot_voltage(), Some(359.59));
        assert!(!r.contactors_open());
        assert_eq!(PackVoltageReading::classify(200.0), PackVoltageReading::ClosedContactor(200.0));
    }

    #[test]
    fn round_ties_even_matches_half_to_even() {
        assert_eq!(round_ties_even(2.675, 2), 2.67);
        assert_eq!(round_ties_even(0.125, 2), 0.12);
        assert_eq!(round_ties_even(0.375, 2), 0.38);
        assert_eq!(round_ties_even(457.5, 0), 458.0);
        assert_eq!(round_ties_even(456.5, 0), 456.0);
        assert_eq!(iso(1765599043), "2025-12-13T04:10:43+00:00");
    }

    fn at(ts: i64) -> At<'static> {
        At { vehicle_key: "vkTEST", ts }
    }

    fn parked_charging() -> ActiveEpisode {
        let (s, _) = ActiveEpisode::None.step(Event::Gear(Gear::Park), &at(100));
        let (s, _) = s.step(Event::Charge(ChargeEvent::Charging), &at(200));
        s
    }

    #[test]
    fn charge_while_driving_is_a_no_op() {
        let (s, _) = ActiveEpisode::None.step(Event::Gear(Gear::Drive), &at(100));
        let before = s.clone();
        let (s, fx) = s.step(Event::Charge(ChargeEvent::Charging), &at(150));
        assert_eq!(s, before);
        assert!(matches!(fx.as_slice(), [Effect::Ignored { .. }]));
    }

    #[test]
    fn cold_start_charge_opens_park_with_charge() {
        let (s, fx) = ActiveEpisode::None.step(Event::Charge(ChargeEvent::Charging), &at(100));
        let ActiveEpisode::Parked { park, charge: Some(c) } = &s else { panic!("{s:?}") };
        assert_eq!(park.id, "park-vkTEST-1970-01-01T00:01:40+00:00");
        assert_eq!(c.id, "charge-vkTEST-1970-01-01T00:01:40+00:00");
        assert!(c.during);
        assert_eq!(fx, vec![Effect::BindContext(EpisodeKind::Park), Effect::BindContext(EpisodeKind::Charge)]);
    }

    #[test]
    fn drive_while_parked_and_charging_opens_a_trip() {
        let before = parked_charging();
        assert!(matches!(before, ActiveEpisode::Parked { charge: Some(_), .. }));
        let ActiveEpisode::Parked { charge: Some(charge), .. } = &before else { panic!("{before:?}") };
        let charge_id = charge.id.clone();
        let (s, fx) = before.step(Event::Gear(Gear::Drive), &at(900));
        let ActiveEpisode::Driving { trip } = &s else { panic!("{s:?}") };
        assert_eq!(trip.start, 900);
        assert!(trip.ctx.place().is_none());
        assert_eq!(
            fx,
            vec![
                Effect::CloseCharge { charge_id, start_ts: 200, end_ts: 900 },
                Effect::OpenTrip,
                Effect::BindContext(EpisodeKind::Trip),
            ]
        );
    }

    #[test]
    fn park_after_trip_closes_trip_opens_park() {
        let (s, _) = ActiveEpisode::None.step(Event::Gear(Gear::Drive), &at(100));
        let ActiveEpisode::Driving { trip } = &s else { panic!("{s:?}") };
        assert_eq!(trip.start, 100);
        let (s, fx) = s.step(Event::Gear(Gear::Park), &at(500));
        let ActiveEpisode::Parked { park, charge: None } = &s else { panic!("{s:?}") };
        assert_eq!(park.start, 500);
        assert_eq!(fx, vec![Effect::CloseTrip, Effect::BindContext(EpisodeKind::Park)]);
    }

    #[test]
    fn stopped_and_no_power_close_and_idle_does_not() {
        let s = parked_charging();
        let (s2, fx) = s.clone().step(Event::Charge(ChargeEvent::parse("Stopped")), &at(400));
        assert!(fx.is_empty());
        assert!(matches!(s2, ActiveEpisode::Parked { charge: None, .. }));
        let (s3, fx) = s.step(Event::Charge(ChargeEvent::parse("DetailedChargeStateNoPower")), &at(400));
        assert!(fx.is_empty());
        assert!(matches!(s3, ActiveEpisode::Parked { charge: None, .. }));
        for raw in ["Idle", "ClearFaults", "ChargeStateCharging"] {
            let (s4, fx) = parked_charging().step(Event::Charge(ChargeEvent::parse(raw)), &at(400));
            assert!(fx.is_empty(), "{raw}");
            assert!(matches!(s4, ActiveEpisode::Parked { charge: Some(_), .. }));
        }
        assert!(matches!(ChargeEvent::parse("Starting"), ChargeEvent::Charging));
        assert!(matches!(ChargeEvent::parse("DetailedChargeStateDisconnected"), ChargeEvent::End(ChargeEnd::Disconnected)));
        assert!(crate::charge::detailed_charge_open("DetailedChargeStateCharging"));
        assert!(crate::charge::detailed_charge_close("Stopped"));
        assert!(!crate::charge::detailed_charge_close("Starting"));
    }

    #[test]
    fn charge_complete_while_parked_keeps_park_open() {
        let s = parked_charging();
        let ActiveEpisode::Parked { park: p0, .. } = &s else { panic!() };
        let p0 = p0.clone();
        let (s, fx) = s.step(Event::Charge(ChargeEvent::End(ChargeEnd::Complete)), &at(800));
        assert_eq!(s, ActiveEpisode::Parked { park: p0, charge: None });
        assert!(fx.is_empty());
    }

    #[test]
    fn repeated_events_are_idempotent() {
        let s = parked_charging();
        let (s2, fx) = s.clone().step(Event::Charge(ChargeEvent::Charging), &at(300));
        assert_eq!((s2, fx.len()), (s.clone(), 0));
        let (s3, fx) = s.clone().step(Event::Gear(Gear::Park), &at(300));
        assert_eq!((s3, fx.len()), (s, 0));
        let (s4, fx) = ActiveEpisode::None.step(Event::Charge(ChargeEvent::End(ChargeEnd::Complete)), &at(1));
        assert_eq!((s4, fx.len()), (ActiveEpisode::None, 0));
    }

    #[test]
    fn neutral_never_closes_or_opens_an_episode() {
        let (s, _) = ActiveEpisode::None.step(Event::Gear(Gear::Drive), &at(100));
        let before = s.clone();
        let (s, fx) = s.step(Event::Gear(Gear::Neutral), &at(200));
        assert_eq!((&s, fx.len()), (&before, 0), "coast-down in N keeps the trip open");
        let (s, fx) = s.step(Event::Gear(Gear::Drive), &at(300));
        assert_eq!((&s, fx.len()), (&before, 0));
        let (p, _) = ActiveEpisode::None.step(Event::Gear(Gear::Park), &at(100));
        assert_eq!(p.clone().step(Event::Gear(Gear::Neutral), &at(200)), (p, vec![]));
        assert_eq!(ActiveEpisode::None.step(Event::Gear(Gear::Neutral), &at(1)), (ActiveEpisode::None, vec![]));
        assert_eq!(Gear::parse("N"), Some(Gear::Neutral));
        assert_eq!(Gear::parse("Invalid"), None);
    }

    #[test]
    fn trip_weather_refresh_every_30_min_or_10_km() {
        assert!(!trip_wx_due(0, Some(0.0), 1799, Some(9.99)));
        assert!(trip_wx_due(0, Some(0.0), 1800, Some(0.0)));
        assert!(trip_wx_due(0, Some(0.0), 60, Some(10.0)));
        assert!(!trip_wx_due(0, None, 60, Some(50.0)), "no odometer baseline: time rule only");
    }

    #[test]
    fn gate_predicate_reads_bools_and_proto_enums() {
        assert!(signal_on(Some(1.0), None));
        assert!(!signal_on(Some(0.0), None));
        for on in ["HvacPowerStateOn", "HvacPowerStatePrecondition", "HvacPowerStateOverheatProtect", "SentryModeStateArmed", "DefrostModeStateMax", "ClimateKeeperModeStateDog"] {
            assert!(signal_on(None, Some(on)), "{on}");
        }
        for off in ["HvacPowerStateOff", "SentryModeStateOff", "DefrostModeStateOff", "ClimateKeeperModeStateOff", "HvacPowerStateUnknown", "", "Off"] {
            assert!(!signal_on(None, Some(off)), "{off}");
        }
        assert!(!signal_on(None, None));
    }

    #[test]
    fn context_defers_until_gps_then_binds_once() {
        let c = ContextBinding::default();
        let (c, fetch) = c.advance(None, 1000, "");
        assert!(!fetch);
        let (c, fetch) = c.advance(Some((12.5, 34.6)), 1010, "");
        assert!(fetch);
        assert_eq!(c.place(), Some("loc-12.500_34.600"));
        let (c, fetch) = c.advance(Some((12.5, 34.6)), 1200, "");
        assert!(!fetch);
        let (c, fetch) = c.advance(Some((13.0, 35.0)), 1310, "");
        assert!(fetch);
        assert_eq!(c.place(), Some("loc-12.500_34.600"));
        let c = c.weather_bound("wx-1");
        assert_eq!(c, ContextBinding::Bound { place_id: "loc-12.500_34.600".into(), weather_id: "wx-1".into() });
        let (c2, fetch) = c.clone().advance(Some((1.0, 1.0)), 9999, "");
        assert!(!fetch);
        assert_eq!(c2, c);
    }
}
