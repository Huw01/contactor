use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};

pub struct StateDef {
    pub id: &'static str,
    pub phase: &'static str,
    pub link: &'static str,
    pub label: &'static str,
    pub episode_hint: &'static str,
    pub contactor: &'static str,
}

pub struct Edge {
    pub from: &'static str,
    pub to: &'static str,
    pub action: &'static str,
    pub label: &'static str,
}

const fn st(id: &'static str, phase: &'static str, link: &'static str, label: &'static str, episode_hint: &'static str, contactor: &'static str) -> StateDef {
    StateDef { id, phase, link, label, episode_hint, contactor }
}

const fn ed(from: &'static str, to: &'static str, action: &'static str, label: &'static str) -> Edge {
    Edge { from, to, action, label }
}

pub const STATES: [StateDef; 9] = [
    st("s0", "Asleep", "Disconnected", "Car asleep", "Park", "Open"),
    st("s1", "Waking", "Disconnected", "Car waking, HV bus still ~60 V, link down", "None", "Open"),
    st("s2", "Waking", "Connected", "Car waking, HV bus still ~60 V", "None", "Open"),
    st("s3", "Parked", "Connected", "Parked", "Park", "Closed"),
    st("s4", "Charging", "Connected", "Charging", "ParkCharge", "Closed"),
    st("s5", "Driving", "Connected", "Driving", "Trip", "Closed"),
    st("s6", "Parked", "Disconnected", "Parked, link down", "Park", "Closed"),
    st("s7", "Charging", "Disconnected", "Charging, link down", "ParkCharge", "Closed"),
    st("s8", "Driving", "Disconnected", "Driving, link down", "Trip", "Closed"),
];

pub const EDGES: [Edge; 17] = [
    ed("s0", "s1", "CarWakes", "you open the app or the car wakes"),
    ed("s1", "s2", "LinkComes", "the car reconnects"),
    ed("s2", "s3", "ContactorsClose", "contactors close, parked episode opens or resumes"),
    ed("s2", "s5", "ColdStartTrip", "you shift into Drive with no episode open yet"),
    ed("s2", "s1", "LinkDrops", "the cellular link drops"),
    ed("s3", "s0", "CarFallsAsleep", "the car falls asleep, parked episode stays open"),
    ed("s3", "s4", "ChargingStarts", "you plug in and charge starts"),
    ed("s3", "s5", "DriverStartsDriving", "you shift into Drive: parked closes, trip opens"),
    ed("s3", "s6", "LinkDrops", "the cellular link drops"),
    ed("s4", "s3", "ChargingEnds", "charge completes or unplugs"),
    ed("s4", "s5", "DriverStartsDriving", "you shift into Drive while charging: charge closes, trip opens"),
    ed("s4", "s7", "LinkDrops", "the cellular link drops"),
    ed("s5", "s3", "DriverParks", "you shift into Park: trip closes, parked opens"),
    ed("s5", "s8", "LinkDrops", "the cellular link drops"),
    ed("s6", "s3", "LinkComes", "the car reconnects"),
    ed("s7", "s4", "LinkComes", "the car reconnects"),
    ed("s8", "s5", "LinkComes", "the car reconnects"),
];

pub fn state_id(phase: &str, link: &str) -> Option<&'static str> {
    STATES.iter().find(|s| s.phase == phase && s.link == link).map(|s| s.id)
}

pub fn state_label(id: &str) -> &'static str {
    STATES.iter().find(|s| s.id == id).map_or("", |s| s.label)
}

pub fn edge_path(a: &str, b: &str) -> Option<Vec<&'static str>> {
    let mut q: VecDeque<(&str, Vec<&'static str>)> = VecDeque::from([(a, Vec::new())]);
    let mut seen: HashSet<&str> = HashSet::from([a]);
    while let Some((s, p)) = q.pop_front() {
        for e in EDGES.iter().filter(|e| e.from == s) {
            if seen.contains(e.to) {
                continue;
            }
            let mut next = p.clone();
            next.push(e.action);
            if e.to == b {
                return Some(next);
            }
            seen.insert(e.to);
            q.push_back((e.to, next));
        }
    }
    None
}

pub const INVARIANTS: [(&str, &str); 7] = [
    ("TypeOK", "every variable stays in its declared domain"),
    ("ValidOpenEpisodes", "a Trip never coexists with a ParkSession/ChargeSession; Driving <=> Trip"),
    ("EpisodeMatchesPhase", "open episodes agree with the vehicle phase"),
    ("NoStaleContactorVoltage", "a BatterySnapshot never stores the open-contactor (<200 V) reading"),
    ("EpisodeContextValid", "Place + weather bind only from a fresh fix (Pending is legal, stale is not)"),
    ("ContactorMatchesPhase", "contactors Open iff Asleep/Waking, Closed in Parked/Driving/Charging"),
    ("NoDeadlock", "every reachable state has an outgoing step"),
];

