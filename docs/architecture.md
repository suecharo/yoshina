# 構成

yoshina は、変換の本体と、macOS の IME の app の 2 つでできている。

## 役割の分け方

| 部分 | 言語 | 役割 |
|---|---|---|
| 変換の本体 | Rust | key の動き、ローマ字からかなへの変換、入力の状態、model の呼び出し、候補、文節、学習、予測の候補、評価 |
| macOS の IME の app | Swift | InputMethodKit で key を受け取る。変換の本体の関数を呼ぶ。下線付きの文字と候補の一覧を表示する。確定した表記を入力先に渡す |

- macOS の IME の app は、入力の状態を持たず、key の動きも決めない。macOS から受け取った key の値（key code、文字、修飾 key）を、そのまま変換の本体に渡す。変換の本体は、表示する文字、選ばれている文節の範囲、候補の一覧（表記と説明）、選ばれている候補の位置、確定する文字、key を入力先の app に渡すかどうかを返す。入力中の予測の候補も、候補の一覧として返す。そのときは、どの候補も選ばれていない。変換の本体を OS に依らない形に保つためと、key の動きを変換の本体の test で確かめるためである
- macOS は、入力先ごとに、macOS の IME の app の入力先の object を作り、入力ソースが切り替わるたびに作り直す。macOS の IME の app は、入力先の object ごとに、変換の本体の入力の状態を 1 つ作る
- model、直前の文、学習で覚えた内容、予測の候補に使う組は、process に 1 つ作り、key と一緒に変換の本体に渡す。入力の状態の中に持つと、入力ソースを切り替えたときに消えるためである
- macOS の IME の app は、前面の app が変わると、次の key を渡す前に、直前の文のうち、確定した表記をつないだ文字を空にする。入力ソースが切り替わっている間は、key が yoshina に届かないので、前面の app が変わったことを覚えておく
- macOS の IME の app は、入力を始める key を変換の本体に渡す前に、入力先の app に、cursor の位置と、cursor の左の 40 文字を聞く。返った文字と、入力先の app の bundle ID を、変換の本体に渡す。入力を始める key かどうかと、返った文字を直前の文に使うかは、変換の本体が決める（[conversion.md](conversion.md) の「直前の文」）
- 入力先の app への呼び出しは、返事が来るまで yoshina を止める。macOS の IME の app は、1 回の呼び出しが 0.5 秒を超えた app には、yoshina を起動し直すまで聞かない。Word、Excel、PowerPoint には聞かない。cursor の位置を聞くと、app が止まる恐れがある
- 変換の本体は、key を処理する関数の中で、変換を終えてから結果を返す。別の thread を使わない
- 変換の本体は、macOS の API を呼ばない。日付の候補に使う今日の日付は、macOS の IME の app が、key と一緒に変換の本体に渡す
- yoshina が読みと表記を書く file は、「学習の data」の file だけである。打った key、読み、表記、入力先の app が返した文字を、log と、調査用の記録（[development.md](development.md) の「入力先の動きを記録する」）に書かない。読みと表記と、入力先の文字には、人名のような、ほかの人に見せない語が入るためである

## 変換の本体の crate

| crate | 役割 |
|---|---|
| `yoshina-core` | key の動き、ローマ字の表、数字の隣の記号、かなで打った数の表記、打ち間違いの読みの訂正、入力中と変換中の状態、直前の文、かなの変換、読みを model に渡す方法、表記を文節に分ける方法、候補の一覧と日付の候補、カタカナの語と英語のつづりの表、学習、予測の候補、学習の data の読み書き、model を動かす部分が満たす形（`Model`） |
| `yoshina-zenz` | zenz-v3.5-xsmall を動かす部分。GGUF の読み込み、tokenizer、model の計算、prompt |
| `yoshina-cli` | terminal から変換を試す道具と、変換の精度を測る道具 |
| `yoshina-ffi` | macOS の IME の app が呼ぶ C の関数と、関数の宣言（`include/yoshina.h`）。macOS の key の値を、`yoshina-core` の key に直す。model を読み込んで、`yoshina-core` に渡す |

