#!/usr/bin/env bash
# Download pinned, self-contained mpv and VLC AppImages into tools/ for the
# player tests. Idempotent: a file whose sha256 already matches is kept.
set -euo pipefail

root="$(readlink --canonicalize "$(dirname -- "${BASH_SOURCE[0]}")/..")"
tools="${root}/tools"

# name | url | sha256
players=(
  "mpv|https://github.com/pkgforge-dev/mpv-AppImage/releases/download/v0.42.0%402026-11-07_1794059289/mpv-v0.42.0-anylinux-x86_64.AppImage|c9c367a4038e85b8061ecf974521f56692f68df06f3b2cc37990ab1f43ed6203"
  "vlc|https://github.com/ivan-hc/VLC-appimage/releases/download/20261201-070752/VLC-media-player_3.0.24-4-archimage5.0-x86_64.AppImage|776b468956537676d1e34b8f782d39a57bb3d1624a1cdc64bc78b046e4856bbe"
)

for entry in "${players[@]}"; do
  IFS='|' read -r name url sha256 <<<"${entry}"
  dir="${tools}/${name}"
  target="${dir}/${name}.AppImage"
  mkdir --parents "${dir}"

  if [[ -f "${target}" ]] \
    && sha256sum --check --status <<<"${sha256}  ${target}"; then
    echo "${name}: up to date"
    continue
  fi

  echo "${name}: downloading ${url}"
  curl --fail --location --silent --show-error \
    --output "${target}.part" "${url}"
  if ! sha256sum --check --status <<<"${sha256}  ${target}.part"; then
    echo "${name}: sha256 mismatch, refusing to install" >&2
    rm --force "${target}.part"
    exit 1
  fi
  mv --force "${target}.part" "${target}"
  chmod +x "${target}"
  echo "${name}: installed ${target}"
done
