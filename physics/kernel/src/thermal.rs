use crate::const_set::{C_FAST_KJ_PER_K, C_SLOW_KJ_PER_K, C_TOTAL_KJ_PER_K, TAU_SLOW_S};

#[derive(Clone, Copy, Debug)]
pub struct Pack {
    pub c_fast_j: f64,
    pub c_slow_j: f64,
    pub r_k_per_w: f64,
}

impl Pack {
    pub fn champion() -> Self {
        let c_fast_j = C_FAST_KJ_PER_K * 1_000.0;
        let c_slow_j = C_SLOW_KJ_PER_K * 1_000.0;
        debug_assert!((C_FAST_KJ_PER_K + C_SLOW_KJ_PER_K - C_TOTAL_KJ_PER_K).abs() < 1e-6);
        Self { c_fast_j, c_slow_j, r_k_per_w: TAU_SLOW_S / c_slow_j }
    }

    pub fn stored(self, tf: f64, ts: f64) -> f64 {
        self.c_fast_j * tf + self.c_slow_j * ts
    }

    pub fn step(self, tf: f64, ts: f64, q_w: f64, dt: f64) -> (f64, f64) {
        let q_ex = (tf - ts) / self.r_k_per_w;
        (tf + (q_w - q_ex) / self.c_fast_j * dt, ts + q_ex / self.c_slow_j * dt)
    }
}

const TEMP_C: [f64; 9] = [0.0, 5.0, 7.0, 10.0, 15.0, 20.0, 25.0, 30.0, 35.0];
const R_MOHM: [f64; 9] = [158.3, 127.6, 117.3, 103.6, 84.7, 69.8, 57.9, 48.3, 40.5];

pub fn r_int_milliohm(temp_c: f64) -> f64 {
    if temp_c <= TEMP_C[0] {
        return R_MOHM[0];
    }
    if temp_c >= TEMP_C[TEMP_C.len() - 1] {
        return R_MOHM[R_MOHM.len() - 1];
    }
    let mut i = 1;
    while i < TEMP_C.len() && TEMP_C[i] < temp_c {
        i += 1;
    }
    let t0 = TEMP_C[i - 1];
    let t1 = TEMP_C[i];
    let u = (temp_c - t0) / (t1 - t0);
    R_MOHM[i - 1] + u * (R_MOHM[i] - R_MOHM[i - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn champion_nodes_sum_to_the_published_total() {
        let pack = Pack::champion();
        let total_kj = pack.c_fast_j / 1_000.0 + pack.c_slow_j / 1_000.0;
        assert!((total_kj - C_TOTAL_KJ_PER_K).abs() < 1e-9);
        assert!((C_FAST_KJ_PER_K + C_SLOW_KJ_PER_K - C_TOTAL_KJ_PER_K).abs() < 1e-9);
    }

    #[test]
    fn exchange_cancels_and_heat_is_conserved() {
        let pack = Pack::champion();
        let (tf0, ts0) = (15.0, 18.0);
        let q = 4_000.0;
        let dt = 2.5;
        let (tf, ts) = pack.step(tf0, ts0, q, dt);
        let gained = pack.stored(tf, ts) - pack.stored(tf0, ts0);
        assert!((gained - q * dt).abs() < 1e-6);
        let (tf2, ts2) = pack.step(tf0, ts0, 0.0, dt);
        let held = pack.stored(tf2, ts2) - pack.stored(tf0, ts0);
        assert!(held.abs() < 1e-6);
        assert!((tf2 - ts2).abs() < (tf0 - ts0).abs());
    }

    #[test]
    fn apparent_capacity_is_fast_or_total() {
        let pack = Pack::champion();
        let dtf = 2.0;
        let fast = pack.stored(dtf, 0.0) / dtf;
        let both = pack.stored(dtf, dtf) / dtf;
        assert!((fast - pack.c_fast_j).abs() < 1e-6);
        assert!((both - (pack.c_fast_j + pack.c_slow_j)).abs() < 1e-6);
    }

    #[test]
    fn internal_resistance_follows_the_temperature_table() {
        assert!((r_int_milliohm(0.0) - 158.3).abs() < 1e-9);
        assert!((r_int_milliohm(30.0) - 48.3).abs() < 1e-9);
        assert!((r_int_milliohm(22.5) - (69.8 + 57.9) / 2.0).abs() < 1e-9);
        assert!(r_int_milliohm(0.0) > r_int_milliohm(35.0));
    }
}
