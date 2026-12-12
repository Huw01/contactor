use crate::domain::{iso, py_round};
use crate::pyjson::float_repr;
use serde_json::{Map, Value, json};
use std::time::Duration;

pub const WX_VARS: [&str; 12] = [
    "temperature_2m",
    "apparent_temperature",
    "relative_humidity_2m",
    "dew_point_2m",
    "wind_speed_10m",
    "wind_direction_10m",
    "wind_gusts_10m",
    "precipitation",
    "rain",
    "snowfall",
    "surface_pressure",
    "weather_code",
];

pub const UPSERT_WEATHER: &str = "
MERGE (w:WeatherObservation {obs_id: $w.obs_id})
SET w.ts = datetime($w.ts), w.location = point({latitude: $w.lat, longitude: $w.lon}),
    w.temp_c = $w.temp_c, w.apparent_temp_c = $w.apparent_temp_c, w.relative_humidity_pct = $w.relative_humidity_pct,
    w.dew_point_c = $w.dew_point_c, w.wind_speed_kmh = $w.wind_speed_kmh, w.wind_direction_deg = $w.wind_direction_deg,
    w.wind_gusts_kmh = $w.wind_gusts_kmh, w.precipitation_mm = $w.precipitation_mm, w.rain_mm = $w.rain_mm,
    w.snowfall_cm = $w.snowfall_cm, w.surface_pressure_hpa = $w.surface_pressure_hpa, w.weather_code = $w.weather_code,
    w.air_density_kg_m3 = $w.air_density_kg_m3, w.freezing_risk = $w.freezing_risk,
    w.frost_defrost_risk = $w.frost_defrost_risk, w.elevation_m = $w.elevation_m, w.source = $w.source
RETURN w.obs_id AS obs_id
";

pub fn sat_vapor_pressure_hpa(temp_c: f64) -> f64 {
    6.1078 * 10f64.powf(7.5 * temp_c / (temp_c + 237.3))
}

pub fn air_density(temp_c: f64, rh_pct: f64, pressure_hpa: f64) -> f64 {
    let tk = temp_c + 273.15;
    let pv = (rh_pct / 100.0) * sat_vapor_pressure_hpa(temp_c) * 100.0;
    let pd = pressure_hpa * 100.0 - pv;
    pd / (287.058 * tk) + pv / (461.495 * tk)
}

pub fn headwind_component(wind_speed_kmh: f64, wind_dir_deg: f64, heading_deg: f64) -> f64 {
    wind_speed_kmh * (wind_dir_deg - heading_deg).to_radians().cos()
}

pub fn crosswind_component(wind_speed_kmh: f64, wind_dir_deg: f64, heading_deg: f64) -> f64 {
    (wind_speed_kmh * (wind_dir_deg - heading_deg).to_radians().sin()).abs()
}

pub fn wx_key(lat: f64, lon: f64, ts: i64) -> (f64, f64, i64) {
    (py_round(lat * 10.0, 0) / 10.0, py_round(lon * 10.0, 0) / 10.0, ts - ts.rem_euclid(3600))
}

