//! H.264 / AVC (`V_MPEG4/ISO/AVC`).
//!
//! The stub is two grey frames. The sequence and picture parameter sets go
//! in an avcC record as `CodecPrivate`.
//!
//! - An IDR frame, using CAVLC, where every macroblock is coded as Intra 16x16
//!   with DC prediction and no residual: exactly 8 bits per macroblock, about 8
//!   KB at 1920x1080.
//! - A P frame that skips every macroblock, repeating the first, in a few
//!   bytes. VLC reports an error ("buffer deadlock prevented") for any video
//!   that ends after a single frame.

use bitstream_io::BitWrite;
use mp4_atom::{Atom, Avcc, AvccExt, Encode};
use scuffle_h264::Sps;

use super::{
    CodecImpl, CodedColour, Frame, ParamWarning, ReadParams, Stored,
    bits::{self, ExpGolomb, Writer},
};
use crate::{
    codec::Codec,
    params::{AvcLevel, AvcProfile, CodecParams},
    resolve::{Params, Track, Video},
};

/// H.264 video.
pub(crate) struct Avc;

/// NAL unit types.
const NAL_SLICE: u8 = 1;
const NAL_IDR_SLICE: u8 = 5;
const NAL_SPS: u8 = 7;
const NAL_PPS: u8 = 8;

/// The size of each NAL unit's length prefix in a frame, in bytes.
const LENGTH_SIZE: u8 = 4;

/// `slice_type` 7: an I slice, and every slice in the picture is one.
const SLICE_TYPE_ALL_I: u32 = 7;

/// `slice_type` 5: a P slice, and every slice in the picture is one.
const SLICE_TYPE_ALL_P: u32 = 5;

/// `mb_type` 3 in an I slice: `I_16x16_2_0_0`, Intra 16x16 with DC
/// prediction and no coded luma or chroma blocks.
const MB_TYPE_I16X16_DC_NO_RESIDUAL: u32 = 3;

/// One macroblock, coded as `mb_type` I_16x16_2_0_0 (`00100`), DC chroma
/// prediction (`1`), no QP change (`1`) and a luma DC block with no
/// coefficients (`coeff_token` `1`, as every neighbour has none either).
const MACROBLOCK: u8 = 0b0010_0111;

impl CodecImpl for Avc {
    fn codec_private(
        &self,
        track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        let (video, profile, level) = settings(track);
        let (level_idc, constraint_set3) = level_idc(profile, level);
        let constraints = u8::from(constraint_set3) << 4;
        let avcc = Avcc {
            configuration_version: 1,
            avc_profile_indication: profile_idc(profile),
            profile_compatibility: constraints,
            avc_level_indication: level_idc,
            length_size: LENGTH_SIZE,
            sequence_parameter_sets: vec![sps(video, profile, level)],
            picture_parameter_sets: vec![pps()],
            // Required for High profile and above: 4:2:0, 8 bits.
            ext: (profile == AvcProfile::High).then(|| AvccExt {
                chroma_format: 1,
                bit_depth_luma: 8,
                bit_depth_chroma: 8,
                sequence_parameter_sets_ext: Vec::new(),
            }),
        };
        let mut record = Vec::new();
        avcc.encode(&mut record).expect("avcC fits in memory");
        // mp4-atom writes a whole box; Matroska wants only its body.
        Some(record.split_off(8))
    }

