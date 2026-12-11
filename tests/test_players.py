"""Every generated file must load and play cleanly in ffmpeg, mpv and VLC,
and mkvmerge and ffprobe must read back what the spec says."""

import tomllib
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Literal

import pytest

from mkvstub import FPS_59_94, MkvBuilder, codec
from mkvstub.builder import ChannelLayout, ColourSpace, ColourTransfer
from players import (
    FFMPEG_UNRECOGNISED_CODEC_IDS,
    attachment_streams,
    ffmpeg_decode,
    ffmpeg_problems,
    ffmpeg_remux,
    ffprobe,
    mkv2toml,
    mkvmerge_identify,
    mkvmerge_remux,
    mpv,
    players_available,
    vlc,
    vlc_problems,
)

pytestmark = [
    pytest.mark.players,
    pytest.mark.skipif(
        not players_available(), reason="run `just fetch-players` first"
    ),
]

type Kind = Literal["video", "audio", "subtitle"]


@dataclass(frozen=True)
class Track:
    """What a track should read back as."""

    kind: Kind
    codec_id: str
    # None for codecs ffmpeg doesn't recognise.
    ffprobe_codec: str | None
    language: str = "und"
    bcp47: str | None = None
    name: str | None = None
    default: bool = False
    forced: bool = False
    # Tags as ffprobe names them: ffmpeg adds the language unless it's und.
    ffprobe_tags: dict[str, str] = field(default_factory=dict)
    # Other fields ffprobe reports for the stream, e.g. profile and size.
    ffprobe_fields: dict[str, object] = field(default_factory=dict)
    # Track properties mkvmerge reports, e.g. default_duration.
    mkvmerge_fields: dict[str, object] = field(default_factory=dict)
    # Whether each decoded frame carries Dolby Vision metadata (an RPU).
    dolby_vision_rpus: bool = False
    # Whether each decoded frame carries HDR10+ dynamic metadata.
    hdr10_plus: bool = False


@dataclass(frozen=True)
class Case:
    """A file to build and what it should read back as."""

    id: str
    build: Callable[[], MkvBuilder]
    tracks: list[Track]
    title: str | None = None
    # File tags as ffprobe names them.
    ffprobe_tags: dict[str, str] = field(default_factory=dict)
    # Attachment file names and content types.
    attachments: list[tuple[str, str]] = field(default_factory=list)


def video() -> MkvBuilder:
    """A builder with a small video track, which every file needs."""
    return MkvBuilder().video(codec=codec.AVC, width=16, height=16)


# How that video track reads back.
VIDEO = Track("video", "V_MPEG4/ISO/AVC", "h264", default=True)


def dolby_vision(
    profile: int, level: int, compatibility: int, *, el: bool = False
) -> list[dict[str, object]]:
    """ffprobe's side data for a Dolby Vision configuration record."""
    return [
        {
            "side_data_type": "DOVI configuration record",
            "dv_version_major": 1,
            "dv_version_minor": 0,
            "dv_profile": profile,
            "dv_level": level,
            "rpu_present_flag": 1,
            "el_present_flag": int(el),
            "bl_present_flag": 1,
            "dv_bl_signal_compatibility_id": compatibility,
            "dv_md_compression": "none",
        }
    ]


def dolby_vision_case(
    id: str,
    build: Callable[[], MkvBuilder],
    codec_id: str,
    ffprobe_codec: str,
    fields: dict[str, object],
    *,
    rpus: bool,
) -> Case:
    """A file with one Dolby Vision video track."""
    return Case(
        id=id,
        build=build,
        tracks=[
            Track(
                "video",
                codec_id,
                ffprobe_codec,
                default=True,
                ffprobe_fields=fields,
                dolby_vision_rpus=rpus,
            )
        ],
    )


def audio_cases(
    spec_codec: codec.AudioCodec,
    codec_id: str,
    ffprobe_codec: str,
    layouts: dict[ChannelLayout, str],
) -> list[Case]:
    """A case per channel layout, with the name ffmpeg reports for it. Layout
    names count speakers, and codecs place them differently, so ffmpeg's
    name for the same layout can differ by codec, e.g. `5.1(side)`."""
    return [
        Case(
            id=f"{spec_codec.spec_name}-{layout}",
            build=lambda layout=layout: video().audio(
                codec=spec_codec, channel_layout=layout
            ),
            tracks=[
                VIDEO,
                Track(
                    "audio",
                    codec_id,
                    ffprobe_codec,
                    ffprobe_fields={"channel_layout": ffmpeg_layout},
                ),
            ],
        )
        for layout, ffmpeg_layout in layouts.items()
    ]


