//! HDR10+ dynamic metadata (SMPTE ST 2094-40), as the ITU-T T.35 payload
//! HEVC carries in an SEI and AV1 in a metadata OBU.

use bitstream_io::BitWrite;

use super::bits;

/// How the payload starts: ITU-T T.35's country code for the United States,
/// Samsung's provider code and the oriented code for SMPTE ST 2094-40, then
/// ST 2094-40's application identifier, 4.
pub(crate) const T35_HEADER: [u8; 6] = [0xB5, 0x00, 0x3C, 0x00, 0x01, 0x04];

/// The T.35 payload, from its country code. The values describe one window
/// over the whole picture, for a 400-nit display: plausible for any HDR
/// video, as a stub's picture isn't real.
pub(crate) fn t35_payload() -> Vec<u8> {
    let mut w = bits::writer();
    (|| -> std::io::Result<()> {
        for byte in T35_HEADER {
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
    })()
    .expect("writing to memory");
    w.into_writer()
}

/// Whether `data` holds an HDR10+ payload. Its start has no `00 00` in it,
/// so HEVC's escaping can't split it, and it's found as is.
pub(crate) fn contains_payload(data: &[u8]) -> bool {
    data.windows(T35_HEADER.len())
        .any(|window| window == T35_HEADER)
}
