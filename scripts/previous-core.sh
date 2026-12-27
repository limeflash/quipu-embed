#!/usr/bin/env bash
# Builds the core of the previous release into target/previous/quipu_embed.wasm, for the checks that
# an app can update the core and go back. Its sources, wrappers and tests stay in target/previous/src.
#
# It is built from its commit and not kept as a file: the checks run it, so records alone would not
# do, and the repository holds no binaries.
set -euo pipefail

# After a release this becomes the tag of that release. Before the first one it is the commit that
# apps build from.
previous=21e09cd118fba96cb7cbabd96a78b8b67f9413bf

cd "$(dirname "$0")/.."
folder=target/previous
rm -rf "$folder/src"
mkdir -p "$folder/src"
git archive "$previous" | tar -x -C "$folder/src"
(cd "$folder/src" && cargo build --release --target wasm32-unknown-unknown --target-dir ../build)
cp "$folder/build/wasm32-unknown-unknown/release/quipu_embed.wasm" "$folder/quipu_embed.wasm"
echo "$folder/quipu_embed.wasm is the core of $previous"
