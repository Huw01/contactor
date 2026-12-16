use crate::mp4::{AutopilotState, Gear, SeiMetadata};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProtoError;

struct Cursor<'a> {
    buf: &'a [u8],
    i: usize,
}

impl<'a> Cursor<'a> {
    fn u8(&mut self) -> Result<u8, ProtoError> {
        let b = *self.buf.get(self.i).ok_or(ProtoError)?;
        self.i += 1;
        Ok(b)
    }

    fn advance(&mut self, n: usize) -> Result<&'a [u8], ProtoError> {
        let end = self.i.checked_add(n).ok_or(ProtoError)?;
        if end > self.buf.len() {
            return Err(ProtoError);
        }
        let s = &self.buf[self.i..end];
        self.i = end;
        Ok(s)
    }

    fn varint(&mut self) -> Result<u64, ProtoError> {
        let mut n = 0u64;
        let mut shift = 0u32;
        for _ in 0..10 {
            let b = self.u8()?;
            let piece = u64::from(b & 0x7f);
            if shift == 63 && piece > 1 {
                return Err(ProtoError);
            }
            n |= piece << shift;
            if b & 0x80 == 0 {
                return Ok(n);
            }
            shift += 7;
            if shift > 63 {
                return Err(ProtoError);
            }
        }
        Err(ProtoError)
    }

    fn skip(&mut self, wt: u32) -> Result<(), ProtoError> {
        match wt {
            0 => {
                self.varint()?;
                Ok(())
            }
            1 => {
                self.advance(8)?;
                Ok(())
            }
            2 => {
                let n = self.varint()?;
                let n = usize::try_from(n).map_err(|_| ProtoError)?;
                self.advance(n)?;
                Ok(())
            }
            5 => {
                self.advance(4)?;
                Ok(())
            }
            _ => Err(ProtoError),
        }
    }

    fn u32(&mut self) -> Result<u32, ProtoError> {
        let n = self.varint()?;
        u32::try_from(n).map_err(|_| ProtoError)
    }

    fn i32(&mut self) -> Result<i32, ProtoError> {
        let n = self.varint()?;
        Ok((n as u32) as i32)
    }

    fn f32(&mut self) -> Result<f32, ProtoError> {
        let b = self.advance(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn f64(&mut self) -> Result<f64, ProtoError> {
        let b = self.advance(8)?;
        Ok(f64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
}

fn known(num: u32, wt: u32) -> bool {
    matches!(
        (num, wt),
        (1, 0)
            | (2, 0)
            | (3, 0)
            | (4, 5)
            | (5, 5)
            | (6, 5)
            | (7, 0)
            | (8, 0)
            | (9, 0)
            | (10, 0)
            | (11, 1)
            | (12, 1)
            | (13, 1)
            | (14, 1)
            | (15, 1)
            | (16, 1)
    )
}

/// proto3 `SeiMetadata`. Unknown field numbers are skipped. A known field with
/// an unexpected wire type is skipped the same way. The buffer must be consumed
/// exactly; a truncated or illegal wire type fails the message.
pub(crate) fn decode(buf: &[u8]) -> Result<SeiMetadata, ProtoError> {
    let mut c = Cursor { buf, i: 0 };
    let mut m = SeiMetadata::default();
    while c.i < c.buf.len() {
        let key = c.varint()?;
        let wt = (key & 7) as u32;
        let num = (key >> 3) as u32;
        if num == 0 {
            return Err(ProtoError);
        }
        if !known(num, wt) {
            c.skip(wt)?;
            continue;
        }
        match num {
            1 => m.version = c.u32()?,
            2 => m.gear_state = Gear::from_i32(c.i32()?),
            3 => m.frame_seq_no = c.varint()?,
            4 => m.vehicle_speed_mps = c.f32()?,
            5 => m.accelerator_pedal_position = c.f32()?,
            6 => m.steering_wheel_angle = c.f32()?,
            7 => m.blinker_on_left = c.varint()? != 0,
            8 => m.blinker_on_right = c.varint()? != 0,
            9 => m.brake_applied = c.varint()? != 0,
            10 => m.autopilot_state = AutopilotState::from_i32(c.i32()?),
            11 => m.latitude_deg = c.f64()?,
            12 => m.longitude_deg = c.f64()?,
            13 => m.heading_deg = c.f64()?,
            14 => m.linear_acceleration_mps2_x = c.f64()?,
            15 => m.linear_acceleration_mps2_y = c.f64()?,
            16 => m.linear_acceleration_mps2_z = c.f64()?,
            _ => c.skip(wt)?,
        }
    }
    Ok(m)
}
