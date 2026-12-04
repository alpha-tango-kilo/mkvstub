//! MPEG-1 Audio Layer III (`A_MPEG/L3`).
//!
//! There's no `CodecPrivate`. Each frame is a header, side information
//! that's all zero (no main data, every granule empty, which decodes as
//! silence) and zero padding up to the frame's size.

use super::{CodecImpl, Frame};
use crate::{
    resolve::{Params, Track},
    spec::ChannelLayout,
};

/// MP3 audio.
pub(crate) struct Mp3;

/// MP3 carries mono or stereo.
const LAYOUTS: [ChannelLayout; 2] =
    [ChannelLayout::Mono, ChannelLayout::Stereo];

/// Samples per MPEG-1 Layer III frame.
const SAMPLES_PER_FRAME: u64 = 1152;

/// The sample rate, in Hz.
const SAMPLE_RATE: u64 = 48_000;

/// A frame's length in nanoseconds: 24 ms.
const FRAME_NS: u64 = SAMPLES_PER_FRAME * 1_000_000_000 / SAMPLE_RATE;

/// The bit rate, in bits per second: 32 kbit/s, the lowest standard rate,
/// for the smallest frames.
const BIT_RATE: u64 = 32_000;

/// A frame's size in bytes: 144 times the bit rate over the sample rate.
const FRAME_SIZE: usize = (144 * BIT_RATE / SAMPLE_RATE) as usize;

impl CodecImpl for Mp3 {
    fn channel_layouts(&self) -> &'static [ChannelLayout] {
        &LAYOUTS
    }

    /// Enough frames to cover the file.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let frame = frame(layout(track) == ChannelLayout::Mono);
        (0..duration_ns.div_ceil(FRAME_NS))
            .map(|_| Frame {
                data: frame.clone(),
                duration_ns: FRAME_NS,
                keyframe: true,
            })
            .collect()
    }
}

/// A silent frame.
fn frame(mono: bool) -> Vec<u8> {
    let header = [
        // Frame sync, MPEG-1, Layer III, no CRC.
        0xFF,
        0xFB,
        // Bit rate index 1 (32 kbit/s), sample rate index 1 (48 kHz), no
        // padding, no private bit.
        0b0001_0100,
        // Channel mode (single channel or stereo), no mode extension, not
        // copyrighted, a copy, no emphasis.
        if mono { 0b1100_0000 } else { 0b0000_0000 },
    ];
    // The side information (17 bytes for mono, 32 for stereo) and the rest
    // of the frame are zero.
    let mut frame = vec![0; FRAME_SIZE];
    frame[..header.len()].copy_from_slice(&header);
    frame
}

fn layout(track: &Track) -> ChannelLayout {
    match &track.params {
        Params::Audio(audio) => audio.layout,
        _ => unreachable!("MP3 tracks are audio"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        assert_eq!(FRAME_SIZE, 96);
        assert_eq!(FRAME_NS, 24_000_000);
        assert_eq!(&frame(true)[..4], [0xFF, 0xFB, 0x14, 0xC0]);
        assert!(frame(false)[4..].iter().all(|&byte| byte == 0));
    }
}
