//! Blu-ray PGS bitmap subtitles (`S_HDMV/PGS`).
//!
//! A Matroska block holds one display set: a sequence of segments, each a
//! type byte, a 16-bit length and its data, without the `PG` headers of a
//! `.sup` file. The stub's display set shows a single opaque pixel.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// PGS subtitles.
pub(crate) struct Pgs;

/// Segment types.
const PALETTE: u8 = 0x14;
const OBJECT: u8 = 0x15;
const PRESENTATION_COMPOSITION: u8 = 0x16;
const WINDOW: u8 = 0x17;
const END: u8 = 0x80;

/// The composition's size: the default video size.
const WIDTH: u16 = 1920;
const HEIGHT: u16 = 1080;

impl CodecImpl for Pgs {
    /// One display set lasting the whole file.
    fn frames(&self, _track: &Track, duration_ns: u64) -> Vec<Frame> {
        let data = [
            segment(PRESENTATION_COMPOSITION, &presentation_composition()),
            segment(WINDOW, &window()),
            segment(PALETTE, &palette()),
            segment(OBJECT, &object()),
            segment(END, &[]),
        ]
        .concat();
        vec![Frame {
            data,
            duration_ns,
            keyframe: true,
        }]
    }
}

/// A segment: its type, its length and its data.
fn segment(kind: u8, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len()).expect("segments under 64 KiB");
    [&[kind][..], &length.to_be_bytes(), data].concat()
}

/// Starts a new epoch showing object 0 in window 0 at the top left.
fn presentation_composition() -> Vec<u8> {
    [
        &WIDTH.to_be_bytes()[..],
        &HEIGHT.to_be_bytes(),
        &[0x10], // frame rate: unused, always 0x10
        &[0, 0], // composition number
        &[0x80], // composition state: epoch start
        &[0],    // palette update flag: no
        &[0],    // palette ID
        &[1],    // number of composition objects
        &[0, 0], // object ID
        &[0],    // window ID
        &[0],    // cropped flag: no
        &[0, 0], // horizontal position
        &[0, 0], // vertical position
    ]
    .concat()
}

/// One 1x1 window at the top left.
fn window() -> Vec<u8> {
    [
        &[1][..], // number of windows
        &[0],     // window ID
        &[0, 0],  // horizontal position
        &[0, 0],  // vertical position
        &[0, 1],  // width
        &[0, 1],  // height
    ]
    .concat()
}

/// A palette with one opaque white entry, colour 1.
fn palette() -> Vec<u8> {
    [
        &[0][..], // palette ID
        &[0],     // palette version
        &[1],     // entry ID
        &[235],   // luminance (Y)
        &[128],   // red difference (Cr)
        &[128],   // blue difference (Cb)
        &[255],   // transparency (alpha): opaque
    ]
    .concat()
}

/// A 1x1 object in colour 1.
fn object() -> Vec<u8> {
    // Run-length encoded: one pixel of colour 1, then end of line.
    let rle = [1, 0, 0];
    let length = u32::try_from(4 + rle.len()).expect("tiny object");
    [
        &[0, 0][..],                // object ID
        &[0],                       // object version
        &[0xC0],                    // first and last fragment
        &length.to_be_bytes()[1..], // data length, 24 bits: size and RLE
        &[0, 1],                    // width
        &[0, 1],                    // height
        &rle,
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resolve::resolve, spec::Spec};

    #[test]
    fn display_set() {
        let toml = "[[video]]\ncodec = \"avc\"\n[[subtitle]]\ncodec = \"pgs\"";
        let file = resolve(&Spec::from_toml(toml).unwrap()).unwrap();
        let frames = Pgs.frames(&file.tracks[1], 83_416_666);
        let hex: Vec<_> =
            frames[0].data.iter().map(|b| format!("{b:02x}")).collect();
        insta::assert_snapshot!(hex.join(" "));
    }
}
