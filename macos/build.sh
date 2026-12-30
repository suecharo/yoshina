#!/bin/bash
# yoshina の bundle を build して、ad-hoc 署名する。
# 使い方: macos/build.sh
# 出力: target/macos/yoshina.app
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/target/macos/yoshina.app"

cargo build --release --manifest-path "$ROOT/Cargo.toml" -p yoshina-ffi

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$ROOT/macos/Info.plist" "$APP/Contents/Info.plist"
cp -R "$ROOT/macos/Resources/." "$APP/Contents/Resources/"

# bundle の版は、Cargo の workspace の版に合わせる。
VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/Cargo.toml" | head -n 1)"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $VERSION" "$APP/Contents/Info.plist"

# YOSHINA_TRACE=1 を付けると、調査用の記録を書く yoshina を build する。
TRACE=()
if [ "${YOSHINA_TRACE:-}" = 1 ]; then
  TRACE=(-D YOSHINA_TRACE)
  echo "調査用の記録を書く yoshina を build する"
fi

swiftc -O ${TRACE[@]+"${TRACE[@]}"} -o "$APP/Contents/MacOS/yoshina" "$ROOT"/macos/Sources/*.swift \
  -import-objc-header "$ROOT/crates/yoshina-ffi/include/yoshina.h" \
  -Xlinker "$ROOT/target/release/libyoshina_ffi.a" \
  -framework Cocoa -framework InputMethodKit

codesign --force --sign - "$APP"
codesign --verify "$APP"
echo "build した: $APP"
