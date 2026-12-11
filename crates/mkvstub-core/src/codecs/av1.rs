//! AV1 (`V_AV1`).
//!
//! The `CodecPrivate` is an av1C record holding the sequence header. Each
//! frame is a temporal unit of the sequence header and one key frame, with
//! no temporal delimiter, as Matroska stores AV1. The stub is two identical
//! grey key frames: every block is DC-predicted with no residual.
//!
//! Every optional tool is off: CDF adaptation, CDEF, loop restoration,
//! superres, filter intra, screen content tools and film grain. The
//! loop filter level is zero. Blocks are 64x64 where they fit, split at the
//! picture's edges.

use bitstream_io::BitWrite;
use mp4_atom::{Atom, Av1c, Encode};
use scuffle_av1::{ObuHeader, ObuType, seq::SequenceHeaderObu};

use super::{
    CodecImpl, CodedColour, Frame, ParamWarning, ReadParams, Stored,
    bits::{self, Writer},
    hdr10_plus,
    symbol::Encoder,
};
use crate::{
    codec::Codec,
    dolby_vision,
    params::{Av1Level, Av1Profile, CodecParams},
    resolve::{Params, Track, Video},
    spec::DvProfile,
};

/// AV1 video.
pub(crate) struct Av1;

/// OBU types.
const OBU_SEQUENCE_HEADER: u8 = 1;
const OBU_METADATA: u8 = 5;
const OBU_FRAME: u8 = 6;

/// The `metadata_type` of ITU-T T.35 metadata, as a 1-byte LEB128.
const METADATA_TYPE_ITUT_T35: u8 = 4;

/// Superblocks are 64x64: 16 4x4 "mode info" units.
const SB_MI_LOG2: u32 = 4;

/// The largest tile: 4096 wide, 4096x2304 in area (Annex A).
const MAX_TILE_WIDTH_SB: u32 = 4096 >> 6;
const MAX_TILE_AREA_SB: u32 = (4096 * 2304) >> 12;
const MAX_TILE_COLS: u32 = 64;
const MAX_TILE_ROWS: u32 = 64;

/// Tile sizes are written in 4 bytes.
const TILE_SIZE_BYTES: u8 = 4;

/// Any quantiser above zero: zero would make the frame lossless, which
/// codes differently. With no residual its value doesn't matter.
const BASE_Q_IDX: u8 = 128;

/// Default CDFs (libaom `av1/common/entropymode.c`), as the specification
/// lists them: each symbol's cumulative probability, out of 32768, but the
/// last's.
///
/// `Default_Partition_W8_Cdf` to `W64`, by block size, then context.
const PARTITION_W8: [[u16; 3]; 4] = [
    [19132, 25510, 30392],
    [13928, 19855, 28540],
    [12522, 23679, 28629],
    [9896, 18783, 25853],
];
const PARTITION: [[[u16; 9]; 4]; 3] = [
    [
        [
            15597, 20929, 24571, 26706, 27664, 28821, 29601, 30571, 31902,
        ],
        [7925, 11043, 16785, 22470, 23971, 25043, 26651, 28701, 29834],
        [5414, 13269, 15111, 20488, 22360, 24500, 25537, 26336, 32117],
        [2662, 6362, 8614, 20860, 23053, 24778, 26436, 27829, 31171],
    ],
    [
        [
            18462, 20920, 23124, 27647, 28227, 29049, 29519, 30178, 31544,
        ],
        [7689, 9060, 12056, 24992, 25660, 26182, 26951, 28041, 29052],
        [6015, 9009, 10062, 24544, 25409, 26545, 27071, 27526, 32047],
        [1394, 2208, 2796, 28614, 29061, 29466, 29840, 30185, 31899],
    ],
    [
        [
            20137, 21547, 23078, 29566, 29837, 30261, 30524, 30892, 31724,
        ],
        [6732, 7490, 9497, 27944, 28250, 28515, 28969, 29630, 30104],
        [5945, 7663, 8348, 28683, 29117, 29749, 30064, 30298, 32238],
        [870, 1212, 1487, 31198, 31394, 31574, 31743, 31881, 32332],
    ],
];
/// `Default_Skip_Cdf`, by context.
const SKIP: [[u16; 1]; 3] = [[31671], [16515], [4576]];
/// `Default_Intra_Frame_Y_Mode_Cdf[0][0]`: both neighbours DC.
const Y_MODE: [u16; 12] = [
    15588, 17027, 19338, 20218, 20682, 21110, 21825, 23244, 24189, 28165,
    29093, 30466,
];
/// `Default_Uv_Mode_Cfl_Not_Allowed_Cdf[DC_PRED]`.
const UV_MODE: [u16; 12] = [
    22631, 24152, 25378, 25661, 25986, 26520, 27055, 27923, 28244, 30059,
    30941, 31961,
];
/// `Default_Uv_Mode_Cfl_Allowed_Cdf[DC_PRED]`.
const UV_MODE_CFL: [u16; 13] = [
    10407, 11208, 12900, 13181, 13823, 14175, 14899, 15656, 15986, 20086,
    20995, 22455, 24212,
];

