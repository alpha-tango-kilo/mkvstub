//! Reading an MKV file back into a [`Spec`], as `mkv2toml` does.
//!
//! Every value is given explicitly, defaults included, so the spec says
//! what the file holds rather than relying on mkvstub's defaults.
//!
//! Only what a spec can describe is read. The segment's top-level elements
//! are walked one at a time, and only `Info`, `Tracks`, `Tags` and
//! `Attachments` are parsed. Clusters are entered only until each audio and
//! video track's first frame is found: that gives the channel layout for
//! codecs that don't store it in `CodecPrivate` (AC-3 and E-AC-3), and the
//! colour for video whose parameter sets are only sent in-band. Everything
//! else is skipped by seeking past it. An element of unknown size (a cluster
//! from a live stream) can't be skipped that way, so its children are walked
//! and skipped instead.
//!
//! Once the clusters are no longer needed, a file with a `SeekHead` isn't
//! walked any further: the elements its `SeekHead`s list after that point
//! are read directly, and the walk stops. A film has thousands of clusters,
//! and on a hard drive seeking past each one takes minutes. Muxers list
//! `Tags` and `Attachments` in the `SeekHead`, as players rely on it to find
//! them.
//!
//! Whatever a spec can't describe is left out with a warning: tracks of
//! codecs mkvstub doesn't know, values with no spec equivalent, and tags
//! that target chapters, editions or attachments.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{self, Read, Seek, SeekFrom},
};

use ebml_iterable::{error::ToolError, specs::EbmlTag, tools::read_vint};
use thiserror::Error;
use webm_iterable::{
    WebmIterator,
    errors::TagIteratorError,
    iterator::AllowableErrors,
    matroska_spec::{Master, MatroskaSpec},
};

use crate::{
    codec::{Codec, TrackKind},
    codecs::{self, ReadParams, Stored},
    defaults, dolby_vision,
    lang::{Language, LanguageError},
    spec::{
        self, ChannelLayout, ColourSpace, ColourTransfer, FrameRate, Spec,
        TagValue, Tags,
    },
    tags::{self, Tag},
};
pub use crate::{codecs::ParamWarning, dolby_vision::RecordError};

/// How to read a file.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// Leave out the tags muxers add on their own: mkvmerge's statistics
    /// tags (those `_STATISTICS_TAGS` lists, such as `BPS` and `DURATION`,
    /// and the `_STATISTICS_*` tags themselves), and ffmpeg's `ENCODER`
    /// tags and track `DURATION` tags.
    pub skip_statistics: bool,
}

/// A file read back as a spec.
#[derive(Debug)]
pub struct Reading {
    /// The spec describing the file.
    pub spec: Spec,
    /// What the spec leaves out.
    pub warnings: Vec<Warning>,
}

/// Something in a file that a spec can't describe, so it's left out of the
/// spec read from the file.
#[derive(Debug, Error)]
pub enum Warning {
    /// A track has no `CodecID`.
    #[error("track {track} has no codec ID; left out")]
    NoCodecId {
        /// The track number.
        track: u64,
    },
    /// A track's codec isn't one mkvstub knows.
    #[error(
        "track {track}'s codec {codec_id:?} isn't one mkvstub knows; left out"
    )]
    UnknownCodec {
        /// The track number.
        track: u64,
        /// The `CodecID`.
        codec_id: String,
    },
    /// A track has no `TrackType`.
    #[error("track {track} has no track type; left out")]
    NoTrackType {
        /// The track number.
        track: u64,
    },
    /// A track isn't video, audio or subtitles, e.g. a menu track.
    #[error(
        "track {track} has track type {track_type}, not video, audio or \
         subtitle; left out"
    )]
    TrackType {
        /// The track number.
        track: u64,
        /// The `TrackType`.
        track_type: u64,
    },
    /// A track's codec is for another kind of track.
    #[error(
        "track {track} is a {kind} track with {} codec {codec_id:?}; left out",
        .codec.kind()
    )]
    WrongKind {
        /// The track number.
        track: u64,
        /// The kind of track its `TrackType` says it is.
        kind: TrackKind,
        /// The codec.
        codec: Codec,
        /// The `CodecID`.
        codec_id: String,
    },
    /// A track's language isn't valid.
    #[error("track {track}'s language {language:?} isn't valid; read as und")]
    TrackLanguage {
        /// The track number.
        track: u64,
        /// The language.
        language: String,
        /// Why it isn't valid.
        source: LanguageError,
    },
    /// A tag's language isn't valid.
    #[error("tag {tag:?}'s language {language:?} isn't valid; read as und")]
    TagLanguage {
        /// The tag name.
        tag: String,
        /// The language.
        language: String,
        /// Why it isn't valid.
        source: LanguageError,
    },
    /// A video track's codec configuration has no parameter sets, as when
    /// they're only sent in-band, and Matroska's `Colour` gives none either.
    #[error(
        "track {track}'s colour is neither in its codec configuration nor in \
         Matroska's Colour; left out"
    )]
    NoColour {
        /// The track number.
        track: u64,
    },
    /// A video track's matrix coefficients have no colour space name.
    #[error(
        "track {track}'s matrix coefficients {code} have no colour space in \
         mkvstub; left out"
    )]
    MatrixCoefficients {
        /// The track number.
        track: u64,
        /// The `MatrixCoefficients`.
        code: u64,
    },
    /// A video track's transfer characteristics have no colour transfer name.
    #[error(
        "track {track}'s transfer characteristics {code} have no colour \
         transfer in mkvstub; left out"
    )]
    TransferCharacteristics {
        /// The track number.
        track: u64,
        /// The `TransferCharacteristics`.
        code: u64,
    },
    /// A track has block additions that aren't Dolby Vision.
    #[error(
        "track {track}'s block additions of type {block_add_id_type:#x} \
         aren't Dolby Vision; left out"
    )]
    BlockAdditions {
        /// The track number.
        track: u64,
        /// The `BlockAddIDType`.
        block_add_id_type: u64,
    },
    /// A track's Dolby Vision configuration doesn't give a known profile.
    #[error("track {track}'s Dolby Vision configuration is left out")]
    DolbyVision {
        /// The track number.
        track: u64,
        /// What's wrong with it.
        source: RecordError,
    },
    /// A video track's frame duration isn't a frame rate mkvstub writes.
    #[error(
        "track {track}'s frame duration, {ns} ns, isn't exactly a frame rate \
         mkvstub can write; left out"
    )]
    FrameDuration {
        /// The track number.
        track: u64,
        /// The `DefaultDuration`, in nanoseconds.
        ns: u64,
    },
    /// A video track's width or height is missing.
    #[error("track {track} has no {dimension}; left out")]
    NoDimension {
        /// The track number.
        track: u64,
        /// `width` or `height`.
        dimension: &'static str,
    },
    /// A video track's width or height is too large.
    #[error("track {track}'s {dimension}, {pixels}, is too large; left out")]
    DimensionTooLarge {
        /// The track number.
        track: u64,
        /// `width` or `height`.
        dimension: &'static str,
        /// The size given.
        pixels: u64,
    },
    /// An audio track has more channels than a spec can give.
    #[error(
        "track {track} has {channels} channels, more than mkvstub can write; \
         left out"
    )]
    Channels {
        /// The track number.
        track: u64,
        /// The `Channels`.
        channels: u64,
    },
    /// An audio track's channel count has no layout for its codec.
    #[error(
        "track {track}'s {channels} channels have no {codec} layout in \
         mkvstub; left out"
    )]
    NoLayout {
        /// The track number.
        track: u64,
        /// The codec.
        codec: Codec,
        /// The `Channels`.
        channels: u8,
    },
    /// An audio track's frames have a different number of channels than
    /// the track says.
    #[error(
        "track {track} says it has {channels} channels, but its frames are \
         {0}; read as {0}",
        .layout.name()
    )]
    LayoutChannels {
        /// The track number.
        track: u64,
        /// The layout the frames give.
        layout: ChannelLayout,
        /// The `Channels`.
        channels: u8,
    },
    /// Some of a track's codec parameters can't be read.
    #[error("track {track}'s codec parameters can't all be read")]
    Params {
        /// The track number.
        track: u64,
        /// What can't be read.
        source: ParamWarning,
    },
    /// Tags target chapters, editions or attachments.
    #[error(
        "tags for chapters, editions or attachments aren't supported; left out"
    )]
    TagTarget,
    /// Tags target a track that isn't in the spec.
    #[error(
        "tags for track UID {uid}, which isn't in the file or was left out; \
         left out"
    )]
    TagTrack {
        /// The `TagTrackUID`.
        uid: u64,
    },
    /// A tag has nested tags.
    #[error("tag {tag:?}'s nested tags are left out")]
    NestedTags {
        /// The tag name.
        tag: String,
    },
    /// A tag's value is binary.
    #[error("tag {tag:?} has a binary value; left out")]
    BinaryTag {
        /// The tag name.
        tag: String,
    },
    /// A tag has an empty name, which a spec can't hold.
    #[error("a tag has no name; left out")]
    UnnamedTag,
    /// Two tags would have the same key in a spec. The last is kept, as
    /// ffmpeg and mkvextract do.
    #[error("tag {key:?} is given more than once; only the last is kept")]
    DuplicateTag {
        /// The spec key.
        key: String,
    },
    /// An attachment has no name or content type.
    #[error("attachment {name:?} has no name or content type; left out")]
    Attachment {
        /// The file name, if there is one.
        name: Option<String>,
    },
}

