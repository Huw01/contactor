//! Local parser for the per-frame telemetry Tesla embeds in dashcam MP4 clips.
//!
//! Spec source (public, no license file — this crate does not copy that code):
//! <https://github.com/teslamotors/dashcam> `README.md` and `dashcam.proto`.
//! The SEI user-data framing follows the reference decoder in `sei_extractor.py`:
//! NAL type 6, payload type 5, a run of `0x42` bytes starting at index 3, then
//! `0x69`, with the protobuf at `nal[i + 1 .. len - 1]` after emulation-prevention
//! bytes are removed. `lengthSizeMinusOne` is read from `avcC` (ISO/IEC 14496-15).
//!
//! The core takes `&[u8]` and does not touch the filesystem or the network.
//! Measured fields are the protobuf values as reported by the car. Derived
//! values (`t_s`, `speed_kmh`, `distance_m`) are labelled calculated.

mod error;
mod export;
mod mp4;
mod proto;
mod sei;

#[cfg(not(target_arch = "wasm32"))]
mod cli;
#[cfg(target_arch = "wasm32")]
mod wasm_api;

#[cfg(not(target_arch = "wasm32"))]
pub use cli::run_cli;
pub use error::{ParseError, NO_SEI_EXPLANATION};
pub use export::{to_csv, to_json, Column, COLUMNS};
pub use mp4::{
    parse, AutopilotState, Clip, DurationSource, Frame, Gear, ParseOutput, SeiMetadata, VideoInfo,
};

#[cfg(test)]
mod tests;