    /// The profile and level, from the avcC record.
    fn read_params(
        &self,
        stored: Stored<'_>,
        warnings: &mut Vec<ParamWarning>,
    ) -> ReadParams {
        let Some(avcc) = stored
            .codec_private
            .and_then(|mut body| Avcc::decode_body(&mut body).ok())
        else {
            warnings.push(ParamWarning::Record { record: "avcC" });
            return ReadParams::default();
        };
        let profile_idc = avcc.avc_profile_indication;
        let profile = AvcProfile::ALL
            .iter()
            .find(|profile| self::profile_idc(**profile) == profile_idc);
        if profile.is_none() {
            warnings.push(ParamWarning::Profile {
                codec: Codec::Avc,
                profile_idc,
            });
        }
        let constraint_set3 = avcc.profile_compatibility & 0x10 != 0;
        let level_idc = avcc.avc_level_indication;
        let level = level(profile_idc, level_idc, constraint_set3);
        if level.is_none() {
            warnings.push(ParamWarning::Level {
                codec: Codec::Avc,
                level_idc,
            });
        }
        // An SPS sent only in-band is in the first frame. NAL unit type 7 is
        // the SPS.
        let in_band = || {
            let frame = stored.first_frame?;
            bits::nal_units(frame, usize::from(avcc.length_size)).find(|nal| {
                nal.first().is_some_and(|header| header & 0x1F == 7)
            })
        };
        let sps = avcc
            .sequence_parameter_sets
            .first()
            .map(Vec::as_slice)
            .or_else(in_band);
        let colour = match sps {
            None => CodedColour::missing(),
            Some(sps) => match Sps::parse_with_emulation_prevention(sps) {
                Ok(sps) => sps.color_config.map_or_else(
                    CodedColour::default,
                    |colour| {
                        CodedColour::new(
                            colour.matrix_coefficients,
                            colour.transfer_characteristics,
                        )
                    },
                ),
                Err(_) => {
                    warnings.push(ParamWarning::Header {
                        codec: Codec::Avc,
                        header: "SPS",
                    });
                    CodedColour::default()
                },
            },
        };
        ReadParams {
            profile: profile.map(|profile| profile.name()),
            level: level.map(AvcLevel::name),
            colour,
            ..ReadParams::default()
        }
    }

    /// The IDR and P frames, each lasting half the duration: one frame at
    /// the track's frame rate.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let (video, ..) = settings(track);
        vec![
            Frame {
                data: length_prefixed(idr_slice(video)),
                duration_ns: duration_ns / 2,
                keyframe: true,
            },
            Frame {
                data: length_prefixed(skipped_p_slice(video)),
                duration_ns: duration_ns / 2,
                keyframe: false,
            },
        ]
    }
}

/// The track's video settings, profile and level.
fn settings(track: &Track) -> (&Video, AvcProfile, AvcLevel) {
    match (&track.params, &track.codec_params) {
        (Params::Video(video), CodecParams::Avc { profile, level }) => {
            (video, *profile, *level)
        },
        _ => unreachable!("AVC tracks are resolved with AVC parameters"),
    }
}

const fn profile_idc(profile: AvcProfile) -> u8 {
    match profile {
        AvcProfile::Baseline => 66,
        AvcProfile::Main => 77,
        AvcProfile::High => 100,
    }
}

/// `level_idc`, and whether `constraint_set3_flag` is set. Level 1b is
/// level 1.1 with that flag in the Baseline and Main profiles, and
/// `level_idc` 9 in High.
const fn level_idc(profile: AvcProfile, level: AvcLevel) -> (u8, bool) {
    let idc = match level {
        AvcLevel::L1b => {
            return match profile {
                AvcProfile::High => (9, false),
                _ => (11, true),
            };
        },
        AvcLevel::L1 => 10,
        AvcLevel::L1_1 => 11,
        AvcLevel::L1_2 => 12,
        AvcLevel::L1_3 => 13,
        AvcLevel::L2 => 20,
        AvcLevel::L2_1 => 21,
        AvcLevel::L2_2 => 22,
        AvcLevel::L3 => 30,
        AvcLevel::L3_1 => 31,
        AvcLevel::L3_2 => 32,
        AvcLevel::L4 => 40,
        AvcLevel::L4_1 => 41,
        AvcLevel::L4_2 => 42,
        AvcLevel::L5 => 50,
        AvcLevel::L5_1 => 51,
        AvcLevel::L5_2 => 52,
        AvcLevel::L6 => 60,
        AvcLevel::L6_1 => 61,
        AvcLevel::L6_2 => 62,
    };
    (idc, false)
}

/// The level a `level_idc` and `constraint_set3_flag` give in the profile
/// with `profile_idc`: [`level_idc`] in reverse. Level 1b is also level 1.1
/// with the flag in the Extended profile (88).
fn level(
    profile_idc: u8,
    level_idc: u8,
    constraint_set3: bool,
) -> Option<AvcLevel> {
    let is_1b = level_idc == 9
        || (level_idc == 11
            && constraint_set3
            && matches!(profile_idc, 66 | 77 | 88));
    if is_1b {
        return Some(AvcLevel::L1b);
    }
    AvcLevel::ALL.iter().copied().find(|&level| {
        level != AvcLevel::L1b
            && self::level_idc(AvcProfile::Main, level).0 == level_idc
    })
}

