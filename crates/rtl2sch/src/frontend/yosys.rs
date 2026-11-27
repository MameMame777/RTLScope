//! Yosys を外部プロセスとして呼び、JSON を `Netlist` にするフロントエンド。
//!
//! - `script()`：Yosys に渡すスクリプト（各コマンドを入れる理由つき）
//! - `locate()`：Yosys の探し方
//! - `YosysFrontend`：起動して JSON を読む
//! - `netlist_from_json()`：Yosys を起動せず、既にある 2 つの JSON から作る（試験・組み込み用）

mod build;
mod json;
mod order;
mod owner;
mod pre;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use std::sync::atomic::{AtomicU64, Ordering};

use super::Frontend;
use crate::Error;
use crate::netlist::{DesignInfo, Netlist};
use crate::tool::{RunError, command_for, find_in_path, output_with_timeout, resolve};

pub use order::packages_first;
pub use pre::PreInfo;

/// Yosys に渡すスクリプトの組み立て。`json` は 2 回目の `write_json` の出力先で、
/// flatten 前の JSON はその横に `<json>.pre` として書く。
///
/// パスは `/` 区切りにして引用符で囲む。Yosys のスクリプトでは `\` が escape になりうるし、
/// Windows の絶対パスや空白入りのパスもそのまま渡せるようにするため。
pub fn script(files: &[PathBuf], top: &str, json: &Path) -> String {
    script_with(files, &[], top, json)
}

/// `script` に、`` `include `` を探すフォルダ（`read_verilog -sv -I "dir"`）を足したもの。
/// `includes` が空なら `script` と 1 バイトも変わらない。
pub fn script_with(files: &[PathBuf], includes: &[PathBuf], top: &str, json: &Path) -> String {
    let reads = read_commands(files, includes);
    let mut pre = json.as_os_str().to_owned();
    pre.push(".pre");
    let steps = [
        // SystemVerilog として読む（logic・always_ff・enum・typedef を通すため）
        reads.join("; "),
        // top を決め、使われないモジュールを捨てる
        format!("hierarchy -top {top}"),
        // always ブロックを FF・MUX・比較などのセルに落とす
        "proc".to_string(),
        // flatten 前の姿を保存する。flatten で階層が消えると、サブモジュールのポート名
        // （レジスタ名の候補から外す）・enum の名前・func 属性の引き当てができなくなる
        format!("write_json {}", quote(Path::new(&pre))),
        // 階層をなくして 1 枚の回路図にする
        "flatten".to_string(),
        // flatten で持ち込まれた定数の畳み込みと、使われないセル・配線の掃除（推測を含む）。
        // 確かめたこと：この 2 行を外しても、手元の Yosys 0.66 では mac_pipe・axis_proc と試験用の小さな RTL 3 つ
        // （組み合わせループ・メモリ・ラッチなどを含む）の出力 JSON が 1 バイトも変わらない。後ろの `opt` が
        // 同じ掃除をするためで、この例では効いていない。
        // 入れてある理由は推測：Yosys の標準の流れ（proc の後に opt_expr と opt_clean）に合わせ、`opt -nodffe -nosdff` が
        // 受け取る回路を flatten 直後の余分なセルが無い形にして、Python 版と同じ結果を保つため
        "opt_expr; opt_clean".to_string(),
        // CE・同期リセットを FF に畳み込まない。MUX のまま残して、制御と data を区別できるようにする
        "opt -nodffe -nosdff".to_string(),
        // enum 型のレジスタを FSM として扱う。これが無いと Yosys の自動判定が FSM を見逃す
        // （axis_proc で実際に見逃した）
        r#"setattr -set fsm_encoding "auto" a:enum_type"#.to_string(),
        // $fsm セルを残し（-nomap）、状態の符号化は変えない（-norecode）。
        // 符号化が変わると、enum 名と符号の対応が崩れる
        "fsm -nomap -norecode".to_string(),
        // メモリを $mem_v2 セルのまま残す（フリップフロップの配列に展開しない）
        "memory -nomap".to_string(),
        // 値が x の入力を持つ MUX を除く。CE 付き FF に変換された後に残る
        "opt -mux_undef".to_string(),
        // 最後の掃除（推測を含む）。fsm・memory・opt -mux_undef が置き換えた後に残る、使われないセルと配線を消す。
        // 確かめたこと：これを外しても、上と同じ 5 つの設計で出力 JSON は変わらない。
        // 推測：設計によっては、-mux_undef で外した MUX の入力などが残り、段数表に出ない孤立したセルが
        // 図に載るのを防ぐ。今の例では起きないので、効く場面は確かめていない
        "opt_clean".to_string(),
        format!("write_json {}", quote(json)),
    ];
    steps.join("; ")
}

