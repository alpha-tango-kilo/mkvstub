"""Behaviour of the Python builder."""

import re
from fractions import Fraction
from pathlib import Path

import pytest

from mkvstub import (
    FPS_23_976,
    FPS_29_97,
    FPS_59_94,
    MkvBuilder,
    MkvstubError,
    Tag,
    UnsupportedCodecError,
    codec,
    write_tempfile,
)

EBML_MAGIC = bytes.fromhex("1a45dfa3")


# A small video track, which every file needs, in TOML.
VIDEO_TOML = '[[video]]\ncodec = "avc"\nwidth = 16\nheight = 16\n'


def video() -> MkvBuilder:
    """A builder with a small video track, which every file needs."""
    return MkvBuilder().video(codec=codec.AVC, width=16, height=16)


def srt_file() -> MkvBuilder:
    return (
        MkvBuilder(name="Test file", tags={"ENCODER": "x"})
        .video(codec=codec.AVC, width=16, height=16)
        .subtitle(codec=codec.SRT, name="Dialogue", lang="enm", forced=True)
    )


def test_builds_an_mkv() -> None:
    assert video().build().startswith(EBML_MAGIC)


def test_build_needs_a_video_track() -> None:
    # Tracks can be added in any order, so the builder accepts a file without
    # video until it's built.
    builder = MkvBuilder().subtitle(codec=codec.SRT)
    with pytest.raises(MkvstubError, match="a file needs at least one video track"):
        builder.build()


def test_toml_needs_a_video_track() -> None:
    with pytest.raises(MkvstubError, match="a file needs at least one video track"):
        MkvBuilder.from_toml('[[subtitle]]\ncodec = "srt"\n')


def test_output_is_deterministic() -> None:
    assert srt_file().build() == srt_file().build()


def test_builder_and_toml_build_the_same_bytes() -> None:
    toml = f"""
        name = "Test file"
        tags = {{ ENCODER = "x" }}
        {VIDEO_TOML}
        [[subtitle]]
        codec = "srt"
        name = "Dialogue"
        lang = "enm"
        forced = true
    """
    assert MkvBuilder.from_toml(toml).build() == srt_file().build()


def test_tracks_are_numbered_in_the_order_given() -> None:
    builder = (
        MkvBuilder()
        .subtitle(codec=codec.SRT)
        .video(codec=codec.AVC, width=16, height=16)
    )
    toml = builder.to_toml()
    assert toml.index("[[subtitle]]") < toml.index("[[video]]")
    assert MkvBuilder.from_toml(toml).build() == builder.build()
    assert builder.build() != srt_file().build()
    # Adding to a spec in the default order keeps it.
    builder = (
        MkvBuilder.from_toml(VIDEO_TOML)
        .subtitle(codec=codec.SRT)
        .audio(codec=codec.OPUS)
    )
    assert MkvBuilder.from_toml(builder.to_toml()).build() == builder.build()
    toml = builder.to_toml()
    assert (
        toml.index("[[video]]") < toml.index("[[subtitle]]") < toml.index("[[audio]]")
    )


def test_toml_round_trips() -> None:
    builder = srt_file()
    assert MkvBuilder.from_toml(builder.to_toml()).build() == builder.build()


def test_to_toml_writes_only_what_was_given() -> None:
    toml = MkvBuilder().subtitle(codec=codec.SRT).to_toml()
    assert toml == '[[subtitle]]\ncodec = "srt"\n'
    toml = MkvBuilder().subtitle(codec=codec.SRT, lang="und", forced=False).to_toml()
    assert toml == '[[subtitle]]\ncodec = "srt"\nlang = "und"\nforced = false\n'


def test_from_file(tmp_path: Path) -> None:
    path = tmp_path / "spec.toml"
    path.write_text(VIDEO_TOML, encoding="utf-8")
    assert MkvBuilder.from_file(path).build() == video().build()


@pytest.mark.parametrize(
    "unsupported", [codec.DTS, codec.DTSX, codec.TRUEHD, codec.ATMOS]
)
def test_unsupported_audio_codecs_raise(unsupported: codec.AudioCodec) -> None:
    with pytest.raises(UnsupportedCodecError, match="is not supported"):
        MkvBuilder().audio(codec=unsupported)


def test_unsupported_video_codec_raises() -> None:
    with pytest.raises(UnsupportedCodecError, match="vp9 is not supported"):
        MkvBuilder().video(codec=codec.VP9)


