//! DVD VobSub bitmap subtitles (`S_VOBSUB`).
//!
//! The `CodecPrivate` is the text of a VobSub `.idx` file's header, and each
//! block holds one SPU packet: run-length encoded pixels, then a control
//! sequence that sets colours and position and starts the display.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// VobSub subtitles.
pub(crate) struct VobSub;

/// The smallest `.idx` header the players accept: the picture size and the
/// 16-colour palette, with colour 1 white.
const IDX: &str = include_str!("../../assets/subtitles/vobsub.idx");

/// Control commands.
const START_DISPLAY: u8 = 0x01;
const SET_COLOUR: u8 = 0x03;
const SET_CONTRAST: u8 = 0x04;
const SET_DISPLAY_AREA: u8 = 0x05;
const SET_PIXEL_ADDRESSES: u8 = 0x06;
const END_OF_COMMANDS: u8 = 0xFF;

/// Where the pixel data starts: after the packet size and the control
/// sequence's offset.
const PIXELS_OFFSET: u16 = 4;

impl CodecImpl for VobSub {
    fn codec_private(
        &self,
        _track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        Some(IDX.as_bytes().to_vec())
    }

    /// One SPU packet lasting the whole file.
    fn frames(&self, _track: &Track, duration_ns: u64) -> Vec<Frame> {
        vec![Frame {
            data: spu(),
            duration_ns,
            keyframe: true,
        }]
    }
}

/// An SPU packet showing a 2x2 square in palette colour 1.
fn spu() -> Vec<u8> {
    // Each field holds one line: a run of 2 pixels in colour 1 (the 4-bit
    // code `10 01`), padded to a whole byte.
    let pixels = [0x90, 0x90];
    let top = PIXELS_OFFSET;
    let bottom = PIXELS_OFFSET + 1;
    let control_offset = PIXELS_OFFSET + 2;
    let control = [
        // Delay, then the offset of the next sequence: this one, the last.
        &[0, 0][..],
        &control_offset.to_be_bytes(),
        // Pattern pixels use palette entry 1, and are opaque.
        &[SET_COLOUR, 0x00, 0x10],
        &[SET_CONTRAST, 0x00, 0xF0],
        // x from 0 to 1 and y from 0 to 1, 12 bits each.
        &[SET_DISPLAY_AREA, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01],
        &[SET_PIXEL_ADDRESSES],
        &top.to_be_bytes(),
        &bottom.to_be_bytes(),
        &[START_DISPLAY],
        &[END_OF_COMMANDS],
    ]
    .concat();
    let size = u16::try_from(usize::from(control_offset) + control.len())
        .expect("tiny packet");
    [
        &size.to_be_bytes()[..],
        &control_offset.to_be_bytes(),
        &pixels,
        &control,
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet() {
        let packet = spu();
        let size = u16::from_be_bytes([packet[0], packet[1]]);
        assert_eq!(usize::from(size), packet.len());
        let hex: Vec<_> = packet.iter().map(|b| format!("{b:02x}")).collect();
        insta::assert_snapshot!(hex.join(" "));
    }
}