- `yoshina-core` は、`yoshina-zenz` に依存しない。model を差し替えるときに、model を動かす部分の crate だけを足すためである。`yoshina-zenz` に依存するのは、`yoshina-cli` と `yoshina-ffi` である
- `yoshina-core` は、時計を読まない。学習の data に書く日時は、`yoshina-ffi` が、key と一緒に渡す。test で、日時を決められるようにするためである
- `yoshina-core` は、macOS の key の値を扱わない。ほかの OS に持っていくときに、`yoshina-ffi` に当たる crate だけを足すためである

## macOS の IME の app

- source は `macos/` にある。build は、`swiftc` を直接呼び、`yoshina-ffi` の static library を link する。Xcode を使わずに、Command Line Tools だけで build するためである
- bundle は、ad-hoc 署名する。署名用の証明書は使わない
- 候補の一覧と予測の候補は、yoshina が自分で作る 1 つの window に描く。window は、変換の本体が返した候補と説明と、選ばれている候補の位置を描くだけで、key と mouse の操作を受け取らない
- 候補の window には、画面の共有と録画から外す設定（`NSWindow` の `sharingType` の `.none`）を、window を作るときに付ける。macOS の録画は、設定を付けた window を写さない。設定を守らない方法で画面を写す app には、候補が映る。window を表示した後に設定を変えると、macOS の window に伝わらないことがあるので、候補の種類で設定を切り替えない
- 変換中の文字は、選ばれている文節も、細い下線で入力先に渡す。選ばれている文節は、下線を別の区切りにして、cursor を右端に置いて示す。太い下線を付けると、macOS が、その範囲を入力先の選択の範囲にする。Chromium で作った app は、選択の範囲を選択の色で塗るので、暗い配色の画面で、選ばれている文節が読めなくなる
- bundle の ID は `io.github.suecharo.inputmethod.yoshina` である。ID を変えると、ユーザーは入力ソースを足し直すことになる

## model

- model は、zenz-v3.5-xsmall の GGUF である。変換の本体が、GGUF の読み込み、tokenizer、model の計算を自分で行う。llama.cpp などの推論の library を使わない。zenz-v3.5-xsmall の構造（zenz-hc4）の計算が、本家の llama.cpp に無いためである
- model の計算は CPU で行う。zenz-v3.5-xsmall は model が小さく、Metal で計算すると CPU より遅い
- model の file は、repo に入れない。`<model を置く dir>` に置く。`<model を置く dir>` の既定は `~/.local/share/yoshina/models` で、環境変数 `YOSHINA_MODEL_DIR` で変えられる
- yoshina は、起動のときに model を 1 回読み込み、すべての入力先で同じ model を使う。model の file を読み込めないときは、yoshina は、読みをそのまま表記にする
- 変換の本体は、model の重みを、file の中の形式のまま memory に持つ（8 bit の整数の行列と、16 bit の小数の表）。f32 に広げると、memory の使用量が約 2 倍になるためである。読み込むときは、tensor を 1 つずつ file から読む。file の全体を memory に持つと、起動のときの memory の使用量が、file の大きさだけ増えるためである

## 学習の data

yoshina は、学習（[conversion.md](conversion.md) の「学習」）と、予測の候補（[conversion.md](conversion.md) の「予測の候補」）に使うために、ユーザーが確定した読みと表記を、Mac の中の file に保存する。code は `crates/yoshina-core/src/store.rs` にある。

- file は、`<学習の data を置く dir>` に置く。`<学習の data を置く dir>` の既定は `~/.local/share/yoshina/learning` で、環境変数 `YOSHINA_LEARNING_DIR` で変えられる
- file は 3 種類ある。どの file も、変換の本体が、末尾に行を足していく

