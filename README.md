# yoshina

<img src="macos/icon/icon.png" alt="yoshina の icon" width="96">

yoshina は、macOS で使う日本語入力の IME である。かな漢字変換に、小さい言語 model（zenz-v3.5-xsmall）を使う。変換の本体は Rust、macOS の IME の app は Swift で書いてある。

- key の操作は、Google 日本語入力のことえりの割り当てに合わせている
- 直前の文に合わせて変換する（「きのう」は「昨日」になり、「新しい画面に追加する」の後では「機能」になる）
- 候補から選び直した表記を覚えて、次の変換から使う。前に確定した読みと表記は、入力中に予測の候補として出る
- 変換は、すべて Mac の中で行う。打った文字を、Mac の外に送らない。確定した読みと表記は、学習のために、Mac の中の file に暗号化せずに保存する（[docs/learning.md](docs/learning.md) の「学習の data」）

Apple Silicon の Mac で、source から build して使う。手順は [docs/install.md](docs/install.md) にある。

## docs

使う人に向けた文書:

- [docs/install.md](docs/install.md): Mac に入れる手順、更新する手順、学習の data を消す手順、Mac から消す手順
- [docs/input.md](docs/input.md): 入力中と変換中の key の動き、ローマ字、記号、数字、文節、候補の一覧、予測の候補を選ぶ key

変換の決まり:

- [docs/conversion.md](docs/conversion.md): 読みを表記に変換する方法。model に渡すもの、数字と記号と英字、打ち間違いの読み、直前の文、文節
- [docs/candidates.md](docs/candidates.md): 変換中の候補の一覧の並び、一覧に入れない候補、日付の候補、英語の候補
- [docs/learning.md](docs/learning.md): 学習で表記を替える決まり、予測の候補になる読みと表記、学習の data を保存する file

開発する人に向けた文書:

- [docs/architecture.md](docs/architecture.md): 変換の本体と macOS の IME の app の役割の分け方、crate、model、build と test の制約
- [docs/development.md](docs/development.md): test の手順、表と icon を作り直す手順、動きを記録する手順、時間と memory と精度を測る手順
- [docs/evaluation.md](docs/evaluation.md): 変換の精度を測る data と、一致の判定

## License

yoshina の code と文書は、[Apache License 2.0](LICENSE) で使える。次の data と model の license は、Apache License 2.0 ではない。

`crates/yoshina-core/data/english/` の 2 つの表は、公開の辞書から作った。

- `unidic.tsv`: UniDic 2.1.2 から作った。Copyright (c) 2011-2013, The UniDic Consortium. 修正 BSD license で使う。license の文面は [LICENSE-unidic](crates/yoshina-core/data/english/LICENSE-unidic) にある
- `jmdict.tsv`: JMdict から作った。JMdict は、Electronic Dictionary Research and Development Group（<https://www.edrdg.org/>）の data で、license は Creative Commons Attribution-ShareAlike 4.0（<https://www.edrdg.org/edrdg/licence.html>）である。`jmdict.tsv` と、`unidic.tsv` の中の JMdict を使って決めた所の license も、CC BY-SA 4.0 である

変換に使う model（[zenz-v3.5-xsmall](https://huggingface.co/Miwa-Keita/zenz-v3.5-xsmall-gguf)、Miwa-Keita）の license は、CC BY-SA 4.0 である。model の file は、この repo に入っていない。
