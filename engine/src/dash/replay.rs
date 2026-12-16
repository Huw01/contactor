use super::statechart::{self, Observed};
use super::util::*;
use serde_json::{Map, Value, json};
use std::sync::Mutex;

const SIM_S_PER_TICK: i64 = 150;

pub struct ReplaySource {
    fx: Value,
    t0: i64,
    t1: i64,
    cursor: Mutex<i64>,
    gs: Vec<Value>,
    gs_ts: Vec<i64>,
    volts: Vec<(i64, f64)>,
}

fn i(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).unwrap_or(0)
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

impl ReplaySource {
    pub fn new(bytes: &[u8]) -> DR<Self> {
        let fx: Value = serde_json::from_slice(bytes)?;
        let (t0, t1) = (i(&fx["timeline_24h"]["from_ts"]), i(&fx["timeline_24h"]["to_ts"]));
        let mut gs: Vec<Value> = arr(&fx["gate_samples"]["samples"]).to_vec();
        gs.sort_by_key(|s| i(&s["ts"]));
        let volts = gs.iter().filter(|s| s["signal"] == "PackVoltage").filter_map(|s| Some((i(&s["ts"]), s["value_num"].as_f64()?))).collect();
        let gs_ts = gs.iter().map(|s| i(&s["ts"])).collect();
        Ok(ReplaySource { fx, t0, t1, cursor: Mutex::new(t0), gs, gs_ts, volts })
    }

    pub fn snapshot(&self) -> Value {
        let now = now_ts() as i64;
        let mut s = self.fx.clone();
        s["generated_ts"] = json!(now);
        s["generated_at"] = json!(iso_local(now));
        s["source"]["mode"] = json!("replay");
        s["source"]["synthetic"] = json!(true);
        s["source"]["replay_anchor_ts"] = self.fx["generated_ts"].clone();
        s["source"]["privacy"] = json!(false);
        s
    }

    pub fn trip_count(&self) -> usize {
        arr(&self.fx["physics_trips"]["trips"]).len()
    }

    fn soc_at(&self, t: i64) -> Option<f64> {
        for tr in arr(&self.fx["physics_trips"]["trips"]) {
            let (a, b) = (i(&tr["started_ts"]), i(&tr["ended_ts"]));
            if a <= t && t <= b {
                let ts: Vec<i64> = arr(&tr["series"]["t_s"]).iter().map(i).collect();
                let k = ts.partition_point(|x| *x <= t - a).saturating_sub(1);
                if let Some(v) = tr["series"]["soc_pct"].get(k).and_then(Value::as_f64) {
                    return Some(v);
                }
            }
        }
        for cs in arr(&self.fx["charge_sessions"]["sessions"]) {
            if i(&cs["started_ts"]) <= t && t <= i(&cs["ended_ts"]) {
                if let Some(v) = arr(&cs["samples"]).iter().filter(|s| i(&s["ts"]) <= t).filter_map(|s| s["soc_pct"].as_f64()).next_back() {
                    return Some(v);
                }
            }
        }
        self.fx["live"]["soc_pct"].as_f64()
    }

    pub fn live_tick(&self) -> (Value, Vec<Value>, Vec<Value>) {
        let (prev, c) = {
            let mut cur = self.cursor.lock().unwrap_or_else(|p| p.into_inner());
            let mut prev = *cur;
            *cur += SIM_S_PER_TICK;
            if *cur > self.t1 {
                *cur = self.t0;
                prev = self.t0 - 1;
            }
            (prev, *cur)
        };
        let ivs = arr(&self.fx["timeline_24h"]["intervals"]);
        let fallback = Value::Null;
        let iv = ivs.iter().find(|x| i(&x["start_ts"]) <= c && c < i(&x["end_ts"])).or(ivs.last()).unwrap_or(&fallback);
        let phase = iv["phase"].as_str().unwrap_or("");
        let v = self.volts[..self.volts.partition_point(|(t, _)| *t <= c)]
            .last()
            .filter(|(t, _)| c - *t < 3600)
            .map(|(_, v)| *v)
            .or_else(|| matches!(phase, "Parked" | "Driving" | "Charging").then_some(359.6));
        let band = band_of(v);
        let mut live = self.fx["live"].clone();
        for (k, val) in [
            ("ts", json!(c)),
            ("phase", iv["phase"].clone()),
            ("link", iv["link"].clone()),
            ("state_id", iv["state_id"].clone()),
            ("state_label", iv["label"].clone()),
            ("episode", iv["episode"].clone()),
            ("episode_id", iv["episode_id"].clone()),
            ("episode_started_ts", iv["start_ts"].clone()),
            ("soc_pct", json!(rnd_opt(self.soc_at(c), 1))),
            ("staleness_sec", json!(3)),
        ] {
            live[k] = val;
        }
        live["voltage_band"]["band"] = json!(band);
        live["voltage_band"]["latest_v"] = json!(v);
        live["voltage_band"]["age_sec"] = json!(v.map(|_| 3));
        live["voltage_band"]["hv_layer_ok"] = json!(v.is_some_and(|x| x >= HV_FLOOR_V));
        let o = Observed { phase, episode: iv["episode"].as_str().unwrap_or("None"), band, context: "Bound" };
        live["invariants"] = json!(statechart::eval_invariants(&o, "replay_fixture", false));
        let (lo, hi) = (self.gs_ts.partition_point(|t| *t <= prev), self.gs_ts.partition_point(|t| *t <= c));
        let gs = self.gs[lo..hi.max(lo)].iter().take(12).cloned().collect();
        let tr = arr(&self.fx["timeline_24h"]["transitions"]).iter().filter(|t| prev < i(&t["ts"]) && i(&t["ts"]) <= c).cloned().collect();
        (live, gs, tr)
    }

