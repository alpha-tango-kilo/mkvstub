//! Bit-level helpers shared by the video codecs: exp-Golomb codes, RBSP
//! trailing bits and NAL unit framing.

use std::io;

use bitstream_io::{BigEndian, BitWrite, BitWriter};

/// A big-endian bit writer into memory.
pub(crate) type Writer = BitWriter<Vec<u8>, BigEndian>;

/// A new, empty bit writer.
pub(crate) fn writer() -> Writer {
    BitWriter::endian(Vec::new(), BigEndian)
}

/// Exp-Golomb codes, as used by H.264 and H.265 headers.
pub(crate) trait ExpGolomb {
    /// Writes an unsigned exp-Golomb code, `ue(v)`.
    fn write_ue(&mut self, value: u32) -> io::Result<()>;

    /// Writes a signed exp-Golomb code, `se(v)`.
    fn write_se(&mut self, value: i32) -> io::Result<()>;

    /// Ends an RBSP: a stop bit, then zero bits to the next byte boundary.
    fn write_rbsp_trailing_bits(&mut self) -> io::Result<()>;
}

impl<W: BitWrite> ExpGolomb for W {
    fn write_ue(&mut self, value: u32) -> io::Result<()> {
        // `value + 1` in binary, preceded by one zero per bit after its
        // leading one.
        let coded = u64::from(value) + 1;
        let bits = u64::BITS - coded.leading_zeros();
        self.write_var(bits - 1, 0u64)?;
        self.write_var(bits, coded)
    }

    fn write_se(&mut self, value: i32) -> io::Result<()> {
        // Positive values map to odd codes, negative ones to even codes.
        let mapped = if value > 0 {
            2 * value.unsigned_abs() - 1
        } else {
            2 * value.unsigned_abs()
        };
        self.write_ue(mapped)
    }

    fn write_rbsp_trailing_bits(&mut self) -> io::Result<()> {
        self.write_bit(true)?;
        self.byte_align()
    }
}

/// The NAL units in a frame as Matroska and MP4 store them, each preceded
/// by its length in `length_size` big-endian bytes. Stops at a length that
/// runs past the end.
pub(crate) fn nal_units(
    mut frame: &[u8],
    length_size: usize,
) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        if !(1..=4).contains(&length_size) || frame.len() < length_size {
            return None;
        }
        let (length, rest) = frame.split_at(length_size);
        let length = length
            .iter()
            .fold(0, |n: usize, &byte| n << 8 | usize::from(byte));
        let nal = rest.get(..length)?;
        frame = &rest[length..];
        Some(nal)
    })
}

/// Escapes an RBSP for a NAL unit: inserts `0x03` wherever two zero bytes
/// are followed by a byte of 3 or less, so no start code appears inside.
pub(crate) fn escape(rbsp: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rbsp.len() + rbsp.len() / 64);
    let mut zeros = 0;
    for &byte in rbsp {
        if zeros >= 2 && byte <= 3 {
            out.push(3);
            zeros = 0;
        }
        out.push(byte);
        zeros = if byte == 0 { zeros + 1 } else { 0 };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nal_units_are_split_by_their_lengths() {
        let frame = [0, 2, 0xAA, 0xBB, 0, 1, 0xCC, 0, 9, 0xDD];
        let nals: Vec<_> = nal_units(&frame, 2).collect();
        // The last length runs past the end, so it's left out.
        assert_eq!(nals, [&[0xAA, 0xBB][..], &[0xCC]]);
        assert_eq!(nal_units(&frame, 0).count(), 0);
    }

    fn bits(write: impl FnOnce(&mut Writer)) -> String {
        let mut w = writer();
        write(&mut w);
        w.write_bit(true).unwrap();
        w.byte_align().unwrap();
        let bytes = w.into_writer();
        let all: String = bytes.iter().map(|b| format!("{b:08b}")).collect();
        // Drop the marker bit and the padding after it.
        all[..all.rfind('1').unwrap()].to_owned()
    }

    #[test]
    fn unsigned_exp_golomb() {
        // H.264 Table 9-2.
        for (value, code) in [
            (0, "1"),
            (1, "010"),
            (2, "011"),
            (3, "00100"),
            (8, "0001001"),
        ] {
            assert_eq!(bits(|w| w.write_ue(value).unwrap()), code, "{value}");
        }
    }

    #[test]
    fn signed_exp_golomb() {
        // H.264 Table 9-3.
        for (value, code) in [(0, "1"), (1, "010"), (-1, "011"), (2, "00100")] {
            assert_eq!(bits(|w| w.write_se(value).unwrap()), code, "{value}");
        }
    }

    #[test]
    fn escaping() {
        assert_eq!(escape(&[0, 0, 1]), [0, 0, 3, 1]);
        assert_eq!(escape(&[0, 0, 0, 0]), [0, 0, 3, 0, 0]);
        assert_eq!(escape(&[0, 0, 4]), [0, 0, 4]);
        assert_eq!(escape(&[1, 0, 2, 0, 0, 3]), [1, 0, 2, 0, 0, 3, 3]);
    }
}
