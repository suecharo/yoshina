//! macOS の IME の app が呼ぶ C の関数。宣言は `include/yoshina.h` にある。

mod keymap;

use std::ffi::{CStr, CString, c_char};

use yoshina_core::session::{Response, Session};

pub use keymap::key_event;

/// 入力先 1 つぶんの入力の状態と、最後に返した文字。
pub struct YoshinaSession {
    session: Session,
    commit: CString,
    preedit: CString,
    /// 入力先に設定してある、下線付きの文字と cursor の位置。
    shown: (String, usize),
}

/// key を 1 つ処理した結果。`commit` と `preedit` は、同じ `YoshinaSession` の関数を次に呼ぶまで読める。
#[repr(C)]
pub struct YoshinaResponse {
    pub handled: bool,
    pub update_preedit: bool,
    pub commit: *const c_char,
    pub preedit: *const c_char,
    /// `preedit` の中の cursor の位置。UTF-16 の単位で数える。
    pub cursor: u32,
}

/// 先頭から `chars` 文字ぶんの長さを、UTF-16 の単位で返す。
fn utf16_offset(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

impl YoshinaSession {
    fn new() -> Self {
        YoshinaSession {
            session: Session::new(),
            commit: CString::default(),
            preedit: CString::default(),
            shown: (String::new(), 0),
        }
    }

    fn respond(&mut self, response: Response) -> YoshinaResponse {
        let changed =
            (response.preedit.as_str(), response.cursor) != (self.shown.0.as_str(), self.shown.1);
        // 確定する文字を入力先に渡すと、入力先は下線付きの文字を消す。空に設定し直す必要は無い。
        let cleared_by_commit = response.preedit.is_empty() && !response.commit.is_empty();
        let update_preedit = response.handled && changed && !cleared_by_commit;
        let cursor = utf16_offset(&response.preedit, response.cursor);
        if response.handled {
            self.shown = (response.preedit.clone(), response.cursor);
        }
        // 読みと確定する文字は、NUL を含まない。
        self.commit = CString::new(response.commit).unwrap_or_default();
        self.preedit = CString::new(response.preedit).unwrap_or_default();
        YoshinaResponse {
            handled: response.handled,
            update_preedit,
            commit: self.commit.as_ptr(),
            preedit: self.preedit.as_ptr(),
            cursor: u32::try_from(cursor).unwrap_or(u32::MAX),
        }
    }
}

/// `session` が NULL のときに返す、何もしなかった結果。
fn empty_response() -> YoshinaResponse {
    YoshinaResponse {
        handled: false,
        update_preedit: false,
        commit: c"".as_ptr(),
        preedit: c"".as_ptr(),
        cursor: 0,
    }
}

/// 入力の状態を作る。`yoshina_session_free` で消す。
#[unsafe(no_mangle)]
pub extern "C" fn yoshina_session_new() -> *mut YoshinaSession {
    Box::into_raw(Box::new(YoshinaSession::new()))
}

/// 入力の状態を消す。
///
/// # Safety
///
/// `session` は、NULL か、`yoshina_session_new` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_session_free(session: *mut YoshinaSession) {
    if !session.is_null() {
        drop(unsafe { Box::from_raw(session) });
    }
}

/// key を 1 つ処理する。
///
/// # Safety
///
/// `session` は、NULL か、`yoshina_session_new` が返して、まだ消していない値である。
/// `text` は、NULL か、NUL で終わる文字列である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_session_handle_key(
    session: *mut YoshinaSession,
    key_code: u16,
    text: *const c_char,
    modifiers: u32,
) -> YoshinaResponse {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return empty_response();
    };
    let text = if text.is_null() {
        ""
    } else {
        unsafe { CStr::from_ptr(text) }.to_str().unwrap_or("")
    };
    let response = session
        .session
        .handle_key(key_event(key_code, text, modifiers));
    session.respond(response)
}

