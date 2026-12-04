//! WebVTT text subtitles (`S_TEXT/WEBVTT`), as Matroska's codec spec and
//! mkvmerge write them.
//!
//! ffmpeg doesn't recognise this codec ID, which is a known ffmpeg
//! limitation: it only reads WebM's `D_WEBVTT/SUBTITLES`, which MKVToolNix in
//! turn doesn't recognise. Matroska's own ID is used.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// WebVTT text subtitles.
pub(crate) struct WebVtt;

impl CodecImpl for WebVtt {
    /// The WebVTT file header: everything before the first cue.
    fn codec_private(&self, _track: &Track) -> Option<Vec<u8>> {
        Some(b"WEBVTT".to_vec())
    }

    /// A one-character cue lasting the whole file. In Matroska a block
    /// holds only the cue's text.
    fn frames(&self, _track: &Track, duration: u64) -> Vec<Frame> {
        vec![Frame {
            data: b".".to_vec(),
            duration,
            keyframe: true,
        }]
    }
}
