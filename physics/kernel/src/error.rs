pub fn sigma_quad(jac: &[f64], sig: &[f64]) -> f64 {
    jac.iter().zip(sig).map(|(j, s)| j * j * s * s).sum::<f64>().sqrt()
}

pub fn fused_var(v1: f64, v2: f64) -> f64 {
    let den = v1 + v2;
    if den == 0.0 { 0.0 } else { v1 * v2 / den }
}

pub fn ivw(a: f64, v1: f64, b: f64, v2: f64) -> (f64, f64, f64, f64) {
    let den = v1 + v2;
    let w1 = v2 / den;
    let w2 = v1 / den;
    (w1 * a + w2 * b, fused_var(v1, v2), w1, w2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quadrature_is_the_root_sum_square() {
        let s = sigma_quad(&[2.0, 0.0, 3.0], &[0.5, 4.0, 0.1]);
        let expect = ((2.0_f64 * 0.5).powi(2) + (3.0_f64 * 0.1).powi(2)).sqrt();
        assert!((s - expect).abs() < 1e-12);
        assert!(s >= (2.0_f64 * 0.5).abs());
    }

    #[test]
    fn inverse_variance_beats_either_input() {
        let v1 = 0.04;
        let v2 = 0.09;
        let (mean, var, w1, w2) = ivw(1.0, v1, 3.0, v2);
        assert!((w1 + w2 - 1.0).abs() < 1e-12);
        assert!(var < v1.min(v2));
        assert!((mean - (w1 * 1.0 + w2 * 3.0)).abs() < 1e-12);
        let worse = 0.2 * 0.2 * v1 + 0.8 * 0.8 * v2;
        assert!(var <= worse + 1e-12);
    }
}
