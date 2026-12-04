//! SubRip (`S_TEXT/UTF8`): plain UTF-8 text blocks with no codec
//! configuration.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// SubRip text subtitles.
pub(crate) struct Srt;

impl CodecImpl for Srt {
    /// A one-character cue lasting the whole file. The text can't be
    /// empty: ffmpeg drops empty subtitle packets.
    fn frames(&self, _track: &Track, duration: u64) -> Vec<Frame> {
        vec![Frame {
            data: b".".to_vec(),
            duration,
            keyframe: true,
        }]
    }
}