/// Partition types, as numbered in the partition CDFs.
const PARTITION_NONE: usize = 0;
const PARTITION_HORZ: usize = 1;
const PARTITION_VERT: usize = 2;
const PARTITION_SPLIT: usize = 3;
const PARTITION_HORZ_A: usize = 4;
const PARTITION_HORZ_B: usize = 5;
const PARTITION_VERT_A: usize = 6;
const PARTITION_VERT_B: usize = 7;
const PARTITION_HORZ_4: usize = 8;
const PARTITION_VERT_4: usize = 9;

/// A metadata OBU with an ITU-T T.35 payload.
fn t35_metadata(payload: &[u8]) -> Vec<u8> {
    // metadata_type 4, ITU-T T.35, then trailing bits: the payload is whole
    // bytes, so a one bit and seven zeros.
    let metadata = [&[METADATA_TYPE_ITUT_T35][..], payload, &[0x80]];
    obu(OBU_METADATA, &metadata.concat())
}

/// Whether `frame` has HDR10+ metadata: an ITU-T T.35 metadata OBU with an
/// HDR10+ payload.
fn has_hdr10_plus(frame: &[u8]) -> bool {
    read_obus(frame).any(|(header, payload)| {
        header.obu_type == ObuType::Metadata
            && payload.first() == Some(&METADATA_TYPE_ITUT_T35)
            && hdr10_plus::contains_payload(payload)
    })
}

/// The OBUs in `obus`: each header, with its payload. Stops at one that
/// doesn't parse.
fn read_obus(mut obus: &[u8]) -> impl Iterator<Item = (ObuHeader, &[u8])> {
    std::iter::from_fn(move || {
        if obus.is_empty() {
            return None;
        }
        let header = ObuHeader::parse(&mut obus).ok()?;
        // Without a size, an OBU runs to the end.
        let size = match header.size {
            Some(size) => usize::try_from(size).ok()?,
            None => obus.len(),
        };
        let payload = obus.get(..size)?;
        obus = &obus[size..];
        Some((header, payload))
    })
}

/// Whether `obus` has a sequence header.
fn has_sequence_header(obus: &[u8]) -> bool {
    read_obus(obus)
        .any(|(header, _)| header.obu_type == ObuType::SequenceHeader)
}

/// The sequence header in `obus`, if there is one and it parses.
fn read_sequence_header(obus: &[u8]) -> Option<SequenceHeaderObu> {
    let (header, mut payload) = read_obus(obus)
        .find(|(header, _)| header.obu_type == ObuType::SequenceHeader)?;
    SequenceHeaderObu::parse(header, &mut payload).ok()
}

impl CodecImpl for Av1 {
    fn codec_private(
        &self,
        track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        let (video, level) = settings(track);
        let av1c = Av1c {
            seq_profile: 0,
            seq_level_idx_0: level_idx(level),
            seq_tier_0: false,
            high_bitdepth: high_bitdepth(video),
            twelve_bit: false,
            monochrome: false,
            chroma_subsampling_x: true,
            chroma_subsampling_y: true,
            chroma_sample_position: 0,
            initial_presentation_delay: None,
            config_obus: sequence_header(video, level),
        };
        let mut record = Vec::new();
        av1c.encode(&mut record).expect("av1C fits in memory");
        // mp4-atom writes a whole box; Matroska wants only its body.
        Some(record.split_off(8))
    }

