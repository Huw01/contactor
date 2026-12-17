use contactor::dash::lab::{kept_track, track_doc, TrackPoint, STRIP_M};
use contactor_physics::{end_strip_indices, strip_local, LocalMeters};

const EARTH_R_M: f64 = 6_378_137.0;

fn lcg(mut x: u64) -> impl Iterator<Item = u64> {
    std::iter::from_fn(move || {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        Some(x)
    })
}

fn unit(rand: &mut impl Iterator<Item = u64>) -> f64 {
    (rand.next().unwrap() >> 11) as f64 / ((1u64 << 53) as f64)
}

fn path_s(local: &[LocalMeters]) -> Vec<f64> {
    let mut s = Vec::with_capacity(local.len());
    if local.is_empty() {
        return s;
    }
    s.push(0.0);
    for i in 1..local.len() {
        let de = local[i].east_m - local[i - 1].east_m;
        let dn = local[i].north_m - local[i - 1].north_m;
        s.push(s[i - 1] + de.hypot(dn));
    }
    s
}

fn oracle(local: &[LocalMeters]) -> Vec<usize> {
    if local.len() < 2 {
        return Vec::new();
    }
    let s = path_s(local);
    let total = s[s.len() - 1];
    if total < STRIP_M * 2.0 {
        return Vec::new();
    }
    (0..local.len()).filter(|&i| s[i] + 1e-6 >= STRIP_M && s[i] <= total - STRIP_M + 1e-6).collect()
}

fn window_holds(local: &[LocalMeters], idx: &[usize]) -> bool {
    idx == oracle(local).as_slice()
}

fn rebase_holds(local: &[LocalMeters], kept: &[LocalMeters]) -> bool {
    let idx = oracle(local);
    if kept.len() != idx.len() {
        return false;
    }
    if kept.is_empty() {
        return true;
    }
    let e0 = local[idx[0]].east_m;
    let n0 = local[idx[0]].north_m;
    kept.iter().zip(idx).all(|(p, i)| {
        (p.east_m - (local[i].east_m - e0)).abs() <= 1e-6 && (p.north_m - (local[i].north_m - n0)).abs() <= 1e-6 && kept[0].east_m.abs() <= 1e-9 && kept[0].north_m.abs() <= 1e-9
    })
}

fn meridian(n: usize, step_m: f64) -> (Vec<LocalMeters>, Vec<TrackPoint>) {
    let mut local = Vec::with_capacity(n);
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let north = step_m * i as f64;
        local.push(LocalMeters { east_m: 0.0, north_m: north });
        let lat = north / EARTH_R_M * (180.0 / std::f64::consts::PI);
        pts.push(TrackPoint { lat, lon: 0.0, t_s: i as f64 });
    }
    (local, pts)
}

fn tracks() -> Vec<Vec<LocalMeters>> {
    let mut out = vec![
        vec![],
        vec![LocalMeters { east_m: 0.0, north_m: 0.0 }],
        meridian(3, 500.0).0,
        meridian(5, 100.0).0,
        meridian(8, 400.0).0,
        meridian(2, 999.0).0,
    ];
    let mut rand = lcg(0x5712);
    for n in [2usize, 4, 8, 16, 32] {
        for _ in 0..12 {
            let mut east = 0.0;
            let mut north = 0.0;
            let mut local = Vec::with_capacity(n);
            for _ in 0..n {
                local.push(LocalMeters { east_m: east, north_m: north });
                east += unit(&mut rand) * 300.0 - 40.0;
                north += unit(&mut rand) * 300.0;
            }
            out.push(local);
        }
    }
    out
}

fn unstripped(local: &[LocalMeters]) -> Vec<LocalMeters> {
    if local.is_empty() {
        return Vec::new();
    }
    let e0 = local[0].east_m;
    let n0 = local[0].north_m;
    local.iter().map(|p| LocalMeters { east_m: p.east_m - e0, north_m: p.north_m - n0 }).collect()
}

#[test]
fn three_strips_keep_the_same_window_and_local_output_starts_at_origin() {
    assert!((STRIP_M - 500.0).abs() < 1e-12);
    assert_eq!(track_doc("replay", true, "vkSYN", "a", &[])["strip_m"].as_i64(), Some(500));
    for local in tracks() {
        assert!(window_holds(&local, &end_strip_indices(&local)), "replay indices");
        let kept = strip_local(&local);
        assert!(rebase_holds(&local, &kept), "kernel rebase");
    }
    for (n, step) in [(4usize, 100.0), (3, 500.0), (11, 200.0), (2, 1000.0)] {
        let (local, pts) = meridian(n, step);
        let mask = oracle(&local);
        assert_eq!(end_strip_indices(&local), mask);
        assert!(rebase_holds(&local, &strip_local(&local)));
        let lab = kept_track(&pts);
        assert_eq!(lab.len(), mask.len());
        for (p, i) in lab.iter().zip(&mask) {
            assert!((p.lat - pts[*i].lat).abs() <= 1e-9, "{n} {step}");
            assert_eq!(p.lon, 0.0);
        }
        if local.len() >= 2 {
            let s = path_s(&local);
            let total = s[s.len() - 1];
            if total < 1000.0 {
                assert!(mask.is_empty());
                assert!(strip_local(&local).is_empty());
                assert!(lab.is_empty());
            }
        }
    }
}

#[test]
fn strip_window_fails_when_the_start_is_kept() {
    let (local, _) = meridian(8, 400.0);
    let kept = unstripped(&local);
    assert!(!window_holds(&local, &(0..local.len()).collect::<Vec<_>>()));
    assert!(!rebase_holds(&local, &kept));
}
