use super::util::*;
use crate::domain::round_ties_even;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub const MASS: f64 = 2000.0;
pub const CDA_PRIOR: f64 = 0.58;
pub const CRR_PRIOR: f64 = 0.0095;
pub const STACK_CRR: f64 = 0.0092;
pub const GRAV: f64 = 9.81;
pub const RHO_REF: f64 = 1.225;
pub const ETA: f64 = 0.90;
pub const ETA_REGEN: f64 = 0.82;
pub const BASE_AUX_W: f64 = 350.0;
const HVAC_ON_W: f64 = 1800.0;
const HVAC_PRE_W: f64 = 3500.0;
const PACK_HEAT_W: f64 = 2500.0;
const STACK_CRUISE_KMH: f64 = 95.0;

pub fn hvac_leaf(state: &str) -> &str {
    let s = state.trim();
    s.strip_prefix("HvacPowerState").unwrap_or(s)
}

pub fn hvac_heating(state: &str) -> bool {
    on_txt(Some(state))
}

pub fn est_aux_w(hvac: &str, heater: bool) -> f64 {
    let w = BASE_AUX_W
        + match hvac_leaf(hvac) {
            "On" | "OverheatProtect" => HVAC_ON_W,
            "Precondition" => HVAC_PRE_W,
            _ => 0.0,
        };
    w + if heater { PACK_HEAT_W } else { 0.0 }
}

#[derive(Clone, Debug, Default)]
pub struct Trace {
    pub t: Vec<f64>,
    pub v: Vec<f64>,
    pub p: Vec<f64>,
    pub h: Vec<f64>,
    pub rho: Vec<f64>,
    pub vw: Vec<f64>,
    pub hvac: Vec<String>,
    pub heat: Vec<bool>,
    pub lat: Vec<f64>,
    pub lon: Vec<f64>,
    pub soc: Vec<Option<f64>>,
    pub pack_temp: Option<Vec<Option<f64>>>,
}

pub fn decompose(tr: &Trace, hv: &[f64]) -> (Option<Value>, f64) {
    let (t, v, p, h, rho_s, vw_s) = (&tr.t, &tr.v, &tr.p, &tr.h, &tr.rho, &tr.vw);
    let n = t.len();
    if n < 3 {
        return (None, 0.0);
    }
    let dist = fsum((1..n).map(|i| (v[i] + v[i - 1]) / 2.0 * (t[i] - t[i - 1]))) / 1000.0;
    if dist < 0.5 {
        return (None, dist);
    }
    let (crr, cda) = (CRR_PRIOR, CDA_PRIOR);
    let (mut roll, mut aero_ref, mut dens, mut wind, mut gk, mut hvac, mut tot, mut pos, mut neg, mut capt) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for i in 1..n {
        let dt = t[i] - t[i - 1];
        if dt <= 0.0 || dt > 120.0 {
            continue;
        }
        let vm = (v[i] + v[i - 1]) / 2.0;
        let rho = (rho_s[i] + rho_s[i - 1]) / 2.0;
        let vw = (vw_s[i] + vw_s[i - 1]) / 2.0;
        let pm = (p[i] + p[i - 1]) / 2.0;
        let va = vm + vw;
        let r_roll = crr * MASS * GRAV * vm * dt;
        let a_ref = 0.5 * RHO_REF * cda * vm.powf(3.0) * dt;
        let a_dens = 0.5 * (rho - RHO_REF) * cda * vm.powf(3.0) * dt;
        let a_tot = 0.5 * rho * cda * va * va.abs() * vm * dt;
        let g = MASS * GRAV * (h[i] - h[i - 1]) + 0.5 * MASS * (v[i].powf(2.0) - v[i - 1].powf(2.0));
        let ew = r_roll + a_tot + g;
        roll += r_roll;
        aero_ref += a_ref;
        dens += a_dens;
        wind += a_tot - a_ref - a_dens;
        gk += g;
        hvac += (hv[i] + hv[i - 1]) / 2.0 * dt;
        tot += pm * dt;
        if ew >= 0.0 {
            pos += ew;
        } else {
            neg += -ew;
        }
        if pm < 0.0 {
            capt += -pm * dt;
        }
    }
    let avail = ETA_REGEN * neg;
    let refused = (avail - capt).max(0.0);
    let loss = pos * (1.0 / ETA - 1.0) + neg * (1.0 - ETA_REGEN) + refused;
    let k = 1.0 / 3600.0 / dist;
    let (rolling, still, dens_d, wind_d, heat, grade, drive, total) = (roll * k, aero_ref * k, dens * k, wind * k, hvac * k, gk * k, loss * k, tot * k);
    let residual = total - (rolling + still + dens_d + wind_d + heat + grade + drive);
    let cold = if avail > 1.0 { Some(100.0 * capt / avail) } else { None };
    let d = json!({
        "rolling": round_ties_even(rolling, 2), "aero_still_air_ref": round_ties_even(still, 2), "aero_air_density_delta": round_ties_even(dens_d, 2), "aero_headwind_delta": round_ties_even(wind_d, 2),
        "hvac_pack_heat": round_ties_even(heat, 2), "grade_kinetic_net": round_ties_even(grade, 2), "drivetrain_regen_loss": round_ties_even(drive, 2), "total_wh_km": round_ties_even(total, 2),
        "residual_wh_km": round_ties_even(residual, 2), "regen_refused_wh_km": round_ties_even(refused * k, 2), "cold_regen_capture_pct": rnd_opt(cold, 2),
    });
    (Some(d), dist)
}

