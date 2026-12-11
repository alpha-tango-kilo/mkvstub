//! H.265 / HEVC (`V_MPEGH/ISO/HEVC`).
//!
//! The video, sequence and picture parameter sets go in an hvcC record as
//! `CodecPrivate`. The stub is two grey frames, both coded with CABAC:
//!
//! - an IDR frame where every coding unit is as large as the picture edge
//!   allows, predicted with DC and with no residual;
//! - a P frame where every coding unit is skipped, repeating the first.
//!
//! Every optional tool is off: SAO, PCM, AMP, scaling lists, temporal motion
//! vector prediction, deblocking, tiles and wavefronts.

use bitstream_io::BitWrite;
use mp4_atom::{Atom, Encode, HvcCArray, Hvcc};
use scuffle_h265::SpsNALUnit;

use super::{
    CodecImpl, CodedColour, Frame, ParamWarning, ReadParams, Stored,
    bits::{self, ExpGolomb, Writer},
    cabac::{Context, Encoder},
};
use crate::{
    codec::Codec,
    dolby_vision,
    params::{CodecParams, HevcLevel, HevcProfile},
    resolve::{Params, Track, Video},
    spec::HevcTier,
};

/// H.265 video.
pub(crate) struct Hevc;

/// NAL unit types.
const NAL_TRAIL_R: u8 = 1;
const NAL_IDR_W_RADL: u8 = 19;
const NAL_VPS: u8 = 32;
const NAL_SPS: u8 = 33;
const NAL_PPS: u8 = 34;
const NAL_PREFIX_SEI: u8 = 39;

/// How an HDR10+ SEI message's payload starts: ITU-T T.35's country code
/// for the United States, Samsung's provider code and the oriented code for
/// SMPTE ST 2094-40, then ST 2094-40's application identifier, 4.
const HDR10_PLUS_T35: [u8; 6] = [0xB5, 0x00, 0x3C, 0x00, 0x01, 0x04];

/// `slice_type` values.
const SLICE_P: u32 = 1;
const SLICE_I: u32 = 2;

/// Coding blocks: 8x8 to 64x64, as base-2 logarithms.
const MIN_CB_LOG2: u32 = 3;
const CTB_LOG2: u32 = 6;

/// Transform blocks: 4x4 to 32x32.
const MIN_TB_LOG2: u32 = 2;
const MAX_TB_LOG2: u32 = 5;

/// The slice QP: 26 plus `init_qp_minus26` (0) plus `slice_qp_delta` (0).
const SLICE_QP: i32 = 26;

/// The size of each NAL unit's length prefix in a frame, in bytes.
const LENGTH_SIZE: u8 = 4;

impl CodecImpl for Hevc {
    fn codec_private(
        &self,
        track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        let settings = Settings::of(track);
        let profile = settings.profile;
        let array = |nal_unit_type, nalu| HvcCArray {
            completeness: true,
            nal_unit_type,
            nalus: vec![nalu],
        };
        let hvcc = Hvcc {
            general_profile_space: 0,
            general_tier_flag: settings.tier == HevcTier::High,
            general_profile_idc: profile_idc(profile),
            general_profile_compatibility_flags: compatibility(profile)
                .to_be_bytes(),
            // Progressive and frame-only, as in the profile_tier_level.
            general_constraint_indicator_flags: [0x90, 0, 0, 0, 0, 0],
            general_level_idc: level_idc(settings.level),
            chroma_format_idc: 1,
            bit_depth_luma_minus8: bit_depth(profile) - 8,
            bit_depth_chroma_minus8: bit_depth(profile) - 8,
            num_temporal_layers: 1,
            temporal_id_nested: true,
            length_size_minus_one: LENGTH_SIZE - 1,
            arrays: vec![
                array(NAL_VPS, vps(&settings)),
                array(NAL_SPS, sps(&settings)),
                array(NAL_PPS, pps()),
            ],
            ..Hvcc::new()
        };
        let mut record = Vec::new();
        hvcc.encode(&mut record).expect("hvcC fits in memory");
        // mp4-atom writes a whole box; Matroska wants only its body.
        Some(record.split_off(8))
    }

