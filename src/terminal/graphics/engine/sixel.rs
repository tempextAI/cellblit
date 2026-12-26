//! The bounded SIXEL frame encoder behind [`Encoder::encode_indexed`]: the
//! cursor save/CUP/restore envelope, the DCS body with per-band colour planes
//! and run-length encoding, and the byte ceiling that every append is
//! checked against. Kept apart from `lib.rs` so that file stays about the
//! protocol contract and the Kitty/iTerm2 paths.

use super::{
    CellPlacement, ESC, EncodeError, Encoder, IndexedRaster, SIXEL_ROWS_PER_BAND, Transport,
};

impl Encoder {
    /// Build the complete, transport-wrapped SIXEL frame for one indexed raster
    /// directly into a bounded buffer. Every append is checked against
    /// `max_sixel_bytes` (with checked arithmetic) before it is written, so the
    /// returned frame can never exceed the ceiling. On failure the partial
    /// buffer is discarded and [`EncodeError::SixelTooLarge`] is returned,
    /// where `actual` is the exact total length that the failed append would
    /// have required.
    pub(super) fn encode_sixel_frame(
        &self,
        raster: &IndexedRaster,
        placement: CellPlacement,
    ) -> Result<Vec<u8>, EncodeError> {
        let tmux = self.transport == Transport::TmuxPassthrough;
        let mut frame = BoundedFrame::new(self.max_sixel_bytes, tmux);

        // Cursor save + one-based CUP. These bytes are never tmux-doubled.
        let row = u32::from(placement.row) + 1;
        let column = u32::from(placement.column) + 1;
        let prefix = format!("\x1b[s\x1b[{row};{column}H");
        frame.push_raw(prefix.as_bytes())?;

        if tmux {
            frame.push_raw(b"\x1bPtmux;")?;
        }

        // DCS body. Under tmux, escape bytes inside this body are doubled.
        write_sixel_body(&mut frame, raster)?;

        if tmux {
            frame.push_raw(b"\x1b\\")?;
        }

        // Cursor restore. Never tmux-doubled.
        frame.push_raw(b"\x1b[u")?;

        Ok(frame.into_buffer())
    }
}

/// Append-only buffer that bounds the complete returned SIXEL frame. Every
/// append uses checked arithmetic against `limit` and fails with
/// [`EncodeError::SixelTooLarge`] before the limit is exceeded.
struct BoundedFrame {
    buffer: Vec<u8>,
    limit: usize,
    tmux: bool,
}

impl BoundedFrame {
    fn new(limit: usize, tmux: bool) -> Self {
        Self {
            buffer: Vec::new(),
            limit,
            tmux,
        }
    }

    fn into_buffer(self) -> Vec<u8> {
        self.buffer
    }

    /// Append bytes that are emitted verbatim regardless of transport: cursor
    /// CSI and tmux wrapper delimiters. Escape bytes here are never doubled.
    fn push_raw(&mut self, slice: &[u8]) -> Result<(), EncodeError> {
        let new_len = self.checked_total(slice.len())?;
        if new_len > self.limit {
            return Err(self.too_large(new_len));
        }
        self.buffer.extend_from_slice(slice);
        Ok(())
    }

    /// Append protocol-body bytes. Under tmux, each escape byte is doubled, so
    /// its cost is two; all other bytes cost one.
    fn push_protocol(&mut self, slice: &[u8]) -> Result<(), EncodeError> {
        let escapes = if self.tmux {
            slice
                .iter()
                .fold(0usize, |acc, &byte| acc + usize::from(byte == ESC))
        } else {
            0
        };
        let cost = slice
            .len()
            .checked_add(escapes)
            .ok_or_else(|| self.too_large(usize::MAX))?;
        let new_len = self.checked_total(cost)?;
        if new_len > self.limit {
            return Err(self.too_large(new_len));
        }
        if self.tmux {
            for &byte in slice {
                if byte == ESC {
                    self.buffer.push(ESC);
                }
                self.buffer.push(byte);
            }
        } else {
            self.buffer.extend_from_slice(slice);
        }
        Ok(())
    }

    /// Append one protocol-body byte. Cost is two for an escape byte under tmux.
    fn push_protocol_byte(&mut self, byte: u8) -> Result<(), EncodeError> {
        let cost = if self.tmux && byte == ESC { 2 } else { 1 };
        let new_len = self.checked_total(cost)?;
        if new_len > self.limit {
            return Err(self.too_large(new_len));
        }
        if self.tmux && byte == ESC {
            self.buffer.push(ESC);
        }
        self.buffer.push(byte);
        Ok(())
    }

    fn checked_total(&self, add: usize) -> Result<usize, EncodeError> {
        self.buffer
            .len()
            .checked_add(add)
            .ok_or_else(|| self.too_large(usize::MAX))
    }

    const fn too_large(&self, actual: usize) -> EncodeError {
        EncodeError::SixelTooLarge {
            actual,
            limit: self.limit,
        }
    }
}

