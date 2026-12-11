# mkvstub

Build minimal reproducer MKV files for tests.

Describe a file with a typed Python builder or a TOML spec, and mkvstub
writes the smallest Matroska file that mpv, VLC and ffmpeg load and play
without errors. Both front ends produce identical bytes. Two command-line
tools go with it: `mkv2toml` turns an existing MKV file back into a spec, so
a file that breaks something can be boiled down to a reproducer, and
`toml2mkv` builds a spec into a file without Python.

```py
from mkvstub import MkvBuilder, codec

data = (
    MkvBuilder(name="Test file")
    .video(name="foo", codec=codec.HEVC)
    .audio(name="bar", lang="ja", codec=codec.OPUS)
    .subtitle(name="Dialogue", lang="enm", codec=codec.ASS)
    .attachment(name="MyFont.ttf", content_type="font/ttf")
    .build()
)
```

## What's in a file

Every track holds real frames, written from scratch: two frames of grey
video, silent audio that lasts as long, and one subtitle. Each codec's
configuration (`CodecPrivate`) is real too, so players, ffprobe and
mkvmerge read every track as they would one from a real file. With small
video, files are a few hundred bytes. At the default 1080p, HEVC and AV1
stay under a kilobyte, while AVC (8 KB) and MPEG-4 (24 KB) grow with the
picture.

Output is deterministic: the same spec always gives the same bytes, with no
dates or random UIDs.

## Installing

mkvstub is a Python package with a Rust core, so building it needs a Rust
toolchain.

Add the Python library to a project with uv:

```sh
uv add git+https://github.com/alpha-tango-kilo/mkvstub
```

Install the `mkv2toml` and `toml2mkv` commands with cargo:

```sh
cargo install --locked --git https://github.com/alpha-tango-kilo/mkvstub mkvstub-cli
```

## Python

`MkvBuilder` takes keyword arguments only and validates each call as it's
made, so a bad value raises (`MkvstubError`) at the call that gave it. Every
file needs at least one video track; a missing one is reported by `build()`.

```py
from fractions import Fraction

from mkvstub import FPS_59_94, MkvBuilder, Tag, codec

builder = (
    MkvBuilder(tags={"ARTIST-eng": "Someone", "MY-TAG": Tag("x", lang="pt-BR")})
    .video(
        codec=codec.Hevc(profile="main10", tier="high", level="5.1"),
        width=3840,
        height=2160,
        colour_space="bt2020nc",
        colour_transfer="pq",
        dv_profile="8.1",
        frame_rate=FPS_59_94,
    )
    .audio(codec=codec.DDP, channel_layout="5.1", default=True)
    .subtitle(codec=codec.PGS, lang="pt-BR", forced=True)
)

# The file's bytes, and the same file as a TOML spec.
data = builder.build()
toml = builder.to_toml()

# The file, written to a temporary path that's deleted on exit.
with builder.tempfile() as path:
    ...
```

`write_tempfile(data)` does the same for bytes you already have, and
`MkvBuilder.from_toml(text)` and `MkvBuilder.from_file(path)` load a TOML
spec.

Codecs are constants in `mkvstub.codec` (`codec.AVC`, `codec.OPUS`, …).
Video codecs with parameters can also be called: `codec.Avc(profile="main",
level="5.1")`. Everything is typed, so a type checker catches misspelt
codecs, layouts and parameters.

## TOML specs

A spec file has the same fields as the builder:

```toml
name = "Test file"

[[video]]
name = "foo"
codec = "hevc"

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
```

Tracks are numbered in the order their tables appear, which needn't group
the kinds together: a file can start with a subtitle track. In Python,
they're numbered in the order they're added.

A JSON Schema for spec files is in
[`schema/mkvstub.schema.json`](schema/mkvstub.schema.json). Editors that
support schemas for TOML, such as Taplo and Tombi, use it when a spec starts
with:

```toml
#:schema https://raw.githubusercontent.com/alpha-tango-kilo/mkvstub/main/schema/mkvstub.schema.json
```

## `mkv2toml`

```sh
mkv2toml a.mkv b.mkv            # writes a.mkv.toml and b.mkv.toml
mkv2toml a.mkv -o spec.toml     # one file, to a path of your choice
mkv2toml a.mkv -o -             # one file, to standard output
```

