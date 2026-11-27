//! 試験用の偽の dot。`dot -Tsvg` と同じく標準入力から dot の文字列を読んで、標準出力に SVG を出す。
//!
//! 動きは、環境変数 `FAKE_DOT_MODE` か、標準入力に含まれる印で変える：
//! - `sleep`（入力に `FAKE_SLEEP`）：固まった dot の代わり。自分のプロセス番号を `FAKE_DOT_PIDFILE`
//!   （入力に `PIDFILE=<パス>` があればそのパス）に書いてから、長く眠る（時間切れで kill されるはず）。
//! - `fail`（入力に `FAKE_FAIL`）：エラーメッセージを標準エラーに出して終了コード 3。
//! - それ以外：空の SVG を出す。

use std::io::Read;

fn main() {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let mode = std::env::var("FAKE_DOT_MODE").unwrap_or_default();
    if mode == "sleep" || input.contains("FAKE_SLEEP") {
        let path = input
            .split("PIDFILE=")
            .nth(1)
            .map(|r| r.lines().next().unwrap_or("").trim().to_string())
            .or_else(|| std::env::var("FAKE_DOT_PIDFILE").ok());
        if let Some(p) = path {
            let _ = std::fs::write(p, std::process::id().to_string());
        }
        std::thread::sleep(std::time::Duration::from_secs(600));
        return;
    }
    if mode == "fail" || input.contains("FAKE_FAIL") {
        eprintln!("fake dot: failing on purpose");
        std::process::exit(3);
    }
    print!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"/>");
}
