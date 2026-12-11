//! SubStation Alpha subtitles (`S_TEXT/SSA`), the predecessor of ASS.
//!
//! As with ASS, the script's header is the `CodecPrivate` and each block
//! holds one event without its timing. SSA's events have `Marked` where ASS
//! has `Layer`: `ReadOrder, Marked, Style, Name, MarginL, MarginR, MarginV,
//! Effect, Text`.

use super::{CodecImpl, Frame};
use crate::resolve::Track;

/// SSA subtitles.
pub(crate) struct Ssa;

/// The smallest header the players accept as SSA: the v4.00 script type,
/// which tells it from ASS, and the events' format line.
const HEADER: &str = include_str!("../../assets/subtitles/header.ssa");

/// One event, as a Matroska block holds it: read order 0, not marked, the
/// `Default` style, no name, zero margins, no effect, and one character of
/// text.
const EVENT: &str = include_str!("../../assets/subtitles/event.ssa");

impl CodecImpl for Ssa {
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