    /// The profile, tier and level, from the hvcC record.
    fn read_params(
        &self,
        stored: Stored<'_>,
        warnings: &mut Vec<ParamWarning>,
    ) -> ReadParams {
        let Some(hvcc) = stored
            .codec_private
            .and_then(|mut body| Hvcc::decode_body(&mut body).ok())
        else {
            warnings.push(ParamWarning::Record { record: "hvcC" });
            return ReadParams::default();
        };
        let profile_idc = hvcc.general_profile_idc;
        let profile = HevcProfile::ALL
            .iter()
            .find(|profile| self::profile_idc(**profile) == profile_idc);
        if profile.is_none() {
            warnings.push(ParamWarning::Profile {
                codec: Codec::Hevc,
                profile_idc,
            });
        }
        let level_idc = hvcc.general_level_idc;
        let level = HevcLevel::ALL
            .iter()
            .find(|level| self::level_idc(**level) == level_idc);
        if level.is_none() {
            warnings.push(ParamWarning::Level {
                codec: Codec::Hevc,
                level_idc,
            });
        }
        // NAL unit type 33 is the SPS. One sent only in-band is in the first
        // frame.
        let in_band = || {
            let frame = stored.first_frame?;
            bits::nal_units(frame, usize::from(hvcc.length_size_minus_one) + 1)
                .find(|nal| {
                    nal.first().is_some_and(|header| header >> 1 & 0x3F == 33)
                })
        };
        let sps = hvcc
            .arrays
            .iter()
            .find(|array| array.nal_unit_type & 0x3F == 33)
            .and_then(|array| array.nalus.first())
            .map(Vec::as_slice)
            .or_else(in_band);
        let colour = match sps {
            None => CodedColour::missing(),
            Some(sps) => match SpsNALUnit::parse(sps) {
                Ok(sps) => sps.rbsp.vui_parameters.map_or_else(
                    CodedColour::default,
                    |vui| {
                        let signal = vui.video_signal_type;
                        CodedColour::new(
                            signal.matrix_coeffs,
                            signal.transfer_characteristics,
                        )
                    },
                ),
                Err(_) => {
                    warnings.push(ParamWarning::Header {
                        codec: Codec::Hevc,
                        header: "SPS",
                    });
                    CodedColour::default()
                },
            },
        };
        let length_size = usize::from(hvcc.length_size_minus_one) + 1;
        let hdr10_plus = stored
            .first_frame
            .is_some_and(|frame| has_hdr10_plus(frame, length_size));
        ReadParams {
            profile: profile.map(|profile| profile.name()),
            colour,
            hdr10_plus,
            tier: Some(if hvcc.general_tier_flag {
                HevcTier::High
            } else {
                HevcTier::Main
            }),
            level: level.map(|level| level.name()),
            ..ReadParams::default()
        }
    }

    /// The IDR and P frames, each lasting half the duration: one frame at
    /// the track's frame rate.
    ///
    /// With Dolby Vision, each frame's RPU follows its slice.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let video = Settings::of(track).video;
        let rpus = dolby_vision::hevc_nal_units(video, 2);
        let hdr10_plus = video.hdr10_plus.then(hdr10_plus_sei);
        [true, false]
            .into_iter()
            .enumerate()
            .map(|(i, intra)| {
                // A prefix SEI comes before the frame's slices.
                let mut data = hdr10_plus
                    .as_deref()
                    .map(length_prefixed)
                    .unwrap_or_default();
                data.extend(length_prefixed(&slice(video, intra)));
                if let Some(rpu) = rpus.get(i) {
                    data.extend(length_prefixed(rpu));
                }
                Frame {
                    data,
                    duration_ns: duration_ns / 2,
                    keyframe: intra,
                }
            })
            .collect()
    }
}

/// An HEVC track's settings.
struct Settings<'a> {
    video: &'a Video,
    profile: HevcProfile,
    tier: HevcTier,
    level: HevcLevel,
}

impl<'a> Settings<'a> {
    fn of(track: &'a Track) -> Self {
        match (&track.params, &track.codec_params) {
            (
                Params::Video(video),
                CodecParams::Hevc {
                    profile,
                    tier,
                    level,
                },
            ) => Self {
                video,
                profile: *profile,
                tier: *tier,
                level: *level,
            },
            _ => unreachable!("HEVC tracks are resolved with HEVC parameters"),
        }
    }
}

const fn profile_idc(profile: HevcProfile) -> u8 {
    match profile {
        HevcProfile::Main => 1,
        HevcProfile::Main10 => 2,
    }
}

