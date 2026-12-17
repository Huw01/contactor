use crate::export::{document, error_document};
use crate::mp4;
use wasm_bindgen::prelude::*;

/// JSON document for one clip. Same labels as the CLI (`measured` / `calculated`).
/// The bytes never leave the caller.
#[wasm_bindgen]
pub fn parse_mp4(bytes: &[u8]) -> String {
    match mp4::parse(bytes) {
        Ok(out) => document(&out).to_string(),
        Err(err) => error_document(err).to_string(),
    }
}

#[wasm_bindgen]
pub fn no_sei_explanation() -> String {
    crate::NO_SEI_EXPLANATION.to_string()
}
