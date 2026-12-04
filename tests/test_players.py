"""Every generated file must load and play cleanly in ffmpeg, mpv and VLC,
and mkvmerge, mkvinfo and ffprobe must read back what the spec says."""

from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Literal

import pytest

from mkvstub import MkvBuilder, codec
from players import (
    attachment_streams,
    ffmpeg_decode,
    ffmpeg_problems,
    ffprobe,
    mkvinfo,
    mkvmerge_identify,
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
    ffprobe_codec: str
    language: str = "und"
    bcp47: str | None = None
    name: str | None = None
    default: bool = False
    forced: bool = False
    # Tags as ffprobe names them: ffmpeg adds the language unless it's und.
    ffprobe_tags: dict[str, str] = field(default_factory=dict)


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


CASES = [
    Case(
        id="srt",
        build=lambda: MkvBuilder().subtitle(codec=codec.SRT),
        tracks=[Track("subtitle", "S_TEXT/UTF8", "subrip")],
    ),
    Case(
        id="srt-everything",
        build=lambda: (
            MkvBuilder(name="Test file", tags={"ARTIST": "x", "ja-TITLE": "t"})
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
            Track(
                "subtitle",
                "S_TEXT/UTF8",
                "subrip",
                language="por",
                bcp47="pt-BR",
                name="Dialogue",
                default=True,
                forced=True,
                ffprobe_tags={"BPS-eng": "0"},
            )
        ],
        title="Test file",
        ffprobe_tags={"ARTIST-eng": "x", "TITLE-jpn": "t"},
        attachments=[("MyFont.ttf", "font/ttf")],
    ),
]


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
    assert ffmpeg_problems(warnings, attachment_streams(info)) == []
    format_tags = info["format"].get("tags", {})
    assert format_tags.get("title") == case.title
    assert case.ffprobe_tags.items() <= format_tags.items()
    attachments = [s for s in info["streams"] if s["codec_type"] == "attachment"]
    assert [(a["tags"]["filename"], a["tags"]["mimetype"]) for a in attachments] == (
        case.attachments
    )
    streams = [s for s in info["streams"] if s["codec_type"] != "attachment"]
    assert len(streams) == len(case.tracks)
    for stream, track in zip(streams, case.tracks, strict=True):
        assert stream["codec_name"] == track.ffprobe_codec
        tags = stream.get("tags", {})
        assert tags.get("language") in {track.language, track.bcp47}
        assert tags.get("title") == track.name
        assert track.ffprobe_tags.items() <= tags.items()
        assert stream["disposition"]["default"] == int(track.default)
        assert stream["disposition"]["forced"] == int(track.forced)


def test_ffmpeg_decodes(path: Path) -> None:
    _, info = ffprobe(path)
    run = ffmpeg_decode(path)
    assert run.returncode == 0
    assert ffmpeg_problems(run.output, attachment_streams(info)) == []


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
        assert properties["language"] == track.language
        assert properties.get("language_ietf") == track.bcp47 or track.bcp47 is None
        assert properties.get("track_name") == track.name
        assert properties["default_track"] == track.default
        assert properties["forced_track"] == track.forced


def test_mkvinfo(path: Path) -> None:
    run = mkvinfo(path)
    assert run.returncode == 0
    assert [line for line in run.output if "Error" in line or "Warning" in line] == []


def test_mpv(case: Case, path: Path) -> None:
    has_audio_or_video = any(track.kind != "subtitle" for track in case.tracks)
    numbers: dict[Kind, int] = {"video": 0, "audio": 0, "subtitle": 0}
    for track in case.tracks:
        numbers[track.kind] += 1
        selection = {"video": "no", "audio": "no", "subtitle": "no"}
        selection[track.kind] = str(numbers[track.kind])
        run = mpv(
            path,
            [
                f"--vid={selection['video']}",
                f"--aid={selection['audio']}",
                f"--sid={selection['subtitle']}",
            ],
        )
        if has_audio_or_video or track.kind != "subtitle":
            assert (run.returncode, run.output) == (0, [])
        else:
            # mpv won't play a file with only subtitles selected.
            assert (run.returncode, run.output) == (
                2,
                ["No video or audio streams selected."],
            )


def test_vlc(path: Path) -> None:
    run = vlc(path)
    assert any('using demux module "mkv"' in line for line in run.output)
    assert any("end of playlist" in line for line in run.output)
    assert vlc_problems(run) == []
