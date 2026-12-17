use contactor::domain::{
    ActiveEpisode, At, ChargeEnd, ChargeEvent, Effect, Episode, EpisodeKind, Event, Gear,
};

const BOUND: usize = 6;
const N_EVENTS: usize = 10;
const KEY: &str = "vkSYN";

type StepFn = fn(ActiveEpisode, Event, &At) -> (ActiveEpisode, Vec<Effect>);
type PropFn = fn(&ActiveEpisode, &ActiveEpisode, &[Effect], Event) -> bool;

fn at(ts: i64) -> At<'static> {
    At { vehicle_key: KEY, ts }
}

fn event(i: usize) -> Event {
    match i {
        0 => Event::Gear(Gear::Drive),
        1 => Event::Gear(Gear::Reverse),
        2 => Event::Gear(Gear::Park),
        3 => Event::Gear(Gear::Neutral),
        4 => Event::Charge(ChargeEvent::Charging),
        5 => Event::Charge(ChargeEvent::End(ChargeEnd::Complete)),
        6 => Event::Charge(ChargeEvent::End(ChargeEnd::Stopped)),
        7 => Event::Charge(ChargeEvent::End(ChargeEnd::Disconnected)),
        8 => Event::Charge(ChargeEvent::End(ChargeEnd::NoPower)),
        _ => Event::Charge(ChargeEvent::Other),
    }
}

fn ename(ev: Event) -> &'static str {
    match ev {
        Event::Gear(Gear::Drive) => "D",
        Event::Gear(Gear::Reverse) => "R",
        Event::Gear(Gear::Park) => "P",
        Event::Gear(Gear::Neutral) => "N",
        Event::Charge(ChargeEvent::Charging) => "C",
        Event::Charge(ChargeEvent::End(ChargeEnd::Complete)) => "Ec",
        Event::Charge(ChargeEvent::End(ChargeEnd::Stopped)) => "Es",
        Event::Charge(ChargeEvent::End(ChargeEnd::Disconnected)) => "Ed",
        Event::Charge(ChargeEvent::End(ChargeEnd::NoPower)) => "En",
        Event::Charge(ChargeEvent::Other) => "O",
    }
}

fn shape(s: &ActiveEpisode) -> usize {
    match s {
        ActiveEpisode::None => 0,
        ActiveEpisode::Parked { charge: None, .. } => 1,
        ActiveEpisode::Parked { charge: Some(_), .. } => 2,
        ActiveEpisode::Driving { .. } => 3,
    }
}

fn structural(fx: &[Effect]) -> bool {
    fx.iter().any(|e| !matches!(e, Effect::Ignored { .. }))
}

fn binds(fx: &[Effect], kind: EpisodeKind) -> usize {
    fx.iter().filter(|e| matches!(e, Effect::BindContext(k) if *k == kind)).count()
}

fn has_open_trip(fx: &[Effect]) -> bool {
    fx.iter().any(|e| matches!(e, Effect::OpenTrip))
}

fn has_close_trip(fx: &[Effect]) -> bool {
    fx.iter().any(|e| matches!(e, Effect::CloseTrip))
}

fn prop_overlap(old: &ActiveEpisode, new: &ActiveEpisode, fx: &[Effect], _ev: Event) -> bool {
    let both = new.episode(EpisodeKind::Trip).is_some() && new.episode(EpisodeKind::Charge).is_some();
    let mixed = has_open_trip(fx) && binds(fx, EpisodeKind::Charge) > 0;
    let kept = old.episode(EpisodeKind::Charge).is_some() && has_open_trip(fx) && new.episode(EpisodeKind::Charge).is_some();
    !both && !mixed && !kept
}

fn prop_open_trip(old: &ActiveEpisode, new: &ActiveEpisode, fx: &[Effect], _ev: Event) -> bool {
    let entered = !matches!(old, ActiveEpisode::Driving { .. }) && matches!(new, ActiveEpisode::Driving { .. });
    entered == has_open_trip(fx)
}

fn prop_close_trip(old: &ActiveEpisode, new: &ActiveEpisode, fx: &[Effect], _ev: Event) -> bool {
    let closed = matches!(old, ActiveEpisode::Driving { .. }) && matches!(new, ActiveEpisode::Parked { .. });
    closed == has_close_trip(fx)
}

fn prop_bind(old: &ActiveEpisode, new: &ActiveEpisode, fx: &[Effect], _ev: Event) -> bool {
    for kind in EpisodeKind::ALL {
        let new_id = new.episode(kind).map(|e| e.id.as_str());
        let old_id = old.episode(kind).map(|e| e.id.as_str());
        let newly = new_id.is_some() && new_id != old_id;
        let n = binds(fx, kind);
        if newly {
            if n != 1 {
                return false;
            }
        } else if n != 0 {
            return false;
        }
    }
    true
}

fn prop_idempotent(step: StepFn, s: &ActiveEpisode, ev: Event, ts: i64) -> bool {
    let (once, _) = step(s.clone(), ev, &at(ts));
    let (twice, fx) = step(once.clone(), ev, &at(ts + 1_000));
    twice == once && !structural(&fx)
}