    /// The profile and level, from the av1C record.
    fn read_params(
        &self,
        stored: Stored<'_>,
        warnings: &mut Vec<ParamWarning>,
    ) -> ReadParams {
        let Some(av1c) = stored
            .codec_private
            .and_then(|mut body| Av1c::decode_body(&mut body).ok())
        else {
            warnings.push(ParamWarning::Record { record: "av1C" });
            return ReadParams::default();
        };
        // Main is seq_profile 0.
        let profile = (av1c.seq_profile == 0).then_some(Av1Profile::Main);
        if profile.is_none() {
            warnings.push(ParamWarning::Profile {
                codec: Codec::Av1,
                profile_idc: av1c.seq_profile,
            });
        }
        if av1c.seq_tier_0 {
            warnings.push(ParamWarning::Tier { codec: Codec::Av1 });
        }
        let level_idx = av1c.seq_level_idx_0;
        let level = Av1Level::ALL
            .iter()
            .find(|level| self::level_idx(**level) == level_idx);
        if level.is_none() {
            warnings.push(ParamWarning::Level {
                codec: Codec::Av1,
                level_idc: level_idx,
            });
        }
        // The sequence header is in the configOBUs, which are optional, or
        // else in the first frame.
        let obus = [Some(&av1c.config_obus[..]), stored.first_frame]
            .into_iter()
            .flatten()
            .find(|obus| has_sequence_header(obus));
        let colour = match obus {
            None => CodedColour::missing(),
            Some(obus) => match read_sequence_header(obus) {
                Some(sequence_header) => {
                    let colour = sequence_header.color_config;
                    CodedColour::new(
                        colour.matrix_coefficients,
                        colour.transfer_characteristics,
                    )
                },
                None => {
                    warnings.push(ParamWarning::Header {
                        codec: Codec::Av1,
                        header: "sequence header",
                    });
                    CodedColour::default()
                },
            },
        };
        ReadParams {
            profile: profile.map(Av1Profile::name),
            level: level.map(|level| level.name()),
            colour,
            hdr10_plus: stored.first_frame.is_some_and(has_hdr10_plus),
            ..ReadParams::default()
        }
    }

    /// Two key frames, each lasting half the duration: one frame at the
    /// track's frame rate.
    ///
    /// With Dolby Vision, each frame's RPU is in a metadata OBU after the
    /// sequence header.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let (video, level) = settings(track);
        let header = sequence_header(video, level);
        let frame = key_frame(video);
        let rpus = dolby_vision::av1_t35_payloads(video, 2);
        let hdr10_plus = video.hdr10_plus.then(hdr10_plus::t35_payload);
        (0..2)
            .map(|i| {
                let mut data = header.clone();
                let t35 = rpus.get(i).into_iter().chain(&hdr10_plus);
                for payload in t35 {
                    data.extend(t35_metadata(payload));
                }
                data.extend(&frame);
                Frame {
                    data,
                    duration_ns: duration_ns / 2,
                    keyframe: true,
                }
            })
            .collect()
    }
}

/// The track's video settings and level. Main is the only profile.
fn settings(track: &Track) -> (&Video, Av1Level) {
    match (&track.params, &track.codec_params) {
        (Params::Video(video), CodecParams::Av1 { level, .. }) => {
            (video, *level)
        },
        _ => unreachable!("AV1 tracks are resolved with AV1 parameters"),
    }
}

/// `seq_level_idx`: the level's major version less 2, then its minor
/// version, in 3 and 2 bits.
const fn level_idx(level: Av1Level) -> u8 {
    match level {
        Av1Level::L2_0 => 0,
        Av1Level::L2_1 => 1,
        Av1Level::L3_0 => 4,
        Av1Level::L3_1 => 5,
        Av1Level::L4_0 => 8,
        Av1Level::L4_1 => 9,
        Av1Level::L5_0 => 12,
        Av1Level::L5_1 => 13,
        Av1Level::L5_2 => 14,
        Av1Level::L5_3 => 15,
        Av1Level::L6_0 => 16,
        Av1Level::L6_1 => 17,
        Av1Level::L6_2 => 18,
        Av1Level::L6_3 => 19,
    }
}

