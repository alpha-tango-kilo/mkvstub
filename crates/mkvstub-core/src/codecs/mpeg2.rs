//! MPEG-2 video (`V_MPEG2`), as DVDs and broadcast TV use (ISO/IEC 13818-2).
//!
//! The `CodecPrivate` is the sequence header and sequence extension, which
//! each frame also starts with, as on a DVD. The stub is two grey intra
//! pictures: every macroblock is intra, and each of its blocks has a DC
//! difference of size 0 and no AC coefficients, 30 bits per macroblock.

use bitstream_io::{BigEndian, BitWrite, BitWriter};

use super::{CodecImpl, Frame};
use crate::{
    resolve::{Params, Track, Video},
    spec::FrameRate,
};

/// MPEG-2 video.
pub(crate) struct Mpeg2;

/// Start code suffixes, after `00 00 01`.
const PICTURE: u8 = 0x00;
const SEQUENCE_HEADER: u8 = 0xB3;
const EXTENSION: u8 = 0xB5;

/// `extension_start_code_identifier` values.
const SEQUENCE_EXTENSION: u8 = 0b0001;
const PICTURE_CODING_EXTENSION: u8 = 0b1000;

/// `picture_coding_type` 1: an intra picture.
const INTRA: u8 = 1;

/// The largest size MPEG-2 can describe: 12 bits in the sequence header
/// and 2 more in its extension.
pub(crate) const MAX_SIZE: u32 = (1 << 14) - 1;

/// `frame_rate_code`'s frame rates, from 1.
const FRAME_RATES: [(u32, u32); 8] = [
    (24_000, 1_001),
    (24, 1),
    (25, 1),
    (30_000, 1_001),
    (30, 1),
    (50, 1),
    (60_000, 1_001),
    (60, 1),
];

type Writer = BitWriter<Vec<u8>, BigEndian>;

impl CodecImpl for Mpeg2 {
    fn codec_private(
        &self,
        track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        Some(sequence_header(video(track)))
    }

    /// Two intra pictures, each lasting half the duration: one frame at the
    /// track's frame rate.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let video = video(track);
        let header = sequence_header(video);
        (0..2)
            .map(|index| Frame {
                data: [&header[..], &picture(video, index)].concat(),
                duration_ns: duration_ns / 2,
                keyframe: true,
            })
            .collect()
    }
}

/// The `frame_rate_code` and the extension's numerator and denominator,
/// `frame_rate_extension_n` and `_d`, that give `rate`: a standard rate
/// times (n + 1) / (d + 1). A standard rate needs no extension, so the
/// extension's smallest values come first. `None` if MPEG-2 can't express
/// the rate.
pub(crate) fn frame_rate_code(rate: FrameRate) -> Option<(u8, u8, u8)> {
    let (numerator, denominator) =
        (u64::from(rate.numerator()), u64::from(rate.denominator()));
    let extensions = (0..4u8).flat_map(|n| (0..32u8).map(move |d| (n, d)));
    extensions
        .flat_map(|(n, d)| (1..=8u8).map(move |code| (code, n, d)))
        .find(|&(code, n, d)| {
            let (base_n, base_d) = FRAME_RATES[usize::from(code - 1)];
            // base_n (n + 1) / (base_d (d + 1)) == numerator / denominator
            u64::from(base_n) * (u64::from(n) + 1) * denominator
                == u64::from(base_d) * (u64::from(d) + 1) * numerator
        })
}

/// The level for a picture size: the smallest of Main profile's that
/// covers it, as `profile_and_level_indication`'s low bits. Main level is
/// up to 720x576, High-1440 up to 1440x1152, and High up to 1920x1152;
/// anything larger is marked High as well.
fn level(video: &Video) -> u8 {
    match (video.width, video.height) {
        (..=720, ..=576) => 0b1000,
        (..=1440, ..=1152) => 0b0110,
        _ => 0b0100,
    }
}

/// The sequence header, then its extension.
fn sequence_header(video: &Video) -> Vec<u8> {
    let (code, rate_n, rate_d) =
        frame_rate_code(video.frame_rate).expect("resolution checks the rate");
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        start_code(&mut w, SEQUENCE_HEADER)?;
        w.write::<12, u32>(video.width & 0xFFF)?; // horizontal_size_value
        w.write::<12, u32>(video.height & 0xFFF)?; // vertical_size_value
        w.write::<4, u8>(1)?; // aspect_ratio_information: square pixels
        w.write::<4, u8>(code)?; // frame_rate_code
        // bit_rate_value, in 400 bit/s: 15 Mbit/s, Main level's maximum.
        w.write::<18, u32>(37_500)?;
        w.write_bit(true)?; // marker
        // vbv_buffer_size_value, in 16 kbit: Main level's 1,835,008 bits.
        w.write::<10, u16>(112)?;
        w.write_bit(false)?; // constrained_parameters_flag
        w.write_bit(false)?; // load_intra_quantiser_matrix
        w.write_bit(false)?; // load_non_intra_quantiser_matrix

        start_code(&mut w, EXTENSION)?;
        w.write::<4, u8>(SEQUENCE_EXTENSION)?;
        // profile_and_level_indication: Main profile, then the level.
        w.write::<4, u8>(0b0100)?;
        w.write::<4, u8>(level(video))?;
        w.write_bit(true)?; // progressive_sequence
        w.write::<2, u8>(0b01)?; // chroma_format: 4:2:0
        w.write::<2, u32>(video.width >> 12)?; // horizontal_size_extension
        w.write::<2, u32>(video.height >> 12)?; // vertical_size_extension
        w.write::<12, u16>(0)?; // bit_rate_extension
        w.write_bit(true)?; // marker
        w.write::<8, u8>(0)?; // vbv_buffer_size_extension
        w.write_bit(true)?; // low_delay: no B pictures
        w.write::<2, u8>(rate_n)?; // frame_rate_extension_n
        w.write::<5, u8>(rate_d)?; // frame_rate_extension_d
        w.byte_align()
    })()
    .expect("writing to memory");
    w.into_writer()
}