/// Write the SIXEL DCS body (from `ESC P 0;1;0 q` through the string
/// terminator) into the bounded frame.
fn write_sixel_body(frame: &mut BoundedFrame, raster: &IndexedRaster) -> Result<(), EncodeError> {
    let palette = raster.palette();
    let pixels = raster.pixels();
    let palette_len = palette.len();
    let width = raster.width() as usize;
    let height = raster.height() as usize;

    // Classify palette usage. Used indices with alpha in 1..=254 cannot be
    // preserved by SIXEL; used indices with alpha 0 are transparent (no paint,
    // no declaration); used indices with alpha 255 are opaque.
    let mut used = vec![false; palette_len];
    for &index in pixels {
        used[index as usize] = true;
    }
    for (entry_index, is_used) in used.iter().enumerate() {
        if *is_used {
            let alpha = palette[entry_index][3];
            if alpha != 0 && alpha != 255 {
                return Err(EncodeError::PartialAlphaUnsupported {
                    palette_index: entry_index as u8,
                    alpha,
                });
            }
        }
    }
    let used_opaque: Vec<u8> = (0..palette_len)
        .filter(|&entry_index| used[entry_index] && palette[entry_index][3] == 255)
        .map(|entry_index| entry_index as u8)
        .collect();

    // DCS: P2=1 leaves uncovered pixels transparent. No spaces between params.
    frame.push_protocol(b"\x1bP0;1;0q")?;
    // Raster attributes: "Pan;Pad;Ph;Pv" with unit aspect ratio.
    frame.push_protocol(b"\"1;1;")?;
    push_decimal(frame, width)?;
    frame.push_protocol(b";")?;
    push_decimal(frame, height)?;
    // One RGB declaration per used opaque entry. Channels scaled to 0..=100 via
    // (value*100+127)/255 (round-to-nearest percent).
    for &index in &used_opaque {
        let [red, green, blue, _] = palette[index as usize];
        frame.push_protocol(b"#")?;
        push_decimal(frame, index as usize)?;
        frame.push_protocol(b";2;")?;
        push_decimal(frame, ((u32::from(red) * 100 + 127) / 255) as usize)?;
        frame.push_protocol(b";")?;
        push_decimal(frame, ((u32::from(green) * 100 + 127) / 255) as usize)?;
        frame.push_protocol(b";")?;
        push_decimal(frame, ((u32::from(blue) * 100 + 127) / 255) as usize)?;
    }

    if !used_opaque.is_empty() {
        // One mask byte per (color, column) per band. Reused across bands.
        let mut mask = vec![0u8; palette_len * width];
        let mut band_active = vec![false; palette_len];
        let bands = height.div_ceil(SIXEL_ROWS_PER_BAND);
        for band in 0..bands {
            mask.fill(0);
            band_active.fill(false);
            let row_start = band * SIXEL_ROWS_PER_BAND;
            let row_end = (row_start + SIXEL_ROWS_PER_BAND).min(height);
            for row in row_start..row_end {
                let bit = 1u8 << (row - row_start);
                let row_base = row * width;
                for col in 0..width {
                    let index = pixels[row_base + col];
                    if palette[index as usize][3] == 255 {
                        mask[index as usize * width + col] |= bit;
                        band_active[index as usize] = true;
                    }
                }
            }
            // Emit only the opaque color planes that have at least one set bit in
            // this band. Unused/transparent planes contribute nothing, and `$`
            // separates only the active planes.
            let active: Vec<u8> = used_opaque
                .iter()
                .copied()
                .filter(|&index| band_active[index as usize])
                .collect();
            for (plane, &index) in active.iter().enumerate() {
                frame.push_protocol(b"#")?;
                push_decimal(frame, index as usize)?;
                let plane_start = index as usize * width;
                push_rle(&mask[plane_start..plane_start + width], frame)?;
                if plane + 1 < active.len() {
                    frame.push_protocol(b"$")?;
                }
            }
            // Bands always advance; a fully transparent band still emits the
            // separator when another band follows.
            if band + 1 < bands {
                frame.push_protocol(b"-")?;
            }
        }
    }

    // String terminator.
    frame.push_protocol(b"\x1b\\")?;
    Ok(())
}

/// Write `value` as decimal ASCII into the bounded frame.
fn push_decimal(frame: &mut BoundedFrame, mut value: usize) -> Result<(), EncodeError> {
    if value == 0 {
        frame.push_protocol_byte(b'0')?;
        return Ok(());
    }
    let mut digits = [0u8; 20];
    let mut length = 0;
    while value > 0 {
        digits[length] = b'0' + (value % 10) as u8;
        length += 1;
        value /= 10;
    }
    for position in 0..length {
        frame.push_protocol_byte(digits[length - 1 - position])?;
    }
    Ok(())
}

/// Run-length encode one color plane of a SIXEL band into the bounded frame.
/// Each byte is a 6-bit column mask; the emitted character is `63 + mask`.
/// Runs of four or more identical columns use `!<count><char>`; shorter runs
/// stay literal.
fn push_rle(plane: &[u8], frame: &mut BoundedFrame) -> Result<(), EncodeError> {
    let mut cursor = 0;
    let length = plane.len();
    while cursor < length {
        let value = plane[cursor];
        let mut run = 1usize;
        while cursor + run < length && plane[cursor + run] == value {
            run += 1;
        }
        let sixel_char = 63u8 + value;
        if run >= 4 {
            frame.push_protocol_byte(b'!')?;
            push_decimal(frame, run)?;
            frame.push_protocol_byte(sixel_char)?;
        } else {
            for _ in 0..run {
                frame.push_protocol_byte(sixel_char)?;
            }
        }
        cursor += run;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{BoundedFrame, EncodeError};

    /// Negative control: replaced `checked_add` with wrapping `+` in
    /// `checked_total`; observed failing on 2026-10-25.
    #[test]
    fn checked_total_reports_overflow_as_sixel_too_large() -> Result<(), EncodeError> {
        let mut frame = BoundedFrame::new(10, false);
        frame.push_raw(b"abc")?;
        // 3 buffered bytes + usize::MAX overflows usize.
        assert_eq!(
            frame.checked_total(usize::MAX),
            Err(EncodeError::SixelTooLarge {
                actual: usize::MAX,
                limit: 10
            })
        );
        // A sum that fits is returned as is, even above the limit; the limit
        // check belongs to the callers.
        assert_eq!(frame.checked_total(2), Ok(5));
        assert_eq!(frame.checked_total(20), Ok(23));
        Ok(())
    }
}
