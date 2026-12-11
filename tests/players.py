"""Runs generated files through the players and inspection tools, isolated
from the user's own configuration.

mpv and VLC are the pinned AppImages in `tools/` (`just fetch-players`), or
the paths in `MKVSTUB_MPV` and `MKVSTUB_VLC`. mkv2toml is the debug build in
`target/`, or the path in `MKVSTUB_MKV2TOML`. ffmpeg, ffprobe and mkvmerge
come from `PATH`.
"""

import json
import os
import re
import shutil
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "tools"
MPV = Path(os.environ.get("MKVSTUB_MPV", TOOLS / "mpv" / "mpv.AppImage"))
VLC = Path(os.environ.get("MKVSTUB_VLC", TOOLS / "vlc" / "vlc.AppImage"))
MKV2TOML = Path(
    os.environ.get("MKVSTUB_MKV2TOML", ROOT / "target" / "debug" / "mkv2toml")
)
TIMEOUT = 60

# VLC log lines at warning or error level that don't indicate a problem with
# the file. Everything else at those levels fails the test.
VLC_ALLOWED = [
    # There's no display or D-Bus session, so VLC's interfaces fail to load.
    re.compile(r"main interface error: no suitable interface module"),
    re.compile(
        r'main libvlc error: interface "globalhotkeys,none" initialization failed'
    ),
    # The AppImage lacks some optional plugins' libraries (network access,
    # avformat). None of them is used to play a local MKV.
    re.compile(r"main libvlc warning: cannot load module"),
    # mkvstub leaves out Cues to keep files small.
    re.compile(r"mkv demux warning: no cues/empty cues found->seek won't be precise"),
    # VLC's Matroska demuxer logs these at the end of every file, including
    # files muxed by ffmpeg.
    re.compile(r"mkv demux warning: EOF$"),
    re.compile(r"mkv demux warning: cannot get block EOF\?$"),
    # VLC's AAC decoder outputs nothing for the first frame (decoder delay)
    # and says so; it does for AAC encoded by ffmpeg too.
    re.compile(r"faad decoder warning: decoded zero sample$"),
    # For AC-3, VLC tries a decoder before its packetizer has read a frame
    # header, so the sample rate is still 0; then it finds the rate and plays
    # through another decoder. It does this for AC-3 encoded by ffmpeg too.
    re.compile(r"main audio output error: too low audio sample frequency \(0\)$"),
    re.compile(r"main decoder error: failed to create audio output$"),
    # VLC probes avcodec for subtitles before choosing its own decoder.
    re.compile(
        r"avcodec decoder warning: refusing to decode non validated subtitle codec"
    ),
    # The dummy video output has nowhere to draw subtitles.
    re.compile(r"main decoder warning: no vout found, dropping subpicture"),
    re.compile(r"main decoder warning: can't get output subpicture"),
    re.compile(r"libass decoder warning: can't get spu buffer"),
]


# ffmpeg and ffprobe lines about streams ffmpeg can't identify or decode,
# which say nothing about the file:
#
# - attachments: ffmpeg picks an attachment's codec from its MIME type,
#   doesn't recognise most (including the IANA font types), and has no
#   decoder for any;
# - codecs ffmpeg doesn't support, listed in `FFMPEG_UNRECOGNISED_CODEC_IDS`.
#
# Each pattern's group is the stream index, so only lines about those streams
# are skipped.
FFMPEG_UNRECOGNISED_NOISE = [
    re.compile(
        r"Could not find codec parameters for stream (\d+) \(\w+: none\): unknown codec"
    ),
    re.compile(r"Unsupported codec with id \d+ for input stream (\d+)$"),
]

# Matroska codec IDs ffmpeg doesn't recognise. ffmpeg only reads WebVTT under
# WebM's `D_WEBVTT/SUBTITLES`.
FFMPEG_UNRECOGNISED_CODEC_IDS = {"S_TEXT/WEBVTT"}

# ffmpeg follows "Could not find codec parameters" with this hint.
FFMPEG_PROBE_HINT = "Consider increasing the value for the 'analyzeduration'"


@dataclass(frozen=True)
class Run:
    """The outcome of running a tool."""

    returncode: int
    output: list[str]
    stdout: str


def players_available() -> bool:
    """Whether every tool the player tests need is present."""
    return (
        MPV.is_file()
        and VLC.is_file()
        and MKV2TOML.is_file()
        and all(shutil.which(tool) for tool in ("ffmpeg", "ffprobe", "mkvmerge"))
    )


def _run(command: list[str], env: dict[str, str] | None = None) -> Run:
    result = subprocess.run(
        command, capture_output=True, text=True, timeout=TIMEOUT, env=env, check=False
    )
    output = [
        line for line in (result.stdout + result.stderr).splitlines() if line.strip()
    ]
    return Run(result.returncode, output, result.stdout)


def _isolated_env(home: Path) -> dict[str, str]:
    """An environment with no display, no D-Bus session and a throwaway home,
    so players never read or write the user's configuration."""
    env = {
        key: value
        for key, value in os.environ.items()
        if key not in {"DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"}
    }
    return env | {
        "HOME": str(home),
        "XDG_CONFIG_HOME": str(home / "config"),
        "XDG_CACHE_HOME": str(home / "cache"),
        "XDG_DATA_HOME": str(home / "data"),
        "XDG_STATE_HOME": str(home / "state"),
    }


def attachment_streams(info: dict[str, Any]) -> set[int]:
    """The indices of attachment streams in ffprobe's metadata."""
    return {s["index"] for s in info["streams"] if s["codec_type"] == "attachment"}


