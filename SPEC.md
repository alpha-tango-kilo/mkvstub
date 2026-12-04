Aim: a Python library, written in either Rust or Python, that provides convenient methods of building minimal reproducer MKVs for tests.

Output: in-memory `bytes` buffers of MKV files, with convenience methods for writing them to a tempfile with cleanup

Interface:
1. Builder methods, e.g.
```py

from mkvstub import codec
from mkvstub import MkvBuilder

MkvBuilder(name="Test file")
    .video(name="foo", codec=codec.HEVC)
    .audio(name="bar", lang="ja", codec=codec.OPUS)
    .subtitle(name="Dialogue", lang="enm", codec=codec.ASS)
    .attachment(name="MyFont.ttf", content_type="font/ttf")
    .build()
```
These should all be type checked, use kwargs, and validate codec/language.

2. TOML specification files, e.g.

```toml
name = "Test file"

[[video]]
name = "foo"
codec = "hevc"

[[audio]]
name = "bar"
codec = "opus"

[[subtitle]]
name = "Dialogue"
lang = "enm"
codec = "ASS"

[[attachment]]
name = "MyFont.ttf"
content_type = "font/ttf"
```

When the video file is made all the tracks are empty/zero-length.
The aim is as few bytes as possible to be valid.
Test against `mpv`, `vlc`, and `ffmpeg` to ensure the file loads and plays without errors.

There should also be a separate utility binary (pure Rust, doesn't need a Python wheel wrapper) that takes an MKV and turns it into a TOML specification.

The following attributes should be supported:
All (video, audio, subs):
- Name
- Language
- Default (should be True by default for the first video track)
- Forced
- Codec
- Tags
Video:
- Resolution
- Colour space
- Colour transfer
- Dolby vision profile
Audio:
- Channels (int, e.g. 6)
- Channel layout (str, e.g. "5.1")
Attachment (don't include "all"):
- Name
- Content type

Tags should be supported, globally and per-track

The following codecs should be supported:
Video:
- AV1
- AVC
- HEVC (including different tiers and levels)
- MPEG-4
- VP9
Audio:
- AAC
- AC3
- DDP
- DTS
- DTS:X
- FLAC
- MP3
- Opus
- TrueHD
- Atmos
Subtitle:
- PGS
- SubRip
- ASS
- VobSub
- WebVTT
