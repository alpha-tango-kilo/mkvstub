//! Resolution: applying defaults to a [`Spec`] and validating it, giving
//! the fully specified [`File`] the writer works from.
//!
//! Codec-specific parameters (profile and level) are validated by each
//! codec as it's implemented.

use std::{fmt, str::FromStr};

use thiserror::Error;

use crate::{
    codec::{Codec, TrackKind},
    codecs, defaults,
    lang::{Language, LanguageError},
    params::{CodecParams, HevcLevel, HevcProfile, UnknownParam},
    spec::{
        self, ChannelLayout, ColourSpace, ColourTransfer, DvProfile, FrameRate,
        HevcTier, Spec,
    },
    tags::{self, Tag, TagError},
};

/// A fully specified file, ready to write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// The segment title.
    pub title: Option<String>,
    /// File-level tags.
    pub tags: Vec<Tag>,
    /// Tracks in track-number order.
    pub tracks: Vec<Track>,
    /// Attached files.
    pub attachments: Vec<Attachment>,
    /// The video frame rate, shared by every video track. Every track lasts
    /// two frames at this rate.
    pub frame_rate: FrameRate,
}

/// A fully specified track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    /// The Matroska track number, starting at 1.
    pub number: u64,
    /// The codec.
    pub codec: Codec,
    /// The track name.
    pub name: Option<String>,
    /// The track language.
    pub lang: Language,
    /// Whether the track is flagged default.
    pub default: bool,
    /// Whether the track is flagged forced.
    pub forced: bool,
    /// Track-level tags.
    pub tags: Vec<Tag>,
    /// Settings that depend on the kind of track.
    pub params: Params,
    /// The codec's parameters, such as profile and level.
    pub codec_params: CodecParams,
}

/// Settings that depend on the kind of track.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Params {
    /// A video track's settings.
    Video(Video),
    /// An audio track's settings.
    Audio(Audio),
    /// Subtitle tracks have no extra settings.
    Subtitle,
}

/// A video track's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Video {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The colour space.
    pub colour_space: ColourSpace,
    /// The colour transfer characteristics, if given.
    pub colour_transfer: Option<ColourTransfer>,
    /// The Dolby Vision profile, if any.
    pub dv_profile: Option<DvProfile>,
    /// Whether every frame carries HDR10+ dynamic metadata.
    pub hdr10_plus: bool,
    /// The FourCC to store the track as Video for Windows does, if any.
    pub fourcc: Option<[u8; 4]>,
    /// The frame rate.
    pub frame_rate: FrameRate,
}

/// An audio track's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audio {
    /// The channel layout; its channel count is the track's.
    pub layout: ChannelLayout,
    /// The sample rate in Hz.
    pub sample_rate: u32,
}

impl Default for Video {
    fn default() -> Self {
        Self {
            width: defaults::WIDTH,
            height: defaults::HEIGHT,
            colour_space: ColourSpace::default(),
            colour_transfer: None,
            dv_profile: None,
            hdr10_plus: false,
            fourcc: None,
            frame_rate: FrameRate::default(),
        }
    }
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            layout: defaults::CHANNEL_LAYOUT,
            sample_rate: defaults::SAMPLE_RATE,
        }
    }
}

/// An attached file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    /// The Matroska file UID, starting at 1.
    pub uid: u64,
    /// The file name.
    pub name: String,
    /// The media type.
    pub content_type: String,
}

/// Which track an error is about, e.g. "audio track 2".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackRef {
    /// The kind of track, from the spec array it's in.
    pub kind: TrackKind,
    /// The track's position in that array, starting at 1.
    pub index: usize,
}

impl fmt::Display for TrackRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} track {}", self.kind, self.index)
    }
}

