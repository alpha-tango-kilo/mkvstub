//! Advanced SubStation Alpha subtitles (`S_TEXT/ASS`).
//!
//! In Matroska the script's header (everything before the events) is the
//! `CodecPrivate`, and each block holds one event without its timing:
//! `ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV, Effect, Text`.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// ASS subtitles.
pub(crate) struct Ass;

/// The smallest header the players accept: no styles, just the events'
/// format line.
const HEADER: &str = include_str!("../../assets/subtitles/header.ass");

/// One event, as a Matroska block holds it (no timing, no `Dialogue:`
/// prefix): read order 0, layer 0, the `Default` style, which libass always
/// provides (naming no style makes it warn), no name, zero margins, no
/// effect, and one character of text.
const EVENT: &str = include_str!("../../assets/subtitles/event.ass");

impl CodecImpl for Ass {
    fn codec_private(
        &self,
        _track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        Some(HEADER.as_bytes().to_vec())
    }

    /// One event lasting the whole file.
    fn frames(&self, _track: &Track, duration_ns: u64) -> Vec<Frame> {
        vec![Frame {
            data: EVENT.as_bytes().to_vec(),
            duration_ns,
            keyframe: true,
        }]
    }
}
