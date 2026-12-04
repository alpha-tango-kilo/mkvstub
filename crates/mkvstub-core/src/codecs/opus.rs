//! Opus audio (`A_OPUS`).
//!
//! The `CodecPrivate` is an Opus identification header (`OpusHead`, RFC
//! 7845). Each packet holds one empty frame per Opus stream, which decoders
//! treat as silence: just a table-of-contents byte, plus a length byte for
//! every stream but the last.

use super::{CodecImpl, Frame};
use crate::{
    resolve::{Params, Track},
    spec::ChannelLayout,
};

/// Opus audio.
pub(crate) struct Opus;

/// Every Opus stream decodes at 48 kHz.
const SAMPLE_RATE: u32 = 48_000;

/// A packet's length: 20 ms, the usual Opus frame.
const PACKET_NS: u64 = 20_000_000;

/// The layouts Opus's channel mapping families define (RFC 7845 5.1.1).
/// Three channels has no LFE, so there's no `2.1`.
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

/// How a layout is split into Opus streams.
struct Mapping {
    /// Mapping family: 0 for mono and stereo, 1 for Vorbis channel order.
    family: u8,
    /// The number of streams.
    streams: u8,
    /// How many of the streams, from the first, are stereo.
    coupled: u8,
    /// Which decoded stream channel feeds each output channel.
    channels: &'static [u8],
}

/// The mapping for a layout, from RFC 7845 5.1.1.2.
const fn mapping(layout: ChannelLayout) -> Mapping {
    let (family, streams, coupled, channels): (u8, u8, u8, &[u8]) = match layout
    {
        ChannelLayout::Mono => (0, 1, 0, &[]),
        ChannelLayout::Stereo => (0, 1, 1, &[]),
        ChannelLayout::Surround => (1, 2, 1, &[0, 2, 1]),
        ChannelLayout::Quad => (1, 2, 2, &[0, 1, 2, 3]),
        ChannelLayout::Five => (1, 3, 2, &[0, 4, 1, 2, 3]),
        ChannelLayout::FivePointOne => (1, 4, 2, &[0, 4, 1, 2, 3, 5]),
        ChannelLayout::SixPointOne => (1, 4, 3, &[0, 4, 1, 2, 3, 5, 6]),
        ChannelLayout::SevenPointOne => (1, 5, 3, &[0, 6, 1, 2, 3, 4, 5, 7]),
        ChannelLayout::Stereo1 => panic!("not an Opus layout"),
    };
    Mapping {
        family,
        streams,
        coupled,
        channels,
    }
}

/// Table-of-contents byte: configuration 31 (CELT, fullband, 20 ms), the
/// stereo flag, and frame-count code 0 (one frame).
const fn toc(stereo: bool) -> u8 {
    31 << 3 | (stereo as u8) << 2
}

impl CodecImpl for Opus {
    fn channel_layouts(&self) -> &'static [ChannelLayout] {
        &LAYOUTS
    }

    fn codec_private(
        &self,
        track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        let layout = layout(track);
        let mapping = mapping(layout);
        let mut head = [
            &b"OpusHead"[..],
            &[1],                       // version
            &[layout.channels()],       // output channel count
            &0u16.to_le_bytes(),        // pre-skip
            &SAMPLE_RATE.to_le_bytes(), // input sample rate
            &0i16.to_le_bytes(),        // output gain
            &[mapping.family],
        ]
        .concat();
        if mapping.family != 0 {
            head.extend([mapping.streams, mapping.coupled]);
            head.extend(mapping.channels);
        }
        Some(head)
    }

    /// Enough 20 ms packets to cover the file.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame> {
        let mapping = mapping(layout(track));
        // Every stream but the last is self-delimiting: its TOC byte, then
        // its frame's length (0). The last is just its TOC byte.
        let packet: Vec<u8> = (0..mapping.streams)
            .flat_map(|stream| {
                let toc = toc(stream < mapping.coupled);
                let last = stream + 1 == mapping.streams;
                if last { vec![toc] } else { vec![toc, 0] }
            })
            .collect();
        let count = duration_ns.div_ceil(PACKET_NS);
        (0..count)
            .map(|_| Frame {
                data: packet.clone(),
                duration_ns: PACKET_NS,
                keyframe: true,
            })
            .collect()
    }
}

fn layout(track: &Track) -> ChannelLayout {
    match &track.params {
        Params::Audio(audio) => audio.layout,
        _ => unreachable!("Opus tracks are audio"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{resolve::resolve, spec::Spec};

    fn track(layout: &str) -> Track {
        let toml = format!(
            "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \
             \"opus\"\nchannel_layout = \"{layout}\""
        );
        resolve(&Spec::from_toml(&toml).unwrap())
            .unwrap()
            .tracks
            .remove(1)
    }

    fn hex(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn stereo() {
        let track = track("2.0");
        insta::assert_snapshot!(hex(&Opus
            .codec_private(&track, 83_416_666)
            .unwrap()));
        assert_eq!(Opus.frames(&track, 83_416_666)[0].data, [toc(true)]);
    }

    #[test]
    fn five_point_one() {
        let track = track("5.1");
        insta::assert_snapshot!(hex(&Opus
            .codec_private(&track, 83_416_666)
            .unwrap()));
        // Two stereo streams, then two mono ones; all but the last carry a
        // zero length.
        assert_eq!(Opus.frames(&track, 83_416_666)[0].data, [
            toc(true),
            0,
            toc(true),
            0,
            toc(false),
            0,
            toc(false)
        ]);
    }

    #[test]
    fn packets_cover_the_file() {
        let frames = Opus.frames(&track("2.0"), 83_416_666);
        assert_eq!(frames.len(), 5);
    }
}