/// `general_profile_compatibility_flag`s, bit 31 first: a Main stream is
/// also Main 10 compatible.
const fn compatibility(profile: HevcProfile) -> u32 {
    match profile {
        HevcProfile::Main => 1 << (31 - 1) | 1 << (31 - 2),
        HevcProfile::Main10 => 1 << (31 - 2),
    }
}

const fn bit_depth(profile: HevcProfile) -> u8 {
    match profile {
        HevcProfile::Main => 8,
        HevcProfile::Main10 => 10,
    }
}

/// `general_level_idc`: 30 times the level.
const fn level_idc(level: HevcLevel) -> u8 {
    match level {
        HevcLevel::L1 => 30,
        HevcLevel::L2 => 60,
        HevcLevel::L2_1 => 63,
        HevcLevel::L3 => 90,
        HevcLevel::L3_1 => 93,
        HevcLevel::L4 => 120,
        HevcLevel::L4_1 => 123,
        HevcLevel::L5 => 150,
        HevcLevel::L5_1 => 153,
        HevcLevel::L5_2 => 156,
        HevcLevel::L6 => 180,
        HevcLevel::L6_1 => 183,
        HevcLevel::L6_2 => 186,
    }
}

/// The coded picture size: the video's size rounded up to whole minimum
/// coding blocks. The conformance window crops it back.
fn coded_size(video: &Video) -> (u32, u32) {
    let min = 1 << MIN_CB_LOG2;
    (
        video.width.next_multiple_of(min),
        video.height.next_multiple_of(min),
    )
}

/// A NAL unit: its 2-byte header, then the escaped RBSP.
fn nal_unit(nal_unit_type: u8, rbsp: Writer) -> Vec<u8> {
    // forbidden_zero_bit, nal_unit_type, nuh_layer_id 0,
    // nuh_temporal_id_plus1 1.
    let mut nal = vec![nal_unit_type << 1, 1];
    nal.extend(bits::escape(&rbsp.into_writer()));
    nal
}

/// A prefix SEI with HDR10+ dynamic metadata (SMPTE ST 2094-40), as a
/// `user_data_registered_itu_t_t35` message. The values describe one
/// window over the whole picture, for a 400-nit display: plausible for any
/// HDR video, as the stub's picture isn't real.
fn hdr10_plus_sei() -> Vec<u8> {
    let payload = written(|w| {
        for byte in HDR10_PLUS_T35 {
            w.write::<8, u8>(byte)?;
        }
        w.write::<8, u8>(1)?; // application_version
        w.write::<2, u8>(1)?; // num_windows
        w.write::<27, u32>(400)?; // targeted_system_display_maximum_luminance
        w.write_bit(false)?; // targeted_system_display_actual_peak_luminance_flag
        // maxscl for R, G and B, then average_maxrgb, in 0.00001 units of
        // 10,000 nits.
        for maxscl in [40_000u32, 40_000, 40_000] {
            w.write::<17, u32>(maxscl)?;
        }
        w.write::<17, u32>(5_000)?; // average_maxrgb
        // num_distribution_maxrgb_percentiles, then each percentage and
        // percentile, as HDR10+ profile A has.
        let percentiles: [(u8, u32); 9] = [
            (1, 0),
            (5, 100),
            (10, 200),
            (25, 1_000),
            (50, 5_000),
            (75, 10_000),
            (90, 20_000),
            (95, 30_000),
            (99, 40_000),
        ];
        w.write::<4, u8>(9)?;
        for (percentage, percentile) in percentiles {
            w.write::<7, u8>(percentage)?;
            w.write::<17, u32>(percentile)?;
        }
        w.write::<10, u16>(0)?; // fraction_bright_pixels
        w.write_bit(false)?; // mastering_display_actual_peak_luminance_flag
        w.write_bit(false)?; // tone_mapping_flag
        w.write_bit(false)?; // color_saturation_mapping_flag
        w.byte_align()
    })
    .into_writer();
    let sei = written(|w| {
        // last_payload_type_byte 4 (user_data_registered_itu_t_t35), then
        // last_payload_size_byte: both under 255, so one byte each.
        w.write::<8, u8>(4)?;
        w.write::<8, u8>(u8::try_from(payload.len()).expect("under 255"))?;
        w.write_bytes(&payload)?;
        w.write_rbsp_trailing_bits()
    });
    nal_unit(NAL_PREFIX_SEI, sei)
}

