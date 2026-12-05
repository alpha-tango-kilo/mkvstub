//! Per-codec implementations: the codec configuration (`CodecPrivate`) and
//! the stub frames written for every track.

mod aac;
mod ac3;
mod ass;
mod av1;
mod avc;
mod bits;
mod cabac;
mod eac3;
mod flac;
mod hevc;
mod mp3;
mod mpeg4;
mod opus;
mod pgs;
mod srt;
mod symbol;
mod vobsub;
mod webvtt;

use thiserror::Error;

use crate::{
    codec::Codec,
    resolve::Track,
    spec::{ChannelLayout, HevcTier},
};

/// A frame written for a track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    /// The encoded frame.
    pub data: Vec<u8>,
    /// How long the frame lasts, in nanoseconds. Always positive: VLC
    /// rejects a file whose content lasts no time at all.
    pub duration_ns: u64,
    /// Whether the frame decodes on its own.
    pub keyframe: bool,
}

/// Codec parameters read back from a file, as a spec gives them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReadParams {
    /// The profile's spec name.
    pub profile: Option<&'static str>,
    /// The tier.
    pub tier: Option<HevcTier>,
    /// The level's spec name.
    pub level: Option<&'static str>,
    /// The channel layout.
    pub channel_layout: Option<ChannelLayout>,
}

/// Codec parameters that can't be read back from a file.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ParamWarning {
    /// The codec configuration record is missing or can't be parsed.
    #[error(
        "the {record} record is missing or malformed; the parameters are left \
         out"
    )]
    Record {
        /// The record's name, e.g. `avcC`.
        record: &'static str,
    },
    /// The profile isn't one mkvstub writes.
    #[error("{codec} profile {profile_idc} isn't one mkvstub writes; left out")]
    Profile {
        /// The codec.
        codec: Codec,
        /// The profile's number in the stream, e.g. `profile_idc`.
        profile_idc: u8,
    },
    /// The tier is high, which mkvstub only writes for HEVC.
    #[error("{codec}'s high tier isn't one mkvstub writes; read as main")]
    Tier {
        /// The codec.
        codec: Codec,
    },
    /// The level isn't one of the codec's.
    #[error("{codec} level {level_idc} isn't a level; left out")]
    Level {
        /// The codec.
        codec: Codec,
        /// The level's number in the stream, e.g. `level_idc`.
        level_idc: u8,
    },
}

/// What a codec contributes to a file.
pub(crate) trait CodecImpl {
    /// The channel layouts an audio codec can carry. The first with a given
    /// channel count is used when only the count is given.
    fn channel_layouts(&self) -> &'static [ChannelLayout] {
        &ChannelLayout::ALL
    }

    /// The `CodecPrivate` data, if the codec needs any. `duration_ns` is the
    /// file's length, as given to [`frames`](Self::frames).
    fn codec_private(
        &self,
        _track: &Track,
        _duration_ns: u64,
    ) -> Option<Vec<u8>> {
        None
    }

    /// Reads the parameters back from a track's `CodecPrivate`. Whatever
    /// can't be read is left out, with a warning in `warnings`.
    fn read_params(
        &self,
        _codec_private: Option<&[u8]>,
        _warnings: &mut Vec<ParamWarning>,
    ) -> ReadParams {
        ReadParams::default()
    }

    /// The stub frames, in order, generated from the track's settings.
    /// Together they last at least `duration_ns`, the file's length, using
    /// whole frames, so a track may run a little past it, as in real files.
    /// The first is a keyframe; most codecs need only that one.
    fn frames(&self, track: &Track, duration_ns: u64) -> Vec<Frame>;
}

/// The implementation for a codec, or none for an unsupported codec.
pub(crate) fn implementation(codec: Codec) -> Option<&'static dyn CodecImpl> {
    match codec {
        Codec::Aac => Some(&aac::Aac),
        Codec::Ac3 => Some(&ac3::Ac3),
        Codec::Ddp => Some(&eac3::Eac3),
        Codec::Ass => Some(&ass::Ass),
        Codec::Avc => Some(&avc::Avc),
        Codec::Av1 => Some(&av1::Av1),
        Codec::Flac => Some(&flac::Flac),
        Codec::Hevc => Some(&hevc::Hevc),
        Codec::Mp3 => Some(&mp3::Mp3),
        Codec::Mpeg4 => Some(&mpeg4::Mpeg4),
        Codec::Opus => Some(&opus::Opus),
        Codec::Pgs => Some(&pgs::Pgs),
        Codec::Srt => Some(&srt::Srt),
        Codec::VobSub => Some(&vobsub::VobSub),
        Codec::WebVtt => Some(&webvtt::WebVtt),
        _ => None,
    }
}