/// 入力ごとの `read_verilog`。include のフォルダは全部の読み込みに付ける
/// （Yosys の `-I` は、そのコマンドの読み込みにだけ効くため）。
///
/// include のフォルダは引用しない。Yosys 0.66 は `-I "dir"` の引用符を外さず、引用符ごとの名前のフォルダを探して
/// 見つけられない（手元で確かめた。引用しない `-I dir` と `-Idir` は通る）。そのため空白を含むフォルダは渡せず、
/// `validate_include_dir` が起動の前に断る
fn read_commands(files: &[PathBuf], includes: &[PathBuf]) -> Vec<String> {
    let flags: String = includes
        .iter()
        .map(|d| {
            let s = d.to_string_lossy().replace('\\', "/");
            let s = s.strip_prefix("//?/").unwrap_or(&s).to_string();
            format!(" -I {s}")
        })
        .collect();
    files.iter().map(|f| format!("read_verilog -sv{flags} {}", quote(f))).collect()
}

fn quote(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    // canonicalize が返す `\\?\` 接頭辞は Yosys が開けない
    let s = s.strip_prefix("//?/").unwrap_or(&s);
    format!("\"{s}\"")
}

/// Yosys のスクリプトに入れてよい `top` か。
///
/// `hierarchy -top <top>` は引用せずに入れるので、スクリプトの区切り・引用・コメントになる文字
/// （空白・`;`・`"`・`'`・`#`・制御文字）と、オプションに見える先頭の `-` は断る。
/// 通すもの：英数字・`_`・`$`・`.`・`\`・`=`・`:` など。Yosys が作るパラメータ化したモジュールの名前
/// （`$paramod\mod\W=8` のようなもの）はそのまま通る。通さないもの：空白を含む拡張識別子（SystemVerilog の
/// `\名前 ` の形で、名前の中に空白がある）。引用して渡せば通せるが、Yosys の引用の中の `\` の扱いを確かめられていないので、
/// 安全側に倒して断っている。
pub fn validate_top(top: &str) -> Result<(), Error> {
    let bad = |reason: &str| Error::InvalidTop {
        top: top.to_string(),
        reason: reason.to_string(),
    };
    if top.is_empty() {
        return Err(bad("空です"));
    }
    if top.starts_with('-') {
        return Err(bad("先頭が `-` で、Yosys のオプションに見える"));
    }
    if let Some(c) = top
        .chars()
        .find(|c| c.is_whitespace() || c.is_control() || matches!(c, ';' | '"' | '\'' | '#' | '`'))
    {
        let shown = if c.is_control() || c.is_whitespace() {
            format!("U+{:04X}", c as u32)
        } else {
            format!("`{c}`")
        };
        return Err(bad(&format!("Yosys のスクリプトの区切りや引用になる文字 {shown} を含む")));
    }
    Ok(())
}

/// スクリプトに引用して入れるパスに、引用を破る文字（`"` と、改行などの制御文字）が無いか。
/// 引用の中なら空白・`;`・`#` は安全に通る（ふつうの名前と同じく引用で包む）。
pub fn validate_path(p: &Path) -> Result<(), Error> {
    let s = p.to_string_lossy();
    if let Some(c) = s.chars().find(|&c| c == '"' || c.is_control()) {
        return Err(Error::InvalidPath {
            path: p.to_path_buf(),
            reason: if c == '"' {
                "`\"` を含む".to_string()
            } else {
                format!("制御文字 U+{:04X} を含む", c as u32)
            },
        });
    }
    Ok(())
}

/// include のフォルダとして渡せるか。`validate_path` に加えて、空白と `;`・`#`・`'` を断る
/// （引用せずに渡すので、スクリプトの区切りになる。Yosys が引用符つきの `-I` を受けないため）。
pub fn validate_include_dir(p: &Path) -> Result<(), Error> {
    validate_path(p)?;
    let s = p.to_string_lossy();
    if let Some(c) = s.chars().find(|c| c.is_whitespace() || matches!(c, ';' | '#' | '\'')) {
        return Err(Error::InvalidPath {
            path: p.to_path_buf(),
            reason: format!(
                "include のフォルダに {} を含む（Yosys の -I は引用符つきの名前を受けないので、空白や `;` `#` `'` を含むフォルダは渡せない）",
                if c.is_whitespace() { format!("空白（U+{:04X}）", c as u32) } else { format!("`{c}`") }
            ),
        });
    }
    Ok(())
}

