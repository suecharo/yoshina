# 構成

yoshina は、変換の本体と、macOS の IME の app の 2 つでできている。

## 役割の分け方

| 部分 | 言語 | 役割 |
|---|---|---|
| 変換の本体 | Rust | ローマ字からかなへの変換、入力中と変換中の状態、model の呼び出し、候補、文節、評価 |
| macOS の IME の app | Swift | InputMethodKit で key を受け取る。変換の本体の関数を呼ぶ。変換中の文字と候補の一覧を表示する。確定した表記を入力先に渡す |

- macOS の IME の app は、入力の状態を持たない。key を変換の本体に渡し、表示する内容を受け取る。変換の本体を、OS に依らない形に保つためである
- 変換の本体は、macOS の API を呼ばない

## model と llama.cpp

- model は、zenz-v3.5-xsmall の GGUF である。変換の本体が、llama.cpp の library を通して model を動かす
- llama.cpp は、azooKey の fork 版（`github.com/azooKey/llama.cpp` の `feat/zenz-hc4-gguf` branch）を使う。本家の llama.cpp は、zenz-v3.5-xsmall を読み込めない
- model の計算は CPU で行う。zenz-v3.5-xsmall は model が小さく、Metal で計算すると CPU より遅い
- model の file は、repo に入れない。`<model を置く dir>` に置く

## build と test

build と test は、macOS で直接実行する。container は使わない。test が、macOS 用に build した llama.cpp と model を使うためである。

## 入力ソース

- yoshina は、ひらがなの入力ソースを 1 つだけ持つ。英数は、macOS の「ABC」で入力する
- 入力ソースの切り替え（cmd+space など）は、macOS が処理する。切り替えの key は、yoshina に届かない