fn linfit(xs: &[f64], ys: &[f64]) -> Option<(f64, f64, f64)> {
    let n = xs.len();
    if n < 3 {
        return None;
    }
    let nf = n as f64;
    let (mx, my) = (fsum(xs.iter().copied()) / nf, fsum(ys.iter().copied()) / nf);
    let sxx = fsum(xs.iter().map(|x| (x - mx).powf(2.0)));
    if sxx < 1e-9 {
        return None;
    }
    let b = fsum(xs.iter().zip(ys).map(|(x, y)| (x - mx) * (y - my))) / sxx;
    let a = my - b * mx;
    let sst = fsum(ys.iter().map(|y| (y - my).powf(2.0)));
    let sse = fsum(xs.iter().zip(ys).map(|(x, y)| (y - (a + b * x)).powf(2.0)));
    Some((a, b, if sst > 1e-9 { 1.0 - sse / sst } else { 0.0 }))
}

struct PvPoint {
    v_kmh: f64,
    v2: f64,
    va2: f64,
    p_over_v: f64,
    heater: bool,
}

pub fn pv_and_fit(tr: &Trace) -> (Vec<Value>, Value) {
    let (t, v, p, h) = (&tr.t, &tr.v, &tr.p, &tr.h);
    let mut pts: Vec<PvPoint> = Vec::new();
    let mut rej = 0;
    for i in 1..t.len().saturating_sub(1) {
        let dt = t[i + 1] - t[i - 1];
        if dt <= 0.0 {
            continue;
        }
        let vm = v[i];
        let a = (v[i + 1] - v[i - 1]) / dt;
        let ds = vm * dt;
        let grade = if ds > 1.0 { (h[i + 1] - h[i - 1]) / ds } else { 9.0 };
        if !(19.4..=33.4).contains(&vm) || a.abs() > 0.15 || grade.abs() > 0.005 {
            if vm > 5.0 {
                rej += 1;
            }
            continue;
        }
        let heater = hvac_heating(&tr.hvac[i]) || tr.heat[i];
        let va = vm + tr.vw[i];
        pts.push(PvPoint {
            v_kmh: round_ties_even(vm * 3.6, 1),
            v2: round_ties_even(vm * vm, 1),
            va2: round_ties_even(va * va.abs(), 1),
            p_over_v: round_ties_even((p[i] - BASE_AUX_W) / vm - (MASS * a + MASS * GRAV * grade) / ETA, 1),
            heater,
        });
    }
    let rho_m = mean(&tr.rho).unwrap_or(1.25);
    let solve = |sel: &[&PvPoint]| -> (Option<f64>, Option<f64>, Option<f64>) {
        let xs: Vec<f64> = sel.iter().map(|p| p.va2).collect();
        let ys: Vec<f64> = sel.iter().map(|p| p.p_over_v).collect();
        match linfit(&xs, &ys) {
            Some((a, b, r2)) => (Some(2.0 * b * ETA / rho_m), Some(a * ETA / (MASS * GRAV)), Some(r2)),
            None => (None, None, None),
        }
    };
    let clean: Vec<&PvPoint> = pts.iter().filter(|p| !p.heater).collect();
    let all: Vec<&PvPoint> = pts.iter().collect();
    let (cda_c, crr_c, r2_c) = solve(&clean);
    let (cda_a, crr_a, _) = solve(&all);
    let quality = if clean.len() < 10 || cda_c.is_none() {
        "insufficient"
    } else if clean.len() >= 30 && r2_c.unwrap_or(0.0) >= 0.6 {
        "good"
    } else {
        "weak"
    };
    let bias = match (crr_a, crr_c) {
        (Some(a), Some(c)) if a != 0.0 && c != 0.0 && c.abs() > 1e-6 => Some((a - c) / c * 100.0),
        _ => None,
    };
    let fit = json!({
        "cda_m2": rnd_opt(cda_c, 3), "crr": rnd_opt(crr_c, 5), "r2": rnd_opt(r2_c, 3), "n_clean": clean.len(), "n_heater_tagged": pts.len() - clean.len(),
        "n_rejected": rej, "quality": quality, "all_points_cda_m2": rnd_opt(cda_a, 3), "all_points_crr": rnd_opt(crr_a, 5), "heater_bias_pct_crr": rnd_opt(bias, 1),
    });
    let out = pts
        .iter()
        .map(|p| json!({"v_kmh": p.v_kmh, "v2_ms2": p.v2, "va2_ms2": p.va2, "p_over_v_n": p.p_over_v, "heater_on": p.heater, "clean": !p.heater}))
        .collect();
    (out, fit)
}