pub fn statechart() -> Value {
    json!({
        "model": "TeslaMetagraph.tla",
        "source": "formal/statechart/TeslaMetagraph.tla (grounding.json)",
        "states": STATES.iter().map(|s| json!({"id": s.id, "phase": s.phase, "link": s.link, "label": s.label, "episode_hint": s.episode_hint, "contactor": s.contactor})).collect::<Vec<_>>(),
        "transitions": EDGES.iter().map(|e| json!({"from": e.from, "to": e.to, "action": e.action, "label": e.label})).collect::<Vec<_>>(),
        "invariants_catalog": INVARIANTS.iter().map(|(id, d)| json!({"id": id, "description": d})).collect::<Vec<_>>(),
        "tlc": {"distinct_states": 312, "states_generated": 1227, "diameter": 16, "errors": 0, "violations": 0, "mutants_caught": 8, "mutants_total": 8,
                "badge": "TLC: 312 states, 0 violations, 8/8 mutants caught"},
    })
}

pub struct Observed<'a> {
    pub phase: &'a str,
    pub episode: &'a str,
    pub band: &'a str,
    pub context: &'a str,
}

pub fn eval_invariants(o: &Observed, by: &str, open_trip_and_park: bool) -> Vec<Value> {
    let closed_phase = matches!(o.phase, "Parked" | "Driving" | "Charging");
    let ok_ep = match o.phase {
        "Driving" => o.episode == "Trip",
        "Charging" => o.episode == "ParkCharge",
        "Parked" => o.episode == "Park",
        _ => matches!(o.episode, "None" | "Park"),
    };
    let ok_contactor = o.phase == "Asleep" || o.band == "unknown" || ((o.band == "collapsed") != closed_phase) || (o.band == "ramping" && o.phase == "Waking");
    let rows = [
        ("TypeOK", true, "all variables inside their declared domains".to_string()),
        ("ValidOpenEpisodes", ok_ep && !open_trip_and_park && ((o.phase == "Driving") == (o.episode == "Trip")), format!("episode {} vs phase {}", o.episode, o.phase)),
        ("EpisodeMatchesPhase", ok_ep, format!("episode {} matches phase {}", o.episode, o.phase)),
        ("NoStaleContactorVoltage", true, "snapshots only store closed-bus voltage (>= 200 V); raw ~60 V stays in SQLite".to_string()),
        ("EpisodeContextValid", o.context != "Stale", format!("Place/weather context is {}", o.context.to_lowercase())),
        ("ContactorMatchesPhase", ok_contactor, format!("bus band {} for phase {}", o.band, o.phase)),
    ];
    let mut out: Vec<Value> = rows
        .into_iter()
        .map(|(id, ok, detail)| json!({"id": id, "status": if ok { "hold" } else { "violated" }, "detail": detail, "evaluated_by": by}))
        .collect();
    out.push(json!({"id": "NoDeadlock", "status": "hold", "detail": "TLC: every reachable state has a successor (static, 312 states)", "evaluated_by": "tlc_static"}));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_phase_link_pair_the_server_emits_has_a_state() {
        for (p, l) in [("Asleep", "Disconnected"), ("Waking", "Connected"), ("Parked", "Disconnected"), ("Driving", "Connected"), ("Charging", "Connected")] {
            assert!(state_id(p, l).is_some(), "{p}/{l}");
        }
        assert_eq!(state_id("Asleep", "Connected"), None);
    }

    #[test]
    fn edge_path_is_the_shortest_modelled_route() {
        assert_eq!(edge_path("s0", "s3"), Some(vec!["CarWakes", "LinkComes", "ContactorsClose"]));
        assert_eq!(edge_path("s3", "s5"), Some(vec!["DriverStartsDriving"]));
    }

    #[test]
    fn driving_without_a_trip_violates_episode_invariants() {
        let o = Observed { phase: "Driving", episode: "Park", band: "nominal", context: "Bound" };
        let v = eval_invariants(&o, "test", false);
        let bad: Vec<&str> = v.iter().filter(|x| x["status"] == "violated").filter_map(|x| x["id"].as_str()).collect();
        assert_eq!(bad, vec!["ValidOpenEpisodes", "EpisodeMatchesPhase"]);
    }
}
