# 開発の手順

yoshina の test と測定を実行する手順と、表と icon を作り直す手順を書く。道具と model の file を用意する手順と、Mac に入れる手順は [install.md](install.md)、構成と制約は [architecture.md](architecture.md) にある。

## build と test

```bash
cargo build --release
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all
```

model の file が無いと、`cargo test` は失敗する。

code を直した yoshina を Mac で使うときは、`macos/install.sh` を実行する。bundle を作るだけのときは、`macos/build.sh` を実行する。bundle は `target/macos/yoshina.app` にできる。

## 入力先の動きを記録する

調査用の記録を書く yoshina を入れると、次の 3 つを file に記録できる。

- macOS が、入力先の object を作る時、消す時、有効にする時、無効にする時と、前面の app が変わった時。入力ソースを切り替えたときの動きを調べるときに使う
- 入力先の app が、cursor の左の文字を返すか。入力を始める key のたびに、yoshina が直前の文に使うために読んだ値から、1 行を記録する。記録するのは、app の bundle ID、返った位置と文字の数、直前の文に使ったか、改行と画面に見えない文字の種類と数、yoshina が確定した文字と一致した文字の数と位置、呼び出しの時間である。記録を書く yoshina は、入力先が有効になった時にも、同じ値を読んで記録する。key を打たずに、入力先が返す値を測るためである
- key ごとの、入力先の動き。入力先の app が返す、選択の範囲と入力中の文字の範囲と、yoshina が入力先に渡した、確定する文字の数、表示する文字の数、cursor の位置、選ばれている文節の範囲と、候補の一覧の window が画面の共有から外れているかを記録する。どの key かは記録しない

```bash
YOSHINA_TRACE=1 macos/install.sh
```

`YOSHINA_TRACE=1` を付けて入れた yoshina は、`~/Library/Logs/yoshina-trace.log` に記録を書く。調べ終わったら、`macos/install.sh` で入れ直して、記録の file を消す。

記録に、打った key、読み、表記、入力先が返した文字は書かない。cursor の位置を聞かない app は、普段の yoshina と同じである（[architecture.md](architecture.md) の「役割の分け方」）。

## ローマ字の表を確かめる

ローマ字の表を直したときは、Mozc の repo の `src/data/preedit/romanji-hiragana.tsv` と比べる。Mozc の表と違う行があると、失敗する。

```bash
cargo run -p yoshina-core --example compare_romaji <Mozc の repo>/src/data/preedit/romanji-hiragana.tsv
```

## icon を作り直す

icon の形は、`macos/icon/make_icon.swift` にある。形を直したときは、入力メニューに出す `macos/Resources/icon.tiff` と、README に載せる `macos/icon/icon.png` を作り直す。

```bash
swiftc -O -o target/make_icon macos/icon/make_icon.swift -framework AppKit
target/make_icon macos/Resources/icon.tiff macos/icon/icon.png
```

## カタカナの語と英語のつづりの表を作り直す

`crates/yoshina-core/data/english/` の `unidic.tsv` と `jmdict.tsv` は、`make.py` が作る。`make.py` は、UniDic を Python の package の `unidic-lite` から読み、JMdict を `scriptin/jmdict-simplified` の release にある `jmdict-eng-<版>.json` から読む。表の使い方は [candidates.md](candidates.md) の「英語の候補」にある。

```bash
uv run --no-project --with unidic-lite==1.0.8 python crates/yoshina-core/data/english/make.py <jmdict-eng の JSON>
cargo test -p yoshina-core english
```

`yoshina.tsv` は、手で書く。2 つの辞書に無い語と、同じ読みのつづりの順番を足す。1 行に、カタカナの語と英語のつづりを tab で区切って書き、同じ語の行は、先に使うつづりを先に書く。

## 学習と予測の候補の時間を測る

学習を入れたときの、変換、確定、起動の時間を測る。覚えた内容は、乱数で作る。引数は、覚えた内容の file に入れる行の数である。

```bash
cargo run --release -p yoshina-zenz --example learning 100000
```

予測の候補を探す時間、確定のときに組を足す時間、起動のときに読む時間、組が使う memory を測る。組は、乱数で作る。引数は、組の数である。

```bash
cargo run --release -p yoshina-core --example prediction 50000
```

## memory を測る

変換の本体が確保する memory（heap）を、model の読み込み、カタカナの語と英語のつづりの表、変換、候補の一覧の段階ごとに表示する。段階が終わった後も持ち続ける大きさと、段階の途中の最大の大きさが出る。macOS の IME の app が使う memory は入らない。

```bash
cargo run --release -p yoshina-zenz --example memory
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

`--candidates` を付けると、正解の表記が、画面に表示する候補の一覧の何番目までにあるかと、一覧を作る時間も表示する。日付の候補は並べない。

ほかの data は、`yoshina eval pairs` に標準入力で渡す。1 行が 1 件で、直前の文、読み、正解の表記を tab で区切る。履歴から作る評価セットは、file に書かずに、pipe で渡す。

## 確定の記録を数える

ユーザーが yoshina で確定した結果を、`<学習の data を置く dir>` の確定の記録から数える。数えるものは [evaluation.md](evaluation.md) の「確定の記録で数えるもの」にある。

```bash
target/release/yoshina eval records
target/release/yoshina eval records --since 2026-12-30
target/release/yoshina eval records --replay
target/release/yoshina eval records --replay --outputs
```

`--since` を付けると、その日（協定世界時）から後の記録だけを数える。その日も数える。日付は、月と日を 2 桁で書く。`--replay` を付けると、今の変換で測り直す。`--outputs` を付けると、選び直した文節と、今の変換が確定した表記と違う確定の、読みと表記も表示する。表示には、ユーザーが打った語が入る。

ほかの command と option は、引数を付けずに `yoshina` を実行すると表示される。