    pub fn drives(&self, id: Option<&str>) -> Option<Value> {
        super::drives::from_fixture(&self.fx, id)
    }

    fn home_fix(&self) -> Option<super::lab::Fix> {
        let home = &self.fx["source"]["vehicle"];
        let lat = home["home"]["lat"].as_f64()?;
        let lon = home["home"]["lon"].as_f64()?;
        let label = home["home_label"].as_str().and_then(super::lab::place_label);
        Some(super::lab::Fix { ts: i(&self.fx["live"]["ts"]), lat, lon, label })
    }

    pub fn consumer_car(&self, omit: bool) -> Value {
        let live = &self.fx["live"];
        let fix = if omit { None } else { self.home_fix() };
        super::lab::car_doc(&super::lab::CarIn {
            mode: "replay",
            synthetic: true,
            omit,
            as_of_ts: i(&live["ts"]),
            phase: live["phase"].as_str().unwrap_or("Asleep"),
            state_label: live["state_label"].as_str().unwrap_or("Asleep"),
            gear: live["gear"].as_str(),
            soc_pct: live["soc_pct"].as_f64(),
            range_km: live["range_km"].as_f64(),
            inside_temp_c: live["inside_temp_c"].as_f64(),
            outside_temp_c: live["outside_temp_c"].as_f64(),
            charging: None,
            fix,
            demo_label: Some("demo data, speed-rescaled"),
        })
    }

    pub fn consumer_charges(&self, id: Option<&str>, omit: bool) -> Option<Value> {
        let fix = self.home_fix();
        let location = super::lab::location_value(omit, fix.as_ref().map(|f| (f.lat, f.lon)), fix.as_ref().and_then(|f| f.label.clone()));
        let mut rows = Vec::new();
        for session in arr(&self.fx["charge_sessions"]["sessions"]) {
            let started = i(&session["started_ts"]);
            let alias = super::lab::charge_alias(started);
            let sid = session["session_id"].as_str().unwrap_or("");
            if let Some(want) = id {
                let ts = want.strip_prefix("c-").and_then(|s| s.parse::<i64>().ok());
                if want != sid && want != alias && ts != Some(started) {
                    continue;
                }
            }
            rows.push(super::lab::charge_view(session, &alias, location.clone(), true));
        }
        rows.reverse();
        if id.is_some() {
            return rows.into_iter().next();
        }
        Some(super::lab::envelope("replay", true, omit, "sessions", rows))
    }

    pub fn consumer_timeline(&self, days: i64, omit: bool) -> Value {
        let anchor = i(&self.fx["live"]["ts"]);
        let cutoff = anchor - days.saturating_mul(86_400);
        let mut episodes = Vec::new();
        let home_label = if omit { None } else { self.fx["source"]["vehicle"]["home_label"].as_str().and_then(super::lab::place_label) };
        for trip in arr(&self.fx["physics_trips"]["trips"]) {
            let started = i(&trip["started_ts"]);
            let ended = trip["ended_ts"].as_i64();
            if started < cutoff && ended.unwrap_or(anchor) < cutoff {
                continue;
            }
            let mut fields = Map::new();
            for key in ["distance_km", "duration_min", "wh_per_km", "top_speed_kmh", "avg_speed_kmh", "start_soc", "end_soc", "energy_source"] {
                if trip.get(key).is_some() {
                    fields.insert(key.to_string(), trip[key].clone());
                }
            }
            if trip.get("energy_used_kwh").is_some() {
                fields.insert("energy_kwh".into(), trip["energy_used_kwh"].clone());
            }
            let place = if omit { None } else { trip["destination_name"].as_str().and_then(super::lab::place_label) };
            let id = trip["trip_id"].as_str().unwrap_or("");
            let alias = super::lab::drive_alias(started);
            episodes.push(super::lab::episode(super::lab::Episode { kind: "drive", id, alias: &alias, started, ended, title: "Drive", place, fields, synthetic: true }));
        }
        for session in arr(&self.fx["charge_sessions"]["sessions"]) {
            let started = i(&session["started_ts"]);
            if started < cutoff {
                continue;
            }
            let ended = session["ended_ts"].as_i64();
            let mut fields = Map::new();
            for key in ["energy_added_kwh", "energy_source", "start_soc", "end_soc", "peak_kw", "avg_kw_raw", "avg_kw_clean", "charger_kind", "fast_charger_type", "duration_min", "preconditioned", "preheat_minutes", "outside_temp_c", "pack_temp_start_c"] {
                if session.get(key).is_some() {
                    fields.insert(key.to_string(), session[key].clone());
                }
            }
            let id = session["session_id"].as_str().unwrap_or("");
            let alias = super::lab::charge_alias(started);
            episodes.push(super::lab::episode(super::lab::Episode { kind: "charge", id, alias: &alias, started, ended, title: "Charge", place: home_label.clone(), fields, synthetic: true }));
        }
        for node in arr(&self.fx["metagraph"]["nodes"]) {
            if node["type"] != "ParkSession" {
                continue;
            }
            let started = i(&node["started_ts"]);
            let ended = node["ended_ts"].as_i64();
            if started < cutoff && ended.unwrap_or(anchor) < cutoff {
                continue;
            }
            let props = &node["props"];
            let mut fields = Map::new();
            for key in ["duration_min", "start_soc", "end_soc", "energy_drain_kwh", "included_charging"] {
                if props.get(key).is_some() {
                    fields.insert(key.to_string(), props[key].clone());
                }
            }
            let id = node["id"].as_str().unwrap_or("");
            let place = if ended.is_none() { home_label.clone() } else { None };
            let alias = super::lab::park_alias(started);
            episodes.push(super::lab::episode(super::lab::Episode { kind: "park", id, alias: &alias, started, ended, title: "Parked", place, fields, synthetic: true }));
        }
        super::lab::timeline_doc("replay", true, omit, days, episodes)
    }

