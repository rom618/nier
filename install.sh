#!/usr/bin/env bash
set -euo pipefail

REPO=rom618/nier
DIR=${NIER_UPDATE_DIR:-$HOME/.local/lib/nier}
BIN=$HOME/.local/bin
UNIT_DIR=$HOME/.config/systemd/user
ENV_FILE=$HOME/.config/nier/nier.env
BACKUP=$HOME/.local/state/nier/install-backup/$(date +%Y%m%d-%H%M%S)
UNIT_PATH=$HOME/.local/bin:$HOME/.pi/agent/bin:/usr/local/bin:/usr/bin
LAUNCHER=$HOME/.local/share/applications/nier-client.desktop
ICONS=$HOME/.local/share/icons/hicolor
DESKTOP_MARKER=X-Nier-Installer=1
UNITS=(nier.service nier-tmux.service nier-health.service nier-health.timer nier-update.service)
ENABLE=(nier-tmux.service nier.service nier-health.timer)
SETTINGS=(NIER_USAGE NIER_METER_URL NIER_METER_KEY NIER_CCFLARE_URL NIER_CCFLARE_KEY_COMMAND NIER_CCFLARE_KEY_FILE
    NIER_PERMISSION_JUDGE NIER_SSO_URL NIER_SIGNIN_USER NIER_HTTP_EXTRA NIER_MIRROR_HOST_LABEL
    NIER_LEGACY_ISSUES NIER_DOCS_REPOS NIER_READER_REPOS NIER_DOCS_OTHER_HOSTS)

CMD=install YES=0 DRY=0 CHANNEL="" TARBALL="" DESKTOP="" MCP="" SWITCH=0
SELF=${BASH_SOURCE[0]:-} OWN=0 OWN_URL=""
NOTES=()
TMP=""
SRC_PKG=""

usage() {
    cat <<EOF
usage: install.sh [install] [--yes] [--dry-run] [--channel latest|stable] [--tarball FILE]
                  [--desktop|--no-desktop] [--mcp|--no-mcp] [--switch-from-source]
       install.sh status
       install.sh uninstall [--dry-run]
uninstall removes the release, its units, launcher, caches and MCP server; nier.env and your data stay.
A setting given as an environment variable (NIER_METER_URL=... ./install.sh) goes to nier.env, where a value
already set is kept. These are taken: ${SETTINGS[*]}
EOF
}

die() { echo "error: $*" >&2; exit 1; }
say() { printf '%s\n' "$*"; }
note() { NOTES+=("$*"); }
short() { printf '%s' "${1/#"$HOME"/\~}"; }

act() {
    local text=$1
    shift
    if [ "$DRY" = 1 ]; then say "would: $text"; else say "$text"; "$@" </dev/null; fi
}

ask_yn() {
    local prompt=$1 def=$2 ans hint='[y/N]'
    [ "$def" = y ] && hint='[Y/n]'
    if [ "$INTERACTIVE" = 1 ]; then
        read -r -p "$prompt $hint " ans || ans=""
        ans=${ans:-$def}
    else
        ans=$def
    fi
    [[ $ans == [yY]* ]]
}

ask_text() {
    local prompt=$1 ans=""
    read -r -p "$prompt" ans || ans=""
    printf '%s' "$ans"
}

need_tmp() {
    if [ -z "$TMP" ]; then
        TMP=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/nier-install.XXXXXX")
        trap 'rm -rf "$TMP"' EXIT
    fi
}

envval() {
    [ -f "$ENV_FILE" ] || return 0
    { grep -E "^$1=" "$ENV_FILE" || true; } | tail -n 1 | sed 's/^[^=]*=//'
}

has_key() {
    [ -f "$ENV_FILE" ] && grep -qE "^$1=" "$ENV_FILE"
}

expand_home() {
    printf '%s' "$1" | sed -e "s#^~/#$HOME/#" -e "s#\([:=,]\)~/#\1$HOME/#g"
}

find_engine() {
    local d
    local IFS=:
    for d in $UNIT_PATH; do
        if [ -x "$d/$1" ] && [ ! -d "$d/$1" ]; then printf '%s' "$d/$1"; return 0; fi
    done
    return 1
}

pkg_hint() {
    local id="" like=""
    if [ -f /etc/os-release ]; then
        id=$(. /etc/os-release && printf '%s' "${ID:-}")
        like=$(. /etc/os-release && printf '%s' "${ID_LIKE:-}")
    fi
    case " $id $like " in
        *" arch "*) printf 'sudo pacman -S %s' "$1" ;;
        *" debian "*|*" ubuntu "*) printf 'sudo apt install %s' "$1" ;;
        *) printf 'install %s with your package manager' "$1" ;;
    esac
}

setting() {
    printf '%s' "${ADD[$1]-${CHANGE[$1]-$(envval "$1")}}"
}

set_key() {
    if has_key "$1"; then
        [ -n "${CHANGE[$1]+x}" ] || CHANGE_ORDER+=("$1")
        CHANGE[$1]=$2
    else
        [ -n "${ADD[$1]+x}" ] || ADD_ORDER+=("$1")
        ADD[$1]=$2
    fi
}

take_settings() {
    local key given now
    for key in "${SETTINGS[@]}"; do
        given=$(expand_home "${!key:-}")
        [ -n "$given" ] || continue
        now=$(envval "$key")
        if [ -z "$now" ]; then
            set_key "$key" "$given"
        elif [ "$now" != "$given" ]; then
            note "$key in the environment differs from $(short "$ENV_FILE"): kept the file's value"
        fi
    done
}

