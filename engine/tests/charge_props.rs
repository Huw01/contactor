use contactor::charge::{detailed_charge_close, detailed_charge_open, frame_power_open};
use contactor::domain::ChargeEvent;
use serde_json::{Map, Value, json};

fn lcg(mut x: u64) -> impl Iterator<Item = u64> {
    std::iter::from_fn(move || {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        Some(x)
    })
}

fn samples() -> Vec<String> {
    let stems = [
        "Starting",
        "Charging",
        "Complete",
        "Stopped",
        "Disconnected",
        "NoPower",
        "Idle",
        "ClearFaults",
        "ChargeStateCharging",
        "",
        "foo",
        "NoPowerExtra",
    ];
    let mut out = Vec::new();
    for stem in stems {
        out.push(stem.to_string());
        out.push(format!("DetailedChargeState{stem}"));
    }
    let mut rand = lcg(0xC0FFEE);
    for _ in 0..300 {
        let n = (rand.next().unwrap() % 16) as usize;
        let raw: String = (0..n)
            .map(|_| ((rand.next().unwrap() % 26) as u8 + b'a') as char)
            .collect();
        out.push(raw.clone());
        out.push(format!("DetailedChargeState{raw}"));
    }
    out
}

fn consistent(open: fn(&str) -> bool, close: fn(&str) -> bool, raw: &str) -> bool {
    let o = open(raw);
    let c = close(raw);
    let parsed = ChargeEvent::parse(raw);
    !(o && c) && o == matches!(parsed, ChargeEvent::Charging) && c == matches!(parsed, ChargeEvent::End(_))
}

fn open_also_closes(raw: &str) -> bool {
    detailed_charge_open(raw) || detailed_charge_close(raw)
}

fn power_positive(v: Option<&Value>) -> bool {
    let n = v.and_then(Value::as_f64).or_else(|| v.and_then(Value::as_i64).map(|i| i as f64)).or_else(|| v.and_then(Value::as_str).and_then(|s| s.parse().ok()));
    n.is_some_and(|n| n.is_finite() && n > 0.0)
}

fn power_holds(sigs: &Map<String, Value>, open: fn(&Map<String, Value>) -> bool) -> bool {
    let expect = power_positive(sigs.get("DCChargingPower")) || power_positive(sigs.get("ACChargingPower"));
    open(sigs) == expect
}

fn map_of(dc: Option<Value>, ac: Option<Value>) -> Map<String, Value> {
    let mut m = Map::new();
    if let Some(v) = dc {
        m.insert("DCChargingPower".into(), v);
    }
    if let Some(v) = ac {
        m.insert("ACChargingPower".into(), v);
    }
    m
}

fn zero_counts_as_open(sigs: &Map<String, Value>) -> bool {
    frame_power_open(sigs) || sigs.get("DCChargingPower").and_then(Value::as_f64) == Some(0.0)
}

#[test]
fn open_and_close_match_parse_and_exclude_each_other() {
    for raw in samples() {
        assert!(consistent(detailed_charge_open, detailed_charge_close, &raw), "{raw}");
    }
}

#[test]
fn open_and_close_fail_when_both_can_be_true() {
    let raw = "Complete";
    assert!(!consistent(open_also_closes, detailed_charge_close, raw));
}

#[test]
fn frame_power_open_is_a_positive_finite_reading() {
    let mut cases = vec![
        map_of(Some(json!(1.5)), None),
        map_of(None, Some(json!(2))),
        map_of(Some(json!("3.25")), None),
        map_of(Some(json!(0.0)), None),
        map_of(Some(json!(-4.0)), Some(json!(0))),
        map_of(Some(json!("no")), None),
        map_of(None, None),
        map_of(Some(json!(f64::NAN)), Some(json!("1"))),
    ];
    let mut rand = lcg(0xA11CE);
    for _ in 0..200 {
        let u = (rand.next().unwrap() >> 11) as f64 / ((1u64 << 53) as f64);
        let n = u * 80.0 - 20.0;
        cases.push(map_of(Some(json!(n)), Some(json!(0.0))));
        cases.push(map_of(None, Some(json!(n))));
    }
    for sigs in &cases {
        assert!(power_holds(sigs, frame_power_open), "{sigs:?}");
    }
}

#[test]
fn frame_power_open_fails_when_zero_counts() {
    let sigs = map_of(Some(json!(0.0)), None);
    assert!(!power_holds(&sigs, zero_counts_as_open));
}