/// A NAL unit with the length prefix Matroska frames use.
fn length_prefixed(nal: Vec<u8>) -> Vec<u8> {
    let length = u32::try_from(nal.len()).expect("frame under 4 GiB");
    let mut data = length.to_be_bytes().to_vec();
    data.extend(nal);
    data
}

/// The picture size in macroblocks.
fn macroblocks(video: &Video) -> (u32, u32) {
    (video.width.div_ceil(16), video.height.div_ceil(16))
}

/// A NAL unit: its header byte, then the escaped RBSP.
fn nal_unit(nal_ref_idc: u8, nal_unit_type: u8, rbsp: Writer) -> Vec<u8> {
    let mut nal = vec![nal_ref_idc << 5 | nal_unit_type];
    nal.extend(bits::escape(&rbsp.into_writer()));
    nal
}

/// The sequence parameter set (H.264 7.3.2.1.1).
fn sps(video: &Video, profile: AvcProfile, level: AvcLevel) -> Vec<u8> {
    let (level_idc, constraint_set3) = level_idc(profile, level);
    let (mbs_wide, mbs_high) = macroblocks(video);
    let mut w = bits::writer();
    (|| -> std::io::Result<()> {
        w.write::<8, u8>(profile_idc(profile))?;
        // constraint_set0..5 flags, then 2 reserved zero bits.
        w.write::<8, u8>(u8::from(constraint_set3) << 4)?;
        w.write::<8, u8>(level_idc)?;
        w.write_ue(0)?; // seq_parameter_set_id
        if profile == AvcProfile::High {
            w.write_ue(1)?; // chroma_format_idc: 4:2:0
            w.write_ue(0)?; // bit_depth_luma_minus8
            w.write_ue(0)?; // bit_depth_chroma_minus8
            w.write_bit(false)?; // qpprime_y_zero_transform_bypass_flag
            w.write_bit(false)?; // seq_scaling_matrix_present_flag
        }
        w.write_ue(0)?; // log2_max_frame_num_minus4
        w.write_ue(2)?; // pic_order_cnt_type: output order = decoding order
        w.write_ue(1)?; // max_num_ref_frames: the P frame refers to the IDR
        w.write_bit(false)?; // gaps_in_frame_num_value_allowed_flag
        w.write_ue(mbs_wide - 1)?; // pic_width_in_mbs_minus1
        w.write_ue(mbs_high - 1)?; // pic_height_in_map_units_minus1
        w.write_bit(true)?; // frame_mbs_only_flag
        w.write_bit(true)?; // direct_8x8_inference_flag
        // Crop the padding up to a whole macroblock, in 4:2:0's 2-pixel
        // units. Resolution checks that the size is even.
        let crop_right = (mbs_wide * 16 - video.width) / 2;
        let crop_bottom = (mbs_high * 16 - video.height) / 2;
        let cropped = crop_right > 0 || crop_bottom > 0;
        w.write_bit(cropped)?; // frame_cropping_flag
        if cropped {
            w.write_ue(0)?; // frame_crop_left_offset
            w.write_ue(crop_right)?;
            w.write_ue(0)?; // frame_crop_top_offset
            w.write_ue(crop_bottom)?;
        }
        w.write_bit(false)?; // vui_parameters_present_flag
        w.write_rbsp_trailing_bits()
    })()
    .expect("writing to memory");
    nal_unit(3, NAL_SPS, w)
}

