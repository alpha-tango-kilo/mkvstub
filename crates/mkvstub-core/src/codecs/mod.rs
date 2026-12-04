//! Per-codec implementations: the codec configuration (`CodecPrivate`) and
//! the stub frames written for every track.

mod avc;
mod bits;
mod srt;
mod webvtt;

use crate::{codec::Codec, resolve::Track};

/// A frame written for a track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    /// The encoded frame.
    pub data: Vec<u8>,
    /// How long the frame lasts, in milliseconds. Always positive: VLC
    /// rejects a file whose content lasts no time at all.
    pub duration_ms: u64,
    /// Whether the frame decodes on its own.
    pub keyframe: bool,
}

/// What a codec contributes to a file.
pub(crate) trait CodecImpl {
    /// The `CodecPrivate` data, if the codec needs any.
    fn codec_private(&self, _track: &Track) -> Option<Vec<u8>> {
        None
    }

    /// The stub frames, in order, generated from the track's settings. The
    /// first is a keyframe; most codecs need only that one.
    fn frames(&self, track: &Track) -> Vec<Frame>;
}

/// The implementation for a codec, if mkvstub has one yet.
pub(crate) fn implementation(codec: Codec) -> Option<&'static dyn CodecImpl> {
    match codec {
        Codec::Avc => Some(&avc::Avc),
        Codec::Srt => Some(&srt::Srt),
        Codec::WebVtt => Some(&webvtt::WebVtt),
        _ => None,
    }
}
