#!/bin/bash
# Write the in-app updater's manifest (latest.json) to stdout.
#
#   scripts/update-manifest.sh <version> <base-url> <dir> [notes-file]
#
# <dir>        holds the update files under their release names, each with the
#              signature (.sig) that `tauri build` wrote next to it:
#              PuriCleaner-mac.app.tar.gz (universal: Apple Silicon and Intel)
#              and PuriCleaner-windows-setup.exe. A system without a .sig is
#              left out (apps on it will not see the new version).
# <base-url>   where apps download those files, e.g.
#              https://github.com/<owner>/<repo>/releases/download/v<version>
# [notes-file] "What's new", shown before updating (plain text, one item per
#              line). No file, no notes.
#
# Used by the Release workflow and scripts/test-update.sh. Needs jq.
set -euo pipefail
[ $# -ge 3 ] || { sed -n '2,16p' "$0" >&2; exit 2; }
version=$1 base=${2%/} dir=$3 notes_file=${4:-}

notes=""
if [ -n "$notes_file" ] && [ -f "$notes_file" ]; then notes=$(cat "$notes_file"); fi

platforms='{}'
add() { # <platform key> <file name>
  [ -f "$dir/$2.sig" ] && [ -f "$dir/$2" ] || return 0
  platforms=$(jq --arg key "$1" --arg url "$base/$2" --rawfile sig "$dir/$2.sig" \
    '.[$key] = { signature: ($sig | gsub("\\s"; "")), url: $url }' <<<"$platforms")
}
add darwin-aarch64 PuriCleaner-mac.app.tar.gz
add darwin-x86_64 PuriCleaner-mac.app.tar.gz
add windows-x86_64 PuriCleaner-windows-setup.exe
[ "$platforms" != '{}' ] || { echo "No signed update file in $dir" >&2; exit 1; }

jq -n --arg version "$version" --arg notes "$notes" --arg date "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --argjson platforms "$platforms" \
  '{ version: $version, notes: $notes, pub_date: $date, platforms: $platforms }'