/// An OBU with its header and size field.
fn obu(obu_type: u8, payload: &[u8]) -> Vec<u8> {
    // forbidden bit, type, no extension, has size field, reserved bit.
    let mut obu = vec![obu_type << 3 | 0b010];
    let mut size = payload.len();
    loop {
        let byte = (size & 0x7F) as u8;
        size >>= 7;
        if size == 0 {
            obu.push(byte);
            break;
        }
        obu.push(byte | 0x80);
    }
    obu.extend(payload);
    obu
}

/// Runs a closure writing to a fresh bit writer.
fn written(write: impl FnOnce(&mut Writer) -> std::io::Result<()>) -> Writer {
    let mut w = bits::writer();
    write(&mut w).expect("writing to memory");
    w
}

/// The bits needed for a frame dimension less one, at least one.
fn size_bits(size: u32) -> u32 {
    (u32::BITS - (size - 1).leading_zeros()).max(1)
}

/// Whether the video is 10-bit rather than 8-bit: Dolby Vision's base
/// layer is. Nothing else changes: a DC prediction with no neighbours is
/// mid-grey at either depth.
fn high_bitdepth(video: &Video) -> bool {
    video.dv_profile.is_some_and(DvProfile::is_10_bit)
}

/// The sequence header OBU (5.5).
fn sequence_header(video: &Video, level: Av1Level) -> Vec<u8> {
    let w = written(|w| {
        w.write::<3, u8>(0)?; // seq_profile: Main
        w.write_bit(false)?; // still_picture
        w.write_bit(false)?; // reduced_still_picture_header
        w.write_bit(false)?; // timing_info_present_flag
        w.write_bit(false)?; // initial_display_delay_present_flag
        w.write::<5, u8>(0)?; // operating_points_cnt_minus_1
        w.write::<12, u16>(0)?; // operating_point_idc[0]
        let level = level_idx(level);
        w.write::<5, u8>(level)?; // seq_level_idx[0]
        if level > 7 {
            w.write_bit(false)?; // seq_tier[0]: main
        }
        let width_bits = size_bits(video.width);
        let height_bits = size_bits(video.height);
        assert!(
            width_bits <= 16 && height_bits <= 16,
            "AV1 pictures are at most 65536 wide and high"
        );
        w.write::<4, u32>(width_bits - 1)?;
        w.write::<4, u32>(height_bits - 1)?;
        w.write_var(width_bits, video.width - 1)?; // max_frame_width_minus_1
        w.write_var(height_bits, video.height - 1)?;
        w.write_bit(false)?; // frame_id_numbers_present_flag
        w.write_bit(false)?; // use_128x128_superblock
        w.write_bit(false)?; // enable_filter_intra
        w.write_bit(false)?; // enable_intra_edge_filter
        w.write_bit(false)?; // enable_interintra_compound
        w.write_bit(false)?; // enable_masked_compound
        w.write_bit(false)?; // enable_warped_motion
        w.write_bit(false)?; // enable_dual_filter
        w.write_bit(false)?; // enable_order_hint
        w.write_bit(false)?; // seq_choose_screen_content_tools
        w.write_bit(false)?; // seq_force_screen_content_tools
        w.write_bit(false)?; // enable_superres
        w.write_bit(false)?; // enable_cdef
        w.write_bit(false)?; // enable_restoration
        // color_config: 4:2:0, colour unspecified, limited range.
        w.write_bit(high_bitdepth(video))?; // high_bitdepth
        w.write_bit(false)?; // mono_chrome
        w.write_bit(false)?; // color_description_present_flag
        w.write_bit(false)?; // color_range
        w.write::<2, u8>(0)?; // chroma_sample_position: unknown
        w.write_bit(false)?; // separate_uv_delta_q
        w.write_bit(false)?; // film_grain_params_present
        // trailing_bits
        w.write_bit(true)?;
        w.byte_align()
    });
    obu(OBU_SEQUENCE_HEADER, &w.into_writer())
}

