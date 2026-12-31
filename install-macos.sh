#!/bin/bash
# Installs Nier for a Mac with Apple silicon, for the current user only.
#   curl -fsSL https://github.com/rom618/nier/releases/download/latest-macos/install-macos.sh | bash
#   bash install-macos.sh [--archive FILE] [--url FEED] [--no-desktop] [--mcp|--no-mcp] [--dry-run]
# Nier has no Apple signature. A download by curl or by this script is not marked by macOS; one by a
# web browser is, and macOS then refuses the program until you allow it: docs/use-cases/install.md.
set -eu

main() {
    feed=https://github.com/rom618/nier/releases/download/latest-macos
    name=nier-macos-aarch64.tar.gz
    archive="" url=""
    options=()
    while [ $# -gt 0 ]; do
        case "$1" in
            --archive) [ $# -ge 2 ] || die "$1 needs a value"; archive=$2; shift ;;
            --url) [ $# -ge 2 ] || die "$1 needs a value"; url=${2%/}; shift ;;
            --no-desktop | --mcp | --no-mcp | --dry-run) options[${#options[@]}]=$1 ;;
            *) die "unknown option $1" ;;
        esac
        shift
    done
    [ "$(uname -s)" = Darwin ] || die "this installs Nier on a Mac"
    [ "$(uname -m)" = arm64 ] || die "Nier needs a Mac with Apple silicon"
    version=$(sw_vers -productVersion)
    [ "${version%%.*}" -ge 13 ] || die "Nier needs macOS 13 or later (found $version)"

    tmp=$(mktemp -d "${TMPDIR:-/tmp}/nier-install.XXXXXX")
    trap 'rm -rf "$tmp"' EXIT
    if [ -n "$archive" ]; then
        [ -f "$archive.sha256" ] || die "--archive needs the file and its .sha256 next to it"
    else
        [ -z "$url" ] || feed=$url
        archive=$tmp/$name
        for suffix in "" .sha256; do
            curl -fsSL -o "$archive$suffix" "$feed/$name$suffix" || die "could not download $feed/$name$suffix"
        done
    fi
    want=$(awk '{ print $1; exit }' "$archive.sha256")
    have=$(shasum -a 256 "$archive" | awk '{ print $1 }')
    [ -n "$want" ] && [ "$want" = "$have" ] || die "sha256 mismatch for $name (expected $want, got $have); nothing was installed"

    mkdir "$tmp/package"
    tar -xzf "$archive" -C "$tmp/package"
    [ -z "$url" ] || options=(--update-url "$url" ${options[@]+"${options[@]}"})
    # `</dev/null`: piped into bash, the rest of this script is on stdin.
    "$tmp/package/nier" setup install --from "$tmp/package" ${options[@]+"${options[@]}"} </dev/null
}

die() {
    echo "error: $*" >&2
    exit 1
}

# Read whole before anything runs, so that a cut download does nothing.
main "$@"
