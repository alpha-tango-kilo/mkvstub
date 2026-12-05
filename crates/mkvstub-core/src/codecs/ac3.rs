//! Dolby Digital, AC-3 (`A_AC3`), as specified by ATSC A/52.
//!
//! There's no `CodecPrivate`. Each frame is the smallest AC-3 frame (32
//! kbit/s at 48 kHz, 128 bytes, 1536 samples). Its first audio block sends
//! the coarsest exponents and bit allocation parameters with SNR offsets of
//! zero, which A/52 defines as "no mantissa bits at all": silence. The other
//! five blocks reuse everything.

use bitstream_io::{BigEndian, BitWrite, BitWriter};
use crc::{CRC_16_UMTS, Crc};

use super::{CodecImpl, Frame};
use crate::{
    resolve::{Params, Track},
    spec::ChannelLayout,
};

/// AC-3 audio.
pub(crate) struct Ac3;

/// Samples per frame: six blocks of 256.
pub(super) const SAMPLES_PER_FRAME: u64 = 1536;

/// The sample rate, in Hz.
pub(super) const SAMPLE_RATE: u64 = 48_000;

/// A frame's length in nanoseconds: 32 ms.
pub(super) const FRAME_NS: u64 =
    SAMPLES_PER_FRAME * 1_000_000_000 / SAMPLE_RATE;

/// A frame's size in bytes: 32 kbit/s at 48 kHz, `frmsizecod` 0.
const FRAME_SIZE: usize = 128;

/// The byte where the first CRC's coverage ends: 5/8 of the frame.
const FIVE_EIGHTHS: usize = FRAME_SIZE * 5 / 8;

/// A/52's CRC-16: polynomial 0x8005, most significant bit first.
pub(super) const CRC_16: Crc<u16> = Crc::<u16>::new(&CRC_16_UMTS);

/// The layouts AC-3's audio coding modes and LFE flag define.
pub(super) const LAYOUTS: [ChannelLayout; 7] = [
    ChannelLayout::Mono,
    ChannelLayout::Stereo,
    ChannelLayout::Stereo1,
    ChannelLayout::Surround,
    ChannelLayout::Quad,
    ChannelLayout::Five,
    ChannelLayout::FivePointOne,
];

/// A layout's audio coding mode, as front/rear channel counts, and whether
/// it has an LFE channel. `4.0` is 3/1 (left, centre, right, surround).
pub(super) const fn coding_mode(layout: ChannelLayout) -> (u8, bool) {
    match layout {
        ChannelLayout::Mono => (1, false),     // 1/0
        ChannelLayout::Stereo => (2, false),   // 2/0
        ChannelLayout::Stereo1 => (2, true),   // 2/0 + LFE
        ChannelLayout::Surround => (3, false), // 3/0
        ChannelLayout::Quad => (5, false),     // 3/1
        ChannelLayout::Five => (7, false),     // 3/2
        ChannelLayout::FivePointOne => (7, true), // 3/2 + LFE
        ChannelLayout::SixPointOne | ChannelLayout::SevenPointOne => {
            panic!("not an AC-3 layout")
        },
    }
}

/// Full-bandwidth channels for each audio coding mode.
pub(super) const FULL_BANDWIDTH_CHANNELS: [u8; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

impl CodecImpl for Ac3 {
    fn channel_layouts(&self) -> &'static [ChannelLayout] {
        &LAYOUTS
    }

    /// Enough frames to cover the file.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let frame = frame(layout(track));
        (0..duration_ns.div_ceil(FRAME_NS))
            .map(|_| Frame {
                data: frame.clone(),
                duration_ns: FRAME_NS,
                keyframe: true,
            })
            .collect()
    }
}

/// A silent frame for a layout.
fn frame(layout: ChannelLayout) -> Vec<u8> {
    let (acmod, lfe) = coding_mode(layout);
    let channels = FULL_BANDWIDTH_CHANNELS[usize::from(acmod)];
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        // syncinfo
        w.write::<16, u16>(0x0B77)?; // syncword
        w.write::<16, u16>(0)?; // crc1, filled in below
        w.write::<2, u8>(0)?; // fscod: 48 kHz
        w.write::<6, u8>(0)?; // frmsizecod: 32 kbit/s

        // bsi
        w.write::<5, u8>(8)?; // bsid: this version of A/52
        w.write::<3, u8>(0)?; // bsmod: complete main service
        w.write::<3, u8>(acmod)?;
        if acmod & 1 != 0 && acmod != 1 {
            w.write::<2, u8>(0)?; // cmixlev: -3 dB
        }
        if acmod & 4 != 0 {
            w.write::<2, u8>(0)?; // surmixlev: -3 dB
        }
        if acmod == 2 {
            w.write::<2, u8>(0)?; // dsurmod: not indicated
        }
        w.write_bit(lfe)?; // lfeon
        w.write::<5, u8>(31)?; // dialnorm: -31 dB
        w.write_bit(false)?; // compre
        w.write_bit(false)?; // langcode
        w.write_bit(false)?; // audprodie
        w.write_bit(false)?; // copyrightb
        w.write_bit(false)?; // origbs
        w.write_bit(false)?; // timecod1e
        w.write_bit(false)?; // timecod2e
        w.write_bit(false)?; // addbsie

        for block in 0..6 {
            audio_block(&mut w, block == 0, acmod, channels, lfe)?;
        }
        w.byte_align()
    })()
    .expect("writing to memory");

    let mut frame = w.into_writer();
    assert!(frame.len() <= FRAME_SIZE - 3, "fits in the smallest frame");
    // Zero auxiliary data, then auxdatae and crcrsv (0) and crc2.
    frame.resize(FRAME_SIZE - 2, 0);
    let crc1 = crc1(&frame[4..FIVE_EIGHTHS]);
    frame[2..4].copy_from_slice(&crc1.to_be_bytes());
    let crc2 = CRC_16.checksum(&frame[FIVE_EIGHTHS..]);
    frame.extend(crc2.to_be_bytes());
    frame
}

