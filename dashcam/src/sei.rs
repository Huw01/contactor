use crate::mp4::SeiMetadata;
use crate::proto;

/// Bytes of `0x42` scanned after index 3 before giving up. A Tesla UUID is 16
/// bytes; this bound only stops a hostile NAL from being walked in full.
const MAX_SEI_SCAN: usize = 4096;
/// Protobuf bodies larger than this are treated as malformed and skipped.
const MAX_SEI_PROTO: usize = 65_536;

/// Drop `0x03` bytes that follow two `0x00` bytes (H.264 emulation prevention).
pub(crate) fn strip_epb(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0u8;
    for &b in data {
        if zeros >= 2 && b == 0x03 {
            zeros = 0;
            continue;
        }
        out.push(b);
        zeros = if b == 0 {
            zeros.saturating_add(1).min(2)
        } else {
            0
        };
    }
    out
}

/// Reference framing: type 6, payload type 5, at least one `0x42` from index 3,
/// then `0x69`. The protobuf is the following bytes except the final RBSP byte,
/// after emulation-prevention removal. Anything else is not a Tesla user-data SEI.
pub(crate) fn sei_from_nal(nal: &[u8]) -> Option<SeiMetadata> {
    if nal.len() < 2 || (nal[0] & 0x1f) != 6 || nal[1] != 5 {
        return None;
    }
    let end = nal.len() - 1;
    if 3 >= end || nal[3] != 0x42 {
        return None;
    }
    let mut i = 3usize;
    let limit = i.saturating_add(MAX_SEI_SCAN).min(end);
    while i < limit && nal[i] == 0x42 {
        i += 1;
    }
    if i >= end || nal[i] != 0x69 {
        return None;
    }
    let payload = &nal[i + 1..end];
    if payload.len() > MAX_SEI_PROTO {
        return None;
    }
    proto::decode(&strip_epb(payload)).ok()
}
