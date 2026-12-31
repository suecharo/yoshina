//! macOS の IME の app が呼ぶ C の関数。宣言は `include/yoshina.h` にある。

mod keymap;

use std::ffi::{CStr, CString, c_char};
use std::ops::Range;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use yoshina_core::date::Date;
use yoshina_core::learning::Learning;
use yoshina_core::model::NoModel;
use yoshina_core::session::{Context, Response, Session};
use yoshina_core::store::learning_dir;
use yoshina_zenz::Zenz;

use keymap::key_event;

/// 読み込んだ model。
pub struct YoshinaModel {
    zenz: Zenz,
}

/// 直前の文と、学習で覚えた内容と、予測の候補に使う組。process に 1 つ作る。
pub struct YoshinaContext {
    context: Context,
    learning: Learning,
}

impl YoshinaContext {
    /// 直前の文も、覚えた内容も無い状態を作る。file には書かない。
    fn empty() -> Self {
        YoshinaContext {
            context: Context::new(),
            learning: Learning::new(),
        }
    }

    /// 直前の文が空で、`dir` の file から、覚えた内容を読んだ状態を作る。
    fn open(dir: &Path) -> Self {
        YoshinaContext {
            context: Context::new(),
            learning: Learning::open(dir, now()),
        }
    }
}

/// 今の日時。1970-01-01 から数えた秒である。
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// 入力先 1 つぶんの入力の状態と、最後に返した文字。
pub struct YoshinaSession {
    session: Session,
    commit: CString,
    preedit: CString,
    candidates: CString,
    /// 入力先に設定してある、下線付きの文字、cursor の位置、選ばれている文節の範囲。
    shown: (String, usize, Option<Range<usize>>),
}

/// key を 1 つ処理した結果。`commit` と `preedit` は、同じ `YoshinaSession` の関数を次に呼ぶまで読める。
#[repr(C)]
pub struct YoshinaResponse {
    pub handled: bool,
    pub update_preedit: bool,
    pub commit: *const c_char,
    pub preedit: *const c_char,
    /// `preedit` の中の cursor の位置。UTF-16 の単位で数える。変換中は、選ばれている文節の右端である。
    pub cursor: u32,
    /// `preedit` の中の、選ばれている文節の先頭の位置と長さ。UTF-16 の単位で数える。
    /// 選ばれている文節が無いときは、長さが 0 である。
    pub selected_start: u32,
    pub selected_length: u32,
    /// 候補の一覧。変換中の文節の候補か、入力中の予測の候補である。候補を改行で区切る。説明がある候補は、表記と説明を tab で区切る。
    /// 一覧を表示しないときは空である。同じ `YoshinaSession` の関数を次に呼ぶまで読める。
    pub candidates: *const c_char,
    /// `candidates` の中の、選ばれている候補の位置。先頭が 0 である。
    /// 選ばれている候補が無いときは -1 である。入力中の予測の候補は、どれも選ばれていない。
    pub candidate: i32,
}

/// 西暦の日付。
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct YoshinaDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

/// 先頭から `chars` 文字ぶんの長さを、UTF-16 の単位で返す。
fn utf16_offset(text: &str, chars: usize) -> usize {
    text.chars().take(chars).map(char::len_utf16).sum()
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl YoshinaSession {
    fn new() -> Self {
        YoshinaSession {
            session: Session::new(),
            commit: CString::default(),
            preedit: CString::default(),
            candidates: CString::default(),
            shown: (String::new(), 0, None),
        }
    }

    fn respond(&mut self, response: Response) -> YoshinaResponse {
        let shown = (
            response.preedit.clone(),
            response.cursor,
            response.selected.clone(),
        );
        let changed = shown != self.shown;
        // 確定する文字を入力先に渡すと、入力先は下線付きの文字を消す。空に設定し直す必要は無い。
        let cleared_by_commit = response.preedit.is_empty() && !response.commit.is_empty();
        let update_preedit = response.handled && changed && !cleared_by_commit;
        let cursor = utf16_offset(&response.preedit, response.cursor);
        let (selected_start, selected_length) = match &response.selected {
            Some(range) => {
                let start = utf16_offset(&response.preedit, range.start);
                let end = utf16_offset(&response.preedit, range.end);
                (start, end.saturating_sub(start))
            }
            None => (0, 0),
        };
        if response.handled {
            self.shown = shown;
        }
        // 候補を改行で、表記と説明を tab で区切るので、候補の中の改行と tab は空白にする。
        let plain = |text: &str| text.replace(['\n', '\r', '\t'], " ");
        let candidates: Vec<String> = response
            .candidates
            .iter()
            .map(|candidate| {
                if candidate.description.is_empty() {
                    plain(&candidate.surface)
                } else {
                    format!(
                        "{}\t{}",
                        plain(&candidate.surface),
                        plain(&candidate.description)
                    )
                }
            })
            .collect();
        // 読み、確定する文字、候補は、NUL を含まない。
        self.commit = CString::new(response.commit).unwrap_or_default();
        self.preedit = CString::new(response.preedit).unwrap_or_default();
        self.candidates = CString::new(candidates.join("\n")).unwrap_or_default();
        YoshinaResponse {
            handled: response.handled,
            update_preedit,
            commit: self.commit.as_ptr(),
            preedit: self.preedit.as_ptr(),
            cursor: to_u32(cursor),
            selected_start: to_u32(selected_start),
            selected_length: to_u32(selected_length),
            candidates: self.candidates.as_ptr(),
            candidate: response
                .candidate
                .and_then(|index| i32::try_from(index).ok())
                .unwrap_or(-1),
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
        selected_start: 0,
        selected_length: 0,
        candidates: c"".as_ptr(),
        candidate: -1,
    }
}

/// `path` の file から model を読み込む。読み込めないときは、理由を返す。
fn load_model(path: &Path) -> Result<YoshinaModel, String> {
    match Zenz::load(path) {
        Ok(zenz) => Ok(YoshinaModel { zenz }),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// C の文字列を読む。NULL と、UTF-8 でない文字列は、`None` を返す。
///
/// # Safety
///
/// `pointer` は、NULL か、NUL で終わる文字列である。文字列は、返した値を使い終わるまで変わらない。
unsafe fn read_text<'a>(pointer: *const c_char) -> Option<&'a str> {
    if pointer.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(pointer) }.to_str().ok()
}

/// `message` を、NUL で終わる文字列として `buffer` に書く。`size` に収まらない分は、文字の境目で切る。
///
/// # Safety
///
/// `buffer` は、NULL か、`size` byte を書ける場所である。
unsafe fn write_message(buffer: *mut c_char, size: usize, message: &str) {
    if buffer.is_null() || size == 0 {
        return;
    }
    let mut length = message.len().min(size - 1);
    while !message.is_char_boundary(length) {
        length -= 1;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(message.as_ptr(), buffer.cast::<u8>(), length);
        *buffer.add(length) = 0;
    }
}

/// model を、model を置く dir から読み込む。`yoshina_model_free` で消す。
///
/// 読み込めないときは、NULL を返して、理由を `error` に書く。
///
/// # Safety
///
/// `error` は、NULL か、`error_size` byte を書ける場所である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_model_load(
    error: *mut c_char,
    error_size: usize,
) -> *mut YoshinaModel {
    match load_model(&yoshina_zenz::default_model_path()) {
        Ok(model) => {
            unsafe { write_message(error, error_size, "") };
            Box::into_raw(Box::new(model))
        }
        Err(message) => {
            unsafe { write_message(error, error_size, &message) };
            std::ptr::null_mut()
        }
    }
}

/// model を消す。
///
/// # Safety
///
/// `model` は、NULL か、`yoshina_model_load` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_model_free(model: *mut YoshinaModel) {
    if !model.is_null() {
        drop(unsafe { Box::from_raw(model) });
    }
}

/// 直前の文と、学習で覚えた内容を作る。`yoshina_context_free` で消す。
///
/// 学習で覚えた内容は、学習の data を置く dir の file から読む。
#[unsafe(no_mangle)]
pub extern "C" fn yoshina_context_new() -> *mut YoshinaContext {
    Box::into_raw(Box::new(YoshinaContext::open(&learning_dir())))
}

/// 直前の文と、学習で覚えた内容を消す。file は消さない。
///
/// # Safety
///
/// `context` は、NULL か、`yoshina_context_new` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_context_free(context: *mut YoshinaContext) {
    if !context.is_null() {
        drop(unsafe { Box::from_raw(context) });
    }
}

/// 直前の文のうち、確定した表記をつないだ文字を空にする。前面の app が変わった後に、次の key を渡す前に呼ぶ。
///
/// # Safety
///
/// `context` は、NULL か、`yoshina_context_new` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_context_clear(context: *mut YoshinaContext) {
    if let Some(context) = unsafe { context.as_mut() } {
        context.context.clear();
        // 前面の app が変わった後の backspace は、確定した文字を消すとは限らない。
        context.learning.settle();
    }
}