# Each colour space's ffprobe name, its matrix coefficients and primaries
# (ITU-T H.273) as mkvmerge reports them, and its primaries' ffprobe name.
COLOUR_SPACES: dict[ColourSpace, tuple[str, int, int | None, str | None]] = {
    "rgb": ("gbr", 0, None, None),
    "bt709": ("bt709", 1, 1, "bt709"),
    "bt601": ("smpte170m", 6, 6, "smpte170m"),
    "bt470bg": ("bt470bg", 5, 5, "bt470bg"),
    "bt2020nc": ("bt2020nc", 9, 9, "bt2020"),
    "bt2020c": ("bt2020c", 10, 9, "bt2020"),
}

# Each colour transfer's ffprobe name and transfer characteristics.
COLOUR_TRANSFERS: dict[ColourTransfer, tuple[str, int]] = {
    "bt709": ("bt709", 1),
    "bt601": ("smpte170m", 6),
    "bt470bg": ("bt470bg", 5),
    "linear": ("linear", 8),
    "srgb": ("iec61966-2-1", 13),
    "bt2020-10": ("bt2020-10", 14),
    "bt2020-12": ("bt2020-12", 15),
    "pq": ("smpte2084", 16),
    "hlg": ("arib-std-b67", 18),
}


def colour_case(
    spec_codec: codec.VideoCodec,
    codec_id: str,
    ffprobe_codec: str,
    colour_space: ColourSpace,
    colour_transfer: ColourTransfer,
) -> Case:
    """A file with one video track in a colour space and transfer."""
    space, matrix, primaries, primaries_name = COLOUR_SPACES[colour_space]
    transfer, transfer_code = COLOUR_TRANSFERS[colour_transfer]
    return Case(
        id=f"{spec_codec.spec_name}-{colour_space}-{colour_transfer}",
        build=lambda: MkvBuilder().video(
            codec=spec_codec,
            width=16,
            height=16,
            colour_space=colour_space,
            colour_transfer=colour_transfer,
        ),
        tracks=[
            Track(
                "video",
                codec_id,
                ffprobe_codec,
                default=True,
                ffprobe_fields={
                    "color_space": space,
                    "color_transfer": transfer,
                    "color_primaries": primaries_name,
                },
                mkvmerge_fields={
                    "color_matrix_coefficients": matrix,
                    "color_transfer_characteristics": transfer_code,
                    "color_primaries": primaries,
                },
            )
        ],
    )


