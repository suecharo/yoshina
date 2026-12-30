//! `yoshina` の command の、model を使わない部分の test。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// test ごとの、学習の data を置く dir。値を捨てると、dir を消す。
struct LearningDir(PathBuf);

impl LearningDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("yoshina-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        LearningDir(dir)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        yoshina()
            .args(args)
            .env("YOSHINA_LEARNING_DIR", &self.0)
            .output()
            .unwrap()
    }
}

impl Drop for LearningDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn yoshina() -> Command {
    Command::new(env!("CARGO_BIN_EXE_yoshina"))
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

/// 3 日分の確定の記録。
fn three_days(name: &str) -> LearningDir {
    let dir = LearningDir::new(name);
    dir.write("2026-12-31.tsv", "C\t1\t\tきのう\t昨日\t昨日\t機能\n");
    dir.write(
        "2027-01-05.tsv",
        "C\t2\t\tきのう\t昨日\t昨日\t昨日\nX\t3\t2\n",
    );
    dir.write("2027-01-10.tsv", "C\t4\t\tはい\t\t\tはい\n");
    dir.write("learned.tsv", "1\tP\t昨日\t機能\t1\n");
    dir
}

#[test]
fn eval_records_counts_the_commits_without_showing_the_words() {
    let dir = three_days("counts");
    let output = dir.run(&["eval", "records"]);
    assert!(output.status.success());
    let text = stdout(&output);
    for line in [
        "確定の記録の行: 4",
        "確定: 3",
        "変換して確定した: 2",
        "  変換で表示した表記のまま確定した: 1 (50.0%)",
        "  候補から選び直して確定した: 1 (50.0%)",
        "変換せずに確定した: 1（直後に文字を消した: 0）",
    ] {
        assert!(text.lines().any(|shown| shown == line), "{line}\n{text}");
    }
    assert!(!text.contains("機能") && !text.contains("きのう"), "{text}");
}

#[test]
fn eval_records_shows_the_words_only_with_outputs() {
    let dir = three_days("outputs");
    let text = stdout(&dir.run(&["eval", "records", "--outputs"]));
    assert!(text.contains("1\tきのう\t昨日\t機能"), "{text}");
}

#[test]
fn eval_records_since_counts_the_day_and_the_days_after() {
    let dir = three_days("since");
    for (since, lines) in [
        ("2026-12-31", 4),
        ("2027-01-05", 3),
        ("2027-01-06", 1),
        ("2027-01-11", 0),
    ] {
        let text = stdout(&dir.run(&["eval", "records", "--since", since]));
        let first = format!("確定の記録の行: {lines}");
        assert_eq!(text.lines().next(), Some(first.as_str()), "{since}");
    }
}

#[test]
fn eval_records_since_rejects_a_date_in_another_form() {
    let dir = three_days("form");
    for since in ["2027-1-5", "2027-02-29", "きのう"] {
        let output = dir.run(&["eval", "records", "--since", since]);
        assert!(!output.status.success(), "{since}");
        assert_eq!(stdout(&output), "");
        assert!(stderr(&output).contains("--since"), "{since}");
    }
}

/// `input` を標準入力に渡して、実行する。
fn run_with_input(args: &[&str], input: &str) -> Output {
    let mut child = yoshina()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn segments_splits_each_line_of_the_standard_input() {
    let output = run_with_input(
        &["segments"],
        "あたらしいきかく\t新しい企画\n\nきのう\t昨日\n",
    );
    assert!(output.status.success());
    // 空の行は、飛ばす。
    assert_eq!(
        stdout(&output),
        "あたらしい\t新しい\tきかく\t企画\nきのう\t昨日\n"
    );
    let output = run_with_input(&["segments"], "きのう\n");
    assert!(!output.status.success());
    assert!(stderr(&output).contains("1 行目"));
}

#[test]
fn output_closed_before_the_end_is_an_error_without_a_panic() {
    let mut child = yoshina()
        .arg("segments")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    // 入力を読む側が先に終わると、書けないことがある。
    let _ = child
        .stdin
        .take()
        .unwrap()
        .write_all("きのう\t昨日\n".repeat(10).as_bytes());
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(!stderr(&output).contains("panicked"), "{}", stderr(&output));
}

#[test]
fn unknown_arguments_show_the_usage_and_fail() {
    for args in [
        &[][..],
        &["convert"],
        &["eval"],
        &["eval", "records", "余分"],
        &["convert", "--today"],
        &["convert", "--help"],
    ] {
        let output = yoshina().args(args).output().unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(stderr(&output).contains("使い方:"), "{args:?}");
    }
}