Specs are written with every field explicit, defaults included, and start
with the schema line above. An existing spec file is only replaced with
`-f`/`--overwrite`.

Anything a spec can't describe is left out, with a warning on standard
error: tracks of other codecs, profiles mkvstub doesn't write (such as
H.264's High 10), colour values without a name, and tags that target
chapters or editions. `--skip-statistics` also leaves out the tags muxers
add on their own: mkvmerge's statistics tags (`BPS`, `DURATION`,
`NUMBER_OF_FRAMES`, `NUMBER_OF_BYTES` and `_STATISTICS_*`), and ffmpeg's
`ENCODER` and track `DURATION` tags.

A video track's colour comes from Matroska's `Colour` element, or, where
that leaves it unspecified, from the codec's own headers: the SPS for H.264
and H.265, the sequence header for AV1, in `CodecPrivate` or, if they're
only sent in-band, the first frame. Most encoders signal colour only there.

`mkv2toml` reads only a file's headers and the first frame of each audio and
video track, so it's quick on large files.

## `toml2mkv`

```sh
toml2mkv a.mkv.toml b.toml      # writes a.mkv and b.mkv
toml2mkv a.toml -o file.mkv     # one spec, to a path of your choice
toml2mkv a.toml -o -            # one spec, to standard output
```

Each file is written next to its spec, with `.toml` replaced by `.mkv`, so
`mkv2toml`'s `a.mkv.toml` builds back into `a.mkv`. As with `mkv2toml`, an
existing file is only replaced with `-f`/`--overwrite`, and a spec that
can't be built is reported without stopping the others. A spec that isn't
valid is reported with the line at fault.

## Reference

### Every track

