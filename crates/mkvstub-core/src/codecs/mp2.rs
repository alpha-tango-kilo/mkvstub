//! MPEG-1 Audio Layer II (`A_MPEG/L2`), as broadcast TV uses.
//!
//! There's no `CodecPrivate`. Each frame is a header, then zeros: Layer II
//! starts with each subband's bit allocation, and an allocation of zero
//! means no scale factors or samples follow, so the frame decodes as
//! silence, padded with zeros to its size.

use super::{CodecImpl, Frame};
use crate::{
    resolve::{Params, Track},
    spec::ChannelLayout,
};

/// MP2 audio.
pub(crate) struct Mp2;

/// MP2 carries mono or stereo.
const LAYOUTS: [ChannelLayout; 2] =
    [ChannelLayout::Mono, ChannelLayout::Stereo];

/// Samples per MPEG-1 Layer II frame.
const SAMPLES_PER_FRAME: u64 = 1152;

/// The sample rate, in Hz.
const SAMPLE_RATE: u64 = 48_000;

/// A frame's length in nanoseconds: 24 ms.
const FRAME_NS: u64 = SAMPLES_PER_FRAME * 1_000_000_000 / SAMPLE_RATE;

/// The lowest bit rates Layer II allows for each channel mode, in bits per
/// second, with their `bitrate_index`: 32 kbit/s is for a single channel
/// only, and stereo starts at 64 kbit/s.
const MONO_BIT_RATE: (u64, u8) = (32_000, 1);
const STEREO_BIT_RATE: (u64, u8) = (64_000, 4);

impl CodecImpl for Mp2 {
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
    let (bit_rate, bitrate_index) =
        if mono { MONO_BIT_RATE } else { STEREO_BIT_RATE };
    let header = [
        // Frame sync, MPEG-1, Layer II, no CRC.
        0xFF,
        0xFD,
        // The bit rate, sample rate index 1 (48 kHz), no padding, no
        // private bit.
        bitrate_index << 4 | 0b0100,
        // Channel mode (single channel or stereo), no mode extension, not
        // copyrighted, a copy, no emphasis.
        if mono { 0b1100_0000 } else { 0b0000_0000 },
    ];
    // A frame's size in bytes: 144 times the bit rate over the sample rate.
    let size = usize::try_from(144 * bit_rate / SAMPLE_RATE).expect("small");
    let mut frame = vec![0; size];
    frame[..header.len()].copy_from_slice(&header);
    frame
}

fn layout(track: &Track) -> ChannelLayout {
    match &track.params {
        Params::Audio(audio) => audio.layout,
        _ => unreachable!("MP2 tracks are audio"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames() {
        assert_eq!(FRAME_NS, 24_000_000);
        let (mono, stereo) = (frame(true), frame(false));
        assert_eq!((mono.len(), stereo.len()), (96, 192));
        assert_eq!(&mono[..4], [0xFF, 0xFD, 0x14, 0xC0]);
        assert_eq!(&stereo[..4], [0xFF, 0xFD, 0x44, 0x00]);
        assert!(stereo[4..].iter().all(|&byte| byte == 0));
    }
}
