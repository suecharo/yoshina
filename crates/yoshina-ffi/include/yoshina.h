// macOS の IME の app が呼ぶ、変換の本体の関数。

#ifndef YOSHINA_H
#define YOSHINA_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// 読み込んだ model。
typedef struct YoshinaModel YoshinaModel;

// 直前の文と、学習で覚えた内容と、予測の候補に使う組。process に 1 つ作る。
// 直前の文は、yoshina が確定した表記をつないだ文字と、入力先の app から読んだ cursor の左の文字から作る。
// macOS は、入力ソースが切り替わるたびに、入力先の入力の状態を作り直させる。
// 直前の文と、学習で覚えた内容は、入力の状態を作り直しても残るように、入力の状態の外に持つ。
typedef struct YoshinaContext YoshinaContext;

// 入力先 1 つぶんの入力の状態。
typedef struct YoshinaSession YoshinaSession;

// key を 1 つ処理した結果。
// 文字は UTF-8 で、同じ YoshinaSession の関数を次に呼ぶまで読める。呼ぶ側は解放しない。
typedef struct {
    // yoshina が key を処理したか。処理しなかった key は、入力先の app に渡す。
    bool handled;
    // 下線付きで表示する文字を、入力先に設定し直すか。
    bool update_preedit;
    // 確定する文字。確定しないときは空である。
    const char *commit;
    // 下線付きで表示する文字。入力中は読みで、変換中は表記で、予測の候補を選んでいる間は、選ばれている候補の表記である。
    const char *preedit;
    // preedit の中の cursor の位置。UTF-16 の単位で数える。変換中は、選ばれている文節の右端である。
    uint32_t cursor;
    // preedit の中の、選ばれている文節の先頭の位置と長さ。UTF-16 の単位で数える。
    // 選ばれている文節が無いときは、長さが 0 である。
    uint32_t selected_start;
    uint32_t selected_length;
    // 候補の一覧。変換中の文節の候補か、入力中の予測の候補である。
    // 候補を改行で区切る。説明がある候補は、表記と説明を tab で区切る。一覧を表示しないときは空である。
    const char *candidates;
    // candidates の中の、選ばれている候補の位置。先頭が 0 である。
    // 選ばれている候補が無いときは -1 である。入力中の予測の候補は、どれも選ばれていない。
    int32_t candidate;
} YoshinaResponse;

// 西暦の日付。
typedef struct {
    int32_t year;
    uint32_t month;
    uint32_t day;
} YoshinaDate;

// model を、model を置く dir から読み込む。yoshina_model_free で消す。
// 読み込めないときは、NULL を返して、理由を error に書く。error には、error_size byte まで書く。
YoshinaModel *yoshina_model_load(char *error, size_t error_size);

void yoshina_model_free(YoshinaModel *model);

// 直前の文が空で、学習の data を置く dir の file から、覚えた内容を読んだ状態を作る。
YoshinaContext *yoshina_context_new(void);

// file は消さない。
void yoshina_context_free(YoshinaContext *context);

// 直前の文のうち、確定した表記をつないだ文字を空にする。前面の app が変わった後に、次の key を渡す前に呼ぶ。
void yoshina_context_clear(YoshinaContext *context);

// 最後の確定を、学習の data の file に書き終える。process が終わる前に呼ぶ。
void yoshina_context_settle(YoshinaContext *context);

// 入力先の app から読んだ、cursor の左の文字を渡す。入力を始める key を yoshina_session_handle_key に渡す前に呼ぶ。
// app は、入力先の app の bundle ID である。left は、入力先の app が返した文字（UTF-8）である。
// 入力先の app に聞かなかったときと、入力先の app が返さなかったときは、left に NULL を渡す。
// 渡した文字を、直前の文に使うかを返す。使わないときは、確定した表記をつないだ文字が、直前の文になる。
bool yoshina_context_set_left_text(YoshinaContext *context, const char *app, const char *left);

YoshinaSession *yoshina_session_new(void);

void yoshina_session_free(YoshinaSession *session);

// key が、入力を始める key かを返す。入力中の文字が無いときの、読みになる文字の key である。
// 真のときは、yoshina_session_handle_key を呼ぶ前に、入力先の app に cursor の左の文字を聞いて、
// yoshina_context_set_left_text を呼ぶ。key_code、text、modifiers は、yoshina_session_handle_key と同じである。
bool yoshina_session_starts_input(
    const YoshinaSession *session, uint16_t key_code, const char *text, uint32_t modifiers);

// key を 1 つ処理する。変換するときと、候補を作るときに、model を使う。
// model が NULL のときは、読みをそのまま表記にする。同じ model を、2 つの thread から同時に渡さない。
// context は、直前の文と、学習で覚えた内容である。変換に使い、確定した文字を覚える。
// NULL のときは、直前の文も、覚えた内容も無いものとして変換する。
// 同じ context を、2 つの thread から同時に渡さない。
// key_code は NSEvent の keyCode、text は NSEvent の characters（UTF-8）、
// modifiers は NSEvent の modifierFlags の値である。
// today は今日の日付で、日付の候補に使う。暦に無い日付のときは、日付の候補を作らない。
YoshinaResponse yoshina_session_handle_key(
    YoshinaSession *session, YoshinaModel *model, YoshinaContext *context, uint16_t key_code,
    const char *text, uint32_t modifiers, YoshinaDate today);

// 表示されている文字を確定して、確定した文字を context の後ろに足す。
// 入力先が変わるとき、入力ソースが切り替わるとき、入力先の app が確定を求めるときに呼ぶ。
// 学習が、ユーザーが新しく選んだ表記の確率を、model で計算する。
YoshinaResponse yoshina_session_commit(YoshinaSession *session, YoshinaModel *model, YoshinaContext *context);

// 表示されている文字を確定する。次の入力先が有効になった後に、前の入力先の確定が遅れて来たときに呼ぶ。
// 確定した文字を、context の直前の文に足さない。学習には渡す。
YoshinaResponse yoshina_session_commit_late(
    YoshinaSession *session, YoshinaModel *model, YoshinaContext *context);

#endif