/// The picture parameter set (H.264 7.3.2.2).
fn pps() -> Vec<u8> {
    let mut w = bits::writer();
    (|| -> std::io::Result<()> {
        w.write_ue(0)?; // pic_parameter_set_id
        w.write_ue(0)?; // seq_parameter_set_id
        w.write_bit(false)?; // entropy_coding_mode_flag: CAVLC
        w.write_bit(false)?; // bottom_field_pic_order_in_frame_present_flag
        w.write_ue(0)?; // num_slice_groups_minus1
        w.write_ue(0)?; // num_ref_idx_l0_default_active_minus1
        w.write_ue(0)?; // num_ref_idx_l1_default_active_minus1
        w.write_bit(false)?; // weighted_pred_flag
        w.write::<2, u8>(0)?; // weighted_bipred_idc
        w.write_se(0)?; // pic_init_qp_minus26
        w.write_se(0)?; // pic_init_qs_minus26
        w.write_se(0)?; // chroma_qp_index_offset
        w.write_bit(false)?; // deblocking_filter_control_present_flag
        w.write_bit(false)?; // constrained_intra_pred_flag
        w.write_bit(false)?; // redundant_pic_cnt_present_flag
        w.write_rbsp_trailing_bits()
    })()
    .expect("writing to memory");
    nal_unit(3, NAL_PPS, w)
}

/// An IDR slice covering the whole picture (H.264 7.3.3 and 7.3.4).
fn idr_slice(video: &Video) -> Vec<u8> {
    let (mbs_wide, mbs_high) = macroblocks(video);
    let mut w = bits::writer();
    (|| -> std::io::Result<()> {
        w.write_ue(0)?; // first_mb_in_slice
        w.write_ue(SLICE_TYPE_ALL_I)?;
        w.write_ue(0)?; // pic_parameter_set_id
        w.write::<4, u8>(0)?; // frame_num, in log2_max_frame_num (4) bits
        w.write_ue(0)?; // idr_pic_id
        w.write_bit(false)?; // no_output_of_prior_pics_flag
        w.write_bit(false)?; // long_term_reference_flag
        w.write_se(0)?; // slice_qp_delta
        debug_assert_eq!(
            {
                let mut mb = bits::writer();
                mb.write_ue(MB_TYPE_I16X16_DC_NO_RESIDUAL)?;
                mb.write_ue(0)?; // intra_chroma_pred_mode: DC
                mb.write_se(0)?; // mb_qp_delta
                mb.write_bit(true)?; // coeff_token: no coefficients
                mb.into_writer()
            },
            [MACROBLOCK]
        );
        for _ in 0..mbs_wide * mbs_high {
            w.write::<8, u8>(MACROBLOCK)?;
        }
        w.write_rbsp_trailing_bits()
    })()
    .expect("writing to memory");
    nal_unit(3, NAL_IDR_SLICE, w)
}

