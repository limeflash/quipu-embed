#!/usr/bin/env bash
# Checks the promise of docs/DESIGN.md, "Versions", against the previous release: an app can take
# the new core and go back, with the wrapper it has. Build the core first:
#
#   cargo build --release --target wasm32-unknown-unknown
#   bash scripts/compat.sh
#
# The previous core is built from its commit and not kept as a file, nor as records it wrote: the
# checks run it, and the repository holds no binaries.
set -euo pipefail

# After a release this becomes its tag, and the exceptions below go. Before the first release it is
# the commit that apps build from.
previous=21e09cd118fba96cb7cbabd96a78b8b67f9413bf
# Its tests expect `state` of a record with a higher `v`. The core now says `newer`, which that
# wrapper calls `core`; it still writes nothing.
js_exception='a record of another version is an error'
go_exception='TestNothingIsWrittenOverABadRecord/"v":2|TestSharedCases/a_record_of_another_version'

cd "$(dirname "$0")/.."
root=$(pwd -W 2>/dev/null || pwd) # Git Bash on Windows: a path that Node and Go understand
built=target/wasm32-unknown-unknown/release/quipu_embed.wasm
old=target/previous
test -f "$built" || { echo "build the core first"; exit 1; }

echo "== build the core of $previous"
rm -rf "$old/src"
mkdir -p "$old/src"
git archive "$previous" | tar -x -C "$old/src"
(cd "$old/src" && cargo build --release --target wasm32-unknown-unknown --target-dir ../build)
cp "$old/build/wasm32-unknown-unknown/release/quipu_embed.wasm" "$old/quipu_embed.wasm"

echo "== records of each core, read by the other"
QUIPU_EMBED_PREVIOUS_WASM="$root/$old/quipu_embed.wasm" node --test js/compat.test.js

echo "== the wrappers of now with the core of then"
QUIPU_EMBED_WASM="$root/$old/quipu_embed.wasm" node --test js/real.test.js js/version.test.js
# The shared cases are about the core, not the wrapper, and new ones ask for what is new.
(cd go && QUIPU_EMBED_WASM="$root/$old/quipu_embed.wasm" CI=1 go test -count=1 -skip '^TestSharedCases$' ./...)

echo "== the wrappers and the shared cases of then with the core of now"
mkdir -p "$old/src/$(dirname "$built")"
cp "$built" "$old/src/$built"
(cd "$old/src" && node --test --test-skip-pattern="$js_exception" js/real.test.js)
(cd "$old/src/go" && CI=1 go test -count=1 -skip "$go_exception" ./...)

echo "== the promise holds"
