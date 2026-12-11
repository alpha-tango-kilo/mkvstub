//! Per-codec implementations: the codec configuration (`CodecPrivate`) and
//! the stub frames written for every track.

mod aac;
mod ac3;
mod ass;
mod av1;
mod avc;
mod bits;
mod cabac;
mod dvbsub;
mod eac3;
#[cfg(test)]
pub(crate) mod fixtures;
mod flac;
mod hdr10_plus;
mod hevc;
mod mp2;
mod mp3;
mod mpeg2;
mod mpeg4;
mod opus;
mod pgs;
mod srt;
mod ssa;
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
    /// The colour a video bitstream's own headers signal.
    pub colour: CodedColour,
    /// Whether the first frame has HDR10+ metadata.
    pub hdr10_plus: bool,
}

/// Colour codes (ITU-T H.273) from a video bitstream's own headers: the
/// SPS's VUI for AVC and HEVC, the sequence header for AV1. Most encoders
/// signal colour only there, not in Matroska's `Colour`. Unspecified codes
/// are left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CodedColour {
    /// The matrix coefficients.
    pub matrix_coefficients: Option<u64>,
    /// The transfer characteristics.
    pub transfer_characteristics: Option<u64>,
    /// Whether the header is missing from the configuration record, as when
    /// parameter sets are only sent in-band.
    pub missing: bool,
}

impl CodedColour {
    /// From the codes as a bitstream stores them, where 2 is unspecified.
    pub(crate) fn new(
        matrix_coefficients: u8,
        transfer_characteristics: u8,
    ) -> Self {
        let specified = |code: u8| (code != 2).then_some(u64::from(code));
        Self {
            matrix_coefficients: specified(matrix_coefficients),
            transfer_characteristics: specified(transfer_characteristics),
            missing: false,
        }
    }

    /// For a header missing from the configuration record.
    pub(crate) fn missing() -> Self {
        Self {
            missing: true,
            ..Self::default()
        }
    }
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
    /// The first frame, which gives the layout, is missing or can't be
    /// parsed.
    #[error(
        "the first {codec} frame is missing or malformed; the layout is taken \
         from the channel count"
    )]
    Frame {
        /// The codec.
        codec: Codec,
    },
    /// The audio coding mode has no layout in mkvstub, e.g. AC-3's 2/1.
    #[error(
        "{codec} audio coding mode {acmod}{} has no layout in mkvstub; the \
         layout is taken from the channel count",
        if *.lfe { " with LFE" } else { "" }
    )]
    CodingMode {
        /// The codec.
        codec: Codec,
        /// The `acmod`.
        acmod: u8,
        /// Whether there's an LFE channel.
        lfe: bool,
    },
    /// The header that signals the bitstream's colour can't be parsed.
    #[error("the {codec} {header} is malformed; its colour is left out")]
    Header {
        /// The codec.
        codec: Codec,
        /// The header, e.g. `SPS`.
        header: &'static str,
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

pub(crate) use mpeg2::{
    MAX_SIZE as MPEG2_MAX_SIZE, frame_rate_code as mpeg2_frame_rate,
};

/// What a file stores for a track, for reading its codec parameters.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Stored<'a> {
    /// The `CodecPrivate`.
    pub codec_private: Option<&'a [u8]>,
    /// The track's first frame.
    pub first_frame: Option<&'a [u8]>,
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

    /// Reads the parameters back from what a file stores for a track.
    /// Whatever can't be read is left out, with a warning in `warnings`.
    fn read_params(
        &self,
        _stored: Stored<'_>,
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

/// The layout a codec uses for a channel count when none is given: the
/// usual layout for the count, if the codec can carry it, otherwise the
/// codec's own layout with that many channels.
pub(crate) fn layout_for_channels(
    codec: Codec,
    channels: u8,
) -> Option<ChannelLayout> {
    let supported = implementation(codec)
        .map_or(&ChannelLayout::ALL[..], |codec| codec.channel_layouts());
    ChannelLayout::for_channels(channels)
        .filter(|layout| supported.contains(layout))
        .or_else(|| {
            supported
                .iter()
                .copied()
                .find(|layout| layout.channels() == channels)
        })
}

/// The implementation for a codec, or none for an unsupported codec.
pub(crate) fn implementation(codec: Codec) -> Option<&'static dyn CodecImpl> {
    match codec {
        Codec::Aac => Some(&aac::Aac),
        Codec::Ac3 => Some(&ac3::Ac3),
        Codec::Ddp => Some(&eac3::Eac3),
        Codec::Ass => Some(&ass::Ass),
        Codec::Ssa => Some(&ssa::Ssa),
        Codec::Avc => Some(&avc::Avc),
        Codec::Av1 => Some(&av1::Av1),
        Codec::Flac => Some(&flac::Flac),
        Codec::Hevc => Some(&hevc::Hevc),
        Codec::Mp2 => Some(&mp2::Mp2),
        Codec::Mp3 => Some(&mp3::Mp3),
        Codec::Mpeg4 => Some(&mpeg4::Mpeg4),
        Codec::Mpeg2 => Some(&mpeg2::Mpeg2),
        Codec::Opus => Some(&opus::Opus),
        Codec::Pgs => Some(&pgs::Pgs),
        Codec::Srt => Some(&srt::Srt),
        Codec::VobSub => Some(&vobsub::VobSub),
        Codec::DvbSub => Some(&dvbsub::DvbSub),
        Codec::WebVtt => Some(&webvtt::WebVtt),
        _ => None,
    }
}