pub fn normalize_weather(c: &Map<String, Value>, lat: f64, lon: f64, elev: Value, source: &str) -> Map<String, Value> {
    let time = c.get("time").and_then(Value::as_str).unwrap_or("");
    let ts = match time.len() {
        16 => format!("{time}:00+00:00"),
        19 => format!("{time}+00:00"),
        _ => time.to_string(),
    };
    let g = |k: &str| c.get(k).cloned().unwrap_or(Value::Null);
    let n = |k: &str| c.get(k).and_then(Value::as_f64);
    let (t, rh, dp, p) = (n("temperature_2m"), n("relative_humidity_2m"), n("dew_point_2m"), n("surface_pressure"));
    let rho = match (t, rh, p) {
        (Some(t), Some(rh), Some(p)) => json!(py_round(air_density(t, rh, p), 4)),
        _ => Value::Null,
    };
    let freezing = matches!(t, Some(t) if t <= 1.0);
    let frost = matches!((t, dp), (Some(t), Some(dp)) if t <= 3.0 && dp >= t - 2.0);
    let v = json!({
        "obs_id": format!("wx-{lat:.2}_{lon:.2}-{ts}"), "ts": ts, "lat": lat, "lon": lon, "elevation_m": elev,
        "temp_c": g("temperature_2m"), "apparent_temp_c": g("apparent_temperature"), "relative_humidity_pct": g("relative_humidity_2m"),
        "dew_point_c": g("dew_point_2m"), "wind_speed_kmh": g("wind_speed_10m"), "wind_direction_deg": g("wind_direction_10m"),
        "wind_gusts_kmh": g("wind_gusts_10m"), "precipitation_mm": g("precipitation"), "rain_mm": g("rain"),
        "snowfall_cm": g("snowfall"), "surface_pressure_hpa": g("surface_pressure"), "weather_code": g("weather_code"),
        "air_density_kg_m3": rho, "freezing_risk": freezing, "frost_defrost_risk": frost, "source": source,
    });
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

pub const OPEN_METEO_FORECAST_DAYS: f64 = 85.0;

pub fn uses_forecast_api(now: i64, hour: i64) -> bool {
    ((now - hour) as f64 / 86400.0) < OPEN_METEO_FORECAST_DAYS
}

pub fn fetch_weather(lat: f64, lon: f64, ts: i64, now: i64) -> Result<Map<String, Value>, String> {
    let (la, lo, hour) = wx_key(lat, lon, ts);
    let hiso = iso(hour);
    let day = &hiso[..10];
    let forecast = uses_forecast_api(now, hour);
    let base = if forecast { "https://api.open-meteo.com/v1/forecast" } else { "https://archive-api.open-meteo.com/v1/archive" };
    let url = format!(
        "{base}?latitude={}&longitude={}&start_date={day}&end_date={day}&hourly={}&wind_speed_unit=kmh&timezone=UTC",
        float_repr(la),
        float_repr(lo),
        WX_VARS.join("%2C")
    );
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).build();
    let text = match agent.get(&url).call() {
        Ok(r) => r.into_string().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(code, r)) => {
            let t: String = r.into_string().unwrap_or_default().chars().take(300).collect();
            return Err(format!("HTTP {code} from open-meteo: {t}"));
        }
        Err(e) => return Err(e.to_string()),
    };
    let d: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let h = &d["hourly"];
    let want = format!("{}:00", &hiso[..13]);
    let i = h["time"]
        .as_array()
        .and_then(|a| a.iter().position(|t| t.as_str() == Some(want.as_str())))
        .ok_or_else(|| format!("hour {want} not in open-meteo response"))?;
    let mut row = Map::new();
    for k in WX_VARS {
        row.insert(k.to_string(), h[k].get(i).cloned().unwrap_or(Value::Null));
    }
    row.insert("time".into(), Value::String(want.clone()));
    if row["temperature_2m"].is_null() {
        return Err(format!("no weather data for {want}"));
    }
    let src = if forecast { "open-meteo:forecast/hourly" } else { "open-meteo:archive/hourly" };
    Ok(normalize_weather(&row, la, lo, d.get("elevation").cloned().unwrap_or(Value::Null), src))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pyjson::dumps;

    #[test]
    fn normalize_weather_is_byte_identical_to_python() {
        let row = json!({"time":"2025-12-13T04:00","temperature_2m":0.3,"apparent_temperature":-3.1,"relative_humidity_2m":85,
            "dew_point_2m":-1.9,"surface_pressure":1003.4,"wind_speed_10m":12.5,"wind_direction_10m":250,"wind_gusts_10m":25.2,
            "precipitation":0.0,"rain":0.0,"snowfall":0.0,"weather_code":3});
        let w = normalize_weather(row.as_object().unwrap(), 45.5, -73.6, json!(170.0), "open-meteo:forecast/hourly");
        let py = r#"{"obs_id": "wx-45.50_-73.60-2025-12-13T04:00:00+00:00", "ts": "2025-12-13T04:00:00+00:00", "lat": 45.5, "lon": -73.6, "elevation_m": 170.0, "temp_c": 0.3, "apparent_temp_c": -3.1, "relative_humidity_pct": 85, "dew_point_c": -1.9, "wind_speed_kmh": 12.5, "wind_direction_deg": 250, "wind_gusts_kmh": 25.2, "precipitation_mm": 0.0, "rain_mm": 0.0, "snowfall_cm": 0.0, "surface_pressure_hpa": 1003.4, "weather_code": 3, "air_density_kg_m3": 1.2757, "freezing_risk": true, "frost_defrost_risk": false, "source": "open-meteo:forecast/hourly"}"#;
        assert_eq!(dumps(&Value::Object(w)), py);
    }

    #[test]
    fn forecast_api_covers_recent_hours_and_archive_covers_older_ones() {
        let now = 1_797_048_000;
        assert!(uses_forecast_api(now, now - 84 * 86400));
        assert!(!uses_forecast_api(now, now - 85 * 86400));
    }

    #[test]
    fn wind_components_match_python() {
        assert!((headwind_component(12.5, 250.0, 200.0) - 8.034845121081743).abs() < 1e-12);
        assert!((crosswind_component(12.5, 250.0, 200.0) - 9.575555538987226).abs() < 1e-12);
        assert!(headwind_component(10.0, 0.0, 180.0) < 0.0);
    }

    #[test]
    fn wx_key_rounds_like_python() {
        assert_eq!(wx_key(45.48, -73.57, 1765599043), (45.5, -73.6, 1765598400));
        assert_eq!(wx_key(45.25, -73.6, 0), (45.2, -73.6, 0));
    }
}
