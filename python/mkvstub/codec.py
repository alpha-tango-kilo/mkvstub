"""Codecs, typed by track kind so a wrong-kind codec is a static type error.

Plain codecs are constants (`codec.OPUS`). Codecs with parameters are also
classes to instantiate (`codec.Hevc(tier="high")`); their constants use the
defaults.
"""

from dataclasses import dataclass
from typing import ClassVar, Literal

type HevcTier = Literal["main", "high"]
type HevcProfile = Literal["main", "main10"]
type HevcLevel = Literal[
    "1", "2", "2.1", "3", "3.1", "4", "4.1", "5", "5.1", "5.2", "6", "6.1", "6.2"
]
type Av1Profile = Literal["main"]
type Av1Level = Literal[
    "2.0",
    "2.1",
    "3.0",
    "3.1",
    "4.0",
    "4.1",
    "5.0",
    "5.1",
    "5.2",
    "5.3",
    "6.0",
    "6.1",
    "6.2",
    "6.3",
]
type AvcProfile = Literal["baseline", "main", "high"]
type AvcLevel = Literal[
    "1",
    "1b",
    "1.1",
    "1.2",
    "1.3",
    "2",
    "2.1",
    "2.2",
    "3",
    "3.1",
    "3.2",
    "4",
    "4.1",
    "4.2",
    "5",
    "5.1",
    "5.2",
    "6",
    "6.1",
    "6.2",
]


@dataclass(frozen=True)
class _Codec:
    """A codec and its spec name."""

    spec_name: ClassVar[str]

    def _spec_fields(self) -> dict[str, object]:
        """The codec's fields in a spec track."""
        return {"codec": self.spec_name}


class VideoCodec(_Codec):
    """A video codec."""


class AudioCodec(_Codec):
    """An audio codec."""


class SubtitleCodec(_Codec):
    """A subtitle codec."""


@dataclass(frozen=True)
class Av1(VideoCodec):
    """AV1. Defaults: profile `main`, level `4.0`."""

    spec_name: ClassVar[str] = "av1"
    profile: Av1Profile | None = None
    level: Av1Level | None = None

    def _spec_fields(self) -> dict[str, object]:
        return _with_params(
            super()._spec_fields(), profile=self.profile, level=self.level
        )


@dataclass(frozen=True)
class Avc(VideoCodec):
    """H.264 / AVC. Defaults: profile `high`, level `4`."""

    spec_name: ClassVar[str] = "avc"
    profile: AvcProfile | None = None
    level: AvcLevel | None = None

    def _spec_fields(self) -> dict[str, object]:
        return _with_params(
            super()._spec_fields(), profile=self.profile, level=self.level
        )


@dataclass(frozen=True)
class Hevc(VideoCodec):
    """H.265 / HEVC. Defaults: profile `main`, tier `main`, level `4`. High
    tier needs level 4 or above."""

    spec_name: ClassVar[str] = "hevc"
    profile: HevcProfile | None = None
    tier: HevcTier | None = None
    level: HevcLevel | None = None

    def _spec_fields(self) -> dict[str, object]:
        return _with_params(
            super()._spec_fields(),
            profile=self.profile,
            tier=self.tier,
            level=self.level,
        )


@dataclass(frozen=True)
class Mpeg4(VideoCodec):
    """MPEG-4 Part 2 (ASP)."""

    spec_name: ClassVar[str] = "mpeg4"


@dataclass(frozen=True)
class Mpeg2(VideoCodec):
    """MPEG-2 video."""

    spec_name: ClassVar[str] = "mpeg2"


@dataclass(frozen=True)
class Vp9(VideoCodec):
    """VP9. Recognised but unsupported: building with it fails."""

    spec_name: ClassVar[str] = "vp9"


@dataclass(frozen=True)
class Aac(AudioCodec):
    """AAC."""

    spec_name: ClassVar[str] = "aac"


@dataclass(frozen=True)
class Ac3(AudioCodec):
    """Dolby Digital (AC-3)."""

    spec_name: ClassVar[str] = "ac3"


@dataclass(frozen=True)
class Ddp(AudioCodec):
    """Dolby Digital Plus (E-AC-3)."""

    spec_name: ClassVar[str] = "ddp"


@dataclass(frozen=True)
class Dts(AudioCodec):
    """DTS. Recognised but unsupported: building with it fails."""

    spec_name: ClassVar[str] = "dts"


@dataclass(frozen=True)
class DtsX(AudioCodec):
    """DTS:X, an alias of DTS. Recognised but unsupported."""

    spec_name: ClassVar[str] = "dtsx"


@dataclass(frozen=True)
class Flac(AudioCodec):
    """FLAC."""

    spec_name: ClassVar[str] = "flac"


@dataclass(frozen=True)
class Mp3(AudioCodec):
    """MPEG Audio Layer III."""

    spec_name: ClassVar[str] = "mp3"


@dataclass(frozen=True)
class Mp2(AudioCodec):
    """MPEG-1 Audio Layer II."""

    spec_name: ClassVar[str] = "mp2"


@dataclass(frozen=True)
class Opus(AudioCodec):
    """Opus."""

    spec_name: ClassVar[str] = "opus"


@dataclass(frozen=True)
class TrueHd(AudioCodec):
    """Dolby TrueHD. Recognised but unsupported: building with it fails."""

    spec_name: ClassVar[str] = "truehd"


@dataclass(frozen=True)
class Atmos(AudioCodec):
    """Dolby Atmos, an alias of TrueHD. Recognised but unsupported."""

    spec_name: ClassVar[str] = "atmos"


@dataclass(frozen=True)
class Pgs(SubtitleCodec):
    """Blu-ray PGS bitmap subtitles."""

    spec_name: ClassVar[str] = "pgs"


@dataclass(frozen=True)
class Srt(SubtitleCodec):
    """SubRip text subtitles."""

    spec_name: ClassVar[str] = "srt"


@dataclass(frozen=True)
class Ass(SubtitleCodec):
    """Advanced SubStation Alpha subtitles."""

    spec_name: ClassVar[str] = "ass"


@dataclass(frozen=True)
class Ssa(SubtitleCodec):
    """SubStation Alpha subtitles, the predecessor of ASS."""

    spec_name: ClassVar[str] = "ssa"


@dataclass(frozen=True)
class VobSub(SubtitleCodec):
    """DVD VobSub bitmap subtitles."""

    spec_name: ClassVar[str] = "vobsub"


@dataclass(frozen=True)
class DvbSub(SubtitleCodec):
    """DVB bitmap subtitles."""

    spec_name: ClassVar[str] = "dvbsub"


@dataclass(frozen=True)
class WebVtt(SubtitleCodec):
    """WebVTT text subtitles."""

    spec_name: ClassVar[str] = "webvtt"


def _with_params(fields: dict[str, object], **params: str | None) -> dict[str, object]:
    """Adds the parameters that were given."""
    return fields | {key: value for key, value in params.items() if value is not None}


AV1 = Av1()
AVC = Avc()
HEVC = Hevc()
MPEG4 = Mpeg4()
MPEG2 = Mpeg2()
VP9 = Vp9()
AAC = Aac()
AC3 = Ac3()
DDP = Ddp()
DTS = Dts()
DTSX = DtsX()
FLAC = Flac()
MP3 = Mp3()
MP2 = Mp2()
OPUS = Opus()
TRUEHD = TrueHd()
ATMOS = Atmos()
PGS = Pgs()
SRT = Srt()
ASS = Ass()
SSA = Ssa()
VOBSUB = VobSub()
DVBSUB = DvbSub()
WEBVTT = WebVtt()