/// Yosys の場所。`--yosys` の指定 → 環境変数 `RTL2SCH_YOSYS` → PATH の `yosys` → `yowasp-yosys` の順。
///
/// 指定されたのに見つからないときは、次の候補に落ちず `None` を返す
/// （設定の誤りを、別の版の Yosys で黙って動かして隠さない）。
pub fn locate(explicit: Option<&Path>) -> Option<PathBuf> {
    locate_or_error(explicit).ok()
}

/// `locate` と同じ探し方で、見つからないときは何をどの順に探したかを `Error` で返す。
pub fn locate_or_error(explicit: Option<&Path>) -> Result<PathBuf, Error> {
    if let Some(p) = explicit {
        return resolve(p).ok_or_else(|| Error::YosysSpecNotFound {
            origin: "--yosys".to_string(),
            path: p.to_path_buf(),
        });
    }
    // 空の環境変数は「指定なし」と同じに扱う
    if let Some(named) = std::env::var_os("RTL2SCH_YOSYS").filter(|v| !v.is_empty()) {
        return resolve(Path::new(&named)).ok_or_else(|| Error::YosysSpecNotFound {
            origin: "環境変数 RTL2SCH_YOSYS".to_string(),
            path: PathBuf::from(named),
        });
    }
    find_in_path("yosys")
        .or_else(|| find_in_path("yowasp-yosys"))
        .ok_or_else(|| Error::YosysNotFound {
            searched: vec![
                "--yosys（指定なし）".to_string(),
                "環境変数 RTL2SCH_YOSYS（未設定）".to_string(),
                "PATH の yosys".to_string(),
                "PATH の yowasp-yosys".to_string(),
            ],
        })
}

/// Yosys を起動して JSON を作り、ネットリストにするフロントエンド。
#[derive(Debug, Clone, Default)]
pub struct YosysFrontend {
    /// Yosys の指定（`--yosys`）。無ければ `locate()` の順に探す
    pub yosys: Option<PathBuf>,
    /// 書き出す JSON の場所（`<…>.netlist.json`。flatten 前は `<…>.netlist.json.pre`）。
    /// 無ければ一時フォルダに書いて、読んだら消す
    pub json_path: Option<PathBuf>,
    /// `` `include `` を探すフォルダ（Yosys の `read_verilog -I`）。`validate_include_dir` を通す（空白入りは不可）。
    /// 相対パスは `work_dir` から見たもの
    pub include_dirs: Vec<PathBuf>,
    /// Yosys を回すときの作業フォルダ。入力ファイルを相対パスで渡すと、部品の `src` 属性も相対パスになる
    /// （アプリがプロジェクトの一番上を指定して、`read_file` でそのまま読める形にするため）。無ければ呼び出し元の作業フォルダ。
    /// 入力・include の相対パスはここから見る
    pub work_dir: Option<PathBuf>,
    /// Yosys を待つ長さ。無ければ終わるまで待つ。過ぎたら Yosys を kill して `Error::YosysTimeout`。
    /// `--top` が無いときの 2 回目の Yosys（候補のモジュール名）にも同じ期限をかける。
    /// CLI は環境変数 `RTL2SCH_YOSYS_TIMEOUT`（秒）があれば `timeout_from_env` で入れる
    pub timeout: Option<Duration>,
}

/// 環境変数 `RTL2SCH_YOSYS_TIMEOUT`（秒。小数可）から期限を作る。無い・読めない・負なら `None`（待ち続ける）。
pub fn timeout_from_env() -> Option<Duration> {
    std::env::var("RTL2SCH_YOSYS_TIMEOUT")
        .ok()
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| Duration::from_secs_f64(s.min(86_400.0)))
}

