//! The codecs mkvstub knows about: their names, track kinds and Matroska
//! codec IDs.
//!
//! Some codecs are *recognised but unsupported*: they parse, so specs and
//! `mkv2toml` output can name them, but building a file with one fails
//! because mkvstub can't synthesise a frame for it.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

/// The kind of track a codec belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    /// A video track.
    Video,
    /// An audio track.
    Audio,
    /// A subtitle track.
    Subtitle,
}

impl TrackKind {
    /// The lower-case name used in specs and error messages.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Subtitle => "subtitle",
        }
    }
}

impl fmt::Display for TrackKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The `CodecID` of video stored as Video for Windows does it: a
/// `BITMAPINFOHEADER` as the `CodecPrivate`, naming the codec by FourCC.
pub const VFW_CODEC_ID: &str = "V_MS/VFW/FOURCC";

/// The FourCCs of MPEG-4 Part 2 encoders, which mkvstub can store as Video
/// for Windows does.
pub const MPEG4_FOURCCS: [&str; 5] = ["XVID", "DIVX", "DX50", "FMP4", "MP4V"];

/// Every codec mkvstub recognises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    /// AV1.
    Av1,
    /// H.264 / AVC.
    Avc,
    /// H.265 / HEVC.
    Hevc,
    /// MPEG-4 Part 2 (ASP).
    Mpeg4,
    /// MPEG-2 video.
    Mpeg2,
    /// VP9 (unsupported).
    Vp9,
    /// AAC.
    Aac,
    /// Dolby Digital (AC-3).
    Ac3,
    /// Dolby Digital Plus (E-AC-3).
    Ddp,
    /// DTS (unsupported).
    Dts,
    /// DTS:X, an alias of DTS (unsupported).
    DtsX,
    /// FLAC.
    Flac,
    /// MPEG-1/2 Audio Layer III.
    Mp3,
    /// MPEG-1 Audio Layer II.
    Mp2,
    /// Opus.
    Opus,
    /// Dolby TrueHD (unsupported).
    TrueHd,
    /// Dolby Atmos, an alias of TrueHD (unsupported).
    Atmos,
    /// Blu-ray PGS bitmap subtitles.
    Pgs,
    /// SubRip text subtitles.
    Srt,
    /// Advanced SubStation Alpha subtitles.
    Ass,
    /// SubStation Alpha subtitles, the predecessor of ASS.
    Ssa,
    /// DVD VobSub bitmap subtitles.
    VobSub,
    /// DVB bitmap subtitles.
    DvbSub,
    /// WebVTT text subtitles.
    WebVtt,
}

/// A codec name that matches no known codec.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("unknown codec {name:?} (expected one of: {})", Codec::names())]
pub struct UnknownCodec {
    /// The name as given.
    pub name: String,
}

impl Codec {
    /// Every codec, in a stable order.
    pub const ALL: [Self; 24] = [
        Self::Av1,
        Self::Avc,
        Self::Hevc,
        Self::Mpeg4,
        Self::Mpeg2,
        Self::Vp9,
        Self::Aac,
        Self::Ac3,
        Self::Ddp,
        Self::Dts,
        Self::DtsX,
        Self::Flac,
        Self::Mp3,
        Self::Mp2,
        Self::Opus,
        Self::TrueHd,
        Self::Atmos,
        Self::Pgs,
        Self::Srt,
        Self::Ass,
        Self::Ssa,
        Self::VobSub,
        Self::DvbSub,
        Self::WebVtt,
    ];

