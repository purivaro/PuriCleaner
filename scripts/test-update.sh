#!/usr/bin/env bash
# Test the in-app update with the real app (macOS): an installed copy of the
# current version must find a new version in the manifest, refuse a file that
# does not match its signature, download the real one, install it when the
# Update button is pressed, and reopen as the new version.
#
#   scripts/test-update.sh                  run the test (two builds, a few minutes; needs a desktop session)
#   KEEP=1 scripts/test-update.sh           keep the work folder afterwards
#   REAL_KEY=<key file> scripts/test-update.sh
#       sign with the real key and leave the public key in tauri.conf.json as it is:
#       proves the stored key is the pair of the public key built into the app.
#       Run it when the key is created or replaced.
#   LIVE=1 scripts/test-update.sh
#       check the published release (uses the network): one build, with its version
#       set to 0.0.1, reads the real manifest on GitHub, downloads the latest
#       release's update file, checks it against the real public key, and becomes
#       the published app (signed and notarized). The reopened app is that release
#       build: it has no test hooks, so it scans this Mac (read-only) until the test
#       closes it. Run it after every release.
#
# Normally no real key and no network are used: a throwaway key pair is made,
# both versions are built with its public key (--config), and the manifest is
# served from 127.0.0.1. Debug builds take the address from PURI_UPDATE_ENDPOINT
# (release builds have no such code and only accept https). The app scans an
# empty folder (PURI_TEST_SCAN_DIR), not this Mac. The manifest comes from
# scripts/update-manifest.sh, the same script the Release workflow uses.
#
# "Installed" means the .app is placed in a temporary folder; the updater swaps
# the bundle in place. The Windows path (the NSIS installer) is not covered here.
set -euo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"
fail() { echo "✗ $1"; exit 1; }
[ "$(uname)" = Darwin ] || fail "this test runs on macOS only"

WORK=$(cd "$(mktemp -d)" && pwd -P)
REPORT="$WORK/report.json"
PORT=${PORT:-14271}
NEW=99.0.0
NOTES="Test note from the manifest"
cd "$ROOT"
OLD=$(jq -r .version src-tauri/tauri.conf.json)
LIVE=${LIVE:-0}
if [ "$LIVE" = 1 ]; then
  ENDPOINT=$(jq -r '.plugins.updater.endpoints[0]' src-tauri/tauri.conf.json)
  NEW=$(curl -fsSL "$ENDPOINT" | jq -r .version) || fail "cannot read the published manifest: $ENDPOINT"
  OLD=0.0.1