# Nier refuses to start on a usage source without its address or key: such a source is written empty.
settle_usage() {
    local usage kind missing="" key
    usage=$(setting NIER_USAGE)
    kind=$usage
    if [ -z "$kind" ]; then
        for key in "${ADD_ORDER[@]}" "${CHANGE_ORDER[@]}"; do
            case $key in
                NIER_METER_URL) kind=meter; break ;;
                NIER_CCFLARE_*) kind=ccflare; break ;;
            esac
        done
    fi
    case $kind in
        meter) [ -n "$(setting NIER_METER_URL)" ] || missing=NIER_METER_URL ;;
        ccflare)
            if [ -z "$(setting NIER_CCFLARE_URL)" ]; then
                missing=NIER_CCFLARE_URL
            elif [ -z "$(setting NIER_CCFLARE_KEY_COMMAND)$(setting NIER_CCFLARE_KEY_FILE)" ]; then
                missing="NIER_CCFLARE_KEY_COMMAND or NIER_CCFLARE_KEY_FILE"
            elif [ -n "$(setting NIER_CCFLARE_KEY_COMMAND)" ] && [ -n "$(setting NIER_CCFLARE_KEY_FILE)" ]; then
                die "give only one of NIER_CCFLARE_KEY_COMMAND and NIER_CCFLARE_KEY_FILE; nothing changed"
            fi
            ;;
        *) return 0 ;;
    esac
    if [ -n "$missing" ]; then
        if [ -n "$usage" ]; then set_key NIER_USAGE ""; fi
        note "no $missing: no usage meter (run this again with it to turn the meter on)"
        return 0
    fi
    if [ -z "$usage" ]; then set_key NIER_USAGE "$kind"; fi
    key=$(setting NIER_METER_KEY)
    key=${key:-$HOME/.config/nier/meter-key}
    if [ "$kind" = meter ] && [ ! -f "$key" ]; then note "no $(short "$key"): no usage figures until it holds the meter's key"; fi
}

channel_url() {
    case $1 in
        latest) echo "https://github.com/$REPO/releases/download/latest" ;;
        stable) echo "https://github.com/$REPO/releases/latest/download" ;;
    esac
}

channel_of() {
    case $1 in
        "") echo off ;;
        */releases/download/latest) echo latest ;;
        */releases/latest/download) echo stable ;;
        *) echo custom ;;
    esac
}

# UPDATE_URL, an address or "off", beside this script or in the installed release.
own_updates() {
    local file value
    for file in ${SELF:+"$(dirname "$SELF")/UPDATE_URL"} "$DIR/current/UPDATE_URL"; do
        [ -f "$file" ] || continue
        value=$(tr -d '[:space:]' < "$file")
        OWN=1
        [ "$value" = off ] || OWN_URL=${value%/}
        return 0
    done
}

missing_libs() {
    { ldd "$1" 2>&1 || true; } | awk '/not found/ {printf "%s ", $1}'
}

claude_json_path() {
    local v
    v=$(envval NIER_CLAUDE_JSON)
    printf '%s' "${v:-$HOME/.claude.json}"
}

topics_dir() {
    local v
    v=$(envval NIER_TOPICS)
    printf '%s' "${v:-$HOME/.local/share/nier/topics}"
}

scratch_dir() {
    local v
    v=$(envval NIER_SCRATCH)
    printf '%s' "${v:-$HOME/.cache/nier/topics}"
}

repos_dir() {
    local v
    v=$(envval NIER_REPOS)
    printf '%s' "${v:-$HOME/.cache/nier/repos}"
}

trusted_key() {
    [ -f "$CLAUDE_JSON" ] && awk -v key="    \"$1\": {" '
        $0 == key { inside = 1; next }
        inside && /^    }/ { exit }
        inside && /"hasTrustDialogAccepted": true/ { ok = 1 }
        END { exit !ok }' "$CLAUDE_JSON"
}

is_trusted() {
    local p=$1
    case $p in /*) ;; *) trusted_key "$p"; return ;; esac
    while [ -n "$p" ]; do
        trusted_key "$p" && return 0
        p=${p%/*}
    done
    trusted_key /
}

backup_file() {
    local rel=${1#"$HOME"/}
    mkdir -p "$BACKUP/$(dirname "$rel")"
    cp -p "$1" "$BACKUP/$rel"
}

link_atomic() {
    mkdir -p "$(dirname "$2")"
    rm -f "$2.new"
    ln -s "$1" "$2.new"
    mv -T "$2.new" "$2"
}

update_check() {
    local url=$1 out
    [ -n "$url" ] || return 0
    out=$(NIER_UPDATE_URL=$url timeout 20 "$2" update check 2>/dev/null </dev/null || true)
    LATEST_BUILD=$(printf '%s' "$out" | sed -n 's/.*"latest":"\([^"]*\)".*/\1/p')
    LATEST_AVAILABLE=$(printf '%s' "$out" | sed -n 's/.*"available":\(true\|false\).*/\1/p')
}

unit_state() {
    local dest=$UNIT_DIR/$1 want=$DIR/current/deploy/$1 shown
    if [ -L "$dest" ]; then
        if [ ! -e "$dest" ]; then shown="broken link"
        elif [ "$(readlink "$dest")" = "$want" ]; then shown=linked
        else shown="link elsewhere"; fi
    elif [ -e "$dest" ]; then
        if [ -f "$want" ] && cmp -s "$dest" "$want"; then shown=copy; else shown="copy (differs)"; fi
    else
        shown=missing
    fi
    printf '%s' "$shown"
}

status() {
    local build="" u e a mcp cmd n=0 s
    command -v systemctl >/dev/null || die "systemctl is needed"
    if [ -x "$DIR/current/nier" ]; then
        build=$(tr -d '[:space:]' < "$DIR/current/BUILD" 2>/dev/null || true)
        update_check "$(envval NIER_UPDATE_URL)" "$DIR/current/nier"
        say "installed: release ${build:-unknown} ($(channel_of "$(envval NIER_UPDATE_URL)"): ${LATEST_BUILD:-unknown})"
    else
        say "installed: no release in $(short "$DIR")"
    fi
    for u in "${UNITS[@]}"; do
        e=$(systemctl --user is-enabled "$u" 2>/dev/null || true)
        a=$(systemctl --user is-active "$u" 2>/dev/null || true)
        say "unit $u: $(unit_state "$u"), ${e:-unknown}/${a:-unknown}"
    done
    if [ -f "$ENV_FILE" ]; then
        say "nier.env: $(grep -oE '^[A-Za-z_][A-Za-z0-9_]*=' "$ENV_FILE" | tr -d '=' | tr '\n' ' ')"
    else
        say "nier.env: missing"
    fi
    CLAUDE_JSON=$(claude_json_path)
    for s in "$(topics_dir)" "$(scratch_dir)" "$(repos_dir)"; do
        if is_trusted "$s"; then say "trust $(short "$s"): yes"; else say "trust $(short "$s"): no"; fi
    done
    if cmd=$(find_engine claude) && mcp=$(timeout 20 "$cmd" mcp get nier 2>/dev/null </dev/null); then
        say "mcp nier: registered ($(printf '%s\n' "$mcp" | sed -n 's/^ *Command: //p'))"
    else
        say "mcp nier: not registered"
    fi
    for s in 32 64 128 256 512; do
        [ -L "$ICONS/${s}x${s}/apps/nier.png" ] && [ -e "$ICONS/${s}x${s}/apps/nier.png" ] && n=$((n + 1))
    done
    say "desktop: launcher $([ -f "$LAUNCHER" ] && echo present || echo absent), icons $n/5"
    say "linger: $(loginctl show-user "${USER:-$(id -un)}" -p Linger 2>/dev/null | sed 's/^Linger=//' || true)"
}

