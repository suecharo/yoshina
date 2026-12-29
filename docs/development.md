# 開発の手順

変換の本体を build して、test と測定を実行する手順を書く。構成と制約は [architecture.md](architecture.md) にある。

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

model の file が無いと、`cargo test` は失敗する。

## 変換を試す

```bash
target/release/yoshina convert きょうとではたらく
target/release/yoshina convert --context 新しい画面に追加する きのう
```

## 変換の精度を測る

AJIMEE-Bench の repo を取ってきて、`evaluation_items.json` を渡す。一致の判定は [evaluation.md](evaluation.md) にある。

```bash
target/release/yoshina eval ajimee <AJIMEE-Bench の dir>/JWTD_v2/v1/evaluation_items.json
```
