//! Codec configuration records from real encoders, for reading back what
//! mkvstub doesn't write itself. Each was made from a 64×64 `testsrc` and
//! checked with ffprobe on the bare elementary stream, so the colour is the
//! bitstream's own rather than the container's.

/// An `avcC` from x264 whose SPS signals BT.709 matrix and transfer:
/// `-x264-params colorprim=bt709:transfer=bt709:colormatrix=bt709`.
pub(crate) const AVCC_BT709: &str = "0164000affe1001b6764000aacd94426c05a808080a0000003002000000601e244b2c001000668ebe3cb22c0fdf8f800";

/// An `hvcC` from x265 whose SPS signals a BT.2020 non-constant matrix and
/// PQ transfer: `-x265-params colorprim=bt2020:transfer=smpte2084:
/// colormatrix=bt2020nc`, 10-bit. x265's info SEI array is left out.
pub(crate) const HVCC_BT2020_PQ: &str = "0102200000009000000000001ef000fcfdfafa00000f03200001001840010c01ffff02200000030090000003000003001e959809210001002d42010102200000030090000003000003001ea0208104d96566924caf016a12201208000003000800000300c04022000100074401c172b42240";

/// That `hvcC` without its parameter sets, as when they're only sent
/// in-band.
pub(crate) const HVCC_NO_PARAMETER_SETS: &str =
    "0102200000009000000000001ef000fcfdfafa00000f00";

/// An `av1C` from SVT-AV1 whose sequence header signals a BT.2020
/// non-constant matrix and PQ transfer: `-svtav1-params
/// color-primaries=9:transfer-characteristics=16:matrix-coefficients=9`.
pub(crate) const AV1C_BT2020_PQ: &str =
    "81000c000a0d00000002afff805f0212201208";

/// The bytes a hex string spells.
pub(crate) fn from_hex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}