/// 最後の確定を、学習の data の file に書き終える。process が終わる前に呼ぶ。
///
/// 最後の確定は、次の key で、ユーザーが消したかが決まるまで、予測の候補の file に書かない。
///
/// # Safety
///
/// `context` は、NULL か、`yoshina_context_new` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_context_settle(context: *mut YoshinaContext) {
    if let Some(context) = unsafe { context.as_mut() } {
        context.learning.set_now(now());
        context.learning.settle();
    }
}

/// 入力先の app から読んだ、cursor の左の文字を渡す。入力を始める key を `yoshina_session_handle_key` に渡す前に呼ぶ。
///
/// `app` は、入力先の app の bundle ID である。`left` は、入力先の app が返した文字である。
/// 入力先の app に聞かなかったときと、入力先の app が返さなかったときは、`left` に NULL を渡す。
/// 渡した文字を、直前の文に使うかを返す。使わないときは、確定した表記をつないだ文字が、直前の文になる。
///
/// # Safety
///
/// `context` は、NULL か、`yoshina_context_new` が返して、まだ消していない値である。
/// `app` と `left` は、NULL か、NUL で終わる文字列である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_context_set_left_text(
    context: *mut YoshinaContext,
    app: *const c_char,
    left: *const c_char,
) -> bool {
    let Some(context) = (unsafe { context.as_mut() }) else {
        return false;
    };
    // UTF-8 でない文字は、返さなかったときと同じに扱う。
    let (app, left) = unsafe { (read_text(app), read_text(left)) };
    context.context.read(app.unwrap_or(""), left)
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

/// key が、入力を始める key かを返す。入力中の文字が無いときの、読みになる文字の key である。
///
/// 真のときは、`yoshina_session_handle_key` を呼ぶ前に、入力先の app に cursor の左の文字を聞いて、
/// `yoshina_context_set_left_text` を呼ぶ。
///
/// # Safety
///
/// `session` は、NULL か、`yoshina_session_new` が返して、まだ消していない値である。
/// `text` は、NULL か、NUL で終わる文字列である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_session_starts_input(
    session: *const YoshinaSession,
    key_code: u16,
    text: *const c_char,
    modifiers: u32,
) -> bool {
    let Some(session) = (unsafe { session.as_ref() }) else {
        return false;
    };
    let text = unsafe { read_text(text) }.unwrap_or("");
    session
        .session
        .starts_input(key_event(key_code, text, modifiers))
}

/// key を 1 つ処理する。変換するときと、候補を作るときに、`model` を使う。
///
/// `model` が NULL のときは、読みをそのまま表記にする。
/// `context` は直前の文と、学習で覚えた内容である。変換に使い、確定した文字を覚える。NULL のときは、直前の文も、覚えた内容も無いものとして変換する。
/// `today` は今日の日付で、日付の候補に使う。暦に無い日付のときは、日付の候補を作らない。
///
/// # Safety
///
/// `session` は、NULL か、`yoshina_session_new` が返して、まだ消していない値である。
/// `model` は、NULL か、`yoshina_model_load` が返して、まだ消していない値である。同じ `model` を、2 つの thread から同時に渡さない。
/// `context` は、NULL か、`yoshina_context_new` が返して、まだ消していない値である。同じ `context` を、2 つの thread から同時に渡さない。
/// `text` は、NULL か、NUL で終わる文字列である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_session_handle_key(
    session: *mut YoshinaSession,
    model: *mut YoshinaModel,
    context: *mut YoshinaContext,
    key_code: u16,
    text: *const c_char,
    modifiers: u32,
    today: YoshinaDate,
) -> YoshinaResponse {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return empty_response();
    };
    let text = unsafe { read_text(text) }.unwrap_or("");
    let event = key_event(key_code, text, modifiers);
    session
        .session
        .set_today(Date::new(today.year, today.month, today.day));
    let mut no_context = YoshinaContext::empty();
    let context = unsafe { context.as_mut() }.unwrap_or(&mut no_context);
    let YoshinaContext { context, learning } = context;
    learning.set_now(now());
    let response = match unsafe { model.as_mut() } {
        Some(model) => session
            .session
            .handle_key(event, &mut model.zenz, context, learning),
        None => session
            .session
            .handle_key(event, &mut NoModel, context, learning),
    };
    session.respond(response)
}

/// 表示されている文字を確定して、確定した文字を `context` の後ろに足す。
///
/// 学習が、ユーザーが新しく選んだ表記の確率を、`model` で計算する。
///
/// # Safety
///
/// `session` は、NULL か、`yoshina_session_new` が返して、まだ消していない値である。
/// `model` は、NULL か、`yoshina_model_load` が返して、まだ消していない値である。同じ `model` を、2 つの thread から同時に渡さない。
/// `context` は、NULL か、`yoshina_context_new` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_session_commit(
    session: *mut YoshinaSession,
    model: *mut YoshinaModel,
    context: *mut YoshinaContext,
) -> YoshinaResponse {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return empty_response();
    };
    let mut no_context = YoshinaContext::empty();
    let context = unsafe { context.as_mut() }.unwrap_or(&mut no_context);
    context.learning.set_now(now());
    let YoshinaContext { context, learning } = context;
    let response = match unsafe { model.as_mut() } {
        Some(model) => session.session.commit(&mut model.zenz, context, learning),
        None => session.session.commit(&mut NoModel, context, learning),
    };
    session.respond(response)
}

