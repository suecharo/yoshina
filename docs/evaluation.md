# 評価

変換の精度を測るのに使う data と、一致の判定を書く。

## data

| data | 中身 |
|---|---|
| AJIMEE-Bench | Wikipedia の文の 200 件。100 件に直前の文がある |
| anthy の corpus | 短い文の約 11,000 件。直前の文は無い |
| 履歴から作る評価セット | ユーザーの Google 日本語入力の学習履歴にある、読みと表記の組 |

- 3 つの data は、どれも yoshina の repo に入れない
- 履歴から作る評価セットは、測るたびに、学習履歴の file から memory の中で作る。disk に書かない。学習履歴には、人名や取引先の語が入っているためである
- AJIMEE-Bench（`github.com/azooKey/AJIMEE-Bench`）と anthy の corpus（`github.com/fujiwarat/anthy-unicode` の `calctrans/`）は、公開されている repo から取ってきて使う。AJIMEE-Bench のライセンスは CC BY-SA 3.0 である

## 1 件の形と判定

- 1 件は、直前の文（無いこともある）、読み、正解の表記（1 つ以上）でできている
- 変換で表示する表記が、正解の表記のどれかと完全に一致したら、一致と数える。全角と半角の違いも、漢数字と数字の違いも、不一致と数える。ユーザーが、数の表記を、打つ key で選ぶためである
- 候補の一覧を測るときは、正解の表記が、一覧の何番目までにあるかを数える
