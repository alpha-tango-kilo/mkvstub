//! AAC-LC audio (`A_AAC`).
//!
//! The `CodecPrivate` is an AudioSpecificConfig. Each frame is a raw data
//! block with one element per channel group, each carrying no spectral data
//! (`max_sfb` of 0), which decodes as silence.

use bitstream_io::{BigEndian, BitWrite, BitWriter};

use super::{CodecImpl, Frame};
use crate::{
    resolve::{Params, Track},
    spec::ChannelLayout,
};

/// AAC audio.
pub(crate) struct Aac;

/// Samples per AAC frame.
const SAMPLES_PER_FRAME: u64 = 1024;

/// The sample rate, in Hz.
const SAMPLE_RATE: u64 = 48_000;

/// A frame's length in nanoseconds, rounded: 21.3 ms.
const FRAME_NS: u64 =
    (SAMPLES_PER_FRAME * 1_000_000_000 + SAMPLE_RATE / 2) / SAMPLE_RATE;

/// The layouts the original MPEG-4 channel configurations (1 to 7) define.
/// None has two channels plus LFE. `6.1` needs configuration 11, from a
/// later amendment that VLC's AAC decoder (libfaad2) rejects.
const LAYOUTS: [ChannelLayout; 7] = [
    ChannelLayout::Mono,
    ChannelLayout::Stereo,
    ChannelLayout::Surround,
    ChannelLayout::Quad,
    ChannelLayout::Five,
    ChannelLayout::FivePointOne,
    ChannelLayout::SevenPointOne,
];

/// Syntax elements of a raw data block.
#[derive(Clone, Copy)]
enum Element {
    /// A single channel element.
    Single = 0,
    /// A channel pair element.
    Pair = 1,
    /// A low-frequency effects element.
    Lfe = 3,
}

/// Marks the end of a raw data block.
const ID_END: u8 = 7;

/// A layout's channel configuration and its elements, in order (ISO/IEC
/// 14496-3, table 1.19). `7.1` is configuration 7 (with front wide
/// speakers), which every tested player supports, rather than 12.
fn configuration(layout: ChannelLayout) -> (u8, &'static [Element]) {
    use Element::{Lfe, Pair, Single};
    match layout {
        ChannelLayout::Mono => (1, &[Single]),
        ChannelLayout::Stereo => (2, &[Pair]),
        ChannelLayout::Surround => (3, &[Single, Pair]),
        ChannelLayout::Quad => (4, &[Single, Pair, Single]),
        ChannelLayout::Five => (5, &[Single, Pair, Pair]),
        ChannelLayout::FivePointOne => (6, &[Single, Pair, Pair, Lfe]),
        ChannelLayout::SevenPointOne => (7, &[Single, Pair, Pair, Pair, Lfe]),
        ChannelLayout::Stereo1 | ChannelLayout::SixPointOne => {
            panic!("not an AAC layout")
        },
    }
}

impl CodecImpl for Aac {
    fn channel_layouts(&self) -> &'static [ChannelLayout] {
        &LAYOUTS
    }

    /// The AudioSpecificConfig: AAC-LC at 48 kHz.
    fn codec_private(
        &self,
        track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        let (channel_configuration, _) = configuration(layout(track));
        let mut w = BitWriter::endian(Vec::new(), BigEndian);
        (|| -> std::io::Result<()> {
            w.write::<5, u8>(2)?; // audio object type: AAC-LC
            w.write::<4, u8>(3)?; // sampling frequency index: 48 kHz
            w.write::<4, u8>(channel_configuration)?;
            w.write_bit(false)?; // frame length: 1024 samples
            w.write_bit(false)?; // doesn't depend on a core coder
            w.write_bit(false)?; // no extension
            Ok(())
        })()
        .expect("writing to memory");
        Some(w.into_writer())
    }

    /// Enough frames to cover the file.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let (_, elements) = configuration(layout(track));
        let block = raw_data_block(elements);
        (0..duration_ns.div_ceil(FRAME_NS))
            .map(|_| Frame {
                data: block.clone(),
                duration_ns: FRAME_NS,
                keyframe: true,
            })
            .collect()
    }
}

/// A silent raw data block.
fn raw_data_block(elements: &[Element]) -> Vec<u8> {
    let mut w = BitWriter::endian(Vec::new(), BigEndian);
    (|| -> std::io::Result<()> {
        // Instance tags count each kind of element separately.
        let mut instances = [0u8; 4];
        for &element in elements {
            let tag = &mut instances[element as usize];
            w.write::<3, u8>(element as u8)?; // id_syn_ele
            w.write::<4, u8>(*tag)?; // element_instance_tag
            *tag += 1;
            match element {
                Element::Single | Element::Lfe => {
                    silent_channel_stream(&mut w)?
                },
                Element::Pair => {
                    w.write_bit(false)?; // common_window: no
                    silent_channel_stream(&mut w)?;
                    silent_channel_stream(&mut w)?;
                },
            }
        }
        w.write::<3, u8>(ID_END)?;
        w.byte_align()
    })()
    .expect("writing to memory");
    w.into_writer()
}

/// An individual channel stream with no spectral data.
fn silent_channel_stream(
    w: &mut BitWriter<Vec<u8>, BigEndian>,
) -> std::io::Result<()> {
    w.write::<8, u8>(100)?; // global_gain: any value, nothing is scaled
    // ics_info
    w.write_bit(false)?; // ics_reserved_bit
    w.write::<2, u8>(0)?; // window_sequence: one long window
    w.write_bit(false)?; // window_shape: sine
    w.write::<6, u8>(0)?; // max_sfb: no scale factor bands, so no data
    w.write_bit(false)?; // predictor_data_present
    // With no bands, section and scale factor data are empty.
    w.write_bit(false)?; // pulse_data_present
    w.write_bit(false)?; // tns_data_present
    w.write_bit(false) // gain_control_data_present
}

fn layout(track: &Track) -> ChannelLayout {
    match &track.params {
        Params::Audio(audio) => audio.layout,
        _ => unreachable!("AAC tracks are audio"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn blocks() {
        let blocks: Vec<_> = LAYOUTS
            .iter()
            .map(|&layout| {
                let (config, elements) = configuration(layout);
                format!(
                    "{} {config:2}: {}",
                    layout.name(),
                    hex(&raw_data_block(elements))
                )
            })
            .collect();
        insta::assert_snapshot!(blocks.join("\n"));
    }
}