/// A file that can't be read.
#[derive(Debug, Error)]
pub enum ReadError {
    /// Reading or seeking failed.
    #[error("failed to read the file")]
    Io(#[from] io::Error),
    /// An element's ID or size is malformed.
    #[error("malformed element header")]
    Header(#[from] ToolError),
    /// An element's content is malformed.
    #[error("malformed element")]
    Element(#[from] TagIteratorError),
    /// The file ends inside an element.
    #[error("the file is truncated")]
    Truncated,
    /// The file doesn't start with an EBML header.
    #[error("not an EBML file")]
    NotEbml,
    /// The file is EBML, but not Matroska or WebM.
    #[error("not a Matroska file (its DocType is {0:?})")]
    DocType(String),
    /// There's no segment after the EBML header.
    #[error("the file has no Segment")]
    NoSegment,
    /// `Info`, `Tracks`, `Tags` or `Attachments` has an unknown size.
    #[error("the file's metadata has an unknown size")]
    UnknownSize,
}

/// Reads an MKV file as a spec.
pub fn read(
    mut file: impl Read + Seek,
    options: Options,
) -> Result<Reading, ReadError> {
    let ebml = header(&mut file)?
        .filter(|header| header.id == id(&MatroskaSpec::Ebml(Master::Start)))
        .ok_or(ReadError::NotEbml)?;
    let MatroskaSpec::Ebml(ebml) = parse(&mut file, ebml)? else {
        return Err(ReadError::NotEbml);
    };
    let doc_type = children_of(ebml)
        .into_iter()
        .find_map(|child| match child {
            MatroskaSpec::DocType(doc_type) => Some(doc_type),
            _ => None,
        })
        .unwrap_or_else(|| "matroska".to_owned());
    if !["matroska", "webm"].contains(&doc_type.as_str()) {
        return Err(ReadError::DocType(doc_type));
    }

    let segment = header(&mut file)?
        .filter(|header| header.id == id(&MatroskaSpec::Segment(Master::Start)))
        .ok_or(ReadError::NoSegment)?;
    // `SeekPosition`s count from here.
    let segment_start = file.stream_position()?;
    let end = segment.size.map(|size| segment_start + size);
    let cluster = id(&MatroskaSpec::Cluster(Master::Start));
    let seek_head = id(&MatroskaSpec::SeekHead(Master::Start));
    // Where the `SeekHead`s say elements are, by position.
    let mut index = BTreeMap::new();
    let blocks = [
        id(&MatroskaSpec::SimpleBlock(Vec::new())),
        id(&MatroskaSpec::BlockGroup(Master::Start)),
    ];
    // Audio and video tracks whose first frame hasn't been found yet.
    let mut frame_tracks = Vec::new();
    let mut first_frames = HashMap::new();
    let mut clusters = 0;
    let wanted = [
        MatroskaSpec::Info(Master::Start),
        MatroskaSpec::Tracks(Master::Start),
        MatroskaSpec::Tags(Master::Start),
        MatroskaSpec::Attachments(Master::Start),
    ]
    .map(|tag| id(&tag));
    let mut elements = Vec::new();
    loop {
        if let Some(end) = end {
            if file.stream_position()? >= end {
                break;
            }
        }
        let position = file.stream_position()?;
        let Some(header) = header(&mut file)? else {
            break;
        };
        let needs_frames = !frame_tracks.is_empty();
        if header.id == seek_head {
            index_seek_head(
                parse(&mut file, header)?,
                segment_start,
                &mut index,
            );
        } else if header.id == cluster
            && !(needs_frames && clusters < FRAME_CLUSTERS)
            && !index.is_empty()
        {
            elements.extend(read_indexed(
                &mut file,
                index,
                segment_start,
                position,
                &wanted,
            )?);
            break;
        } else if wanted.contains(&header.id) {
            let element = parse(&mut file, header)?;
            if let MatroskaSpec::Tracks(Master::Full(entries)) = &element {
                frame_tracks.extend(entries.iter().filter_map(frame_track));
            }
            elements.push(element);
        } else if header.id == cluster
            && needs_frames
            && clusters < FRAME_CLUSTERS
        {
            // Entered: its blocks come next.
            clusters += 1;
        } else if blocks.contains(&header.id) && needs_frames {
            if let Some((track, frame)) = first_frame(parse(&mut file, header)?)
            {
                if let Some(i) = frame_tracks.iter().position(|&t| t == track) {
                    frame_tracks.swap_remove(i);
                    first_frames.insert(track, frame);
                }
            }
            // With every frame found, the rest needn't be walked.
            if frame_tracks.is_empty() && !index.is_empty() {
                let position = file.stream_position()?;
                elements.extend(read_indexed(
                    &mut file,
                    index,
                    segment_start,
                    position,
                    &wanted,
                )?);
                break;
            }
        } else if let Some(size) = header.size {
            let size = i64::try_from(size).map_err(|_| ReadError::Truncated)?;
            file.seek(SeekFrom::Current(size))?;
        }
        // An element of unknown size is entered: its children come next.
    }

    let mut reader = Reader {
        options,
        first_frames,
        ..Reader::default()
    };
    // Info first, so tags know which muxer wrote the file, then tracks, so
    // tags can find the tracks they target.
    elements.sort_by_key(|element| match element {
        MatroskaSpec::Info(_) => 0,
        MatroskaSpec::Tracks(_) => 1,
        _ => 2,
    });
    for element in elements {
        match element {
            MatroskaSpec::Info(info) => reader.info(children_of(info)),
            MatroskaSpec::Tracks(tracks) => {
                for entry in children_of(tracks) {
                    if let MatroskaSpec::TrackEntry(entry) = entry {
                        reader.track(children_of(entry));
                    }
                }
            },
            MatroskaSpec::Tags(tags) => {
                for tag in children_of(tags) {
                    if let MatroskaSpec::Tag(tag) = tag {
                        reader.tag(children_of(tag));
                    }
                }
            },
            MatroskaSpec::Attachments(attachments) => {
                for file in children_of(attachments) {
                    if let MatroskaSpec::AttachedFile(file) = file {
                        reader.attachment(children_of(file));
                    }
                }
            },
            _ => {},
        }
    }
    Ok(reader.finish())
}

/// How many clusters are searched for audio tracks' first frames.
const FRAME_CLUSTERS: usize = 16;

/// Adds the elements a `SeekHead` lists to `index`, by absolute position.
fn index_seek_head(
    seek_head: MatroskaSpec,
    segment_start: u64,
    index: &mut BTreeMap<u64, u64>,
) {
    let MatroskaSpec::SeekHead(seek_head) = seek_head else {
        return;
    };
    for seek in children_of(seek_head) {
        let MatroskaSpec::Seek(seek) = seek else {
            continue;
        };
        let (mut element, mut position) = (None, None);
        for child in children_of(seek) {
            match child {
                MatroskaSpec::SeekID(bytes) if bytes.len() <= 8 => {
                    element = Some(
                        bytes
                            .iter()
                            .fold(0, |id, &byte| id << 8 | u64::from(byte)),
                    );
                },
                MatroskaSpec::SeekPosition(at) => position = Some(at),
                _ => {},
            }
        }
        if let (Some(element), Some(at)) = (element, position) {
            index.insert(segment_start + at, element);
        }
    }
}

/// Reads the wanted elements `index` lists after `from`, following any
/// further `SeekHead`s it lists. An entry that doesn't point at the element
/// it names, or points past the end of the file, is out of date, and
/// ignored.
fn read_indexed(
    file: &mut (impl Read + Seek),
    mut index: BTreeMap<u64, u64>,
    segment_start: u64,
    from: u64,
    wanted: &[u64],
) -> Result<Vec<MatroskaSpec>, ReadError> {
    let seek_head = id(&MatroskaSpec::SeekHead(Master::Start));
    let mut visited = HashSet::new();
    let mut elements = Vec::new();
    loop {
        let next = index.range(from..).find(|&(position, element)| {
            !visited.contains(position)
                && (*element == seek_head || wanted.contains(element))
        });
        let Some((&position, &element)) = next else {
            break;
        };
        visited.insert(position);
        file.seek(SeekFrom::Start(position))?;
        let Some(header) = header(file)?.filter(|h| h.id == element) else {
            continue;
        };
        if element == seek_head {
            index_seek_head(parse(file, header)?, segment_start, &mut index);
        } else {
            elements.push(parse(file, header)?);
        }
    }
    Ok(elements)
}

/// A `TrackEntry`'s track number, if it's an audio or video track, whose
/// first frame is read.
fn frame_track(entry: &MatroskaSpec) -> Option<u64> {
    let MatroskaSpec::TrackEntry(Master::Full(children)) = entry else {
        return None;
    };
    // Matroska's TrackType: 1 video, 2 audio.
    let wanted = children
        .iter()
        .any(|child| matches!(child, MatroskaSpec::TrackType(1 | 2)));
    let number = children.iter().find_map(|child| match child {
        MatroskaSpec::TrackNumber(number) => Some(*number),
        _ => None,
    });
    number.filter(|_| wanted)
}

/// The track number and first frame of a `SimpleBlock` or `BlockGroup`.
fn first_frame(element: MatroskaSpec) -> Option<(u64, Vec<u8>)> {
    let block = match element {
        MatroskaSpec::SimpleBlock(data) => data,
        MatroskaSpec::BlockGroup(group) => children_of(group)
            .into_iter()
            .find_map(|child| match child {
                MatroskaSpec::Block(data) => Some(data),
                _ => None,
            })?,
        _ => return None,
    };
    let (track, length) = read_vint(&block).ok()??;
    // A 16-bit timestamp, then the flags.
    let flags = *block.get(length + 2)?;
    let mut at = length + 3;
    let mut size = None;
    let lacing = (flags >> 1) & 3;
    if lacing != 0 {
        let frames = usize::from(*block.get(at)?) + 1;
        at += 1;
        match lacing {
            // Xiph: each size but the last as bytes summed up to the first
            // under 255.
            1 => {
                for i in 1..frames {
                    let mut lace = 0;
                    loop {
                        let byte = *block.get(at)?;
                        at += 1;
                        lace += usize::from(byte);
                        if byte < 255 {
                            break;
                        }
                    }
                    if i == 1 {
                        size = Some(lace);
                    }
                }
            },
            // EBML: the first size, then signed differences, each but the
            // last.
            3 => {
                for i in 1..frames {
                    let (lace, length) = read_vint(block.get(at..)?).ok()??;
                    at += length;
                    if i == 1 {
                        size = Some(usize::try_from(lace).ok()?);
                    }
                }
            },
            // Fixed: every frame the same size.
            _ => size = Some((block.len() - at) / frames),
        }
    }
    let end = size.map_or(block.len(), |size| at + size);
    Some((track, block.get(at..end)?.to_vec()))
}

/// An element's ID and size, and the bytes they were read from.
struct Header {
    id: u64,
    /// The content's size, unless it's unknown.
    size: Option<u64>,
    raw: Vec<u8>,
}

/// Reads an element's ID and size, or `None` at the end of the file.
fn header(file: &mut impl Read) -> Result<Option<Header>, ReadError> {
    let mut raw = Vec::new();
    let Some((id, id_length)) = vint(file, &mut raw)? else {
        return Ok(None);
    };
    let (size, size_length) =
        vint(file, &mut raw)?.ok_or(ReadError::Truncated)?;
    // Element IDs keep their length marker; a size of all ones is unknown.
    let marker = 1 << (7 * id_length);
    let unknown = (1 << (7 * size_length)) - 1;
    Ok(Some(Header {
        id: id | marker,
        size: (size != unknown).then_some(size),
        raw,
    }))
}

/// Reads a variable-length integer, appending its bytes to `raw`, or
/// `None` if the file ends before it starts.
fn vint(
    file: &mut impl Read,
    raw: &mut Vec<u8>,
) -> Result<Option<(u64, usize)>, ReadError> {
    let start = raw.len();
    loop {
        if let Some(vint) = read_vint(&raw[start..])? {
            return Ok(Some(vint));
        }
        let mut byte = [0];
        match file.read_exact(&mut byte) {
            Ok(()) => raw.push(byte[0]),
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
                return if raw.len() == start {
                    Ok(None)
                } else {
                    Err(ReadError::Truncated)
                };
            },
            Err(err) => return Err(err.into()),
        }
    }
}

/// Reads the rest of an element and parses it whole.
fn parse(
    file: &mut impl Read,
    header: Header,
) -> Result<MatroskaSpec, ReadError> {
    let size = header.size.ok_or(ReadError::UnknownSize)?;
    let mut raw = header.raw;
    let start = raw.len();
    file.take(size).read_to_end(&mut raw)?;
    if ((raw.len() - start) as u64) < size {
        return Err(ReadError::Truncated);
    }
    let mut tags = WebmIterator::new(&raw[..], &[
        MatroskaSpec::Ebml(Master::Start),
        MatroskaSpec::SeekHead(Master::Start),
        MatroskaSpec::Info(Master::Start),
        MatroskaSpec::Tracks(Master::Start),
        MatroskaSpec::Tags(Master::Start),
        MatroskaSpec::Attachments(Master::Start),
        MatroskaSpec::BlockGroup(Master::Start),
    ]);
    // Elements newer than webm-iterable's spec are read as raw bytes and
    // ignored, rather than failing the file.
    tags.allow_errors(&[AllowableErrors::InvalidTagIds]);
    Ok(tags.next().ok_or(ReadError::Truncated)??)
}

/// An element's ID.
fn id(tag: &MatroskaSpec) -> u64 {
    tag.get_id()
}

/// The children of a master element read whole.
fn children_of(master: Master<MatroskaSpec>) -> Vec<MatroskaSpec> {
    match master {
        Master::Full(children) => children,
        Master::Start | Master::End => Vec::new(),
    }
}

/// Builds a spec from the parsed elements.
#[derive(Default)]
struct Reader {
    spec: Spec,
    warnings: Vec<Warning>,
    /// Each track's kind and index in the spec, by track UID.
    tracks: HashMap<u64, (TrackKind, usize)>,
    /// Audio tracks' first frames, by track number.
    first_frames: HashMap<u64, Vec<u8>>,
    options: Options,
    /// The `MuxingApp`.
    muxing_app: String,
}

/// What a `TrackEntry` says, before it becomes a spec track.
struct Entry {
    number: u64,
    uid: Option<u64>,
    track_type: Option<u64>,
    codec_id: Option<String>,
    codec_private: Option<Vec<u8>>,
    name: Option<String>,
    language: Option<String>,
    language_bcp47: Option<String>,
    default: bool,
    forced: bool,
    default_duration: Option<u64>,
    video: Vec<MatroskaSpec>,
    audio: Vec<MatroskaSpec>,
    block_addition_mappings: Vec<Vec<MatroskaSpec>>,
    /// The bytes header stripping removed from the start of each frame.
    stripped_header: Vec<u8>,
    /// The FourCC of an MPEG-4 track stored as Video for Windows does.
    fourcc: Option<String>,
}

impl Reader {
    fn warn(&mut self, warning: Warning) {
        self.warnings.push(warning);
    }

    fn info(&mut self, info: Vec<MatroskaSpec>) {
        for child in info {
            match child {
                MatroskaSpec::Title(title) => self.spec.name = Some(title),
                MatroskaSpec::MuxingApp(app) => self.muxing_app = app,
                _ => {},
            }
        }
    }

    fn track(&mut self, children: Vec<MatroskaSpec>) {
        // Matroska's defaults: FlagDefault 1, FlagForced 0.
        let mut entry = Entry {
            number: 0,
            uid: None,
            track_type: None,
            codec_id: None,
            codec_private: None,
            name: None,
            language: None,
            language_bcp47: None,
            default: true,
            forced: false,
            default_duration: None,
            video: Vec::new(),
            audio: Vec::new(),
            block_addition_mappings: Vec::new(),
            stripped_header: Vec::new(),
            fourcc: None,
        };
        for child in children {
            match child {
                MatroskaSpec::TrackNumber(number) => entry.number = number,
                MatroskaSpec::TrackUID(uid) => entry.uid = Some(uid),
                MatroskaSpec::TrackType(track_type) => {
                    entry.track_type = Some(track_type);
                },
                MatroskaSpec::CodecID(codec_id) => {
                    entry.codec_id = Some(codec_id);
                },
                MatroskaSpec::CodecPrivate(private) => {
                    entry.codec_private = Some(private);
                },
                MatroskaSpec::Name(name) => entry.name = Some(name),
                MatroskaSpec::Language(language) => {
                    entry.language = Some(language);
                },
                MatroskaSpec::LanguageIETF(language) => {
                    entry.language_bcp47 = Some(language);
                },
                MatroskaSpec::FlagDefault(flag) => entry.default = flag != 0,
                MatroskaSpec::FlagForced(flag) => entry.forced = flag != 0,
                MatroskaSpec::DefaultDuration(duration) => {
                    entry.default_duration = Some(duration);
                },
                MatroskaSpec::Video(video) => entry.video = children_of(video),
                MatroskaSpec::Audio(audio) => entry.audio = children_of(audio),
                MatroskaSpec::BlockAdditionMapping(mapping) => {
                    entry.block_addition_mappings.push(children_of(mapping));
                },
                MatroskaSpec::ContentEncodings(encodings) => {
                    entry.stripped_header = stripped_header(encodings);
                },
                _ => {},
            }
        }
        let track = entry.number;

        let Some(codec_id) = entry.codec_id.take() else {
            self.warn(Warning::NoCodecId { track });
            return;
        };
        let codec = if codec_id == crate::codec::VFW_CODEC_ID {
            // Video for Windows names the codec by its FourCC.
            let fourcc = vfw_fourcc(entry.codec_private.as_deref());
            match fourcc {
                Some(fourcc)
                    if crate::codec::MPEG4_FOURCCS
                        .contains(&fourcc.as_str()) =>
                {
                    entry.fourcc = Some(fourcc);
                    Codec::Mpeg4
                },
                _ => {
                    let fourcc = fourcc.as_deref().unwrap_or("no FourCC");
                    self.warn(Warning::UnknownCodec {
                        track,
                        codec_id: format!("{codec_id} ({fourcc})"),
                    });
                    return;
                },
            }
        } else if let Some(codec) = Codec::from_codec_id(&codec_id) {
            codec
        } else {
            self.warn(Warning::UnknownCodec { track, codec_id });
            return;
        };
        // Matroska's TrackType: 1 video, 2 audio, 17 subtitle.
        let kind = match entry.track_type {
            Some(1) => TrackKind::Video,
            Some(2) => TrackKind::Audio,
            Some(17) => TrackKind::Subtitle,
            Some(track_type) => {
                self.warn(Warning::TrackType { track, track_type });
                return;
            },
            None => {
                self.warn(Warning::NoTrackType { track });
                return;
            },
        };
        if codec.kind() != kind {
            self.warn(Warning::WrongKind {
                track,
                kind,
                codec,
                codec_id,
            });
            return;
        }

        // Matroska's default track language is English.
        let language = entry.language_bcp47.take().or(entry.language.take());
        let lang = language_name(language.as_deref().unwrap_or("eng"))
            .unwrap_or_else(|(language, source)| {
                self.warn(Warning::TrackLanguage {
                    track,
                    language,
                    source,
                });
                Language::UNDETERMINED.spec_name().to_owned()
            });
        self.spec.track_order.push(kind);
        let index = match kind {
            TrackKind::Video => {
                let video = self.video(track, codec, &entry, lang);
                self.spec.video.push(video);
                self.spec.video.len() - 1
            },
            TrackKind::Audio => {
                let audio = self.audio(track, codec, &entry, lang);
                self.spec.audio.push(audio);
                self.spec.audio.len() - 1
            },
            TrackKind::Subtitle => {
                self.spec.subtitle.push(spec::Subtitle {
                    codec,
                    name: entry.name,
                    lang: Some(lang),
                    default: Some(entry.default),
                    forced: Some(entry.forced),
                    tags: Tags::new(),
                });
                self.spec.subtitle.len() - 1
            },
        };
        if let Some(uid) = entry.uid {
            self.tracks.insert(uid, (kind, index));
        }
    }

    fn video(
        &mut self,
        track: u64,
        codec: Codec,
        entry: &Entry,
        lang: String,
    ) -> spec::Video {
        let mut width = None;
        let mut height = None;
        let mut colour = Vec::new();
        for child in &entry.video {
            match child {
                MatroskaSpec::PixelWidth(pixels) => width = Some(*pixels),
                MatroskaSpec::PixelHeight(pixels) => height = Some(*pixels),
                MatroskaSpec::Colour(master) => {
                    colour = children_of(master.clone());
                },
                _ => {},
            }
        }
        // Matroska's `Colour` overrides the bitstream's own, as in players;
        // 2 is unspecified in both, the same as leaving it out.
        let params = self.params(track, codec, entry);
        let mut matrix = params.colour.matrix_coefficients;
        let mut transfer = params.colour.transfer_characteristics;
        for child in colour {
            match child {
                MatroskaSpec::MatrixCoefficients(code) if code != 2 => {
                    matrix = Some(code);
                },
                MatroskaSpec::TransferCharacteristics(code) if code != 2 => {
                    transfer = Some(code);
                },
                _ => {},
            }
        }
        if params.colour.missing && matrix.is_none() && transfer.is_none() {
            self.warn(Warning::NoColour { track });
        }
        let colour_space = match matrix {
            Some(code) => ColourSpace::from_matrix_coefficients(code)
                .unwrap_or_else(|| {
                    self.warn(Warning::MatrixCoefficients { track, code });
                    ColourSpace::default()
                }),
            None => ColourSpace::default(),
        };
        let colour_transfer = transfer.and_then(|code| {
            let transfer = ColourTransfer::from_transfer_characteristics(code);
            if transfer.is_none() {
                self.warn(Warning::TransferCharacteristics { track, code });
            }
            transfer
        });

        let mut dv_profile = None;
        for mapping in &entry.block_addition_mappings {
            dv_profile =
                dv_profile.or_else(|| self.dolby_vision(track, mapping));
        }

        let frame_rate = match entry.default_duration {
            Some(ns) => {
                FrameRate::from_frame_duration_ns(ns).unwrap_or_else(|| {
                    self.warn(Warning::FrameDuration { track, ns });
                    FrameRate::default()
                })
            },
            None => FrameRate::default(),
        };

        spec::Video {
            codec,
            name: entry.name.clone(),
            lang: Some(lang),
            default: Some(entry.default),
            forced: Some(entry.forced),
            tags: Tags::new(),
            profile: params.profile.map(str::to_owned),
            tier: params.tier,
            level: params.level.map(str::to_owned),
            width: Some(self.dimension(track, "width", width, defaults::WIDTH)),
            height: Some(self.dimension(
                track,
                "height",
                height,
                defaults::HEIGHT,
            )),
            colour_space: Some(colour_space),
            colour_transfer,
            dv_profile,
            hdr10_plus: params.hdr10_plus,
            fourcc: entry.fourcc.clone(),
            frame_rate: Some(frame_rate),
        }
    }

    /// The codec's parameters, as far as they can be read.
    fn params(
        &mut self,
        track: u64,
        codec: Codec,
        entry: &Entry,
    ) -> ReadParams {
        let Some(implementation) = codecs::implementation(codec) else {
            return ReadParams::default();
        };
        let first_frame = self
            .first_frames
            .get(&entry.number)
            .map(|frame| [&entry.stripped_header[..], frame].concat());
        let stored = Stored {
            codec_private: entry.codec_private.as_deref(),
            first_frame: first_frame.as_deref(),
        };
        let mut warnings = Vec::new();
        let params = implementation.read_params(stored, &mut warnings);
        for source in warnings {
            self.warn(Warning::Params { track, source });
        }
        params
    }

    /// A picture dimension, or the default if it's missing or too large.
    fn dimension(
        &mut self,
        track: u64,
        dimension: &'static str,
        pixels: Option<u64>,
        default: u32,
    ) -> u32 {
        match pixels.map(|pixels| (pixels, u32::try_from(pixels))) {
            Some((_, Ok(pixels))) => pixels,
            Some((pixels, Err(_))) => {
                self.warn(Warning::DimensionTooLarge {
                    track,
                    dimension,
                    pixels,
                });
                default
            },
            None => {
                self.warn(Warning::NoDimension { track, dimension });
                default
            },
        }
    }

    /// The Dolby Vision profile a block addition mapping gives, if it's a
    /// Dolby Vision configuration record.
    fn dolby_vision(
        &mut self,
        track: u64,
        mapping: &[MatroskaSpec],
    ) -> Option<spec::DvProfile> {
        let mut block_add_id_type = 0;
        let mut record: &[u8] = &[];
        for child in mapping {
            match child {
                MatroskaSpec::BlockAddIDType(value) => {
                    block_add_id_type = *value;
                },
                MatroskaSpec::BlockAddIDExtraData(data) => record = data,
                _ => {},
            }
        }
        if !dolby_vision::is_configuration(block_add_id_type) {
            self.warn(Warning::BlockAdditions {
                track,
                block_add_id_type,
            });
            return None;
        }
        dolby_vision::profile(record)
            .map_err(|source| {
                self.warn(Warning::DolbyVision { track, source });
            })
            .ok()
    }

    fn audio(
        &mut self,
        track: u64,
        codec: Codec,
        entry: &Entry,
        lang: String,
    ) -> spec::Audio {
        // Matroska's default channel count.
        let mut channels = 1;
        for child in &entry.audio {
            if let MatroskaSpec::Channels(count) = child {
                channels = *count;
            }
        }
        let channels = match u8::try_from(channels) {
            Ok(channels) => Some(channels),
            Err(_) => {
                self.warn(Warning::Channels { track, channels });
                None
            },
        };
        let layout = match self.params(track, codec, entry).channel_layout {
            Some(layout) => {
                if let Some(channels) =
                    channels.filter(|&channels| channels != layout.channels())
                {
                    self.warn(Warning::LayoutChannels {
                        track,
                        layout,
                        channels,
                    });
                }
                Some(layout)
            },
            None => channels.and_then(|channels| {
                let layout = codecs::layout_for_channels(codec, channels);
                if layout.is_none() {
                    self.warn(Warning::NoLayout {
                        track,
                        codec,
                        channels,
                    });
                }
                layout
            }),
        };
        spec::Audio {
            codec,
            name: entry.name.clone(),
            lang: Some(lang),
            default: Some(entry.default),
            forced: Some(entry.forced),
            tags: Tags::new(),
            channel_layout: layout,
        }
    }

    fn tag(&mut self, children: Vec<MatroskaSpec>) {
        let mut track_uids = Vec::new();
        let mut other_target = false;
        let mut simple_tags = Vec::new();
        for child in children {
            match child {
                MatroskaSpec::Targets(targets) => {
                    for target in children_of(targets) {
                        match target {
                            MatroskaSpec::TagTrackUID(uid) => {
                                track_uids.push(uid);
                            },
                            MatroskaSpec::TagEditionUID(uid)
                            | MatroskaSpec::TagChapterUID(uid)
                            | MatroskaSpec::TagAttachmentUID(uid) => {
                                // 0 means no target.
                                other_target |= uid != 0;
                            },
                            _ => {},
                        }
                    }
                },
                MatroskaSpec::SimpleTag(simple) => {
                    simple_tags.push(children_of(simple));
                },
                _ => {},
            }
        }
        if other_target {
            self.warn(Warning::TagTarget);
            return;
        }
        // A track UID of 0 means no track: the tags are the file's.
        track_uids.retain(|&uid| uid != 0);
        if self.options.skip_statistics {
            self.skip_statistics(&mut simple_tags, track_uids.is_empty());
        }
        let tags: Vec<_> = simple_tags
            .into_iter()
            .filter_map(|simple| self.simple_tag(simple))
            .collect();
        if track_uids.is_empty() {
            let mut spec_tags = std::mem::take(&mut self.spec.tags);
            self.add_tags(&mut spec_tags, &tags);
            self.spec.tags = spec_tags;
        }
        for uid in track_uids {
            let Some(&(kind, index)) = self.tracks.get(&uid) else {
                self.warn(Warning::TagTrack { uid });
                continue;
            };
            let mut spec_tags = std::mem::take(self.track_tags(kind, index));
            self.add_tags(&mut spec_tags, &tags);
            *self.track_tags(kind, index) = spec_tags;
        }
    }

    /// Leaves out the tags a muxer added on its own from one `Tag`'s
    /// `SimpleTag`s.
    fn skip_statistics(
        &self,
        simple_tags: &mut Vec<Vec<MatroskaSpec>>,
        file: bool,
    ) {
        let name = |simple: &[MatroskaSpec]| {
            simple.iter().find_map(|child| match child {
                MatroskaSpec::TagName(name) => Some(name.clone()),
                _ => None,
            })
        };
        let value = |simple: &[MatroskaSpec]| {
            simple.iter().find_map(|child| match child {
                MatroskaSpec::TagString(value) => Some(value.clone()),
                _ => None,
            })
        };
        // mkvmerge lists its statistics tags in `_STATISTICS_TAGS`.
        let listed = simple_tags
            .iter()
            .find(|simple| name(simple).as_deref() == Some("_STATISTICS_TAGS"))
            .and_then(|simple| value(simple))
            .unwrap_or_default();
        let listed: Vec<_> = listed.split_whitespace().collect();
        let ffmpeg = self.muxing_app.starts_with("Lavf");
        simple_tags.retain(|simple| {
            let name = name(simple).unwrap_or_default();
            let mkvmerge =
                name.starts_with("_STATISTICS_") || listed.contains(&&*name);
            let ffmpeg =
                ffmpeg && (name == "ENCODER" || (name == "DURATION" && !file));
            !mkvmerge && !ffmpeg
        });
    }

    /// One `SimpleTag`, if a spec can hold it.
    fn simple_tag(&mut self, children: Vec<MatroskaSpec>) -> Option<Tag> {
        let mut name = String::new();
        let mut value = None;
        let mut binary = false;
        let mut nested = false;
        let mut language = None;
        let mut language_bcp47 = None;
        for child in children {
            match child {
                MatroskaSpec::TagName(text) => name = text,
                MatroskaSpec::TagString(text) => value = Some(text),
                MatroskaSpec::TagBinary(_) => binary = true,
                MatroskaSpec::TagLanguage(text) => language = Some(text),
                MatroskaSpec::TagLanguageIETF(text) => {
                    language_bcp47 = Some(text);
                },
                MatroskaSpec::SimpleTag(_) => nested = true,
                _ => {},
            }
        }
        if nested {
            self.warn(Warning::NestedTags { tag: name.clone() });
        }
        if binary && value.is_none() {
            self.warn(Warning::BinaryTag { tag: name });
            return None;
        }
        if name.is_empty() {
            self.warn(Warning::UnnamedTag);
            return None;
        }
        // Matroska's default tag language is undetermined.
        let language = language_bcp47.or(language);
        let lang = language
            .as_deref()
            .unwrap_or(defaults::LANGUAGE)
            .parse()
            .unwrap_or_else(|source| {
                self.warn(Warning::TagLanguage {
                    tag: name.clone(),
                    language: language.unwrap_or_default(),
                    source,
                });
                Language::UNDETERMINED
            });
        Some(Tag {
            name,
            value: value.unwrap_or_default(),
            lang,
        })
    }

    /// Adds tags to a spec's tags, leaving out any whose key is taken.
    fn add_tags(&mut self, spec_tags: &mut Tags, tags: &[Tag]) {
        for tag in tags {
            let (key, value): (String, TagValue) = tags::spec_entry(tag);
            if spec_tags.contains_key(&key) {
                self.warn(Warning::DuplicateTag { key: key.clone() });
            }
            spec_tags.insert(key, value);
        }
    }

    /// A spec track's tags.
    fn track_tags(&mut self, kind: TrackKind, index: usize) -> &mut Tags {
        match kind {
            TrackKind::Video => &mut self.spec.video[index].tags,
            TrackKind::Audio => &mut self.spec.audio[index].tags,
            TrackKind::Subtitle => &mut self.spec.subtitle[index].tags,
        }
    }

    fn attachment(&mut self, children: Vec<MatroskaSpec>) {
        let mut name = None;
        let mut content_type = None;
        for child in children {
            match child {
                MatroskaSpec::FileName(text) => name = Some(text),
                MatroskaSpec::FileMimeType(text) => content_type = Some(text),
                _ => {},
            }
        }
        match (name, content_type) {
            (Some(name), Some(content_type)) => {
                self.spec
                    .attachment
                    .push(spec::Attachment { name, content_type });
            },
            (name, _) => self.warn(Warning::Attachment { name }),
        }
    }

    fn finish(mut self) -> Reading {
        // The default order needn't be given.
        if self.spec.track_order == self.spec.default_track_order() {
            self.spec.track_order.clear();
        }
        Reading {
            spec: self.spec,
            warnings: self.warnings,
        }
    }
}

/// The bytes a track's header stripping removed from each frame (Matroska's
/// `ContentCompAlgo` 3), which mkvmerge once used for AC-3 and MP3.
fn stripped_header(encodings: Master<MatroskaSpec>) -> Vec<u8> {
    let mut stripped = Vec::new();
    for encoding in children_of(encodings) {
        let MatroskaSpec::ContentEncoding(encoding) = encoding else {
            continue;
        };
        for child in children_of(encoding) {
            let MatroskaSpec::ContentCompression(compression) = child else {
                continue;
            };
            let mut algorithm = 0;
            let mut settings = Vec::new();
            for child in children_of(compression) {
                match child {
                    MatroskaSpec::ContentCompAlgo(value) => algorithm = value,
                    MatroskaSpec::ContentCompSettings(value) => {
                        settings = value
                    },
                    _ => {},
                }
            }
            if algorithm == 3 {
                stripped.extend(settings);
            }
        }
    }
    stripped
}

/// A track language's spec name, or the language and why it isn't valid.
/// A Video for Windows `CodecPrivate`'s FourCC: its `BITMAPINFOHEADER`'s
/// `biCompression`, if it's printable.
fn vfw_fourcc(codec_private: Option<&[u8]>) -> Option<String> {
    let fourcc = codec_private?.get(16..20)?;
    fourcc
        .iter()
        .all(u8::is_ascii_graphic)
        .then(|| String::from_utf8_lossy(fourcc).into_owned())
}

fn language_name(language: &str) -> Result<String, (String, LanguageError)> {
    language
        .parse::<Language>()
        .map(|lang| lang.spec_name().to_owned())
        .map_err(|source| (language.to_owned(), source))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use webm_iterable::{WebmWriter, WriteOptions};

    use super::*;
    use crate::build;

    fn spec(toml: &str) -> Spec {
        Spec::from_toml(toml).unwrap()
    }

    fn read_bytes(bytes: &[u8]) -> Reading {
        read(Cursor::new(bytes), Options::default()).unwrap()
    }

    /// Builds a spec, reads the file back, and checks that the spec read
    /// builds the same bytes.
    fn round_trip(toml: &str) -> Spec {
        let bytes = build(&spec(toml)).unwrap();
        let reading = read_bytes(&bytes);
        assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
        assert_eq!(build(&reading.spec).unwrap(), bytes, "{toml}");
        reading.spec
    }

    #[test]
    fn the_spec_example_reads_back_as_written() {
        let toml = r#"
            name = "Test file"
            tags = { "ARTIST-eng" = "x", COMMENT = "c", "MY-TAG" = { value = "y", lang = "pt-BR" } }

            [[video]]
            name = "foo"
            codec = "hevc"
            tags = { "TITLE-jpn" = "t" }

            [[audio]]
            name = "bar"
            lang = "jpn"
            codec = "opus"

            [[subtitle]]
            name = "Dialogue"
            lang = "enm"
            codec = "ass"

            [[attachment]]
            name = "MyFont.ttf"
            content_type = "font/ttf"
        "#;
        insta::assert_snapshot!(round_trip(toml).to_toml().unwrap());
    }

    #[test]
    fn track_settings_read_back() {
        let toml = r#"
            [[video]]
            codec = "avc"
            width = 330
            height = 250
            colour_space = "bt709"
            colour_transfer = "bt709"
            frame_rate = "60000/1001"

            [[video]]
            codec = "hevc"
            default = true
            forced = true
            lang = "pt-BR"
            colour_space = "bt2020nc"
            colour_transfer = "pq"
            dv_profile = 8.1
            frame_rate = "60000/1001"

            [[audio]]
            codec = "flac"
            channel_layout = "5.1"

            [[audio]]
            codec = "mp3"
            channel_layout = "1.0"
            default = true

            [[subtitle]]
            codec = "srt"
            default = true
        "#;
        insta::assert_snapshot!(round_trip(toml).to_toml().unwrap());
    }

    #[test]
    fn the_first_video_track_can_be_not_default() {
        let read = round_trip("[[video]]\ncodec = \"av1\"\ndefault = false\n");
        assert_eq!(read.video[0].default, Some(false));
    }

    #[test]
    fn defaults_are_written_explicitly() {
        let read = round_trip("[[video]]\ncodec = \"avc\"\n");
        insta::assert_snapshot!(read.to_toml().unwrap(), @r#"
        [[video]]
        codec = "avc"
        lang = "und"
        default = true
        forced = false
        profile = "high"
        level = "4"
        width = 1920
        height = 1080
        colour_space = "yuv"
        frame_rate = "24000/1001"
        "#);
    }

    #[test]
    fn languages_are_normalised() {
        let read = round_trip(
            "[[video]]\ncodec = \"avc\"\nlang = \"ja\"\n[[subtitle]]\ncodec = \
             \"srt\"\nlang = \"ger\"\n",
        );
        assert_eq!(read.video[0].lang.as_deref(), Some("jpn"));
        assert_eq!(read.subtitle[0].lang.as_deref(), Some("ger"));
    }

    /// The bytes of a file built from a spec, with one string replaced by
    /// another of the same length.
    fn patched(toml: &str, from: &[u8], to: &[u8]) -> Vec<u8> {
        let mut bytes = build(&spec(toml)).unwrap();
        let at = bytes
            .windows(from.len())
            .position(|window| window == from)
            .unwrap();
        bytes[at..at + to.len()].copy_from_slice(to);
        bytes
    }

    #[test]
    fn tracks_with_unknown_codecs_are_left_out() {
        let bytes = patched(
            "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \"opus\"\n",
            b"A_OPUS",
            b"A_OPUX",
        );
        let reading = read_bytes(&bytes);
        assert!(reading.spec.audio.is_empty());
        assert!(matches!(
            &reading.warnings[..],
            [Warning::UnknownCodec { track: 2, codec_id }] if codec_id == "A_OPUX"
        ));
    }

    #[test]
    fn invalid_languages_read_as_undetermined() {
        let bytes = patched(
            "[[video]]\ncodec = \"avc\"\nlang = \"fre\"\n",
            b"fre",
            b"f1e",
        );
        let reading = read_bytes(&bytes);
        assert_eq!(reading.spec.video[0].lang.as_deref(), Some("und"));
        assert!(matches!(
            &reading.warnings[..],
            [Warning::TrackLanguage { track: 1, language, .. }] if language == "f1e"
        ));
    }

    #[test]
    fn colours_without_a_spec_name_are_left_out() {
        // Matrix coefficients 1 (BT.709) patched to 4 (FCC).
        let bytes = patched(
            "[[video]]\ncodec = \"avc\"\ncolour_space = \"bt709\"\n",
            &[0x55, 0xB1, 0x81, 1],
            &[0x55, 0xB1, 0x81, 4],
        );
        let reading = read_bytes(&bytes);
        assert_eq!(reading.spec.video[0].colour_space, Some(ColourSpace::Yuv));
        assert!(matches!(&reading.warnings[..], [
            Warning::MatrixCoefficients { track: 1, code: 4 }
        ]));
    }

    #[test]
    fn pal_colour_reads_back() {
        let spec = round_trip(
            "[[video]]\ncodec = \"avc\"\ncolour_space = \
             \"bt470bg\"\ncolour_transfer = \"bt470bg\"\n",
        );
        assert_eq!(spec.video[0].colour_space, Some(ColourSpace::Bt470bg));
        assert_eq!(
            spec.video[0].colour_transfer,
            Some(ColourTransfer::Bt470bg)
        );
    }

    #[test]
    fn metadata_after_unknown_size_clusters_is_read() {
        let toml = r#"
            name = "T"
            tags = { COMMENT = "c" }
            [[video]]
            codec = "avc"
        "#;
        let bytes = build(&spec(toml)).unwrap();
        let whole = |tag: fn(Master<MatroskaSpec>) -> MatroskaSpec| {
            WebmIterator::new(&bytes[..], &[tag(Master::Start)])
                .map(Result::unwrap)
                .find(|element| element.get_id() == tag(Master::Start).get_id())
                .unwrap()
        };
        // As a live stream: the segment and cluster have unknown sizes, and
        // the metadata comes after the cluster.
        let mut live = Vec::new();
        let mut writer = WebmWriter::new(&mut live);
        let unknown = WriteOptions::is_unknown_sized_element;
        writer.write(&whole(MatroskaSpec::Ebml)).unwrap();
        writer
            .write_advanced(&MatroskaSpec::Segment(Master::Start), unknown())
            .unwrap();
        writer
            .write_advanced(&MatroskaSpec::Cluster(Master::Start), unknown())
            .unwrap();
        for child in children_of(match whole(MatroskaSpec::Cluster) {
            MatroskaSpec::Cluster(cluster) => cluster,
            _ => unreachable!(),
        }) {
            writer.write(&child).unwrap();
        }
        writer.write(&MatroskaSpec::Cluster(Master::End)).unwrap();
        for tag in
            [MatroskaSpec::Info, MatroskaSpec::Tracks, MatroskaSpec::Tags]
        {
            writer.write(&whole(tag)).unwrap();
        }
        writer.flush().unwrap();
        drop(writer);
        // The cluster's ID, then an 8-byte unknown size.
        let cluster = [0x1F, 0x43, 0xB6, 0x75, 0x01, 0xFF, 0xFF, 0xFF];
        assert!(live.windows(8).any(|window| window == cluster));
        let (live, original) = (read_bytes(&live), read_bytes(&bytes));
        assert!(live.warnings.is_empty(), "{:?}", live.warnings);
        assert_eq!(live.spec, original.spec);
    }

    /// The bytes of each of a file's top-level elements, by ID: the EBML
    /// header, then the segment's children.
    fn top_level(bytes: &[u8]) -> HashMap<u64, Vec<u8>> {
        let mut file = Cursor::new(bytes);
        let mut elements = HashMap::new();
        let segment = id(&MatroskaSpec::Segment(Master::Start));
        while let Some(header) = header(&mut file).unwrap() {
            if header.id == segment {
                continue;
            }
            let start = file.position() as usize - header.raw.len();
            let end = file.position() as usize + header.size.unwrap() as usize;
            elements.insert(header.id, bytes[start..end].to_vec());
            file.set_position(end as u64);
        }
        elements
    }

    /// An element with a one-byte size.
    fn element(id: u64, content: &[u8]) -> Vec<u8> {
        let id = id.to_be_bytes().into_iter().skip_while(|&b| b == 0);
        let size = u8::try_from(content.len()).unwrap();
        assert!(size < 0x7F);
        [id.collect(), vec![0x80 | size], content.to_vec()].concat()
    }

    /// A `SeekHead` listing elements by ID and position. Positions are
    /// written in 8 bytes, so its size doesn't depend on them.
    fn seek_head(entries: &[(u64, u64)]) -> Vec<u8> {
        let seek = |&(listed, at): &(u64, u64)| {
            let listed =
                listed.to_be_bytes().into_iter().skip_while(|&b| b == 0);
            element(
                0x4DBB,
                &[
                    element(0x53AB, &listed.collect::<Vec<_>>()),
                    element(0x53AC, &at.to_be_bytes()),
                ]
                .concat(),
            )
        };
        element(
            id(&MatroskaSpec::SeekHead(Master::Start)),
            &entries.iter().flat_map(seek).collect::<Vec<_>>(),
        )
    }

    #[test]
    fn metadata_listed_in_seek_heads_is_read_without_walking_clusters() {
        let toml = r#"
            name = "T"
            tags = { COMMENT = "c" }
            [[video]]
            codec = "avc"
        "#;
        let bytes = build(&spec(toml)).unwrap();
        let elements = top_level(&bytes);
        let of = |tag: fn(Master<MatroskaSpec>) -> MatroskaSpec| {
            tag(Master::Start).get_id()
        };
        let part = |tag| elements[&of(tag)].clone();
        // A Void claiming 64 GiB: walking past it runs off the end of the
        // file, so what comes after it can only be found through a SeekHead.
        let void = [0xEC, 0x01, 0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00];
        let middle = [
            part(MatroskaSpec::Info),
            part(MatroskaSpec::Tracks),
            part(MatroskaSpec::Cluster),
            void.to_vec(),
        ]
        .concat();

        // The first SeekHead lists the second, after the void, which lists
        // the tags. The first also has an out-of-date entry, naming
        // attachments where the info is. Positions count from the segment's
        // content.
        let first_len = seek_head(&[
            (of(MatroskaSpec::SeekHead), 0),
            (of(MatroskaSpec::Attachments), 0),
        ])
        .len() as u64;
        let second_at = first_len + middle.len() as u64;
        let first = seek_head(&[
            (of(MatroskaSpec::SeekHead), second_at),
            (of(MatroskaSpec::Attachments), first_len),
        ]);
        let second_len = seek_head(&[(of(MatroskaSpec::Tags), 0)]).len() as u64;
        let second =
            seek_head(&[(of(MatroskaSpec::Tags), second_at + second_len)]);
        // The segment has an unknown size, so it runs to the end of the
        // file.
        let segment = [
            0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF,
        ];
        let file = [
            part(MatroskaSpec::Ebml),
            segment.to_vec(),
            first,
            middle,
            second,
            part(MatroskaSpec::Tags),
        ]
        .concat();

        let reading = read_bytes(&file);
        assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
        assert_eq!(reading.spec, read_bytes(&bytes).spec);
    }

    /// A file built from `toml`, with each element passed through `edit`.
    fn rewritten(
        toml: &str,
        edit: impl Fn(MatroskaSpec) -> MatroskaSpec,
    ) -> Vec<u8> {
        let bytes = build(&spec(toml)).unwrap();
        let mut file = Vec::new();
        let mut writer = WebmWriter::new(&mut file);
        for tag in WebmIterator::new(&bytes[..], &[]) {
            writer.write(&edit(tag.unwrap())).unwrap();
        }
        writer.flush().unwrap();
        drop(writer);
        file
    }

    /// A file built from `toml`, with its `CodecPrivate` replaced.
    fn with_codec_private(toml: &str, codec_private: &str) -> Vec<u8> {
        let codec_private = crate::codecs::fixtures::from_hex(codec_private);
        rewritten(toml, |tag| match tag {
            MatroskaSpec::CodecPrivate(_) => {
                MatroskaSpec::CodecPrivate(codec_private.clone())
            },
            tag => tag,
        })
    }

    #[test]
    fn of_duplicate_tags_the_last_is_kept() {
        let toml = r#"
            tags = { TITLE = "first", OTHER = "last" }
            [[video]]
            codec = "avc"
        "#;
        let bytes = rewritten(toml, |tag| match tag {
            MatroskaSpec::TagName(name) if name == "OTHER" => {
                MatroskaSpec::TagName("TITLE".to_owned())
            },
            tag => tag,
        });
        let reading = read_bytes(&bytes);
        assert!(
            matches!(
                &reading.warnings[..],
                [Warning::DuplicateTag { key }] if key == "TITLE"
            ),
            "{:?}",
            reading.warnings
        );
        assert_eq!(
            reading.spec.tags.get("TITLE"),
            Some(&TagValue::Text("last".to_owned()))
        );
    }

    #[test]
    fn vfw_mpeg4_reads_back() {
        let spec =
            round_trip("[[video]]\ncodec = \"mpeg4\"\nfourcc = \"XVID\"\n");
        assert_eq!(spec.video[0].codec, Codec::Mpeg4);
        assert_eq!(spec.video[0].fourcc.as_deref(), Some("XVID"));
        // Stored natively, there's no FourCC to write.
        let spec = round_trip("[[video]]\ncodec = \"mpeg4\"\n");
        assert_eq!(spec.video[0].fourcc, None);
        assert!(!spec.to_toml().unwrap().contains("fourcc"));
    }

    #[test]
    fn other_vfw_codecs_are_left_out() {
        // DivX 3 is MS MPEG-4 v3, not MPEG-4 Part 2.
        let bytes = patched(
            "[[video]]\ncodec = \"mpeg4\"\nfourcc = \
             \"XVID\"\n[[video]]\ncodec = \"avc\"\n",
            b"XVID",
            b"DIV3",
        );
        let reading = read_bytes(&bytes);
        assert!(
            matches!(
                &reading.warnings[..],
                [Warning::UnknownCodec { track: 1, codec_id }]
                    if codec_id == "V_MS/VFW/FOURCC (DIV3)"
            ),
            "{:?}",
            reading.warnings
        );
        assert_eq!(reading.spec.video.len(), 1);
    }

    #[test]
    fn mp2_reads_back() {
        for layout in ["1.0", "2.0"] {
            let spec = round_trip(&format!(
                "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \
                 \"mp2\"\nchannel_layout = \"{layout}\"\n"
            ));
            assert_eq!(spec.audio[0].codec, Codec::Mp2);
            assert_eq!(
                spec.audio[0].channel_layout.map(ChannelLayout::name),
                Some(layout)
            );
        }
    }

    #[test]
    fn dvb_subtitles_read_back() {
        let spec = round_trip(
            "[[video]]\ncodec = \"avc\"\n[[subtitle]]\ncodec = \"dvbsub\"\n",
        );
        assert_eq!(spec.subtitle[0].codec, Codec::DvbSub);
    }

    #[test]
    fn mpeg2_reads_back() {
        let spec = round_trip(
            "[[video]]\ncodec = \"mpeg2\"\nwidth = 720\nheight = \
             576\nframe_rate = 25\n",
        );
        assert_eq!(spec.video[0].codec, Codec::Mpeg2);
    }

    #[test]
    fn ssa_reads_back() {
        let spec = round_trip(
            "[[video]]\ncodec = \"avc\"\n[[subtitle]]\ncodec = \"ssa\"\n",
        );
        assert_eq!(spec.subtitle[0].codec, Codec::Ssa);
    }

    #[test]
    fn hdr10_plus_reads_back() {
        let spec = round_trip(
            "[[video]]\ncodec = \"hevc\"\nprofile = \"main10\"\nhdr10_plus = \
             true\n",
        );
        assert!(spec.video[0].hdr10_plus);
        let spec =
            round_trip("[[video]]\ncodec = \"av1\"\nhdr10_plus = true\n");
        assert!(spec.video[0].hdr10_plus);
        // Without it, it's left out of the spec.
        for codec in ["hevc", "av1"] {
            let spec = round_trip(&format!("[[video]]\ncodec = \"{codec}\"\n"));
            assert!(!spec.video[0].hdr10_plus, "{codec}");
            assert!(!spec.to_toml().unwrap().contains("hdr10_plus"), "{codec}");
        }
    }

    #[test]
    fn track_order_reads_back() {
        let spec = round_trip(
            "[[audio]]\ncodec = \"opus\"\n[[video]]\ncodec = \
             \"avc\"\n[[subtitle]]\ncodec = \"srt\"\n",
        );
        assert_eq!(spec.track_order, [
            TrackKind::Audio,
            TrackKind::Video,
            TrackKind::Subtitle
        ]);
    }

    #[test]
    fn unnamed_tags_are_left_out() {
        let toml = r#"
            [[video]]
            codec = "avc"
            tags = { EMPTY = "x", KEPT = "y" }
        "#;
        let bytes = rewritten(toml, |tag| match tag {
            MatroskaSpec::TagName(name) if name == "EMPTY" => {
                MatroskaSpec::TagName(String::new())
            },
            tag => tag,
        });
        let reading = read_bytes(&bytes);
        assert!(
            matches!(&reading.warnings[..], [Warning::UnnamedTag]),
            "{:?}",
            reading.warnings
        );
        let tags = &reading.spec.video[0].tags;
        assert_eq!(tags.keys().collect::<Vec<_>>(), ["KEPT"]);
        // The spec read builds.
        build(&reading.spec).unwrap();
    }

    #[test]
    fn colour_comes_from_the_bitstream_unless_matroska_gives_it() {
        use crate::codecs::fixtures::HVCC_BT2020_PQ;
        let video = |reading: Reading| reading.spec.video[0].clone();

        let plain = "[[video]]\ncodec = \"hevc\"\nprofile = \"main10\"\n";
        let reading = read_bytes(&with_codec_private(plain, HVCC_BT2020_PQ));
        assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
        let read = video(reading);
        assert_eq!(read.colour_space, Some(ColourSpace::Bt2020nc));
        assert_eq!(read.colour_transfer, Some(ColourTransfer::Pq));

        let tagged = format!(
            "{plain}colour_space = \"bt709\"\ncolour_transfer = \"bt709\"\n"
        );
        let read =
            video(read_bytes(&with_codec_private(&tagged, HVCC_BT2020_PQ)));
        assert_eq!(read.colour_space, Some(ColourSpace::Bt709));
        assert_eq!(read.colour_transfer, Some(ColourTransfer::Bt709));
    }

    #[test]
    fn colour_is_read_from_in_band_parameter_sets() {
        use crate::codecs::fixtures::{
            HVCC_NO_PARAMETER_SETS, from_hex, hevc_sps, length_prefixed,
        };
        let toml = "[[video]]\ncodec = \"hevc\"\nprofile = \"main10\"\n";
        let codec_private = from_hex(HVCC_NO_PARAMETER_SETS);
        let sps = length_prefixed(&[&hevc_sps()]);
        let bytes = rewritten(toml, |tag| match tag {
            MatroskaSpec::CodecPrivate(_) => {
                MatroskaSpec::CodecPrivate(codec_private.clone())
            },
            // The SPS goes before each frame's NAL units, after the block's
            // track number, timestamp and flags.
            MatroskaSpec::SimpleBlock(block) => MatroskaSpec::SimpleBlock(
                [&block[..4], &sps, &block[4..]].concat(),
            ),
            tag => tag,
        });
        let reading = read_bytes(&bytes);
        assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
        let video = &reading.spec.video[0];
        assert_eq!(video.colour_space, Some(ColourSpace::Bt2020nc));
        assert_eq!(video.colour_transfer, Some(ColourTransfer::Pq));
    }

    #[test]
    fn missing_parameter_sets_warn_only_without_matroska_colour() {
        use crate::codecs::fixtures::HVCC_NO_PARAMETER_SETS;
        let plain = "[[video]]\ncodec = \"hevc\"\nprofile = \"main10\"\n";
        let reading =
            read_bytes(&with_codec_private(plain, HVCC_NO_PARAMETER_SETS));
        assert!(
            matches!(&reading.warnings[..], [Warning::NoColour { track: 1 }]),
            "{:?}",
            reading.warnings
        );

        let tagged = format!("{plain}colour_space = \"bt2020nc\"\n");
        let reading =
            read_bytes(&with_codec_private(&tagged, HVCC_NO_PARAMETER_SETS));
        assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
        assert_eq!(
            reading.spec.video[0].colour_space,
            Some(ColourSpace::Bt2020nc)
        );
    }

    #[test]
    fn dolby_digital_layouts_come_from_the_first_frame() {
        for codec in ["ac3", "ddp"] {
            for layout in ["2.1", "3.0"] {
                let read = round_trip(&format!(
                    "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \
                     \"{codec}\"\nchannel_layout = \"{layout}\"\n"
                ));
                assert_eq!(
                    read.audio[0].channel_layout.map(ChannelLayout::name),
                    Some(layout)
                );
            }
        }
    }

    #[test]
    fn laced_blocks_give_their_first_frame() {
        // Track 1, timestamp 0, then the flags with the lacing in bits 1-2,
        // then three frames of 3, 2 and 1 bytes.
        let frames = [1, 2, 3, 4, 5, 6];
        let block = |lacing: u8, sizes: &[u8]| {
            let header = [0x81, 0, 0, lacing << 1, 2];
            MatroskaSpec::SimpleBlock([&header[..], sizes, &frames].concat())
        };
        // Xiph: 3 and 2. EBML: 3, then -1 as a signed vint (bias 63).
        for (lacing, sizes) in [(1, &[3, 2][..]), (3, &[0x83, 0xBE][..])] {
            assert_eq!(
                first_frame(block(lacing, sizes)),
                Some((1, vec![1, 2, 3])),
                "lacing {lacing}"
            );
        }
        // Fixed: three frames of 2 bytes.
        assert_eq!(first_frame(block(2, &[])), Some((1, vec![1, 2])));
        // No lacing: the whole block is one frame.
        let unlaced = MatroskaSpec::SimpleBlock(vec![0x82, 0, 0, 0x80, 9, 9]);
        assert_eq!(first_frame(unlaced), Some((2, vec![9, 9])));
    }

    #[test]
    fn stripped_headers_are_restored() {
        // As mkvmerge once wrote AC-3: each frame without its sync word,
        // which the track's header stripping restores.
        let toml = "[[video]]\ncodec = \"avc\"\n[[audio]]\ncodec = \
                    \"ac3\"\nchannel_layout = \"3.0\"\n";
        let bytes = build(&spec(toml)).unwrap();
        let mut stripped = Vec::new();
        let mut writer = WebmWriter::new(&mut stripped);
        for tag in WebmIterator::new(&bytes[..], &[
            MatroskaSpec::TrackEntry(Master::Start),
            MatroskaSpec::Cluster(Master::Start),
        ]) {
            let tag = match tag.unwrap() {
                MatroskaSpec::TrackEntry(Master::Full(mut children))
                    if children
                        .contains(&MatroskaSpec::CodecID("A_AC3".into())) =>
                {
                    let compression = vec![
                        MatroskaSpec::ContentCompAlgo(3),
                        MatroskaSpec::ContentCompSettings(vec![0x0B, 0x77]),
                    ];
                    children.push(MatroskaSpec::ContentEncodings(
                        Master::Full(vec![MatroskaSpec::ContentEncoding(
                            Master::Full(vec![
                                MatroskaSpec::ContentCompression(Master::Full(
                                    compression,
                                )),
                            ]),
                        )]),
                    ));
                    MatroskaSpec::TrackEntry(Master::Full(children))
                },
                MatroskaSpec::Cluster(Master::Full(children)) => {
                    let children =
                        children.into_iter().map(|child| match child {
                            // Track 2's blocks: the sync word follows the
                            // 4-byte block header.
                            MatroskaSpec::SimpleBlock(mut data)
                                if data[0] == 0x82 =>
                            {
                                assert_eq!(&data[4..6], [0x0B, 0x77]);
                                data.drain(4..6);
                                MatroskaSpec::SimpleBlock(data)
                            },
                            other => other,
                        });
                    MatroskaSpec::Cluster(Master::Full(children.collect()))
                },
                other => other,
            };
            writer.write(&tag).unwrap();
        }
        writer.flush().unwrap();
        drop(writer);
        let reading = read_bytes(&stripped);
        assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
        assert_eq!(
            reading.spec.audio[0].channel_layout,
            Some(ChannelLayout::Surround)
        );
    }

    /// Reads a file, leaving out statistics tags.
    fn read_skipping_statistics(bytes: &[u8]) -> Reading {
        let options = Options {
            skip_statistics: true,
        };
        read(Cursor::new(bytes), options).unwrap()
    }

    #[test]
    fn mkvmerge_statistics_can_be_left_out() {
        let toml = r#"
            [tags]
            COMMENT = "kept"
            [[video]]
            codec = "avc"
            [video.tags]
            TITLE = "kept"
            BPS = "47133"
            DURATION = "00:00:00.120000000"
            NUMBER_OF_FRAMES = "2"
            _STATISTICS_WRITING_APP = "mkvmerge"
            _STATISTICS_TAGS = "BPS DURATION NUMBER_OF_FRAMES"
        "#;
        let bytes = build(&spec(toml)).unwrap();
        assert_eq!(read_bytes(&bytes).spec.video[0].tags.len(), 6);
        let read = read_skipping_statistics(&bytes).spec;
        assert_eq!(read.tags.keys().collect::<Vec<_>>(), ["COMMENT"]);
        assert_eq!(read.video[0].tags.keys().collect::<Vec<_>>(), ["TITLE"]);
    }

    #[test]
    fn ffmpeg_statistics_can_be_left_out() {
        let toml = r#"
            [tags]
            ENCODER = "Lavf62.15.100"
            DURATION = "file durations are kept"
            [[video]]
            codec = "avc"
            [video.tags]
            TITLE = "kept"
            DURATION = "00:00:00.083000000"
        "#;
        // As if ffmpeg wrote it: its MuxingApp comes first.
        let bytes = patched(toml, b"mkvstub", b"Lavf621");
        let read = read_skipping_statistics(&bytes).spec;
        assert_eq!(read.tags.keys().collect::<Vec<_>>(), ["DURATION"]);
        assert_eq!(read.video[0].tags.keys().collect::<Vec<_>>(), ["TITLE"]);
        // Other muxers' tags of the same names are kept.
        let read = read_skipping_statistics(&build(&spec(toml)).unwrap()).spec;
        assert_eq!(read.tags.len(), 2);
        assert_eq!(read.video[0].tags.len(), 2);
    }

    #[test]
    fn files_that_arent_matroska_are_errors() {
        assert!(matches!(
            read(Cursor::new(b"RIFF....WAVE"), Options::default()),
            Err(ReadError::Header(_) | ReadError::NotEbml)
        ));
        assert!(matches!(
            read(Cursor::new(Vec::new()), Options::default()),
            Err(ReadError::NotEbml)
        ));
        let bytes =
            patched("[[video]]\ncodec = \"avc\"\n", b"matroska", b"matrixxx");
        assert!(matches!(
            read(Cursor::new(bytes), Options::default()),
            Err(ReadError::DocType(doc_type)) if doc_type == "matrixxx"
        ));
    }

    #[test]
    fn truncated_files_are_errors() {
        let bytes = build(&spec("[[video]]\ncodec = \"avc\"\n")).unwrap();
        // Cut inside Tracks.
        assert!(matches!(
            read(Cursor::new(&bytes[..80]), Options::default()),
            Err(ReadError::Truncated)
        ));
    }
}
