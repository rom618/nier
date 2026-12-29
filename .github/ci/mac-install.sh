#!/bin/bash
# The release as a person meets it: installed by the line, updated by the button, removed.
# For a throwaway runner only: it empties Nier's folders.
set -euo pipefail

feed=$RUNNER_TEMP/feed
url=http://127.0.0.1:8799
health=http://127.0.0.1:7340/api/health
nier=$HOME/.local/bin/nier
app=$HOME/Applications/Nier.app
logs=$HOME/.local/state/nier/logs
seen=$RUNNER_TEMP/install-seen
: > "$seen"
files=""

note() { echo "$1" | tee -a "$seen"; }

finish() {
    code=$?
    [ -z "$files" ] || kill "$files" || true
    if [ "$code" != 0 ]; then
        note "stopped here, code $code"
        for log in "$logs"/server.log "$logs"/update.log; do
            [ ! -f "$log" ] || tail -n 8 "$log" | tee -a "$seen"
        done
    fi
    echo "::notice title=What the install proof saw::$(sed 's/%/%25/g' "$seen" | awk '{ printf "%s%%0A", $0 }')"
}
trap finish EXIT

pack() { # build id, commit time, folder
    NIER_BUILD_ID=$1 cargo build --release -p nier
    bin/package-macos --build "$1" --commit "$GITHUB_SHA" --subject "Proof $1" --date "$2" --out "$3"
}
build() { curl -fs --max-time 2 "$health" | jq -r .build; }

rm -rf "$HOME/.local/share/nier" "$HOME/.local/state/nier" "$HOME/.config/nier" "$HOME/.cache/nier"

pack proof-1 "$(git log -1 --format=%ct)" "$feed"
python3 -m http.server 8799 --bind 127.0.0.1 --directory "$feed" > "$RUNNER_TEMP/feed.log" 2>&1 &
files=$!
curl -fsS --retry 30 --retry-delay 1 --retry-connrefused -o /dev/null "$url/install-macos.sh"

curl -fsSL "$url/install-macos.sh" | bash -s -- --url "$url"
"$nier" setup status
[ "$(build)" = proof-1 ]
note "install by the curl line: the server answers, build proof-1"
marked=$(find "$app" "$HOME/.local/lib/nier" -exec xattr -p com.apple.quarantine {} \; 2>/dev/null)
[ -z "$marked" ]
note "quarantine mark on what was installed: none"
codesign --verify --deep --strict "$app"
open -n "$app"
sleep 10
pgrep -x nier-client > /dev/null
pkill -x nier-client
note "installed application: signature verified, running after 10 s"

touch "$app/Contents/Resources/before-update"
pack proof-2 "$(date +%s)" "$RUNNER_TEMP/feed2"
cp "$RUNNER_TEMP"/feed2/nier-macos-aarch64.tar.gz* "$RUNNER_TEMP/feed2/latest-macos.json" "$feed/"
curl -fsS -X POST -H "x-nier-client: $(cat "$HOME/.local/state/nier/client-token")" http://127.0.0.1:7340/api/update
for _ in $(seq 1 120); do
    [ "$(build || true)" = proof-2 ] && break
    sleep 2
done
[ "$(build)" = proof-2 ]
note "update button: the server now answers build proof-2"
[ ! -e "$app/Contents/Resources/before-update" ]
codesign --verify --deep --strict "$app"
note "update: the application was replaced whole, signature verified"

"$nier" setup uninstall --purge
[ ! -e "$app" ]
[ ! -e "$nier" ]
[ ! -e "$HOME/.local/share/nier" ]
agents=$(find "$HOME/Library/LaunchAgents" -name 'app.nier.*')
[ -z "$agents" ]
answer=$(curl -fs --max-time 2 "$health" || true)
[ -z "$answer" ]
note "uninstall --purge: application, command, data, launch agents and server gone"