fi
bundle="target/debug/bundle/macos"
artifact=PuriCleaner-mac.app.tar.gz
installed="$WORK/Applications/Puri Cleaner.app"
binary="$installed/Contents/MacOS/puri-cleaner"
installed_version() { /usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$installed/Contents/Info.plist"; }
running() { pgrep -f "$binary" >/dev/null; }

cleanup() {
  if [ -n "${SERVER_PID:-}" ]; then kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null || true; fi
  pkill -f "$WORK/Applications" 2>/dev/null || true
  if [ "${KEEP:-0}" = 1 ]; then echo "  · work folder: $WORK"; else rm -rf "$WORK" 2>/dev/null || true; fi
}
trap cleanup EXIT

tauri() { (cd src-tauri && npx --yes @tauri-apps/cli@2 "$@"); }
if [ "$LIVE" = 1 ]; then
  echo "› checking the published release: $NEW from $ENDPOINT"
  config() { printf '{"version":"%s"%s}' "$OLD" "${1:-}"; }
elif [ -n "${REAL_KEY:-}" ]; then
  echo "› using the real key, with the public key in tauri.conf.json"
  KEY=$REAL_KEY
  config() { printf '{"productName":"Puri Cleaner"%s}' "${1:-}"; }
else
  echo "› making a throwaway signing key"
  tauri signer generate --ci -w "$WORK/key" >/dev/null 2>&1
  KEY="$WORK/key"
  config() { printf '{"plugins":{"updater":{"pubkey":"%s"}}%s}' "$(cat "$WORK/key.pub")" "${1:-}"; }
fi
build() { # <log name> <extra config>
  rm -rf "$bundle"
  tauri build --debug --bundles app --config "$(config "${2:-}")" >"$WORK/$1.log" 2>&1 || { tail -30 "$WORK/$1.log"; fail "build failed ($1)"; }
}

echo "› building the installed version ($OLD) and installing it"
build build-old
mkdir -p "$WORK/Applications" && ditto "$bundle/Puri Cleaner.app" "$installed"
[ "$(installed_version)" = "$OLD" ] || fail "the installed app is not $OLD (got $(installed_version))"

if [ "$LIVE" != 1 ]; then
echo "› building the new version ($NEW) with its signed update file"
TAURI_SIGNING_PRIVATE_KEY="$KEY" TAURI_SIGNING_PRIVATE_KEY_PASSWORD="" \
  build build-new ",\"version\":\"$NEW\",\"bundle\":{\"createUpdaterArtifacts\":true}"
mkdir -p "$WORK/serve" "$WORK/scan"
cp "$bundle/Puri Cleaner.app.tar.gz" "$WORK/good.bin"
cp "$bundle/Puri Cleaner.app.tar.gz.sig" "$WORK/serve/$artifact.sig"
# First the server offers a file one byte off, under the real file's signature.
{ cat "$WORK/good.bin"; printf x; } >"$WORK/serve/$artifact"
printf '%s' "$NOTES" >"$WORK/notes.txt"
scripts/update-manifest.sh "$NEW" "http://127.0.0.1:$PORT" "$WORK/serve" "$WORK/notes.txt" >"$WORK/serve/latest.json"
python3 -m http.server "$PORT" --bind 127.0.0.1 --directory "$WORK/serve" >"$WORK/server.log" 2>&1 &
SERVER_PID=$!
ENDPOINT="http://127.0.0.1:$PORT/latest.json"
fi
mkdir -p "$WORK/scan"

sed -e "s|__OLD__|$OLD|g" -e "s|__NEW__|$NEW|g" -e "s|__NOTES__|$NOTES|g" -e "s|__LIVE__|$LIVE|g" scripts/test-update.js >"$WORK/test.js"
node --check "$WORK/test.js" || fail "scripts/test-update.js has a syntax error"

echo "› opening the installed app ($OLD)"
export PURI_TEST_SCRIPT="$WORK/test.js" PURI_TEST_REPORT="$REPORT" PURI_TEST_SCAN_DIR="$WORK/scan"
export PURI_UPDATE_ENDPOINT="$ENDPOINT"
"$binary" >"$WORK/app.log" 2>&1 &

last=""
# Live mode downloads ~10 MB from GitHub, so it may wait longer.
for _ in $(seq 1 $([ "$LIVE" = 1 ] && echo 2400 || echo 960)); do
  sleep 0.25
  [ -f "$REPORT" ] || continue
  stage=$(sed -n 's/^ "stage": "\(.*\)",\{0,1\}$/\1/p' "$REPORT" | head -1)
  if [ "$stage" = "$last" ]; then
    # Live: the reopened app is a release build with no test hook, so it cannot
    # report. It has arrived once the bundle is the new version and it is running.
    if [ "$LIVE" = 1 ] && [ "$stage" = confirm ] && [ "$(installed_version)" = "$NEW" ] && running; then
      last=done; echo "  · done"; break
    fi
    continue
  fi
  last=$stage
  echo "  · $stage"
  case "$stage" in
    rejected)
      [ "$(installed_version)" = "$OLD" ] || fail "the app was changed although the file failed its signature"
      cp "$WORK/good.bin" "$WORK/serve/$artifact"
      ;;
    ready) [ "$(installed_version)" = "$OLD" ] || fail "the app was changed before Update was pressed" ;;
    done | FAILED) break ;;
  esac
done

mkdir -p target
cp "$REPORT" target/test-update-report.json 2>/dev/null || true
if [ "$last" != done ]; then
  echo "✗ update test failed (last stage: ${last:-not started}); see target/test-update-report.json"
  tail -5 "$WORK/app.log" 2>/dev/null || true
  [ -f "$REPORT" ] && sed -n '/"error"/p' "$REPORT"
  exit 1
fi

# Check the result on disk, not only what the window said.
[ "$(installed_version)" = "$NEW" ] || fail "the installed app is not $NEW (got $(installed_version))"
running || fail "the app did not reopen"
[ -z "$(find "$WORK/Applications" -mindepth 1 -maxdepth 1 ! -name "Puri Cleaner.app")" ] || fail "the updater left temporary files beside the app"
if [ "$LIVE" = 1 ]; then
  # The result must be the published app: Developer ID, notarized, accepted by Gatekeeper, universal.
  codesign --verify --deep --strict "$installed" || fail "the updated app's signature is broken"
  xcrun stapler validate "$installed" >/dev/null || fail "the updated app has no notarization ticket"
  spctl -a -vv "$installed" 2>&1 | grep -q "Notarized Developer ID" || fail "Gatekeeper does not accept the updated app"
  lipo -archs "$binary" | grep -q x86_64 || fail "the updated app is not universal"
  echo "  · the app in the same place is now the published $NEW (signed, notarized, accepted by Gatekeeper, universal) and reopened by itself"
  echo "  ! the reopened app is a release build, so its version is confirmed from Info.plist and the process, not from inside the app"
else
  # Debug bundles are not code-signed, so compare with the build itself
  # (the release's signature is checked in the Release workflow).
  diff -r "$bundle/Puri Cleaner.app" "$installed" >/dev/null || fail "the installed app differs from the new build"
  echo "  · the app in the same place is now $NEW, identical to the new build, and reopened by itself"
fi
echo "✓ update test passed: $OLD → $NEW"