CASES = [
    # Every colour space and transfer, spread over the video codecs.
    colour_case(codec.AVC, "V_MPEG4/ISO/AVC", "h264", "bt709", "bt709"),
    colour_case(codec.AVC, "V_MPEG4/ISO/AVC", "h264", "rgb", "srgb"),
    colour_case(codec.HEVC, "V_MPEGH/ISO/HEVC", "hevc", "bt2020nc", "pq"),
    colour_case(codec.HEVC, "V_MPEGH/ISO/HEVC", "hevc", "bt2020c", "bt2020-12"),
    colour_case(codec.AV1, "V_AV1", "av1", "bt2020nc", "hlg"),
    colour_case(codec.AV1, "V_AV1", "av1", "bt709", "linear"),
    colour_case(codec.MPEG4, "V_MPEG4/ISO/ASP", "mpeg4", "bt601", "bt601"),
    colour_case(codec.AVC, "V_MPEG4/ISO/AVC", "h264", "bt470bg", "bt470bg"),
    colour_case(codec.MPEG4, "V_MPEG4/ISO/ASP", "mpeg4", "bt2020nc", "bt2020-10"),
    *audio_cases(
        codec.DDP,
        "A_EAC3",
        "eac3",
        {
            "1.0": "mono",
            "2.0": "stereo",
            "2.1": "2.1",
            "3.0": "3.0",
            "4.0": "4.0",
            "5.0": "5.0(side)",
            "5.1": "5.1(side)",
        },
    ),
    *audio_cases(
        codec.AC3,
        "A_AC3",
        "ac3",
        {
            "1.0": "mono",
            "2.0": "stereo",
            "2.1": "2.1",
            "3.0": "3.0",
            "4.0": "4.0",
            "5.0": "5.0(side)",
            "5.1": "5.1(side)",
        },
    ),
    *audio_cases(
        codec.AAC,
        "A_AAC",
        "aac",
        {
            "1.0": "mono",
            "2.0": "stereo",
            "3.0": "3.0",
            "4.0": "4.0",
            "5.0": "5.0",
            "5.1": "5.1",
            "7.1": "7.1",
        },
    ),
    *audio_cases(codec.MP3, "A_MPEG/L3", "mp3", {"1.0": "mono", "2.0": "stereo"}),
    *audio_cases(codec.MP2, "A_MPEG/L2", "mp2", {"1.0": "mono", "2.0": "stereo"}),
    *audio_cases(
        codec.OPUS,
        "A_OPUS",
        "opus",
        {
            "1.0": "mono",
            "2.0": "stereo",
            "3.0": "3.0",
            "4.0": "quad",
            "5.0": "5.0",
            "5.1": "5.1",
            "6.1": "6.1",
            "7.1": "7.1",
        },
    ),
    *audio_cases(
        codec.FLAC,
        "A_FLAC",
        "flac",
        {
            "1.0": "mono",
            "2.0": "stereo",
            "3.0": "3.0",
            "4.0": "quad",
            "5.0": "5.0(side)",
            "5.1": "5.1(side)",
            "6.1": "6.1",
            "7.1": "7.1",
        },
    ),
    Case(
        id="avc",
        build=lambda: MkvBuilder().video(codec=codec.AVC),
        tracks=[
            Track(
                "video",
                "V_MPEG4/ISO/AVC",
                "h264",
                default=True,
                ffprobe_fields={
                    "profile": "High",
                    "level": 40,
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p",
                    "r_frame_rate": "24000/1001",
                },
                mkvmerge_fields={"default_duration": 41_708_333},
            )
        ],
    ),
    Case(
        id="avc-25fps",
        build=lambda: MkvBuilder().video(codec=codec.AVC, frame_rate=25),
        tracks=[
            Track(
                "video",
                "V_MPEG4/ISO/AVC",
                "h264",
                default=True,
                ffprobe_fields={"r_frame_rate": "25/1"},
                mkvmerge_fields={"default_duration": 40_000_000},
            )
        ],
    ),
    Case(
        id="avc-59.94fps",
        build=lambda: MkvBuilder().video(codec=codec.AVC, frame_rate=FPS_59_94),
        tracks=[
            Track(
                "video",
                "V_MPEG4/ISO/AVC",
                "h264",
                default=True,
                # ffmpeg derives a rate from DefaultDuration with numerator and
                # denominator capped at 30000, so it can't report 60000/1001.
                ffprobe_fields={"r_frame_rate": "19001/317"},
                mkvmerge_fields={"default_duration": 16_683_333},
            )
        ],
    ),
    Case(
        id="av1",
        build=lambda: MkvBuilder().video(codec=codec.AV1),
        tracks=[
            Track(
                "video",
                "V_AV1",
                "av1",
                default=True,
                ffprobe_fields={
                    "profile": "Main",
                    "level": 8,
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p",
                    "r_frame_rate": "24000/1001",
                },
            )
        ],
    ),
    dolby_vision_case(
        "dolby-vision-8.1",
        lambda: MkvBuilder().video(codec=codec.HEVC, dv_profile="8.1"),
        "V_MPEGH/ISO/HEVC",
        "hevc",
        {"profile": "Main 10", "side_data_list": dolby_vision(8, 3, 1)},
        rpus=True,
    ),
    Case(
        id="hdr10-plus",
        build=lambda: MkvBuilder().video(
            codec=codec.Hevc(profile="main10"),
            colour_space="bt2020nc",
            colour_transfer="pq",
            hdr10_plus=True,
        ),
        tracks=[
            Track(
                "video",
                "V_MPEGH/ISO/HEVC",
                "hevc",
                default=True,
                ffprobe_fields={
                    "color_space": "bt2020nc",
                    "color_transfer": "smpte2084",
                },
                hdr10_plus=True,
            )
        ],
    ),
    Case(
        id="hdr10-plus-av1",
        build=lambda: MkvBuilder().video(
            codec=codec.AV1,
            colour_space="bt2020nc",
            colour_transfer="pq",
            hdr10_plus=True,
        ),
        tracks=[
            Track(
                "video",
                "V_AV1",
                "av1",
                default=True,
                ffprobe_fields={
                    "color_space": "bt2020nc",
                    "color_transfer": "smpte2084",
                },
                hdr10_plus=True,
            )
        ],
    ),
    dolby_vision_case(
        "dolby-vision-5",
        lambda: MkvBuilder().video(codec=codec.HEVC, dv_profile="5"),
        "V_MPEGH/ISO/HEVC",
        "hevc",
        {"side_data_list": dolby_vision(5, 3, 0)},
        rpus=True,
    ),
    dolby_vision_case(
        "dolby-vision-7-4k",
        lambda: MkvBuilder().video(
            codec=codec.HEVC, dv_profile="7", width=3840, height=2160
        ),
        "V_MPEGH/ISO/HEVC",
        "hevc",
        {"side_data_list": dolby_vision(7, 6, 6, el=True)},
        # dolby_vision can't generate profile 7's RPUs.
        rpus=False,
    ),
    dolby_vision_case(
        "dolby-vision-9",
        lambda: MkvBuilder().video(codec=codec.AVC, dv_profile="9"),
        "V_MPEG4/ISO/AVC",
        "h264",
        {"pix_fmt": "yuv420p", "side_data_list": dolby_vision(9, 3, 2)},
        # Nor profile 9's.
        rpus=False,
    ),
    dolby_vision_case(
        "dolby-vision-10.0",
        lambda: MkvBuilder().video(codec=codec.AV1, dv_profile="10.0"),
        "V_AV1",
        "av1",
        {"pix_fmt": "yuv420p10le", "side_data_list": dolby_vision(10, 3, 0)},
        rpus=True,
    ),
    dolby_vision_case(
        "dolby-vision-10.4",
        lambda: MkvBuilder().video(codec=codec.AV1, dv_profile="10.4"),
        "V_AV1",
        "av1",
        {"side_data_list": dolby_vision(10, 3, 4)},
        rpus=True,
    ),
    Case(
        id="av1-odd-size",
        build=lambda: MkvBuilder().video(
            codec=codec.Av1(level="5.1"), width=331, height=249
        ),
        tracks=[
            Track(
                "video",
                "V_AV1",
                "av1",
                default=True,
                ffprobe_fields={"level": 13, "width": 331, "height": 249},
            )
        ],
    ),
    Case(
        id="hevc",
        build=lambda: MkvBuilder().video(codec=codec.HEVC),
        tracks=[
            Track(
                "video",
                "V_MPEGH/ISO/HEVC",
                "hevc",
                default=True,
                ffprobe_fields={
                    "profile": "Main",
                    "level": 120,
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p",
                    "r_frame_rate": "24000/1001",
                },
            )
        ],
    ),
    Case(
        id="hevc-main10-high-cropped",
        build=lambda: MkvBuilder().video(
            codec=codec.Hevc(profile="main10", tier="high", level="5.1"),
            width=330,
            height=250,
        ),
        tracks=[
            Track(
                "video",
                "V_MPEGH/ISO/HEVC",
                "hevc",
                default=True,
                ffprobe_fields={
                    "profile": "Main 10",
                    "level": 153,
                    "width": 330,
                    "height": 250,
                    "pix_fmt": "yuv420p10le",
                },
            )
        ],
    ),
    Case(
        id="mpeg4-vfw",
        build=lambda: MkvBuilder().video(codec=codec.MPEG4, fourcc="XVID"),
        tracks=[
            Track(
                "video",
                "V_MS/VFW/FOURCC",
                "mpeg4",
                default=True,
                ffprobe_fields={"codec_tag_string": "XVID"},
            )
        ],
    ),
    Case(
        id="mpeg2",
        build=lambda: MkvBuilder().video(codec=codec.MPEG2),
        tracks=[
            Track(
                "video",
                "V_MPEG2",
                "mpeg2video",
                default=True,
                ffprobe_fields={
                    "profile": "Main",
                    "level": 4,
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p",
                    "r_frame_rate": "24000/1001",
                },
            )
        ],
    ),
    Case(
        id="mpeg2-dvd",
        build=lambda: MkvBuilder().video(
            codec=codec.MPEG2, width=720, height=576, frame_rate=25
        ),
        tracks=[
            Track(
                "video",
                "V_MPEG2",
                "mpeg2video",
                default=True,
                ffprobe_fields={
                    "level": 8,
                    "width": 720,
                    "height": 576,
                    "r_frame_rate": "25/1",
                },
            )
        ],
    ),
    Case(
        id="mpeg4",
        build=lambda: MkvBuilder().video(codec=codec.MPEG4),
        tracks=[
            Track(
                "video",
                "V_MPEG4/ISO/ASP",
                "mpeg4",
                default=True,
                ffprobe_fields={
                    "profile": "Simple Profile",
                    "width": 1920,
                    "height": 1080,
                    "pix_fmt": "yuv420p",
                    "r_frame_rate": "24000/1001",
                },
            )
        ],
    ),
    Case(
        id="mpeg4-small-25fps",
        build=lambda: MkvBuilder().video(
            codec=codec.MPEG4, width=330, height=250, frame_rate=25
        ),
        tracks=[
            Track(
                "video",
                "V_MPEG4/ISO/ASP",
                "mpeg4",
                default=True,
                ffprobe_fields={"width": 330, "height": 250, "r_frame_rate": "25/1"},
            )
        ],
    ),
    Case(
        id="avc-with-subtitles",
        build=lambda: MkvBuilder().video(codec=codec.AVC).subtitle(codec=codec.SRT),
        tracks=[
            Track("video", "V_MPEG4/ISO/AVC", "h264", default=True),
            Track("subtitle", "S_TEXT/UTF8", "subrip"),
        ],
    ),
    Case(
        id="avc-baseline-cropped",
        build=lambda: MkvBuilder().video(
            codec=codec.Avc(profile="baseline", level="3"), width=330, height=250
        ),
        tracks=[
            Track(
                "video",
                "V_MPEG4/ISO/AVC",
                "h264",
                default=True,
                ffprobe_fields={
                    "profile": "Baseline",
                    "level": 30,
                    "width": 330,
                    "height": 250,
                },
            )
        ],
    ),
    Case(
        id="avc-main",
        build=lambda: MkvBuilder().video(
            codec=codec.Avc(profile="main", level="5.1"), width=1280, height=720
        ),
        tracks=[
            Track(
                "video",
                "V_MPEG4/ISO/AVC",
                "h264",
                default=True,
                ffprobe_fields={
                    "profile": "Main",
                    "level": 51,
                    "width": 1280,
                    "height": 720,
                },
            )
        ],
    ),
    Case(
        id="srt",
        build=lambda: video().subtitle(codec=codec.SRT),
        tracks=[VIDEO, Track("subtitle", "S_TEXT/UTF8", "subrip")],
    ),
    Case(
        id="subtitle-first",
        build=lambda: (
            MkvBuilder()
            .subtitle(codec=codec.SRT)
            .video(codec=codec.AVC, width=16, height=16)
        ),
        tracks=[Track("subtitle", "S_TEXT/UTF8", "subrip"), VIDEO],
    ),
    Case(
        id="dvbsub",
        build=lambda: video().subtitle(codec=codec.DVBSUB),
        tracks=[VIDEO, Track("subtitle", "S_DVBSUB", "dvb_subtitle")],
    ),
    Case(
        id="ssa",
        build=lambda: video().subtitle(codec=codec.SSA),
        tracks=[VIDEO, Track("subtitle", "S_TEXT/SSA", "ass")],
    ),
    Case(
        id="ass",
        build=lambda: video().subtitle(codec=codec.ASS),
        tracks=[VIDEO, Track("subtitle", "S_TEXT/ASS", "ass")],
    ),
    Case(
        id="pgs",
        build=lambda: video().subtitle(codec=codec.PGS),
        tracks=[
            VIDEO,
            Track(
                "subtitle",
                "S_HDMV/PGS",
                "hdmv_pgs_subtitle",
                ffprobe_fields={"width": 1920, "height": 1080},
            ),
        ],
    ),
    Case(
        id="vobsub",
        build=lambda: video().subtitle(codec=codec.VOBSUB),
        tracks=[
            VIDEO,
            Track(
                "subtitle",
                "S_VOBSUB",
                "dvd_subtitle",
                ffprobe_fields={"width": 720, "height": 480},
            ),
        ],
    ),
    Case(
        id="webvtt",
        build=lambda: video().subtitle(codec=codec.WEBVTT),
        tracks=[VIDEO, Track("subtitle", "S_TEXT/WEBVTT", None)],
    ),
    Case(
        id="srt-everything",
        build=lambda: (
            MkvBuilder(
                name="Test file",
                tags={"ARTIST-eng": "x", "TITLE-jpn": "t", "COMMENT": "c"},
            )
            .video(codec=codec.AVC, width=16, height=16)
            .subtitle(
                codec=codec.SRT,
                name="Dialogue",
                lang="pt-BR",
                default=True,
                forced=True,
                tags={"BPS": "0"},
            )
            .attachment(name="MyFont.ttf", content_type="font/ttf")
        ),
        tracks=[
            VIDEO,
            Track(
                "subtitle",
                "S_TEXT/UTF8",
                "subrip",
                language="por",
                bcp47="pt-BR",
                name="Dialogue",
                default=True,
                forced=True,
                ffprobe_tags={"BPS": "0"},
            ),
        ],
        title="Test file",
        ffprobe_tags={"ARTIST-eng": "x", "TITLE-jpn": "t", "COMMENT": "c"},
        attachments=[("MyFont.ttf", "font/ttf")],
    ),
    Case(
        id="attachments",
        build=lambda: (
            video()
            .subtitle(codec=codec.SRT)
            .attachment(name="cover.png", content_type="image/png")
            .attachment(name="cover.jpg", content_type="image/jpeg")
            # ffmpeg decodes image types whatever the name, so these need
            # valid images too.
            .attachment(name="logo.gif", content_type="image/gif")
            .attachment(name="scan.tif", content_type="image/tiff")
            .attachment(name="photo.png", content_type="image/png")
            .attachment(name="font.ttf", content_type="font/ttf")
        ),
        tracks=[VIDEO, Track("subtitle", "S_TEXT/UTF8", "subrip")],
        attachments=[
            ("cover.png", "image/png"),
            ("cover.jpg", "image/jpeg"),
            ("logo.gif", "image/gif"),
            ("scan.tif", "image/tiff"),
            ("photo.png", "image/png"),
            ("font.ttf", "font/ttf"),
        ],
    ),
]