/// A spec that can't be resolved.
#[derive(Debug, Error)]
pub enum ResolveError {
    /// A file without a video track.
    #[error("a file needs at least one video track")]
    NoVideo,
    /// The track order has a different number of tracks of a kind than
    /// the spec.
    #[error(
        "the track order has {listed} {kind} tracks, but there are {tracks}"
    )]
    TrackOrder {
        /// The kind of track.
        kind: TrackKind,
        /// How many the track order has.
        listed: usize,
        /// How many there are.
        tracks: usize,
    },
    /// A codec in the wrong kind of track, e.g. Opus as video.
    #[error("{track}: {codec} is not a {} codec", track.kind)]
    WrongKind {
        /// The track.
        track: TrackRef,
        /// The codec given.
        codec: Codec,
    },
    /// A codec mkvstub recognises but can't build.
    #[error("{track}: {codec} is not supported")]
    Unsupported {
        /// The track.
        track: TrackRef,
        /// The codec given.
        codec: Codec,
    },
    /// An invalid track language.
    #[error("{track}: invalid language")]
    Language {
        /// The track.
        track: TrackRef,
        /// Why the language is invalid.
        source: LanguageError,
    },
    /// Invalid file-level tags.
    #[error("invalid file tags")]
    FileTags {
        /// Why the tags are invalid.
        source: TagError,
    },
    /// Invalid track-level tags.
    #[error("{track}: invalid tags")]
    TrackTags {
        /// The track.
        track: TrackRef,
        /// Why the tags are invalid.
        source: TagError,
    },
    /// A zero width or height.
    #[error("{track}: width and height must be non-zero")]
    ZeroSize {
        /// The track.
        track: TrackRef,
    },
    /// A video track whose frame rate differs from the first video track's.
    /// Every track lasts two video frames, so all video must share a rate.
    #[error(
        "{track}: frame rate {frame_rate} differs from video track 1's \
         {first}; every video track must have the same frame rate"
    )]
    FrameRate {
        /// The track.
        track: TrackRef,
        /// Its frame rate.
        frame_rate: FrameRate,
        /// The first video track's frame rate.
        first: FrameRate,
    },
    /// An odd width or height for a codec that can't express one.
    #[error("{track}: {codec} needs an even width and height")]
    OddSize {
        /// The track.
        track: TrackRef,
        /// The track's codec.
        codec: Codec,
    },
    /// A profile or level that isn't valid for the codec.
    #[error("{track}: invalid codec parameter")]
    Param {
        /// The track.
        track: TrackRef,
        /// Which parameter is invalid.
        source: UnknownParam,
    },
    /// HEVC high tier at a level that has none.
    #[error(
        "{track}: HEVC level {level} has no high tier (it starts at level 4)"
    )]
    HighTier {
        /// The track.
        track: TrackRef,
        /// The level given.
        level: HevcLevel,
    },
    /// A profile or level for a codec that has none.
    #[error("{track}: {codec} has no profile or level")]
    NoParams {
        /// The track.
        track: TrackRef,
        /// The track's codec.
        codec: Codec,
    },
    /// A frame rate the codec can't express.
    #[error("{track}: {codec} can't carry a frame rate of {frame_rate}")]
    CodecFrameRate {
        /// The track.
        track: TrackRef,
        /// The codec.
        codec: Codec,
        /// The frame rate.
        frame_rate: FrameRate,
    },
    /// A picture larger than the codec can describe.
    #[error("{track}: {codec} pictures are at most {max} pixels each way")]
    CodecSize {
        /// The track.
        track: TrackRef,
        /// The codec.
        codec: Codec,
        /// The largest width or height.
        max: u32,
    },
    /// A FourCC on a codec other than MPEG-4 Part 2.
    #[error("{track}: only MPEG-4 Part 2 is stored with a FourCC, not {codec}")]
    FourccCodec {
        /// The track.
        track: TrackRef,
        /// The codec given.
        codec: Codec,
    },
    /// A FourCC that isn't an MPEG-4 Part 2 encoder's.
    #[error(
        "{track}: FourCC {fourcc:?} isn't MPEG-4 Part 2's (expected one of: {})",
        crate::codec::MPEG4_FOURCCS.join(", ")
    )]
    Fourcc {
        /// The track.
        track: TrackRef,
        /// The FourCC given.
        fourcc: String,
    },
    /// HDR10+ metadata on a codec other than HEVC or AV1.
    #[error(
        "{track}: HDR10+ metadata is only written for HEVC and AV1, not \
         {codec}"
    )]
    Hdr10Plus {
        /// The track.
        track: TrackRef,
        /// The codec given.
        codec: Codec,
    },
    /// A tier on a codec other than HEVC.
    #[error("{track}: only HEVC has a tier")]
    Tier {
        /// The track.
        track: TrackRef,
    },
    /// A Dolby Vision profile for another codec.
    #[error(
        "{track}: Dolby Vision profile {profile} is for {}, not {codec}",
        profile.codec()
    )]
    DolbyVision {
        /// The track.
        track: TrackRef,
        /// The profile given.
        profile: DvProfile,
        /// The track's codec.
        codec: Codec,
    },
    /// An 8-bit codec profile for a Dolby Vision profile with a 10-bit base
    /// layer.
    #[error(
        "{track}: Dolby Vision profile {dv_profile} needs a 10-bit base \
         layer, not {codec} {profile}"
    )]
    DolbyVisionBitDepth {
        /// The track.
        track: TrackRef,
        /// The Dolby Vision profile.
        dv_profile: DvProfile,
        /// The track's codec.
        codec: Codec,
        /// The codec profile given.
        profile: String,
    },
    /// A channel layout the codec can't carry.
    #[error("{track}: {codec} can't carry channel layout {}", layout.name())]
    Layout {
        /// The track.
        track: TrackRef,
        /// The track's codec.
        codec: Codec,
        /// The layout given.
        layout: ChannelLayout,
    },
}

