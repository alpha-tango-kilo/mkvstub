set shell := ["bash", "-euo", "pipefail", "-c"]

# List recipes
default:
    @just --list

# Download pinned mpv and VLC AppImages into tools/
fetch-players:
    scripts/fetch-players.sh

# Point git at the repo's hooks (pre-commit runs `just lint`)
install-hooks:
    git config core.hooksPath scripts/git-hooks

# Create the venv and build the extension in place
dev:
    uv sync
    uv run maturin develop --uv

# Regenerate the JSON Schema for spec files
schema:
    mkdir --parents schema
    MKVSTUB_UPDATE_SCHEMA=1 cargo test --package mkvstub-core schema_is_up_to_date

# Format Rust and Python
fmt:
    cargo +nightly fmt --all
    uv run ruff format

# Formatting and lint checks (must be clean before every commit)
lint:
    cargo +nightly fmt --all --check
    cargo clippy --workspace --all-targets -- --deny warnings
    uv run ruff format --check
    uv run ruff check
    uv run ty check

# Rust unit, snapshot and round-trip tests
test-rust:
    cargo test --workspace

# Python tests that don't need external players
test-py: dev
    uv run pytest -m "not players"

# Run generated files through mpv, VLC, ffmpeg, mkvmerge and mkv2toml
test-players: dev
    cargo build --package mkvstub-cli
    uv run pytest -m players

# Everything
verify: lint test-rust test-py test-players
