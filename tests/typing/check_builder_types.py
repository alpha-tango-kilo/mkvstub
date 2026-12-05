"""Static typing checks, run by `ty check` (not by pytest).

Every `ty: ignore` marks a line that must be a type error: `ty` reports
an unused ignore as an error, so if one of these stops being a type error,
the check fails.
"""

from mkvstub import FPS_59_94, MkvBuilder, codec

# Correct usage type-checks.
MkvBuilder(name="x").video(codec=codec.HEVC).audio(
    codec=codec.OPUS, channel_layout="5.1"
)
MkvBuilder().video(codec=codec.Hevc(tier="high"), colour_space="bt2020nc")
MkvBuilder().video(codec=codec.Avc(profile="main", level="3.1"))
MkvBuilder().video(codec=codec.AVC, frame_rate=FPS_59_94).video(
    codec=codec.AVC, frame_rate=25
)

# A codec of the wrong kind.
MkvBuilder().video(codec=codec.OPUS)  # ty: ignore[invalid-argument-type]
MkvBuilder().audio(codec=codec.HEVC)  # ty: ignore[invalid-argument-type]
MkvBuilder().subtitle(codec=codec.AAC)  # ty: ignore[invalid-argument-type]

# Values outside their Literal types.
codec.Hevc(tier="ultra")  # ty: ignore[invalid-argument-type]
codec.Avc(level="4.0")  # ty: ignore[invalid-argument-type]
codec.Avc(profile="high10")  # ty: ignore[invalid-argument-type]
codec.Hevc(level="4.0")  # ty: ignore[invalid-argument-type]
codec.Hevc(profile="main12")  # ty: ignore[invalid-argument-type]
codec.Av1(level="4")  # ty: ignore[invalid-argument-type]
MkvBuilder().video(codec=codec.HEVC, dv_profile="6")  # ty: ignore[invalid-argument-type]
MkvBuilder().video(codec=codec.HEVC, dv_profile=8)  # ty: ignore[invalid-argument-type]
MkvBuilder().video(codec=codec.HEVC, dv_profile=8.1)  # ty: ignore[invalid-argument-type]
codec.Av1(profile="high")  # ty: ignore[invalid-argument-type]
MkvBuilder().audio(codec=codec.AAC, channel_layout="stereo")  # ty: ignore[invalid-argument-type]
MkvBuilder().audio(codec=codec.AAC, channels=6)  # ty: ignore[unknown-argument]
MkvBuilder().video(codec=codec.AVC, colour_space="xyz")  # ty: ignore[invalid-argument-type]
MkvBuilder().video(codec=codec.AVC, frame_rate=23.976)  # ty: ignore[invalid-argument-type]

# Keyword-only arguments and required fields.
MkvBuilder().video(codec.AVC)  # ty: ignore[missing-argument, too-many-positional-arguments]
MkvBuilder().audio()  # ty: ignore[missing-argument]
MkvBuilder().attachment(name="a.ttf")  # ty: ignore[missing-argument]