def ffmpeg_problems(lines: list[str], unrecognised: set[int]) -> list[str]:
    """ffmpeg or ffprobe output lines, without those about the given streams,
    which ffmpeg can't identify or decode."""
    problems = []
    after_unrecognised = False
    for line in lines:
        if after_unrecognised and FFMPEG_PROBE_HINT in line:
            after_unrecognised = False
            continue
        matches = (pattern.search(line) for pattern in FFMPEG_UNRECOGNISED_NOISE)
        match = next((m for m in matches if m), None)
        after_unrecognised = match is not None and int(match[1]) in unrecognised
        if not after_unrecognised:
            problems.append(line)
    return problems


def ffprobe(path: Path) -> tuple[list[str], dict[str, Any]]:
    """ffprobe's warnings and its stream, format, packet and frame metadata.
    Showing frames makes ffprobe decode every stream, subtitles included."""
    run = _run(
        [
            "ffprobe",
            "-v",
            "warning",
            "-show_streams",
            "-show_format",
            "-show_packets",
            "-show_frames",
            "-of",
            "json",
            str(path),
        ]
    )
    stdout_lines = set(run.stdout.splitlines())
    warnings = [line for line in run.output if line not in stdout_lines]
    info = json.loads(run.stdout)
    # Asked for both, ffprobe lists packets and frames together; decoded
    # subtitles are their own type.
    entries = info.pop("packets_and_frames", [])
    info["packets"] = [entry for entry in entries if entry["type"] == "packet"]
    info["frames"] = [entry for entry in entries if entry["type"] != "packet"]
    return warnings, info


def ffmpeg_decode(path: Path) -> Run:
    """Decode every stream, failing on any bitstream error."""
    return _run(
        [
            "ffmpeg",
            "-v",
            "warning",
            "-nostdin",
            "-err_detect",
            "explode",
            "-xerror",
            "-i",
            str(path),
            "-map",
            "0",
            "-c:s",
            "copy",
            "-f",
            "null",
            "-",
        ]
    )


def mkvmerge_identify(path: Path) -> dict[str, Any]:
    """mkvmerge's identification JSON."""
    return json.loads(_run(["mkvmerge", "-J", str(path)]).stdout)


def mkvmerge_remux(path: Path, output: Path, *, statistics: bool = False) -> None:
    """Remux a file with mkvmerge, with or without its statistics tags. The
    tracks keep their order: by default, mkvmerge puts video first."""
    flags = [] if statistics else ["--disable-track-statistics-tags"]
    identified = subprocess.run(
        ["mkvmerge", "--identification-format", "json", "--identify", str(path)],
        capture_output=True,
        timeout=TIMEOUT,
        check=True,
    )
    tracks = json.loads(identified.stdout)["tracks"]
    order = ",".join(f"0:{track['id']}" for track in tracks)
    subprocess.run(
        [
            "mkvmerge",
            "--quiet",
            *flags,
            "--track-order",
            order,
            "--output",
            str(output),
            str(path),
        ],
        timeout=TIMEOUT,
        check=True,
    )


def ffmpeg_remux(path: Path, output: Path) -> None:
    """Remux a file with ffmpeg, copying every stream."""
    subprocess.run(
        [
            "ffmpeg",
            "-v",
            "error",
            "-nostdin",
            "-i",
            str(path),
            "-map",
            "0",
            "-c",
            "copy",
            str(output),
        ],
        timeout=TIMEOUT,
        check=True,
    )


def mkv2toml(path: Path, *flags: str) -> tuple[str, list[str]]:
    """The spec mkv2toml reads from a file, and its warnings."""
    result = subprocess.run(
        [str(MKV2TOML), *flags, "--output", "-", str(path)],
        capture_output=True,
        text=True,
        timeout=TIMEOUT,
        check=True,
    )
    return result.stdout, result.stderr.splitlines()


def mpv(path: Path, selection: list[str]) -> Run:
    """Play with mpv, with no video or audio output, at warning level."""
    with tempfile.TemporaryDirectory(prefix="mkvstub-mpv-") as home:
        return _run(
            [
                str(MPV),
                "--no-config",
                # mpv's built-in scripts hook into loading and unloading. With
                # files this short one can be removed mid-hook, and mpv logs
                # "client removed during hook handling".
                "--load-auto-profiles=no",
                "--osc=no",
                "--ytdl=no",
                "--load-stats-overlay=no",
                "--load-console=no",
                "--load-select=no",
                "--load-positioning=no",
                "--load-commands=no",
                "--load-context-menu=no",
                "--vo=null",
                "--ao=null",
                "--no-msg-color",
                "--msg-level=all=warn",
                *selection,
                str(path),
            ],
            env=_isolated_env(Path(home)),
        )


def vlc(path: Path) -> Run:
    """Play with VLC, with dummy outputs, at debug level."""
    with tempfile.TemporaryDirectory(prefix="mkvstub-vlc-") as home:
        return _run(
            [
                str(VLC),
                "--ignore-config",
                "--no-one-instance",
                "--no-one-instance-when-started-from-file",
                "--intf=dummy",
                "--vout=dummy",
                "--aout=dummy",
                "--no-dbus",
                "--no-plugins-cache",
                "--play-and-exit",
                # Select the first subtitle track, so it's decoded.
                "--sub-track=0",
                "--verbose=2",
                str(path),
            ],
            env=_isolated_env(Path(home)),
        )


def vlc_problems(run: Run) -> list[str]:
    """VLC warnings and errors not on the allowlist."""
    return [
        line
        for line in run.output
        if re.search(r" (warning|error): ", line)
        and not any(allowed.search(line) for allowed in VLC_ALLOWED)
    ]