def test_unsupported_is_an_mkvstub_error() -> None:
    assert issubclass(UnsupportedCodecError, MkvstubError)
    assert issubclass(MkvstubError, ValueError)


def test_errors_raise_at_the_call_and_leave_the_builder_unchanged() -> None:
    builder = MkvBuilder().subtitle(codec=codec.SRT)
    before = builder.to_toml()
    with pytest.raises(MkvstubError, match="subtitle track 2: invalid language"):
        builder.subtitle(codec=codec.SRT, lang="qqq")
    assert builder.to_toml() == before


def test_tag_suffixes_and_explicit_form() -> None:
    builder = MkvBuilder(tags={"TITLE-jpn": "t", "MY-TAG": Tag("v", lang="fr")})
    toml = builder.to_toml()
    assert '[tags]\nTITLE-jpn = "t"' in toml
    assert '[tags.MY-TAG]\nvalue = "v"\nlang = "fr"' in toml


def test_invalid_tag_suffix_raises() -> None:
    with pytest.raises(MkvstubError, match='invalid file tags: tag "FOO-jp"'):
        MkvBuilder(tags={"FOO-jp": "x"})


@pytest.mark.parametrize(
    ("rate", "toml"),
    [
        (25, "frame_rate = 25"),
        (FPS_29_97, 'frame_rate = "30000/1001"'),
        (Fraction(50, 2), "frame_rate = 25"),
    ],
)
def test_frame_rates(rate: int | Fraction, toml: str) -> None:
    assert toml in MkvBuilder().video(codec=codec.AVC, frame_rate=rate).to_toml()


def test_frame_rate_is_written_only_when_given() -> None:
    assert "frame_rate" not in MkvBuilder().video(codec=codec.AVC).to_toml()
    toml = MkvBuilder().video(codec=codec.AVC, frame_rate=FPS_23_976).to_toml()
    assert 'frame_rate = "24000/1001"' in toml


def test_video_tracks_share_a_frame_rate() -> None:
    builder = MkvBuilder().video(codec=codec.AVC, frame_rate=FPS_59_94)
    with pytest.raises(MkvstubError, match="video track 2: frame rate 25 differs"):
        builder.video(codec=codec.AVC, frame_rate=25)


def test_invalid_codec_parameter_raises() -> None:
    with pytest.raises(
        MkvstubError,
        match=re.escape('invalid codec parameter: unknown avc level "4.0"'),
    ):
        MkvBuilder.from_toml('[[video]]\ncodec = "avc"\nlevel = "4.0"')


def test_hevc_high_tier_needs_level_4() -> None:
    builder = MkvBuilder()
    with pytest.raises(MkvstubError, match="HEVC level 3 has no high tier"):
        builder.video(codec=codec.Hevc(tier="high", level="3"))


def test_invalid_toml_raises() -> None:
    with pytest.raises(MkvstubError, match="missing field `codec`"):
        MkvBuilder.from_toml("[[audio]]\nname = 'x'")


def test_tempfile_is_deleted_on_exit() -> None:
    builder = video()
    with builder.tempfile() as path:
        assert path.suffix == ".mkv"
        assert path.read_bytes() == builder.build()
    assert not path.exists()


def test_write_tempfile() -> None:
    with write_tempfile(b"data") as path:
        assert path.read_bytes() == b"data"
    assert not path.exists()


def test_av1_levels_are_named_as_in_the_standard() -> None:
    builder = MkvBuilder()
    builder.video(codec=codec.Av1(level="5.1"))
    with pytest.raises(MkvstubError, match=r"unknown av1 level \"5\""):
        builder.video(codec=codec.Av1(level="5"))  # ty: ignore[invalid-argument-type]


def test_dolby_vision_profiles() -> None:
    builder = MkvBuilder().video(codec=codec.HEVC, dv_profile="8.4")
    builder.video(codec=codec.AV1, dv_profile="10")
    assert "dv_profile = 8.4" in builder.to_toml()
    assert MkvBuilder.from_toml(builder.to_toml()).to_toml() == builder.to_toml()
    with pytest.raises(MkvstubError, match="is for hevc, not avc"):
        builder.video(codec=codec.AVC, dv_profile="8")
    with pytest.raises(MkvstubError, match="needs a 10-bit base layer"):
        builder.video(codec=codec.Hevc(profile="main"), dv_profile="5")