/// Whether `frame` has HDR10+ metadata: a prefix SEI with an HDR10+
/// payload. The payload's start has no `00 00` in it, so it can't be
/// escaped, and is found as is.
fn has_hdr10_plus(frame: &[u8], length_size: usize) -> bool {
    bits::nal_units(frame, length_size).any(|nal| {
        nal.first()
            .is_some_and(|header| header >> 1 & 0x3F == NAL_PREFIX_SEI)
            && nal
                .windows(HDR10_PLUS_T35.len())
                .any(|w| w == HDR10_PLUS_T35)
    })
}

/// A NAL unit with the length prefix Matroska frames use.
fn length_prefixed(nal: &[u8]) -> Vec<u8> {
    let length = u32::try_from(nal.len()).expect("frame under 4 GiB");
    [&length.to_be_bytes()[..], nal].concat()
}

/// Runs a closure writing to a fresh bit writer.
fn written(write: impl FnOnce(&mut Writer) -> std::io::Result<()>) -> Writer {
    let mut w = bits::writer();
    write(&mut w).expect("writing to memory");
    w
}

/// `profile_tier_level` with no sub-layers (7.3.3).
fn profile_tier_level(
    w: &mut Writer,
    settings: &Settings<'_>,
) -> std::io::Result<()> {
    w.write::<2, u8>(0)?; // general_profile_space
    w.write_bit(settings.tier == HevcTier::High)?; // general_tier_flag
    w.write::<5, u8>(profile_idc(settings.profile))?;
    w.write::<32, u32>(compatibility(settings.profile))?;
    w.write_bit(true)?; // general_progressive_source_flag
    w.write_bit(false)?; // general_interlaced_source_flag
    w.write_bit(false)?; // general_non_packed_constraint_flag
    w.write_bit(true)?; // general_frame_only_constraint_flag
    w.write::<44, u64>(0)?; // reserved and general_inbld_flag
    w.write::<8, u8>(level_idc(settings.level))
}

/// The video parameter set (7.3.2.1).
fn vps(settings: &Settings<'_>) -> Vec<u8> {
    nal_unit(
        NAL_VPS,
        written(|w| {
            w.write::<4, u8>(0)?; // vps_video_parameter_set_id
            w.write_bit(true)?; // vps_base_layer_internal_flag
            w.write_bit(true)?; // vps_base_layer_available_flag
            w.write::<6, u8>(0)?; // vps_max_layers_minus1
            w.write::<3, u8>(0)?; // vps_max_sub_layers_minus1
            w.write_bit(true)?; // vps_temporal_id_nesting_flag
            w.write::<16, u16>(0xFFFF)?; // vps_reserved_0xffff_16bits
            profile_tier_level(w, settings)?;
            w.write_bit(true)?; // vps_sub_layer_ordering_info_present_flag
            w.write_ue(1)?; // vps_max_dec_pic_buffering_minus1: two pictures
            w.write_ue(0)?; // vps_max_num_reorder_pics
            w.write_ue(0)?; // vps_max_latency_increase_plus1
            w.write::<6, u8>(0)?; // vps_max_layer_id
            w.write_ue(0)?; // vps_num_layer_sets_minus1
            w.write_bit(false)?; // vps_timing_info_present_flag
            w.write_bit(false)?; // vps_extension_flag
            w.write_rbsp_trailing_bits()
        }),
    )
}