/// The frame's size in 4x4 mode info units: whole 8x8 blocks.
fn mi_size(video: &Video) -> (u32, u32) {
    (2 * video.width.div_ceil(8), 2 * video.height.div_ceil(8))
}

/// The smallest `k` for which `block << k` reaches `target` (`tile_log2`).
fn tile_log2(block: u32, target: u32) -> u32 {
    let mut k = 0;
    while block << k < target {
        k += 1;
    }
    k
}

/// The frame's tiles, uniformly spaced and as few as allowed (5.9.15).
struct Tiles {
    cols_log2: u32,
    rows_log2: u32,
    /// Where each tile column and row starts, in mode info units, then the
    /// frame's edge.
    col_starts: Vec<u32>,
    row_starts: Vec<u32>,
}

impl Tiles {
    fn new(mi_cols: u32, mi_rows: u32) -> Self {
        let sb_cols = mi_cols.div_ceil(1 << SB_MI_LOG2);
        let sb_rows = mi_rows.div_ceil(1 << SB_MI_LOG2);
        let cols_log2 = tile_log2(MAX_TILE_WIDTH_SB, sb_cols);
        let min_tiles_log2 =
            cols_log2.max(tile_log2(MAX_TILE_AREA_SB, sb_rows * sb_cols));
        let rows_log2 = min_tiles_log2.saturating_sub(cols_log2);
        let starts = |sbs: u32, log2: u32, edge: u32| {
            let step = sbs.div_ceil(1 << log2) as usize;
            (0..sbs)
                .step_by(step)
                .map(|sb| sb << SB_MI_LOG2)
                .chain([edge])
                .collect()
        };
        Self {
            cols_log2,
            rows_log2,
            col_starts: starts(sb_cols, cols_log2, mi_cols),
            row_starts: starts(sb_rows, rows_log2, mi_rows),
        }
    }

    /// `tile_info()`: uniform spacing, no increments over the minimums.
    fn write_info(
        &self,
        w: &mut Writer,
        sb_cols: u32,
        sb_rows: u32,
    ) -> std::io::Result<()> {
        w.write_bit(true)?; // uniform_tile_spacing_flag
        if self.cols_log2 < tile_log2(1, sb_cols.min(MAX_TILE_COLS)) {
            w.write_bit(false)?; // increment_tile_cols_log2
        }
        if self.rows_log2 < tile_log2(1, sb_rows.min(MAX_TILE_ROWS)) {
            w.write_bit(false)?; // increment_tile_rows_log2
        }
        if self.cols_log2 > 0 || self.rows_log2 > 0 {
            // context_update_tile_id: the first tile.
            w.write_var(self.cols_log2 + self.rows_log2, 0u32)?;
            w.write::<2, u8>(TILE_SIZE_BYTES - 1)?; // tile_size_bytes_minus_1
        }
        Ok(())
    }
}