| file | 数 | 行を足すとき | 1 行の中身 |
|---|---|---|---|
| 確定の記録 | 1 日に 1 つ | 確定のたび | 日時、確定した表記をつないだ文字（[conversion.md](conversion.md) の「直前の文」）、文節ごとの読みと、model が作った表記と、変換で表示した表記と、確定した表記。予測の候補を選んだ確定は、打った読みと、候補の読みと表記 |
| 覚えた内容 | 1 つ | 学習で新しく覚えるたび | 日時と、覚えた出来事 |
| 予測の候補 | 1 つ | 確定のたび。覚える組ごとに 1 行 | 日時、回数、読み、表記 |

- 確定の記録には、ユーザーが確定の直後に消した文字の数も、1 行にして足す。確定の記録は、学習の方法を変えたときに、覚えた内容を作り直すためと、ユーザーが yoshina を使った結果を測る（[evaluation.md](evaluation.md) の「確定の記録で数えるもの」）ための file である
- yoshina は、起動のときに、覚えた内容の file と、予測の候補の file を読む。確定の記録は読まない。確定の記録は、1 年で数十万行になり、すべて読むと、起動の時間が、記録の量に比例して伸びるためである
- 変換の本体は、覚えた内容と、予測の候補に使う組を memory に持ち、key を処理するときは file を読まない。確定のときは、行を足すだけで、disk に書き終わるのを待たない。key を処理する時間が、記録の量で変わらないようにするためである
- yoshina は、起動のときに、1 年より前の日の、確定の記録の file を消し、1 年より前に覚えた内容を読まない。覚えた内容の file に、使わない行が増えたら、起動のときに書き直す
- 覚えた内容は、10 万行までである。超えた分は、yoshina が、起動のときに、古い順に消す。覚えた内容は、起動のときにすべて memory に読むので、memory の使用量と起動の時間が、行の数に比例する。10 万行で、memory が約 12 MB、読む時間が約 35 ms である
- 予測の候補に使う組は、5 万組までである。超えた分は、最後に確定した日時が古い順に消す。1 年のあいだ確定しなかった組も消す。組も、起動のときにすべて memory に読む。5 万組で、memory が約 5 MB、読む時間が約 35 ms である
- 予測の候補の file は、同じ組を確定するたびに行が増える。行の数が、組の数の 1.5 倍と 1,000 の合計を超えると、変換の本体が、1 つの組を 1 行にまとめて、file を書き直す。超えたかは、起動のときと、確定のときに確かめる。起動のときに読む行の数が、確定の回数に比例して増えないようにするためである
- file は、暗号化しない text で、本人だけが読み書きできる権限にする。yoshina は、file を Mac の外に送らない
- 読みにかなが 1 文字も無い確定（数字、記号、英字だけ）は、保存しない。password や番号を、file に残さないためである。保存しなかった確定の文字は、後の確定の行の、確定した表記をつないだ文字としても保存しない
- 入力先の app から読んだ文字は、保存しない。yoshina で打っていない文字（貼り付けた文字、ほかの人が書いた文、入力ソースが「ABC」の間に打った文字）が入るためである。model に渡した直前の文が、確定した表記をつないだ文字と違う確定には、確定の行の前に、model に渡した文字の数だけを書いた行を足す。確定の記録から変換を再現するときに、model に渡した文字が記録に無い確定を、見分けるためである
- `<学習の data を置く dir>` を消すと、yoshina は、覚えた内容と、予測の候補に使う組を、すべて忘れる。消す手順は [development.md](development.md) の「学習の data を消す」にある
- file には、人名のような、ほかの人に見せない語が入る。file と、file から作った data を、git に入れない

## build と test

- build と test は、macOS で直接実行する。container は使わない。macOS の IME の app を build するためと、変換の時間を、使う Mac で測るためである
- build には、Rust と、Xcode の Command Line Tools が要る
- model の計算の test は、`<model を置く dir>` の model の file を読む

## 入力ソース

- yoshina は、ひらがなの入力ソースを 1 つだけ持つ。英数は、macOS の「ABC」で入力する
- 入力メニューには、「yoshina」の名前で出る
- 入力ソースの切り替え（cmd+space など）は、macOS が処理する。切り替えの key は、yoshina に届かない