/// A non-reference P slice that skips every macroblock, so the picture
/// repeats the IDR frame (H.264 7.3.3 and 7.3.4).
fn skipped_p_slice(video: &Video) -> Vec<u8> {
    let (mbs_wide, mbs_high) = macroblocks(video);
    let mut w = bits::writer();
    (|| -> std::io::Result<()> {
        w.write_ue(0)?; // first_mb_in_slice
        w.write_ue(SLICE_TYPE_ALL_P)?;
        w.write_ue(0)?; // pic_parameter_set_id
        w.write::<4, u8>(1)?; // frame_num: the IDR frame's plus one
        w.write_bit(false)?; // num_ref_idx_active_override_flag
        w.write_bit(false)?; // ref_pic_list_modification_flag_l0
        // nal_ref_idc is 0, so there's no dec_ref_pic_marking.
        w.write_se(0)?; // slice_qp_delta
        w.write_ue(mbs_wide * mbs_high)?; // mb_skip_run: every macroblock
        w.write_rbsp_trailing_bits()
    })()
    .expect("writing to memory");
    nal_unit(0, NAL_SLICE, w)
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
    fn codec_private_default() {
        let track = track("[[video]]\ncodec = \"avc\"");
        insta::assert_snapshot!(hex(&Avc
            .codec_private(&track, 83_416_666)
            .unwrap()));
    }

    #[test]
    fn codec_private_baseline_cropped() {
        let track = track(
            "[[video]]\ncodec = \"avc\"\nprofile = \"baseline\"\nlevel = \
             \"1b\"\nwidth = 330\nheight = 250",
        );
        insta::assert_snapshot!(hex(&Avc
            .codec_private(&track, 83_416_666)
            .unwrap()));
    }

    #[test]
    fn parameters_read_back() {
        for profile in AvcProfile::ALL {
            for level in AvcLevel::ALL {
                let track = track(&format!(
                    "[[video]]\ncodec = \"avc\"\nprofile = \
                     \"{profile}\"\nlevel = \"{level}\""
                ));
                let private = Avc.codec_private(&track, 83_416_666);
                let mut warnings = Vec::new();
                assert_eq!(
                    Avc.read_params(
                        Stored {
                            codec_private: private.as_deref(),
                            ..Stored::default()
                        },
                        &mut warnings
                    ),
                    ReadParams {
                        profile: Some(profile.name()),
                        level: Some(level.name()),
                        ..ReadParams::default()
                    }
                );
                assert_eq!(warnings, []);
            }
        }
    }

    #[test]
    fn unknown_parameters_are_left_out() {
        let track = track("[[video]]\ncodec = \"avc\"");
        let mut private = Avc.codec_private(&track, 83_416_666).unwrap();
        // High 10, at level_idc 99.
        private[1] = 110;
        private[3] = 99;
        let mut warnings = Vec::new();
        assert_eq!(
            Avc.read_params(
                Stored {
                    codec_private: Some(&private),
                    ..Stored::default()
                },
                &mut warnings
            ),
            ReadParams::default()
        );
        assert_eq!(warnings, [
            ParamWarning::Profile {
                codec: Codec::Avc,
                profile_idc: 110
            },
            ParamWarning::Level {
                codec: Codec::Avc,
                level_idc: 99
            },
        ]);
        let mut warnings = Vec::new();
        Avc.read_params(Stored::default(), &mut warnings);
        assert_eq!(warnings, [ParamWarning::Record { record: "avcC" }]);
    }

    #[test]
    fn frames() {
        let frames =
            Avc.frames(&track("[[video]]\ncodec = \"avc\""), 83_416_666);
        let [idr, p] = &frames[..] else {
            panic!("expected two frames");
        };
        assert!(idr.keyframe && !p.keyframe);
        assert_eq!((idr.duration_ns, p.duration_ns), (41_708_333, 41_708_333));
        // The IDR frame is 120x68 macroblocks of one byte each, plus the
        // length prefix, the NAL header, a 2-byte slice header and the
        // trailing byte.
        assert_eq!(idr.data.len(), 120 * 68 + 4 + 1 + 2 + 1);
        for frame in &frames {
            let length =
                u32::from_be_bytes(frame.data[..4].try_into().unwrap());
            assert_eq!(length as usize, frame.data.len() - 4);
        }
        insta::assert_snapshot!(hex(&p.data));
    }
    #[test]
    fn colour_is_read_from_the_sps() {
        let record = crate::codecs::fixtures::from_hex(
            crate::codecs::fixtures::AVCC_BT709,
        );
        let mut warnings = Vec::new();
        let params = Avc.read_params(
            Stored {
                codec_private: Some(&record),
                first_frame: None,
            },
            &mut warnings,
        );
        assert!(
            !warnings
                .iter()
                .any(|warning| matches!(warning, ParamWarning::Header { .. })),
            "{warnings:?}"
        );
        assert_eq!(params.colour, CodedColour {
            matrix_coefficients: Some(1),
            transfer_characteristics: Some(1),
            missing: false,
        });
    }
    #[test]
    fn colour_is_read_from_an_in_band_sps() {
        let record = crate::codecs::fixtures::from_hex(
            crate::codecs::fixtures::AVCC_NO_PARAMETER_SETS,
        );
        // Led by another unit: an access unit delimiter or temporal
        // delimiter.
        let frame = crate::codecs::fixtures::length_prefixed(&[
            &[0x09, 0xF0],
            &crate::codecs::fixtures::avc_sps(),
        ]);
        let mut warnings = Vec::new();
        let params = Avc.read_params(
            Stored {
                codec_private: Some(&record),
                first_frame: Some(&frame),
            },
            &mut warnings,
        );
        assert_eq!(params.colour, CodedColour {
            matrix_coefficients: Some(1),
            transfer_characteristics: Some(1),
            missing: false,
        });
    }
}