/// Applies defaults to a spec and validates it.
pub fn resolve(spec: &Spec) -> Result<File, ResolveError> {
    // Every track lasts two video frames, and mpv and VLC only play, and
    // decode subtitles, alongside video.
    if spec.video.is_empty() {
        return Err(ResolveError::NoVideo);
    }
    resolve_parts(spec)
}

/// Validates a spec that may not be complete yet: everything [`resolve`]
/// checks except that there's a video track. Builders use this as tracks
/// are added one at a time.
pub fn check(spec: &Spec) -> Result<(), ResolveError> {
    resolve_parts(spec).map(drop)
}

/// Applies defaults and validates everything but the video requirement.
/// Without video, the default frame rate stands in.
fn resolve_parts(spec: &Spec) -> Result<File, ResolveError> {
    let tags = tags::resolve(&spec.tags)
        .map_err(|source| ResolveError::FileTags { source })?;
    let order = track_order(spec)?;
    let mut tracks = Vec::with_capacity(order.len());
    let mut video = spec.video.iter().enumerate();
    let mut audio = spec.audio.iter().enumerate();
    let mut subtitle = spec.subtitle.iter().enumerate();
    for (number, kind) in (1..).zip(order) {
        // `track_order` checked there are as many of each kind as it says.
        let track = match kind {
            TrackKind::Video => {
                let (i, video) = video.next().expect("counted");
                resolve_video_track(i, video, number)?
            },
            TrackKind::Audio => {
                let (i, audio) = audio.next().expect("counted");
                resolve_audio_track(i, audio, number)?
            },
            TrackKind::Subtitle => {
                let (i, subtitle) = subtitle.next().expect("counted");
                resolve_subtitle_track(i, subtitle, number)?
            },
        };
        tracks.push(track);
    }

    let attachments = spec
        .attachment
        .iter()
        .zip(1..)
        .map(|(attachment, uid)| Attachment {
            uid,
            name: attachment.name.clone(),
            content_type: attachment.content_type.clone(),
        })
        .collect();

    let frame_rate = spec
        .video
        .first()
        .map_or_else(FrameRate::default, frame_rate);
    if let Some((i, video)) = spec
        .video
        .iter()
        .enumerate()
        .find(|(_, video)| self::frame_rate(video) != frame_rate)
    {
        return Err(ResolveError::FrameRate {
            track: TrackRef {
                kind: TrackKind::Video,
                index: i + 1,
            },
            frame_rate: self::frame_rate(video),
            first: frame_rate,
        });
    }

    Ok(File {
        title: spec.name.clone(),
        tags,
        tracks,
        attachments,
        frame_rate,
    })
}

/// The kind of each track in track-number order, checked against the
/// tracks the spec has.
fn track_order(spec: &Spec) -> Result<Vec<TrackKind>, ResolveError> {
    if spec.track_order.is_empty() {
        return Ok(spec.default_track_order());
    }
    for (kind, tracks) in [
        (TrackKind::Video, spec.video.len()),
        (TrackKind::Audio, spec.audio.len()),
        (TrackKind::Subtitle, spec.subtitle.len()),
    ] {
        let listed = spec.track_order.iter().filter(|&&k| k == kind).count();
        if listed != tracks {
            return Err(ResolveError::TrackOrder {
                kind,
                listed,
                tracks,
            });
        }
    }
    Ok(spec.track_order.clone())
}

/// The `i`th video track, from 0, numbered `number`.
fn resolve_video_track(
    i: usize,
    video: &spec::Video,
    number: u64,
) -> Result<Track, ResolveError> {
    let track = TrackRef {
        kind: TrackKind::Video,
        index: i + 1,
    };
    let common = Common {
        codec: video.codec,
        name: &video.name,
        lang: video.lang.as_deref().unwrap_or(defaults::LANGUAGE),
        // Only the first video track is default unless the spec says
        // otherwise.
        default: video.default.unwrap_or(i == 0),
        forced: video.forced.unwrap_or_default(),
        tags: &video.tags,
    };
    let (settings, codec_params) = resolve_video(track, video)?;
    common.resolve(track, number, Params::Video(settings), codec_params)
}

