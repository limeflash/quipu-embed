#!/usr/bin/env bash
# release-check.sh <tag> <folder>: is this commit ready to be released under this tag, with the
# files of that folder? Writes the notes of the release to release-notes.md. It publishes nothing.
set -euo pipefail

tag=$1
folder=$(cd "$2" && pwd)
cd "$(dirname "$0")/.."

version=$(node scripts/version.mjs)
if [ "$tag" != "v$version" ]; then
  echo "the tag is $tag, the files say $version"
  exit 1
fi
# Go looks for the module of a folder under a tag of its own.
for name in "$tag" "go/$tag"; do
  if [ "$(git rev-parse --verify --quiet "refs/tags/$name^{commit}")" != "$(git rev-parse HEAD)" ]; then
    echo "the tag $name must be on this commit: push both tags together"
    exit 1
  fi
done
(cd "$folder" && test -s quipu_embed.wasm && sha256sum -c quipu_embed.wasm.sha256)

# The part of the changelog between this heading and the next one.
awk -v heading="## $version" '$0 == heading { on = 1; next } /^## / { on = 0 } on' CHANGELOG.md > release-notes.md
grep -q '[^[:space:]]' release-notes.md || { echo "CHANGELOG.md says nothing about $version"; exit 1; }
printf '\nSHA-256 of `quipu_embed.wasm`: `%s`\n' "$(cut -c1-64 "$folder/quipu_embed.wasm.sha256")" >> release-notes.md
