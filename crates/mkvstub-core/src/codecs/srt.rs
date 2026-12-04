//! SubRip (`S_TEXT/UTF8`): plain UTF-8 text blocks with no codec
//! configuration.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// SubRip text subtitles.
pub(crate) struct Srt;

impl CodecImpl for Srt {
    /// A one-character cue lasting one millisecond. The text can't be
    /// empty: ffmpeg drops empty subtitle packets.
    fn frames(&self, _track: &Track) -> Vec<Frame> {
        vec![Frame {
            data: b".".to_vec(),
            duration_ms: 1,
            keyframe: true,
        }]
    }
}