pub fn model_stack_wh_km(temp_c: f64) -> Value {
    let (v_kmh, headwind_kmh) = (STACK_CRUISE_KMH, 0.0);
    let v = v_kmh / 3.6;
    let rho = 101000.0 / (287.05 * (temp_c + 273.15));
    let crr = STACK_CRR * (1.0 + 0.0075 * (15.0 - temp_c).max(0.0));
    let va = v + headwind_kmh / 3.6;
    let roll = crr * MASS * GRAV / 3.6;
    let aero = 0.5 * rho * CDA_PRIOR * va * va.abs() / 3.6;
    let heat = (BASE_AUX_W + ((18.0 - temp_c) / 38.0).clamp(0.0, 1.0) * 3200.0) / v_kmh + ((5.0 - temp_c) / 25.0).clamp(0.0, 1.0) * 700.0 / v_kmh;
    let cold = ((10.0 - temp_c) / 30.0).max(0.0) * 6.0;
    let drive = (roll + aero) * (1.0 / ETA - 1.0) + cold;
    json!({
        "temp_c": temp_c, "rolling_wh_km": round_ties_even(roll / ETA, 1), "aero_wh_km": round_ties_even(aero / ETA, 1), "hvac_pack_heat_wh_km": round_ties_even(heat, 1),
        "drivetrain_regen_loss_wh_km": round_ties_even(drive - (roll + aero) * (1.0 / ETA - 1.0), 1),
        "total_wh_km": round_ties_even((roll + aero) / ETA + heat + cold, 1),
    })
}

pub fn local_hour_rush(ts: i64) -> &'static str {
    let d = local(ts);
    let h = d.hour() as f64 + d.minute() as f64 / 60.0;
    if is_weekday(d.weekday()) && ((6.5..9.5).contains(&h) || (15.5..18.5).contains(&h)) { "rush" } else { "offpeak" }
}

pub fn heading_dir(a: Option<(f64, f64)>, b: Option<(f64, f64)>) -> &'static str {
    let (Some(a), Some(b)) = (a, b) else { return "other" };
    let br = bearing_deg(a, b);
    if (135.0..=225.0).contains(&br) {
        "southbound"
    } else if br >= 315.0 || br <= 45.0 {
        "northbound"
    } else {
        "other"
    }
}

pub fn route_key(a: Option<(f64, f64)>, b: Option<(f64, f64)>, dest: Option<&str>) -> String {
    let s = match (a, b) {
        (Some(a), Some(b)) => {
            let tail = dest.filter(|d| !d.is_empty()).map_or_else(|| format!("{:.2},{:.2}", b.0, b.1), str::to_string);
            format!("{:.2},{:.2}>{tail}", a.0, a.1)
        }
        _ => "unknown".to_string(),
    };
    format!("rk-{}", &sha1_hex(s.as_bytes())[..8])
}

