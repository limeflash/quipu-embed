#!/usr/bin/env bash
# Checks the promise of docs/DESIGN.md, "Versions", against earlier cores: an app can take
# the new core and go back, with the wrapper it has. Build the core first:
#
#   cargo build --release --target wasm32-unknown-unknown
#   bash scripts/compat.sh
#
# The earlier cores are built from their commits and not kept as files, nor as records they wrote:
# the checks run them, and the repository holds no binaries.
set -euo pipefail

cd "$(dirname "$0")/.."
root=$(pwd -W 2>/dev/null || pwd) # Git Bash on Windows: a path that Node and Go understand
built=target/wasm32-unknown-unknown/release/quipu_embed.wasm
test -f "$built" || { echo "build the core first"; exit 1; }

# The program that uses the native API: js/compat.test.js gives it records and takes them from it.
cargo build --manifest-path consumer/Cargo.toml --target-dir target/consumer
consumer=$root/target/consumer/debug/consumer

# check <commit or tag> [tests of its wrappers to leave out: JavaScript, Go]
check() {
  local previous=$1 js_exception=${2:-} go_exception=${3:-}
  local old=target/previous/$previous
  local core=$old/build/wasm32-unknown-unknown/release/quipu_embed.wasm

  echo "== build the core of $previous"
  rm -rf "$old/src"
  mkdir -p "$old/src"
  git archive "$previous" | tar -x -C "$old/src"
  (cd "$old/src" && cargo build --release --target wasm32-unknown-unknown --target-dir ../build)

  echo "== records of each core, read by the other"
  QUIPU_EMBED_CONSUMER="$consumer" QUIPU_EMBED_PREVIOUS_WASM="$root/$core" \
    node --test js/compat.test.js

  echo "== the wrappers of now with the core of $previous"
  QUIPU_EMBED_WASM="$root/$core" node --test js/real.test.js js/version.test.js js/import.test.js js/forget.test.js
  # The shared cases are about the core, not the wrapper, and new ones ask for what is new.
  (cd go && QUIPU_EMBED_WASM="$root/$core" CI=1 go test -count=1 -skip '^TestSharedCases$' ./...)

  echo "== the wrappers and the shared cases of $previous with the core of now"
  mkdir -p "$old/src/$(dirname "$built")"
  cp "$built" "$old/src/$built"
  (cd "$old/src" && node --test ${js_exception:+--test-skip-pattern="$js_exception"} "js/*.test.js")
  (cd "$old/src/go" && CI=1 go test -count=1 ${go_exception:+-skip "$go_exception"} ./...)
}

# The earlier releases. A wrapper of them expects the core to have its own version.
check 7596c403bd0a6f612c2b4dde02c8572be8c05fcc 'the version of the real core' '^TestTheVersionOfTheCore$' # 0.3.1
check v0.3.0 'the version of the real core' '^TestTheVersionOfTheCore$'
check v0.2.0 'the version of the real core' '^TestTheVersionOfTheCore$'

# The commit apps built from before the first release. Its tests expect `state` of a record with a
# higher `v`. The core now says `newer`, which that wrapper calls `core`; it still writes nothing.
check 21e09cd118fba96cb7cbabd96a78b8b67f9413bf 'a record of another version is an error' \
  'TestNothingIsWrittenOverABadRecord/"v":2|TestSharedCases/a_record_of_another_version'

echo "== the promise holds"
