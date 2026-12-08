#!/usr/bin/env bash
# Install the exact Linux x64 Blender used by the matrix. The only cached file
# is the compressed archive. Verify fresh downloads AND cache hits before use.
set -euo pipefail
version=${1:?Missing Blender version}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid Blender version: $version" >&2; exit 1; }
checksums="$(cd "$(dirname "$0")/checksums" && pwd)/$version.sha256"
[[ -f $checksums ]] || { echo "No reviewed checksum for Blender $version" >&2; exit 1; }
name="blender-$version-linux-x64"
archive="$name.tar.xz"
url="https://download.blender.org/release/Blender${version%.*}/$archive"
cache="${RUNNER_TEMP:?}/blender-archives"
mkdir -p "$cache"
cd "$cache"
if [[ ! -f $archive ]]; then
  echo "Downloading $url"
  curl --proto '=https' --proto-redir '=https' --fail --show-error --silent --location --remove-on-error \
    --retry 3 --retry-connrefused --connect-timeout 15 --max-time 300 --retry-max-time 360 \
    --output "$archive" "$url"
fi
sha256sum --check --strict "$checksums"
tar -xJf "$archive" -C "$RUNNER_TEMP"
bin="$RUNNER_TEMP/$name"
# Do not accidentally test a different Blender already installed on the runner.
output=$("$bin/blender" --version)
first_line=${output%%$'\n'*}
if [[ $first_line != "Blender $version" && $first_line != "Blender $version "* ]]; then
  echo "Expected Blender $version, got '$first_line'" >&2
  exit 1
fi
printf '%s\n' "$bin" >> "${GITHUB_PATH:?}"
echo "$first_line"