def unrecognised_streams(case: Case, info: dict[str, Any]) -> set[int]:
    """Streams ffmpeg can't identify: attachments, and tracks whose codec ID
    ffmpeg doesn't support. Tracks come first, in track order."""
    tracks = {
        index
        for index, track in enumerate(case.tracks)
        if track.codec_id in FFMPEG_UNRECOGNISED_CODEC_IDS
    }
    return tracks | attachment_streams(info)


def is_attachment(stream: dict[str, Any]) -> bool:
    """Whether an ffprobe stream is an attachment. ffmpeg turns image
    attachments into cover-art video streams."""
    return (
        stream["codec_type"] == "attachment"
        or stream["disposition"]["attached_pic"] == 1
    )


@pytest.fixture(params=CASES, ids=[case.id for case in CASES])
def case(request: pytest.FixtureRequest) -> Case:
    return request.param


@pytest.fixture
def path(case: Case, tmp_path: Path) -> Path:
    path = tmp_path / f"{case.id}.mkv"
    path.write_bytes(case.build().build())
    return path


def test_ffprobe(case: Case, path: Path) -> None:
    warnings, info = ffprobe(path)
    assert ffmpeg_problems(warnings, unrecognised_streams(case, info)) == []
    format_tags = info["format"].get("tags", {})
    assert format_tags.get("title") == case.title
    assert case.ffprobe_tags.items() <= format_tags.items()
    attachments = [s for s in info["streams"] if is_attachment(s)]
    assert [(a["tags"]["filename"], a["tags"]["mimetype"]) for a in attachments] == (
        case.attachments
    )
    streams = [s for s in info["streams"] if not is_attachment(s)]
    assert len(streams) == len(case.tracks)
    for stream, track in zip(streams, case.tracks, strict=True):
        assert stream.get("codec_name") == track.ffprobe_codec
        assert {
            key: stream.get(key) for key in track.ffprobe_fields
        } == track.ffprobe_fields
        tags = stream.get("tags", {})
        assert tags.get("language") in {track.language, track.bcp47}
        assert tags.get("title") == track.name
        assert track.ffprobe_tags.items() <= tags.items()
        assert stream["disposition"]["default"] == int(track.default)
        assert stream["disposition"]["forced"] == int(track.forced)
    # ffprobe decoded the one frame of every track whose codec it recognises.
    # Subtitle frames don't say which stream they're from, so those are
    # counted instead.
    frames = info["frames"]
    decoded = {frame["stream_index"] for frame in frames if "stream_index" in frame}
    for index, track in enumerate(case.tracks):
        if track.kind != "subtitle" and track.ffprobe_codec is not None:
            assert index in decoded, f"track {index + 1} wasn't decoded"
    subtitles = [t for t in case.tracks if t.kind == "subtitle" and t.ffprobe_codec]
    assert len([f for f in frames if f["media_type"] == "subtitle"]) == len(subtitles)
    # Dolby Vision tracks carry an RPU in every frame, and HDR10+ tracks
    # their dynamic metadata, or none at all.
    for index, track in enumerate(case.tracks):
        own = [f for f in frames if f.get("stream_index") == index]
        for side_data, expected in [
            ("Dolby Vision Metadata", track.dolby_vision_rpus),
            ("HDR Dynamic Metadata SMPTE2094-40 (HDR10+)", track.hdr10_plus),
        ]:
            found = [
                any(
                    data["side_data_type"] == side_data
                    for data in frame.get("side_data_list", [])
                )
                for frame in own
            ]
            assert found == [expected] * len(own), side_data


