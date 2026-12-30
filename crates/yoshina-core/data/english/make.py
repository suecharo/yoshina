"""カタカナの語と英語のつづりの表（unidic.tsv、jmdict.tsv）を作る。

使い方:
    uv run --no-project --with unidic-lite==1.0.8 python make.py <jmdict-simplified の jmdict-eng の JSON>

この dir に、2 つの file を書く。どちらも、カタカナの語と、英語のつづりを tab で区切った行である。
同じ語の行は、先に使うつづりを先に並べる。`#` で始まる行は、説明である。
つづりが空の行は、英語のつづりが無い語である。短い語に分けて、別の語のつづりにしないために書く。

- unidic.tsv: UniDic の外来語の表記と、語彙素にある元のつづり（「コミット-commit」）。cost が小さいつづりを先に並べる。
  JMdict が、英語のほかの言語から来た語としている語は、つづりを空にする（「パン」の「pao」、「アルバイト」の「Arbeit」）
- jmdict.tsv: JMdict のカタカナの見出しのうち、UniDic に無く、UniDic の語をつないだつづりと語義が一致する語（「パスワード」の「password」）

JMdict の語義は、意味である（「コミット」の「commitment」）。つづりとして使えるのは、UniDic のつづりで確かめられる語だけである。
"""
import csv
import itertools
import json
import os
import re
import struct
import sys
import unicodedata

import unidic_lite

HERE = os.path.dirname(os.path.abspath(__file__))
KATAKANA = re.compile(r'^[ァ-ヺー]+$')
SPELLING = re.compile(r"^[A-Za-z][A-Za-z0-9 .'&+/-]*$")
# 語を分けるときの、語の数の上限。
MAX_PARTS = 4

UNIDIC_HEADER = """\
# UniDic 2.1.2（unidic-lite 1.0.8）の外来語の表記と、語彙素にある元のつづり。make.py が作る。
# JMdict が、英語のほかの言語から来た語としている語は、つづりが空である。
# Copyright (c) 2011-2013, The UniDic Consortium. All rights reserved.
# 修正 BSD license で使う。license の文面は LICENSE-unidic にある。
"""
JMDICT_HEADER = """\
# JMdict（jmdict-simplified {version}、{date}）のカタカナの見出しのうち、UniDic の語をつないだつづりと語義が一致する語。make.py が作る。
# JMdict は Electronic Dictionary Research and Development Group の data で、license は CC BY-SA 4.0 である。
# この file の license も CC BY-SA 4.0 である。
"""


def unidic_pairs():
    """UniDic の外来語の、カタカナの表記と元のつづりの組を、表記ごとに、cost が小さい順に並べて返す。

    sys.dic は、header、double array、token の並び、素性の文字列の順に並んでいる。
    token は 16 byte で、語の cost と、素性の文字列の位置を持つ。素性の文字列は、NUL で終わる UTF-8 の文字列である。
    """
    with open(os.path.join(unidic_lite.DICDIR, 'sys.dic'), 'rb') as f:
        data = f.read()
    magic, _, _, _, _, _, dsize, tsize, fsize, _ = struct.unpack('<10I', data[:40])
    tokens = 72 + dsize
    features = tokens + tsize
    if magic ^ 0xef718f77 != len(data) or features + fsize != len(data):
        raise SystemExit('sys.dic の形が違う')
    costs = {}
    parsed = {}
    for at in range(tokens, features, 16):
        _, _, _, cost, feature, _ = struct.unpack('<HHHhII', data[at:at + 16])
        if feature not in parsed:
            start = features + feature
            fields = next(csv.reader([data[start:data.index(b'\x00', start)].decode('utf-8')]))
            pair = None
            if len(fields) >= 13:
                lemma, orth, goshu = fields[7], fields[8], fields[12]
                # 1 文字の語は、文字の名前である（「ア」の「a」）。
                if goshu == '外' and '-' in lemma and KATAKANA.match(orth) and len(orth) >= 2:
                    spelling = lemma.split('-', 1)[1].strip()
                    if SPELLING.match(spelling):
                        pair = (orth, spelling)
            parsed[feature] = pair
        pair = parsed[feature]
        if pair is not None:
            costs[pair] = min(cost, costs.get(pair, cost))
    table = {}
    for (orth, spelling), _ in sorted(costs.items(), key=lambda item: (item[0][0], item[1], item[0][1])):
        table.setdefault(orth, []).append(spelling)
    return table


