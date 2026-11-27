//! 試験用の偽の Yosys。`-p <スクリプト>` の最後の `write_json "<パス>"` の場所に、環境変数 `FAKE_YOSYS_JSON` の中身を書く
//! （`<パス>.pre` には `FAKE_YOSYS_PRE`。無ければ最小の JSON）。壊れた JSON を返す Yosys の代わりに使う。
//!
//! - `FAKE_YOSYS_JSON` が無ければ、途中で切れた JSON `{ "modules": ` を書く。
//! - `FAKE_YOSYS_SLEEP=<秒>` なら、その間眠ってから動く（固まった Yosys の代わり。時間切れの試験用）。
//! - 入力のパスに `sleepy` を含むと 5 秒眠る。
//! - `FAKE_YOSYS_FAIL=1` なら、何も書かずに標準エラーへ出して終了コード 1。

fn main() {
    if let Some(secs) = std::env::var("FAKE_YOSYS_SLEEP").ok().and_then(|v| v.parse::<f64>().ok()) {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs));
    }
    if std::env::var_os("FAKE_YOSYS_FAIL").is_some() {
        eprintln!("ERROR: fake yosys failing on purpose");
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().collect();
    let script = args
        .iter()
        .position(|a| a == "-p")
        .and_then(|i| args.get(i + 1))
        .cloned()
        .unwrap_or_default();
    // 入力に `sleepy` の付くファイルがあれば眠る（環境変数を使えない、同じプロセスの並行する試験用）
    if script.contains("sleepy") {
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
    let path = script
        .rsplit("write_json \"")
        .next()
        .and_then(|r| r.split('"').next())
        .unwrap_or("");
    if path.is_empty() {
        eprintln!("fake yosys: no write_json in the script");
        std::process::exit(2);
    }
    let main = std::env::var("FAKE_YOSYS_JSON").unwrap_or_else(|_| "{ \"modules\": ".to_string());
    let pre = std::env::var("FAKE_YOSYS_PRE").unwrap_or_else(|_| {
        "{\"modules\":{\"top\":{\"ports\":{},\"cells\":{},\"netnames\":{}}}}".to_string()
    });
    let _ = std::fs::write(path, main);
    let _ = std::fs::write(format!("{path}.pre"), pre);
}