def test_tracks_last_about_as_long_as_the_file(case: Case, path: Path) -> None:
    """Every track ends within one of its own frames of the file's end, plus
    a millisecond of timestamp rounding: tracks are whole frames, as in real
    files, so audio may run a little past the video."""
    _, info = ffprobe(path)
    duration = float(info["format"]["duration"])
    ends: dict[int, float] = {}
    longest_frame: dict[int, float] = {}
    for packet in info["packets"]:
        # Tracks come first; attachments, after them, have no timing.
        index = packet["stream_index"]
        if index >= len(case.tracks):
            continue
        length = float(packet["duration_time"])
        ends[index] = max(ends.get(index, 0.0), float(packet["pts_time"]) + length)
        longest_frame[index] = max(longest_frame.get(index, 0.0), length)
    assert sorted(ends) == list(range(len(case.tracks)))
    for index, end in ends.items():
        assert abs(end - duration) <= longest_frame[index] + 0.001, (
            f"track {index + 1} ends at {end}, the file at {duration}"
        )


def test_ffmpeg_decodes(case: Case, path: Path) -> None:
    _, info = ffprobe(path)
    run = ffmpeg_decode(path)
    assert run.returncode == 0
    assert ffmpeg_problems(run.output, unrecognised_streams(case, info)) == []