def jmdict_glosses(path):
    """JMdict から、次の 4 つと、版と日付を返す。

    - 漢字の見出しが無い語の、カタカナの見出しと、英字だけの語義
    - 英語のほかの言語から来た語の、カタカナの見出しと、語源のつづり。語源の言語が書いてあり、英語が無い語である
    - 英語から来た語もある見出し（「レビュー」の「revue」と「review」）。英語のほかの言語から来た語が
      よく使う語で、英語から来た語がよく使う語でないときは、入れない（「アルバイト」の「Arbeit」と「albite」）
    - 語義の中の、英語の語
    """
    with open(path, encoding='utf-8') as f:
        data = json.load(f)
    table = {}
    foreign = {}
    # 見出しごとの、よく使う語か。英語のほかの言語から来た語と、ほかの語に分けて持つ。
    common_foreign = {}
    common_other = {}
    vocabulary = set()
    for word in data['words']:
        katakana = [kana for kana in word['kana'] if KATAKANA.match(kana['text'])]
        sources = [source for sense in word['sense'] for source in sense.get('languageSource', [])]
        is_foreign = bool(sources) and all(source.get('lang') != 'eng' for source in sources)
        for kana in katakana:
            text, common = kana['text'], bool(kana.get('common'))
            if is_foreign:
                foreign.setdefault(text, set()).update(letters(source.get('text') or '') for source in sources)
                common_foreign[text] = common_foreign.get(text, False) or common
            else:
                common_other[text] = common_other.get(text, False) or common
    shared = {text for text in common_other
              if not (common_foreign.get(text, False) and not common_other[text])}
    for word in data['words']:
        for sense in word['sense']:
            for gloss in sense['gloss']:
                if gloss.get('lang') == 'eng':
                    vocabulary.update(re.findall(r"[A-Za-z][A-Za-z']*", gloss['text']))
        if word.get('kanji'):
            continue
        glosses = [g['text'].strip() for sense in word['sense'] for g in sense['gloss'] if g.get('lang') == 'eng']
        glosses = [gloss for gloss in glosses if SPELLING.match(gloss)]
        for kana in word['kana']:
            if glosses and KATAKANA.match(kana['text']):
                table.setdefault(kana['text'], []).extend(glosses)
    return table, foreign, shared, vocabulary, data.get('version', ''), data.get('dictDate', '')


def letters(text):
    """つづりを比べるために、アクセントの記号を取り、小文字にして、英字だけを残す（「pão」が「pao」）。"""
    plain = unicodedata.normalize('NFKD', text)
    return ''.join(c for c in plain.lower() if 'a' <= c <= 'z')


def english_only(unidic, foreign, shared, vocabulary):
    """UniDic の表から、英語のほかの言語から来た語のつづりを除く。つづりが残らない語は、空の並びにする。

    同じ表記に、英語から来た語もあるときは、語源のつづりと同じつづりだけを除く。

    UniDic は、英語の普通の語を、大文字で始めて書いていることがある（「Velocity」）。
    小文字の形が JMdict の語義にあるつづりは、小文字にする。名前（「Linux」）は、小文字の形が無いので、変わらない。
    """
    table = {}
    for orth, spellings in unidic.items():
        if orth in foreign and orth not in shared:
            table[orth] = []
            continue
        fixed = []
        for spelling in spellings:
            if letters(spelling) in foreign.get(orth, ()):
                continue
            words = re.findall(r"[A-Za-z][A-Za-z']*", spelling)
            if spelling != spelling.lower() and all(word.lower() in vocabulary for word in words):
                spelling = spelling.lower()
            if spelling not in fixed:
                fixed.append(spelling)
        table[orth] = fixed
    return table


def splits(word, table):
    """`word` を表の語に分ける分け方を、すべて返す。"""
    found = []

    def walk(start, parts):
        if start == len(word):
            found.append(parts)
            return
        if len(parts) == MAX_PARTS:
            return
        for end in range(start + 1, len(word) + 1):
            if word[start:end] in table:
                walk(end, parts + [word[start:end]])

    walk(0, [])
    return found


def squash(text):
    return re.sub(r"[ \-']", '', text).lower()


def compounds(unidic, jmdict, known):
    """JMdict の語のうち、UniDic に無く、UniDic の語をつないだつづりと語義が一致する語と、その語義を返す。

    `known` は、UniDic の外来語の表記である。英語のほかの言語から来た語として除いた語も入っている。
    除いた語を、短い語をつないだ語として拾わないためである（「アルバイト」の「albite」）。
    """
    table = {}
    for word in sorted(set(jmdict) - known):
        for parts in splits(word, unidic):
            if len(parts) < 2:
                continue
            if not all(unidic[p] for p in parts):
                continue
            joined = {''.join(combo).lower() for combo in itertools.product(*(unidic[p] for p in parts))}
            matches = [gloss for gloss in jmdict[word] if squash(gloss) in joined]
            if matches:
                # 空白もハイフンも無いつづりを先に選ぶ（「key word」より「keyword」）。
                table[word] = min(matches, key=lambda gloss: (' ' in gloss, '-' in gloss))
                break
    return table


def main():
    if len(sys.argv) != 2:
        raise SystemExit(__doc__)
    jmdict, foreign, shared, vocabulary, version, date = jmdict_glosses(sys.argv[1])
    every = unidic_pairs()
    unidic = english_only(every, foreign, shared, vocabulary)
    joined = compounds(unidic, jmdict, set(every))
    with open(os.path.join(HERE, 'unidic.tsv'), 'w', encoding='utf-8') as out:
        out.write(UNIDIC_HEADER)
        for orth in sorted(unidic):
            for spelling in unidic[orth] or ['']:
                out.write(f'{orth}\t{spelling}\n')
    with open(os.path.join(HERE, 'jmdict.tsv'), 'w', encoding='utf-8') as out:
        out.write(JMDICT_HEADER.format(version=version, date=date))
        for orth in sorted(joined):
            out.write(f'{orth}\t{joined[orth]}\n')
    print(f'unidic.tsv: {sum(len(v) or 1 for v in unidic.values())} 行')
    print(f'jmdict.tsv: {len(joined)} 行')


if __name__ == '__main__':
    main()
