//! Writing a resolved [`File`] as Matroska bytes.
//!
//! The layout is the smallest one every tested player accepts:
//!
//! - the EBML header;
//! - `Info`, with a positive `Duration` (VLC needs one);
//! - `Tracks`;
//! - `Tags` and `Attachments`, when there are any. They come before the cluster
//!   because, without a `SeekHead`, ffmpeg and mkvmerge only read what precedes
//!   the first cluster;
//! - one `Cluster` holding a single block per track (ffmpeg, mpv and VLC all
//!   need at least one cluster).
//!
//! There's no `SeekHead` or `Cues`, and elements equal to their Matroska
//! default are left out.

use thiserror::Error;
use webm_iterable::{
    WebmWriter,
    errors::TagWriterError,
    matroska_spec::{Master, MatroskaSpec},
};

use crate::{
    attachments,
    codecs::{self, Frame},
    dolby_vision,
    resolve::{Attachment, File, Params, Track, Video},
    spec::ColourSpace,
    tags::Tag,
};

/// The name written as both `MuxingApp` and `WritingApp`. It carries no
/// version, so output doesn't change between releases.
const APP: &str = "mkvstub";

// webm-iterable always writes floats as 8 bytes, so the two float elements
// mkvstub writes are encoded by hand as 4-byte floats instead, using their
// Matroska element IDs.

/// Element ID of `Segment/Info/Duration`: how long the segment lasts, as a
/// float in `TimestampScale` units (milliseconds).
const DURATION_ID: u64 = 0x4489;

/// Element ID of `Segment/Tracks/TrackEntry/Audio/SamplingFrequency`: an
/// audio track's sample rate in Hz, as a float.
const SAMPLING_FREQUENCY_ID: u64 = 0xB5;

/// An element to write. Most are plain webm-iterable elements; 4-byte floats
/// are written raw, so any master containing one is written piecewise.
enum Element {
    /// An element webm-iterable writes whole.
    Tag(MatroskaSpec),
    /// A float element written in 4 bytes.
    Float32(u64, f32),
    /// A master element, given by its variant, with children to write.
    Master(fn(Master<MatroskaSpec>) -> MatroskaSpec, Vec<Element>),
}

/// How many video frames long the file is. Video needs two frames: VLC
/// reports an error for a one-frame video. Other tracks fill the same time
/// with whole frames of their own, so they may end a little later.
const VIDEO_FRAMES: u64 = 2;

/// Nanoseconds per millisecond: timestamps use Matroska's default
/// `TimestampScale`, 1 ms, as real-world files do.
const NS_PER_MS: u64 = 1_000_000;

/// Matroska `TrackType` values.
const TRACK_TYPE_VIDEO: u64 = 1;
const TRACK_TYPE_AUDIO: u64 = 2;
const TRACK_TYPE_SUBTITLE: u64 = 17;