/// The sequence parameter set (7.3.2.2).
fn sps(settings: &Settings<'_>) -> Vec<u8> {
    let video = settings.video;
    let (width, height) = coded_size(video);
    nal_unit(
        NAL_SPS,
        written(|w| {
            w.write::<4, u8>(0)?; // sps_video_parameter_set_id
            w.write::<3, u8>(0)?; // sps_max_sub_layers_minus1
            w.write_bit(true)?; // sps_temporal_id_nesting_flag
            profile_tier_level(w, settings)?;
            w.write_ue(0)?; // sps_seq_parameter_set_id
            w.write_ue(1)?; // chroma_format_idc: 4:2:0
            w.write_ue(width)?; // pic_width_in_luma_samples
            w.write_ue(height)?; // pic_height_in_luma_samples
            // Crop the padding, in 4:2:0's 2-sample units. Resolution checks
            // that the size is even.
            let crop_right = (width - video.width) / 2;
            let crop_bottom = (height - video.height) / 2;
            let cropped = crop_right > 0 || crop_bottom > 0;
            w.write_bit(cropped)?; // conformance_window_flag
            if cropped {
                w.write_ue(0)?; // conf_win_left_offset
                w.write_ue(crop_right)?;
                w.write_ue(0)?; // conf_win_top_offset
                w.write_ue(crop_bottom)?;
            }
            let depth = u32::from(bit_depth(settings.profile) - 8);
            w.write_ue(depth)?; // bit_depth_luma_minus8
            w.write_ue(depth)?; // bit_depth_chroma_minus8
            w.write_ue(0)?; // log2_max_pic_order_cnt_lsb_minus4
            w.write_bit(true)?; // sps_sub_layer_ordering_info_present_flag
            w.write_ue(1)?; // sps_max_dec_pic_buffering_minus1
            w.write_ue(0)?; // sps_max_num_reorder_pics
            w.write_ue(0)?; // sps_max_latency_increase_plus1
            w.write_ue(MIN_CB_LOG2 - 3)?;
            w.write_ue(CTB_LOG2 - MIN_CB_LOG2)?;
            w.write_ue(MIN_TB_LOG2 - 2)?;
            w.write_ue(MAX_TB_LOG2 - MIN_TB_LOG2)?;
            w.write_ue(0)?; // max_transform_hierarchy_depth_inter
            // One split, so an intra transform unit can say it has no luma
            // residual: at depth 0, with no chroma either, it would have to.
            w.write_ue(1)?; // max_transform_hierarchy_depth_intra
            w.write_bit(false)?; // scaling_list_enabled_flag
            w.write_bit(false)?; // amp_enabled_flag
            w.write_bit(false)?; // sample_adaptive_offset_enabled_flag
            w.write_bit(false)?; // pcm_enabled_flag
            // One short-term reference picture set: the previous picture.
            w.write_ue(1)?; // num_short_term_ref_pic_sets
            w.write_ue(1)?; // num_negative_pics
            w.write_ue(0)?; // num_positive_pics
            w.write_ue(0)?; // delta_poc_s0_minus1
            w.write_bit(true)?; // used_by_curr_pic_s0_flag
            w.write_bit(false)?; // long_term_ref_pics_present_flag
            w.write_bit(false)?; // sps_temporal_mvp_enabled_flag
            w.write_bit(false)?; // strong_intra_smoothing_enabled_flag
            w.write_bit(false)?; // vui_parameters_present_flag
            w.write_bit(false)?; // sps_extension_present_flag
            w.write_rbsp_trailing_bits()
        }),
    )
}

/// The picture parameter set (7.3.2.3).
fn pps() -> Vec<u8> {
    nal_unit(
        NAL_PPS,
        written(|w| {
            w.write_ue(0)?; // pps_pic_parameter_set_id
            w.write_ue(0)?; // pps_seq_parameter_set_id
            w.write_bit(false)?; // dependent_slice_segments_enabled_flag
            w.write_bit(false)?; // output_flag_present_flag
            w.write::<3, u8>(0)?; // num_extra_slice_header_bits
            w.write_bit(false)?; // sign_data_hiding_enabled_flag
            w.write_bit(false)?; // cabac_init_present_flag
            w.write_ue(0)?; // num_ref_idx_l0_default_active_minus1
            w.write_ue(0)?; // num_ref_idx_l1_default_active_minus1
            w.write_se(0)?; // init_qp_minus26
            w.write_bit(false)?; // constrained_intra_pred_flag
            w.write_bit(false)?; // transform_skip_enabled_flag
            w.write_bit(false)?; // cu_qp_delta_enabled_flag
            w.write_se(0)?; // pps_cb_qp_offset
            w.write_se(0)?; // pps_cr_qp_offset
            w.write_bit(false)?; // pps_slice_chroma_qp_offsets_present_flag
            w.write_bit(false)?; // weighted_pred_flag
            w.write_bit(false)?; // weighted_bipred_flag
            w.write_bit(false)?; // transquant_bypass_enabled_flag
            w.write_bit(false)?; // tiles_enabled_flag
            w.write_bit(false)?; // entropy_coding_sync_enabled_flag
            w.write_bit(false)?; // pps_loop_filter_across_slices_enabled_flag
            w.write_bit(true)?; // deblocking_filter_control_present_flag
            w.write_bit(false)?; // deblocking_filter_override_enabled_flag
            w.write_bit(true)?; // pps_deblocking_filter_disabled_flag
            w.write_bit(false)?; // pps_scaling_list_data_present_flag
            w.write_bit(false)?; // lists_modification_present_flag
            w.write_ue(0)?; // log2_parallel_merge_level_minus2
            w.write_bit(false)?; // slice_segment_header_extension_present_flag
            w.write_bit(false)?; // pps_extension_present_flag
            w.write_rbsp_trailing_bits()
        }),
    )
}