fn prop_neutral(step: StepFn, s: &ActiveEpisode, ts: i64) -> bool {
    let (next, fx) = step(s.clone(), Event::Gear(Gear::Neutral), &at(ts));
    next == *s && fx.is_empty()
}

fn prop_charge_while_driving(old: &ActiveEpisode, new: &ActiveEpisode, fx: &[Effect], ev: Event) -> bool {
    if matches!(old, ActiveEpisode::Driving { .. }) && matches!(ev, Event::Charge(ChargeEvent::Charging)) {
        new.episode(EpisodeKind::Charge).is_none() && binds(fx, EpisodeKind::Charge) == 0
    } else {
        true
    }
}

fn prop_close_charge(old: &ActiveEpisode, new: &ActiveEpisode, fx: &[Effect], ts: i64) -> bool {
    let leaving = matches!(old, ActiveEpisode::Parked { charge: Some(_), .. }) && matches!(new, ActiveEpisode::Driving { .. });
    let closes: Vec<usize> = fx.iter().enumerate().filter(|(_, e)| matches!(e, Effect::CloseCharge { .. })).map(|(i, _)| i).collect();
    if !leaving {
        return closes.is_empty();
    }
    if closes.len() != 1 {
        return false;
    }
    let Some(open_at) = fx.iter().position(|e| matches!(e, Effect::OpenTrip)) else { return false };
    if closes[0] >= open_at {
        return false;
    }
    let Effect::CloseCharge { charge_id, start_ts, end_ts } = &fx[closes[0]] else { return false };
    let Some(charge) = old.episode(EpisodeKind::Charge) else { return false };
    charge_id == &charge.id && *start_ts == charge.start && *end_ts == ts
}

fn prop_end_keeps_park(old: &ActiveEpisode, new: &ActiveEpisode, fx: &[Effect], ev: Event) -> bool {
    if !matches!(ev, Event::Charge(ChargeEvent::End(_))) {
        return true;
    }
    match old {
        ActiveEpisode::Parked { park, charge: Some(_) } => match new {
            ActiveEpisode::Parked { park: kept, charge: None } => park.id == kept.id && park.start == kept.start && !structural(fx),
            _ => false,
        },
        _ => new == old && !structural(fx),
    }
}

#[derive(Debug)]
struct Cover {
    sequences: u64,
    shapes: [bool; 4],
}

fn sequences_up_to(bound: usize) -> u64 {
    let mut n = 0u64;
    let mut term = 1u64;
    for _ in 0..bound {
        term *= N_EVENTS as u64;
        n += term;
    }
    n
}

fn audit(step: StepFn, stop: Option<PropFn>) -> Result<Cover, String> {
    let mut cover = Cover { sequences: 0, shapes: [false; 4] };
    cover.shapes[shape(&ActiveEpisode::None)] = true;
    for len in 1..=BOUND {
        let total = (N_EVENTS as u64).pow(len as u32);
        for k in 0..total {
            cover.sequences += 1;
            let mut digits = [0usize; BOUND];
            let mut x = k;
            for i in (0..len).rev() {
                digits[i] = (x % N_EVENTS as u64) as usize;
                x /= N_EVENTS as u64;
            }
            let mut state = ActiveEpisode::None;
            for i in 0..len {
                let ev = event(digits[i]);
                let ts = i as i64 + 1;
                let (next, fx) = step(state.clone(), ev, &at(ts));
                let fail = |name: &str| format!("{name} on {} at step {i}", (0..=i).map(|j| ename(event(digits[j]))).collect::<Vec<_>>().join(","));
                if let Some(pred) = stop {
                    if !pred(&state, &next, &fx, ev) {
                        return Err(fail("property"));
                    }
                } else {
                    if !prop_close_charge(&state, &next, &fx, ts) {
                        return Err(fail("CloseCharge"));
                    }
                    if !prop_overlap(&state, &next, &fx, ev) {
                        return Err(fail("no trip overlaps a charge"));
                    }
                    if !prop_open_trip(&state, &next, &fx, ev) {
                        return Err(fail("OpenTrip iff entering Driving"));
                    }
                    if !prop_close_trip(&state, &next, &fx, ev) {
                        return Err(fail("CloseTrip iff Driving to Parked"));
                    }
                    if !prop_bind(&state, &next, &fx, ev) {
                        return Err(fail("BindContext once per new episode"));
                    }
                    if !prop_charge_while_driving(&state, &next, &fx, ev) {
                        return Err(fail("Charging while Driving"));
                    }
                    if !prop_end_keeps_park(&state, &next, &fx, ev) {
                        return Err(fail("Charge End keeps park"));
                    }
                    for d in 0..N_EVENTS {
                        if !prop_idempotent(step, &next, event(d), ts + 50) {
                            return Err(fail("repeat is idempotent"));
                        }
                    }
                    if !prop_neutral(step, &next, ts + 80) {
                        return Err(fail("Neutral"));
                    }
                }
                state = next;
                cover.shapes[shape(&state)] = true;
            }
        }
    }
    Ok(cover)
}

fn real(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    s.step(ev, at)
}

