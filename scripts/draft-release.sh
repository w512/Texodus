#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
tag=${GITHUB_REF_NAME:?Missing tag}
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
version=${tag#v}
files=("Texodus-$version-x64-setup.exe" "Texodus-${version}_amd64.deb" "Texodus-$version-x86_64.AppImage")
(
    cd target/dist
    for file in "${files[@]}"; do test -s "$file"; done
    sha256sum "${files[@]}" > SHA256SUMS.txt
)
# List drafts as well as published releases. Do not treat API failures as absence.
release=$(gh api --paginate "repos/$GITHUB_REPOSITORY/releases?per_page=100" |
    jq -r --arg tag "$tag" '.[] | select(.tag_name == $tag) | if .draft then "draft" else "published" end')
case "$release" in
    '') gh release create "$tag" --verify-tag --draft --title "Texodus $version" --notes-file RELEASE_NOTES.md ;;
    draft) echo "Reusing existing draft for $tag" ;;
    *) echo "Refusing to modify a published or ambiguous release for $tag" >&2; exit 1 ;;
esac
files+=(SHA256SUMS.txt)
cd target/dist
gh release upload "$tag" "${files[@]}" --clobber