/// The contexts the slices use, initialised for the slice type (initValues
/// from H.265 tables 9-5 to 9-37; init type 0 for I, 1 for P).
struct Contexts {
    split_cu_flag: [Context; 3],
    cu_skip_flag: [Context; 3],
    part_mode: Context,
    prev_intra_luma_pred_flag: Context,
    intra_chroma_pred_mode: Context,
    split_transform_flag: [Context; 3],
    cbf_luma: [Context; 2],
    cbf_chroma: Context,
}

impl Contexts {
    fn new(intra: bool) -> Self {
        let context = |i, p| Context::new(if intra { i } else { p }, SLICE_QP);
        Self {
            split_cu_flag: [
                context(139, 107),
                context(141, 139),
                context(157, 126),
            ],
            cu_skip_flag: [
                context(154, 197),
                context(154, 185),
                context(154, 201),
            ],
            part_mode: context(184, 154),
            prev_intra_luma_pred_flag: context(184, 154),
            intra_chroma_pred_mode: context(63, 152),
            split_transform_flag: [
                context(153, 124),
                context(138, 138),
                context(138, 94),
            ],
            cbf_luma: [context(111, 153), context(141, 111)],
            // cbf_cb and cbf_cr at transform depth 0.
            cbf_chroma: context(94, 149),
        }
    }
}

/// A slice covering the whole picture: the IDR slice or the P slice.
fn slice(video: &Video, intra: bool) -> Vec<u8> {
    let (width, height) = coded_size(video);
    let mut w = bits::writer();
    (|| -> std::io::Result<()> {
        // slice_segment_header (7.3.6.1)
        w.write_bit(true)?; // first_slice_segment_in_pic_flag
        if intra {
            w.write_bit(false)?; // no_output_of_prior_pics_flag
        }
        w.write_ue(0)?; // slice_pic_parameter_set_id
        w.write_ue(if intra { SLICE_I } else { SLICE_P })?;
        if !intra {
            w.write::<4, u8>(1)?; // slice_pic_order_cnt_lsb
            w.write_bit(true)?; // short_term_ref_pic_set_sps_flag
            w.write_bit(false)?; // num_ref_idx_active_override_flag
            // One merge candidate, so skipped units send no merge index.
            w.write_ue(4)?; // five_minus_max_num_merge_cand
        }
        w.write_se(0)?; // slice_qp_delta
        // byte_alignment()
        w.write_bit(true)?;
        w.byte_align()
    })()
    .expect("writing to memory");

    // slice_segment_data (7.3.8.1)
    let mut contexts = Contexts::new(intra);
    let mut picture = Picture::new(width, height);
    let mut cabac = Encoder::new(&mut w);
    let ctbs_wide = width.div_ceil(1 << CTB_LOG2);
    let ctbs_high = height.div_ceil(1 << CTB_LOG2);
    for ctb in 0..ctbs_wide * ctbs_high {
        let x = (ctb % ctbs_wide) << CTB_LOG2;
        let y = (ctb / ctbs_wide) << CTB_LOG2;
        picture.coding_quadtree(
            &mut cabac,
            &mut contexts,
            intra,
            x,
            y,
            CTB_LOG2,
            0,
        );
        // end_of_slice_segment_flag
        cabac.terminate(ctb + 1 == ctbs_wide * ctbs_high);
    }
    // The flush's last bit is the stop bit; pad to a byte.
    w.byte_align().expect("writing to memory");
    nal_unit(if intra { NAL_IDR_W_RADL } else { NAL_TRAIL_R }, w)
}