/// A file that can't be written.
#[derive(Debug, Error)]
pub enum WriteError {
    /// The EBML writer failed.
    #[error("failed to encode the file")]
    Encode(#[from] TagWriterError),
}

/// Writes a resolved file as Matroska bytes.
pub fn write(file: &File) -> Result<Vec<u8>, WriteError> {
    let mut entries = Vec::with_capacity(file.tracks.len());
    let mut blocks = Vec::with_capacity(file.tracks.len());
    // When the longest track ends.
    let mut end_ns = 0;
    for track in &file.tracks {
        let codec = codecs::implementation(track.codec)
            .expect("resolving rejects unsupported codecs");
        let duration_ns = VIDEO_FRAMES * file.frame_rate.frame_duration_ns();
        let frames = codec.frames(track, duration_ns);
        entries.push(track_entry(
            track,
            codec.codec_private(track, duration_ns),
            default_duration(track, &frames),
        ));
        // Timestamps are each frame's start, rounded to the millisecond.
        let mut start_ns = 0;
        for frame in &frames {
            let timestamp = to_ms(start_ns);
            blocks.push((timestamp, block(track, frame, timestamp)));
            start_ns += frame.duration_ns;
        }
        end_ns = end_ns.max(start_ns);
    }
    // Blocks in timestamp order, tracks in track order at each timestamp.
    blocks.sort_by_key(|(timestamp, _)| *timestamp);
    let blocks = blocks.into_iter().map(|(_, block)| block);

    let mut segment = vec![
        info(file, end_ns),
        Element::Master(MatroskaSpec::Tracks, entries),
    ];
    // Tags and attachments come before the cluster: without a SeekHead,
    // ffmpeg and mkvmerge don't look for elements after the first cluster.
    if let Some(tags) = tags(file) {
        segment.push(Element::Tag(tags));
    }
    if !file.attachments.is_empty() {
        segment.push(Element::Tag(MatroskaSpec::Attachments(Master::Full(
            file.attachments.iter().map(attached_file).collect(),
        ))));
    }
    segment.push(Element::Tag(MatroskaSpec::Cluster(Master::Full(
        [MatroskaSpec::Timestamp(0)]
            .into_iter()
            .chain(blocks)
            .collect(),
    ))));

    let mut out = Vec::new();
    let mut writer = WebmWriter::new(&mut out);
    writer.write(&ebml_header(file))?;
    emit(&mut writer, Element::Master(MatroskaSpec::Segment, segment))?;
    writer.flush()?;
    drop(writer);
    Ok(out)
}

/// Writes an element and its children.
fn emit(
    writer: &mut WebmWriter<&mut Vec<u8>>,
    element: Element,
) -> Result<(), TagWriterError> {
    match element {
        Element::Tag(tag) => writer.write(&tag),
        Element::Float32(id, value) => {
            writer.write_raw(id, &value.to_be_bytes())
        },
        Element::Master(variant, children) => {
            writer.write(&variant(Master::Start))?;
            for child in children {
                emit(writer, child)?;
            }
            writer.write(&variant(Master::End))
        },
    }
}

/// The EBML header. Other header elements are left at their defaults.
fn ebml_header(file: &File) -> MatroskaSpec {
    // SimpleBlock needs version 2; BCP-47 languages and BlockAdditionMapping
    // (Dolby Vision) need version 4.
    let needs_v4 = file
        .tracks
        .iter()
        .map(|track| &track.lang)
        .chain(file.tags.iter().map(|tag| &tag.lang))
        .chain(
            file.tracks
                .iter()
                .flat_map(|t| t.tags.iter().map(|g| &g.lang)),
        )
        .any(|lang| lang.bcp47().is_some())
        || file.tracks.iter().any(|track| {
            matches!(&track.params, Params::Video(video) if video.dv_profile.is_some())
        });
    MatroskaSpec::Ebml(Master::Full(vec![
        MatroskaSpec::DocType("matroska".into()),
        MatroskaSpec::DocTypeVersion(if needs_v4 { 4 } else { 2 }),
        MatroskaSpec::DocTypeReadVersion(2),
    ]))
}

/// Nanoseconds to whole milliseconds, rounded.
const fn to_ms(ns: u64) -> u64 {
    (ns + NS_PER_MS / 2) / NS_PER_MS
}

fn info(file: &File, end_ns: u64) -> Element {
    let mut info = vec![
        Element::Tag(MatroskaSpec::MuxingApp(APP.into())),
        Element::Tag(MatroskaSpec::WritingApp(APP.into())),
    ];
    if let Some(title) = &file.title {
        info.push(Element::Tag(MatroskaSpec::Title(title.clone())));
    }
    // In milliseconds, as a float, so it isn't rounded.
    info.push(Element::Float32(
        DURATION_ID,
        end_ns as f32 / NS_PER_MS as f32,
    ));
    Element::Master(MatroskaSpec::Info, info)
}

/// The `DefaultDuration` for a track's frames, in nanoseconds. Video and
/// audio blocks are SimpleBlocks, which can't carry a duration, so without
/// this their last frame would have no length. Subtitles carry theirs in a
/// BlockGroup instead.
fn default_duration(track: &Track, frames: &[Frame]) -> Option<u64> {
    if matches!(track.params, Params::Subtitle) {
        return None;
    }
    let duration = frames[0].duration_ns;
    debug_assert!(
        frames.iter().all(|frame| frame.duration_ns == duration),
        "{} frames share one duration",
        track.codec
    );
    Some(duration)
}

fn track_entry(
    track: &Track,
    codec_private: Option<Vec<u8>>,
    default_duration_ns: Option<u64>,
) -> Element {
    let track_type = match track.params {
        Params::Video(_) => TRACK_TYPE_VIDEO,
        Params::Audio(_) => TRACK_TYPE_AUDIO,
        Params::Subtitle => TRACK_TYPE_SUBTITLE,
    };
    let mut entry = vec![
        MatroskaSpec::TrackNumber(track.number),
        MatroskaSpec::TrackUID(track.number),
        MatroskaSpec::TrackType(track_type),
    ];
    // Matroska defaults: FlagDefault 1, FlagForced 0, Language "eng".
    if !track.default {
        entry.push(MatroskaSpec::FlagDefault(0));
    }
    if track.forced {
        entry.push(MatroskaSpec::FlagForced(1));
    }
    if let Some(name) = &track.name {
        entry.push(MatroskaSpec::Name(name.clone()));
    }
    if track.lang.iso639_2() != "eng" {
        entry.push(MatroskaSpec::Language(track.lang.iso639_2().into()));
    }
    if let Some(bcp47) = track.lang.bcp47() {
        entry.push(MatroskaSpec::LanguageIETF(bcp47.into()));
    }
    let codec_id = match &track.params {
        Params::Video(Video {
            fourcc: Some(_), ..
        }) => crate::codec::VFW_CODEC_ID,
        _ => track.codec.codec_id(),
    };
    entry.push(MatroskaSpec::CodecID(codec_id.into()));
    if let Some(private) = codec_private {
        entry.push(MatroskaSpec::CodecPrivate(private));
    }
    if let Some(duration) = default_duration_ns {
        entry.push(MatroskaSpec::DefaultDuration(duration));
    }
    let mut entry: Vec<_> = entry.into_iter().map(Element::Tag).collect();
    match &track.params {
        Params::Video(video) => {
            let mut fields = vec![
                MatroskaSpec::PixelWidth(video.width.into()),
                MatroskaSpec::PixelHeight(video.height.into()),
            ];
            fields.extend(colour(video));
            entry.push(Element::Tag(MatroskaSpec::Video(Master::Full(fields))));
            if let Some(profile) = video.dv_profile {
                entry.push(Element::Tag(MatroskaSpec::BlockAdditionMapping(
                    Master::Full(vec![
                        MatroskaSpec::BlockAddIDName(dolby_vision::NAME.into()),
                        MatroskaSpec::BlockAddIDType(
                            dolby_vision::block_add_id_type(profile),
                        ),
                        MatroskaSpec::BlockAddIDExtraData(
                            dolby_vision::configuration_record(profile, video),
                        ),
                    ]),
                )));
            }
        },
        Params::Audio(audio) => {
            entry.push(Element::Master(MatroskaSpec::Audio, vec![
                Element::Float32(
                    SAMPLING_FREQUENCY_ID,
                    audio.sample_rate as f32,
                ),
                Element::Tag(MatroskaSpec::Channels(
                    audio.layout.channels().into(),
                )),
            ]))
        },
        Params::Subtitle => {},
    }
    Element::Master(MatroskaSpec::TrackEntry, entry)
}

/// The video's `Colour`, if anything differs from Matroska's defaults
/// (every value unspecified).
fn colour(video: &Video) -> Option<MatroskaSpec> {
    let space = video.colour_space;
    let mut colour = Vec::new();
    if space != ColourSpace::Yuv {
        colour.push(MatroskaSpec::MatrixCoefficients(
            space.matrix_coefficients().into(),
        ));
    }
    if let Some(transfer) = video.colour_transfer {
        colour.push(MatroskaSpec::TransferCharacteristics(
            transfer.transfer_characteristics().into(),
        ));
    }
    if let Some(primaries) = space.primaries() {
        colour.push(MatroskaSpec::Primaries(primaries.into()));
    }
    (!colour.is_empty()).then_some(MatroskaSpec::Colour(Master::Full(colour)))
}

/// A block holding one frame, at a timestamp relative to the cluster.
fn block(track: &Track, frame: &Frame, timestamp: u64) -> MatroskaSpec {
    // Block header: track number (a 1-byte EBML integer for tracks below
    // 127), a signed 16-bit relative timestamp, then flags.
    let number = u8::try_from(track.number)
        .ok()
        .filter(|n| *n < 0x7F)
        .expect("fewer than 127 tracks");
    let [high, low] = i16::try_from(timestamp)
        .expect("stub frames start within 32 seconds")
        .to_be_bytes();
    let header = |flags: u8| [0x80 | number, high, low, flags];
    match track.params {
        // Subtitles need a duration, which only a BlockGroup can carry.
        Params::Subtitle => MatroskaSpec::BlockGroup(Master::Full(vec![
            MatroskaSpec::Block([&header(0)[..], &frame.data].concat()),
            MatroskaSpec::BlockDuration(to_ms(frame.duration_ns)),
        ])),
        // A SimpleBlock, flagged as a keyframe when it is one.
        _ => {
            let flags = if frame.keyframe { 0x80 } else { 0 };
            MatroskaSpec::SimpleBlock(
                [&header(flags)[..], &frame.data].concat(),
            )
        },
    }
}

/// All tags: one `Tag` for the file, then one per track that has tags.
fn tags(file: &File) -> Option<MatroskaSpec> {
    let file_tag = (!file.tags.is_empty()).then(|| {
        tag(MatroskaSpec::Targets(Master::Full(Vec::new())), &file.tags)
    });
    let track_tags = file
        .tracks
        .iter()
        .filter(|track| !track.tags.is_empty())
        .map(|track| {
            let targets = MatroskaSpec::Targets(Master::Full(vec![
                MatroskaSpec::TagTrackUID(track.number),
            ]));
            tag(targets, &track.tags)
        });
    let all: Vec<_> = file_tag.into_iter().chain(track_tags).collect();
    (!all.is_empty()).then_some(MatroskaSpec::Tags(Master::Full(all)))
}

fn tag(targets: MatroskaSpec, tags: &[Tag]) -> MatroskaSpec {
    let simple_tags = tags.iter().map(|tag| {
        let mut simple = vec![MatroskaSpec::TagName(tag.name.clone())];
        // Both language elements are written, as mkvmerge does, since some
        // readers only look at one of them. An ISO 639-2 code of "und" is
        // left out, as a missing TagLanguage means "und" anyway, but the
        // BCP-47 element is still written if there is one.
        if tag.lang.iso639_2() != "und" {
            simple.push(MatroskaSpec::TagLanguage(tag.lang.iso639_2().into()));
            simple.push(MatroskaSpec::TagLanguageIETF(tag.lang.bcp47_always()));
        } else if let Some(bcp47) = tag.lang.bcp47() {
            simple.push(MatroskaSpec::TagLanguageIETF(bcp47.into()));
        }
        simple.push(MatroskaSpec::TagString(tag.value.clone()));
        MatroskaSpec::SimpleTag(Master::Full(simple))
    });
    MatroskaSpec::Tag(Master::Full(
        [targets].into_iter().chain(simple_tags).collect(),
    ))
}

fn attached_file(attachment: &Attachment) -> MatroskaSpec {
    MatroskaSpec::AttachedFile(Master::Full(vec![
        MatroskaSpec::FileName(attachment.name.clone()),
        MatroskaSpec::FileMimeType(attachment.content_type.clone()),
        MatroskaSpec::FileData(
            attachments::stub(&attachment.content_type).to_vec(),
        ),
        MatroskaSpec::FileUID(attachment.uid),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        resolve::resolve,
        spec::{ColourTransfer, Spec},
    };

    /// A small AVC track, which every file needs.
    const VIDEO: &str = "[[video]]\ncodec = \"avc\"\nwidth = 16\nheight = 16\n";

    fn build(toml: &str) -> Vec<u8> {
        write(&resolve(&Spec::from_toml(toml).unwrap()).unwrap()).unwrap()
    }

    /// Hex dump, 16 bytes per line, for readable snapshots.
    fn hex(bytes: &[u8]) -> String {
        bytes
            .chunks(16)
            .map(|line| {
                line.iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn minimal() {
        let bytes = build(VIDEO);
        insta::assert_snapshot!(format!(
            "{} bytes\n{}",
            bytes.len(),
            hex(&bytes)
        ));
    }

    #[test]
    fn video_and_srt_with_everything() {
        let bytes = build(&format!(
            r#"
            name = "Test file"
            tags = {{ ARTIST = "x", "TITLE-jpn" = "t" }}
            {VIDEO}
            [[subtitle]]
            codec = "srt"
            name = "Dialogue"
            lang = "pt-BR"
            forced = true
            default = true
            tags = {{ BPS = "0" }}
            [[attachment]]
            name = "MyFont.ttf"
            content_type = "font/ttf"
            "#,
        ));
        insta::assert_snapshot!(format!(
            "{} bytes\n{}",
            bytes.len(),
            hex(&bytes)
        ));
    }

    #[test]
    fn float_ids_match_the_matroska_spec() {
        use webm_iterable::matroska_spec::EbmlTag;
        assert_eq!(MatroskaSpec::Duration(0.0).get_id(), DURATION_ID);
        assert_eq!(
            MatroskaSpec::SamplingFrequency(0.0).get_id(),
            SAMPLING_FREQUENCY_ID
        );
    }

    #[test]
    fn output_is_deterministic() {
        let toml = format!(
            "tags = {{ A = \"b\" }}\n{VIDEO}[[subtitle]]\ncodec = \"srt\""
        );
        assert_eq!(build(&toml), build(&toml));
    }

    #[test]
    fn colour_is_written_only_when_given() {
        let colour = |colour_space, colour_transfer| {
            colour(&Video {
                colour_space,
                colour_transfer,
                ..Video::default()
            })
        };
        assert_eq!(colour(ColourSpace::Yuv, None), None);
        assert_eq!(
            colour(ColourSpace::Rgb, None),
            Some(MatroskaSpec::Colour(Master::Full(vec![
                MatroskaSpec::MatrixCoefficients(0)
            ])))
        );
        assert_eq!(
            colour(ColourSpace::Yuv, Some(ColourTransfer::Srgb)),
            Some(MatroskaSpec::Colour(Master::Full(vec![
                MatroskaSpec::TransferCharacteristics(13)
            ])))
        );
        assert_eq!(
            colour(ColourSpace::Bt2020nc, Some(ColourTransfer::Pq)),
            Some(MatroskaSpec::Colour(Master::Full(vec![
                MatroskaSpec::MatrixCoefficients(9),
                MatroskaSpec::TransferCharacteristics(16),
                MatroskaSpec::Primaries(9),
            ])))
        );
    }

    #[test]
    fn dolby_vision_needs_doc_type_version_4() {
        let version = |toml: &str| {
            let file = resolve(&Spec::from_toml(toml).unwrap()).unwrap();
            let MatroskaSpec::Ebml(Master::Full(children)) = ebml_header(&file)
            else {
                panic!("the EBML header is a full master");
            };
            children.into_iter().find_map(|child| match child {
                MatroskaSpec::DocTypeVersion(version) => Some(version),
                _ => None,
            })
        };
        assert_eq!(version(VIDEO), Some(2));
        assert_eq!(version(&format!("{VIDEO}dv_profile = 9")), Some(4));
    }
}