/// 表示されている文字を確定する。次の入力先が有効になった後に、前の入力先の確定が遅れて来たときに呼ぶ。
///
/// 確定した文字を、直前の文に足さない。学習には渡す。
///
/// # Safety
///
/// `session` は、NULL か、`yoshina_session_new` が返して、まだ消していない値である。
/// `model` は、NULL か、`yoshina_model_load` が返して、まだ消していない値である。同じ `model` を、2 つの thread から同時に渡さない。
/// `context` は、NULL か、`yoshina_context_new` が返して、まだ消していない値である。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn yoshina_session_commit_late(
    session: *mut YoshinaSession,
    model: *mut YoshinaModel,
    context: *mut YoshinaContext,
) -> YoshinaResponse {
    let Some(session) = (unsafe { session.as_mut() }) else {
        return empty_response();
    };
    let mut no_context = YoshinaContext::empty();
    let context = unsafe { context.as_mut() }.unwrap_or(&mut no_context);
    context.learning.set_now(now());
    let learning = &mut context.learning;
    let response = match unsafe { model.as_mut() } {
        Some(model) => session.session.commit_late(&mut model.zenz, learning),
        None => session.session.commit_late(&mut NoModel, learning),
    };
    session.respond(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use yoshina_core::candidate::Candidate;

    const KEY_RETURN: u16 = 0x24;
    const KEY_SPACE: u16 = 0x31;
    const KEY_DELETE: u16 = 0x33;
    const KEY_ESCAPE: u16 = 0x35;
    const KEY_LEFT_ARROW: u16 = 0x7B;
    const KEY_RIGHT_ARROW: u16 = 0x7C;
    /// 文字を入れる key の keyCode。値は、文字の key なら何でもよい。
    const KEY_LETTER: u16 = 0x00;
    const KEY_TAB: u16 = 0x30;
    const KEY_DOWN_ARROW: u16 = 0x7D;
    const KEY_UP_ARROW: u16 = 0x7E;
    const FLAG_SHIFT: u32 = 1 << 17;
    const FLAG_COMMAND: u32 = 1 << 20;

    /// C の関数を呼ぶ test 用の、入力の状態と、直前の文の組。
    struct Handle {
        session: std::cell::Cell<*mut YoshinaSession>,
        context: *mut YoshinaContext,
    }

    /// 実際の model の file を読み込む、test 用の包み。
    struct LoadedModel(*mut YoshinaModel);

    impl LoadedModel {
        fn new() -> Self {
            let mut error = [0 as c_char; 512];
            let model = unsafe { yoshina_model_load(error.as_mut_ptr(), error.len()) };
            let message = unsafe { CStr::from_ptr(error.as_ptr()) }.to_str().unwrap();
            assert!(!model.is_null(), "model を読み込めない: {message}");
            assert_eq!(message, "");
            LoadedModel(model)
        }
    }

    impl Drop for LoadedModel {
        fn drop(&mut self) {
            unsafe { yoshina_model_free(self.0) };
        }
    }

    /// 返された値を、Rust の値に写したもの。
    #[derive(Debug, PartialEq, Eq)]
    struct Seen {
        handled: bool,
        update_preedit: bool,
        commit: String,
        preedit: String,
        cursor: u32,
        /// 選ばれている文節の、先頭の位置と長さ。
        selected: (u32, u32),
        /// 候補の表記。
        candidates: Vec<String>,
        /// 候補の説明。`candidates` と同じ順に並ぶ。
        descriptions: Vec<String>,
        /// 選ばれている候補の位置。選ばれている候補が無いときは -1 である。
        candidate: i32,
    }

    fn seen(response: YoshinaResponse) -> Seen {
        let read = |pointer: *const c_char| {
            assert!(!pointer.is_null());
            unsafe { CStr::from_ptr(pointer) }
                .to_str()
                .unwrap()
                .to_string()
        };
        // 1 行が 1 つの候補で、説明がある候補は、表記と説明を tab で区切ってある。
        let (candidates, descriptions) = read(response.candidates)
            .split('\n')
            .filter(|line| !line.is_empty())
            .map(|line| {
                let (surface, description) = line.split_once('\t').unwrap_or((line, ""));
                (surface.to_owned(), description.to_owned())
            })
            .unzip();
        Seen {
            handled: response.handled,
            update_preedit: response.update_preedit,
            commit: read(response.commit),
            preedit: read(response.preedit),
            cursor: response.cursor,
            selected: (response.selected_start, response.selected_length),
            candidates,
            descriptions,
            candidate: response.candidate,
        }
    }

    /// 日付を渡さないときに渡す値。暦に無い日付である。
    const NO_DATE: YoshinaDate = YoshinaDate {
        year: 0,
        month: 0,
        day: 0,
    };
    const TODAY: YoshinaDate = YoshinaDate {
        year: 2026,
        month: 12,
        day: 30,
    };

    impl Handle {
        fn new() -> Self {
            // test は、学習の data を置く dir の file を、読み書きしない。
            Handle {
                session: std::cell::Cell::new(yoshina_session_new()),
                context: Box::into_raw(Box::new(YoshinaContext::empty())),
            }
        }

        /// `dir` を、学習の data を置く dir として使う。
        fn learning_in(dir: &Path) -> Self {
            Handle {
                session: std::cell::Cell::new(yoshina_session_new()),
                context: Box::into_raw(Box::new(YoshinaContext::open(dir))),
            }
        }

        fn session(&self) -> *mut YoshinaSession {
            self.session.get()
        }

        /// 入力の状態を作り直す。macOS は、入力ソースが切り替わるたびに、入力の状態を作り直させる。
        fn reopen(&self) {
            unsafe { yoshina_session_free(self.session.replace(yoshina_session_new())) };
        }

        /// model を渡さずに、key を 1 つ処理する。
        fn key(&self, key_code: u16, text: &str, modifiers: u32) -> Seen {
            self.key_with(std::ptr::null_mut(), key_code, text, modifiers)
        }

        fn key_with(
            &self,
            model: *mut YoshinaModel,
            key_code: u16,
            text: &str,
            modifiers: u32,
        ) -> Seen {
            self.key_on(NO_DATE, model, key_code, text, modifiers)
        }

        /// 今日の日付を `today` として、key を 1 つ処理する。
        fn key_on(
            &self,
            today: YoshinaDate,
            model: *mut YoshinaModel,
            key_code: u16,
            text: &str,
            modifiers: u32,
        ) -> Seen {
            let text = CString::new(text).unwrap();
            seen(unsafe {
                yoshina_session_handle_key(
                    self.session(),
                    model,
                    self.context,
                    key_code,
                    text.as_ptr(),
                    modifiers,
                    today,
                )
            })
        }

        fn type_keys(&self, keys: &str) -> Seen {
            let mut last = None;
            for c in keys.chars() {
                last = Some(self.key(KEY_LETTER, &c.to_string(), 0));
            }
            last.expect("keys が空である")
        }

        /// 読みを打って、`model` で変換する。
        fn convert(&self, model: &LoadedModel, keys: &str) -> Seen {
            self.type_keys(keys);
            self.key_with(model.0, KEY_SPACE, " ", 0)
        }

        fn commit(&self) -> Seen {
            let no_model = std::ptr::null_mut();
            seen(unsafe { yoshina_session_commit(self.session(), no_model, self.context) })
        }

        fn clear_context(&self) {
            unsafe { yoshina_context_clear(self.context) };
        }

        /// key が、入力を始める key かを返す。
        fn starts_input(&self, key_code: u16, text: &str, modifiers: u32) -> bool {
            let text = CString::new(text).unwrap();
            unsafe {
                yoshina_session_starts_input(self.session(), key_code, text.as_ptr(), modifiers)
            }
        }

        /// 入力先の app `app` から読んだ、cursor の左の文字を渡す。変換の本体が、渡した文字を直前の文に使うかを返す。
        fn set_left_text(&self, app: &str, left: Option<&str>) -> bool {
            let app = CString::new(app).unwrap();
            let left = left.map(|left| CString::new(left).unwrap());
            let left = left.as_ref().map_or(std::ptr::null(), |left| left.as_ptr());
            unsafe { yoshina_context_set_left_text(self.context, app.as_ptr(), left) }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { yoshina_session_free(self.session()) };
            unsafe { yoshina_context_free(self.context) };
        }
    }

    fn passed() -> Seen {
        Seen {
            handled: false,
            update_preedit: false,
            commit: String::new(),
            preedit: String::new(),
            cursor: 0,
            selected: (0, 0),
            candidates: Vec::new(),
            descriptions: Vec::new(),
            candidate: -1,
        }
    }

    fn shown(preedit: &str, cursor: u32) -> Seen {
        Seen {
            handled: true,
            update_preedit: true,
            commit: String::new(),
            preedit: preedit.to_string(),
            cursor,
            selected: (0, 0),
            candidates: Vec::new(),
            descriptions: Vec::new(),
            candidate: -1,
        }
    }

    /// 候補の一覧を表示している変換中の表示。`index` の位置の候補が選ばれている。
    fn listed(candidates: &[&str], index: usize) -> Seen {
        Seen {
            candidates: candidates.iter().map(|&c| c.to_owned()).collect(),
            // 説明は、表記の文字の種類から決まる。
            descriptions: candidates
                .iter()
                .map(|&c| Candidate::new(c).description)
                .collect(),
            candidate: index as i32,
            ..converted(candidates[index])
        }
    }

    /// 変換中の表示。表記の全体が 1 つの文節で、cursor は末尾にある。
    fn converted(surface: &str) -> Seen {
        segmented(&[surface], 0)
    }

    /// 変換中の表示。`parts` が文節の表記で、`focus` の位置の文節が選ばれている。cursor は、選ばれている文節の右端にある。
    fn segmented(parts: &[&str], focus: usize) -> Seen {
        let units = |text: &str| text.encode_utf16().count() as u32;
        let surface = parts.concat();
        let start: u32 = parts[..focus].iter().map(|part| units(part)).sum();
        Seen {
            selected: (start, units(parts[focus])),
            ..shown(&surface, start + units(parts[focus]))
        }
    }

    fn committed(commit: &str) -> Seen {
        Seen {
            update_preedit: false,
            commit: commit.to_string(),
            ..shown("", 0)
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
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("かん"));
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
        assert_eq!(handle.key(KEY_TAB, "\t", 0), unchanged);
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
        let no_model = std::ptr::null_mut();
        let null_text = unsafe {
            yoshina_session_handle_key(
                handle.session(),
                no_model,
                handle.context,
                KEY_LETTER,
                std::ptr::null(),
                0,
                NO_DATE,
            )
        };
        assert_eq!(seen(null_text), passed());
        let invalid = [0xFFu8 as c_char, 0];
        let invalid_text = unsafe {
            yoshina_session_handle_key(
                handle.session(),
                no_model,
                handle.context,
                KEY_LETTER,
                invalid.as_ptr(),
                0,
                NO_DATE,
            )
        };
        assert_eq!(seen(invalid_text), passed());
    }

    #[test]
    fn commit_commits_the_reading_once() {
        let handle = Handle::new();
        handle.type_keys("kyouhaSlack");
        assert_eq!(handle.commit(), committed("きょうはSlack"));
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
        let no_model = std::ptr::null_mut();
        let no_context = std::ptr::null_mut();
        let text = CString::new("a").unwrap();
        assert_eq!(
            seen(unsafe {
                yoshina_session_handle_key(
                    null,
                    no_model,
                    no_context,
                    KEY_LETTER,
                    text.as_ptr(),
                    0,
                    TODAY,
                )
            }),
            passed()
        );
        assert_eq!(
            seen(unsafe { yoshina_session_commit(null, no_model, no_context) }),
            passed()
        );
        assert_eq!(
            seen(unsafe { yoshina_session_commit_late(null, no_model, no_context) }),
            passed()
        );
        unsafe { yoshina_context_clear(no_context) };
        unsafe { yoshina_context_settle(no_context) };
        unsafe { yoshina_context_free(no_context) };
        unsafe { yoshina_session_free(null) };
        unsafe { yoshina_model_free(no_model) };
    }

    #[test]
    fn null_context_converts_without_the_committed_text() {
        let model = LoadedModel::new();
        let session = yoshina_session_new();
        let no_context = std::ptr::null_mut();
        let key = |key_code: u16, text: &str| {
            let text = CString::new(text).unwrap();
            seen(unsafe {
                yoshina_session_handle_key(
                    session,
                    model.0,
                    no_context,
                    key_code,
                    text.as_ptr(),
                    0,
                    NO_DATE,
                )
            })
        };
        for c in "atarasiigamennnituikasuru".chars() {
            key(KEY_LETTER, &c.to_string());
        }
        key(KEY_SPACE, " ");
        assert_eq!(key(KEY_RETURN, "\r"), committed("新しい画面に追加する"));
        for c in "kinou".chars() {
            key(KEY_LETTER, &c.to_string());
        }
        assert_eq!(key(KEY_SPACE, " "), converted("昨日"));
        unsafe { yoshina_session_free(session) };
    }

    #[test]
    fn starts_input_is_true_for_the_character_key_that_starts_a_reading() {
        let handle = Handle::new();
        assert!(handle.starts_input(KEY_LETTER, "k", 0));
        assert!(handle.starts_input(KEY_LETTER, "K", FLAG_SHIFT));
        assert!(!handle.starts_input(KEY_LETTER, "v", FLAG_COMMAND));
        assert!(!handle.starts_input(KEY_RETURN, "\r", 0));
        assert!(!handle.starts_input(KEY_SPACE, " ", 0));
        assert!(!handle.starts_input(KEY_DELETE, "\u{7f}", 0));
        assert!(!handle.starts_input(KEY_LEFT_ARROW, "\u{f702}", 0));

        handle.type_keys("ka");
        assert!(!handle.starts_input(KEY_LETTER, "k", 0));
        handle.key(KEY_RETURN, "\r", 0);
        assert!(handle.starts_input(KEY_LETTER, "k", 0));

        let no_session = std::ptr::null();
        assert!(!unsafe { yoshina_session_starts_input(no_session, KEY_LETTER, c"k".as_ptr(), 0) });
        let no_text = std::ptr::null();
        assert!(!unsafe { yoshina_session_starts_input(handle.session(), KEY_LETTER, no_text, 0) });
    }

    #[test]
    fn set_left_text_null_and_invalid_text_are_not_used() {
        let handle = Handle::new();
        handle.set_left_text("app", None);
        handle.type_keys("kaki");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("かき"));
        let app = c"app".as_ptr();
        let left = c"かき".as_ptr();
        assert!(!unsafe { yoshina_context_set_left_text(std::ptr::null_mut(), app, left) });
        assert!(!unsafe { yoshina_context_set_left_text(handle.context, std::ptr::null(), left) });
        assert!(!handle.set_left_text("app", None));
        // UTF-8 でない文字は、入力先の app が返さなかったときと同じに扱う。
        let invalid = [0xff_u8 as c_char, 0];
        assert!(!unsafe { yoshina_context_set_left_text(handle.context, app, invalid.as_ptr()) });
        assert!(handle.set_left_text("app", Some("かき")));
    }

    #[test]
    fn model_uses_the_text_left_of_the_cursor_as_the_context() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        let cancel = || {
            handle.key(KEY_ESCAPE, "\u{1b}", 0);
            handle.key(KEY_ESCAPE, "\u{1b}", 0);
        };
        assert!(!handle.set_left_text("app", None));
        handle.convert(&model, "henkannno");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("変換の"));

        // 前面の app が変わると、確定した表記をつないだ文字は空になる。入力先の app が文字を返さないときは、直前の文が無い。
        handle.clear_context();
        assert!(!handle.set_left_text("app", None));
        assert_eq!(handle.convert(&model, "taishou"), converted("大正"));
        cancel();

        // 入力先の app が、確定した「変換の」を cursor の左の文字として返すと、返した文字が直前の文になる。
        assert!(handle.set_left_text("app", Some("変換の")));
        assert_eq!(handle.convert(&model, "taishou"), converted("対象"));
        cancel();

        // cursor を動かした後と、「ABC」で打った後は、yoshina が確定していない文字が、直前の文になる。
        assert!(handle.set_left_text("app", Some("時刻が\n")));
        assert_eq!(handle.convert(&model, "seikaku"), converted("正確"));
        cancel();
        assert!(handle.set_left_text("app", Some("USB ")));
        assert_eq!(handle.convert(&model, "kikaku"), converted("規格"));
        cancel();

        // 確定した文字を返したことが無い app の文字は、使わない。
        assert!(!handle.set_left_text("other", Some("USB ")));
        assert_eq!(handle.convert(&model, "kikaku"), converted("企画"));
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
            "yoshina_model_load",
            "yoshina_model_free",
            "yoshina_session_new",
            "yoshina_session_free",
            "yoshina_context_new",
            "yoshina_context_free",
            "yoshina_context_clear",
            "yoshina_context_settle",
            "yoshina_session_handle_key",
            "yoshina_session_commit",
            "yoshina_session_commit_late",
            "yoshina_session_starts_input",
            "yoshina_context_set_left_text",
        ] {
            assert!(header.contains(&format!("{name}(")), "{name} の宣言が無い");
        }
    }

    #[test]
    fn handle_key_space_without_a_model_selects_the_whole_reading() {
        let handle = Handle::new();
        handle.type_keys("kyou");
        assert_eq!(handle.key(KEY_SPACE, " ", 0), converted("きょう"));
        // 変換中の左右の矢印は、表示を変えない。
        assert_eq!(
            handle.key(KEY_LEFT_ARROW, "\u{f702}", 0),
            Seen {
                update_preedit: false,
                ..converted("きょう")
            }
        );
        assert_eq!(handle.key(KEY_ESCAPE, "\u{1b}", 0), shown("きょう", 3));
    }

    #[test]
    fn handle_key_second_space_lists_the_candidates() {
        let handle = Handle::new();
        handle.type_keys("kyou");
        handle.key(KEY_SPACE, " ", 0);
        let list = ["きょう", "キョウ"];
        assert_eq!(handle.key(KEY_SPACE, " ", 0), listed(&list, 1));
        assert_eq!(handle.key(KEY_DOWN_ARROW, "\u{f701}", 0), listed(&list, 0));
        assert_eq!(handle.key(KEY_UP_ARROW, "\u{f700}", 0), listed(&list, 1));
        assert_eq!(handle.key(KEY_SPACE, " ", FLAG_SHIFT), listed(&list, 0));
        // 候補の一覧は、変換を取り消すと消える。
        assert_eq!(handle.key(KEY_ESCAPE, "\u{1b}", 0), shown("きょう", 3));
        handle.key(KEY_SPACE, " ", 0);
        handle.key(KEY_SPACE, " ", 0);
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("キョウ"));
    }

    #[test]
    fn respond_joins_the_candidates_with_newlines() {
        let mut session = YoshinaSession::new();
        let response = session.respond(Response {
            handled: true,
            preedit: "二".to_string(),
            cursor: 1,
            selected: Some(0..1),
            candidates: vec![
                Candidate::described("一", ""),
                Candidate::described("二", "説明"),
                Candidate::described("三\n四\t五", "あ\tい\r\nう"),
            ],
            candidate: Some(1),
            ..Response::default()
        });
        let candidates = unsafe { CStr::from_ptr(response.candidates) };
        // 説明がある候補は、表記と説明を tab で区切る。候補の中の改行と tab は、空白にする。
        assert_eq!(
            candidates.to_str().unwrap(),
            "一\n二\t説明\n三 四 五\tあ い  う"
        );
        assert_eq!(response.candidate, 1);
        let hidden = session.respond(Response::default());
        assert_eq!(unsafe { CStr::from_ptr(hidden.candidates) }.to_bytes(), b"");
        assert_eq!(hidden.candidate, -1);
    }

    #[test]
    fn handle_key_lists_dates_when_today_is_passed() {
        let handle = Handle::new();
        handle.type_keys("kyou");
        let no_model = std::ptr::null_mut();
        handle.key_on(TODAY, no_model, KEY_SPACE, " ", 0);
        let second = handle.key_on(TODAY, no_model, KEY_SPACE, " ", 0);
        assert_eq!(
            second.candidates,
            [
                "きょう",
                "キョウ",
                "2026/12/30",
                "2026-12-30",
                "2026年12月30日"
            ]
        );
        assert_eq!(
            second.descriptions,
            [
                "ひらがな",
                "カタカナ",
                "今日の日付",
                "今日の日付",
                "今日の日付"
            ]
        );
        assert_eq!(second.candidate, 1);
        let third = handle.key_on(TODAY, no_model, KEY_SPACE, " ", 0);
        assert_eq!(third.preedit, "2026/12/30");
        // 選ばれている文節の長さは、UTF-16 の単位で数える。
        assert_eq!(third.selected, (0, 10));
        assert_eq!(
            handle.key_on(TODAY, no_model, KEY_RETURN, "\r", 0),
            committed("2026/12/30")
        );
    }

    #[test]
    fn handle_key_date_off_the_calendar_lists_no_dates() {
        for today in [
            NO_DATE,
            YoshinaDate {
                year: 2026,
                month: 2,
                day: 30,
            },
            YoshinaDate {
                year: -1,
                month: 1,
                day: 1,
            },
            YoshinaDate {
                year: 2026,
                month: u32::MAX,
                day: u32::MAX,
            },
        ] {
            let handle = Handle::new();
            handle.type_keys("kyou");
            let no_model = std::ptr::null_mut();
            handle.key_on(today, no_model, KEY_SPACE, " ", 0);
            assert_eq!(
                handle.key_on(today, no_model, KEY_SPACE, " ", 0),
                listed(&["きょう", "キョウ"], 1)
            );
        }
    }

    #[test]
    fn handle_key_converted_number_lists_the_fullwidth_surface() {
        let handle = Handle::new();
        handle.type_keys("3.5");
        assert_eq!(handle.key(KEY_SPACE, " ", 0), converted("3.5"));
        let second = handle.key(KEY_SPACE, " ", 0);
        assert_eq!(second.candidates, ["3.5", "３．５"]);
        assert_eq!(second.descriptions, ["", "全角"]);
        assert_eq!(second.preedit, "３．５");
        assert_eq!(second.candidate, 1);
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("３．５"));
    }

    #[test]
    fn handle_key_digits_are_fullwidth_until_they_are_converted() {
        let handle = Handle::new();
        assert_eq!(handle.type_keys("3."), shown("３．", 2));
        assert_eq!(handle.type_keys("5"), shown("３．５", 3));
        assert_eq!(handle.key(KEY_SPACE, " ", 0), converted("3.5"));
        assert_eq!(handle.key(KEY_ESCAPE, "\u{1b}", 0), shown("３．５", 3));
        assert_eq!(handle.key(KEY_SPACE, " ", 0), converted("3.5"));
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("3.5"));
        // 変換せずに確定すると、表示のとおり全角である。
        handle.type_keys("2026/12/29");
        assert_eq!(
            handle.key(KEY_RETURN, "\r", 0),
            committed("２０２６・１２・２９")
        );
    }

    #[test]
    fn handle_key_selection_change_updates_the_preedit_with_the_same_text() {
        let handle = Handle::new();
        // 全角の記号だけの読みは、変換しても同じ文字で、候補が 1 つである。
        assert_eq!(handle.type_keys("!"), shown("！", 1));
        assert_eq!(handle.key(KEY_SPACE, " ", 0), converted("！"));
        // 候補が 1 つのときは、文字が変わらなくても、候補の一覧を返す。
        assert_eq!(
            handle.key(KEY_SPACE, " ", 0),
            Seen {
                update_preedit: false,
                ..listed(&["！"], 0)
            }
        );
        assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), shown("！", 1));
    }

    #[test]
    fn handle_key_character_while_converting_commits_and_shows_the_next_reading() {
        let handle = Handle::new();
        handle.type_keys("ka");
        handle.key(KEY_SPACE, " ", 0);
        assert_eq!(
            handle.key(KEY_LETTER, "k", 0),
            Seen {
                commit: "か".to_string(),
                ..shown("ｋ", 1)
            }
        );
        handle.key(KEY_LETTER, "i", 0);
        handle.key(KEY_SPACE, " ", 0);
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("き"));
    }

    #[test]
    fn commit_while_converting_commits_the_surface() {
        let handle = Handle::new();
        handle.type_keys("ka");
        handle.key(KEY_SPACE, " ", 0);
        assert_eq!(handle.commit(), committed("か"));
    }

    #[test]
    fn respond_counts_the_selection_in_utf16_units() {
        let mut session = YoshinaSession::new();
        let response = session.respond(Response {
            handled: true,
            preedit: "a😀b😀".to_string(),
            cursor: 4,
            selected: Some(1..3),
            ..Response::default()
        });
        assert_eq!(response.cursor, 6);
        assert_eq!((response.selected_start, response.selected_length), (1, 3));
        assert!(response.update_preedit);
    }

    #[test]
    fn load_model_missing_file_returns_the_reason_with_the_path() {
        let Err(message) = load_model(Path::new("/nonexistent/yoshina/model.gguf")) else {
            panic!("無い file を読み込めた");
        };
        assert!(
            message.starts_with("/nonexistent/yoshina/model.gguf: "),
            "{message}"
        );
    }

    #[test]
    fn write_message_cuts_at_a_character_boundary() {
        let written = |size: usize, message: &str| {
            let mut buffer = [0x7F as c_char; 16];
            unsafe { write_message(buffer.as_mut_ptr(), size, message) };
            // 書いてよい範囲の外は、変えない。
            assert!(buffer[size..].iter().all(|&byte| byte == 0x7F));
            if size == 0 {
                return String::new();
            }
            unsafe { CStr::from_ptr(buffer.as_ptr()) }
                .to_str()
                .unwrap()
                .to_string()
        };
        assert_eq!(written(16, "abc"), "abc");
        assert_eq!(written(16, ""), "");
        assert_eq!(written(4, "abcdef"), "abc");
        assert_eq!(written(1, "abc"), "");
        assert_eq!(written(0, "abc"), "");
        // 「あ」は 3 byte である。途中で切らない。
        assert_eq!(written(7, "あいう"), "あい");
        assert_eq!(written(6, "あいう"), "あ");
        assert_eq!(written(3, "あいう"), "");
        unsafe { write_message(std::ptr::null_mut(), 16, "abc") };
    }

    #[test]
    fn model_converts_the_kana_next_to_digits() {
        let model = LoadedModel::new();
        assert_eq!(Handle::new().convert(&model, "100enn"), converted("100円"));
        assert_eq!(
            Handle::new().convert(&model, "dai3shou"),
            converted("第3章")
        );
        // model は「1000000えんをはらう」の桁を落とす。yoshina は、数字の桁を変えない。
        assert_eq!(
            Handle::new().convert(&model, "1000000ennwoharau"),
            segmented(&["1000000円を", "払う"], 0)
        );
    }

    #[test]
    fn model_keeps_symbols_and_letters_in_the_reading() {
        let model = LoadedModel::new();
        let surface = Handle::new().convert(&model, "uriageha100%tassei").preedit;
        assert!(surface.contains("100%"), "{surface}");
        assert!(surface.ends_with("達成"), "{surface}");
        let surface = Handle::new().convert(&model, "hontou?").preedit;
        assert!(surface.ends_with('？'), "{surface}");
        assert_eq!(
            Handle::new().convert(&model, "PCwokau"),
            segmented(&["PCを", "買う"], 0)
        );
        // ひらがなにならなかった英字は、半角になる。
        let surface = Handle::new().convert(&model, "kank").preedit;
        assert!(surface.ends_with('k'), "{surface}");
        assert_eq!(
            Handle::new().convert(&model, "5kgnokome"),
            segmented(&["5kgの", "米"], 0)
        );
    }

    #[test]
    fn model_converts_the_kana_next_to_numbers_with_symbols() {
        let model = LoadedModel::new();
        for (keys, surface) in [
            ("3.5mannenn", "3.5万円"),
            ("5,000enn", "5,000円"),
            ("2,3nichi", "2、3日"),
            ("10:30niatumaru", "10:30に集まる"),
            ("2026/12/29made", "2026/12/29まで"),
            ("090-1234-5678nidennwasuru", "090-1234-5678に電話する"),
            ("100%tadasii", "100%正しい"),
            ("goukeiha3.", "合計は3。"),
        ] {
            assert_eq!(
                Handle::new().convert(&model, keys).preedit,
                surface,
                "{keys}"
            );
        }
    }

    #[test]
    fn model_lists_dates_from_the_fourth_candidate() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        handle.type_keys("kinou");
        let space = || handle.key_on(TODAY, model.0, KEY_SPACE, " ", 0);
        assert_eq!(space(), converted("昨日"));
        let second = space();
        assert_eq!(
            second.candidates,
            [
                "昨日",
                "きのう",
                "機能",
                "2026/12/29",
                "2026-12-29",
                "2026年12月29日",
                "キノウ"
            ]
        );
        assert_eq!(
            second.descriptions,
            [
                "",
                "ひらがな",
                "",
                "昨日の日付",
                "昨日の日付",
                "昨日の日付",
                "カタカナ"
            ]
        );
        // 2 番目と 3 番目の候補を選ぶ space の回数は、日付の候補があっても変わらない。
        assert_eq!(second.preedit, "きのう");
        assert_eq!(space().preedit, "機能");
        assert_eq!(space().preedit, "2026/12/29");
    }

    #[test]
    fn model_uses_the_committed_text_as_the_context() {
        let model = LoadedModel::new();
        assert_eq!(Handle::new().convert(&model, "kinou"), converted("昨日"));

        let handle = Handle::new();
        assert_eq!(
            handle.convert(&model, "atarasiigamennnituikasuru"),
            segmented(&["新しい", "画面に", "追加する"], 0)
        );
        assert_eq!(
            handle.key(KEY_RETURN, "\r", 0),
            committed("新しい画面に追加する")
        );
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));

        // 入力ソースが切り替わって、入力の状態が作り直されても、直前の文は残る。
        handle.key(KEY_RETURN, "\r", 0);
        handle.commit();
        handle.reopen();
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));

        // 前面の app が変わると、直前の文は空になる。
        handle.key(KEY_RETURN, "\r", 0);
        handle.clear_context();
        assert_eq!(handle.convert(&model, "kinou"), converted("昨日"));
    }

    #[test]
    fn model_lists_candidates_on_the_second_space() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        assert_eq!(handle.convert(&model, "kinou"), converted("昨日"));
        let space = || handle.key_with(model.0, KEY_SPACE, " ", 0);
        let list = ["昨日", "きのう", "機能", "キノウ"];
        assert_eq!(space(), listed(&list, 1));
        assert_eq!(space(), listed(&list, 2));
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("機能"));
        // 選んで確定した「機能」が、直前の文に入る。
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));
    }

    #[test]
    fn model_writes_numbers_typed_in_kana_with_kanji_numerals() {
        let model = LoadedModel::new();
        let convert = |keys: &str| {
            let handle = Handle::new();
            let shown = handle.convert(&model, keys).preedit;
            // 2 番目の候補。
            let second = handle.key_with(model.0, KEY_SPACE, " ", 0).preedit;
            (shown, second)
        };
        let pair = |shown: &str, second: &str| (shown.to_owned(), second.to_owned());
        // かなで打った数は漢数字になり、半角の数字の表記は 2 番目の候補になる。
        assert_eq!(convert("ikkai"), pair("一回", "1回"));
        assert_eq!(convert("hyakuenn"), pair("百円", "100円"));
        assert_eq!(convert("sannnin"), pair("三人", "3人"));
        assert_eq!(convert("nijuuniti"), pair("二十日", "20日"));
        // 数字の key で打った数は、半角の数字のままである。
        assert_eq!(convert("1kai").0, "1回");
        assert_eq!(convert("100enn").0, "100円");
        assert_eq!(convert("3nin").0, "3人");
        // 英字の隣の数字と、漢数字の候補が無い数は、半角の数字のままである。
        assert_eq!(convert("yonke-").0, "4K");
        assert_eq!(convert("nisennnijuurokunenn").0, "2026年");
    }

    #[test]
    fn model_writes_numbers_without_a_kanji_candidate_with_kanji_numerals() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        // model の候補に、「ついたち」の「一日」は無い。変換の本体が、数字を漢数字に書き換える。
        assert_eq!(handle.convert(&model, "tuitati").preedit, "一日");
        assert_eq!(handle.key_with(model.0, KEY_SPACE, " ", 0).preedit, "1日");
        let shown = Handle::new().convert(&model, "tuitatikara").preedit;
        assert_eq!(shown, "一日から");
    }

    #[test]
    fn model_keeps_the_percent_made_from_kana() {
        let model = LoadedModel::new();
        let shown = |keys: &str| Handle::new().convert(&model, keys).preedit;
        assert_eq!(shown("hyakupa-sento"), "100%");
        // 「%」の左の数は、かなで打っても、半角の数字のままである。
        assert_eq!(shown("gopa-sento"), "5%");
        assert_eq!(shown("jyuppa-sento"), "10%");
        // 数字の key で打った数の隣の「%」も残る。
        assert_eq!(shown("100pa-sento"), "100%");
    }

    #[test]
    fn model_marks_made_from_part_of_the_reading_return_to_kana() {
        let model = LoadedModel::new();
        let shown = |keys: &str| Handle::new().convert(&model, keys).preedit;
        // model は「×が」「()と()」を返す。
        assert_eq!(shown("kakeruga"), "かけるが");
        assert_eq!(shown("kakkotokakko"), "かっことかっこ");
        // 読みの全体が記号になった表記は、そのまま使う。
        assert_eq!(shown("kakeru"), "×");
        assert_eq!(shown("kakko"), "()");
    }

    #[test]
    fn model_candidates_have_no_marks_made_from_part_of_the_reading() {
        let model = LoadedModel::new();
        let list = |keys: &str| {
            let handle = Handle::new();
            handle.convert(&model, keys);
            handle.key_with(model.0, KEY_SPACE, " ", 0).candidates
        };
        // model は、「こまる」の候補に「コ○」「こ○」を、「のぞましい」の候補に「、ぞましい」を返す。
        let candidates = list("komaru");
        assert!(candidates.contains(&"困る".to_owned()), "{candidates:?}");
        assert!(
            candidates.iter().all(|c| !c.contains('○')),
            "{candidates:?}"
        );
        let candidates = list("nozomasii");
        assert!(
            candidates.contains(&"望ましい".to_owned()),
            "{candidates:?}"
        );
        assert!(
            candidates.iter().all(|c| !c.contains('、')),
            "{candidates:?}"
        );
        // 読みの全体が記号になった候補は、一覧に並ぶ。
        let candidates = list("maru");
        assert!(candidates.contains(&"○".to_owned()), "{candidates:?}");
        assert!(candidates.contains(&"丸".to_owned()), "{candidates:?}");
    }

    #[test]
    fn model_surface_with_digits_that_are_not_in_the_reading_is_not_used() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        // 直前の文を「一回1回」にする。
        assert_eq!(handle.convert(&model, "ikkai"), converted("一回"));
        handle.key(KEY_RETURN, "\r", 0);
        handle.convert(&model, "ikkai");
        assert_eq!(handle.key_with(model.0, KEY_SPACE, " ", 0).preedit, "1回");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("1回"));
        // model は「1回1回」を返す。読みに無い数字を足した表記は、使わない。
        assert_eq!(handle.convert(&model, "1kai"), converted("1回"));
    }

    #[test]
    fn model_converts_the_reading_without_repeated_n_and_small_tsu() {
        let model = LoadedModel::new();
        let convert = |keys: &str| Handle::new().convert(&model, keys).preedit;
        // `n` か子音の key を 1 回多く打った読みは、打ち間違いの無い読みと同じ表記になる。
        assert_eq!(convert("kyotennn"), "拠点");
        assert_eq!(convert("kyotennnno"), "拠点の");
        assert_eq!(convert("kakuninnnsite"), "確認して");
        assert_eq!(convert("sannnnin"), "三人");
        assert_eq!(convert("syopppu"), "ショップ");
        // 「ん」が 1 個の読みは、後ろがあ行でも変えない。
        assert_eq!(convert("gennin"), "原因");

        // 候補の一覧のひらがなとカタカナは、直した読みである。末尾に、打ったままの読みが並ぶ。
        let handle = Handle::new();
        assert_eq!(handle.convert(&model, "kyotennn"), converted("拠点"));
        let list = handle.key_with(model.0, KEY_SPACE, " ", 0).candidates;
        assert!(list.contains(&"きょてん".to_owned()), "{list:?}");
        assert_eq!(list.last().map(String::as_str), Some("きょてんん"));
        assert_eq!(list.iter().filter(|one| one.contains("んん")).count(), 1);
        // 変換を取り消すと、打ったままの読みに戻り、変換せずに確定できる。
        assert_eq!(handle.key(KEY_ESCAPE, "\u{1b}", 0), shown("きょてんｎ", 5));
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("きょてんん"));
    }

    #[test]
    fn model_lists_the_english_spelling_of_a_katakana_word() {
        let model = LoadedModel::new();
        // 変換した後に、もう 1 回 space を押したときの表記。
        let second = |keys: &str| {
            let handle = Handle::new();
            handle.convert(&model, keys);
            handle.key_with(model.0, KEY_SPACE, " ", 0).preedit
        };
        // model がつづりを誤る語も、表のつづりになる。
        assert_eq!(second("komitto"), "commit");
        assert_eq!(second("ma-ji"), "merge");
        assert_eq!(second("depuroi"), "deploy");
        assert_eq!(second("pasuwa-do"), "password");
        assert_eq!(second("komittomesse-ji"), "commit message");
        // つづりと、隣のかなの間に、空白が入る。
        assert_eq!(second("komittomesse-jiwo"), "commit message を");
        // カタカナの語が無い読みの一覧は、変わらない。
        assert_eq!(second("kinou"), "きのう");
    }

    #[test]
    fn model_lists_the_candidates_of_the_selected_segment() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        assert_eq!(
            handle.convert(&model, "atarasiikikaku"),
            segmented(&["新しい", "企画"], 0)
        );
        let key = |key_code, text, modifiers| handle.key_with(model.0, key_code, text, modifiers);
        assert_eq!(
            key(KEY_RIGHT_ARROW, "\u{f703}", 0),
            segmented(&["新しい", "企画"], 1)
        );
        // 2 番目の文節の候補だけが並ぶ。先頭の文節は変わらない。
        let second = key(KEY_SPACE, " ", 0);
        assert_eq!(second.preedit, "新しい規格");
        assert_eq!(second.selected, (3, 2));
        assert_eq!(second.candidates[..2], ["企画", "規格"]);
        assert_eq!(second.candidate, 1);
        assert!(second.candidates.iter().all(|one| !one.contains('!')));
        // 末尾の文節の右は、先頭の文節である。候補の一覧は消える。
        assert_eq!(
            key(KEY_RIGHT_ARROW, "\u{f703}", 0),
            segmented(&["新しい", "規格"], 0)
        );
        assert_eq!(key(KEY_RETURN, "\r", 0), committed("新しい規格"));
    }

    #[test]
    fn model_converts_again_when_a_segment_is_resized() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        assert_eq!(
            handle.convert(&model, "kyouhaishaniiku"),
            segmented(&["今日歯医者に", "行く"], 0)
        );
        let shorten = || handle.key_with(model.0, KEY_LEFT_ARROW, "\u{f702}", FLAG_SHIFT);
        assert_eq!(shorten(), segmented(&["今日歯医者", "に", "行く"], 0));
        shorten();
        shorten();
        assert_eq!(shorten(), segmented(&["今日は", "医者に", "行く"], 0));

        let handle = Handle::new();
        assert_eq!(
            handle.convert(&model, "karitukusukide"),
            segmented(&["狩り尽く", "好きで"], 0)
        );
        assert_eq!(
            handle.key_with(model.0, KEY_RIGHT_ARROW, "\u{f703}", FLAG_SHIFT),
            segmented(&["狩り尽くす", "気で"], 0)
        );
    }

    #[test]
    fn model_does_not_add_marks_that_were_not_typed() {
        let model = LoadedModel::new();
        // model は「元気です。」を返す。
        assert_eq!(
            Handle::new().convert(&model, "genkidesu"),
            converted("元気です")
        );
        assert_eq!(
            Handle::new().convert(&model, "genkidesu."),
            converted("元気です。")
        );
    }

    #[test]
    fn model_candidates_keep_the_digits_in_the_reading() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        handle.convert(&model, "100enn");
        let second = handle.key_with(model.0, KEY_SPACE, " ", 0);
        let candidates = second.candidates;
        assert_eq!(candidates[0], "100円");
        assert!(candidates.contains(&"100えん".to_owned()), "{candidates:?}");
        // 末尾は、変換で表示した表記を全角にした候補である。ほかの候補は、読みの数字をそのまま持つ。
        let (last, others) = candidates.split_last().unwrap();
        assert_eq!(last, "１００円");
        assert_eq!(second.descriptions.last().unwrap(), "全角");
        assert!(others.iter().all(|candidate| candidate.contains("100")));
    }

    #[test]
    fn model_forgets_the_text_deleted_with_backspace() {
        let model = LoadedModel::new();
        let handle = Handle::new();
        // 「機能」を確定してから、backspace を 2 回、入力先の app に渡す。
        handle.convert(&model, "atarasiigamennnituikasuru");
        handle.key(KEY_RETURN, "\r", 0);
        handle.convert(&model, "kinou");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("機能"));
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        for _ in 0..12 {
            assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), passed());
        }
        assert_eq!(handle.convert(&model, "kinou"), converted("昨日"));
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
                        Just(KEY_TAB),
                        Just(KEY_DELETE),
                        Just(KEY_ESCAPE),
                        Just(KEY_LEFT_ARROW),
                        Just(KEY_RIGHT_ARROW),
                        any::<u16>(),
                    ],
                    prop_oneof![3 => "[!-~]", 1 => "[^\\x00]{0,3}"],
                    prop_oneof![4 => Just(0u32), 1 => Just(FLAG_SHIFT), 1 => any::<u32>()],
                ),
                0..60,
            )
        ) {
            let handle = Handle::new();
            let mut preedit = String::new();
            let mut selected_before = (0, 0);
            for (key_code, text, modifiers) in keys {
                let response = handle.key(key_code, &text, modifiers);
                let length = response.preedit.encode_utf16().count();
                prop_assert!(response.cursor as usize <= length);
                let (start, selected) = response.selected;
                prop_assert!((start + selected) as usize <= length);
                if response.candidate < 0 {
                    // 選ばれている候補が無いのは、候補の一覧を表示していないときと、入力中に予測の候補を表示しているときである。
                    prop_assert_eq!(response.candidate, -1);
                    prop_assert!(response.candidates.is_empty() || selected == 0);
                } else {
                    // 選ばれている候補が、選ばれている文節に表示されている。
                    let units: Vec<u16> = response.preedit.encode_utf16().collect();
                    let shown = String::from_utf16_lossy(&units[start as usize..(start + selected) as usize]);
                    prop_assert_eq!(&response.candidates[response.candidate as usize], &shown);
                }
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
                if response.selected != selected_before && !response.preedit.is_empty() {
                    // 選ばれている文節が変わると、文字が同じでも設定し直す。
                    prop_assert!(response.update_preedit);
                }
                selected_before = response.selected;
                preedit = response.preedit;
            }
        }
    }

    /// test ごとの、空の dir。値を捨てると、dir を消す。
    struct LearningDir(std::path::PathBuf);

    impl LearningDir {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("yoshina-ffi-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            LearningDir(path)
        }
    }

    impl Drop for LearningDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn model_shows_the_chosen_surface_where_it_is_about_as_natural() {
        let model = LoadedModel::new();
        let dir = LearningDir::new("chosen");
        let handle = Handle::learning_in(&dir.0);
        let space = || handle.key_with(model.0, KEY_SPACE, " ", 0);
        let enter = || handle.key_with(model.0, KEY_RETURN, "\r", 0);

        // 「きのう」の「昨日」を、3 番目の候補の「機能」に替えて確定する。
        assert_eq!(handle.convert(&model, "kinou"), converted("昨日"));
        space();
        assert_eq!(space().preedit, "機能");
        assert_eq!(enter(), committed("機能"));
        // 直前の文に「機能」があると、model が「機能」を作る。学習を確かめるために、直前の文を空にする。
        handle.clear_context();

        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));
        // 2 番目の候補は、model が作った表記である。
        let listed = space();
        assert_eq!(listed.preedit, "昨日");
        assert_eq!(listed.candidates[..2], ["機能", "昨日"]);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);

        // 読みの中のほかの語から、「昨日」が合うと分かる場面では、替えない。
        assert_eq!(
            handle.convert(&model, "kinounoyoru"),
            segmented(&["昨日の", "夜"], 0)
        );
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        // 確率が近い場面では、ほかの読みでも替える。
        assert_eq!(
            handle.convert(&model, "kinoutuikasita").preedit,
            "機能追加した"
        );
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);

        // 覚えた内容は、file から読み直せる。
        let reopened = Handle::learning_in(&dir.0);
        assert_eq!(reopened.convert(&model, "kinou"), converted("機能"));
    }

    #[test]
    fn model_learns_the_surface_committed_by_switching_the_input_source() {
        let model = LoadedModel::new();
        let dir = LearningDir::new("switched");
        let handle = Handle::learning_in(&dir.0);
        assert_eq!(handle.convert(&model, "kinou"), converted("昨日"));
        for _ in 0..2 {
            handle.key_with(model.0, KEY_SPACE, " ", 0);
        }
        let response =
            seen(unsafe { yoshina_session_commit(handle.session(), model.0, handle.context) });
        assert_eq!(response, committed("機能"));
        handle.reopen();
        handle.clear_context();
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));
    }

    #[test]
    fn settle_writes_the_last_commit_to_the_file() {
        let dir = LearningDir::new("settled");
        let handle = Handle::learning_in(&dir.0);
        handle.type_keys("arigatou");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("ありがとう"));
        // 確定の直後は、ユーザーが消すかもしれないので、まだ書かない。
        assert!(
            Handle::learning_in(&dir.0)
                .type_keys("ari")
                .candidates
                .is_empty()
        );
        unsafe { yoshina_context_settle(handle.context) };
        assert_eq!(
            Handle::learning_in(&dir.0).type_keys("ari").candidates,
            ["ありがとう"]
        );
    }

    #[test]
    fn model_forgets_the_surface_changed_back_or_erased() {
        let model = LoadedModel::new();
        let dir = LearningDir::new("forgotten");
        let handle = Handle::learning_in(&dir.0);
        let space = || handle.key_with(model.0, KEY_SPACE, " ", 0);
        let enter = || handle.key_with(model.0, KEY_RETURN, "\r", 0);
        let learn = || {
            handle.clear_context();
            handle.convert(&model, "kinou");
            space();
            assert_eq!(space().preedit, "機能");
            assert_eq!(enter(), committed("機能"));
            handle.clear_context();
        };

        // 学習で替えた「機能」を、「昨日」に戻して確定する。
        learn();
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));
        assert_eq!(space().preedit, "昨日");
        assert_eq!(enter(), committed("昨日"));
        handle.clear_context();
        assert_eq!(handle.convert(&model, "kinou"), converted("昨日"));
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);

        // 学習で替えた「機能」を、そのまま確定して、backspace で消す。
        learn();
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));
        assert_eq!(enter(), committed("機能"));
        assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), passed());
        assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), passed());
        assert_eq!(handle.convert(&model, "kinou"), converted("昨日"));
    }

    #[test]
    fn model_shows_the_english_spelling_chosen_for_a_katakana_word() {
        let model = LoadedModel::new();
        let dir = LearningDir::new("english");
        let handle = Handle::learning_in(&dir.0);
        let space = || handle.key_with(model.0, KEY_SPACE, " ", 0);
        let enter = || handle.key_with(model.0, KEY_RETURN, "\r", 0);

        assert_eq!(handle.convert(&model, "komitto"), converted("コミット"));
        assert_eq!(space().preedit, "commit");
        assert_eq!(enter(), committed("commit"));
        handle.clear_context();
        assert_eq!(handle.convert(&model, "komitto"), converted("commit"));
        assert_eq!(enter(), committed("commit"));
        handle.clear_context();
        assert_eq!(
            handle.convert(&model, "komittomesse-jiwo").preedit,
            "コミットメッセージを"
        );
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        assert_eq!(
            handle.convert(&model, "atarasiikomitto").preedit,
            "新しい commit"
        );
    }

    #[test]
    fn context_opened_in_a_dir_records_the_commits_there() {
        let dir = LearningDir::new("record");
        let handle = Handle::learning_in(&dir.0);
        handle.type_keys("desu");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("です"));
        let records: Vec<String> = std::fs::read_dir(&dir.0)
            .unwrap()
            .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        assert_eq!(records.len(), 1);
        assert!(records[0].ends_with("\t\tです\t\t\tです\n"), "{records:?}");
    }

    #[test]
    fn model_lists_the_surface_converted_without_the_context() {
        // 直前の文に「機能」があると、model は「きのう」を「機能」にして、「昨日」を候補に出さない。
        let model = LoadedModel::new();
        let handle = Handle::new();
        handle.convert(&model, "kinou");
        handle.key_with(model.0, KEY_SPACE, " ", 0);
        assert_eq!(handle.key_with(model.0, KEY_SPACE, " ", 0).preedit, "機能");
        assert_eq!(
            handle.key_with(model.0, KEY_RETURN, "\r", 0),
            committed("機能")
        );
        assert_eq!(handle.convert(&model, "kinou"), converted("機能"));
        let listed = handle.key_with(model.0, KEY_SPACE, " ", 0);
        assert_eq!(listed.preedit, "昨日");
        assert_eq!(listed.candidates[..2], ["機能", "昨日"]);
    }

    #[test]
    fn model_keeps_the_chosen_surface_erased_right_after_the_commit() {
        let model = LoadedModel::new();
        let dir = LearningDir::new("erased");
        let handle = Handle::learning_in(&dir.0);
        // 「いい」を「良い」に替えて確定して、backspace で消す。
        assert_eq!(handle.convert(&model, "ii"), converted("いい"));
        let mut shown = String::new();
        for _ in 0..8 {
            shown = handle.key_with(model.0, KEY_SPACE, " ", 0).preedit;
            if shown == "良い" {
                break;
            }
        }
        assert_eq!(shown, "良い");
        assert_eq!(
            handle.key_with(model.0, KEY_RETURN, "\r", 0),
            committed("良い")
        );
        assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), passed());
        assert_eq!(handle.key(KEY_DELETE, "\u{7f}", 0), passed());
        // 自分で選んだ表記は、消しても覚えている。
        assert_eq!(handle.convert(&model, "ii"), converted("良い"));
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        handle.key(KEY_ESCAPE, "\u{1b}", 0);
        assert_eq!(handle.convert(&model, "iikanji").preedit, "良い感じ");
    }

    /// 入力中の表示。読みの下に、予測の候補を表示している。どの候補も選ばれていない。
    fn predicting(preedit: &str, cursor: u32, candidates: &[&str]) -> Seen {
        Seen {
            candidates: candidates.iter().map(|&c| c.to_owned()).collect(),
            descriptions: vec![String::new(); candidates.len()],
            ..shown(preedit, cursor)
        }
    }

    /// 予測の候補を選んでいる間の表示。`index` の位置の候補が選ばれている。
    fn choosing(candidates: &[&str], index: usize) -> Seen {
        Seen {
            candidates: candidates.iter().map(|&c| c.to_owned()).collect(),
            descriptions: vec![String::new(); candidates.len()],
            candidate: index as i32,
            ..converted(candidates[index])
        }
    }

    #[test]
    fn handle_key_tab_chooses_a_prediction_from_the_committed_readings() {
        let handle = Handle::new();
        handle.type_keys("arigatou");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("ありがとう"));
        handle.type_keys("yorosiku");
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("よろしく"));

        // 入力中は、どの候補も選ばれていない。予測の候補には、説明が付かない。
        assert_eq!(
            handle.type_keys("ar"),
            predicting("あｒ", 2, &["ありがとう"])
        );
        let tab = || handle.key(KEY_TAB, "\t", 0);
        assert_eq!(tab(), choosing(&["ありがとう"], 0));
        // 候補が 1 つのときは、次の候補も、前の候補も、同じ候補である。表示が変わらないので、設定し直さない。
        let same = Seen {
            update_preedit: false,
            ..choosing(&["ありがとう"], 0)
        };
        assert_eq!(tab(), same);
        assert_eq!(handle.key(KEY_TAB, "\u{19}", FLAG_SHIFT), same);
        // esc で、打った読みに戻る。
        assert_eq!(
            handle.key(KEY_ESCAPE, "\u{1b}", 0),
            predicting("あｒ", 2, &["ありがとう"])
        );
        assert_eq!(
            handle.key(KEY_DOWN_ARROW, "\u{f701}", 0),
            choosing(&["ありがとう"], 0)
        );
        assert_eq!(handle.key(KEY_RETURN, "\r", 0), committed("ありがとう"));
        // 読みが空のときの tab は、入力先の app に渡す。
        assert_eq!(tab(), passed());
    }

    #[test]
    fn commit_commits_the_chosen_prediction() {
        let handle = Handle::new();
        handle.type_keys("arigatou");
        handle.key(KEY_RETURN, "\r", 0);
        handle.type_keys("ari");
        handle.key(KEY_TAB, "\t", 0);
        // 入力ソースが切り替わると、選ばれている候補を確定する。
        assert_eq!(handle.commit(), committed("ありがとう"));
    }

    #[test]
    fn model_predicts_the_committed_whole_and_segments_and_loads_them_again() {
        let model = LoadedModel::new();
        let dir = LearningDir::new("predicted");
        let handle = Handle::learning_in(&dir.0);
        assert_eq!(
            handle.convert(&model, "atarasiikikaku"),
            segmented(&["新しい", "企画"], 0)
        );
        assert_eq!(
            handle.key_with(model.0, KEY_RETURN, "\r", 0),
            committed("新しい企画")
        );
        assert_eq!(
            handle.type_keys("ata"),
            predicting("あた", 2, &["新しい", "新しい企画"])
        );
        let tab = || handle.key_with(model.0, KEY_TAB, "\t", 0);
        assert_eq!(tab(), choosing(&["新しい", "新しい企画"], 0));
        assert_eq!(tab(), choosing(&["新しい", "新しい企画"], 1));
        assert_eq!(
            handle.key_with(model.0, KEY_RETURN, "\r", 0),
            committed("新しい企画")
        );
        // 「きｋ」は、「きか」で始まる読みを探す。space は、打った読みを変換する。
        assert_eq!(handle.type_keys("kik"), predicting("きｋ", 2, &["企画"]));
        assert_eq!(handle.type_keys("a"), shown("きか", 2));
        handle.type_keys("ku");
        assert_eq!(
            handle.key_with(model.0, KEY_SPACE, " ", 0),
            converted("企画")
        );
        assert_eq!(
            handle.key_with(model.0, KEY_RETURN, "\r", 0),
            committed("企画")
        );
        // 確定した組は、次の key を処理するときに、file に足す。
        handle.type_keys("a");
        drop(handle);

        // 組は、file から読み直せる。選んで確定した「新しい企画」が、先に並ぶ。
        let reopened = Handle::learning_in(&dir.0);
        assert_eq!(
            reopened.type_keys("ata"),
            predicting("あた", 2, &["新しい企画", "新しい"])
        );
    }
}
