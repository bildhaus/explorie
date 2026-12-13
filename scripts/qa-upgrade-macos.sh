#!/usr/bin/env bash
set -euo pipefail

# Run the previous signed app's actual replacement helper against a verified draft.
# Both input DMGs stay untouched. Only the isolated updater cache is consumed.
fail() { echo "$*" >&2; exit 1; }
[[ $# == 6 ]] || fail "Usage: $0 previous.dmg candidate.dmg previousVersion candidateVersion previousSha256 candidateSha256"
[[ $(uname -s) == Darwin && $(uname -m) == arm64 ]] || fail "Requires an Apple Silicon Mac"
previous=$1
candidate=$2
from=$3
to=$4
scripts=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
node - "$from" "$to" <<'NODE'
const assert = require('node:assert/strict');
const versions = process.argv.slice(2);
for (const version of versions) assert.match(version, /^\d+\.\d+\.\d+$/);
assert.ok(versions[0].localeCompare(versions[1], 'en', { numeric: true }) < 0,
  'Candidate must be newer than the previous release');
NODE

verify_dmg() {
  [[ $1 == /* && -f $1 ]] || fail "Expected an absolute DMG path: $1"
  [[ $(shasum -a 256 "$1" | cut -d' ' -f1) == "$2" ]] || fail "SHA-256 mismatch: $1"
  hdiutil verify "$1" >/dev/null
  codesign --verify "$1"
  xcrun stapler validate "$1"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$1"
}
verify_dmg "$previous" "$5"
verify_dmg "$candidate" "$6"

# Use a physical path. The updater checks current_exe against ~/Applications.
root=$(mktemp -d /private/tmp/explorie-upgrade.XXXXXXXX)
export HOME="$root" CFFIXED_USER_HOME="$root" EXPLORIE_TEST_CONFIG_DIR="$root/config" TMPDIR="$root/tmp/"
app="$root/Applications/explorie.app"
binary="$app/Contents/MacOS/explorie-gpui"
cache="$root/Library/Caches/explorie/updates"
payload="$cache/explorie-$to-macos-arm64.dmg"
settings="$root/config/settings-v1.json"
mounted=false

# LaunchServices starts the replacement outside our process tree. Match only the
# full path inside this invocation's private directory, never the app name.
app_pids() { ps -axww -o pid=,comm= | awk -v bin="$binary" '$2 == bin { print $1 }'; }
cleanup() {
  if $mounted; then hdiutil detach "$root/mount" -quiet || return 1; fi
  for pid in $(app_pids); do
    [[ $(ps -ww -p "$pid" -o comm=) == "$binary" ]] && kill -TERM "$pid" || true
  done
  for _ in {1..40}; do
    if [[ -z $(app_pids) ]]; then
      rm -r "$root"
      return
    fi
    sleep 0.25
  done
  fail "The isolated app is still running at $root"
}
trap cleanup EXIT
mkdir -p "$root"/{mount,Applications,config,tmp,sample} "$cache"
cd "$root/sample"
hdiutil attach "$previous" -readonly -nobrowse -mountpoint "$root/mount" >/dev/null
mounted=true
ditto "$root/mount/explorie.app" "$app"
hdiutil detach "$root/mount" -quiet
mounted=false

verify_app() {
  local plist="$app/Contents/Info.plist"
  [[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist") == com.omershatz.explorie ]] || fail "Unexpected bundle ID"
  [[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist") == "$1" ]] || fail "Expected Explorie $1"
  codesign --verify --deep --strict "$app"
  xcrun stapler validate "$app"
  spctl --assess --type execute --verbose=2 "$app"
}
verify_app "$from"
"$binary" "$PWD" &
old_pid=$!
for _ in {1..80}; do
  kill -0 "$old_pid" || fail "Previous app exited during startup"
  [[ -s $settings && -s $root/config/session-v1.json ]] && break
  sleep 0.25
done
[[ -s $settings && -s $root/config/session-v1.json ]] || fail "Previous app did not initialize the isolated profile"
kill -TERM "$old_pid"
wait "$old_pid" || true
node - "$settings" <<'NODE'
const fs = require('node:fs');
const path = process.argv[2];
const settings = JSON.parse(fs.readFileSync(path));
settings.view.showHidden = true;
settings.view.sidebarWidth = 247;
settings.appearance.reduceMotion = true;
fs.writeFileSync(path, JSON.stringify(settings));
NODE

cp "$candidate" "$payload"
"$binary" --apply-macos-update "$payload" "$to" "$6" "$(stat -f '%z' "$payload")" 0
# A failed replacement can still return success and reopen the previous version.
verify_app "$to"
[[ ! -e $payload ]] || fail "Updater left the downloaded DMG behind"
shopt -s nullglob
leftovers=("$root/Applications"/.explorie-{backup,update}-*.app)
[[ ${#leftovers[@]} == 0 ]] || fail "Updater left a backup or staged app behind"
marker="$root/config/runtime-dirty-v1.json"
for _ in {1..80}; do
  pid=$(plutil -extract pid raw -o - "$marker" 2>/dev/null || true)
  [[ $pid =~ ^[0-9]+$ && $pid != "$old_pid" && $(app_pids) == "$pid" ]] && break
  sleep 0.25
done
sleep 3
[[ $pid =~ ^[0-9]+$ && $pid != "$old_pid" && $(app_pids) == "$pid" ]] || fail "Updated app did not reopen with the isolated profile"
node - "$settings" <<'NODE'
const assert = require('node:assert/strict');
const settings = require(process.argv[2]);
assert.equal(settings.view.showHidden, true);
assert.equal(settings.view.sidebarWidth, 247);
assert.equal(settings.appearance.reduceMotion, true);
NODE
node "$scripts/smoke-7zip.mjs" "$app/Contents/Resources/7zip/7zz"
kill -TERM "$pid"
for _ in {1..40}; do
  [[ -z $(app_pids) ]] && break
  sleep 0.25
done
[[ -z $(app_pids) ]] || fail "Updated app did not stop before session test"
node "$scripts/qa-session.mjs" "$binary" "$to"
echo "Verified signed macOS upgrade $from -> $to, settings, cleanup and relaunch"
