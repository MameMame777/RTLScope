//! 外部の道具（Yosys・dot）を探して起動する共通の部品。
//!
//! `CreateProcess` は PATHEXT を見ないので、拡張子は自分で補う。探し方の作りを Yosys と dot で揃えるため、
//! ここに 1 つだけ置く。

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// 拡張子を順に試して、`name` という道具を PATH から探す。
/// `CreateProcess` は PATHEXT を見ないので、拡張子は自分で補う。
pub(crate) fn find_in_path(name: &str) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for dir in dirs {
        for ext in ["exe", "cmd", "bat", ""] {
            let candidate = if ext.is_empty() {
                dir.join(name)
            } else {
                dir.join(format!("{name}.{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// 指定（パスか PATH 上の名前）を実在するファイルにする。
pub(crate) fn resolve(spec: &Path) -> Option<PathBuf> {
    if spec.is_file() {
        return Some(spec.to_path_buf());
    }
    let has_dir = spec.components().count() > 1;
    if has_dir {
        // 拡張子の補い（`C:\tools\yosys` → `yosys.exe`）
        for ext in ["exe", "cmd", "bat"] {
            let mut s: OsString = spec.as_os_str().to_owned();
            s.push(format!(".{ext}"));
            let p = PathBuf::from(s);
            if p.is_file() {
                return Some(p);
            }
        }
        None
    } else {
        find_in_path(&spec.to_string_lossy())
    }
}

/// 見つけた道具を起動するコマンド。
///
/// .bat/.cmd は実行形式ではない。`cmd /C` で包むと引用符の扱いが崩れる（空白を含むパス、`/` 区切りの相対パス、
/// 引数の `"` が壊れた）ので包まず、標準ライブラリがバッチファイルを `cmd.exe` 経由で安全に起動するのに任せる。
/// 空白を含むパス・`/` 区切りや `./` の相対パスでも通ることは、`tests/errors.rs` の `.cmd` の試験で確かめている。
pub(crate) fn command_for(tool: &Path) -> Command {
    let mut cmd = Command::new(tool);
    // Windows の GUI アプリから起こしても、黒いコンソールの窓を出さない（標準出力・標準エラーは今までどおり取れる）
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// `output_with_timeout` が返す、起動できなかった・期限を過ぎた、のどちらか。
pub(crate) enum RunError {
    Spawn(std::io::Error),
    Timeout,
}

/// コマンドを走らせて出力を集める。`timeout` が `None` なら終わるまで待つ（`Command::output` と同じ）。
/// 期限を過ぎたら kill して終わりを待ち（孤児を残さない）、`Timeout` を返す。
/// 標準出力・標準エラーは別のスレッドで読む（大きな出力で詰まらないように。dot の時間切れ `fsm::render_svg_with` と同じ作り）。
/// `.bat` / `.cmd` は `cmd.exe` 経由なので kill が届くのは `cmd` だけで、その先の子は残りうる。
pub(crate) fn output_with_timeout(cmd: &mut Command, timeout: Option<Duration>) -> Result<Output, RunError> {
    let Some(timeout) = timeout else {
        return cmd.output().map_err(RunError::Spawn);
    };
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(RunError::Spawn)?;
    fn collect(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    }
    let out_t = collect(child.stdout.take());
    let err_t = collect(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Spawn(e));
            }
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            // 終わるのを待つ（待たないと、終了した子が回収されずに残る）。読み取りスレッドは、孫が管を握っていると終わらないので待たない
            let _ = child.wait();
            return Err(RunError::Timeout);
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Ok(Output {
        status,
        stdout: out_t.join().unwrap_or_default(),
        stderr: err_t.join().unwrap_or_default(),
    })
}