/// A key frame OBU: its header, then one tile group of every tile (5.10).
fn key_frame(video: &Video) -> Vec<u8> {
    let (mi_cols, mi_rows) = mi_size(video);
    let tiles = Tiles::new(mi_cols, mi_rows);
    let mut w = written(|w| {
        // uncompressed_header (5.9.2)
        w.write_bit(false)?; // show_existing_frame
        w.write::<2, u8>(0)?; // frame_type: KEY_FRAME
        w.write_bit(true)?; // show_frame
        w.write_bit(true)?; // disable_cdf_update
        w.write_bit(false)?; // frame_size_override_flag
        w.write_bit(false)?; // render_and_frame_size_different
        tiles.write_info(
            w,
            mi_cols.div_ceil(1 << SB_MI_LOG2),
            mi_rows.div_ceil(1 << SB_MI_LOG2),
        )?;
        // quantization_params
        w.write::<8, u8>(BASE_Q_IDX)?;
        w.write_bit(false)?; // DeltaQYDc delta_coded
        w.write_bit(false)?; // DeltaQUDc delta_coded
        w.write_bit(false)?; // DeltaQUAc delta_coded
        w.write_bit(false)?; // using_qmatrix
        w.write_bit(false)?; // segmentation_enabled
        w.write_bit(false)?; // delta_q_present
        // loop_filter_params: off.
        w.write::<6, u8>(0)?; // loop_filter_level[0]
        w.write::<6, u8>(0)?; // loop_filter_level[1]
        w.write::<3, u8>(0)?; // loop_filter_sharpness
        w.write_bit(false)?; // loop_filter_delta_enabled
        w.write_bit(false)?; // tx_mode_select: largest transforms
        w.write_bit(false)?; // reduced_tx_set
        w.byte_align()?;
        // tile_group_obu (5.11.1)
        let tile_count =
            (tiles.col_starts.len() - 1) * (tiles.row_starts.len() - 1);
        if tile_count > 1 {
            w.write_bit(false)?; // tile_start_and_end_present_flag
        }
        w.byte_align()
    });
    let mut picture = Picture::new(mi_cols, mi_rows);
    let tile_data: Vec<Vec<u8>> = tiles
        .row_starts
        .windows(2)
        .flat_map(|rows| {
            tiles.col_starts.windows(2).map(move |cols| (rows, cols))
        })
        .map(|(rows, cols)| picture.tile(rows[0]..rows[1], cols[0]..cols[1]))
        .collect();
    let last = tile_data.len() - 1;
    for (i, data) in tile_data.iter().enumerate() {
        if i != last {
            let size = u32::try_from(data.len() - 1).expect("tile under 4 GiB");
            w.write_bytes(&size.to_le_bytes())
                .expect("writing to memory");
        }
        w.write_bytes(data).expect("writing to memory");
    }
    obu(OBU_FRAME, &w.into_writer())
}

/// A block size, as base-2 logarithms of its width and height in 4x4 mode
/// info units.
#[derive(Clone, Copy)]
struct BlockSize {
    width_log2: u8,
    height_log2: u8,
}

/// What's been decoded so far, per mode info unit, for choosing the
/// contexts of later blocks: each one's block size.
struct Picture {
    mi_cols: u32,
    mi_rows: u32,
    sizes: Vec<BlockSize>,
}

/// One tile being coded.
struct Tile<'a> {
    picture: &'a mut Picture,
    rows: std::ops::Range<u32>,
    cols: std::ops::Range<u32>,
    encoder: Encoder,
}

impl Picture {
    fn new(mi_cols: u32, mi_rows: u32) -> Self {
        let empty = BlockSize {
            width_log2: 0,
            height_log2: 0,
        };
        Self {
            mi_cols,
            mi_rows,
            sizes: vec![empty; (mi_cols * mi_rows) as usize],
        }
    }

    /// Codes a tile (`decode_tile`, 5.11.2): each 64x64 superblock.
    fn tile(
        &mut self,
        rows: std::ops::Range<u32>,
        cols: std::ops::Range<u32>,
    ) -> Vec<u8> {
        let mut tile = Tile {
            picture: self,
            rows: rows.clone(),
            cols: cols.clone(),
            encoder: Encoder::new(),
        };
        for r in rows.step_by(1 << SB_MI_LOG2) {
            for c in cols.clone().step_by(1 << SB_MI_LOG2) {
                tile.partition(r, c, SB_MI_LOG2);
            }
        }
        tile.encoder.finish()
    }
}