impl YosysFrontend {
    /// Yosys を回して、書き出した JSON の場所を返す。
    pub fn run(&self, files: &[PathBuf], top: &str, json: &Path) -> Result<(), Error> {
        // 入力の確認は、Yosys の起動より先にする（Yosys の英語のメッセージより、こちらのほうが分かりやすい）
        let from_work = |f: &Path| match &self.work_dir {
            Some(w) => w.join(f),
            None => f.to_path_buf(),
        };
        if let Some(missing) = files.iter().find(|f| !from_work(f).is_file()) {
            return Err(Error::InputNotFound {
                path: missing.clone(),
            });
        }
        // スクリプトに入る文字列は、起動の前に全部確かめる（`;` や改行を含む名前から、別のコマンドが走るのを防ぐ）
        validate_top(top)?;
        for f in files {
            validate_path(f)?;
        }
        for d in &self.include_dirs {
            validate_include_dir(d)?;
        }
        if let Some(w) = &self.work_dir {
            validate_path(w)?;
        }
        validate_path(json)?;
        let tool = locate_or_error(self.yosys.as_deref())?;
        if let Some(dir) = json.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).map_err(|source| Error::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        // `package` を宣言するファイルを先に読ませる（`import` のあるファイルが先だと Yosys が落ちる）
        let files = &packages_first(files, self.work_dir.as_deref());
        let script = script_with(files, &self.include_dirs, top, json);
        let mut cmd = command_for(&tool);
        if let Some(w) = &self.work_dir {
            cmd.current_dir(w);
        }
        cmd.arg("-q").arg("-p").arg(&script).stdin(Stdio::null());
        let output = output_with_timeout(&mut cmd, self.timeout).map_err(|e| match e {
            RunError::Spawn(source) => Error::YosysSpawn {
                tool: tool.clone(),
                source,
            },
            RunError::Timeout => Error::YosysTimeout {
                secs: self.timeout.map_or(0, |t| t.as_secs()),
            },
        })?;
        if !output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            // `hierarchy -top` が top を見つけられなかったときは、文法エラーではなく指定の誤り。
            // Yosys が読んだモジュールの名前を候補に添える（簡易な文字列の走査では、文字列やコメント・
            // `ifdef で無効な側の `module` まで拾うため、Yosys に読ませる）
            if stderr.contains(&format!("Module `{top}' not found")) {
                return Err(Error::MissingModule {
                    top: top.to_string(),
                    found: module_names(&tool, files, json, self)?,
                });
            }
            return Err(Error::YosysFailed {
                status: output.status.to_string(),
                stdout,
                stderr,
            });
        }
        Ok(())
    }
}

impl Frontend for YosysFrontend {
    fn netlist(&self, files: &[PathBuf], top: &str) -> Result<Netlist, Error> {
        self.netlist_with_design(files, top).map(|(nl, _)| nl)
    }

    fn netlist_with_design(&self, files: &[PathBuf], top: &str) -> Result<(Netlist, DesignInfo), Error> {
        match &self.json_path {
            Some(json) => {
                self.run(files, top, json)?;
                netlist_and_design_from_files(json, top)
            }
            None => {
                // 同じプロセスが 2 つの設計を同時に読んでも書き合わず、片方が終わって相手のフォルダを消さないよう、
                // 呼び出しごとに一意にする（プロセス番号だけでは足りない）
                static CALLS: AtomicU64 = AtomicU64::new(0);
                let n = CALLS.fetch_add(1, Ordering::Relaxed);
                let dir = std::env::temp_dir().join(format!("rtl2sch-{}-{n}", std::process::id()));
                let json = dir.join("netlist.json");
                let result = self
                    .run(files, top, &json)
                    .and_then(|()| netlist_and_design_from_files(&json, top));
                // 一時ファイルは結果に関わらず片づける
                let _ = std::fs::remove_dir_all(&dir);
                result
            }
        }
    }
}

