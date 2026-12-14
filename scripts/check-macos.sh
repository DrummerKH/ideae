#!/bin/bash
# Type-checks the macOS build from Linux: cargo-zigbuild compiles the C parts
# with Zig's macOS headers. gpui's Metal shaders are stitched by a build
# script that runs on macOS only, so empty placeholders stand in for them;
# this checks the Rust, it builds nothing to run.
#   rustup target add aarch64-apple-darwin; cargo install cargo-zigbuild
set -e
cd "$(dirname "$0")/.."
target=aarch64-apple-darwin
dir=target/mac
log=$(mktemp)
trap 'rm -f "$log"' EXIT
for attempt in 1 2 3; do
  if cargo-zigbuild check --target "$target" --target-dir "$dir" "$@" 2>&1 | tee "$log"; [ "${PIPESTATUS[0]}" = 0 ]; then
    exit 0
  fi
  # The placeholders the compiler could not read, wherever cargo lays out
  # its build scripts' out dirs: a fresh target dir has none yet, the first
  # run makes them.
  missing=$(grep -o "couldn't read \`[^\`]*\.metal\`" "$log" | cut -d'`' -f2 | sort -u)
  [ -n "$missing" ] || exit 1
  while IFS= read -r file; do
    mkdir -p "$(dirname "$file")"
    touch "$file"
  done <<< "$missing"
done
exit 1
