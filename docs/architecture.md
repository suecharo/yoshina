# 構成

yoshina は、変換の本体と、macOS の IME の app の 2 つでできている。

## 役割の分け方

| 部分 | 言語 | 役割 |
|---|---|---|
| 変換の本体 | Rust | ローマ字からかなへの変換、入力中と変換中の状態、model の呼び出し、候補、文節、評価 |
| macOS の IME の app | Swift | InputMethodKit で key を受け取る。変換の本体の関数を呼ぶ。変換中の文字と候補の一覧を表示する。確定した表記を入力先に渡す |

- macOS の IME の app は、入力の状態を持たない。key を変換の本体に渡し、表示する内容を受け取る。変換の本体を、OS に依らない形に保つためである
- 変換の本体は、macOS の API を呼ばない

## 変換の本体の crate

| crate | 役割 |
|---|---|
| `yoshina-core` | model を動かす部分が満たす形（`Model`）と、かなの変換 |
| `yoshina-zenz` | zenz-v3.5-xsmall を動かす部分。GGUF の読み込み、tokenizer、model の計算、prompt |
| `yoshina-cli` | terminal から変換を試す道具と、変換の精度を測る道具 |

`yoshina-core` は、`yoshina-zenz` に依存しない。model を差し替えるときに、model を動かす部分の crate だけを足すためである。

## model

- model は、zenz-v3.5-xsmall の GGUF である。変換の本体が、GGUF の読み込み、tokenizer、model の計算を自分で行う。llama.cpp などの推論の library を使わない。zenz-v3.5-xsmall の構造（zenz-hc4）の計算が、本家の llama.cpp に無いためである
- model の計算は CPU で行う。zenz-v3.5-xsmall は model が小さく、Metal で計算すると CPU より遅い
- model の file は、repo に入れない。`<model を置く dir>` に置く。`<model を置く dir>` の既定は `~/.local/share/yoshina/models` で、環境変数 `YOSHINA_MODEL_DIR` で変えられる

## build と test

- build と test は、macOS で直接実行する。container は使わない。macOS の IME の app を build するためと、変換の時間を、使う Mac で測るためである
- build には、Rust と、Xcode の Command Line Tools が要る
- model の計算の test は、`<model を置く dir>` の model の file を読む

## 入力ソース

- yoshina は、ひらがなの入力ソースを 1 つだけ持つ。英数は、macOS の「ABC」で入力する
- 入力ソースの切り替え（cmd+space など）は、macOS が処理する。切り替えの key は、yoshina に届かない
