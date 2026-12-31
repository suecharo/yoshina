# 構成

yoshina は、変換の本体と、macOS の IME の app の 2 つでできている。

## 役割の分け方

| 部分 | 言語 | 役割 |
|---|---|---|
| 変換の本体 | Rust | key の動き、ローマ字からかなへの変換、入力の状態、model の呼び出し、候補、文節、学習、予測の候補、評価 |
| macOS の IME の app | Swift | InputMethodKit で key を受け取る。変換の本体の関数を呼ぶ。下線付きの文字と候補の一覧を表示する。確定した表記を入力先に渡す |

- macOS の IME の app は、入力の状態を持たず、key の動きも決めない。macOS から受け取った key の値（key code、文字、修飾 key）を、そのまま変換の本体に渡す。変換の本体は、表示する文字、選ばれている文節の範囲、候補の一覧（表記と説明）、選ばれている候補の位置、確定する文字、key を入力先の app に渡すかどうかを返す。入力中の予測の候補も、候補の一覧として返す。そのときは、どの候補も選ばれていない。変換の本体を OS に依らない形に保つためと、key の動きを変換の本体の test で確かめるためである
- macOS は、入力先ごとに、macOS の IME の app の入力先の object を作り、入力ソースが切り替わるたびに作り直す。macOS の IME の app は、入力先の object ごとに、変換の本体の入力の状態を 1 つ作る
- model、直前の文、学習で覚えた内容、予測の候補に使う組は、process に 1 つ、起動のときに作り、key と一緒に変換の本体に渡す。入力の状態の中に持つと、入力ソースを切り替えたときに消えるためである
- macOS の IME の app は、前面の app が変わったことを覚えておき、次の key を渡す前に、変換の本体に伝える。入力ソースが切り替わっている間は、key が yoshina に届かないためである
- macOS は、app を移ると、次の入力先を有効にした後に、前の入力先を無効にすることがある。macOS の IME の app は、有効な入力先を覚えておき、遅れて来た前の入力先の確定では、候補の window を変えず、直前の文に足さない関数を呼ぶ
- 入力を始める key のとき、macOS の IME の app は、入力先の app に cursor の左の文字を聞いて、入力先の app の bundle ID と一緒に、変換の本体に渡す。入力を始める key かどうかと、返った文字を直前の文に使うかは、変換の本体が決める（[conversion.md](conversion.md) の「直前の文」）
- 入力先の app への呼び出しは、返事が来るまで yoshina を止める。macOS の IME の app は、cursor の位置か左の文字を聞く呼び出しが 0.5 秒を超えた app には、yoshina を起動し直すまで聞かない。Word、Excel、PowerPoint には、cursor の位置を聞くと止まる恐れがあるので、聞かない。候補の window を出す位置を聞く呼び出しが 0.5 秒を超えた入力先には、一覧を出すときだけ聞く
- 候補の window は、選ばれている文節の先頭の文字の下に出す。入力先の app がその文字の位置を返さないときは、下線付きの文字の先頭の下に、どの文字の位置も返さないときは、mouse の位置に出す
- 入力先の app が確定を求めても、入力先が、下線付きの文字があるのに、文書が空で選択の範囲も無いと答えるときは、確定しないで入力を続ける。「メモ」は、長い文書で、この状態のときに確定を求めることがあり、渡した文字を受け取らないので、確定した文字が消えるためである
- macOS の IME の app は、SIGTERM を受け取ると、変換の本体に、最後の確定を学習の data の file に書かせてから終わる。SIGTERM の既定の動きでは、最後の確定が予測の候補の file に残らないためである
- 変換の本体は、key を処理する関数の中で、変換を終えてから結果を返す。別の thread を使わない
- 変換の本体は、macOS の API を呼ばない。日付の候補に使う今日の日付は、macOS の IME の app が、key と一緒に変換の本体に渡す
- yoshina が読みと表記を書く file は、学習の data（[learning.md](learning.md) の「学習の data」）だけである。打った key、読み、表記、入力先の app が返した文字を、log と、調査用の記録（[development.md](development.md) の「入力先の動きを記録する」）に書かない。読みと表記と、入力先の文字には、人名のような、ほかの人に見せない語が入るためである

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

## build と test

- build と test は、macOS で直接実行する。container は使わない。macOS の IME の app を build するためと、変換の時間を、使う Mac で測るためである
- build には、Rust と、Xcode の Command Line Tools が要る
- model の計算の test は、`<model を置く dir>` の model の file を読む

## 入力ソース

- yoshina は、ひらがなの入力ソースを 1 つだけ持つ。英数は、macOS の「ABC」で入力する
- 入力メニューには、「yoshina」の名前で出る
- 入力ソースの切り替え（cmd+space など）は、macOS が処理する。切り替えの key は、yoshina に届かない