    /// The canonical spec name, as written by `mkv2toml`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Av1 => "av1",
            Self::Avc => "avc",
            Self::Hevc => "hevc",
            Self::Mpeg4 => "mpeg4",
            Self::Mpeg2 => "mpeg2",
            Self::Vp9 => "vp9",
            Self::Aac => "aac",
            Self::Ac3 => "ac3",
            Self::Ddp => "ddp",
            Self::Dts => "dts",
            Self::DtsX => "dtsx",
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
            Self::Mp2 => "mp2",
            Self::Opus => "opus",
            Self::TrueHd => "truehd",
            Self::Atmos => "atmos",
            Self::Pgs => "pgs",
            Self::Srt => "srt",
            Self::Ass => "ass",
            Self::Ssa => "ssa",
            Self::VobSub => "vobsub",
            Self::DvbSub => "dvbsub",
            Self::WebVtt => "webvtt",
        }
    }

    /// Other accepted spellings, besides the canonical name.
    pub(crate) const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Avc => &["h264", "h.264"],
            Self::Hevc => &["h265", "h.265"],
            Self::Mpeg4 => &["mpeg-4"],
            Self::Mpeg2 => &["mpeg-2", "mpeg2video"],
            Self::Ddp => &["eac3", "e-ac3", "e-ac-3"],
            Self::DtsX => &["dts:x"],
            Self::Srt => &["subrip"],
            Self::WebVtt => &["vtt"],
            Self::DvbSub => &["dvb", "dvb_subtitle"],
            _ => &[],
        }
    }

    /// The kind of track this codec belongs to.
    pub const fn kind(self) -> TrackKind {
        match self {
            Self::Av1
            | Self::Avc
            | Self::Hevc
            | Self::Mpeg4
            | Self::Mpeg2
            | Self::Vp9 => TrackKind::Video,
            Self::Aac
            | Self::Ac3
            | Self::Ddp
            | Self::Dts
            | Self::DtsX
            | Self::Flac
            | Self::Mp3
            | Self::Mp2
            | Self::Opus
            | Self::TrueHd
            | Self::Atmos => TrackKind::Audio,
            Self::Pgs
            | Self::Srt
            | Self::Ass
            | Self::Ssa
            | Self::VobSub
            | Self::DvbSub
            | Self::WebVtt => TrackKind::Subtitle,
        }
    }

    /// The Matroska `CodecID` written for this codec.
    ///
    /// Aliases share their base codec's ID, so DTS:X and Atmos can't be told
    /// apart from DTS and TrueHD in a file.
    pub const fn codec_id(self) -> &'static str {
        match self {
            Self::Av1 => "V_AV1",
            Self::Avc => "V_MPEG4/ISO/AVC",
            Self::Hevc => "V_MPEGH/ISO/HEVC",
            Self::Mpeg4 => "V_MPEG4/ISO/ASP",
            Self::Mpeg2 => "V_MPEG2",
            Self::Vp9 => "V_VP9",
            Self::Aac => "A_AAC",
            Self::Ac3 => "A_AC3",
            Self::Ddp => "A_EAC3",
            Self::Dts | Self::DtsX => "A_DTS",
            Self::Flac => "A_FLAC",
            Self::Mp3 => "A_MPEG/L3",
            Self::Mp2 => "A_MPEG/L2",
            Self::Opus => "A_OPUS",
            Self::TrueHd | Self::Atmos => "A_TRUEHD",
            Self::Pgs => "S_HDMV/PGS",
            Self::Srt => "S_TEXT/UTF8",
            Self::Ass => "S_TEXT/ASS",
            Self::Ssa => "S_TEXT/SSA",
            Self::VobSub => "S_VOBSUB",
            Self::DvbSub => "S_DVBSUB",
            Self::WebVtt => "S_TEXT/WEBVTT",
        }
    }

    /// The codec for a Matroska `CodecID` read from a file, if recognised.
    ///
    /// This accepts the common variant IDs other muxers write (e.g.
    /// `A_AAC/MPEG4/LC`), and always returns a base codec, never an alias.
    pub fn from_codec_id(id: &str) -> Option<Self> {
        let codec = match id {
            "V_AV1" => Self::Av1,
            "V_MPEG4/ISO/AVC" => Self::Avc,
            "V_MPEGH/ISO/HEVC" => Self::Hevc,
            "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/AP" => {
                Self::Mpeg4
            },
            "V_MPEG2" => Self::Mpeg2,
            "V_VP9" => Self::Vp9,
            "A_AC3" => Self::Ac3,
            "A_EAC3" => Self::Ddp,
            "A_FLAC" => Self::Flac,
            "A_MPEG/L3" => Self::Mp3,
            "A_MPEG/L2" => Self::Mp2,
            "A_OPUS" => Self::Opus,
            "A_TRUEHD" => Self::TrueHd,
            "S_HDMV/PGS" => Self::Pgs,
            "S_TEXT/UTF8" => Self::Srt,
            "S_TEXT/ASS" => Self::Ass,
            "S_TEXT/SSA" => Self::Ssa,
            "S_VOBSUB" => Self::VobSub,
            "S_DVBSUB" => Self::DvbSub,
            "S_TEXT/WEBVTT" | "D_WEBVTT/SUBTITLES" => Self::WebVtt,
            _ if id == "A_AAC" || id.starts_with("A_AAC/") => Self::Aac,
            _ if id == "A_DTS" || id.starts_with("A_DTS/") => Self::Dts,
            _ => return None,
        };
        Some(codec)
    }

    /// Whether mkvstub can build a file with this codec.
    ///
    /// Unsupported codecs need a frame mkvstub can't synthesise: VP9 and
    /// TrueHD rely on arithmetic coding, and DTS on intricate side
    /// information.
    pub const fn is_supported(self) -> bool {
        !matches!(
            self,
            Self::Vp9 | Self::Dts | Self::DtsX | Self::TrueHd | Self::Atmos
        )
    }

    /// All canonical names, comma-separated, for error messages.
    fn names() -> String {
        Self::ALL.map(Self::name).join(", ")
    }
}