    pub fn consumer_track(&self, id: &str, _omit: bool) -> super::lab::TrackOut {
        for trip in arr(&self.fx["physics_trips"]["trips"]) {
            let started = i(&trip["started_ts"]);
            let tid = trip["trip_id"].as_str().unwrap_or("");
            let alias = super::lab::drive_alias(started);
            if tid != id && alias != id {
                continue;
            }
            let series = &trip["series"];
            let lats = series["lat"].as_array().cloned().unwrap_or_default();
            let lons = series["lon"].as_array().cloned().unwrap_or_default();
            let times = series["t_s"].as_array().cloned().unwrap_or_default();
            let n = lats.len().min(lons.len());
            let mut points = Vec::new();
            for i_pt in 0..n {
                let (Some(lat), Some(lon)) = (lats[i_pt].as_f64(), lons[i_pt].as_f64()) else { continue };
                let t_s = times.get(i_pt).and_then(Value::as_f64).unwrap_or(i_pt as f64);
                points.push(super::lab::TrackPoint { lat, lon, t_s });
            }
            let kept = super::lab::kept_track(&points);
            return super::lab::TrackOut::Ready(super::lab::track_doc("replay", true, tid, &alias, &kept));
        }
        super::lab::TrackOut::Missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::assets::FIXTURE;

    #[test]
    fn replay_snapshot_is_marked_synthetic_and_keeps_its_anchor() {
        let r = ReplaySource::new(FIXTURE).map_err(|e| e.msg);
        assert!(r.is_ok());
        if let Ok(r) = r {
            let s = r.snapshot();
            assert_eq!(s["source"]["mode"], "replay");
            assert_eq!(s["source"]["synthetic"], true);
            assert_eq!(s["source"]["replay_anchor_ts"], r.fx["generated_ts"]);
            assert!(r.trip_count() >= 1);
        }
    }

    #[test]
    fn tick_windows_match_a_linear_scan_of_the_fixture() {
        let r = ReplaySource::new(FIXTURE).expect("fixture parses");
        let mut last = r.t0;
        for _ in 0..((r.t1 - r.t0) / SIM_S_PER_TICK + 3) {
            let (live, gs, _) = r.live_tick();
            let c = live["ts"].as_i64().unwrap_or(0);
            let prev = if c == r.t0 { r.t0 - 1 } else { last };
            let want: Vec<Value> = r.gs.iter().filter(|s| prev < i(&s["ts"]) && i(&s["ts"]) <= c).take(12).cloned().collect();
            assert_eq!(gs, want, "tick at {c}");
            let v = r.volts.iter().filter(|(t, _)| *t <= c && c - *t < 3600).map(|(_, v)| *v).next_back();
            if v.is_some() {
                assert_eq!(live["voltage_band"]["latest_v"], json!(v), "tick at {c}");
            }
            last = c;
        }
    }

    #[test]
    fn replay_ticks_advance_and_wrap_inside_the_fixture_window() {
        let Ok(r) = ReplaySource::new(FIXTURE) else { return };
        let mut last = 0;
        for _ in 0..((r.t1 - r.t0) / SIM_S_PER_TICK + 3) {
            let (live, _, _) = r.live_tick();
            last = live["ts"].as_i64().unwrap_or(0);
            assert!(r.t0 <= last && last <= r.t1);
            assert_eq!(live["invariants"].as_array().map(Vec::len), Some(7));
        }
        assert!(last < r.t0 + 10 * SIM_S_PER_TICK);
    }
}