#[derive(Clone, Debug, Default)]
pub struct TripMeta {
    pub avg_temp_c: Option<f64>,
    pub destination_name: Option<String>,
    pub weather_obs_count: usize,
    pub planned_arrival_energy_pct: Option<f64>,
    pub last_arrival_energy_pct: Option<f64>,
    pub planned_distance_km: Option<f64>,
    pub planned_duration_min: Option<f64>,
    pub energy: crate::energy::EnergyVerdict,
    pub wake_frames_quarantined: usize,
}

#[derive(Clone, Debug)]
pub struct Raw {
    pub cum_km: Vec<f64>,
    pub trace: Trace,
    pub temp: Option<f64>,
    pub trip_id: String,
    pub started_ts: i64,
    pub distance_km: f64,
    pub heading_dir: &'static str,
    pub rush_bucket: &'static str,
}

pub fn build_physics_trip(trip_id: &str, t0: i64, tr: Trace, meta: &TripMeta) -> (Value, Raw) {
    let n = tr.t.len();
    let hv: Vec<f64> = (0..n).map(|i| est_aux_w(&tr.hvac[i], tr.heat[i])).collect();
    let (dec, dist) = decompose(&tr, &hv);
    let (pts, fit) = pv_and_fit(&tr);
    let (t, v, p) = (&tr.t, &tr.v, &tr.p);
    let e_kwh = meta.energy.kwh;
    let dur = if n > 1 { (t[n - 1] - t[0]) / 60.0 } else { 0.0 };
    let mut track = Vec::new();
    let mut last: Option<(f64, f64)> = None;
    for (&la, &lo) in tr.lat.iter().zip(&tr.lon) {
        if last.is_none_or(|l| haversine_m(l, (la, lo)) >= 150.0) {
            track.push(json!({"lat": round_ties_even(la, 5), "lon": round_ties_even(lo, 5)}));
            last = Some((la, lo));
        }
    }
    let a = tr.lat.first().zip(tr.lon.first()).map(|(x, y)| (*x, *y));
    let b = tr.lat.last().zip(tr.lon.last()).map(|(x, y)| (*x, *y));
    let soc_first = tr.soc.first().copied().flatten();
    let soc_last = tr.soc.last().copied().flatten();
    let nf = n as f64;
    let rush = local_hour_rush(t0);
    let heading = heading_dir(a, b);
    let dest = meta.destination_name.as_deref();
    let ended = t0 as f64 + t.last().copied().unwrap_or(0.0);
    let mut trip = json!({
        "trip_id": trip_id, "started_ts": t0, "ended_ts": ended as i64, "distance_km": round_ties_even(dist, 2), "duration_min": round_ties_even(dur, 1),
        "start_soc": rnd_opt(soc_first, 1), "end_soc": rnd_opt(soc_last, 1),
        "energy_used_kwh": rnd_opt(e_kwh, 3), "wh_per_km": rnd_opt(super::ingest::per_km(e_kwh, dist), 1),
        "avg_speed_kmh": if dur > 0.0 { Some(round_ties_even(dist / (dur / 60.0), 1)) } else { None }, "avg_temp_c": meta.avg_temp_c,
        "avg_headwind_kmh": if n > 0 { Some(round_ties_even(fsum(tr.vw.iter().copied()) / nf * 3.6, 2)) } else { None },
        "avg_air_density_kg_m3": if n > 0 { Some(round_ties_even(fsum(tr.rho.iter().copied()) / nf, 4)) } else { None },
        "planned_arrival_energy_pct": meta.planned_arrival_energy_pct, "last_arrival_energy_pct": meta.last_arrival_energy_pct,
        "planned_distance_km": meta.planned_distance_km, "planned_duration_min": meta.planned_duration_min, "destination_name": dest,
        "weather_obs_count": meta.weather_obs_count, "rush_bucket": rush, "route_key": route_key(a, b, dest),
        "heading_dir": heading, "synthetic": false, "decomposition": dec, "fit": fit, "track": track,
        "pv_points": pts,
        "series": {
            "t_s": t.iter().map(|x| *x as i64).collect::<Vec<_>>(),
            "speed_kmh": v.iter().map(|x| round_ties_even(x * 3.6, 1)).collect::<Vec<_>>(),
            "power_kw": p.iter().map(|x| round_ties_even(x / 1000.0, 2)).collect::<Vec<_>>(),
            "elevation_m": tr.h.iter().map(|x| round_ties_even(*x, 1)).collect::<Vec<_>>(),
            "soc_pct": tr.soc.iter().map(|s| rnd_opt(*s, 1)).collect::<Vec<_>>(),
            "heater_on": (0..n).map(|i| hvac_heating(&tr.hvac[i]) || tr.heat[i]).collect::<Vec<_>>(),
            "lat": tr.lat.iter().map(|x| round_ties_even(*x, 5)).collect::<Vec<_>>(),
            "lon": tr.lon.iter().map(|x| round_ties_even(*x, 5)).collect::<Vec<_>>(),
        },
    });
    if let Some(m) = trip.as_object_mut() {
        meta.energy.insert_into(m);
        m.insert("wake_frames_quarantined".into(), json!(meta.wake_frames_quarantined));
    }
    let mut cum = vec![0.0];
    for i in 1..n {
        let prev = cum[i - 1];
        cum.push(prev + (v[i] + v[i - 1]) / 2.0 * (t[i] - t[i - 1]) / 1000.0);
    }
    let raw = Raw { cum_km: cum, temp: meta.avg_temp_c, trip_id: trip_id.to_string(), started_ts: t0, distance_km: round_ties_even(dist, 2), heading_dir: heading, rush_bucket: rush, trace: tr };
    (trip, raw)
}