/// What's been coded so far, per minimum coding block, for choosing the
/// contexts of later blocks.
struct Picture {
    width: u32,
    height: u32,
    /// Coding quadtree depth of each 8x8 block, in raster order.
    depth: Vec<u32>,
}

impl Picture {
    fn new(width: u32, height: u32) -> Self {
        let blocks = (width >> MIN_CB_LOG2) * (height >> MIN_CB_LOG2);
        Self {
            width,
            height,
            depth: vec![0; blocks as usize],
        }
    }

    fn index(&self, x: u32, y: u32) -> usize {
        ((y >> MIN_CB_LOG2) * (self.width >> MIN_CB_LOG2) + (x >> MIN_CB_LOG2))
            as usize
    }

    /// How many of the left and above neighbours satisfy a condition, for
    /// a context index (9.3.4.2.2). Both are always coded before this block
    /// when inside the picture: there's one slice and no tiles.
    fn neighbours(
        &self,
        x: u32,
        y: u32,
        condition: impl Fn(usize) -> bool,
    ) -> usize {
        let left = x > 0 && condition(self.index(x - 1, y));
        let above = y > 0 && condition(self.index(x, y - 1));
        usize::from(left) + usize::from(above)
    }

    /// `coding_quadtree` (7.3.8.4): don't split unless the block crosses the
    /// picture's edge, where splitting is implied.
    #[allow(clippy::too_many_arguments)]
    fn coding_quadtree(
        &mut self,
        cabac: &mut Encoder<'_>,
        contexts: &mut Contexts,
        intra: bool,
        x: u32,
        y: u32,
        log2_size: u32,
        depth: u32,
    ) {
        let size = 1 << log2_size;
        let inside = x + size <= self.width && y + size <= self.height;
        let split = if inside && log2_size > MIN_CB_LOG2 {
            let ctx = self.neighbours(x, y, |i| self.depth[i] > depth);
            cabac.decision(&mut contexts.split_cu_flag[ctx], false);
            false
        } else {
            log2_size > MIN_CB_LOG2
        };
        if split {
            let half = size / 2;
            for (dx, dy) in [(0, 0), (half, 0), (0, half), (half, half)] {
                if x + dx < self.width && y + dy < self.height {
                    self.coding_quadtree(
                        cabac,
                        contexts,
                        intra,
                        x + dx,
                        y + dy,
                        log2_size - 1,
                        depth + 1,
                    );
                }
            }
            return;
        }

        if intra {
            intra_coding_unit(cabac, contexts, log2_size);
        } else {
            // Every neighbour so far is skipped, as all units are.
            let ctx = self.neighbours(x, y, |_| true);
            cabac.decision(&mut contexts.cu_skip_flag[ctx], true);
        }
        for by in (y..y + size).step_by(1 << MIN_CB_LOG2) {
            for bx in (x..x + size).step_by(1 << MIN_CB_LOG2) {
                let i = self.index(bx, by);
                self.depth[i] = depth;
            }
        }
    }
}

/// An intra `coding_unit` (7.3.8.5): one DC-predicted unit, chroma
/// following luma, with no residual.
fn intra_coding_unit(
    cabac: &mut Encoder<'_>,
    contexts: &mut Contexts,
    log2_size: u32,
) {
    if log2_size == MIN_CB_LOG2 {
        // part_mode: PART_2Nx2N, one prediction unit.
        cabac.decision(&mut contexts.part_mode, true);
    }
    // Every neighbour is DC, so the most probable modes are planar, DC and
    // vertical, and DC is mpm_idx 1, coded in truncated rice as `10`.
    cabac.decision(&mut contexts.prev_intra_luma_pred_flag, true);
    cabac.bypass(true);
    cabac.bypass(false);
    // intra_chroma_pred_mode 4: the luma mode.
    cabac.decision(&mut contexts.intra_chroma_pred_mode, false);
    transform_tree(cabac, contexts, log2_size, 0);
}