impl Tile<'_> {
    fn size(&self, r: u32, c: u32) -> BlockSize {
        self.picture.sizes[(r * self.picture.mi_cols + c) as usize]
    }

    /// Whether the units above and to the left are in the tile.
    fn available(&self, r: u32, c: u32) -> (bool, bool) {
        (r > self.rows.start, c > self.cols.start)
    }

    /// `decode_partition` (5.11.4) for a square block: no partition where
    /// the block fits, otherwise the half that's inside, or a split.
    fn partition(&mut self, r: u32, c: u32, size_log2: u32) {
        let (mi_rows, mi_cols) = (self.picture.mi_rows, self.picture.mi_cols);
        if r >= mi_rows || c >= mi_cols {
            return;
        }
        let half = 1 << (size_log2 - 1);
        let has_rows = r + half < mi_rows;
        let has_cols = c + half < mi_cols;
        let partition = if size_log2 == 1 {
            // 8x8 blocks always fit: the frame is whole 8x8 blocks.
            self.encoder.symbol(
                PARTITION_NONE,
                &PARTITION_W8[self.partition_context(r, c, size_log2)],
            );
            PARTITION_NONE
        } else {
            let cdf = &PARTITION[size_log2 as usize - 2]
                [self.partition_context(r, c, size_log2)];
            // The probability of each partition type.
            let p = |i: usize| {
                let below = if i == 0 { 0 } else { cdf[i - 1] };
                cdf.get(i).copied().unwrap_or(32768) - below
            };
            match (has_rows, has_cols) {
                (true, true) => {
                    self.encoder.symbol(PARTITION_NONE, cdf);
                    PARTITION_NONE
                },
                (false, true) => {
                    // split_or_horz, with the probabilities of the types
                    // that split horizontally.
                    let split = p(PARTITION_VERT)
                        + p(PARTITION_SPLIT)
                        + p(PARTITION_HORZ_A)
                        + p(PARTITION_VERT_A)
                        + p(PARTITION_VERT_B)
                        + p(PARTITION_VERT_4);
                    self.encoder.bool(false, split);
                    PARTITION_HORZ
                },
                (true, false) => {
                    let split = p(PARTITION_HORZ)
                        + p(PARTITION_SPLIT)
                        + p(PARTITION_HORZ_A)
                        + p(PARTITION_HORZ_B)
                        + p(PARTITION_VERT_A)
                        + p(PARTITION_HORZ_4);
                    self.encoder.bool(false, split);
                    PARTITION_VERT
                },
                (false, false) => PARTITION_SPLIT,
            }
        };
        let size_log2 = size_log2 as u8;
        match partition {
            PARTITION_NONE => self.block(r, c, BlockSize {
                width_log2: size_log2,
                height_log2: size_log2,
            }),
            PARTITION_HORZ => self.block(r, c, BlockSize {
                width_log2: size_log2,
                height_log2: size_log2 - 1,
            }),
            PARTITION_VERT => self.block(r, c, BlockSize {
                width_log2: size_log2 - 1,
                height_log2: size_log2,
            }),
            _ => {
                let size_log2 = u32::from(size_log2) - 1;
                for (dr, dc) in [(0, 0), (0, half), (half, 0), (half, half)] {
                    self.partition(r + dr, c + dc, size_log2);
                }
            },
        }
    }

    /// The partition context: whether the block above is narrower and the
    /// block to the left shorter than this one.
    fn partition_context(&self, r: u32, c: u32, size_log2: u32) -> usize {
        let (avail_up, avail_left) = self.available(r, c);
        let above =
            avail_up && u32::from(self.size(r - 1, c).width_log2) < size_log2;
        let left = avail_left
            && u32::from(self.size(r, c - 1).height_log2) < size_log2;
        usize::from(left) * 2 + usize::from(above)
    }

    /// `decode_block` (5.11.5) for an intra frame: skipped, so no residual,
    /// with DC prediction for luma and chroma.
    fn block(&mut self, r: u32, c: u32, size: BlockSize) {
        let (avail_up, avail_left) = self.available(r, c);
        // Every block is skipped, so the context counts the neighbours.
        let skip_context = usize::from(avail_up) + usize::from(avail_left);
        self.encoder.symbol(1, &SKIP[skip_context]);
        // Every neighbour is DC (as are missing ones): context [0][0].
        self.encoder.symbol(0, &Y_MODE);
        // Chroma from luma is allowed in blocks up to 32x32.
        if size.width_log2.max(size.height_log2) <= 3 {
            self.encoder.symbol(0, &UV_MODE_CFL);
        } else {
            self.encoder.symbol(0, &UV_MODE);
        }
        let (mi_rows, mi_cols) = (self.picture.mi_rows, self.picture.mi_cols);
        let rows = r..(r + (1 << size.height_log2)).min(mi_rows);
        for row in rows {
            for col in c..(c + (1 << size.width_log2)).min(mi_cols) {
                self.picture.sizes[(row * mi_cols + col) as usize] = size;
            }
        }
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
        for level in Av1Level::ALL {
            let track = track(&format!(
                "[[video]]\ncodec = \"av1\"\nlevel = \"{level}\"\nwidth = \
                 16\nheight = 16"
            ));
            let private = Av1.codec_private(&track, 0);
            let mut warnings = Vec::new();
            assert_eq!(
                Av1.read_params(
                    Stored {
                        codec_private: private.as_deref(),
                        ..Stored::default()
                    },
                    &mut warnings
                ),
                ReadParams {
                    profile: Some("main"),
                    level: Some(level.name()),
                    ..ReadParams::default()
                }
            );
            assert_eq!(warnings, []);
        }
    }

    #[test]
    fn unknown_parameters_are_left_out() {
        let track =
            track("[[video]]\ncodec = \"av1\"\nwidth = 16\nheight = 16");
        let mut private = Av1.codec_private(&track, 0).unwrap();
        // seq_profile 1 (High), then seq_level_idx 31 (no level) at the
        // high tier.
        private[1] = 1 << 5 | 31;
        private[2] |= 0x80;
        let mut warnings = Vec::new();
        assert_eq!(
            Av1.read_params(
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
                codec: Codec::Av1,
                profile_idc: 1
            },
            ParamWarning::Tier { codec: Codec::Av1 },
            ParamWarning::Level {
                codec: Codec::Av1,
                level_idc: 31
            },
        ]);
        let mut warnings = Vec::new();
        Av1.read_params(Stored::default(), &mut warnings);
        assert_eq!(warnings, [ParamWarning::Record { record: "av1C" }]);
    }

    #[test]
    fn small_picture() {
        let track =
            track("[[video]]\ncodec = \"av1\"\nwidth = 16\nheight = 16");
        let frames = Av1.frames(&track, 83_416_666);
        assert_eq!(frames[0].data, frames[1].data);
        insta::assert_snapshot!(format!(
            "av1C: {}\nframe: {}",
            hex(&Av1.codec_private(&track, 0).unwrap()),
            hex(&frames[0].data),
        ));
    }

    #[test]
    fn tiles() {
        // At most 4096 wide and 4096x2304 in area: 8K (1920x1080 4x4 mode
        // info units) takes two columns, and its area two rows.
        let tiles = Tiles::new(1920, 1080);
        assert_eq!((tiles.cols_log2, tiles.rows_log2), (1, 1));
        assert_eq!(tiles.col_starts, [0, 960, 1920]);
        assert_eq!(tiles.row_starts, [0, 544, 1080]);
        // 1080p is one tile.
        let tiles = Tiles::new(480, 270);
        assert_eq!(tiles.col_starts, [0, 480]);
        assert_eq!(tiles.row_starts, [0, 270]);
    }
    #[test]
    fn colour_is_read_from_the_sequence_header() {
        let record = crate::codecs::fixtures::from_hex(
            crate::codecs::fixtures::AV1C_BT2020_PQ,
        );
        let mut warnings = Vec::new();
        let params = Av1.read_params(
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
    #[test]
    fn colour_is_read_from_an_in_band_sequence_header() {
        let record = crate::codecs::fixtures::from_hex(
            crate::codecs::fixtures::AV1C_NO_CONFIG_OBUS,
        );
        // Led by another unit: an access unit delimiter or temporal
        // delimiter.
        let frame = [
            &[0x12, 0x00][..],
            &crate::codecs::fixtures::av1_sequence_header(),
        ]
        .concat();
        let mut warnings = Vec::new();
        let params = Av1.read_params(
            Stored {
                codec_private: Some(&record),
                first_frame: Some(&frame),
            },
            &mut warnings,
        );
        assert_eq!(params.colour, CodedColour {
            matrix_coefficients: Some(9),
            transfer_characteristics: Some(16),
            missing: false,
        });
    }
}
