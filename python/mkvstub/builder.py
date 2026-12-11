"""The typed builder. It assembles a spec dict, the same shape as a TOML spec,
and hands it to the native core, which owns all defaults and validation.
"""

import copy
import os
import tempfile as _tempfile
from collections.abc import Generator, Mapping
from contextlib import contextmanager
from dataclasses import dataclass
from fractions import Fraction
from pathlib import Path
from typing import Any, Literal, Self

from mkvstub import _core
from mkvstub.codec import AudioCodec, SubtitleCodec, VideoCodec

type ColourSpace = Literal[
    "yuv", "rgb", "bt709", "bt601", "bt470bg", "bt2020nc", "bt2020c"
]
type ColourTransfer = Literal[
    "bt709", "bt601", "bt470bg", "linear", "srgb", "bt2020-10", "bt2020-12", "pq", "hlg"
]
type ChannelLayout = Literal[
    "1.0", "2.0", "2.1", "3.0", "4.0", "5.0", "5.1", "6.1", "7.1"
]


#: NTSC frame rates, which aren't whole numbers.
FPS_23_976 = Fraction(24000, 1001)
FPS_29_97 = Fraction(30000, 1001)
FPS_59_94 = Fraction(60000, 1001)


@dataclass(frozen=True)
class Tag:
    """A tag in explicit form, for names containing `-` and BCP-47
    languages such as `pt-BR`. The language defaults to `und`."""

    value: str
    lang: str | None = None


# Dolby Vision profiles, as strings since Literal can't hold floats: a plain
# "8" or "10" means "8.1" or "10.1".
type DvProfile = Literal[
    "5",
    "7",
    "8",
    "8.1",
    "8.2",
    "8.4",
    "9",
    "10",
    "10.0",
    "10.1",
    "10.2",
    "10.4",
]
type Tags = Mapping[str, str | Tag]

#: The kinds of track, in the default track order.
_TRACK_KINDS = ("video", "audio", "subtitle")


