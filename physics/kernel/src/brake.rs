#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ap {
    Off = 0,
    On = 1,
    Unknown = 2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrakeClass {
    Idle = 0,
    Drive = 1,
    Coast = 2,
    PureRegen = 3,
    BlendedFriction = 4,
    FsdIntervention = 5,
}

impl BrakeClass {
    pub fn code(self) -> f32 {
        self as u8 as f32
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Obs {
    pub brake: bool,
    pub accel: bool,
    pub ap: Ap,
    pub ke_j: f64,
    pub regen_j: f64,
    pub aero_j: f64,
    pub roll_j: f64,
    pub grade_j: f64,
    pub trac_j: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Books {
    pub class: BrakeClass,
    pub residual_j: f64,
    pub friction_j: f64,
    pub noise_j: f64,
    pub counted: bool,
    pub cost_cents: f64,
}

pub fn residual(o: &Obs) -> f64 {
    o.ke_j + o.trac_j - o.regen_j - o.aero_j - o.roll_j - o.grade_j
}

pub fn classify(o: &Obs, sigma_j: f64) -> BrakeClass {
    let r = residual(o);
    if o.ke_j.abs() < sigma_j && o.trac_j.abs() < sigma_j && o.regen_j < sigma_j {
        BrakeClass::Idle
    } else if o.ke_j < sigma_j {
        BrakeClass::Drive
    } else if o.brake && !o.accel && r >= sigma_j {
        BrakeClass::BlendedFriction
    } else if !o.brake && !matches!(o.ap, Ap::Off) && r >= 2.0 * sigma_j {
        BrakeClass::FsdIntervention
    } else if o.regen_j > 0.0 {
        BrakeClass::PureRegen
    } else {
        BrakeClass::Coast
    }
}

fn counts(class: BrakeClass, ap: Ap) -> bool {
    matches!(class, BrakeClass::BlendedFriction) || (matches!(class, BrakeClass::FsdIntervention) && matches!(ap, Ap::On))
}

pub fn books(o: &Obs, sigma_j: f64, rate_cents_per_kj: f64) -> Books {
    let class = classify(o, sigma_j);
    let residual_j = residual(o);
    let counted = counts(class, o.ap);
    let friction_j = if counted && residual_j > 0.0 { residual_j } else { 0.0 };
    let noise_j = residual_j - friction_j;
    let cost_cents = friction_j / 1_000.0 * rate_cents_per_kj;
    Books { class, residual_j, friction_j, noise_j, counted, cost_cents }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(brake: bool, accel: bool, ap: Ap, ke: f64, regen: f64, trac: f64) -> Obs {
        Obs { brake, accel, ap, ke_j: ke, regen_j: regen, aero_j: 0.0, roll_j: 0.0, grade_j: 0.0, trac_j: trac }
    }

    #[test]
    fn classifier_matches_the_discrete_cases() {
        let sigma = 800.0;
        let idle = books(&obs(false, false, Ap::Off, 0.0, 0.0, 0.0), sigma, 3.0);
        assert_eq!(idle.class, BrakeClass::Idle);
        assert!(!idle.counted);
        let drive = books(&obs(false, true, Ap::Off, 0.0, 0.0, 5_000.0), sigma, 3.0);
        assert_eq!(drive.class, BrakeClass::Drive);
        assert_eq!(drive.friction_j, 0.0);
        let regen = books(&obs(false, false, Ap::Off, 4_000.0, 3_000.0, 0.0), sigma, 3.0);
        assert_eq!(regen.class, BrakeClass::PureRegen);
        assert_eq!(regen.friction_j, 0.0);
        let blended = books(&obs(true, false, Ap::Off, 5_000.0, 1_000.0, 0.0), sigma, 3.0);
        assert_eq!(blended.class, BrakeClass::BlendedFriction);
        assert!(blended.counted);
        assert!((blended.friction_j - 4_000.0).abs() < 1e-9);
        assert!((blended.ke_j_closure(5_000.0, 0.0, 1_000.0)).abs() < 1e-6);
        let tiny = books(&obs(true, false, Ap::Off, 100.0, 0.0, 0.0), sigma, 3.0);
        assert_ne!(tiny.class, BrakeClass::BlendedFriction);
        assert!(!tiny.counted);
        let accel_brake = books(&obs(true, true, Ap::Off, 5_000.0, 0.0, 0.0), sigma, 3.0);
        assert_ne!(accel_brake.class, BrakeClass::BlendedFriction);
        let fsd = books(&obs(false, false, Ap::On, 3_000.0, 0.0, 0.0), sigma, 3.0);
        assert_eq!(fsd.class, BrakeClass::FsdIntervention);
        assert!(fsd.counted);
        assert!((fsd.cost_cents - fsd.friction_j / 1_000.0 * 3.0).abs() < 1e-9);
        let coast = books(&obs(false, false, Ap::Off, 2_000.0, 0.0, 0.0), sigma, 3.0);
        assert_eq!(coast.class, BrakeClass::Coast);
        assert_eq!(coast.friction_j, 0.0);
    }

    impl Books {
        fn ke_j_closure(self, ke: f64, trac: f64, regen: f64) -> f64 {
            ke + trac - regen - self.friction_j - self.noise_j
        }
    }
}