/// The `i`th audio track, from 0, numbered `number`.
fn resolve_audio_track(
    i: usize,
    audio: &spec::Audio,
    number: u64,
) -> Result<Track, ResolveError> {
    let track = TrackRef {
        kind: TrackKind::Audio,
        index: i + 1,
    };
    let common = Common {
        codec: audio.codec,
        name: &audio.name,
        lang: audio.lang.as_deref().unwrap_or(defaults::LANGUAGE),
        default: audio.default.unwrap_or_default(),
        forced: audio.forced.unwrap_or_default(),
        tags: &audio.tags,
    };
    let params = Params::Audio(resolve_audio(track, audio)?);
    common.resolve(track, number, params, CodecParams::None)
}

/// The `i`th subtitle track, from 0, numbered `number`.
fn resolve_subtitle_track(
    i: usize,
    subtitle: &spec::Subtitle,
    number: u64,
) -> Result<Track, ResolveError> {
    let track = TrackRef {
        kind: TrackKind::Subtitle,
        index: i + 1,
    };
    let common = Common {
        codec: subtitle.codec,
        name: &subtitle.name,
        lang: subtitle.lang.as_deref().unwrap_or(defaults::LANGUAGE),
        default: subtitle.default.unwrap_or_default(),
        forced: subtitle.forced.unwrap_or_default(),
        tags: &subtitle.tags,
    };
    common.resolve(track, number, Params::Subtitle, CodecParams::None)
}

/// A video track's frame rate, or the default.
fn frame_rate(video: &spec::Video) -> FrameRate {
    video.frame_rate.unwrap_or_default()
}

/// The fields every kind of track shares, borrowed from the spec.
struct Common<'a> {
    codec: Codec,
    name: &'a Option<String>,
    lang: &'a str,
    default: bool,
    forced: bool,
    tags: &'a spec::Tags,
}

impl Common<'_> {
    fn resolve(
        self,
        track: TrackRef,
        number: u64,
        params: Params,
        codec_params: CodecParams,
    ) -> Result<Track, ResolveError> {
        let codec = self.codec;
        if codec.kind() != track.kind {
            return Err(ResolveError::WrongKind { track, codec });
        }
        if !codec.is_supported() {
            return Err(ResolveError::Unsupported { track, codec });
        }
        let lang = self
            .lang
            .parse()
            .map_err(|source| ResolveError::Language { track, source })?;
        let tags = tags::resolve(self.tags)
            .map_err(|source| ResolveError::TrackTags { track, source })?;
        Ok(Track {
            number,
            codec,
            name: self.name.clone(),
            lang,
            default: self.default,
            forced: self.forced,
            tags,
            params,
            codec_params,
        })
    }
}