def test_mkvmerge(case: Case, path: Path) -> None:
    info = mkvmerge_identify(path)
    assert info["errors"] == []
    assert info["warnings"] == []
    assert info["container"]["properties"].get("title") == case.title
    assert [
        (a["file_name"], a["content_type"]) for a in info.get("attachments", [])
    ] == (case.attachments)
    assert len(info["tracks"]) == len(case.tracks)
    for found, track in zip(info["tracks"], case.tracks, strict=True):
        properties = found["properties"]
        assert properties["codec_id"] == track.codec_id
        # mkvmerge names the codecs it recognises, and echoes the codec ID
        # for those it doesn't.
        assert found["codec"] != track.codec_id
        assert properties["language"] == track.language
        assert properties.get("language_ietf") == track.bcp47 or track.bcp47 is None
        assert properties.get("track_name") == track.name
        assert properties["default_track"] == track.default
        assert properties["forced_track"] == track.forced
        assert {key: properties.get(key) for key in track.mkvmerge_fields} == (
            track.mkvmerge_fields
        )


def test_mpv(case: Case, path: Path) -> None:
    numbers: dict[Kind, int] = {"video": 0, "audio": 0, "subtitle": 0}
    for track in case.tracks:
        numbers[track.kind] += 1
        selection = {"video": "no", "audio": "no", "subtitle": "no"}
        selection[track.kind] = str(numbers[track.kind])
        if track.kind == "subtitle":
            # Play subtitles over the video, so mpv decodes them.
            selection["video"] = "auto"
        run = mpv(
            path,
            [
                f"--vid={selection['video']}",
                f"--aid={selection['audio']}",
                f"--sid={selection['subtitle']}",
            ],
        )
        assert (run.returncode, run.output) == (0, [])


