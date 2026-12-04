//! SubRip (`S_TEXT/UTF8`): plain UTF-8 text blocks with no codec
//! configuration.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// SubRip text subtitles.
pub(crate) struct Srt;

/// The cue's text: one character, since ffmpeg drops empty subtitle
/// packets.
const CUE: &str = include_str!("../../assets/subtitles/cue.srt");

impl CodecImpl for Srt {
    /// One cue lasting the whole file.
    fn frames(&self, _track: &Track, duration_ns: u64) -> Vec<Frame> {
        vec![Frame {
            data: CUE.as_bytes().to_vec(),
            duration_ns,
            keyframe: true,
        }]
    }
}
