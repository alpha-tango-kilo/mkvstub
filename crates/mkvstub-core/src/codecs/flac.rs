//! FLAC audio (`A_FLAC`).
//!
//! The `CodecPrivate` is the stream's `fLaC` marker and STREAMINFO block.
//! The stub is one frame covering the whole file, in which every channel is
//! a constant subframe of silence: three bytes per channel.

use bitstream_io::{BigEndian, BitWrite, BitWriter};
use crc::{CRC_8_SMBUS, CRC_16_UMTS, Crc};

use super::{CodecImpl, Frame};
use crate::{
    resolve::{Params, Track},
    spec::ChannelLayout,
};

/// FLAC audio.
pub(crate) struct Flac;

/// The sample rate, in Hz.
const SAMPLE_RATE: u32 = 48_000;

/// Bits per sample.
const BITS_PER_SAMPLE: u8 = 16;

/// The layouts FLAC's channel assignments define. Three channels has no
/// LFE, so there's no `2.1`.
const LAYOUTS: [ChannelLayout; 8] = [
    ChannelLayout::Mono,
    ChannelLayout::Stereo,
    ChannelLayout::Surround,
    ChannelLayout::Quad,
    ChannelLayout::Five,
    ChannelLayout::FivePointOne,
    ChannelLayout::SixPointOne,
    ChannelLayout::SevenPointOne,
];

/// The frame header's checksum: CRC-8, polynomial 0x07.
const CRC_8: Crc<u8> = Crc::<u8>::new(&CRC_8_SMBUS);

/// The frame's checksum: CRC-16, polynomial 0x8005.
const CRC_16: Crc<u16> = Crc::<u16>::new(&CRC_16_UMTS);

impl CodecImpl for Flac {
    fn channel_layouts(&self) -> &'static [ChannelLayout] {
        &LAYOUTS
    }

    /// The header states the block size and total samples: the one frame,
    /// the file's length.
    fn codec_private(
        &self,
        track: &Track,
        duration_ns: u64,
    ) -> Option<Vec<u8>> {
        Some(stream_header(channels(track), samples(duration_ns)))
    }

    /// One frame of exactly the file's length.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let samples = samples(duration_ns);
        vec![Frame {
            data: frame(channels(track), samples),
            duration_ns,
            keyframe: true,
        }]
    }
}

/// A duration in samples, rounded.
fn samples(duration_ns: u64) -> u16 {
    let samples =
        (duration_ns * u64::from(SAMPLE_RATE) + 500_000_000) / 1_000_000_000;
    u16::try_from(samples).expect("a stub lasts under 65535 samples")
}

fn channels(track: &Track) -> u8 {
    match &track.params {
        Params::Audio(audio) => audio.layout.channels(),
        _ => unreachable!("FLAC tracks are audio"),
    }
}

/// `fLaC`, then the STREAMINFO block, the last metadata block.
fn stream_header(channels: u8, block_size: u16) -> Vec<u8> {
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        w.write_bytes(b"fLaC")?;
        w.write_bit(true)?; // last metadata block
        w.write::<7, u8>(0)?; // block type: STREAMINFO
        w.write::<24, u32>(34)?; // block length
        w.write::<16, u16>(block_size)?; // minimum block size
        w.write::<16, u16>(block_size)?; // maximum block size
        w.write::<24, u32>(0)?; // minimum frame size: unknown
        w.write::<24, u32>(0)?; // maximum frame size: unknown
        w.write::<20, u32>(SAMPLE_RATE)?;
        w.write::<3, u8>(channels - 1)?;
        w.write::<5, u8>(BITS_PER_SAMPLE - 1)?;
        w.write::<36, u64>(u64::from(block_size))?; // total samples
        w.write_bytes(&[0; 16]) // MD5 of the audio: unknown
    })()
    .expect("writing to memory");
    w.into_writer()
}

/// A frame of silence: its header, a constant subframe per channel, and
/// the checksum.
fn frame(channels: u8, samples: u16) -> Vec<u8> {
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        w.write::<14, u16>(0b11_1111_1111_1110)?; // sync code
        w.write_bit(false)?; // reserved
        w.write_bit(false)?; // fixed block size
        w.write::<4, u8>(0b0111)?; // block size: 16 bits at the end
        w.write::<4, u8>(0b1010)?; // sample rate: 48 kHz
        w.write::<4, u8>(channels - 1)?; // independent channels
        w.write::<3, u8>(0b100)?; // sample size: 16 bits
        w.write_bit(false)?; // reserved
        w.write::<8, u8>(0)?; // frame number 0, UTF-8 coded
        w.write::<16, u16>(samples - 1)?; // block size minus one
        Ok(())
    })()
    .expect("writing to memory");
    let mut data = w.into_writer();
    data.push(CRC_8.checksum(&data));

    let mut w = BitWriter::endian(data, BigEndian);
    (|| -> std::io::Result<()> {
        for _ in 0..channels {
            w.write_bit(false)?; // padding
            w.write::<6, u8>(0)?; // subframe type: constant
            w.write_bit(false)?; // no wasted bits
            w.write::<16, u16>(0)?; // the constant: silence
        }
        Ok(())
    })()
    .expect("writing to memory");
    let mut data = w.into_writer();
    data.extend(CRC_16.checksum(&data).to_be_bytes());
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resolve::resolve, spec::Spec};

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn stereo() {
        let toml = "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \"flac\"";
        let track = resolve(&Spec::from_toml(toml).unwrap())
            .unwrap()
            .tracks
            .remove(1);
        let duration_ns = 83_416_666;
        let frames = Flac.frames(&track, duration_ns);
        assert_eq!(samples(duration_ns), 4004);
        insta::assert_snapshot!(format!(
            "header: {}\nframe: {}",
            hex(&Flac.codec_private(&track, duration_ns).unwrap()),
            hex(&frames[0].data)
        ));
    }
}