def test_vlc(path: Path) -> None:
    run = vlc(path)
    assert any('using demux module "mkv"' in line for line in run.output)
    assert any("end of playlist" in line for line in run.output)
    assert vlc_problems(run) == []


def test_mkv2toml_rebuilds_the_file(path: Path) -> None:
    spec, warnings = mkv2toml(path)
    assert warnings == []
    assert MkvBuilder.from_toml(spec).build() == path.read_bytes()


def test_mkv2toml_reads_mkvmerge_remuxes(path: Path, tmp_path: Path) -> None:
    """mkvmerge's layout (a SeekHead, Cues, and tags after the clusters)
    reads as the same spec."""
    remuxed = tmp_path / "remuxed.mkv"
    mkvmerge_remux(path, remuxed)
    assert mkv2toml(remuxed) == mkv2toml(path)


# The statistics tags mkvmerge writes for every track, replacing any of the
# same name.
MKVMERGE_STATISTICS = {"BPS", "DURATION", "NUMBER_OF_FRAMES", "NUMBER_OF_BYTES"}


def tags(spec: str) -> list[dict[str, Any]]:
    """A spec's tags: the file's, then each track's."""
    parsed = tomllib.loads(spec)
    tracks = [
        track
        for kind in ("video", "audio", "subtitle")
        for track in parsed.get(kind, [])
    ]
    return [parsed.get("tags", {}), *(track.get("tags", {}) for track in tracks)]


