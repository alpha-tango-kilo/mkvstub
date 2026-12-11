//! MPEG-4 Part 2 video (`V_MPEG4/ISO/ASP`).
//!
//! The `CodecPrivate` is the stream's headers: visual object sequence,
//! visual object and video object layer (VOL). The stub is two grey frames:
//!
//! - an intra VOP in which every macroblock has no coded blocks and every DC
//!   coefficient is coded as size 0: 22 bits per macroblock;
//! - a predicted VOP in which every macroblock is "not coded": 1 bit each.

use bitstream_io::{BigEndian, BitWrite, BitWriter};

use super::{CodecImpl, Frame};
use crate::resolve::{Params, Track, Video};

/// MPEG-4 Part 2 video.
pub(crate) struct Mpeg4;

/// Start code suffixes, after `00 00 01`.
const VISUAL_OBJECT_SEQUENCE: u8 = 0xB0;
const VISUAL_OBJECT: u8 = 0xB5;
const VIDEO_OBJECT: u8 = 0x00;
const VIDEO_OBJECT_LAYER: u8 = 0x20;
const VOP: u8 = 0xB6;

/// `profile_and_level_indication`: Simple Profile, level 1, as ffmpeg's
/// encoder writes it.
const SIMPLE_PROFILE_LEVEL_1: u8 = 0x01;

/// `vop_coding_type` values.
const INTRA: u8 = 0b00;
const PREDICTED: u8 = 0b01;

type Writer = BitWriter<Vec<u8>, BigEndian>;

impl CodecImpl for Mpeg4 {
    fn codec_private(
        &self,
        track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        let video = video(track);
        let mut w = BitWriter::endian(Vec::new(), BigEndian);
        (|| -> std::io::Result<()> {
            start_code(&mut w, VISUAL_OBJECT_SEQUENCE)?;
            w.write::<8, u8>(SIMPLE_PROFILE_LEVEL_1)?;

            start_code(&mut w, VISUAL_OBJECT)?;
            w.write_bit(false)?; // is_visual_object_identifier
            w.write::<4, u8>(1)?; // visual_object_type: video
            w.write_bit(false)?; // video_signal_type
            next_start_code(&mut w)?;

            start_code(&mut w, VIDEO_OBJECT)?;

            start_code(&mut w, VIDEO_OBJECT_LAYER)?;
            w.write_bit(false)?; // random_accessible_vol
            w.write::<8, u8>(1)?; // video_object_type_indication: simple
            w.write_bit(false)?; // is_object_layer_identifier
            w.write::<4, u8>(1)?; // aspect_ratio_info: square pixels
            w.write_bit(false)?; // vol_control_parameters
            w.write::<2, u8>(0)?; // video_object_layer_shape: rectangular
            w.write_bit(true)?; // marker
            let (resolution, increment) = timing(video);
            w.write::<16, u16>(resolution)?; // vop_time_increment_resolution
            w.write_bit(true)?; // marker
            w.write_bit(true)?; // fixed_vop_rate
            w.write_var(increment_bits(resolution), increment)?;
            w.write_bit(true)?; // marker
            w.write::<13, u32>(video.width)?;
            w.write_bit(true)?; // marker
            w.write::<13, u32>(video.height)?;
            w.write_bit(true)?; // marker
            w.write_bit(false)?; // interlaced
            w.write_bit(true)?; // obmc_disable
            w.write_bit(false)?; // sprite_enable
            w.write_bit(false)?; // not_8_bit
            w.write_bit(false)?; // quant_type: H.263
            w.write_bit(true)?; // complexity_estimation_disable
            w.write_bit(true)?; // resync_marker_disable
            w.write_bit(false)?; // data_partitioned
            w.write_bit(false)?; // scalability
            next_start_code(&mut w)
        })()
        .expect("writing to memory");
        let headers = w.into_writer();
        Some(match video.fourcc {
            Some(fourcc) => {
                [bitmap_info_header(video, fourcc, headers.len()), headers]
                    .concat()
            },
            None => headers,
        })
    }

    /// The intra and predicted VOPs, each lasting half the duration: one
    /// frame at the track's frame rate.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let video = video(track);
        vec![
            Frame {
                data: vop(video, INTRA, 0),
                duration_ns: duration_ns / 2,
                keyframe: true,
            },
            Frame {
                data: vop(video, PREDICTED, 1),
                duration_ns: duration_ns / 2,
                keyframe: false,
            },
        ]
    }
}