/// `transform_tree` (7.3.8.8) with every coded block flag 0. The tree splits
/// once, so `cbf_luma` is coded rather than implied.
fn transform_tree(
    cabac: &mut Encoder<'_>,
    contexts: &mut Contexts,
    log2_size: u32,
    depth: u32,
) {
    // max_transform_hierarchy_depth_intra is 1.
    let split =
        if log2_size <= MAX_TB_LOG2 && log2_size > MIN_TB_LOG2 && depth < 1 {
            let split = depth == 0;
            let ctx = (5 - log2_size) as usize;
            cabac.decision(&mut contexts.split_transform_flag[ctx], split);
            split
        } else {
            log2_size > MAX_TB_LOG2
        };
    if log2_size > 2 && depth == 0 {
        cabac.decision(&mut contexts.cbf_chroma, false); // cbf_cb
        cabac.decision(&mut contexts.cbf_chroma, false); // cbf_cr
    }
    if split {
        for _ in 0..4 {
            transform_tree(cabac, contexts, log2_size - 1, depth + 1);
        }
    } else {
        // cbf_luma; context 1 at depth 0, which this tree never reaches.
        let ctx = usize::from(depth == 0);
        cabac.decision(&mut contexts.cbf_luma[ctx], false);
    }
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
    fn parameters_read_back() {
        for profile in HevcProfile::ALL {
            for level in HevcLevel::ALL {
                for tier in [HevcTier::Main, HevcTier::High] {
                    if tier == HevcTier::High && !level.has_high_tier() {
                        continue;
                    }
                    let tier_name = match tier {
                        HevcTier::Main => "main",
                        HevcTier::High => "high",
                    };
                    let track = track(&format!(
                        "[[video]]\ncodec = \"hevc\"\nprofile = \
                         \"{profile}\"\ntier = \"{tier_name}\"\nlevel = \
                         \"{level}\""
                    ));
                    let private = Hevc.codec_private(&track, 0);
                    let mut warnings = Vec::new();
                    assert_eq!(
                        Hevc.read_params(
                            Stored {
                                codec_private: private.as_deref(),
                                ..Stored::default()
                            },
                            &mut warnings
                        ),
                        ReadParams {
                            profile: Some(profile.name()),
                            tier: Some(tier),
                            level: Some(level.name()),
                            ..ReadParams::default()
                        }
                    );
                    assert_eq!(warnings, []);
                }
            }
        }
    }

    #[test]
    fn unknown_parameters_are_left_out() {
        let track = track("[[video]]\ncodec = \"hevc\"");
        let mut private = Hevc.codec_private(&track, 0).unwrap();
        // Format range extensions (4), at general_level_idc 255.
        private[1] = 4;
        private[12] = 255;
        let mut warnings = Vec::new();
        assert_eq!(
            Hevc.read_params(
                Stored {
                    codec_private: Some(&private),
                    ..Stored::default()
                },
                &mut warnings
            ),
            ReadParams {
                tier: Some(HevcTier::Main),
                ..ReadParams::default()
            }
        );
        assert_eq!(warnings, [
            ParamWarning::Profile {
                codec: Codec::Hevc,
                profile_idc: 4
            },
            ParamWarning::Level {
                codec: Codec::Hevc,
                level_idc: 255
            },
        ]);
        let mut warnings = Vec::new();
        Hevc.read_params(Stored::default(), &mut warnings);
        assert_eq!(warnings, [ParamWarning::Record { record: "hvcC" }]);
    }

    #[test]
    fn small_picture() {
        let track =
            track("[[video]]\ncodec = \"hevc\"\nwidth = 16\nheight = 16");
        let frames = Hevc.frames(&track, 83_416_666);
        insta::assert_snapshot!(format!(
            "hvcC: {}\nIDR: {}\nP: {}",
            hex(&Hevc.codec_private(&track, 0).unwrap()),
            hex(&frames[0].data),
            hex(&frames[1].data),
        ));
    }

    #[test]
    fn partial_coding_tree_blocks() {
        // 1080 rows are 16 whole 64-row CTBs and 56 more, which the coding
        // tree splits down to fit.
        let track = track("[[video]]\ncodec = \"hevc\"");
        let frames = Hevc.frames(&track, 83_416_666);
        insta::assert_snapshot!(format!(
            "IDR: {} bytes\nP: {} bytes",
            frames[0].data.len(),
            frames[1].data.len()
        ));
    }
    #[test]
    fn colour_is_read_from_the_sps() {
        let record = crate::codecs::fixtures::from_hex(
            crate::codecs::fixtures::HVCC_BT2020_PQ,
        );
        let mut warnings = Vec::new();
        let params = Hevc.read_params(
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
            matrix_coefficients: Some(9),
            transfer_characteristics: Some(16),
            missing: false,
        });
    }
}
