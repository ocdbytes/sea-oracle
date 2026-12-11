#!/bin/sh
# Installs the `sea-oracle` command for the current user.
#
# The script takes the program from one of two places:
#
#   1. The latest release on GitHub, when it has a binary for this platform.
#   2. A build from the source in this folder, with cargo.
#
# It puts the program into ~/.local/bin. When that folder is not on your
# PATH, the script prints the line that adds it. The script changes no start
# file of your shell.
#
# Usage: ./install.sh [--source]
#
#   --source   Build from the source in this folder, also when a release has
#              a binary. Use it after you change the code.
#
# Environment:
#
#   SEA_ORACLE_BIN_DIR    The folder for the program. Default: ~/.local/bin
#   SEA_ORACLE_RELEASES   The address that holds the release files. Default:
#                         the latest release of REPO on GitHub.
#
# To remove the command: rm ~/.local/bin/sea-oracle

set -eu

REPO="ocdbytes/sea-oracle"

# GitHub serves a file of the latest release at this address. Source:
# https://docs.github.com/en/repositories/releasing-projects-on-github/linking-to-releases
releases="${SEA_ORACLE_RELEASES:-https://github.com/$REPO/releases/latest/download}"
bin_dir="${SEA_ORACLE_BIN_DIR:-$HOME/.local/bin}"

# Prints the Rust target of the release binary for this machine, or nothing
# when no binary is released for it. The Linux binaries are static, so that
# they do not depend on the C library of the system.
release_target() {
    case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) echo aarch64-apple-darwin ;;
    Darwin-x86_64) echo x86_64-apple-darwin ;;
    Linux-x86_64) echo x86_64-unknown-linux-musl ;;
    Linux-aarch64) echo aarch64-unknown-linux-musl ;;
    esac
}

# Prints the SHA-256 of the file $1.
sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

# Downloads the address $2 to the file $1.
#
# The host of the release files has several addresses. Without a limit, curl
# waits up to a minute for an address that does not answer before it tries
# the next one. With a limit of 10 seconds it gives the first address 5.
fetch() {
    curl --fail --silent --location --connect-timeout 10 --retry 2 --output "$1" "$2"
}

# Downloads the released binary for this machine to $1/sea-oracle.
#
# Returns 1 when no usable binary is released, so that the caller builds
# from source. Stops the script when the file does not have the SHA-256 that
# the release states. That check finds a damaged download. It does not
# protect against a release that was replaced, because the SHA-256 comes
# from the same place as the file.
fetch_release() {
    target="$(release_target)"
    if [ -z "$target" ] || ! command -v curl >/dev/null 2>&1; then
        return 1
    fi
    file="sea-oracle-$target.tar.gz"
    echo "Downloading the released binary for $target."
    if ! fetch "$1/$file" "$releases/$file"; then
        return 1
    fi
    if ! fetch "$1/$file.sha256" "$releases/$file.sha256"; then
        echo "The release states no SHA-256 for $file, so the file is not used."
        return 1
    fi
    expected="$(cut -d ' ' -f 1 <"$1/$file.sha256")"
    found="$(sha256_of "$1/$file")"
    if [ "$expected" != "$found" ]; then
        echo "error: $file has the SHA-256 $found, and the release states $expected." >&2
        echo "Nothing was installed. Run the script again, or use --source." >&2
        exit 1
    fi
    # Only the program is taken out of the archive.
    if ! tar -xzf "$1/$file" -C "$1" sea-oracle 2>/dev/null; then
        return 1
    fi
    if ! "$1/sea-oracle" --version >/dev/null 2>&1; then
        echo "The released binary for $target does not run on this machine."
        return 1
    fi
    echo "Downloaded the released binary for $target."
}

# Builds the program from the source in this folder to $1/sea-oracle.
build_from_source() {
    if [ ! -f crates/oracle-cli/Cargo.toml ]; then
        echo "error: this folder does not hold the source of sea-oracle." >&2
        echo "Clone https://github.com/$REPO and run install.sh there." >&2
        exit 1
    fi
    if ! command -v cargo >/dev/null 2>&1; then
        echo "error: cargo was not found. Install Rust from https://rustup.rs and run this script again." >&2
        exit 1
    fi
    cargo build --release --locked --package oracle-cli
    cp "${CARGO_TARGET_DIR:-target}/release/sea-oracle" "$1/sea-oracle"
}

# Prints the anchor of sea-oracle. The part from the waterline down is cyan
# on a terminal, unless NO_COLOR is set or TERM is dumb. These are the colour
# rules of the program.
print_anchor() {
    if [ -t 1 ] && [ -z "${NO_COLOR:-}" ] && [ "${TERM:-dumb}" != dumb ]; then
        cyan="$(printf '\033[36m')"
        plain="$(printf '\033[0m')"
    else
        cyan=""
        plain=""
    fi
    cat <<'ANCHOR'
          .--.
         (    )
          `--'
   O=======[]=======O
           ||
ANCHOR
    printf '%s' "$cyan"
    cat <<'ANCHOR'
~~~~~~~~~~~||~~~~~~~~~~~
           ||
   _       ||       _
  / \      ||      / \
 /   \     ||     /   \
/_   _\    ||    /_   _\
  \  \     ||     /  /
   \  `.   ||   .'  /
    `.  `-.||.-'  .'
      `-.  \/  .-'
         `-..-'
ANCHOR
    printf '%s' "$plain"
}

from_source=no
case "${1:-}" in
"") ;;
--source) from_source=yes ;;
*)
    echo "usage: ./install.sh [--source]" >&2
    exit 2
    ;;
esac

cd "$(dirname "$0")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

if [ "$from_source" = yes ]; then
    build_from_source "$work"
elif ! fetch_release "$work"; then
    echo "No released binary is available for this platform. Building from source."
    build_from_source "$work"
fi

# Copied to a temporary name and renamed: the folder always holds a complete
# program, and macOS can refuse to run a file that was overwritten in place.
mkdir -p "$bin_dir"
new="$bin_dir/sea-oracle.new.$$"
trap 'rm -rf "$work" "$new"' EXIT
cp "$work/sea-oracle" "$new"
chmod 755 "$new"
mv -f "$new" "$bin_dir/sea-oracle"
rm -rf "$work"
trap - EXIT

echo
echo "Installed $("$bin_dir/sea-oracle" --version) in $bin_dir."

case ":$PATH:" in
*":$bin_dir:"*)
    echo "The folder is on your PATH. Try: sea-oracle analyse"
    ;;
*)
    echo "The folder is not on your PATH. Add this line to the start file of your shell:"
    echo "  export PATH=\"$bin_dir:\$PATH\""
    ;;
esac

echo
print_anchor
