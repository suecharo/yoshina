# yoshina

yoshina は、macOS で使う日本語入力の IME である。かな漢字変換に、小さい言語 model（zenz-v3.5-xsmall）を使う。key の操作は、Google 日本語入力のことえりの割り当てに合わせている。

変換の本体は Rust で書き、macOS の IME の app は Swift で書く。

## docs

- [docs/architecture.md](docs/architecture.md): 変換の本体と macOS の IME の app の役割の分け方、crate、model、build と test の制約、入力ソース
- [docs/input.md](docs/input.md): 入力中と変換中の key の動き、ローマ字、記号、数字と数字の隣の記号、文節、候補の一覧、入力中の予測の候補を選ぶ key
- [docs/conversion.md](docs/conversion.md): 読みを表記に変換する方法。model に渡すものと model が返すもの、数字と記号と英字、かなで打った数、打ち間違いの読み、長い読み、直前の文、文節
- [docs/candidates.md](docs/candidates.md): 変換中の候補の一覧の並び、一覧に入れない候補、日付の候補、英語の候補
- [docs/learning.md](docs/learning.md): 学習で表記を替える決まり、予測の候補になる読みと表記、学習の data を保存する file
- [docs/evaluation.md](docs/evaluation.md): 変換の精度を測る data と、一致の判定
- [docs/development.md](docs/development.md): build、test、Mac に入れる手順、入力先の動きを記録する手順、ローマ字の表と icon を直す手順、カタカナの語と英語のつづりの表を作り直す手順、学習の data を消す手順、学習と予測の候補の時間を測る手順、memory を測る手順、変換を試す手順、精度を測る手順

## 辞書から作った data

`crates/yoshina-core/data/english/` の 2 つの表は、公開の辞書から作った。表の使い方は [docs/candidates.md](docs/candidates.md) の「英語の候補」にある。

- `unidic.tsv`: UniDic 2.1.2 から作った。Copyright (c) 2011-2013, The UniDic Consortium. 修正 BSD license で使う。license の文面は `crates/yoshina-core/data/english/LICENSE-unidic` にある
- `jmdict.tsv`: JMdict から作った。JMdict は、Electronic Dictionary Research and Development Group（<https://www.edrdg.org/>）の data で、license は Creative Commons Attribution-ShareAlike 4.0（<https://www.edrdg.org/edrdg/licence.html>）である。`jmdict.tsv` と、`unidic.tsv` の中の JMdict を使って決めた所の license も、CC BY-SA 4.0 である
