#!/usr/bin/env bash
# Prints the CHANGELOG.md section of a tag (v0.1.0 → "## 0.1.0"); fails
# without one, so no release goes out undescribed.
set -euo pipefail

tag="${1:?usage: release-notes.sh <tag>}"
version="${tag#v}"

notes="$(awk -v head="## $version" '
    $0 == head || index($0, head " ") == 1 { found = 1; next }
    found && /^## / { exit }
    found { print }
' CHANGELOG.md)"

if [ -z "${notes//[[:space:]]/}" ]; then
    echo "CHANGELOG.md has no section for $version" >&2
    exit 1
fi
printf '%s\n' "$notes"