struct Cell {
    e: f64,
    d: f64,
    lat: Vec<f64>,
    lon: Vec<f64>,
}

struct Pass {
    trip_id: String,
    bucket: &'static str,
    temp_c: Option<f64>,
    wh_per_km: f64,
    lat: f64,
    lon: f64,
}

type CellGroups = Vec<((String, &'static str), BTreeMap<i64, Vec<Pass>>)>;

pub fn repeat_cells(raws: &[Raw]) -> Vec<Value> {
    let mut groups: CellGroups = Vec::new();
    for rw in raws {
        if rw.distance_km < 3.0 || rw.trace.lat.is_empty() {
            continue;
        }
        let tr = &rw.trace;
        let gkey = (format!("{:.2},{:.2}", tr.lat[0], tr.lon[0]), rw.heading_dir);
        let mut cells: BTreeMap<i64, Cell> = BTreeMap::new();
        for i in 1..tr.t.len() {
            let k = rw.cum_km[i] as i64;
            let c = cells.entry(k).or_insert_with(|| Cell { e: 0.0, d: 0.0, lat: Vec::new(), lon: Vec::new() });
            let dt = tr.t[i] - tr.t[i - 1];
            c.e += (tr.p[i] + tr.p[i - 1]) / 2.0 * dt / 3600.0;
            c.d += rw.cum_km[i] - rw.cum_km[i - 1];
            c.lat.push(tr.lat[i]);
            c.lon.push(tr.lon[i]);
        }
        let pos = match groups.iter().position(|(g, _)| *g == gkey) {
            Some(p) => p,
            None => {
                groups.push((gkey, BTreeMap::new()));
                groups.len() - 1
            }
        };
        let g = &mut groups[pos].1;
        for (k, c) in cells {
            if c.d < 0.6 {
                continue;
            }
            g.entry(k).or_default().push(Pass {
                trip_id: rw.trip_id.clone(),
                bucket: rw.rush_bucket,
                temp_c: rw.temp,
                wh_per_km: round_ties_even(c.e / c.d, 1),
                lat: fsum(c.lat.iter().copied()) / c.lat.len() as f64,
                lon: fsum(c.lon.iter().copied()) / c.lon.len() as f64,
            });
        }
    }
    let mut out = Vec::new();
    for ((gk, hd), g) in &groups {
        for (k, ps) in g {
            if ps.len() < 2 {
                continue;
            }
            let rush: Vec<f64> = ps.iter().filter(|p| p.bucket == "rush").map(|p| p.wh_per_km).collect();
            let off: Vec<f64> = ps.iter().filter(|p| p.bucket == "offpeak").map(|p| p.wh_per_km).collect();
            let (mr, mo) = (mean(&rush), mean(&off));
            let temps: Vec<f64> = ps.iter().filter_map(|p| p.temp_c).collect();
            let np = ps.len() as f64;
            let delta = match (mr, mo) {
                (Some(r), Some(o)) if o != 0.0 => rnd_opt(Some((r - o) / o * 100.0), 1),
                _ => None,
            };
            let temp_delta = if temps.len() >= 2 {
                let hi = temps.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let lo = temps.iter().copied().fold(f64::INFINITY, f64::min);
                Some(round_ties_even(hi - lo, 1))
            } else {
                None
            };
            out.push(json!({
                "cell_id": format!("{}-{}-{:03}", &sha1_hex(gk.as_bytes())[..6], &hd[..1], k), "heading_dir": hd, "km_index": k,
                "center": {"lat": round_ties_even(fsum(ps.iter().map(|p| p.lat)) / np, 5), "lon": round_ties_even(fsum(ps.iter().map(|p| p.lon)) / np, 5)}, "n_passes": ps.len(),
                "passes": ps.iter().map(|p| json!({"trip_id": p.trip_id, "bucket": p.bucket, "temp_c": p.temp_c, "wh_per_km": p.wh_per_km})).collect::<Vec<_>>(),
                "mean_rush_wh_km": rnd_opt(mr, 1), "mean_offpeak_wh_km": rnd_opt(mo, 1), "delta_pct": delta, "temp_delta_c": temp_delta,
            }));
        }
    }
    out
}

pub struct RegenWindow {
    pub ts: i64,
    pub pack_temp_c: f64,
    pub available_kw: f64,
    pub captured_kw: f64,
    pub capture_pct: f64,
}

impl RegenWindow {
    pub fn to_json(&self) -> Value {
        json!({"ts": self.ts, "pack_temp_c": self.pack_temp_c, "soc_pct": null, "regen_available_kw": self.available_kw,
               "regen_captured_kw": self.captured_kw, "capture_pct": self.capture_pct})
    }
}

pub fn regen_windows(raws: &[Raw]) -> Vec<RegenWindow> {
    let win_s = 300.0;
    let mut wins = Vec::new();
    for rw in raws {
        let tr = &rw.trace;
        let Some(pt) = &tr.pack_temp else { continue };
        let (t, p, v, h) = (&tr.t, &tr.p, &tr.v, &tr.h);
        let mut acc: BTreeMap<i64, (f64, f64, Vec<f64>)> = BTreeMap::new();
        for i in 1..t.len() {
            let dt = t[i] - t[i - 1];
            if dt <= 0.0 || dt > 120.0 {
                continue;
            }
            let vm = (v[i] + v[i - 1]) / 2.0;
            let rho = (tr.rho[i] + tr.rho[i - 1]) / 2.0;
            let va = vm + (tr.vw[i] + tr.vw[i - 1]) / 2.0;
            let ew = (CRR_PRIOR * MASS * GRAV * vm + 0.5 * rho * CDA_PRIOR * va * va.abs() * vm) * dt + MASS * GRAV * (h[i] - h[i - 1]) + 0.5 * MASS * (v[i].powf(2.0) - v[i - 1].powf(2.0));
            let pm = (p[i] + p[i - 1]) / 2.0;
            let w = acc.entry((t[i] / win_s).floor() as i64).or_insert((0.0, 0.0, Vec::new()));
            if ew < 0.0 {
                w.0 += -ew * ETA_REGEN;
            }
            if pm < 0.0 {
                w.1 += -pm * dt;
            }
            if let Some(x) = pt[i] {
                w.2.push(x);
            }
        }
        for (k, (av, cap, pts)) in acc {
            if av < 5e4 || pts.is_empty() {
                continue;
            }
            let used = cap.min(av);
            wins.push(RegenWindow {
                ts: (rw.started_ts as f64 + k as f64 * win_s) as i64,
                pack_temp_c: round_ties_even(fsum(pts.iter().copied()) / pts.len() as f64, 1),
                available_kw: round_ties_even(av / win_s / 1000.0, 2),
                captured_kw: round_ties_even(used / win_s / 1000.0, 2),
                capture_pct: round_ties_even(100.0 * used / av, 1),
            });
        }
    }
    wins
}

pub const BANDS: [(i64, i64); 5] = [(-30, -10), (-10, 0), (0, 10), (10, 20), (20, 50)];

pub fn regen_bands(wins: &[RegenWindow]) -> Vec<Value> {
    BANDS
        .iter()
        .map(|&(a, b)| {
            let ws: Vec<&RegenWindow> = wins.iter().filter(|w| a as f64 <= w.pack_temp_c && w.pack_temp_c < b as f64).collect();
            let av = fsum(ws.iter().map(|w| w.available_kw));
            let pct = if av > 0.0 { Some(round_ties_even(100.0 * fsum(ws.iter().map(|w| w.captured_kw)) / av, 1)) } else { None };
            json!({"band": format!("{a}..{b} C"), "from_c": a as f64, "to_c": b as f64, "n": ws.len(), "capture_pct": pct})
        })
        .collect()
}

pub fn resistance_bands(rows: &[(f64, f64, Option<f64>)]) -> Vec<Value> {
    let mut by: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    for pair in rows.windows(2) {
        let ((v0, i0, _), (v1, i1, t1)) = (pair[0], pair[1]);
        let Some(t1) = t1 else { continue };
        if v0.min(v1) < HV_FLOOR_V || (i1 - i0).abs() < 15.0 {
            continue;
        }
        let band = BANDS.iter().position(|&(a, b)| a as f64 <= t1 && t1 < b as f64).unwrap_or(4);
        by.entry(band).or_default().push((v1 - v0) / (i1 - i0) * 1000.0);
    }
    BANDS
        .iter()
        .enumerate()
        .map(|(i, &(a, b))| {
            let mut xs = by.get(&i).cloned().unwrap_or_default();
            xs.sort_by(f64::total_cmp);
            json!({"band": format!("{a}..{b} C"), "mohm": xs.get(xs.len() / 2).map(|m| round_ties_even(*m, 1)), "n": xs.len()})
        })
        .collect()
}

fn fv(v: &Value, k: &str) -> Option<f64> {
    v.get(k).and_then(Value::as_f64)
}

fn truthy(x: Option<f64>) -> Option<f64> {
    x.filter(|v| *v != 0.0)
}

pub fn trip_vs_baseline(t: &Value, all: &[Value]) -> Value {
    let (tid, thd, tstart) = (&t["trip_id"], &t["heading_dir"], t["started_ts"].as_i64().unwrap_or(0));
    let tdist = fv(t, "distance_km").unwrap_or(0.0);
    let ttemp = fv(t, "avg_temp_c");
    let peers: Vec<&Value> = all
        .iter()
        .filter(|p| {
            p["trip_id"] != *tid
                && p["heading_dir"] == *thd
                && truthy(fv(p, "wh_per_km")).is_some()
                && ttemp.is_some()
                && fv(p, "avg_temp_c").is_some()
                && p["started_ts"].as_i64().unwrap_or(0) < tstart
                && (fv(p, "distance_km").unwrap_or(0.0) - tdist).abs() <= 5f64.max(0.2 * tdist)
        })
        .collect();
    let (mut bw, mut dp, mut adj, mut vd, mut kind) = (None, None, None, "no_baseline", "none");
    if let (false, Some(w), Some(tt)) = (peers.is_empty(), truthy(fv(t, "wh_per_km")), ttemp) {
        let n = peers.len() as f64;
        let b = fsum(peers.iter().filter_map(|p| fv(p, "wh_per_km"))) / n;
        let bt = fsum(peers.iter().filter_map(|p| fv(p, "avg_temp_c"))) / n;
        let d = (w - b) / b * 100.0;
        let stack = |x: f64| fv(&model_stack_wh_km(x), "total_wh_km").unwrap_or(0.0);
        let a = ((w - b) - (stack(tt) - stack(bt))) / b * 100.0;
        vd = if peers.len() < 3 {
            "thin_baseline"
        } else if a < -7.0 {
            "better"
        } else if a > 7.0 {
            "worse"
        } else {
            "typical"
        };
        kind = "same_route_history";
        bw = Some(b);
        dp = Some(d);
        adj = Some(a);
    }
    json!({
        "trip_id": t["trip_id"], "started_ts": t["started_ts"], "ended_ts": t["ended_ts"], "route_key": t["route_key"], "destination_name": t["destination_name"],
        "distance_km": t["distance_km"], "duration_min": t["duration_min"], "wh_per_km": t["wh_per_km"], "avg_temp_c": t["avg_temp_c"], "baseline_wh_per_km": rnd_opt(bw, 1),
        "baseline_n": peers.len(), "baseline_kind": kind, "delta_pct": rnd_opt(dp, 1), "temp_adjusted_delta_pct": rnd_opt(adj, 1), "verdict": vd,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cruise(n: usize, heater: bool) -> Trace {
        let mut tr = Trace::default();
        for i in 0..n {
            tr.t.push(i as f64 * 10.0);
            tr.v.push(27.0 + if i % 2 == 0 { 0.4 } else { -0.4 } * (i % 5) as f64 / 5.0);
            tr.p.push(18000.0 + 900.0 * (i % 7) as f64);
            tr.h.push(0.0);
            tr.rho.push(1.27);
            tr.vw.push(0.0);
            tr.hvac.push(if heater { "On".into() } else { "Off".into() });
            tr.heat.push(heater);
            tr.lat.push(45.5 + i as f64 * 0.002);
            tr.lon.push(-73.6);
            tr.soc.push(Some(80.0 - i as f64 * 0.05));
        }
        tr
    }

    #[test]
    fn proto_hvac_names_match_the_short_estimates_and_leave_the_clean_fit() {
        assert!(!hvac_heating("HvacPowerStateOff"));
        assert!(hvac_heating("HvacPowerStateOn"));
        assert!(hvac_heating("HvacPowerStatePrecondition"));
        assert!(!hvac_heating("Off"));
        assert_eq!(est_aux_w("HvacPowerStateOn", false), est_aux_w("On", false));
        assert_eq!(est_aux_w("HvacPowerStatePrecondition", false), est_aux_w("Precondition", false));
        assert_eq!(est_aux_w("HvacPowerStateOverheatProtect", false), est_aux_w("OverheatProtect", false));
        assert_eq!(est_aux_w("HvacPowerStateOff", true), est_aux_w("Off", true));
        assert_eq!(est_aux_w("Off", false), BASE_AUX_W);
        let mut tr = cruise(40, false);
        for s in &mut tr.hvac {
            *s = "HvacPowerStateOn".into();
        }
        let (_, fit) = pv_and_fit(&tr);
        assert_eq!(fit["n_clean"], 0);
        for s in &mut tr.hvac {
            *s = "HvacPowerStateOff".into();
        }
        tr.heat.fill(false);
        let (_, fit) = pv_and_fit(&tr);
        assert!(fit["n_clean"].as_u64().unwrap_or(0) > 0);
    }

    #[test]
    fn heater_ticks_are_tagged_and_kept_out_of_the_clean_fit() {
        let (pts, fit) = pv_and_fit(&cruise(60, true));
        assert!(!pts.is_empty());
        assert_eq!(fit["n_clean"], 0);
        assert_eq!(fit["quality"], "insufficient");
    }

    #[test]
    fn decomposition_terms_sum_to_the_measured_total() {
        let tr = cruise(60, false);
        let hv = vec![BASE_AUX_W; tr.t.len()];
        let (d, dist) = decompose(&tr, &hv);
        let d = d.unwrap_or_default();
        assert!(dist > 10.0);
        let parts = ["rolling", "aero_still_air_ref", "aero_air_density_delta", "aero_headwind_delta", "hvac_pack_heat", "grade_kinetic_net", "drivetrain_regen_loss", "residual_wh_km"];
        let sum = fsum(parts.iter().filter_map(|k| d[*k].as_f64()));
        assert!((sum - d["total_wh_km"].as_f64().unwrap_or(0.0)).abs() < 0.1);
    }

    #[test]
    fn winter_stack_costs_more_when_colder() {
        let cold = model_stack_wh_km(-20.0)["total_wh_km"].as_f64().unwrap_or(0.0);
        let mild = model_stack_wh_km(20.0)["total_wh_km"].as_f64().unwrap_or(0.0);
        assert!(cold > mild);
    }

    #[test]
    fn resistance_uses_the_median_of_each_pack_temperature_band() {
        let rows = [(360.0, -10.0, Some(-5.0)), (358.0, -50.0, Some(-5.0)), (356.0, -90.0, Some(-5.0))];
        let out = resistance_bands(&rows);
        assert_eq!(out[1]["n"], 2);
        assert_eq!(out[1]["mohm"], 50.0);
    }
}
