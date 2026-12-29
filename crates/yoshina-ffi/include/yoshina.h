// macOS の IME の app が呼ぶ、変換の本体の関数。

#ifndef YOSHINA_H
#define YOSHINA_H

#include <stdbool.h>
#include <stdint.h>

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
    // 下線付きで表示する文字。
    const char *preedit;
    // preedit の中の cursor の位置。UTF-16 の単位で数える。
    uint32_t cursor;
} YoshinaResponse;

YoshinaSession *yoshina_session_new(void);

void yoshina_session_free(YoshinaSession *session);

// key を 1 つ処理する。
// key_code は NSEvent の keyCode、text は NSEvent の characters（UTF-8）、
// modifiers は NSEvent の modifierFlags の値である。
YoshinaResponse yoshina_session_handle_key(
    YoshinaSession *session, uint16_t key_code, const char *text, uint32_t modifiers);

// 入力中の読みを確定する。入力先が変わるときと、入力ソースが切り替わるときに呼ぶ。
YoshinaResponse yoshina_session_commit(YoshinaSession *session);

#endif