/// `--top` が無かったときの候補：Yosys に入力を読ませて（階層の解決の前で止める）、JSON のモジュール名を返す。
/// 2 回目の Yosys が失敗したら、候補は空。
/// 期限を過ぎたときだけ `Err`（`YosysTimeout`）。
fn module_names(tool: &Path, files: &[PathBuf], json: &Path, fe: &YosysFrontend) -> Result<Vec<String>, Error> {
    let mut tmp = json.as_os_str().to_owned();
    tmp.push(".modules.json");
    let tmp = PathBuf::from(tmp);
    let reads = read_commands(files, &fe.include_dirs);
    // JSON の出力は、`proc` で always ブロックをセルにしてからでないと書けない
    let script = format!("{}; proc; write_json {}", reads.join("; "), quote(&tmp));
    let mut cmd = command_for(tool);
    if let Some(w) = &fe.work_dir {
        cmd.current_dir(w);
    }
    cmd.arg("-q").arg("-p").arg(&script).stdin(Stdio::null());
    let ok = match output_with_timeout(&mut cmd, fe.timeout) {
        Ok(o) => o.status.success(),
        Err(RunError::Timeout) => {
            return Err(Error::YosysTimeout {
                secs: fe.timeout.map_or(0, |t| t.as_secs()),
            });
        }
        Err(RunError::Spawn(_)) => false,
    };
    let names = if ok {
        std::fs::read_to_string(&tmp)
            .ok()
            .and_then(|t| serde_json::from_str::<json::YosysJson>(&t).ok())
            .map(|j| {
                j.modules
                    .keys()
                    .map(|k| k.trim_start_matches('\\').to_string())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let _ = std::fs::remove_file(&tmp);
    Ok(names)
}

/// 書き出された `<json>` と `<json>.pre` を読んでネットリストにする。
pub fn netlist_from_files(json: &Path, top: &str) -> Result<Netlist, Error> {
    netlist_and_design_from_files(json, top).map(|(nl, _)| nl)
}

/// `netlist_from_files` に、flatten 前の設計の情報を添えたもの。
pub fn netlist_and_design_from_files(json: &Path, top: &str) -> Result<(Netlist, DesignInfo), Error> {
    let mut pre_path = json.as_os_str().to_owned();
    pre_path.push(".pre");
    let read = |p: &Path| {
        std::fs::read_to_string(p).map_err(|source| Error::Io {
            path: p.to_path_buf(),
            source,
        })
    };
    let main = read(json)?;
    let pre = read(Path::new(&pre_path))?;
    netlist_and_design_from_json(&main, &pre, top)
}

/// Yosys を起動せず、flatten 後の JSON と flatten 前（`.pre`）の JSON の文字列から作る。
pub fn netlist_from_json(main_json: &str, pre_json: &str, top: &str) -> Result<Netlist, Error> {
    netlist_and_design_from_json(main_json, pre_json, top).map(|(nl, _)| nl)
}

/// `netlist_from_json` に、flatten 前の設計の情報（ポート・パラメータの既定値・インスタンスの接続先）を添えたもの。
pub fn netlist_and_design_from_json(
    main_json: &str,
    pre_json: &str,
    top: &str,
) -> Result<(Netlist, DesignInfo), Error> {
    let main: json::YosysJson = serde_json::from_str(main_json).map_err(|source| Error::Json {
        what: "ネットリスト（netlist.json）".to_string(),
        source,
    })?;
    let pre: json::YosysJson = serde_json::from_str(pre_json).map_err(|source| Error::Json {
        what: "flatten 前のネットリスト（netlist.json.pre）".to_string(),
        source,
    })?;
    let module = main.modules.get(top).ok_or_else(|| Error::MissingModule {
        top: top.to_string(),
        found: main.modules.keys().cloned().collect(),
    })?;
    let info = pre::collect_pre(&pre, top);
    let design = pre::collect_design(&pre, top);
    Ok((build::build_netlist(top, module, &info), design))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_quotes_windows_paths_and_keeps_the_order() {
        let s = script(
            &[PathBuf::from(r"E:\my dir\a.sv"), PathBuf::from("b.sv")],
            "top",
            Path::new(r"\\?\E:\out dir\x.netlist.json"),
        );
        assert!(s.starts_with(r#"read_verilog -sv "E:/my dir/a.sv"; read_verilog -sv "b.sv"; hierarchy -top top; proc; write_json "E:/out dir/x.netlist.json.pre"; flatten;"#), "{s}");
        assert!(s.ends_with(r#"opt_clean; write_json "E:/out dir/x.netlist.json""#), "{s}");
        for needed in [
            r#"setattr -set fsm_encoding "auto" a:enum_type"#,
            "fsm -nomap -norecode",
            "memory -nomap",
            "opt -mux_undef",
            "opt -nodffe -nosdff",
        ] {
            assert!(s.contains(needed), "{needed} is missing from {s}");
        }
    }

    #[test]
    fn a_named_but_missing_yosys_does_not_fall_back() {
        assert!(locate(Some(Path::new("no-such-dir/no-such-yosys"))).is_none());
    }
}