def test_mkv2toml_skips_mkvmerge_statistics(path: Path, tmp_path: Path) -> None:
    remuxed = tmp_path / "remuxed.mkv"
    mkvmerge_remux(path, remuxed, statistics=True)
    spec, warnings = mkv2toml(remuxed, "--skip-statistics")
    original, original_warnings = mkv2toml(path)
    assert warnings == original_warnings
    # Everything but the tags reads the same.
    without_tags = [tomllib.loads(text) for text in (spec, original)]
    for parsed in without_tags:
        parsed.pop("tags", None)
        for kind in ("video", "audio", "subtitle"):
            for track in parsed.get(kind, []):
                track.pop("tags", None)
    assert without_tags[0] == without_tags[1]
    # Tags mkvmerge replaced with its own statistics are gone.
    file_tags, *track_tags = tags(original)
    expected = [
        file_tags,
        *(
            {
                key: value
                for key, value in tags.items()
                if key not in MKVMERGE_STATISTICS
            }
            for tags in track_tags
        ),
    ]
    assert tags(spec) == expected


def test_mkv2toml_skips_ffmpeg_statistics(
    case: Case, path: Path, tmp_path: Path
) -> None:
    """ffmpeg changes more than tags (it drops BCP-47 languages and flags
    tracks default), so only the tags are compared."""
    if case.id == "webvtt":
        pytest.skip("ffmpeg can't remux S_TEXT/WEBVTT, which it doesn't know")
    remuxed = tmp_path / "remuxed.mkv"
    ffmpeg_remux(path, remuxed)
    spec, _ = mkv2toml(remuxed, "--skip-statistics")
    assert tags(spec) == tags(mkv2toml(path)[0])
