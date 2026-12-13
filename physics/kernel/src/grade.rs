use crate::const_set::{B0_SIG, Q_BIAS_PER_M, Q_THETA_PER_M, SIG_Z_M, sig_car_fraction};

#[derive(Clone, Debug)]
pub struct GradeSmooth {
    pub sin_theta: Vec<f64>,
    pub sd: Vec<f64>,
}

pub fn rts_grade(s: &[f64], z: &[f64], grade_pct: &[f64]) -> GradeSmooth {
    let n = s.len().min(z.len()).min(grade_pct.len());
    if n == 0 {
        return GradeSmooth { sin_theta: Vec::new(), sd: Vec::new() };
    }
    let mut x = vec![[0.0, 0.0]; n];
    let mut p = vec![[[0.0; 2]; 2]; n];
    let mut q = vec![[[0.0; 2]; 2]; n];
    x[0] = [0.0, 0.0];
    p[0] = [[0.05 * 0.05, 0.0], [0.0, B0_SIG * B0_SIG]];
    let (x0, p0) = update(x[0], p[0], [1.0, 1.0], grade_pct[0] / 100.0, sig_car_fraction().powi(2));
    x[0] = x0;
    p[0] = p0;
    for i in 1..n {
        let ds = (s[i] - s[i - 1]).abs().max(1.0);
        let qi = [[Q_THETA_PER_M * ds, 0.0], [0.0, Q_BIAS_PER_M * ds]];
        q[i - 1] = qi;
        let xp = x[i - 1];
        let pp = add(p[i - 1], qi);
        let (mut xn, mut pn) = (xp, pp);
        let y_dem = (z[i] - z[i - 1]) / ds;
        let r_dem = 2.0 * SIG_Z_M * SIG_Z_M / (ds * ds);
        (xn, pn) = update(xn, pn, [1.0, 0.0], y_dem, r_dem);
        (xn, pn) = update(xn, pn, [1.0, 1.0], grade_pct[i] / 100.0, sig_car_fraction().powi(2));
        x[i] = xn;
        p[i] = pn;
    }
    let mut xs = x.clone();
    let mut ps = p.clone();
    for k in (0..n.saturating_sub(1)).rev() {
        let pred = add(p[k], q[k]);
        let Some(inv) = inv2(pred) else { continue };
        let c = mul(p[k], inv);
        let dx = [xs[k + 1][0] - x[k][0], xs[k + 1][1] - x[k][1]];
        let corr = mat_vec(c, dx);
        xs[k][0] = x[k][0] + corr[0];
        xs[k][1] = x[k][1] + corr[1];
        let diff = sub(ps[k + 1], pred);
        ps[k] = add(p[k], mul(mul(c, diff), transpose(c)));
        ps[k] = sym(ps[k]);
    }
    let mut sin_theta = Vec::with_capacity(n);
    let mut sd = Vec::with_capacity(n);
    for i in 0..n {
        let th = xs[i][0];
        sin_theta.push(th / (1.0 + th * th).sqrt());
        sd.push(ps[i][0][0].max(0.0).sqrt());
    }
    GradeSmooth { sin_theta, sd }
}

fn update(x: [f64; 2], p: [[f64; 2]; 2], h: [f64; 2], y: f64, r: f64) -> ([f64; 2], [[f64; 2]; 2]) {
    let ph = [p[0][0] * h[0] + p[0][1] * h[1], p[1][0] * h[0] + p[1][1] * h[1]];
    let innov_var = h[0] * ph[0] + h[1] * ph[1] + r;
    if innov_var.abs() < 1e-18 {
        return (x, p);
    }
    let k = [ph[0] / innov_var, ph[1] / innov_var];
    let innov = y - (h[0] * x[0] + h[1] * x[1]);
    let xn = [x[0] + k[0] * innov, x[1] + k[1] * innov];
    let ikh = [[1.0 - k[0] * h[0], -k[0] * h[1]], [-k[1] * h[0], 1.0 - k[1] * h[1]]];
    (xn, sym(mul(ikh, p)))
}

fn add(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    [[a[0][0] + b[0][0], a[0][1] + b[0][1]], [a[1][0] + b[1][0], a[1][1] + b[1][1]]]
}

fn sub(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    [[a[0][0] - b[0][0], a[0][1] - b[0][1]], [a[1][0] - b[1][0], a[1][1] - b[1][1]]]
}

fn mul(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    [
        [a[0][0] * b[0][0] + a[0][1] * b[1][0], a[0][0] * b[0][1] + a[0][1] * b[1][1]],
        [a[1][0] * b[0][0] + a[1][1] * b[1][0], a[1][0] * b[0][1] + a[1][1] * b[1][1]],
    ]
}

fn transpose(a: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    [[a[0][0], a[1][0]], [a[0][1], a[1][1]]]
}

fn mat_vec(a: [[f64; 2]; 2], v: [f64; 2]) -> [f64; 2] {
    [a[0][0] * v[0] + a[0][1] * v[1], a[1][0] * v[0] + a[1][1] * v[1]]
}

fn inv2(m: [[f64; 2]; 2]) -> Option<[[f64; 2]; 2]> {
    let d = m[0][0] * m[1][1] - m[0][1] * m[1][0];
    if d.abs() < 1e-18 {
        None
    } else {
        Some([[m[1][1] / d, -m[0][1] / d], [-m[1][0] / d, m[0][0] / d]])
    }
}

fn sym(m: [[f64; 2]; 2]) -> [[f64; 2]; 2] {
    let o = 0.5 * (m[0][1] + m[1][0]);
    [[m[0][0], o], [o, m[1][1]]]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mean_mid(v: &[f64]) -> f64 {
        let a = v.len() / 5;
        let b = v.len() - a;
        let s: f64 = v[a..b].iter().sum();
        s / (b - a) as f64
    }

    #[test]
    fn constant_grade_is_recovered() {
        let n = 80;
        let ds = 25.0;
        let slope = 0.05;
        let mut s = Vec::new();
        let mut z = Vec::new();
        let mut g = Vec::new();
        for i in 0..n {
            s.push(i as f64 * ds);
            z.push(slope * s[i]);
            g.push(slope * 100.0);
        }
        let out = rts_grade(&s, &z, &g);
        let expect = slope / (1.0 + slope * slope).sqrt();
        assert!((mean_mid(&out.sin_theta) - expect).abs() < 2e-3);
        assert!(mean_mid(&out.sd) < 0.02);
    }

    #[test]
    fn flat_road_stays_near_zero() {
        let n = 40;
        let s: Vec<f64> = (0..n).map(|i| i as f64 * 20.0).collect();
        let z = vec![0.0; n];
        let g = vec![0.0; n];
        let out = rts_grade(&s, &z, &g);
        assert!(mean_mid(&out.sin_theta).abs() < 1e-4);
    }
}
