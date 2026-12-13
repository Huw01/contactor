pub const G: f64 = 9.80665;
pub const K_DASH: f64 = 1.029;
pub const GAMMA: f64 = 0.04;
pub const MASS_KG: f64 = 1992.0;
pub const RHO: f64 = 1.225;
pub const CDA: f64 = 0.57;
pub const CD: f64 = 0.22;
pub const CRR: f64 = 0.0095;
pub const ETA: f64 = 0.9;
pub const C_FAST_KJ_PER_K: f64 = 391.9;
pub const C_SLOW_KJ_PER_K: f64 = 87.1;
pub const C_TOTAL_KJ_PER_K: f64 = 479.0;
pub const TAU_SLOW_S: f64 = 19.4 * 60.0;
pub const EARTH_R_M: f64 = 6_378_137.0;
pub const STRIP_M: f64 = 500.0;
pub const RK4_H_S: f64 = 0.25;
pub const V_FLOOR_MS: f64 = 1.0;
pub const CHAMPION_POOLED_RMSE_MS2: f64 = 0.2164;
pub const FITTED_PARAMS: u32 = 0;
pub const N_PARAMS: u32 = 43;
pub const SIG_Z_M: f64 = 4.0;
pub const B0_SIG: f64 = 0.005;
pub const Q_THETA_PER_M: f64 = 4.0e-7;
pub const Q_BIAS_PER_M: f64 = 1.0e-10;
pub const SPEED_GATE_MS: f64 = 40.0;
pub const BRAKE_SIGMA_J: f64 = 800.0;
pub const RATE_CENTS_PER_KJ: f64 = 3.0;
pub const SIG_TAU_W: f64 = 250.0;
pub const SIG_AUX_W: f64 = 150.0;
pub const SIGMA_TOTAL_PRIOR: f64 = 0.15;
pub const GLO30_SIGMA_PRIOR: f64 = 0.01;
pub const MU_COLD: f64 = 0.35;
pub const SPEED_CAP_MS: f64 = 25.0;
pub const IRON_DENSITY_KG_M3: f64 = 7150.0;
pub const IRON_CP_J_PER_KG_K: f64 = 500.0;
pub const ROTOR_VENT_FILL: f64 = 0.70;
pub const ROTOR_SKIN_M: f64 = 0.001;
pub const ROTOR_FRONT_OD_M: f64 = 0.355;
pub const ROTOR_FRONT_ID_M: f64 = 0.180;
pub const ROTOR_FRONT_THICK_M: f64 = 0.028;
pub const ROTOR_REAR_OD_M: f64 = 0.335;
pub const ROTOR_REAR_ID_M: f64 = 0.170;
pub const ROTOR_REAR_THICK_M: f64 = 0.020;
pub const ROTOR_FRONT_BIAS: f64 = 0.70;
pub const ROTOR_INTO_DISC: f64 = 0.90;
pub const ROTOR_TAU_BULK_S: f64 = 15.0;
pub const ROTOR_H0_W_M2K: f64 = 25.0;
pub const ROTOR_HV_W_M2K_PER_MS: f64 = 4.0;
pub const STOP_V_MS: f64 = 0.4;
pub const FRAME_STRIDE: usize = 28;

pub const FIELDS: [&str; FRAME_STRIDE] = [
    "t_s",
    "s_m",
    "v_real_ms",
    "v_calc_ms",
    "east_m",
    "north_m",
    "yaw",
    "up_m",
    "sin_grade",
    "f_aero_n",
    "f_roll_n",
    "f_grade_n",
    "f_brake_n",
    "f_trac_n",
    "a_resid",
    "p_wheel_w",
    "regen_j",
    "friction_j",
    "ke_j",
    "sigma",
    "tf_c",
    "ts_c",
    "class_code",
    "ghost_east_m",
    "ghost_north_m",
    "ghost_up_m",
    "rotor_front_dt_c",
    "rotor_rear_dt_c",
];

pub fn sig_car_fraction() -> f64 {
    0.01 / 12.0_f64.sqrt()
}