fn drop_open(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    let (n, mut fx) = real(s, ev, at);
    fx.retain(|e| !matches!(e, Effect::OpenTrip));
    (n, fx)
}

fn charge_while_driving(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    if matches!(s, ActiveEpisode::Driving { .. }) && matches!(ev, Event::Charge(ChargeEvent::Charging)) {
        let park = Episode::open(EpisodeKind::Park, at.vehicle_key, at.ts);
        let mut charge = Episode::open(EpisodeKind::Charge, at.vehicle_key, at.ts);
        charge.during = true;
        return (ActiveEpisode::Parked { park, charge: Some(charge) }, vec![Effect::BindContext(EpisodeKind::Charge)]);
    }
    real(s, ev, at)
}

fn overlap_effects(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    let charged = s.episode(EpisodeKind::Charge).is_some();
    let (n, mut fx) = real(s, ev, at);
    if matches!(ev, Event::Gear(Gear::Drive | Gear::Reverse)) && charged {
        fx.push(Effect::BindContext(EpisodeKind::Charge));
    }
    (n, fx)
}

fn drop_close(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    let (n, mut fx) = real(s, ev, at);
    fx.retain(|e| !matches!(e, Effect::CloseTrip));
    (n, fx)
}

fn drop_close_charge(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    let (n, mut fx) = real(s, ev, at);
    fx.retain(|e| !matches!(e, Effect::CloseCharge { .. }));
    (n, fx)
}

fn bind_again(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    let charged = s.episode(EpisodeKind::Charge).is_some();
    let (n, mut fx) = real(s, ev, at);
    if matches!(ev, Event::Charge(ChargeEvent::Charging)) && charged {
        fx.push(Effect::BindContext(EpisodeKind::Charge));
    }
    (n, fx)
}

fn neutral_parks(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    if matches!(ev, Event::Gear(Gear::Neutral)) {
        return real(s, Event::Gear(Gear::Park), at);
    }
    real(s, ev, at)
}

fn end_drops_park(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    if matches!(ev, Event::Charge(ChargeEvent::End(_))) && s.episode(EpisodeKind::Charge).is_some() {
        return (ActiveEpisode::None, vec![]);
    }
    real(s, ev, at)
}

fn reopen_charge(s: ActiveEpisode, ev: Event, at: &At) -> (ActiveEpisode, Vec<Effect>) {
    if matches!(ev, Event::Charge(ChargeEvent::Charging))
        && let ActiveEpisode::Parked { park, charge: Some(_) } = &s
    {
        let mut charge = Episode::open(EpisodeKind::Charge, at.vehicle_key, at.ts);
        charge.during = true;
        return (ActiveEpisode::Parked { park: park.clone(), charge: Some(charge) }, vec![Effect::BindContext(EpisodeKind::Charge)]);
    }
    real(s, ev, at)
}

fn shapes_seen(c: &Cover) -> usize {
    c.shapes.iter().filter(|s| **s).count()
}

#[test]
fn every_sequence_up_to_bound_holds() {
    let cover = audit(real, None).expect("real reducer");
    assert_eq!(cover.sequences, sequences_up_to(BOUND));
    assert_eq!(cover.sequences, 1_111_110);
    assert_eq!(shapes_seen(&cover), 4, "None, Park, Park+charge, Driving");
}

#[test]
fn open_trip_fails_when_the_effect_is_dropped() {
    let err = audit(drop_open, Some(prop_open_trip)).expect_err("mutant");
    assert!(err.contains("property"), "{err}");
}

#[test]
fn overlap_fails_when_a_charge_bind_rides_along_with_open_trip() {
    let err = audit(overlap_effects, Some(prop_overlap)).expect_err("mutant");
    assert!(err.contains("property"), "{err}");
}

#[test]
fn close_charge_fails_when_the_effect_is_dropped() {
    let err = audit(drop_close_charge, None).expect_err("mutant");
    assert!(err.contains("CloseCharge"), "{err}");
}

#[test]
fn close_trip_fails_when_the_effect_is_dropped() {
    let err = audit(drop_close, Some(prop_close_trip)).expect_err("mutant");
    assert!(err.contains("property"), "{err}");
}

#[test]
fn bind_fails_when_an_open_charge_is_bound_again() {
    let err = audit(bind_again, Some(prop_bind)).expect_err("mutant");
    assert!(err.contains("property"), "{err}");
}

#[test]
fn charging_while_driving_fails_when_a_charge_opens() {
    let err = audit(charge_while_driving, Some(prop_charge_while_driving)).expect_err("mutant");
    assert!(err.contains("property"), "{err}");
}

#[test]
fn charge_end_fails_when_park_is_dropped() {
    let err = audit(end_drops_park, Some(prop_end_keeps_park)).expect_err("mutant");
    assert!(err.contains("property"), "{err}");
}

#[test]
fn neutral_fails_when_it_parks() {
    let err = audit(neutral_parks, None).expect_err("mutant");
    assert!(err.contains("Neutral"), "{err}");
}

#[test]
fn repeat_fails_when_charging_reopens_the_charge() {
    let err = audit(reopen_charge, None).expect_err("mutant");
    assert!(err.contains("idempotent"), "{err}");
}