impl FromStr for Codec {
    type Err = UnknownCodec;

    /// Parses a codec name case-insensitively, accepting aliases.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let wanted = s.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|codec| {
                codec.name() == wanted || codec.aliases().contains(&&*wanted)
            })
            .ok_or_else(|| UnknownCodec { name: s.to_owned() })
    }
}

impl fmt::Display for Codec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Serialize for Codec {
    fn serialize<S: Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> Deserialize<'de> for Codec {
    fn deserialize<D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_names_round_trip() {
        for codec in Codec::ALL {
            assert_eq!(codec.name().parse(), Ok(codec));
            assert_eq!(codec.to_string(), codec.name());
        }
    }

    #[test]
    fn parsing_ignores_case_and_whitespace() {
        assert_eq!("ASS".parse(), Ok(Codec::Ass));
        assert_eq!(" Hevc ".parse(), Ok(Codec::Hevc));
        assert_eq!("DTS:X".parse(), Ok(Codec::DtsX));
    }

    #[test]
    fn aliases_parse_to_their_codec() {
        assert_eq!("h264".parse(), Ok(Codec::Avc));
        assert_eq!("E-AC3".parse(), Ok(Codec::Ddp));
        assert_eq!("subrip".parse(), Ok(Codec::Srt));
    }

    #[test]
    fn unknown_names_list_the_valid_ones() {
        let err = "vorbis".parse::<Codec>().unwrap_err();
        assert_eq!(err.name, "vorbis");
        let message = err.to_string();
        assert!(message.starts_with("unknown codec \"vorbis\""), "{message}");
        assert!(message.contains("hevc, mpeg4"), "{message}");
    }

    #[test]
    fn names_and_aliases_are_unambiguous() {
        let mut seen = std::collections::HashSet::new();
        for codec in Codec::ALL {
            for name in [codec.name()].iter().chain(codec.aliases()) {
                assert!(seen.insert(*name), "{name} is used twice");
            }
        }
    }

    #[test]
    fn codec_ids_read_back_as_the_base_codec() {
        for codec in Codec::ALL {
            let base = match codec {
                Codec::DtsX => Codec::Dts,
                Codec::Atmos => Codec::TrueHd,
                other => other,
            };
            assert_eq!(Codec::from_codec_id(codec.codec_id()), Some(base));
        }
    }

    #[test]
    fn variant_codec_ids_are_recognised() {
        assert_eq!(Codec::from_codec_id("A_AAC/MPEG4/LC"), Some(Codec::Aac));
        assert_eq!(Codec::from_codec_id("A_DTS/LOSSLESS"), Some(Codec::Dts));
        assert_eq!(
            Codec::from_codec_id("D_WEBVTT/SUBTITLES"),
            Some(Codec::WebVtt)
        );
        assert_eq!(Codec::from_codec_id("A_VORBIS"), None);
    }

    #[test]
    fn unsupported_codecs() {
        let unsupported: Vec<_> = Codec::ALL
            .into_iter()
            .filter(|codec| !codec.is_supported())
            .collect();
        assert_eq!(unsupported, [
            Codec::Vp9,
            Codec::Dts,
            Codec::DtsX,
            Codec::TrueHd,
            Codec::Atmos
        ]);
    }

    #[test]
    fn kinds() {
        assert_eq!(Codec::Hevc.kind(), TrackKind::Video);
        assert_eq!(Codec::Atmos.kind(), TrackKind::Audio);
        assert_eq!(Codec::WebVtt.kind(), TrackKind::Subtitle);
    }
}