/// One audio block. Only the first sends exponents and bit allocation; the
/// rest reuse them.
fn audio_block(
    w: &mut BitWriter<Vec<u8>, BigEndian>,
    first: bool,
    acmod: u8,
    channels: u8,
    lfe: bool,
) -> std::io::Result<()> {
    for _ in 0..channels {
        w.write_bit(false)?; // blksw: long transform
    }
    for _ in 0..channels {
        w.write_bit(false)?; // dithflag: no dither
    }
    w.write_bit(false)?; // dynrnge
    w.write_bit(first)?; // cplstre: coupling strategy sent in block 0
    if first {
        w.write_bit(false)?; // cplinu: no coupling
    }
    if acmod == 2 {
        w.write_bit(first)?; // rematstr: sent in block 0
        if first {
            w.write::<4, u8>(0)?; // rematflg for 4 bands: no rematrixing
        }
    }
    for _ in 0..channels {
        // chexpstr: D45 (coarsest) in block 0, then reuse.
        w.write::<2, u8>(if first { 3 } else { 0 })?;
    }
    if lfe {
        w.write_bit(first)?; // lfeexpstr: D15 in block 0, then reuse
    }
    if first {
        for _ in 0..channels {
            // chbwcod 0: the narrowest bandwidth, 73 coefficients.
            w.write::<6, u8>(0)?;
        }
        for _ in 0..channels {
            // An absolute exponent, then 6 groups of 3 unchanged exponents:
            // each delta of 0 is coded as 2, so a group is 25*2 + 5*2 + 2.
            w.write::<4, u8>(15)?;
            for _ in 0..6 {
                w.write::<7, u8>(62)?;
            }
            w.write::<2, u8>(0)?; // gainrng
        }
        if lfe {
            // The LFE channel's 7 coefficients: 2 groups.
            w.write::<4, u8>(15)?;
            w.write::<7, u8>(62)?;
            w.write::<7, u8>(62)?;
        }
    }
    w.write_bit(first)?; // baie: bit allocation parameters in block 0
    if first {
        w.write::<2, u8>(2)?; // sdcycod
        w.write::<2, u8>(1)?; // fdcycod
        w.write::<2, u8>(1)?; // sgaincod
        w.write::<2, u8>(2)?; // dbpbcod
        w.write::<3, u8>(7)?; // floorcod
    }
    w.write_bit(first)?; // snroffste: SNR offsets in block 0
    if first {
        // All offsets zero: every channel's bit allocation is zero, so no
        // mantissa bits are coded.
        w.write::<6, u8>(0)?; // csnroffst
        for _ in 0..u8::from(lfe) + channels {
            w.write::<4, u8>(0)?; // fsnroffst
            w.write::<3, u8>(0)?; // fgaincod
        }
    }
    w.write_bit(false)?; // deltbaie
    w.write_bit(false) // skiple
}

/// The first CRC, which comes before the data it protects: the value that
/// makes the CRC of itself followed by `data` zero. That's the CRC of
/// `data` divided by x once per bit that follows the CRC, modulo the
/// polynomial (A/52 annex).
fn crc1(data: &[u8]) -> u16 {
    let mut crc = u32::from(CRC_16.checksum(data));
    for _ in 0..(data.len() + 2) * 8 {
        // Divide by x modulo x^16 + x^15 + x^2 + 1.
        if crc & 1 != 0 {
            crc ^= 0x1_8005;
        }
        crc >>= 1;
    }
    u16::try_from(crc).expect("a 16-bit remainder")
}

pub(super) fn layout(track: &Track) -> ChannelLayout {
    match &track.params {
        Params::Audio(audio) => audio.layout,
        _ => unreachable!("AC-3 and E-AC-3 tracks are audio"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crcs_check_out() {
        for layout in LAYOUTS {
            let frame = frame(layout);
            assert_eq!(frame.len(), FRAME_SIZE);
            // Each CRC makes its part of the frame check to zero.
            assert_eq!(
                CRC_16.checksum(&frame[2..FIVE_EIGHTHS]),
                0,
                "{layout:?}"
            );
            assert_eq!(
                CRC_16.checksum(&frame[FIVE_EIGHTHS..]),
                0,
                "{layout:?}"
            );
        }
    }
}
