use std::fmt;

/// Why a clip had no decodable SEI. Firmware and hardware requirements are the
/// ones stated in the Tesla dashcam README. Parked clips may omit SEI.
pub const NO_SEI_EXPLANATION: &str = "No SEI metadata found. Only clips recorded on Tesla firmware 2025.44.25 or later and HW3 or newer contain SEI data. Clips recorded while parked may not contain SEI.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    Truncated,
    BadBoxSize,
    NoMdat,
    TooManyBoxes,
    TooManyFrames,
}

impl ParseError {
    pub fn code(self) -> &'static str {
        match self {
            ParseError::Truncated => "truncated",
            ParseError::BadBoxSize => "bad_box_size",
            ParseError::NoMdat => "no_mdat",
            ParseError::TooManyBoxes => "too_many_boxes",
            ParseError::TooManyFrames => "too_many_frames",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            ParseError::Truncated => "mp4 is truncated or too short",
            ParseError::BadBoxSize => "mp4 box size is invalid",
            ParseError::NoMdat => "mp4 has no mdat box",
            ParseError::TooManyBoxes => "mp4 declares too many boxes",
            ParseError::TooManyFrames => "mp4 has too many frames",
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for ParseError {}