fn resolve_video(
    track: TrackRef,
    video: &spec::Video,
) -> Result<(Video, CodecParams), ResolveError> {
    let width = video.width.unwrap_or(defaults::WIDTH);
    let height = video.height.unwrap_or(defaults::HEIGHT);
    if width == 0 || height == 0 {
        return Err(ResolveError::ZeroSize { track });
    }
    if video.tier.is_some() && video.codec != Codec::Hevc {
        return Err(ResolveError::Tier { track });
    }
    if video.codec == Codec::Mpeg2 {
        let max = crate::codecs::MPEG2_MAX_SIZE;
        if width > max || height > max {
            return Err(ResolveError::CodecSize {
                track,
                codec: video.codec,
                max,
            });
        }
        if crate::codecs::mpeg2_frame_rate(frame_rate(video)).is_none() {
            return Err(ResolveError::CodecFrameRate {
                track,
                codec: video.codec,
                frame_rate: frame_rate(video),
            });
        }
    }
    let fourcc = match &video.fourcc {
        None => None,
        Some(_) if video.codec != Codec::Mpeg4 => {
            return Err(ResolveError::FourccCodec {
                track,
                codec: video.codec,
            });
        },
        Some(fourcc) => Some(
            crate::codec::MPEG4_FOURCCS
                .contains(&fourcc.as_str())
                .then(|| <[u8; 4]>::try_from(fourcc.as_bytes()).ok())
                .flatten()
                .ok_or_else(|| ResolveError::Fourcc {
                    track,
                    fourcc: fourcc.clone(),
                })?,
        ),
    };
    let hdr10_plus = video.hdr10_plus;
    if hdr10_plus && !matches!(video.codec, Codec::Hevc | Codec::Av1) {
        return Err(ResolveError::Hdr10Plus {
            track,
            codec: video.codec,
        });
    }
    if let Some(profile) = video.dv_profile {
        if profile.codec() != video.codec {
            return Err(ResolveError::DolbyVision {
                track,
                profile,
                codec: video.codec,
            });
        }
    }
    // AVC and HEVC crop a picture to its size in 2-pixel units for 4:2:0
    // video.
    if matches!(video.codec, Codec::Avc | Codec::Hevc)
        && (width % 2 != 0 || height % 2 != 0)
    {
        return Err(ResolveError::OddSize {
            track,
            codec: video.codec,
        });
    }
    let codec_params = match video.codec {
        Codec::Avc => CodecParams::Avc {
            profile: parse_param(track, video.profile.as_deref())?,
            level: parse_param(track, video.level.as_deref())?,
        },
        Codec::Hevc => {
            let level: HevcLevel = parse_param(track, video.level.as_deref())?;
            // Dolby Vision's HEVC profiles have 10-bit base layers.
            let profile = match video.dv_profile {
                Some(dv_profile) if dv_profile.is_10_bit() => {
                    match parse_param(track, video.profile.as_deref())? {
                        HevcProfile::Main if video.profile.is_none() => {
                            HevcProfile::Main10
                        },
                        HevcProfile::Main => {
                            return Err(ResolveError::DolbyVisionBitDepth {
                                track,
                                dv_profile,
                                codec: video.codec,
                                profile: HevcProfile::Main.to_string(),
                            });
                        },
                        profile => profile,
                    }
                },
                _ => parse_param(track, video.profile.as_deref())?,
            };
            let tier = video.tier.unwrap_or_default();
            if tier == HevcTier::High && !level.has_high_tier() {
                return Err(ResolveError::HighTier { track, level });
            }
            CodecParams::Hevc {
                profile,
                tier,
                level,
            }
        },
        Codec::Mpeg4 | Codec::Mpeg2
            if video.profile.is_some() || video.level.is_some() =>
        {
            return Err(ResolveError::NoParams {
                track,
                codec: video.codec,
            });
        },
        Codec::Av1 => CodecParams::Av1 {
            profile: parse_param(track, video.profile.as_deref())?,
            level: parse_param(track, video.level.as_deref())?,
        },
        // MPEG-4 has none; unsupported and non-video codecs are rejected
        // once the track's common fields are resolved.
        _ => CodecParams::None,
    };
    let settings = Video {
        width,
        height,
        colour_space: video.colour_space.unwrap_or_default(),
        colour_transfer: video.colour_transfer,
        dv_profile: video.dv_profile,
        hdr10_plus,
        fourcc,
        frame_rate: frame_rate(video),
    };
    Ok((settings, codec_params))
}

/// Parses a codec parameter, or takes its default when it isn't given.
fn parse_param<T>(
    track: TrackRef,
    value: Option<&str>,
) -> Result<T, ResolveError>
where
    T: FromStr<Err = UnknownParam> + Default,
{
    value
        .map(str::parse)
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(|source| ResolveError::Param { track, source })
}

