#!/bin/bash
# yoshina を build して、Mac に入れる。
# 使い方: macos/install.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/target/macos/yoshina.app"
DEST="$HOME/Library/Input Methods/yoshina.app"

"$ROOT/macos/build.sh"

# 古い bundle を消してから置く。上書きすると、古い file が残る。
rm -rf "$DEST"
mkdir -p "$(dirname "$DEST")"
cp -R "$APP" "$DEST"

# 動いている yoshina を止める。macOS は、次に yoshina が使われたときに、置き換えた yoshina を起動する。
pkill -f "Library/Input Methods/yoshina.app/Contents/MacOS/yoshina" || true

# 置いた bundle を、入力ソースとして macOS に登録する。入力ソースの有効と無効は変えない。
"$DEST/Contents/MacOS/yoshina" --register
echo "入れた: $DEST"
