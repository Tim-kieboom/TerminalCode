#!/bin/sh
# Installs TerminalCode (`trcode`) from a GitHub release, without Nix and without root.
#
# This file is published with each release and knows its own version: run the one of the release
# you want, so what runs is what that release ships (never the copy on `main`, which has no version):
#
#   curl -fsSL https://github.com/Tim-kieboom/TerminalCode/releases/download/vX.Y.Z/install.sh | sh
#
# It downloads the release's archive for this machine, checks it against the release's SHA256SUMS,
# and puts `trcode` in ~/.local/bin (TRCODE_INSTALL_DIR changes that). Running the install.sh of a
# newer release replaces the program; removing it is deleting that one file.
#
# Machines: Linux on 64-bit ARM (a Raspberry Pi 3 or newer with 64-bit Raspberry Pi OS, Bookworm
# or newer) and on x86_64, both with glibc 2.36 or newer. 32-bit ARM is not supported (the plugin
# runtime, wasmtime, has no 32-bit ARM support).
#
# TRCODE_BASE_URL replaces the place the files are fetched from (for testing: a folder or server
# with the archive and SHA256SUMS in it).

set -eu

VERSION="@VERSION@"
REPO="Tim-kieboom/TerminalCode"
MIN_GLIBC_MAJOR=2
MIN_GLIBC_MINOR=36

say() { printf '%s\n' "$*"; }
fail() { printf 'install.sh: %s\n' "$*" >&2; exit 1; }

case "$VERSION" in
    @*) fail "this copy has no version: use the install.sh of a release (see the top of this file), not the one in the repository" ;;
esac

[ "$(uname -s)" = "Linux" ] || fail "this script is for Linux; see the README for other systems"

case "$(uname -m)" in
    aarch64 | arm64) target="aarch64-unknown-linux-gnu" ;;
    x86_64 | amd64) target="x86_64-unknown-linux-gnu" ;;
    armv7l | armv6l | armhf | arm)
        fail "this is a 32-bit ARM system; TerminalCode needs 64-bit (aarch64). On a Raspberry Pi 3 or newer, install the 64-bit Raspberry Pi OS" ;;
    *) fail "no release for the machine type $(uname -m)" ;;
esac

# The binaries are built on Debian Bookworm (glibc 2.36); an older or non-glibc system (Alpine) cannot run them.
glibc="$(getconf GNU_LIBC_VERSION 2>/dev/null | sed -n 's/^glibc //p')"
[ -n "$glibc" ] || fail "no glibc found (Alpine and other musl systems are not supported)"
major="${glibc%%.*}"
rest="${glibc#*.}"
minor="${rest%%.*}"
if [ "$major" -lt "$MIN_GLIBC_MAJOR" ] || { [ "$major" -eq "$MIN_GLIBC_MAJOR" ] && [ "$minor" -lt "$MIN_GLIBC_MINOR" ]; }; then
    fail "glibc $glibc is too old (2.$MIN_GLIBC_MINOR needed): use Raspberry Pi OS Bookworm (Debian 12) or newer"
fi

if command -v curl > /dev/null 2>&1; then
    fetch() { curl -fsSL --retry 3 -o "$2" "$1"; }
elif command -v wget > /dev/null 2>&1; then
    fetch() { wget -q -O "$2" "$1"; }
else
    fail "curl or wget is needed to download the release"
fi
command -v sha256sum > /dev/null 2>&1 || fail "sha256sum is needed to check the download"
command -v tar > /dev/null 2>&1 || fail "tar is needed to unpack the download"

base="${TRCODE_BASE_URL:-https://github.com/$REPO/releases/download/$VERSION}"
name="trcode-$VERSION-$target"
archive="$name.tar.gz"
dir="${TRCODE_INSTALL_DIR:-$HOME/.local/bin}"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT INT TERM

say "TerminalCode $VERSION for $target"
fetch "$base/$archive" "$work/$archive" || fail "could not download $base/$archive"
fetch "$base/SHA256SUMS" "$work/SHA256SUMS" || fail "could not download $base/SHA256SUMS"

# The checksum line for exactly this archive; the file has the lines of every platform.
grep " $archive\$" "$work/SHA256SUMS" > "$work/check" || fail "SHA256SUMS has no line for $archive"
(cd "$work" && sha256sum -c check > /dev/null 2>&1) || fail "the download does not match its checksum; nothing was installed"

tar -xzf "$work/$archive" -C "$work" "$name/trcode" || fail "the archive has no $name/trcode"
mkdir -p "$dir"
# Into the folder under another name first, then a rename: a running trcode is replaced without
# being written into, and a failure in between leaves the old program in place.
cp "$work/$name/trcode" "$dir/.trcode.new"
chmod 755 "$dir/.trcode.new"
mv -f "$dir/.trcode.new" "$dir/trcode"

say "installed $dir/trcode ($("$dir/trcode" --version 2>/dev/null || say "version not shown"))"
case ":$PATH:" in
    *":$dir:"*) ;;
    *) say "note: $dir is not on your PATH; add it (for example in ~/.profile: export PATH=\"$dir:\$PATH\") and log in again" ;;
esac
