mod brake;
mod const_set;
mod counterfactual;
mod ghost_track;
mod grade;
#[cfg(not(target_arch = "wasm32"))]
mod legal_drive;
mod ode;
mod privacy;
mod replay;
mod thermal;
mod thermal_traction;
mod uncertainty;

#[cfg(target_arch = "wasm32")]
mod wasm_api;

pub use brake::{books, classify, Ap, Books, BrakeClass, Obs};
pub use const_set::{
    CHAMPION_POOLED_RMSE_MS2, C_FAST_KJ_PER_K, C_SLOW_KJ_PER_K, C_TOTAL_KJ_PER_K, EARTH_R_M, FITTED_PARAMS,
    FRAME_STRIDE, K_DASH, N_PARAMS, STRIP_M,
};
pub use counterfactual::solve_counterfactual_json;
pub use grade::rts_grade;
#[cfg(not(target_arch = "wasm32"))]
pub use legal_drive::legal_drive_json;
pub use ode::{accel, dash_accel, f_aero, rk4, DriveStep, Vehicle};
pub use privacy::{kept_indices, relative_track_from_degrees, strip_local, LocalMeters};
pub use replay::{replay_json, Replay};
pub use thermal::{r_int_milliohm, Pack};
pub use thermal_traction::{
    cooldown_half_life_s, cp_cast_iron, h_conv, k_cast_iron, mu, solve_thermal_traction,
    solve_thermal_traction_json, Compound, EnergyBalance, Surface, ThermalTractionIn,
    ThermalTractionResult,
};
pub use uncertainty::{
    inverse_normal, inverse_normal_moro, matern52_discrete, matern_smooth, qmc_propagate, solve_uncertainty_json, DiscreteStep,
    Interval, MaternConfig, MaternMeasure, MaternSmooth, QmcReport, QmcSpec, NIS_CHI2_1_P99, QMC_DIMENSIONS, QMC_MAX_N,
};

#[cfg(not(target_arch = "wasm32"))]
pub use replay::end_strip_indices;

#[cfg(test)]
mod champion {
    use super::*;

    #[test]
    fn published_arena_numbers_are_pinned() {
        assert!((CHAMPION_POOLED_RMSE_MS2 - 0.2164).abs() < 1e-9);
        assert_eq!(FITTED_PARAMS, 0);
        assert_eq!(N_PARAMS, 43);
        assert!((C_FAST_KJ_PER_K + C_SLOW_KJ_PER_K - C_TOTAL_KJ_PER_K).abs() < 1e-9);
        assert!((K_DASH - 1.029).abs() < 1e-12);
        assert_eq!(FRAME_STRIDE, 28);
    }
}