/// An intra picture, the `index`th, with its coding extension and a slice
/// per row of macroblocks.
fn picture(video: &Video, index: u16) -> Vec<u8> {
    let (columns, rows) = (video.width.div_ceil(16), video.height.div_ceil(16));
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        start_code(&mut w, PICTURE)?;
        w.write::<10, u16>(index)?; // temporal_reference
        w.write::<3, u8>(INTRA)?; // picture_coding_type
        w.write::<16, u16>(0xFFFF)?; // vbv_delay: unspecified
        w.write_bit(false)?; // extra_bit_picture
        w.byte_align()?;

        start_code(&mut w, EXTENSION)?;
        w.write::<4, u8>(PICTURE_CODING_EXTENSION)?;
        w.write::<16, u16>(0xFFFF)?; // f_codes: unused in intra pictures
        w.write::<2, u8>(0)?; // intra_dc_precision: 8 bits
        w.write::<2, u8>(0b11)?; // picture_structure: a frame
        w.write_bit(false)?; // top_field_first
        w.write_bit(true)?; // frame_pred_frame_dct
        w.write_bit(false)?; // concealment_motion_vectors
        w.write_bit(false)?; // q_scale_type
        w.write_bit(false)?; // intra_vlc_format
        w.write_bit(false)?; // alternate_scan
        w.write_bit(false)?; // repeat_first_field
        w.write_bit(true)?; // chroma_420_type: as progressive_frame
        w.write_bit(true)?; // progressive_frame
        w.write_bit(false)?; // composite_display_flag
        w.byte_align()?;

        for row in 0..rows {
            slice(&mut w, video, row, columns)?;
        }
        Ok(())
    })()
    .expect("writing to memory");
    w.into_writer()
}

/// A slice: one row of grey intra macroblocks. Pictures taller than 2800
/// lines give the row's high bits in `slice_vertical_position_extension`.
fn slice(
    w: &mut Writer,
    video: &Video,
    row: u32,
    columns: u32,
) -> std::io::Result<()> {
    let tall = video.height > 2800;
    let (position, extension) = if tall {
        (row & 0x7F, Some(row >> 7))
    } else {
        (row, None)
    };
    let suffix = u8::try_from(position + 1).expect("rows fit their start code");
    start_code(w, suffix)?;
    if let Some(extension) = extension {
        w.write::<3, u32>(extension)?; // slice_vertical_position_extension
    }
    w.write::<5, u8>(8)?; // quantiser_scale_code
    w.write_bit(false)?; // extra_bit_slice
    for _ in 0..columns {
        w.write_bit(true)?; // macroblock_address_increment: 1
        w.write_bit(true)?; // macroblock_type: intra
        for _ in 0..4 {
            w.write::<3, u8>(0b100)?; // dct_dc_size_luminance: 0
            w.write::<2, u8>(0b10)?; // end of block
        }
        for _ in 0..2 {
            w.write::<2, u8>(0b00)?; // dct_dc_size_chrominance: 0
            w.write::<2, u8>(0b10)?; // end of block
        }
    }
    // Zero bits up to the next start code.
    w.byte_align()
}

/// A start code: `00 00 01` and its suffix.
fn start_code(w: &mut Writer, suffix: u8) -> std::io::Result<()> {
    w.write_bytes(&[0, 0, 1, suffix])
}

fn video(track: &Track) -> &Video {
    match &track.params {
        Params::Video(video) => video,
        _ => unreachable!("MPEG-2 tracks are video"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rates() {
        let code = |n, d| frame_rate_code(FrameRate::new(n, d).unwrap());
        assert_eq!(code(24_000, 1_001), Some((1, 0, 0)));
        assert_eq!(code(25, 1), Some((3, 0, 0)));
        assert_eq!(code(60, 1), Some((8, 0, 0)));
        // 50 fps is its own code, not 25 fps doubled.
        assert_eq!(code(50, 1), Some((6, 0, 0)));
        // 12 fps is 24 fps halved, through the extension.
        assert_eq!(code(12, 1), Some((2, 0, 1)));
        // 13978/583 isn't a standard rate times (n + 1) / (d + 1).
        assert_eq!(code(13_978, 583), None);
    }
}
