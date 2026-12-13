use crate::const_set::FRAME_STRIDE;
use crate::replay::replay_json;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn frame_stride() -> u32 {
    FRAME_STRIDE as u32
}

#[wasm_bindgen]
pub struct ReplayPack {
    frames: Vec<f32>,
    summary: String,
}

#[wasm_bindgen]
impl ReplayPack {
    pub fn frames(&self) -> Vec<f32> {
        self.frames.clone()
    }

    pub fn summary(&self) -> String {
        self.summary.clone()
    }
}

#[wasm_bindgen]
pub fn replay(json: &str) -> ReplayPack {
    let out = replay_json(json);
    ReplayPack { frames: out.frames, summary: out.summary }
}

#[wasm_bindgen]
pub fn solve_counterfactual_json(input_json: &str) -> String {
    crate::counterfactual::solve_counterfactual_json(input_json)
}

#[wasm_bindgen]
pub fn solve_thermal_traction_json(input_json: &str) -> String {
    crate::thermal_traction::solve_thermal_traction_json(input_json)
}

#[wasm_bindgen]
pub fn solve_uncertainty_json(input_json: &str) -> String {
    crate::uncertainty::solve_uncertainty_json(input_json)
}
