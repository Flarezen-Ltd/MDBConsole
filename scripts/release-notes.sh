#!/usr/bin/env bash
# Print the CHANGELOG.md section of one release (without its heading).
#   scripts/release-notes.sh 1.2.0
# Exits non-zero when the section is missing or empty, so a release can't go out without notes.
set -Eeuo pipefail
cd "$(dirname "$0")/.."
version="${1:?usage: release-notes.sh <version, e.g. 1.2.0>}"
version="${version#v}"
notes="$(awk -v v="$version" '
  $0 ~ "^## \\[" v "\\]" { on = 1; next }
  on && /^## \[/        { exit }
  on && /^\[[^]]+\]: /  { exit }
  on                    { print }
' CHANGELOG.md | sed '/./,$!d' | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}')"
if [[ -z "${notes//[[:space:]]/}" ]]; then
  echo "CHANGELOG.md has no notes for version $version" >&2
  exit 1
fi
printf '%s\n' "$notes"