class MkvBuilder:
    """Builds a minimal MKV file.

    Every file needs at least one video track. Tracks are numbered in the
    order they're added. Each method validates immediately, so a bad value
    raises at the call that gave it; a missing video track is reported by
    `build`.
    """

    def __init__(self, *, name: str | None = None, tags: Tags | None = None) -> None:
        """Start a file, optionally with a title and file-level tags."""
        self._spec: dict[str, Any] = _fields(name=name, tags=_tags(tags))
        _core.validate(self._spec, complete=False)

    @classmethod
    def from_toml(cls, text: str) -> Self:
        """A builder holding the spec in a TOML string. The spec must describe
        a whole file, including its video track."""
        builder = cls()
        builder._spec = _core.from_toml(text)
        _core.validate(builder._spec, complete=True)
        return builder

    @classmethod
    def from_file(cls, path: str | os.PathLike[str]) -> Self:
        """A builder holding the spec in a TOML file."""
        return cls.from_toml(Path(path).read_text(encoding="utf-8"))

    def video(
        self,
        *,
        codec: VideoCodec,
        name: str | None = None,
        lang: str | None = None,
        default: bool | None = None,
        forced: bool | None = None,
        tags: Tags | None = None,
        width: int | None = None,
        height: int | None = None,
        colour_space: ColourSpace | None = None,
        colour_transfer: ColourTransfer | None = None,
        dv_profile: DvProfile | None = None,
        hdr10_plus: bool = False,
        fourcc: str | None = None,
        frame_rate: int | Fraction | None = None,
    ) -> Self:
        """Add a video track.

        Defaults: language `und`; default flag set for the first video track
        only; not forced; 1920x1080; colour space `yuv`; frame rate
        `FPS_23_976`. Every video track in a file must share one frame rate.
        A Dolby Vision profile other than 9 makes HEVC default to `main10`.
        """
        return self._add(
            "video",
            codec._spec_fields()
            | _fields(
                name=name,
                lang=lang,
                default=default,
                forced=forced,
                tags=_tags(tags),
                width=width,
                height=height,
                colour_space=colour_space,
                colour_transfer=colour_transfer,
                dv_profile=dv_profile,
                hdr10_plus=hdr10_plus,
                fourcc=fourcc,
                frame_rate=_frame_rate(frame_rate),
            ),
        )

    def audio(
        self,
        *,
        codec: AudioCodec,
        name: str | None = None,
        lang: str | None = None,
        default: bool | None = None,
        forced: bool | None = None,
        tags: Tags | None = None,
        channel_layout: ChannelLayout | None = None,
    ) -> Self:
        """Add an audio track.

        Defaults: language `und`; not default; not forced; layout `2.0`.
        """
        return self._add(
            "audio",
            codec._spec_fields()
            | _fields(
                name=name,
                lang=lang,
                default=default,
                forced=forced,
                tags=_tags(tags),
                channel_layout=channel_layout,
            ),
        )

    def subtitle(
        self,
        *,
        codec: SubtitleCodec,
        name: str | None = None,
        lang: str | None = None,
        default: bool | None = None,
        forced: bool | None = None,
        tags: Tags | None = None,
    ) -> Self:
        """Add a subtitle track.

        Defaults: language `und`; not default; not forced.
        """
        return self._add(
            "subtitle",
            codec._spec_fields()
            | _fields(
                name=name, lang=lang, default=default, forced=forced, tags=_tags(tags)
            ),
        )

    def attachment(self, *, name: str, content_type: str) -> Self:
        """Add an attached file. Its content is a stub."""
        return self._add("attachment", {"name": name, "content_type": content_type})

    def build(self) -> bytes:
        """The MKV file's bytes."""
        return _core.build(self._spec)

    def to_toml(self) -> str:
        """The spec as TOML."""
        return _core.to_toml(self._spec)

    @contextmanager
    def tempfile(self) -> Generator[Path]:
        """Write the file to a temporary path, deleted on exit."""
        with write_tempfile(self.build()) as path:
            yield path

    def _add(self, kind: str, fields: dict[str, object]) -> Self:
        """Append an entry, keeping the builder unchanged if it's invalid."""
        spec = copy.deepcopy(self._spec)
        if kind in _TRACK_KINDS:
            # A spec without a track order has the default: video, then
            # audio, then subtitles.
            order = spec.get("track_order") or [
                track_kind
                for track_kind in _TRACK_KINDS
                for _ in spec.get(track_kind, [])
            ]
            spec["track_order"] = [*order, kind]
        spec.setdefault(kind, []).append(fields)
        # Tracks are added one at a time, so the video track may still be
        # missing; `build` checks for it.
        _core.validate(spec, complete=False)
        self._spec = spec
        return self


@contextmanager
def write_tempfile(data: bytes) -> Generator[Path]:
    """Write bytes to a temporary `.mkv` file, deleted on exit."""
    with _tempfile.TemporaryDirectory(prefix="mkvstub-") as directory:
        path = Path(directory) / "stub.mkv"
        path.write_bytes(data)
        yield path


def _frame_rate(rate: int | Fraction | None) -> int | str | None:
    """A frame rate as a spec value: an integer or a `"num/den"` ratio."""
    match rate:
        case Fraction() if rate.denominator != 1:
            return f"{rate.numerator}/{rate.denominator}"
        case Fraction():
            return rate.numerator
        case _:
            return rate


def _fields(**fields: object) -> dict[str, object]:
    """The fields that were given: `None` means use the default."""
    return {key: value for key, value in fields.items() if value is not None}


def _tags(tags: Tags | None) -> dict[str, object] | None:
    """Tags as spec values: plain strings or explicit-form tables."""
    if tags is None:
        return None
    return {
        key: value
        if isinstance(value, str)
        else _fields(value=value.value, lang=value.lang)
        for key, value in tags.items()
    }
