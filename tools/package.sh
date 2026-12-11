#!/bin/sh
# Builds the program for one Rust target and packs it for a release.
#
# It writes two files, which `install.sh` downloads from a release:
#
#   OUT/sea-oracle-TARGET.tar.gz          an archive with the program `sea-oracle`
#   OUT/sea-oracle-TARGET.tar.gz.sha256   the SHA-256 of the archive
#
# Usage: tools/package.sh TARGET [OUT]
#
#   TARGET   A Rust target, such as aarch64-apple-darwin. Install it first
#            with: rustup target add TARGET
#   OUT      The folder for the two files, from the root of the repository.
#            Default: dist

set -eu

if [ $# -lt 1 ] || [ $# -gt 2 ]; then
    echo "usage: tools/package.sh TARGET [OUT]" >&2
    exit 2
fi
target="$1"
out="${2:-dist}"

cd "$(dirname "$0")/.."
cargo build --release --locked --package oracle-cli --target "$target"

mkdir -p "$out"
file="sea-oracle-$target.tar.gz"
# COPYFILE_DISABLE keeps the tar of macOS from adding a second file that
# holds the extended attributes of the program.
COPYFILE_DISABLE=1 tar -czf "$out/$file" \
    -C "${CARGO_TARGET_DIR:-target}/$target/release" sea-oracle

cd "$out"
if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" >"$file.sha256"
else
    shasum -a 256 "$file" >"$file.sha256"
fi
echo "Wrote $file and $file.sha256 to $out."
