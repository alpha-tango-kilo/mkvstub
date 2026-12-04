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

/// The smallest WebVTT file header: the signature line alone, without a
/// line break, as mkvmerge writes it.
const HEADER: &str = include_str!("../../assets/subtitles/header.vtt");

/// The cue's text, which is all a Matroska block holds of a cue: one
/// character, since ffmpeg drops empty subtitle packets.
const CUE: &str = include_str!("../../assets/subtitles/cue.vtt");

impl CodecImpl for WebVtt {
    /// The WebVTT file header: everything before the first cue.
    fn codec_private(
        &self,
        _track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        Some(HEADER.as_bytes().to_vec())
    }

    /// One cue lasting the whole file.
    fn frames(&self, _track: &Track, duration_ns: u64) -> Vec<Frame> {
        vec![Frame {
            data: CUE.as_bytes().to_vec(),
            duration_ns,
            keyframe: true,
        }]
    }
}
