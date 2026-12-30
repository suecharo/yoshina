# Mac に入れる手順

yoshina を build して Mac に入れる手順と、更新する手順、消す手順を書く。入れた後の操作は [input.md](input.md) にある。

yoshina は、Apple Silicon の Mac で使う。model の計算を、Apple Silicon の CPU の命令に合わせて書いてあるためである。動きは macOS 27 で確かめてある。

## 1. 道具を入れる

Xcode の Command Line Tools と Rust を入れる。Xcode は要らない。

```bash
xcode-select --install
brew install rust
```

## 2. repo を取ってくる

```bash
git clone https://github.com/suecharo/yoshina.git
cd yoshina
```

## 3. model の file を置く

Hugging Face の `Miwa-Keita/zenz-v3.5-xsmall-gguf` にある `ggml-model-Q8_0.gguf`（約 58 MB）を、`<model を置く dir>/zenz-v3.5-xsmall/` に置く。`<model を置く dir>` が既定の場所のときは、次のとおりである。

```bash
mkdir -p ~/.local/share/yoshina/models/zenz-v3.5-xsmall
curl -L --fail -o ~/.local/share/yoshina/models/zenz-v3.5-xsmall/ggml-model-Q8_0.gguf \
  https://huggingface.co/Miwa-Keita/zenz-v3.5-xsmall-gguf/resolve/main/ggml-model-Q8_0.gguf
```

model の file が無いと、yoshina は、読みを変換できない。

## 4. build して入れる

```bash
macos/install.sh
```

`macos/install.sh` は、次の順に実行する。

1. 変換の本体と macOS の IME の app を build し、bundle を ad-hoc 署名する
2. bundle を、`~/Library/Input Methods/yoshina.app` と入れ替える
3. 動いている yoshina を止める。macOS は、入力ソースを yoshina に切り替えたときか、入力先の focus を外して戻したときに、置き換えた yoshina を起動する
4. 置いた bundle を、入力ソースとして macOS に登録する
5. yoshina が入っていない、app ごとの入力ソースの cache を消す（「入力ソースの cache」）

## 5. 入力ソースに足す

最初の 1 回だけ、入力ソースに yoshina を足す。

1. システム設定の「キーボード」を開き、「入力ソース」の「編集…」を押す
2. 「+」を押し、「日本語」の中の yoshina を選んで、「追加」を押す
3. menu bar の入力メニューから yoshina を選ぶ

yoshina を入れたときに動いていた app は、終了して開き直す。開き直さずに yoshina に切り替えると、app が落ちることがある。

### 入力ソースの cache

macOS は、sandbox の中で動く app ごとに、入力ソースの一覧の cache を持つ。cache は `$(getconf DARWIN_USER_CACHE_DIR)<app の bundle ID>/` の `com.apple.IntlDataCache.le` と `com.apple.IntlDataCache.le.kbdx` である。macOS は、入力ソースを足しても、cache を作り直さない。

- cache に yoshina が無い app で、yoshina に切り替えると、app が落ちる。macOS の、入力ソースを切り替える表示が、cache に無い入力ソースを扱えないためである
- システム設定の cache に yoshina が無いと、yoshina が「日本語」の一覧に出ない
- `macos/install.sh` が cache を消すと、macOS は、app を次に起動したときに、cache を作り直す。動いている app は、終了して開き直すまで、古い一覧を使う

## 更新する

```bash
git pull
macos/install.sh
```

入力ソースを足し直す必要は無い。

## 学習の data を消す

yoshina が覚えた内容と、予測の候補に使う組をすべて消すときは、動いている yoshina を止めてから、`<学習の data を置く dir>` を消す。yoshina は、覚えた内容と組を memory にも持っているので、止めずに消すと、次の確定で file を作り直し、消す前に覚えた内容で変換を続ける。`<学習の data を置く dir>` が既定の場所のときは、次のとおりである。

```bash
killall yoshina
rm -r ~/.local/share/yoshina/learning
```

macOS は、次に yoshina が使われたときに、yoshina を起動する。

予測の候補に使う組だけを消すときは、同じ手順で、`<学習の data を置く dir>` の `predictions.tsv` だけを消す。

## Mac から消す

1. システム設定の「キーボード」の「入力ソース」の「編集…」で、yoshina を外す
2. `~/Library/Input Methods/yoshina.app` を消す
3. model と学習の data も消すときは、`~/.local/share/yoshina` を消す