| Field | Default | |
|---|---|---|
| `codec` | required | See [Codecs](#codecs). |
| `name` | none | |
| `lang` | `und` | ISO 639-1 (`ja`), 639-2 (`ger`, `deu`), 639-3 (`enm`) or BCP-47 (`pt-BR`). |
| `default` | first video track only | |
| `forced` | `false` | |
| `tags` | none | See [Tags](#tags). |

### Video

| Field | Default | |
|---|---|---|
| `width`, `height` | 1920×1080 | Even for AVC and HEVC. |
| `profile`, `level`, `tier` | per codec | See [Codecs](#codecs). |
| `colour_space` | `yuv` (unspecified) | `yuv`, `rgb`, `bt709`, `bt601`, `bt470bg`, `bt2020nc`, `bt2020c`. All but `yuv` and `rgb` also set the matching primaries. |
| `colour_transfer` | unspecified | `bt709`, `bt601`, `bt470bg`, `linear`, `srgb`, `bt2020-10`, `bt2020-12`, `pq`, `hlg` |
| `dv_profile` | none | Dolby Vision: `5`, `7`, `8.1`, `8.2`, `8.4` (HEVC); `9` (AVC); `10.0`, `10.1`, `10.2`, `10.4` (AV1). A plain `8` or `10` means `8.1` or `10.1`. In Python, always a string. |
| `hdr10_plus` | `false` | HDR10+ dynamic metadata (SMPTE ST 2094-40) in every frame. HEVC and AV1 only. |
| `fourcc` | none | Store the track as Video for Windows does (`V_MS/VFW/FOURCC`), with this FourCC: `XVID`, `DIVX`, `DX50`, `FMP4` or `MP4V`. MPEG-4 Part 2 only. |
| `frame_rate` | 24000/1001 | An integer (`25`) or a ratio (`"24000/1001"`); in Python, an `int` or a `Fraction`, with `FPS_23_976`, `FPS_29_97` and `FPS_59_94` provided. Every video track in a file shares one frame rate. |

A file lasts two video frames.

Dolby Vision writes the configuration record and, for the profiles that
have them, an RPU in every frame. HDR10+ writes a prefix SEI (HEVC) or a
metadata OBU (AV1) in every frame, with fixed values for one window over the
whole picture. Its base layer is 10-bit except in
profile 9, so with Dolby Vision HEVC defaults to `main10` and AV1 is written
in 10-bit.

### Audio

| Field | Default | |
|---|---|---|
| `channel_layout` | `2.0` | `1.0`, `2.0`, `2.1`, `3.0`, `4.0`, `5.0`, `5.1`, `6.1`, `7.1` |

A layout's name counts speakers, full-range then LFE, not where they are:
each codec uses its own arrangement, so ffmpeg may call the same layout
`5.1(side)` in one codec and `5.1` in another.

### Attachments

Both `name` and `content_type` are required. The content is a stub: a 1×1
image for `image/gif`, `image/jpeg`, `image/png` and `image/tiff`, and a
single byte otherwise.

### Tags

Tag names follow ffmpeg's convention, so they read the same as in ffprobe:
`TITLE` is a tag in no particular language (`und`), and `TITLE-jpn` is
`TITLE` in Japanese. The suffix after the last `-` must be a lower-case 2-
or 3-letter ISO 639 code. For a name containing `-`, or a BCP-47 language,
use the explicit form:

```toml
"MY-TAG" = { value = "x", lang = "pt-BR" }
```

In Python, that's `{"MY-TAG": Tag("x", lang="pt-BR")}`. Tags go on the file
(`tags` in the spec, or `MkvBuilder(tags=...)`) or on any track.

### Codecs

| Kind | Codec | Name | Parameters and layouts |
|---|---|---|---|
| Video | AV1 | `av1` | profile `main`; levels `2.0` to `6.3` (default `4.0`) |
| | H.264 | `avc` (`h264`) | profiles `baseline`, `main`, `high` (default); levels `1` to `6.2` (default `4`) |
| | H.265 | `hevc` (`h265`) | profiles `main` (default), `main10`; tiers `main` (default), `high` (level 4 and up); levels `1` to `6.2` (default `4`) |
| | MPEG-4 Part 2 | `mpeg4` | |
| | MPEG-2 | `mpeg2` (`mpeg-2`, `mpeg2video`) | Main profile, at the smallest level that fits the size. Frame rates are MPEG-2's own: 24000/1001, 24, 25, 30000/1001, 30, 50, 60000/1001 and 60, or one of them times (n + 1) / (d + 1), with n up to 3 and d up to 31. |
| | VP9 | `vp9` | not yet supported |
| Audio | AAC | `aac` | `1.0`, `2.0`, `3.0`, `4.0`, `5.0`, `5.1`, `7.1` |
| | Dolby Digital | `ac3` | `1.0`, `2.0`, `2.1`, `3.0`, `4.0`, `5.0`, `5.1` |
| | Dolby Digital Plus | `ddp` (`eac3`) | as AC-3 |
| | DTS | `dts` | not yet supported |
| | DTS:X | `dtsx` | not yet supported |
| | FLAC | `flac` | all but `2.1` |
| | MP3 | `mp3` | `1.0`, `2.0` |
| | MP2 | `mp2` | `1.0`, `2.0` |
| | Opus | `opus` | all but `2.1` |
| | Dolby TrueHD | `truehd` | not yet supported |
| | Dolby Atmos | `atmos` | not yet supported |
| Subtitle | PGS | `pgs` | |
| | SubRip | `srt` (`subrip`) | |
| | ASS | `ass` | |
| | SSA | `ssa` | |
| | VobSub | `vobsub` | |
| | DVB | `dvbsub` (`dvb`, `dvb_subtitle`) | |
| | WebVTT | `webvtt` (`vtt`) | |

Codec names are case-insensitive. Unsupported codecs can be named in a spec,
and `mkv2toml` reads them, but building a file with one raises
`UnsupportedCodecError`: mkvstub can't yet write their frames.

## Development

The tasks are [`just`](https://github.com/casey/just) recipes:

| Recipe | |
|---|---|
| `just dev` | Create the virtual environment and build the extension in place. |
| `just fmt` | Format Rust (nightly rustfmt) and Python (ruff). |
| `just lint` | Formatting, clippy, ruff and ty checks. |
| `just test-rust` | Rust unit, snapshot and round-trip tests. |
| `just test-py` | Python tests that don't need the players. |
| `just fetch-players` | Download the pinned mpv and VLC AppImages into `tools/`. |
| `just test-players` | Run every generated file through ffprobe, ffmpeg, mkvmerge, mpv, VLC and `mkv2toml`. |
| `just schema` | Regenerate the JSON Schema. |
| `just verify` | Everything. |

The player tests also need ffmpeg, ffprobe and mkvmerge on `PATH`. They run
mpv and VLC with a throwaway home directory, so your own configuration is
never read or changed.