install_release() {
    local b=$BUILD_NEW rel=$DIR/releases/$BUILD_NEW
    mkdir -p "$DIR/releases"
    rm -rf "$rel.tmp"
    mkdir "$rel.tmp"
    tar -xzf "$archive" -C "$rel.tmp" --no-same-owner
    [ -x "$rel.tmp/nier" ] || die "the unpacked release has no nier binary"
    if [ -d "$rel" ]; then rm -rf "$rel.tmp"; else mv -T "$rel.tmp" "$rel"; fi
    link_atomic "releases/$b" "$DIR/current"
    if [ -f "$rel/nier-client" ]; then
        cp "$rel/nier-client" "$DIR/nier-client.tmp"
        chmod 755 "$DIR/nier-client.tmp"
        mv -f "$DIR/nier-client.tmp" "$DIR/nier-client"
    fi
}

relink_nier() {
    if [ -e "$BIN/nier" ] && [ ! -L "$BIN/nier" ]; then
        mkdir -p "$BACKUP/.local/bin"
        mv "$BIN/nier" "$BACKUP/.local/bin/nier"
    fi
    link_atomic "$DIR/current/nier" "$BIN/nier"
}

write_env() {
    local new=$ENV_FILE.new line key k
    mkdir -p "$(dirname "$ENV_FILE")"
    if [ -f "$ENV_FILE" ]; then backup_file "$ENV_FILE"; fi
    : > "$new"
    chmod 600 "$new"
    if [ -f "$ENV_FILE" ]; then
        while IFS= read -r line || [ -n "$line" ]; do
            key=${line%%=*}
            if [[ $key =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] && [[ $line == *=* ]] && [ -n "${CHANGE[$key]+x}" ]; then
                printf '%s=%s\n' "$key" "${CHANGE[$key]}"
            else
                printf '%s\n' "$line"
            fi
        done < "$ENV_FILE" > "$new"
    fi
    for k in "${ADD_ORDER[@]}"; do printf '%s=%s\n' "$k" "${ADD[$k]}" >> "$new"; done
    mv -f "$new" "$ENV_FILE"
}

repoint_wants() {
    local w target root
    # systemd writes where links lead, which is not $DIR as written when the home folder is behind one.
    root=$(realpath -m -- "$DIR")
    for w in "$UNIT_DIR"/*.wants/"$1"; do
        [ -L "$w" ] || continue
        target=$(readlink "$w")
        [ "$target" = "$UNIT_DIR/$1" ] && continue
        [[ $target == "$DIR"/* || $target == "$root"/* ]] || continue
        act "link $(short "$w") -> $(short "$UNIT_DIR/$1")" link_atomic "$UNIT_DIR/$1" "$w"
    done
}

link_unit() {
    if [ -e "$1" ] && [ ! -L "$1" ]; then
        if ! cmp -s "$1" "$RELEASE_DIR/deploy/$2"; then backup_file "$1"; fi
    fi
    link_atomic "$DIR/current/deploy/$2" "$1"
}

render_desktop() {
    local line
    while IFS= read -r line; do
        case $line in
            Exec=*) printf 'Exec=%s\n%s\n' "$BIN/nier-client" "$DESKTOP_MARKER" ;;
            *) printf '%s\n' "$line" ;;
        esac
    done < "$RELEASE_DIR/desktop/nier.desktop"
}

write_desktop() {
    mkdir -p "$(dirname "$LAUNCHER")"
    if [ -f "$LAUNCHER" ]; then backup_file "$LAUNCHER"; fi
    render_desktop > "$LAUNCHER.new"
    mv -f "$LAUNCHER.new" "$LAUNCHER"
}

refresh_desktop_caches() {
    if command -v update-desktop-database >/dev/null; then update-desktop-database "$HOME/.local/share/applications" || true; fi
    if command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -q -t "$ICONS" || true; fi
}

link_icon() {
    if [ -e "$2" ] && [ ! -L "$2" ]; then backup_file "$2"; fi
    link_atomic "$1" "$2"
}

leads_into_dir() {
    [ -L "$1" ] && [[ $(readlink "$1") == "$DIR"/* ]]
}

remove_icons() {
    local s
    for s in 32 64 128 256 512; do
        if leads_into_dir "$ICONS/${s}x${s}/apps/nier.png"; then rm -f "$ICONS/${s}x${s}/apps/nier.png"; fi
    done
}

remove_launcher() {
    backup_file "$LAUNCHER"
    rm -f "$LAUNCHER"
    remove_icons
}

uninstall_root() {
    local home
    [[ $HOME == /?* ]] || die "HOME is not a folder: nothing changed"
    [[ $DIR == /* ]] || die "NIER_UPDATE_DIR must be an absolute path: nothing changed"
    ROOT=$(realpath -m -- "$DIR")
    home=$(realpath -m -- "$HOME")
    if [ "$ROOT" = / ] || [[ $home/ == "$ROOT"/* ]]; then die "$(short "$DIR") holds your home folder: nothing changed"; fi
    if [ -e "$DIR" ] && ! compgen -G "$DIR/releases/*/BUILD" >/dev/null; then die "$(short "$DIR") holds no Nier release: nothing changed"; fi
}

update_running() {
    local file=$DIR/update-state.json at
    [ -f "$file" ] && grep -q '"state":"running"' "$file" || return 1
    at=$(sed -n 's/.*"at":\([0-9]*\).*/\1/p' "$file")
    [ -n "$at" ] && [ $(($(date +%s) - at)) -lt 900 ]
}

runs_from_dir() {
    [[ $(readlink "/proc/$1/exe" 2>/dev/null) == "${ROOT:?}"/* ]]
}

end_programs() {
    local pid n left
    for pid; do kill "$pid" 2>/dev/null || true; done
    for ((n = 0; n < 50; n++)); do
        left=()
        for pid; do
            if runs_from_dir "$pid"; then left+=("$pid"); fi
        done
        [ "${#left[@]}" -gt 0 ] || return 0
        sleep 0.1
    done
    for pid in "${left[@]}"; do kill -KILL "$pid" 2>/dev/null || true; done
}

say_left() {
    if [ -e "$1" ]; then say "left: $(short "$1") ($2)"; fi
}

uninstall() {
    local stop=(nier-health.timer nier.service nier-tmux.service nier-mirror-push.timer)
    local units=("${UNITS[@]}" nier-mirror-push.service nier-mirror-push.timer)
    local u s p b f n claude out cmd linked=0 foreign=0 emptied=0 ours=() pids=() cache=$HOME/.cache/nier window
    window=("$HOME"/.local/share/app.nier.client "$HOME"/.cache/app.nier.client "$HOME"/.config/app.nier.client)
    command -v systemctl >/dev/null || die "systemctl is needed"
    uninstall_root
    if update_running; then die "an update is running: try again when it has ended"; fi

    for u in "${units[@]}"; do
        if leads_into_dir "$UNIT_DIR/$u"; then
            linked=1
        elif [ -d "$DIR" ] && { [ -e "$UNIT_DIR/$u" ] || [ -L "$UNIT_DIR/$u" ]; }; then
            note "$u does not lead into $(short "$DIR"): left as is"
        fi
    done
    for u in "${stop[@]}"; do
        if leads_into_dir "$UNIT_DIR/$u"; then ours+=("$u"); fi
    done
    if [ "${#ours[@]}" -gt 0 ]; then
        act "run systemctl --user stop ${ours[*]}" systemctl --user stop "${ours[@]}"
        act "run systemctl --user disable ${ours[*]}" systemctl --user disable "${ours[@]}"
    fi
    for p in /proc/[0-9]*; do
        if runs_from_dir "${p#/proc/}"; then pids+=("${p#/proc/}"); fi
    done
    if [ "${#pids[@]}" -gt 0 ]; then
        act "end the programs running from $(short "$DIR") (pid ${pids[*]})" end_programs "${pids[@]}"
    fi
    for u in "${units[@]}"; do
        if leads_into_dir "$UNIT_DIR/$u"; then act "remove $(short "$UNIT_DIR/$u")" rm -f "$UNIT_DIR/$u"; fi
    done
    if [ "$linked" = 1 ]; then act "run systemctl --user daemon-reload" systemctl --user daemon-reload; fi

    if [ -f "$LAUNCHER" ]; then
        if grep -qxF "$DESKTOP_MARKER" "$LAUNCHER"; then
            act "remove $(short "$LAUNCHER")" rm -f "$LAUNCHER"
        else
            note "$(short "$LAUNCHER") is not the launcher Nier installed: left as is"
        fi
    fi
    for s in 32 64 128 256 512; do
        if leads_into_dir "$ICONS/${s}x${s}/apps/nier.png"; then
            act "remove the icons linked into $(short "$DIR")" remove_icons
            break
        fi
    done

    if { [ -e "$BIN/nier" ] || [ -L "$BIN/nier" ]; } && ! leads_into_dir "$BIN/nier"; then foreign=1; fi
    for b in "$BIN/nier" "$BIN/nier-client"; do
        if leads_into_dir "$b"; then act "remove $(short "$b")" rm -f "$b"; fi
    done

    if ! claude=$(find_engine claude); then
        note "claude not found: if it has the nier MCP server, run claude mcp remove nier -s user"
    elif out=$(timeout 20 "$claude" mcp get nier 2>/dev/null </dev/null); then
        cmd=$(printf '%s\n' "$out" | sed -n 's/^ *Command: //p' | head -n 1)
        if [ "$cmd" != "$BIN/nier" ]; then
            note "MCP server nier uses another command ($cmd): left as is"
        elif [ "$foreign" = 1 ]; then
            note "MCP server nier runs $(short "$BIN/nier"), which is not this release: left as is"
        elif grep -q '^ *Scope: User' <<<"$out"; then
            act "run claude mcp remove nier -s user" "$claude" mcp remove nier -s user
        fi
    fi

    if [ -e "$DIR" ] || [ -L "$DIR" ]; then
        for f in "$cache"/bin/nier "$cache"/bin/nier.tmp-*; do
            if [ -f "$f" ]; then act "remove $(short "$f") (the copy of the program Nier made)" rm -f -- "$f"; fi
        done
        if [ "$DRY" = 0 ]; then rmdir "$cache/bin" 2>/dev/null || true; fi
        if [ -d "$cache" ] && [ -z "$(find "$cache" ! -type d ! -path "$cache/bin/nier" ! -path "$cache/bin/nier.tmp-*" -print -quit)" ]; then
            act "remove $(short "$cache") (empty folders)" rm -rf -- "${cache:?}"
            emptied=1
        fi
        for f in "${window[@]}"; do
            if [ -e "$f" ]; then act "remove $(short "$f") (data of the Nier window)" rm -rf -- "${f:?}"; fi
        done
        act "remove $(short "$DIR")" rm -rf -- "${DIR:?}"
    else
        for f in "${window[@]}"; do say_left "$f" "data of the Nier window"; done
    fi
    say "kept: $(short "$ENV_FILE") (your settings), your topics and database in $(short "$HOME/.local/share/nier"), logs and keys in $(short "$HOME/.local/state/nier"), your Claude Code conversations in $(short "$HOME/.claude")"
    if [ "$emptied" = 0 ]; then say_left "$cache" "working files and repositories of your topics"; fi
    f=$(dirname "$(scratch_dir)")
    if [ "$f" != "$cache" ]; then say_left "$f/bin/nier" "a copy of the program, outside ~/.cache/nier"; fi
    for f in "$(scratch_dir)" "$(repos_dir)" "$(topics_dir)"; do
        case $f in "$cache"/*|"$HOME/.local/share/nier"/*) ;; *) say_left "$f" "files of your topics" ;; esac
    done
    for f in "$(claude_json_path)".before-nier-*; do say_left "$f" "a copy made before Nier changed that file"; done
    for n in "${NOTES[@]}"; do say "note: $n"; done
    if [ "$DRY" = 1 ]; then say "dry run, nothing changed"; else say "done"; fi
}

main() {
    while [ $# -gt 0 ]; do
        case $1 in
            install|status|uninstall) CMD=$1 ;;
            -y|--yes) YES=1 ;;
            --dry-run) DRY=1 ;;
            --channel) [ $# -ge 2 ] || die "--channel needs latest or stable"; CHANNEL=$2; shift ;;
            --tarball) [ $# -ge 2 ] || die "--tarball needs a file"; TARBALL=$2; shift ;;
            --desktop) DESKTOP=yes ;;
            --no-desktop) DESKTOP=no ;;
            --mcp) MCP=yes ;;
            --no-mcp) MCP=no ;;
            --switch-from-source) SWITCH=1 ;;
            -h|--help) usage; exit 0 ;;
            *) usage >&2; die "unknown argument $1" ;;
        esac
        shift
    done
    case $CHANNEL in ""|latest|stable) ;; *) die "--channel is latest or stable" ;; esac

    if [ "$CMD" = status ]; then
        status
        exit 0
    fi
    if [ "$CMD" = uninstall ]; then
        uninstall
        exit 0
    fi
    own_updates
    if [ "$OWN" = 1 ] && [ -n "$CHANNEL" ]; then die "this build has its own update address: --channel does not apply"; fi

    INTERACTIVE=0
    if [ -t 0 ] && [ -t 1 ] && [ "$YES" = 0 ]; then INTERACTIVE=1; fi
    if [ "$INTERACTIVE" = 0 ] && [ "$YES" = 0 ] && [ "$DRY" = 0 ]; then
        die "stdin is not a terminal: run it as bash <(curl -fsSL https://github.com/$REPO/releases/download/latest/install.sh) to answer the questions, or add --yes"
    fi

    ARCH=$(uname -m)
    case "$(uname -s) $ARCH" in
        "Linux x86_64"|"Linux aarch64") ARCHIVE=nier-linux-$ARCH.tar.gz ;;
        *) die "releases are built for x86_64 and aarch64 Linux only (found $(uname -s) $ARCH); build from source (docs/development.md)" ;;
    esac
    GLIBC=$(getconf GNU_LIBC_VERSION 2>/dev/null | awk '{print $2}' || true)
    if [ -z "$GLIBC" ] || [ "$(printf '%s\n2.39\n' "$GLIBC" | sort -V | head -n 1)" != 2.39 ]; then
        die "releases need glibc 2.39 or newer (built on ubuntu-24.04), found ${GLIBC:-none}; build from source (docs/development.md)"
    fi
    for c in curl tar sha256sum systemctl; do command -v "$c" >/dev/null || die "$c is needed"; done
    systemctl --user show-environment >/dev/null 2>&1 || die "no user systemd session (ssh without login session?)"
    for c in curl tmux; do
        [ -x "/usr/bin/$c" ] || die "/usr/bin/$c is missing (the units call it): $(pkg_hint "tmux curl")"
    done
    CLAUDE_BIN=$(find_engine claude || true)
    if [ -z "$CLAUDE_BIN" ]; then
        elsewhere=$(command -v claude || true)
        if [ -n "$elsewhere" ]; then
            die "claude is at $elsewhere, outside the PATH of the Nier unit ($UNIT_PATH): link it into ~/.local/bin"
        fi
        die "claude not found in the PATH of the Nier unit ($UNIT_PATH): install Claude Code first"
    fi
    CLAUDE_JSON=$(claude_json_path)
    [ -f "$CLAUDE_JSON" ] || die "$(short "$CLAUDE_JSON") not found: run claude once and sign in, then run this again"

    OS_ID=$(. /etc/os-release 2>/dev/null && printf '%s' "${ID:-linux}" || echo linux)
    LINGER=$(loginctl show-user "${USER:-$(id -un)}" -p Linger 2>/dev/null | sed 's/^Linger=//' || true)
    say "system: $OS_ID $ARCH, glibc $GLIBC, systemd user session ok, linger ${LINGER:-unknown}"
    if [ "$LINGER" = no ]; then
        note "Nier stops when you log out; loginctl enable-linger keeps it running"
    fi
    found=claude
    missing=""
    for e in pi codex agy; do
        if find_engine "$e" >/dev/null; then found="$found, $e"; else missing="$missing${missing:+, }$e"; fi
    done
    say "engines: $found${missing:+; not found: $missing}"

    BUILD_INSTALLED=""
    RELEASE_DIR=""
    NEW_INSTALL=0
    if [ -x "$DIR/current/nier" ]; then
        RELEASE_DIR=$(readlink -f "$DIR/current")
        BUILD_INSTALLED=$(tr -d '[:space:]' < "$DIR/current/BUILD" 2>/dev/null || true)
    else
        NEW_INSTALL=1
    fi

    SOURCE_BUILD=0
    if [ -e "$BIN/nier" ] || [ -L "$BIN/nier" ]; then
        if [ "$(readlink "$BIN/nier" 2>/dev/null || true)" != "$DIR/current/nier" ]; then SOURCE_BUILD=1; fi
    fi
    if [ "$SOURCE_BUILD" = 1 ] && [ "$SWITCH" = 0 ]; then
        target=$(readlink -f "$BIN/nier" 2>/dev/null || echo "$BIN/nier")
        if [ "$INTERACTIVE" = 1 ] && ask_yn "This machine runs Nier from $(short "$target") (a source build). Switch it to releases?" n; then
            SWITCH=1
        else
            die "this machine runs Nier from $(short "$target") (a source build); nothing changed. Run ./install.sh --switch-from-source to move it to releases"
        fi
    fi

    URL_NOW=$(envval NIER_UPDATE_URL)
    URL_TARGET=""
    if [ -n "$CHANNEL" ]; then
        URL_TARGET=$(channel_url "$CHANNEL")
        CHANNEL_FROM="from --channel"
    elif [ -n "$URL_NOW" ]; then
        URL_TARGET=$URL_NOW
        CHANNEL_FROM="from NIER_UPDATE_URL"
        if [ -n "${NIER_UPDATE_URL:-}" ] && [ "${NIER_UPDATE_URL%/}" != "$URL_NOW" ]; then
            note "NIER_UPDATE_URL in the environment differs from $(short "$ENV_FILE"): kept the file's value (--channel changes it)"
        fi
    elif has_key NIER_UPDATE_URL; then
        CHANNEL_FROM="from nier.env"
    elif [ -n "${NIER_UPDATE_URL:-}" ]; then
        URL_TARGET=${NIER_UPDATE_URL%/}
        CHANNEL_FROM="from the NIER_UPDATE_URL variable"
    elif [ "$OWN" = 1 ]; then
        URL_TARGET=$OWN_URL
        CHANNEL_FROM="from this build"
    elif [ "$INTERACTIVE" = 1 ]; then
        say "Updates:"
        say "  1) every push to main (latest)"
        say "  2) tagged versions only (stable)"
        ans=$(ask_text "Choose 1 or 2 [1]: ")
        case $ans in 2) URL_TARGET=$(channel_url stable) ;; *) URL_TARGET=$(channel_url latest) ;; esac
        CHANNEL_FROM=asked
    else
        URL_TARGET=$(channel_url latest)
        CHANNEL_FROM=default
    fi
    CHANNEL_NAME=$(channel_of "$URL_TARGET")

    if [ "$NEW_INSTALL" = 1 ]; then
        need_tmp
        if [ -n "$TARBALL" ]; then
            [ -f "$TARBALL" ] && [ -f "$TARBALL.sha256" ] || die "--tarball needs the file and its .sha256 next to it"
            archive=$TARBALL
            sumfile=$TARBALL.sha256
            from="$(short "$TARBALL")"
        else
            if [ -z "$URL_TARGET" ]; then
                [ "$OWN" = 0 ] || die "this build has updates off: give --tarball"
                die "updates are off in nier.env: give --tarball or --channel"
            fi
            archive=$TMP/$ARCHIVE
            sumfile=$TMP/$ARCHIVE.sha256
            from=$URL_TARGET
            curl -fsSL -o "$archive" "$from/$ARCHIVE" || die "could not download $from/$ARCHIVE"
            curl -fsSL -o "$sumfile" "$from/$ARCHIVE.sha256" || die "could not download $from/$ARCHIVE.sha256"
        fi
        want=$(awk '{print $1; exit}' "$sumfile")
        have=$(sha256sum "$archive" | awk '{print $1}')
        [ -n "$want" ] && [ "$want" = "$have" ] || die "sha256 mismatch for $from (expected ${want:-nothing}, got $have); nothing was written"
        SRC_PKG=$TMP/pkg
        mkdir "$SRC_PKG"
        tar -xzf "$archive" -C "$SRC_PKG" --no-same-owner
        BUILD_NEW=$(tr -d '[:space:]' < "$SRC_PKG/BUILD" 2>/dev/null || true)
        [[ $BUILD_NEW =~ ^[A-Za-z0-9._-]+$ ]] || die "the archive has no valid BUILD file"
        [ -x "$SRC_PKG/nier" ] || die "the archive has no nier binary"
        "$SRC_PKG/nier" --help >/dev/null 2>&1 || die "the nier binary of this release does not run here (glibc $GLIBC): build from source (docs/development.md)"
        RELEASE_DIR=$SRC_PKG
        say "release: $BUILD_NEW from $from (sha256 ok)"
    else
        update_check "$URL_TARGET" "$DIR/current/nier"
        newer=""
        if [ "${LATEST_AVAILABLE:-}" = true ]; then
            newer=" (newer: $LATEST_BUILD, use Update in Settings or nier update apply)"
        fi
        say "installed: release $BUILD_INSTALLED$newer"
        if [ -n "$TARBALL" ]; then note "--tarball ignored: a release is already installed (nier update apply changes versions)"; fi
    fi
    say "updates: $CHANNEL_NAME ($CHANNEL_FROM)"

    declare -gA ADD=() CHANGE=()
    ADD_ORDER=()
    CHANGE_ORDER=()
    take_settings
    settle_usage
    if has_key NIER_UPDATE_URL; then
        if [ "$URL_NOW" != "$URL_TARGET" ]; then CHANGE[NIER_UPDATE_URL]=$URL_TARGET; CHANGE_ORDER+=(NIER_UPDATE_URL); fi
    else
        ADD[NIER_UPDATE_URL]=$URL_TARGET
        ADD_ORDER+=(NIER_UPDATE_URL)
    fi
    if [ "${#ADD_ORDER[@]}" -gt 0 ] || [ "${#CHANGE_ORDER[@]}" -gt 0 ]; then
        summary=""
        [ "${#ADD_ORDER[@]}" -gt 0 ] && summary="add ${ADD_ORDER[*]}"
        [ "${#CHANGE_ORDER[@]}" -gt 0 ] && summary="$summary${summary:+; }change ${CHANGE_ORDER[*]}"
        say "nier.env: $summary"
    fi
    LAUNCHER_NOW=0
    [ -f "$LAUNCHER" ] && LAUNCHER_NOW=1
    DESKTOP_OK=0
    DESKTOP_WHY=""
    if [ ! -f "$RELEASE_DIR/desktop/nier.desktop" ]; then
        DESKTOP_WHY="this release has no desktop entry (built before they were shipped)"
    elif [ ! -f "$RELEASE_DIR/nier-client" ]; then
        DESKTOP_WHY="this release has no desktop client"
    elif [ -z "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
        DESKTOP_WHY="no graphical session"
    else
        libs=$(missing_libs "$RELEASE_DIR/nier-client")
        if [ -n "$libs" ]; then
            DESKTOP_WHY="missing libraries: $libs(Ubuntu: sudo apt install libwebkit2gtk-4.1-0 libayatana-appindicator3-1)"
        else
            DESKTOP_OK=1
        fi
    fi
    WANT_DESKTOP=0
    REMOVE_DESKTOP=0
    if [ "$DESKTOP" = no ]; then
        if [ "$LAUNCHER_NOW" = 1 ]; then
            if grep -qxF "$DESKTOP_MARKER" "$LAUNCHER"; then
                REMOVE_DESKTOP=1
            else
                note "$(short "$LAUNCHER") is not the launcher Nier installed: left as is"
            fi
        fi
    elif [ "$DESKTOP_OK" = 1 ]; then
        if [ "$DESKTOP" = yes ] || [ "$LAUNCHER_NOW" = 1 ]; then
            WANT_DESKTOP=1
        elif ask_yn "Install the desktop app (Nier in the app menu)?" y; then
            WANT_DESKTOP=1
        fi
    else
        note "desktop launcher and icons left as they are: $DESKTOP_WHY"
    fi

    MCP_STATE=absent
    MCP_COMMAND=""
    if mcp_out=$(timeout 20 "$CLAUDE_BIN" mcp get nier 2>/dev/null </dev/null); then
        MCP_STATE=present
        MCP_COMMAND=$(printf '%s\n' "$mcp_out" | sed -n 's/^ *Command: //p' | head -n 1)
    fi
    WANT_MCP=0
    REMOVE_MCP=0
    if [ "$MCP_STATE" = present ]; then
        if [ "$MCP" = no ]; then
            if [ "$MCP_COMMAND" = "$BIN/nier" ]; then REMOVE_MCP=1; else note "MCP server nier uses another command ($MCP_COMMAND): left as is"; fi
        elif [ "$MCP_COMMAND" != "$BIN/nier" ]; then
            note "MCP server nier uses another command ($MCP_COMMAND): left as is"
        fi
    elif [ "$MCP" = yes ]; then
        WANT_MCP=1
    elif [ "$MCP" != no ] && ask_yn "Add Nier's tools to your own Claude Code sessions (claude mcp add -s user)?" y; then
        WANT_MCP=1
    fi

    MIRROR_CONFIG=$(envval NIER_MIRROR_CONFIG)
    MIRROR_CONFIG=${MIRROR_CONFIG:-$HOME/.config/nier/mirror.json}
    UNITS_NOW=("${UNITS[@]}")
    ENABLE_NOW=("${ENABLE[@]}")
    if [ -f "$MIRROR_CONFIG" ] && [ -f "$RELEASE_DIR/deploy/nier-mirror-push.timer" ]; then
        UNITS_NOW+=(nier-mirror-push.service nier-mirror-push.timer)
        ENABLE_NOW+=(nier-mirror-push.timer)
    fi

    if [ "$WANT_DESKTOP" = 1 ]; then say "desktop: install the launcher and icons"; fi
    if [ "$REMOVE_DESKTOP" = 1 ]; then say "desktop: remove the launcher and icons"; fi
    if [ "$WANT_MCP" = 1 ]; then say "mcp: register nier in your Claude Code (user scope)"; fi
    if [ "$REMOVE_MCP" = 1 ]; then say "mcp: remove nier from your Claude Code (user scope)"; fi
    if [ "$DRY" = 0 ] && [ "$INTERACTIVE" = 1 ]; then
        ask_yn "continue?" n || { say "nothing changed"; exit 1; }
    fi

    WAS_ACTIVE=0
    systemctl --user is-active --quiet nier.service 2>/dev/null && WAS_ACTIVE=1
    RESTART=0

    if [ "$NEW_INSTALL" = 1 ]; then
        act "install release $BUILD_NEW into $(short "$DIR")/releases/$BUILD_NEW, current -> releases/$BUILD_NEW" install_release
        BUILD_INSTALLED=$BUILD_NEW
        if [ "$DRY" = 0 ]; then RELEASE_DIR=$DIR/current; fi
    fi

    if [ "$(readlink "$BIN/nier" 2>/dev/null || true)" != "$DIR/current/nier" ]; then
        act "link $(short "$BIN/nier") -> $(short "$DIR/current/nier")" relink_nier
        if [ "$WAS_ACTIVE" = 1 ]; then RESTART=1; fi
    fi
    if [ "$WANT_DESKTOP" = 1 ] && [ "$(readlink "$BIN/nier-client" 2>/dev/null || true)" != "$DIR/nier-client" ]; then
        act "link $(short "$BIN/nier-client") -> $(short "$DIR/nier-client")" link_atomic "$DIR/nier-client" "$BIN/nier-client"
    fi

    if [ "${#ADD_ORDER[@]}" -gt 0 ] || [ "${#CHANGE_ORDER[@]}" -gt 0 ]; then
        for k in "${CHANGE_ORDER[@]}"; do note "changed $k in $(short "$ENV_FILE")"; done
        act "write $(short "$ENV_FILE") (0600$([ -f "$ENV_FILE" ] && echo ", previous copy in $(short "$BACKUP")"))" write_env
        RESTART=1
    fi

    UNITS_CHANGED=0
    declare -A FRESH=() MASKED=()
    for u in "${UNITS_NOW[@]}"; do
        dest=$UNIT_DIR/$u
        want=$DIR/current/deploy/$u
        suffix=""
        if [ "$(readlink "$dest" 2>/dev/null || true)" = /dev/null ]; then
            MASKED[$u]=1
            note "$u is masked: left as is"
            continue
        fi
        if [ ! -e "$dest" ] && [ ! -L "$dest" ]; then FRESH[$u]=1; fi
        if [ -L "$dest" ]; then
            [ "$(readlink "$dest")" = "$want" ] && continue
            old=$(readlink "$dest")
            if [ -e "$dest" ]; then suffix=" (was a link to ${old#"$DIR"/})"; else suffix=" (was a broken link to ${old#"$DIR"/})"; fi
            if ! { [ -e "$dest" ] && cmp -s "$dest" "$RELEASE_DIR/deploy/$u"; }; then
                [ "$u" = nier.service ] && RESTART=1
            fi
        elif [ -e "$dest" ]; then
            if cmp -s "$dest" "$RELEASE_DIR/deploy/$u"; then
                suffix=" (replaces an identical copy)"
            else
                suffix=" (replaces your copy, saved in $(short "$BACKUP"))"
                note "your previous $u is in $(short "$BACKUP"); put local changes in a drop-in (systemctl --user edit ${u%.*})"
                [ "$u" = nier.service ] && RESTART=1
            fi
        fi
        act "link $(short "$dest") -> $(short "$want")$suffix" link_unit "$dest" "$u"
        UNITS_CHANGED=1
    done
    if [ "$UNITS_CHANGED" = 1 ]; then act "run systemctl --user daemon-reload" systemctl --user daemon-reload; fi
    STARTED=0
    for u in "${ENABLE_NOW[@]}"; do
        [ -z "${MASKED[$u]+x}" ] || continue
        state=$(systemctl --user is-enabled "$u" 2>/dev/null || true)
        case $state in
            enabled|enabled-runtime) ;;
            masked*) note "$u is masked: left as is"; continue ;;
            *)
                if [ -n "${FRESH[$u]+x}" ]; then
                    act "run systemctl --user enable --now $u" systemctl --user enable --now "$u"
                    [ "$u" = nier.service ] && STARTED=1
                else
                    note "$u is not enabled: left as is (systemctl --user enable --now $u)"
                    continue
                fi
                ;;
        esac
        repoint_wants "$u"
    done
    if [ "$RESTART" = 1 ] && [ "$WAS_ACTIVE" = 1 ] && [ "$STARTED" = 0 ]; then
        if ask_yn "restart Nier now?" y; then
            act "run systemctl --user restart nier.service" systemctl --user restart nier.service
        else
            note "restart Nier later: systemctl --user restart nier.service"
        fi
    fi

    trust_missing=0
    for s in "$(topics_dir)" "$(scratch_dir)" "$(repos_dir)"; do
        is_trusted "$s" || trust_missing=1
    done
    if [ "$trust_missing" = 1 ]; then
        if [ "$DRY" = 1 ]; then
            say "would: run nier migrate trust (adds the topics, scratch and repos folders to $(short "$CLAUDE_JSON"), after a backup)"
        else
            need_tmp
            mkdir -p "$TMP/trust"
            trust_env=(NIER_DB="$TMP/trust/nier.db" NIER_CLAUDE_JSON="$CLAUDE_JSON" NIER_TOPICS="$(topics_dir)" NIER_SCRATCH="$(scratch_dir)" NIER_REPOS="$(repos_dir)")
            while :; do
                say "run nier migrate trust"
                if out=$(env "${trust_env[@]}" "$DIR/current/nier" migrate trust 2>&1 </dev/null); then
                    [ -z "$out" ] || printf '%s\n' "$out"
                    break
                fi
                [ -z "$out" ] || printf '%s\n' "$out"
                if [ "$INTERACTIVE" = 1 ] && [[ $out == *"TRUST refused"* ]]; then
                    ans=$(ask_text "Claude Code is running: quit it and press Enter, or type s to skip: ")
                    if [ "$ans" = s ]; then
                        note "folders not trusted yet: quit Claude Code, then run nier migrate trust"
                        break
                    fi
                else
                    note "folders not trusted yet: quit every claude process, then run nier migrate trust"
                    break
                fi
            done
        fi
    fi

    if [ "$WANT_DESKTOP" = 1 ]; then
        changed=0
        if [ ! -f "$LAUNCHER" ] || [ "$(render_desktop)" != "$(cat "$LAUNCHER")" ]; then
            suffix=""
            if [ -f "$LAUNCHER" ]; then suffix=" (replaces your file, saved in $(short "$BACKUP"))"; fi
            act "write $(short "$LAUNCHER")$suffix" write_desktop
            changed=1
        fi
        for s in 32 64 128 256 512; do
            icon=$ICONS/${s}x${s}/apps/nier.png
            want=$DIR/current/desktop/icons/$s.png
            if [ "$(readlink "$icon" 2>/dev/null || true)" != "$want" ]; then
                old=""
                if [ -L "$icon" ]; then old=" (was a link to $(readlink "$icon"))"; fi
                if [ -e "$icon" ] && [ ! -L "$icon" ]; then old=" (replaces your file, saved in $(short "$BACKUP"))"; fi
                act "link $(short "$icon") -> $(short "$want")$old" link_icon "$want" "$icon"
                changed=1
            fi
        done
        if [ "$changed" = 1 ]; then act "run update-desktop-database and gtk-update-icon-cache" refresh_desktop_caches; fi
    elif [ "$REMOVE_DESKTOP" = 1 ]; then
        act "remove $(short "$LAUNCHER") (copy in $(short "$BACKUP")) and the icons linked into $(short "$DIR")" remove_launcher
    fi

    if [ "$WANT_MCP" = 1 ]; then
        act "run claude mcp add -s user nier -- $BIN/nier mcp" "$CLAUDE_BIN" mcp add -s user nier -- "$BIN/nier" mcp
    elif [ "$REMOVE_MCP" = 1 ]; then
        act "run claude mcp remove nier -s user" "$CLAUDE_BIN" mcp remove nier -s user
    fi

    HEALTH_ADDR=$(envval NIER_HTTP)
    HEALTH_ADDR=${HEALTH_ADDR:-127.0.0.1:7340}
    if [ "$DRY" = 0 ] && [ "$WAS_ACTIVE" = 0 ] && [ "$STARTED" = 0 ]; then
        note "nier.service was not running before this run and was not started: health check skipped (systemctl --user start nier.service)"
    elif [ "$DRY" = 0 ]; then
        answered=""
        deadline=$((SECONDS + 60))
        while [ "$SECONDS" -lt "$deadline" ]; do
            wait_left=$((deadline - SECONDS))
            if body=$(curl -fsS -m "$((wait_left < 5 ? wait_left : 5))" "http://$HEALTH_ADDR/api/health" 2>/dev/null); then
                answered=$(printf '%s' "$body" | sed -n 's/.*"build":"\([^"]*\)".*/\1/p')
                break
            fi
            sleep 1
        done
        if [ -z "$answered" ]; then
            for n in "${NOTES[@]}"; do say "note: $n"; done
            die "Nier did not answer http://$HEALTH_ADDR/api/health within 60 s: journalctl --user -u nier"
        fi
        say "health: Nier answers, build $answered"
        if [ "$answered" != "$BUILD_INSTALLED" ]; then note "the running build ($answered) is not the installed one ($BUILD_INSTALLED): restart Nier"; fi
    fi

    for n in "${NOTES[@]}"; do say "note: $n"; done
    if [ "$DRY" = 1 ]; then say "dry run, nothing changed"; else say "done"; fi
}

main "$@"