/// Video for Windows' `BITMAPINFOHEADER`, little-endian, as ffmpeg writes
/// it: its size covers the MPEG-4 headers that follow it, and the image is
/// sized as 24-bit RGB.
fn bitmap_info_header(
    video: &Video,
    fourcc: [u8; 4],
    headers: usize,
) -> Vec<u8> {
    const SIZE: u32 = 40;
    let headers = u32::try_from(headers).expect("headers under 4 GiB");
    let image_size = video.width * video.height * 3;
    [
        &(SIZE + headers).to_le_bytes()[..], // biSize
        &video.width.to_le_bytes(),          // biWidth
        &video.height.to_le_bytes(),         // biHeight
        &1u16.to_le_bytes(),                 // biPlanes
        &24u16.to_le_bytes(),                // biBitCount
        &fourcc,                             // biCompression
        &image_size.to_le_bytes(),           // biSizeImage
        &[0; 16],                            // pels per metre, colours
    ]
    .concat()
}

fn video(track: &Track) -> &Video {
    match &track.params {
        Params::Video(video) => video,
        _ => unreachable!("MPEG-4 tracks are video"),
    }
}

/// The VOL's time resolution (ticks per second) and the ticks per frame:
/// the frame rate as a ratio.
fn timing(video: &Video) -> (u16, u32) {
    let resolution = u16::try_from(video.frame_rate.numerator())
        .expect("frame rate numerators fit in 16 bits");
    (resolution, video.frame_rate.denominator())
}

/// The bits a time increment takes: enough for `resolution - 1`, at least
/// one.
fn increment_bits(resolution: u16) -> u32 {
    (u16::BITS - (resolution - 1).leading_zeros()).max(1)
}

/// A start code: `00 00 01` and its suffix.
fn start_code(w: &mut Writer, suffix: u8) -> std::io::Result<()> {
    w.write_bytes(&[0, 0, 1, suffix])
}

/// Stuffing to the next byte boundary: a zero bit, then ones.
fn next_start_code(w: &mut Writer) -> std::io::Result<()> {
    w.write_bit(false)?;
    while !w.byte_aligned() {
        w.write_bit(true)?;
    }
    Ok(())
}

/// A VOP covering the whole picture, the `index`th frame.
fn vop(video: &Video, coding_type: u8, index: u32) -> Vec<u8> {
    let macroblocks = video.width.div_ceil(16) * video.height.div_ceil(16);
    let (resolution, increment) = timing(video);
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        start_code(&mut w, VOP)?;
        w.write::<2, u8>(coding_type)?;
        w.write_bit(false)?; // modulo_time_base: no whole seconds pass
        w.write_bit(true)?; // marker
        w.write_var(increment_bits(resolution), increment * index)?;
        w.write_bit(true)?; // marker
        w.write_bit(true)?; // vop_coded
        if coding_type == PREDICTED {
            w.write_bit(false)?; // vop_rounding_type
        }
        w.write::<3, u8>(0)?; // intra_dc_vlc_thr: DC coded with its own VLC
        w.write::<5, u8>(8)?; // vop_quant
        if coding_type == PREDICTED {
            w.write::<3, u8>(1)?; // vop_fcode_forward
        }
        for _ in 0..macroblocks {
            if coding_type == INTRA {
                w.write_bit(true)?; // mcbpc: intra, no coded chroma
                w.write_bit(false)?; // ac_pred_flag
                w.write::<4, u8>(0b0011)?; // cbpy: no coded luma
                for _ in 0..4 {
                    w.write::<3, u8>(0b011)?; // luma DC size 0
                }
                for _ in 0..2 {
                    w.write::<2, u8>(0b11)?; // chroma DC size 0
                }
            } else {
                w.write_bit(true)?; // not_coded
            }
        }
        next_start_code(&mut w)
    })()
    .expect("writing to memory");
    w.into_writer()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resolve::resolve, spec::Spec};

    fn track(toml: &str) -> Track {
        resolve(&Spec::from_toml(toml).unwrap())
            .unwrap()
            .tracks
            .remove(0)
    }

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn headers() {
        let track = track("[[video]]\ncodec = \"mpeg4\"");
        insta::assert_snapshot!(hex(&Mpeg4.codec_private(&track, 0).unwrap()));
    }

    #[test]
    fn frames() {
        let track = track("[[video]]\ncodec = \"mpeg4\"");
        let frames = Mpeg4.frames(&track, 83_416_666);
        let [intra, predicted] = &frames[..] else {
            panic!("expected two frames");
        };
        assert!(intra.keyframe && !predicted.keyframe);
        // A VOP header is a start code (32 bits), coding type (2), time base
        // (1), marker (1), a 15-bit time increment for 24000 ticks per
        // second, marker (1), vop_coded (1), intra DC threshold (3) and
        // quantiser (5); a predicted VOP adds rounding (1) and fcode (3).
        // Then the 120x68 macroblocks, at 22 bits each when intra and 1 when
        // not coded, and at least one stuffing bit.
        let header = 32 + 2 + 1 + 1 + 15 + 1 + 1 + 3 + 5;
        let macroblocks = 120 * 68;
        let bytes = |bits: usize| (bits + 1).div_ceil(8);
        assert_eq!(intra.data.len(), bytes(header + macroblocks * 22));
        assert_eq!(predicted.data.len(), bytes(header + 4 + macroblocks));
    }
}
