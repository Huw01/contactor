use contactor_physics::{relative_track_from_degrees, replay_json};

fn field(summary: &str, key: &str) -> f64 {
    let pat = format!("\"{key}\":");
    let i = summary.find(&pat).expect(key);
    let rest = &summary[i + pat.len()..];
    let end = rest.find([',', '}']).unwrap();
    rest[..end].trim().parse().unwrap()
}

#[test]
fn public_track_is_meters_only() {
    let n = 80;
    let lat: Vec<f64> = (0..n).map(|i| 11.0 + i as f64 * (25.0 / 111_320.0)).collect();
    let lon = vec![21.0; n];
    let pts = relative_track_from_degrees(&lat, &lon);
    assert!(!pts.is_empty());
    assert!(pts[0].east_m.abs() < 1e-5);
    assert!(pts[0].north_m.abs() < 1e-5);
}

#[test]
fn synthetic_fixture_is_legal_and_private() {
    let text = include_str!("../../../dashboard/replay/fixture.json");
    assert!(!text.contains("lat"));
    assert!(!text.contains("vin"));
    let out = replay_json(text);
    assert!(out.summary.contains("\"ok\":true"));
    assert!(field(&out.summary, "n_out") > 20.0);
    assert!(field(&out.summary, "peak_v_ms") <= 100.0 / 3.6);
    assert!(field(&out.summary, "friction_j") > 0.0);
    assert!(field(&out.summary, "regen_j") > 0.0);
    assert!(!out.summary.contains("lat"));
    assert!(!out.summary.contains("lon"));
}
