#!/bin/bash
# yoshina を build して、Mac に入れる。
# 使い方: macos/install.sh
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP="$ROOT/target/macos/yoshina.app"
DEST="$HOME/Library/Input Methods/yoshina.app"

"$ROOT/macos/build.sh"

# 別の dir に写し終えてから、古い bundle と入れ替える。写す途中で失敗しても、入っている yoshina が残る。
# 上書きにすると、古い file が残る。
STAGE="$(mktemp -d "$HOME/Library/Caches/yoshina-install.XXXXXX")"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/yoshina.app"
mkdir -p "$(dirname "$DEST")"
rm -rf "$DEST"
mv "$STAGE/yoshina.app" "$DEST"

# 動いている yoshina を止める。macOS は、次に yoshina が使われたときに、置き換えた yoshina を起動する。
pkill -f "Library/Input Methods/yoshina.app/Contents/MacOS/yoshina" || true

# 置いた bundle を、入力ソースとして macOS に登録する。入力ソースの有効と無効は変えない。
"$DEST/Contents/MacOS/yoshina" --register

# sandbox の中で動く app は、app ごとに、入力ソースの一覧の cache を持つ。yoshina が入っていない cache を消す。
# cache に無い入力ソースに切り替えると、app が落ちる。macOS は、app を次に起動したときに、cache を作り直す。
CACHE="$(getconf DARWIN_USER_CACHE_DIR)"
if [ -d "$CACHE" ]; then
  for list in "$CACHE"*/com.apple.IntlDataCache.le.kbdx; do
    [ -f "$list" ] || continue
    if ! grep -aq "Input Methods/yoshina.app" "$list"; then
      rm -f "${list%.kbdx}" "$list"
      echo "入力ソースの cache を消した: $(basename "$(dirname "$list")")"
    fi
  done
fi
echo "入れた: $DEST"