fn resolve_audio(
    track: TrackRef,
    audio: &spec::Audio,
) -> Result<Audio, ResolveError> {
    let supported = codecs::implementation(audio.codec)
        .map_or(&ChannelLayout::ALL[..], |codec| codec.channel_layouts());
    let layout = audio.channel_layout.unwrap_or(defaults::CHANNEL_LAYOUT);
    if !supported.contains(&layout) {
        return Err(ResolveError::Layout {
            track,
            codec: audio.codec,
            layout,
        });
    }
    Ok(Audio {
        layout,
        sample_rate: defaults::SAMPLE_RATE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{AvcLevel, AvcProfile, HevcProfile};

    fn resolved(toml: &str) -> File {
        resolve(&Spec::from_toml(toml).unwrap()).unwrap()
    }

    fn error(toml: &str) -> ResolveError {
        resolve(&Spec::from_toml(toml).unwrap()).unwrap_err()
    }

    #[test]
    fn a_video_track_is_required() {
        let spec = Spec::from_toml("[[subtitle]]\ncodec = \"srt\"").unwrap();
        let err = resolve(&spec).unwrap_err();
        assert_eq!(err.to_string(), "a file needs at least one video track");
        // `check` validates the rest of an incomplete spec.
        check(&spec).unwrap();
        let spec =
            Spec::from_toml("[[subtitle]]\ncodec = \"srt\"\nlang = \"qqq\"")
                .unwrap();
        assert!(matches!(check(&spec), Err(ResolveError::Language { .. })));
    }

    #[test]
    fn spec_example_with_defaults() {
        let file = resolved(
            r#"
            name = "Test file"
            [[video]]
            name = "foo"
            codec = "hevc"
            [[audio]]
            name = "bar"
            lang = "ja"
            codec = "opus"
            [[subtitle]]
            name = "Dialogue"
            lang = "enm"
            codec = "ASS"
            [[attachment]]
            name = "MyFont.ttf"
            content_type = "font/ttf"
            "#,
        );
        assert_eq!(file.title.as_deref(), Some("Test file"));
        let [video, audio, subtitle] = &file.tracks[..] else {
            panic!("expected three tracks");
        };
        assert_eq!((video.number, audio.number, subtitle.number), (1, 2, 3));
        assert!(video.default && !audio.default && !subtitle.default);
        assert_eq!(video.lang, Language::UNDETERMINED);
        assert_eq!(audio.lang, "jpn".parse().unwrap());
        assert_eq!(video.params, Params::Video(Video::default()));
        assert_eq!(audio.params, Params::Audio(Audio::default()));
        assert_eq!(file.attachments[0].uid, 1);
    }

    #[test]
    fn default_settings() {
        let video = Video::default();
        assert_eq!((video.width, video.height), (1920, 1080));
        assert_eq!(video.colour_space, ColourSpace::Yuv);
        assert_eq!(Audio::default(), Audio {
            layout: ChannelLayout::Stereo,
            sample_rate: 48_000,
        });
    }

    #[test]
    fn only_the_first_video_track_is_default() {
        let file = resolved(
            r#"
            [[video]]
            codec = "avc"
            [[video]]
            codec = "avc"
            [[audio]]
            codec = "aac"
            default = true
            "#,
        );
        let defaults: Vec<_> = file.tracks.iter().map(|t| t.default).collect();
        assert_eq!(defaults, [true, false, true]);
    }

    #[test]
    fn layouts_default_to_stereo() {
        let layout = |toml: &str| match &resolved(toml).tracks[1].params {
            Params::Audio(audio) => audio.layout,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            layout("[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \"ac3\""),
            ChannelLayout::Stereo
        );
        assert_eq!(
            layout(
                "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \
                 \"ac3\"\nchannel_layout = \"3.0\""
            ),
            ChannelLayout::Surround
        );
    }

    #[test]
    fn channel_counts_arent_spec_fields() {
        let err = Spec::from_toml(
            "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \"ac3\"\nchannels \
             = 6",
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("unknown field `channels`"),
            "{err}"
        );
    }

    #[test]
    fn layouts_must_suit_the_codec() {
        let err = error(
            "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \
             \"opus\"\nchannel_layout = \"2.1\"",
        );
        assert_eq!(
            err.to_string(),
            "audio track 1: opus can't carry channel layout 2.1"
        );
    }

    #[test]
    fn codec_must_match_the_track_kind() {
        let err = error("[[video]]\ncodec = \"opus\"");
        assert_eq!(err.to_string(), "video track 1: opus is not a video codec");
    }

    #[test]
    fn unsupported_codecs_are_errors() {
        for (kind, codec) in [
            ("video", "vp9"),
            ("audio", "dts"),
            ("audio", "dtsx"),
            ("audio", "truehd"),
            ("audio", "atmos"),
        ] {
            // Audio needs a video track alongside it.
            let video = if kind == "audio" {
                "[[video]]\ncodec = \"avc\"\n"
            } else {
                ""
            };
            let err = error(&format!("{video}[[{kind}]]\ncodec = \"{codec}\""));
            assert_eq!(
                err.to_string(),
                format!("{kind} track 1: {codec} is not supported")
            );
        }
    }

    #[test]
    fn invalid_languages_name_the_track() {
        let err = error(
            "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \
             \"aac\"\n[[audio]]\ncodec = \"aac\"\nlang = \"qqq\"",
        );
        assert_eq!(err.to_string(), "audio track 2: invalid language");
    }

    #[test]
    fn tag_errors_say_where_they_are() {
        let err =
            error("tags = { \"X-jp\" = \"y\" }\n[[video]]\ncodec = \"avc\"\n");
        assert!(matches!(err, ResolveError::FileTags { .. }), "{err}");
        let err = error(
            "[[video]]\ncodec = \"avc\"\n[[subtitle]]\ncodec = \"srt\"\ntags \
             = { \"-X\" = \"y\" }",
        );
        assert_eq!(err.to_string(), "subtitle track 1: invalid tags");
    }

    #[test]
    fn zero_sizes_are_errors() {
        let err = error("[[video]]\ncodec = \"avc\"\nwidth = 0");
        assert!(matches!(err, ResolveError::ZeroSize { .. }), "{err}");
    }

    #[test]
    fn avc_params_default_and_parse() {
        let codec_params =
            |toml: &str| resolved(toml).tracks[0].codec_params.clone();
        assert_eq!(
            codec_params("[[video]]\ncodec = \"avc\""),
            CodecParams::Avc {
                profile: AvcProfile::High,
                level: AvcLevel::L4,
            }
        );
        assert_eq!(
            codec_params(
                "[[video]]\ncodec = \"avc\"\nprofile = \"main\"\nlevel = \
                 \"3.1\""
            ),
            CodecParams::Avc {
                profile: AvcProfile::Main,
                level: AvcLevel::L3_1,
            }
        );
        assert_eq!(
            resolved(
                "[[video]]\ncodec = \"avc\"\n[[subtitle]]\ncodec = \"srt\""
            )
            .tracks[1]
                .codec_params,
            CodecParams::None
        );
    }

    #[test]
    fn invalid_avc_params_are_errors() {
        let err = error("[[video]]\ncodec = \"avc\"\nlevel = \"4.0\"");
        assert_eq!(err.to_string(), "video track 1: invalid codec parameter");
        assert!(matches!(err, ResolveError::Param { .. }), "{err}");
        let err = error("[[video]]\ncodec = \"avc\"\nprofile = \"high10\"");
        assert!(matches!(err, ResolveError::Param { .. }), "{err}");
    }

    #[test]
    fn avc_sizes_must_be_even() {
        let err = error("[[video]]\ncodec = \"avc\"\nwidth = 1919");
        let hevc = error("[[video]]\ncodec = \"hevc\"\nheight = 1079");
        assert!(matches!(hevc, ResolveError::OddSize { .. }), "{hevc}");
        assert_eq!(
            err.to_string(),
            "video track 1: avc needs an even width and height"
        );
        resolved("[[video]]\ncodec = \"avc\"\nwidth = 1918\nheight = 2");
    }

    #[test]
    fn frame_rate_is_shared_by_video_tracks() {
        assert_eq!(
            resolved("[[video]]\ncodec = \"avc\"\n").frame_rate,
            FrameRate::NTSC_FILM
        );
        let file = resolved(
            "[[video]]\ncodec = \"avc\"\nframe_rate = 25\n[[video]]\ncodec = \
             \"avc\"\nframe_rate = \"50/2\"",
        );
        assert_eq!(file.frame_rate, FrameRate::new(25, 1).unwrap());
        let err = error(
            "[[video]]\ncodec = \"avc\"\n[[video]]\ncodec = \
             \"avc\"\nframe_rate = 25",
        );
        assert_eq!(
            err.to_string(),
            "video track 2: frame rate 25 differs from video track 1's \
             24000/1001; every video track must have the same frame rate"
        );
    }

    #[test]
    fn mpeg4_has_no_profile_or_level() {
        assert_eq!(
            resolved("[[video]]\ncodec = \"mpeg4\"").tracks[0].codec_params,
            CodecParams::None
        );
        let err = error("[[video]]\ncodec = \"mpeg4\"\nlevel = \"5\"");
        assert_eq!(
            err.to_string(),
            "video track 1: mpeg4 has no profile or level"
        );
    }

    #[test]
    fn hevc_params_default_and_parse() {
        assert_eq!(
            resolved("[[video]]\ncodec = \"hevc\"").tracks[0].codec_params,
            CodecParams::Hevc {
                profile: HevcProfile::Main,
                tier: HevcTier::Main,
                level: HevcLevel::L4,
            }
        );
        assert_eq!(
            resolved(
                "[[video]]\ncodec = \"hevc\"\nprofile = \"main10\"\ntier = \
                 \"high\"\nlevel = \"5.1\""
            )
            .tracks[0]
                .codec_params,
            CodecParams::Hevc {
                profile: HevcProfile::Main10,
                tier: HevcTier::High,
                level: HevcLevel::L5_1,
            }
        );
    }

    #[test]
    fn hevc_high_tier_needs_level_4() {
        let err = error(
            "[[video]]\ncodec = \"hevc\"\ntier = \"high\"\nlevel = \"3.1\"",
        );
        assert_eq!(
            err.to_string(),
            "video track 1: HEVC level 3.1 has no high tier (it starts at \
             level 4)"
        );
    }

    #[test]
    fn tier_is_hevc_only() {
        let err = error("[[video]]\ncodec = \"avc\"\ntier = \"high\"");
        assert!(matches!(err, ResolveError::Tier { .. }), "{err}");
        resolved("[[video]]\ncodec = \"hevc\"\ntier = \"high\"");
    }

    #[test]
    fn dolby_vision_profiles_must_fit_the_codec() {
        for (codec, profile) in [
            ("hevc", "8"),
            ("hevc", "5"),
            ("hevc", "7"),
            ("hevc", "8.4"),
            ("avc", "9"),
            ("av1", "10"),
            ("av1", "10.0"),
        ] {
            resolved(&format!(
                "[[video]]\ncodec = \"{codec}\"\ndv_profile = {profile}"
            ));
        }
        for (codec, profile) in [("avc", "8"), ("hevc", "10"), ("av1", "8.1")] {
            let err = error(&format!(
                "[[video]]\ncodec = \"{codec}\"\ndv_profile = {profile}"
            ));
            assert!(matches!(err, ResolveError::DolbyVision { .. }), "{err}");
        }
        // An unknown profile doesn't parse.
        let err =
            Spec::from_toml("[[video]]\ncodec = \"hevc\"\ndv_profile = 6")
                .unwrap_err();
        assert!(
            err.to_string()
                .contains("unknown Dolby Vision profile \"6\""),
            "{err}"
        );
    }

    #[test]
    fn dolby_vision_hevc_is_10_bit() {
        let file = resolved("[[video]]\ncodec = \"hevc\"\ndv_profile = 8.1");
        assert!(matches!(file.tracks[0].codec_params, CodecParams::Hevc {
            profile: HevcProfile::Main10,
            ..
        }));
        let err = error(
            "[[video]]\ncodec = \"hevc\"\nprofile = \"main\"\ndv_profile = 5",
        );
        assert_eq!(
            err.to_string(),
            "video track 1: Dolby Vision profile 5 needs a 10-bit base layer, \
             not hevc main"
        );
    }
    #[test]
    fn tracks_are_numbered_in_track_order() {
        let mut spec = Spec::from_toml(
            "[[subtitle]]\ncodec = \"srt\"\n[[video]]\ncodec = \"avc\"\n",
        )
        .unwrap();
        let file = resolve(&spec).unwrap();
        let numbers: Vec<_> = file
            .tracks
            .iter()
            .map(|track| (track.number, track.codec))
            .collect();
        assert_eq!(numbers, [(1, Codec::Srt), (2, Codec::Avc)]);
        // The order must have as many tracks of each kind as there are.
        spec.track_order.push(TrackKind::Audio);
        assert!(matches!(
            resolve(&spec),
            Err(ResolveError::TrackOrder {
                kind: TrackKind::Audio,
                listed: 1,
                tracks: 0,
            })
        ));
    }
    #[test]
    fn only_hevc_and_av1_have_hdr10_plus() {
        let spec = |codec: &str| {
            Spec::from_toml(&format!(
                "[[video]]\ncodec = \"{codec}\"\nhdr10_plus = true\n"
            ))
            .unwrap()
        };
        assert!(resolve(&spec("hevc")).is_ok());
        assert!(resolve(&spec("av1")).is_ok());
        assert!(matches!(
            resolve(&spec("avc")),
            Err(ResolveError::Hdr10Plus {
                codec: Codec::Avc,
                ..
            })
        ));
    }
    #[test]
    fn fourccs_are_mpeg4_part_2s() {
        let spec = |codec: &str, fourcc: &str| {
            Spec::from_toml(&format!(
                "[[video]]\ncodec = \"{codec}\"\nfourcc = \"{fourcc}\"\n"
            ))
            .unwrap()
        };
        for fourcc in crate::codec::MPEG4_FOURCCS {
            let file = resolve(&spec("mpeg4", fourcc)).unwrap();
            let Params::Video(video) = &file.tracks[0].params else {
                unreachable!()
            };
            assert_eq!(
                video.fourcc.as_ref().map(|f| &f[..]),
                Some(fourcc.as_bytes())
            );
        }
        assert!(matches!(
            resolve(&spec("mpeg4", "DIV3")),
            Err(ResolveError::Fourcc { fourcc, .. }) if fourcc == "DIV3"
        ));
        assert!(matches!(
            resolve(&spec("avc", "XVID")),
            Err(ResolveError::FourccCodec {
                codec: Codec::Avc,
                ..
            })
        ));
    }
    #[test]
    fn mpeg2_frame_rates_and_sizes() {
        let spec = |extra: &str| {
            Spec::from_toml(&format!("[[video]]\ncodec = \"mpeg2\"\n{extra}"))
                .unwrap()
        };
        assert!(resolve(&spec("frame_rate = 25\n")).is_ok());
        // 23.976 as x264 writes some Blu-ray rips isn't one of MPEG-2's.
        assert!(matches!(
            resolve(&spec("frame_rate = \"13978/583\"\n")),
            Err(ResolveError::CodecFrameRate {
                codec: Codec::Mpeg2,
                ..
            })
        ));
        assert!(matches!(
            resolve(&spec("width = 16384\n")),
            Err(ResolveError::CodecSize {
                codec: Codec::Mpeg2,
                max: 16_383,
                ..
            })
        ));
        assert!(matches!(
            resolve(&spec("level = \"4\"\n")),
            Err(ResolveError::NoParams {
                codec: Codec::Mpeg2,
                ..
            })
        ));
    }
}
