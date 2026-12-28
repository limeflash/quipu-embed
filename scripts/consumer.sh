#!/usr/bin/env bash
# Builds a program that depends on quipu-embed in every way an app might, runs it, and checks that
# nothing of the C functions of the .wasm is in it.
set -euo pipefail

cd "$(dirname "$0")/../consumer"
cargo fmt --check
cargo clippy -- -D warnings

for panic in unwind abort; do
  for profile in debug release; do
    echo "== $profile, panic = $panic"
    built=target/$panic/$profile
    flag=$([ "$profile" = release ] && echo --release || true)
    CARGO_PROFILE_DEV_PANIC=$panic CARGO_PROFILE_RELEASE_PANIC=$panic \
      cargo build $flag --target-dir "target/$panic"
    "$built/consumer" | tee "$built/said"
    grep -q "panic = $panic" "$built/said"

    # The names of symbols are in the program itself, on Windows in the .pdb beside it.
    files=()
    for file in "$built"/consumer "$built"/consumer.exe "$built"/consumer.pdb; do
      if [ -f "$file" ]; then files+=("$file"); fi
    done
    grep -aq consumer_has_names "${files[@]}" || { echo "no names to look at"; exit 1; }
    if grep -aoE 'qe_(alloc|call|out)' "${files[@]}"; then
      echo "a C function of the .wasm is in the program"; exit 1
    fi
    if find "$built" -name '*quipu_embed*' | grep -E '\.(dll|so|dylib)$'; then
      echo "a library that nobody uses was built"; exit 1
    fi
  done
done
echo "== the program is clean"
