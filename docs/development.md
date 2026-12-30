# 開発の手順

yoshina を build して、test と測定を実行する手順と、Mac に入れる手順を書く。構成と制約は [architecture.md](architecture.md) にある。

## 道具を入れる

```bash
xcode-select --install
brew install rust
```

## model の file を置く

Hugging Face の `Miwa-Keita/zenz-v3.5-xsmall-gguf` にある `ggml-model-Q8_0.gguf` を、`<model を置く dir>/zenz-v3.5-xsmall/` に置く。`<model を置く dir>` が既定の場所のときは、次のとおりである。

```bash
mkdir -p ~/.local/share/yoshina/models/zenz-v3.5-xsmall
curl -L --fail -o ~/.local/share/yoshina/models/zenz-v3.5-xsmall/ggml-model-Q8_0.gguf \
  https://huggingface.co/Miwa-Keita/zenz-v3.5-xsmall-gguf/resolve/main/ggml-model-Q8_0.gguf
```

## build と test

```bash
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all
```

model の file が無いと、`cargo test` は失敗する。Mac に入れた yoshina は、読みを変換できない。

## Mac に入れる

```bash
macos/install.sh
```

`macos/install.sh` は、変換の本体と macOS の IME の app を build し、bundle を ad-hoc 署名して、`~/Library/Input Methods/yoshina.app` に置く。その後に、動いている yoshina を止める。macOS は、次に yoshina が使われたときに、置き換えた yoshina を起動する。最後に、置いた bundle を、入力ソースとして macOS に登録する。

最初の 1 回だけ、入力ソースに yoshina を足す。

1. システム設定の「キーボード」を開き、「入力ソース」の「編集…」を押す
2. 「+」を押し、「日本語」の中の yoshina を選んで、「追加」を押す
3. menu bar の入力メニューから yoshina を選ぶ

macOS は、入力ソースの一覧を、process ごとの cache に持つ。システム設定の cache が古いと、yoshina が「日本語」の一覧に出ない。出ないときは、システム設定を終了し、システム設定の cache を消してから、開き直す。

```bash
rm "$(getconf DARWIN_USER_CACHE_DIR)com.apple.Keyboard-Settings.extension/com.apple.IntlDataCache.le"*
```

Mac から消すときは、入力ソースから yoshina を外してから、`~/Library/Input Methods/yoshina.app` を消す。

bundle を作るだけのときは、`macos/build.sh` を実行する。bundle は `target/macos/yoshina.app` にできる。

## macOS が入力先を扱う順番を記録する

macOS が、入力先の object を作る時、消す時、有効にする時、無効にする時と、前面の app が変わった時を、file に記録できる。入力ソースを切り替えたときの動きを調べるときに使う。

```bash
YOSHINA_TRACE=1 macos/install.sh
```

`YOSHINA_TRACE=1` を付けて入れた yoshina は、`~/Library/Logs/yoshina-trace.log` に記録を書く。調べ終わったら、`macos/install.sh` で入れ直して、記録の file を消す。

## ローマ字の表を確かめる

ローマ字の表を直したときは、Mozc の repo の `src/data/preedit/romanji-hiragana.tsv` と比べる。Mozc の表と違う行があると、失敗する。

```bash
cargo run -p yoshina-core --example compare_romaji <Mozc の repo>/src/data/preedit/romanji-hiragana.tsv
```

## icon を作り直す

入力メニューに出す icon の形は、`macos/icon/make_icon.swift` にある。形を直したときは、`macos/Resources/icon.tiff` を作り直す。

```bash
swiftc -O -o target/make_icon macos/icon/make_icon.swift -framework AppKit
target/make_icon macos/Resources/icon.tiff
```

## カタカナの語と英語のつづりの表を作り直す

`crates/yoshina-core/data/english/` の `unidic.tsv` と `jmdict.tsv` は、`make.py` が作る。`make.py` は、UniDic を Python の package の `unidic-lite` から読み、JMdict を `scriptin/jmdict-simplified` の release にある `jmdict-eng-<版>.json` から読む。表の使い方は [conversion.md](conversion.md) の「英語の候補」にある。

```bash
uv run --no-project --with unidic-lite==1.0.8 python crates/yoshina-core/data/english/make.py <jmdict-eng の JSON>
cargo test -p yoshina-core english
```

`yoshina.tsv` は、手で書く。2 つの辞書に無い語と、同じ読みのつづりの順番を足す。1 行に、カタカナの語と英語のつづりを tab で区切って書き、同じ語の行は、先に使うつづりを先に書く。

## 学習の data を消す

yoshina が覚えた内容と、予測の候補に使う組をすべて消すときは、動いている yoshina を止めてから、`<学習の data を置く dir>` を消す。yoshina は、覚えた内容と組を memory にも持っているので、止めずに file だけを消すと、次の確定で、file を作り直す。`<学習の data を置く dir>` が既定の場所のときは、次のとおりである。

```bash
killall yoshina
rm -r ~/.local/share/yoshina/learning
```

macOS は、次に yoshina が使われたときに、yoshina を起動する。

予測の候補に使う組だけを消すときは、同じ手順で、`<学習の data を置く dir>` の `predictions.tsv` だけを消す。

## 学習と予測の候補の時間を測る

学習を入れたときの、変換、確定、起動の時間を測る。覚えた内容は、乱数で作る。引数は、覚えた内容の file に入れる行の数である。

```bash
cargo run --release -p yoshina-zenz --example learning 100000
```

予測の候補を探す時間、確定のときに組を足す時間、起動のときに読む時間、組が使う memory を測る。組は、乱数で作る。引数は、組の数である。

```bash
cargo run --release -p yoshina-core --example prediction 50000
```

## 変換を試す

```bash
target/release/yoshina convert きょうとではたらく
target/release/yoshina convert --context 新しい画面に追加する きのう
target/release/yoshina convert 1000000えんをはらう
target/release/yoshina convert --candidates 8 きのう
target/release/yoshina convert --candidates 8 --today 2026-12-30 きのう
target/release/yoshina convert --segments あたらしいきかくのしりょう
```

`--candidates` を付けると、候補の一覧も表示する。数は、変換の本体が model に作らせる候補の数である。説明がある候補は、表記と説明を tab で区切って表示する。`--today` を付けると、その日を今日として、日付の候補も並べる。

`--segments` を付けると、文節ごとに、表記と読みを表示する。model を使わずに、読みと表記の組を文節に分けるときは、`yoshina segments` に標準入力で渡す。1 行が 1 件で、読みと表記を tab で区切る。

`yoshina convert` は、Mac に入れた yoshina が space で変換するときと、同じ方法で変換する。ただし、学習で覚えた内容は使わない。学習の data も読み書きしない。読みは、変換の本体が半角にした後の文字で渡す（数字、数字の一部になる記号、ひらがなにならなかった英字は半角）。

## 変換の精度を測る

AJIMEE-Bench の repo を取ってきて、`evaluation_items.json` を渡す。一致の判定は [evaluation.md](evaluation.md) にある。

```bash
target/release/yoshina eval ajimee <AJIMEE-Bench の dir>/JWTD_v2/v1/evaluation_items.json
target/release/yoshina eval ajimee --candidates 8 <AJIMEE-Bench の dir>/JWTD_v2/v1/evaluation_items.json
```

`--candidates` を付けると、正解の表記が候補の一覧の何番目までにあるかと、候補の一覧を作る時間も表示する。

ほかの data は、`yoshina eval pairs` に標準入力で渡す。1 行が 1 件で、直前の文、読み、正解の表記を tab で区切る。履歴から作る評価セットは、file に書かずに、pipe で渡す。