/// 入力中の読みを確定する。
///
/// # Safety
///
/// `session` は、NULL か、`yoshina_session_new` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_session_commit(session: *mut YoshinaSession) -> YoshinaResponse {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return empty_response();
    };
    let response = session.session.commit();
    session.respond(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const KEY_RETURN: u16 = 0x24;
    const KEY_SPACE: u16 = 0x31;
    const KEY_DELETE: u16 = 0x33;
    const KEY_ESCAPE: u16 = 0x35;
    const KEY_LEFT_ARROW: u16 = 0x7B;
    /// 文字を入れる key の keyCode。値は、文字の key なら何でもよい。
    const KEY_LETTER: u16 = 0x00;
    const FLAG_COMMAND: u32 = 1 << 20;

    /// C の関数を呼ぶ test 用の包み。
    struct Handle(*mut YoshinaSession);

    /// 返された値を、Rust の値に写したもの。
    #[derive(Debug, PartialEq, Eq)]
    struct Seen {
        handled: bool,
        update_preedit: bool,
        commit: String,
        preedit: String,
        cursor: u32,
    }

    fn seen(response: YoshinaResponse) -> Seen {
        let read = |pointer: *const c_char| {
            assert!(!pointer.is_null());
            unsafe { CStr::from_ptr(pointer) }
                .to_str()
                .unwrap()
                .to_string()
        };
        Seen {
            handled: response.handled,
            update_preedit: response.update_preedit,
            commit: read(response.commit),
            preedit: read(response.preedit),
            cursor: response.cursor,
        }
    }

    impl Handle {
        fn new() -> Self {
            Handle(yoshina_session_new())
        }

        fn key(&self, key_code: u16, text: &str, modifiers: u32) -> Seen {
            let text = CString::new(text).unwrap();
            seen(unsafe { yoshina_session_handle_key(self.0, key_code, text.as_ptr(), modifiers) })
        }

        fn type_keys(&self, keys: &str) -> Seen {
            let mut last = None;
            for c in keys.chars() {
                last = Some(self.key(KEY_LETTER, &c.to_string(), 0));
            }
            last.expect("keys が空である")
        }

        fn commit(&self) -> Seen {
            seen(unsafe { yoshina_session_commit(self.0) })
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { yoshina_session_free(self.0) };
        }
    }

    fn passed() -> Seen {
        Seen {
            handled: false,
            update_preedit: false,
            commit: String::new(),
            preedit: String::new(),
            cursor: 0,
        }
    }

    fn shown(preedit: &str, cursor: u32) -> Seen {
        Seen {
            handled: true,
            update_preedit: true,
            commit: String::new(),
            preedit: preedit.to_string(),
            cursor,
        }
    }

    #[test]
    fn handle_key_typing_updates_the_preedit() {
        let handle = Handle::new();
        assert_eq!(handle.key(KEY_LETTER, "k", 0), shown("ｋ", 1));
        assert_eq!(handle.key(KEY_LETTER, "a", 0), shown("か", 1));
        assert_eq!(handle.type_keys("nji"), shown("かんじ", 3));
        assert_eq!(
            handle.key(KEY_LEFT_ARROW, "\u{f702}", 0),
            shown("かんじ", 2)
        );
    }

    #[test]
    fn handle_key_enter_commits_without_updating_the_preedit() {
        let handle = Handle::new();
        handle.type_keys("kan");
        assert_eq!(
            handle.key(KEY_RETURN, "\r", 0),
            Seen {
                handled: true,
                update_preedit: false,
                commit: "かん".to_string(),
                preedit: String::new(),
                cursor: 0,
            }
        );
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), passed());
        // 確定した後に同じ文字を打つと、下線付きの文字を設定し直す。
        assert_eq!(handle.type_keys("ka"), shown("か", 1));
    }

    #[test]
    fn handle_key_escape_and_backspace_clear_the_preedit() {
        let handle = Handle::new();
        handle.type_keys("ka");
        assert_eq!(handle.key(KEY_ESCAPE, "\u{1b}", 0), shown("", 0));
        assert_eq!(handle.key(KEY_ESCAPE, "\u{1b}", 0), passed());
        handle.type_keys("ka");
        assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), shown("", 0));
        assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), passed());
    }

    #[test]
    fn handle_key_unchanged_preedit_is_not_updated() {
        let handle = Handle::new();
        handle.type_keys("ka");
        let unchanged = Seen {
            update_preedit: false,
            ..shown("か", 1)
        };
        assert_eq!(handle.key(KEY_SPACE, " ", 0), unchanged);
        assert_eq!(
            handle.key(KEY_LETTER, "v", FLAG_COMMAND),
            Seen {
                handled: false,
                ..unchanged
            }
        );
    }

    #[test]
    fn handle_key_empty_reading_passes_keys_to_the_app() {
        let handle = Handle::new();
        assert_eq!(handle.key(KEY_SPACE, " ", 0), passed());
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), passed());
        assert_eq!(handle.key(KEY_LETTER, "v", FLAG_COMMAND), passed());
        assert_eq!(handle.key(KEY_LETTER, "あ", 0), passed());
    }

    #[test]
    fn handle_key_null_and_invalid_text_are_other_keys() {
        let handle = Handle::new();
        let null_text =
            unsafe { yoshina_session_handle_key(handle.0, KEY_LETTER, std::ptr::null(), 0) };
        assert_eq!(seen(null_text), passed());
        let invalid = [0xFFu8 as c_char, 0];
        let invalid_text =
            unsafe { yoshina_session_handle_key(handle.0, KEY_LETTER, invalid.as_ptr(), 0) };
        assert_eq!(seen(invalid_text), passed());
    }

    #[test]
    fn commit_commits_the_reading_once() {
        let handle = Handle::new();
        handle.type_keys("kyouhaSlack");
        assert_eq!(
            handle.commit(),
            Seen {
                handled: true,
                update_preedit: false,
                commit: "きょうはSlack".to_string(),
                preedit: String::new(),
                cursor: 0,
            }
        );
        // 読みが空のときは、入力先に何も設定しない。
        assert_eq!(
            handle.commit(),
            Seen {
                handled: true,
                ..passed()
            }
        );
    }

    #[test]
    fn null_session_does_nothing() {
        let null = std::ptr::null_mut();
        let text = CString::new("a").unwrap();
        assert_eq!(
            seen(unsafe { yoshina_session_handle_key(null, KEY_LETTER, text.as_ptr(), 0) }),
            passed()
        );
        assert_eq!(seen(unsafe { yoshina_session_commit(null) }), passed());
        unsafe { yoshina_session_free(null) };
    }

    #[test]
    fn sessions_do_not_share_the_reading() {
        let first = Handle::new();
        let second = Handle::new();
        first.type_keys("ka");
        assert_eq!(second.type_keys("ki"), shown("き", 1));
        assert_eq!(first.commit().commit, "か");
        assert_eq!(second.commit().commit, "き");
    }

    #[test]
    fn utf16_offset_counts_surrogate_pairs_as_two() {
        assert_eq!(utf16_offset("", 0), 0);
        assert_eq!(utf16_offset("かｎa", 2), 2);
        assert_eq!(utf16_offset("a😀b", 1), 1);
        assert_eq!(utf16_offset("a😀b", 2), 3);
        assert_eq!(utf16_offset("a😀b", 9), 4);
    }

    #[test]
    fn header_declares_every_function() {
        let header = include_str!("../include/yoshina.h");
        for name in [
            "yoshina_session_new",
            "yoshina_session_free",
            "yoshina_session_handle_key",
            "yoshina_session_commit",
        ] {
            assert!(header.contains(&format!("{name}(")), "{name} の宣言が無い");
        }
    }

    proptest! {
        #[test]
        fn handle_key_any_input_returns_readable_strings(
            keys in proptest::collection::vec(
                (
                    prop_oneof![
                        Just(KEY_LETTER),
                        Just(KEY_RETURN),
                        Just(KEY_SPACE),
                        Just(KEY_DELETE),
                        Just(KEY_ESCAPE),
                        Just(KEY_LEFT_ARROW),
                        any::<u16>(),
                    ],
                    prop_oneof![3 => "[!-~]", 1 => "[^\\x00]{0,3}"],
                    prop_oneof![4 => Just(0u32), 1 => any::<u32>()],
                ),
                0..60,
            )
        ) {
            let handle = Handle::new();
            let mut preedit = String::new();
            for (key_code, text, modifiers) in keys {
                let response = handle.key(key_code, &text, modifiers);
                prop_assert!(response.cursor as usize <= response.preedit.encode_utf16().count());
                if !response.handled {
                    prop_assert!(!response.update_preedit);
                    prop_assert_eq!(&response.commit, "");
                }
                if response.update_preedit {
                    // 設定し直すのは、表示が変わるときと、cursor が動くときだけである。
                    prop_assert!(response.commit.is_empty() || !response.preedit.is_empty());
                }
                if response.preedit != preedit && response.commit.is_empty() {
                    prop_assert!(response.update_preedit);
                }
                preedit = response.preedit;
            }
        }
    }
}
