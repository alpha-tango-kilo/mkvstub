"""Behaviour of the Python builder. Only SRT is implemented so far, so
files are built from SRT tracks."""

import re
from pathlib import Path

import pytest

from mkvstub import (
    MkvBuilder,
    MkvstubError,
    Tag,
    UnsupportedCodecError,
    codec,
    write_tempfile,
)

EBML_MAGIC = bytes.fromhex("1a45dfa3")


def srt_file() -> MkvBuilder:
    return MkvBuilder(name="Test file", tags={"ENCODER": "x"}).subtitle(
        codec=codec.SRT, name="Dialogue", lang="enm", forced=True
    )


def test_builds_an_mkv() -> None:
    assert MkvBuilder().subtitle(codec=codec.SRT).build().startswith(EBML_MAGIC)


def test_output_is_deterministic() -> None:
    assert srt_file().build() == srt_file().build()


def test_builder_and_toml_build_the_same_bytes() -> None:
    toml = """
        name = "Test file"
        tags = { ENCODER = "x" }
        [[subtitle]]
        codec = "srt"
        name = "Dialogue"
        lang = "enm"
        forced = true
    """
    assert MkvBuilder.from_toml(toml).build() == srt_file().build()


def test_toml_round_trips() -> None:
    builder = srt_file()
    assert MkvBuilder.from_toml(builder.to_toml()).build() == builder.build()


def test_to_toml_leaves_out_defaults() -> None:
    toml = MkvBuilder().subtitle(codec=codec.SRT, lang="und", forced=False).to_toml()
    assert toml == '[[subtitle]]\ncodec = "srt"\n'


def test_from_file(tmp_path: Path) -> None:
    path = tmp_path / "spec.toml"
    path.write_text('[[subtitle]]\ncodec = "srt"\n', encoding="utf-8")
    assert (
        MkvBuilder.from_file(path).build()
        == MkvBuilder().subtitle(codec=codec.SRT).build()
    )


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


def test_invalid_codec_parameter_raises() -> None:
    with pytest.raises(
        MkvstubError,
        match=re.escape('invalid codec parameter: unknown avc level "4.0"'),
    ):
        MkvBuilder.from_toml('[[video]]\ncodec = "avc"\nlevel = "4.0"')


def test_invalid_toml_raises() -> None:
    with pytest.raises(MkvstubError, match="missing field `codec`"):
        MkvBuilder.from_toml("[[audio]]\nname = 'x'")


def test_tempfile_is_deleted_on_exit() -> None:
    builder = MkvBuilder().subtitle(codec=codec.SRT)
    with builder.tempfile() as path:
        assert path.suffix == ".mkv"
        assert path.read_bytes() == builder.build()
    assert not path.exists()


def test_write_tempfile() -> None:
    with write_tempfile(b"data") as path:
        assert path.read_bytes() == b"data"
    assert not path.exists()
