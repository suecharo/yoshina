//! yoshina が memory に持つものの大きさを測る。
//!
//! 測るのは、Rust の code が確保した memory（heap）である。確保した byte の数を、段階ごとに表示する。
//! 「残る」は、段階が終わった後も持ち続ける大きさで、「最大」は、段階の途中で一時的に使った大きさである。
//! macOS の IME の app が使う memory（AppKit、InputMethodKit）と、program の code の大きさは入らない。

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use yoshina_core::candidate::{Target, shown_candidates};
use yoshina_core::convert::{CANDIDATE_COUNT, convert};
use yoshina_core::model::NoModel;
use yoshina_zenz::{Zenz, default_model_path};

/// 確保した byte の数を数える allocator。
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn add(size: usize) {
    let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
    PEAK.fetch_max(live, Ordering::Relaxed);
}

// SAFETY: 確保と解放は `System` に任せ、byte の数だけを数える。
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        add(layout.size());
        // SAFETY: 呼ぶ側が、`layout` の条件を守っている。
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: `ptr` は、同じ `layout` で `System` が確保した memory である。
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        add(new_size);
        // SAFETY: `ptr` は、同じ `layout` で `System` が確保した memory である。
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// `step` を実行して、残った大きさと、途中の最大の大きさを表示する。
fn measure<T>(name: &str, step: impl FnOnce() -> T) -> T {
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let value = step();
    let after = LIVE.load(Ordering::Relaxed);
    let peak = PEAK.load(Ordering::Relaxed);
    let mb = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    println!(
        "{name}\t残る {:.2} MB\t最大 {:.2} MB",
        mb(after.saturating_sub(before)),
        mb(peak.saturating_sub(before))
    );
    value
}

/// 読みの全体を 1 つの文節として、候補の一覧を作る。
fn whole<'a>(reading: &'a str, first: &'a str) -> Target<'a> {
    Target {
        context: "",
        reading,
        typed: reading,
        first,
        model: first,
        left: "",
        right: "",
    }
}

fn main() {
    let path = default_model_path();
    let mut zenz = measure("model を読み込む", || {
        Zenz::load(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    });
    // 表は、カタカナの語がある候補の一覧を、最初に作るときに作られる。
    measure(
        "カタカナの語と英語のつづりの表を作る",
        || {
            shown_candidates(
                &mut NoModel,
                whole("こみっと", "コミット"),
                CANDIDATE_COUNT,
                None,
            );
        },
    );
    let reading = "あたらしいきかくのしりょうをかくにんしてください";
    let surface = measure("24 文字の読みを変換する", || {
        convert(&mut zenz, "", reading)
    });
    measure("24 文字の読みの候補の一覧を作る", || {
        shown_candidates(&mut zenz, whole(reading, &surface), CANDIDATE_COUNT, None)
    });
}
