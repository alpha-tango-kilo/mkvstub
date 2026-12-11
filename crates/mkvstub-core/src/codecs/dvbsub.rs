//! DVB bitmap subtitles (`S_DVBSUB`), as broadcast TV uses (ETSI EN 300
//! 743).
//!
//! The `CodecPrivate` is the stream's subtitling descriptor without its
//! language: composition and ancillary page IDs, then the subtitling type.
//! A Matroska block holds one display set: its segments, each a sync byte,
//! a type, the page ID, a 16-bit length and its data, without the PES
//! packet's data identifier or end marker. The stub's display set shows an
//! opaque pixel on each of the object's two interlaced lines.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// DVB subtitles.
pub(crate) struct DvbSub;

/// The one page the stream has, as both composition and ancillary page.
const PAGE: u16 = 1;

/// `subtitling_type` 0x10: normal subtitles, with no aspect ratio.
const SUBTITLING_TYPE: u8 = 0x10;

/// Every segment starts with this.
const SYNC: u8 = 0x0F;

/// Segment types.
const PAGE_COMPOSITION: u8 = 0x10;
const REGION_COMPOSITION: u8 = 0x11;
const CLUT_DEFINITION: u8 = 0x12;
const OBJECT_DATA: u8 = 0x13;
const DISPLAY_DEFINITION: u8 = 0x14;
const END_OF_DISPLAY_SET: u8 = 0x80;

/// The display's size: the default video size.
const WIDTH: u16 = 1920;
const HEIGHT: u16 = 1080;

impl CodecImpl for DvbSub {
    fn codec_private(
        &self,
        _track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        Some(
            [&PAGE.to_be_bytes()[..], &PAGE.to_be_bytes(), &[
                SUBTITLING_TYPE,
            ]]
            .concat(),
        )
    }

    /// One display set lasting the whole file.
    fn frames(&self, _track: &Track, duration_ns: u64) -> Vec<Frame> {
        // The page times out after the file ends, in whole seconds.
        let time_out = u8::try_from(duration_ns.div_ceil(1_000_000_000))
            .unwrap_or(u8::MAX);
        let data = [
            segment(DISPLAY_DEFINITION, &display_definition()),
            segment(PAGE_COMPOSITION, &page_composition(time_out)),
            segment(REGION_COMPOSITION, &region_composition()),
            segment(CLUT_DEFINITION, &clut_definition()),
            segment(OBJECT_DATA, &object_data()),
            segment(END_OF_DISPLAY_SET, &[]),
        ]
        .concat();
        vec![Frame {
            data,
            duration_ns,
            keyframe: true,
        }]
    }
}

/// A segment: sync byte, type, page ID, length, then its data.
fn segment(segment_type: u8, data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len()).expect("segment under 64 KiB");
    [
        &[SYNC, segment_type][..],
        &PAGE.to_be_bytes(),
        &length.to_be_bytes(),
        data,
    ]
    .concat()
}

/// The display's size, as the width and height minus one.
fn display_definition() -> Vec<u8> {
    // dds_version_number 0, no display window, reserved bits.
    [
        &[0x07][..],
        &(WIDTH - 1).to_be_bytes(),
        &(HEIGHT - 1).to_be_bytes(),
    ]
    .concat()
}

/// The page: a new one (`page_state` "mode change", so decoders start
/// afresh), with region 0 at the top left.
fn page_composition(time_out: u8) -> Vec<u8> {
    vec![
        time_out,
        // page_version_number 0, page_state 2 (mode change), reserved.
        0b0000_1011,
        // region_id 0, reserved, then its position: (0, 0).
        0x00,
        0xFF,
        0x00,
        0x00,
        0x00,
        0x00,
    ]
}

/// Region 0: one pixel wide and two lines tall, as objects are interlaced,
/// 4 bits deep, using CLUT 0, holding object 0.
fn region_composition() -> Vec<u8> {
    vec![
        0x00, // region_id
        // region_version_number 0, no fill, reserved.
        0b0000_0111,
        0x00,
        0x01, // region_width: 1
        0x00,
        0x02, // region_height: 2, a line for each field
        // region_level_of_compatibility and region_depth both 4-bit,
        // reserved.
        0b0100_1011,
        0x00, // CLUT_id
        0x00, // region_8-bit_pixel_code
        // region_4-bit_pixel_code and region_2-bit_pixel_code 0, reserved.
        0b0000_0011,
        // object_id 0, a bitmap from the stream, at (0, 0).
        0x00,
        0x00,
        0x00,
        0x00,
        0xF0,
        0x00,
    ]
}

/// CLUT 0, whose 4-bit entry 1 is opaque white.
fn clut_definition() -> Vec<u8> {
    vec![
        0x00, // CLUT_id
        // CLUT_version_number 0, reserved.
        0b0000_1111,
        0x01, // CLUT_entry_id
        // A 4-bit CLUT's entry, full-range values follow.
        0b0100_0001,
        0xEB, // Y
        0x80, // Cr
        0x80, // Cb
        0x00, // T: opaque
    ]
}

/// Object 0: one pixel of colour 1 on each line. Its bottom field's data
/// is empty, so it repeats the top field's.
fn object_data() -> Vec<u8> {
    let top_field = [
        0x11, // data_type: a 4-bit pixel code string
        // Pixel code 1, then the end of the string (eight zero bits),
        // padded to a byte.
        0x10, 0x00, 0xF0, // data_type: end of object line
    ];
    let length = u16::try_from(top_field.len()).expect("small");
    [
        &[0x00, 0x00][..], // object_id
        // object_version_number 0, pixels, colours modifiable, reserved.
        &[0b0000_0001],
        &length.to_be_bytes(), // top_field_data_block_length
        &0u16.to_be_bytes(),   // bottom_field_data_block_length
        &top_field,
    ]
    .concat()
}
