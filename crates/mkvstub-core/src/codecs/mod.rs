//! Per-codec implementations: the codec configuration (`CodecPrivate`) and
//! the single stub frame written for every track.

mod srt;
mod webvtt;

use crate::{codec::Codec, resolve::Track};

/// The one frame written for a track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    /// The encoded frame.
    pub data: Vec<u8>,
    /// How long the frame lasts, in milliseconds. Always positive: VLC
    /// rejects a file whose content lasts no time at all.
    pub duration_ms: u64,
}

/// What a codec contributes to a file.
pub(crate) trait CodecImpl {
    /// The `CodecPrivate` data, if the codec needs any.
    fn codec_private(&self, _track: &Track) -> Option<Vec<u8>> {
        None
    }

    /// The stub frame, generated from the track's settings.
    fn frame(&self, track: &Track) -> Frame;
}

/// The implementation for a codec, if mkvstub has one yet.
pub(crate) fn implementation(codec: Codec) -> Option<&'static dyn CodecImpl> {
    match codec {
        Codec::Srt => Some(&srt::Srt),
        Codec::WebVtt => Some(&webvtt::WebVtt),
        _ => None,
    }
}
