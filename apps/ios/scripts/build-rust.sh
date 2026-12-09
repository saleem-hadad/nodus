#!/bin/bash
# Builds the iOS app's Rust core (27 MOB-191): crates/nodus-mobile as a static
# library for the phone, the simulator and this Mac (where NodusKit's
# `swift test` runs), put together as NodusKit/NodusCore.xcframework, and its
# Swift bindings in NodusKit/Sources/NodusKit/Generated. Both are git-ignored.
# It also builds the fake machine NodusKit's tests start (MOB-197).
#
#   apps/ios/scripts/build-rust.sh [--debug]
#
# Release by default; --debug builds faster and links bigger. A second run
# with nothing changed is near instant: cargo builds nothing, and the
# bindings and the framework are made again only when the library changed.
# The app's first build phase runs it, with --debug for a Debug build.
set -euo pipefail

# Xcode's build phases export the app's SDKROOT, deployment target and
# compilers, which would build the Mac slice and the build scripts against
# the phone's SDK, and change what cargo fingerprints, so every switch
# between Xcode and a terminal would build everything again. Start over
# with a terminal's environment.
if [ -n "${XCODE_VERSION_ACTUAL:-}" ]; then
  # Keeping cargo where the PATH found it: rustup's own ~/.cargo/bin, or
  # Homebrew's rustup, as on GitHub's runners. Xcode's app gets launchd's
  # bare PATH, which finds neither.
  tools=$(dirname "$(command -v cargo || echo "$HOME/.cargo/bin/cargo")")
  clean=(HOME="$HOME" PATH="$tools:$HOME/.cargo/bin:/opt/homebrew/opt/rustup/bin:/usr/bin:/bin:/usr/sbin:/sbin")
  for name in TMPDIR USER LANG DEVELOPER_DIR CARGO_HOME RUSTUP_HOME RUSTUP_TOOLCHAIN; do
    [ -z "${!name:-}" ] || clean+=("$name=${!name}")
  done
  exec env -i "${clean[@]}" "$0" "$@"
fi

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd "$here/../../.." && pwd)
kit="$repo/apps/ios/NodusKit"
work="$repo/target/nodus-mobile"

# Xcode's build phases run with a bare PATH.
cargo=$(command -v cargo || echo "$HOME/.cargo/bin/cargo")

profile=release
release=--release
case "${1:-}" in
  "") ;;
  --debug) profile=debug release= ;;
  *) echo "usage: $0 [--debug]" >&2; exit 2 ;;
esac

# Each worktree builds its own target/, and disk is tight.
export CARGO_INCREMENTAL=0
cd "$repo"

phone="$repo/target/aarch64-apple-ios/$profile/libnodus_mobile.a"
simulator="$repo/target/aarch64-apple-ios-sim/$profile/libnodus_mobile.a"
mac="$repo/target/aarch64-apple-darwin/$profile/libnodus_mobile.a"
for target in aarch64-apple-ios aarch64-apple-ios-sim aarch64-apple-darwin; do
  "$cargo" rustc --quiet -p nodus-mobile --lib --crate-type staticlib --target "$target" ${release:+"$release"}
done

# Copies $1 to $2 when they differ, so what Xcode builds from keeps its
# date when nothing changed.
put() {
  cmp -s "$1" "$2" || { mkdir -p "$(dirname "$2")"; cp "$1" "$2"; }
}

# What was made from the other profile's libraries is stale, even when
# they're older than it.
if [ "$(cat "$work/profile" 2>/dev/null)" != "$profile" ]; then
  rm -f "$work/bindings.stamp" "$kit/NodusCore.xcframework/Info.plist"
fi

# The bindings, from the library's own metadata, at the library's UniFFI.
swift="$kit/Sources/NodusKit/Generated/nodus_mobile.swift"
headers="$work/headers/nodus_mobileFFI"
made="$work/bindings.stamp"
if [ ! -f "$swift" ] || [ ! -f "$headers/module.modulemap" ] || [ ! -f "$made" ] ||
  [ "$mac" -nt "$made" ] || [ "$here/build-rust.sh" -nt "$made" ]; then
  rm -rf "$work/bindings"
  "$cargo" run --quiet -p nodus-mobile --features bindgen --bin uniffi-bindgen-swift -- \
    "$mac" "$work/bindings" --swift-sources --headers \
    --modulemap --module-name nodus_mobileFFI --modulemap-filename module.modulemap
  put "$work/bindings/nodus_mobile.swift" "$swift"
  put "$work/bindings/nodus_mobileFFI.h" "$headers/nodus_mobileFFI.h"
  put "$work/bindings/module.modulemap" "$headers/module.modulemap"
  touch "$made"
fi

# The framework. Its headers sit in a folder named after their module, so
# they can't clash with another framework's module map.
framework="$kit/NodusCore.xcframework"
stamp="$framework/Info.plist"
stale=0
[ -f "$stamp" ] || stale=1
for file in "$phone" "$simulator" "$mac" "$headers/nodus_mobileFFI.h" "$headers/module.modulemap" "$here/build-rust.sh"; do
  [ "$stale" = 1 ] || [ ! "$file" -nt "$stamp" ] || stale=1
done
if [ "$stale" = 1 ]; then
  rm -rf "$work/NodusCore.xcframework"
  xcodebuild -create-xcframework \
    -library "$phone" -headers "$work/headers" \
    -library "$simulator" -headers "$work/headers" \
    -library "$mac" -headers "$work/headers" \
    -output "$work/NodusCore.xcframework" >/dev/null
  rm -rf "$framework"
  mv "$work/NodusCore.xcframework" "$framework"
fi

echo "$profile" >"$work/profile"

"$cargo" build --quiet -p nodus-mobile --example fake-machine
