//! Dolby Digital Plus, E-AC-3 (`A_EAC3`), as specified by ATSC A/52
//! annex E.
//!
//! There's no `CodecPrivate`. Each frame is one independent stream of six
//! audio blocks (1536 samples). Like the AC-3 stub, its exponents are the
//! coarsest possible and its frame-level SNR offsets are zero, which zeroes
//! every bit allocation (ffmpeg's `snr_offset == -960`): no mantissa bits,
//! so silence. Unlike AC-3, the frame is only as long as its bits need.

use bitstream_io::{BigEndian, BitWrite, BitWriter};

use super::{
    CodecImpl, Frame, ParamWarning, ReadParams, Stored,
    ac3::{
        CRC_16, FRAME_NS, FULL_BANDWIDTH_CHANNELS, LAYOUTS, coding_mode,
        layout, read_layout,
    },
};
use crate::{codec::Codec, resolve::Track, spec::ChannelLayout};

/// E-AC-3 audio.
pub(crate) struct Eac3;

impl CodecImpl for Eac3 {
    fn channel_layouts(&self) -> &'static [ChannelLayout] {
        &LAYOUTS
    }

    /// The layout, from the first frame.
    fn read_params(
        &self,
        stored: Stored<'_>,
        warnings: &mut Vec<ParamWarning>,
    ) -> ReadParams {
        ReadParams {
            channel_layout: read_layout(
                Codec::Ddp,
                stored.first_frame,
                warnings,
            ),
            ..ReadParams::default()
        }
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
    // The frame size goes in the header, so the body is written first and
    // measured.
    let body = body(acmod, channels, lfe);
    // Whole 16-bit words: the sync word and header (5 bytes), the body, a
    // spare byte for the auxiliary data and encoder information flags (both
    // zero), and the CRC.
    let size = (2 + 3 + body.len() + 1 + 2).next_multiple_of(2);
    let words = u16::try_from(size / 2 - 1).expect("frame under 4 KiB");

    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        w.write::<16, u16>(0x0B77)?; // syncword
        w.write::<2, u8>(0)?; // strmtyp: independent
        w.write::<3, u8>(0)?; // substreamid
        w.write::<11, u16>(words)?; // frmsiz: words minus one
        w.write::<2, u8>(0)?; // fscod: 48 kHz
        w.write::<2, u8>(3)?; // numblkscod: 6 blocks
        w.write::<3, u8>(acmod)?;
        w.write_bit(lfe) // lfeon
    })()
    .expect("writing to memory");
    // The header is exactly 40 bits; the body follows on a byte boundary.
    let mut frame = w.into_writer();
    frame.extend(body);
    frame.resize(size - 2, 0);
    let crc = CRC_16.checksum(&frame[2..]);
    frame.extend(crc.to_be_bytes());
    frame
}

/// The rest of the bit stream information, the frame-level audio info and
/// the six audio blocks, padded to a byte.
fn body(acmod: u8, channels: u8, lfe: bool) -> Vec<u8> {
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        // bsi
        w.write::<5, u8>(16)?; // bsid: E-AC-3
        w.write::<5, u8>(31)?; // dialnorm: -31 dB
        w.write_bit(false)?; // compre
        w.write_bit(false)?; // mixmdate
        w.write_bit(false)?; // infomdate
        w.write_bit(false)?; // addbsie

        // audfrm
        w.write_bit(true)?; // expstre: exponent strategy per block
        w.write_bit(false)?; // ahte: no adaptive hybrid transform
        w.write::<2, u8>(0)?; // snroffststr: one SNR offset for the frame
        w.write_bit(false)?; // transproce
        w.write_bit(false)?; // blkswe
        w.write_bit(true)?; // dithflage: dither flags sent per block
        w.write_bit(false)?; // bamode: default bit allocation parameters
        w.write_bit(false)?; // frmfgaincode
        w.write_bit(false)?; // dbaflde
        w.write_bit(false)?; // skipflde
        w.write_bit(false)?; // spxattene
        if acmod > 1 {
            // Coupling: block 0 states it's off, later blocks keep it.
            w.write_bit(false)?; // cplinu, block 0
            for _ in 1..6 {
                w.write_bit(false)?; // cplstre
            }
        }
        for block in 0..6 {
            for _ in 0..channels {
                // chexpstr: D45 (coarsest) in block 0, then reuse.
                w.write::<2, u8>(if block == 0 { 3 } else { 0 })?;
            }
        }
        if lfe {
            for block in 0..6 {
                w.write_bit(block == 0)?; // lfeexpstr: D15, then reuse
            }
        }
        // Converter exponent strategies, always present for an independent
        // stream of six blocks.
        for _ in 0..channels {
            w.write::<5, u8>(0)?;
        }
        // Frame SNR offsets of zero: every bit allocation is zero.
        w.write::<6, u8>(0)?; // frmcsnroffst
        w.write::<4, u8>(0)?; // frmfsnroffst
        w.write_bit(false)?; // blkstrtinfoe

        for block in 0..6 {
            audio_block(&mut w, block == 0, acmod, channels, lfe)?;
        }
        w.byte_align()
    })()
    .expect("writing to memory");
    w.into_writer()
}

/// One audio block. Only the first sends exponents; the rest reuse them.
fn audio_block(
    w: &mut BitWriter<Vec<u8>, BigEndian>,
    first: bool,
    acmod: u8,
    channels: u8,
    lfe: bool,
) -> std::io::Result<()> {
    for _ in 0..channels {
        w.write_bit(false)?; // dithflag: no dither, so exact silence
    }
    w.write_bit(false)?; // dynrnge
    if first {
        w.write_bit(false)?; // spxinu: no spectral extension
    } else {
        w.write_bit(false)?; // spxstre: keep it off
    }
    if acmod == 2 {
        if !first {
            w.write_bit(false)?; // rematstr: keep block 0's flags
        } else {
            w.write::<4, u8>(0)?; // rematflg for 4 bands: no rematrixing
        }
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
    w.write_bit(false) // convsnroffste
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_read_back() {
        for layout in LAYOUTS {
            let mut warnings = Vec::new();
            assert_eq!(
                read_layout(Codec::Ddp, Some(&frame(layout)), &mut warnings),
                Some(layout)
            );
            assert_eq!(warnings, []);
        }
    }

    #[test]
    fn frames_check_out() {
        for layout in LAYOUTS {
            let frame = frame(layout);
            assert_eq!(frame.len() % 2, 0, "{layout:?}");
            let words = u16::from_be_bytes([frame[2], frame[3]]) & 0x07FF;
            assert_eq!(usize::from(words + 1) * 2, frame.len(), "{layout:?}");
            assert_eq!(CRC_16.checksum(&frame[2..]), 0, "{layout:?}");
        }
    }
}
