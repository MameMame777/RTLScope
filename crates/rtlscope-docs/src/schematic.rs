//! 回路図（rtl2sch）を、RTLScope が読んだのと同じソースから作る。
//!
//! Yosys に渡すのは、top から届くソースだけ（`sources::reachable`）。`` `include `` の探し先は、Yosys の `-I` が
//! 受けられるもの（空白などを含まないフォルダ）だけ。どちらも外したものは注意（`notes`）に書く。

use std::path::{Path, PathBuf};
use std::time::Duration;

use rtl2sch::{Schematic, YosysFrontend};
use rtlscope_read::Read;
use serde::Serialize;

use crate::paths::{rel, scrub_root};

/// 外のツールの指定。
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// Yosys の場所。無ければ `RTL2SCH_YOSYS`・PATH の `yosys`・`yowasp-yosys` の順に探す
    pub yosys: Option<PathBuf>,
    /// Yosys の時間の上限。無ければ `RTL2SCH_YOSYS_TIMEOUT`（それも無ければ rtl2sch の既定）
    pub timeout: Option<Duration>,
}

impl Tools {
    /// フォルダ（シミュレータなどを入れたフォルダ）に yosys があれば、それを使う指定。無ければ探すのに任せる
    pub fn from_dir(dir: Option<&Path>) -> Tools {
        let yosys = dir
            .and_then(|d| ["yosys.exe", "yosys"].iter().map(|n| d.join(n)).find(|p| p.is_file()));
        Tools { yosys, timeout: None }
    }
}

/// 作れなかった理由の種類
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    /// Yosys が見つからない・起動できない
    NoYosys,
    /// Yosys が読めなかった（読めない構文など）
    YosysFailed,
    /// Yosys が時間内に終わらなかった
    Timeout,
    /// 描くものが無い（選んだ範囲が空など）
    Nothing,
    /// 選んだインスタンスが回路図の側に無い
    Unknown,
    /// ルールが読めない（`path` はルールのファイル）
    Rules,
    /// 設計意図が読めない（UTF-8 でない。上書きしていない）
    Intent,
    /// 書けなかった
    Write,
    Other,
}

/// 回路図・仕様書・設計書を作れなかった理由
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub kind: ProblemKind,
    /// 1 行の説明（そのまま出せる）
    pub message: String,
    /// 続き（Yosys の出力の末尾・案内など）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// 直すファイル（基準のフォルダからの相対パス）。ルール・設計意図のとき
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

impl Problem {
    pub fn new(kind: ProblemKind, message: impl Into<String>) -> Problem {
        Problem { kind, message: message.into(), detail: None, path: None }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)?;
        if let Some(d) = &self.detail {
            write!(f, "\n{d}")?;
        }
        Ok(())
    }
}

/// `rtl2sch::Error` を理由にする。置き場所は `root` からの相対パスにする
pub fn problem_of(e: &rtl2sch::Error, root: &Path) -> Problem {
    use rtl2sch::Error as E;
    let kind = match e {
        E::YosysNotFound { .. } | E::YosysSpecNotFound { .. } | E::YosysSpawn { .. } => {
            ProblemKind::NoYosys
        }
        E::YosysFailed { .. } => ProblemKind::YosysFailed,
        E::YosysTimeout { .. } => ProblemKind::Timeout,
        E::NothingToDraw { .. } | E::NothingSelected { .. } => ProblemKind::Nothing,
        E::UnknownInstance { .. } | E::UnknownLane { .. } => ProblemKind::Unknown,
        _ => ProblemKind::Other,
    };
    let full = scrub_root(&e.to_string(), root);
    // 1 行目を説明に、残り（Yosys の出力の末尾など）を続きにする
    let (message, detail) = match full.split_once('\n') {
        Some((head, rest)) if !rest.trim().is_empty() => {
            (head.trim().to_string(), Some(rest.trim().to_string()))
        }
        _ => (full.trim().to_string(), None),
    };
    let detail = match (kind, detail) {
        (ProblemKind::YosysFailed, d) => Some(
            [d.as_deref(), Some("Yosys の標準の読み込みは、SystemVerilog の一部（package の import・function や task の一部・interface など）を読めない")]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n\n"),
        ),
        (_, d) => d,
    };
    Problem { kind, message, detail, path: None }
}

/// 作った回路図と、Yosys に渡したもの
#[derive(Debug, Clone)]
pub struct Built {
    pub schematic: Schematic,
    /// Yosys に渡したソース
    pub files: Vec<PathBuf>,
    /// 作れたが、入力を一部外したときなどの注意
    pub notes: Vec<String>,
}

/// 失敗したときに、Yosys の出力（あれば）も添える
#[derive(Debug)]
pub struct Failed {
    pub problem: Problem,
    /// Yosys の出力の全部（読めなかったときだけ。`<top>.yosys.log` に書くのに使う）
    pub yosys_log: Option<String>,
}

/// Yosys に渡すもの。外したものは注意に書いてある
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// Yosys に渡すソース（`root` からの相対パス。Yosys は `root` で回す）
    pub files: Vec<PathBuf>,
    /// 同じソースの絶対パス（設計書が、ソースの置き場所を書くのに使う）
    pub kept: Vec<PathBuf>,
    /// Yosys の `-I`（`root` からの相対パス。受けられないものは外してある）
    pub include_dirs: Vec<PathBuf>,
    /// 外したファイル・フォルダの注意
    pub notes: Vec<String>,
}

/// Yosys に渡すソースと `` `include `` の探し先を決める。Yosys は回さない。
///
/// ソースは top から届くものだけ（`sources::reachable`）。探し先は Yosys の `-I` が受けられるものだけ
pub fn prepare(read: &Read, root: &Path, include_dirs: &[PathBuf]) -> Prepared {
    let mut notes = Vec::new();
    let (kept, dropped) = crate::sources::reachable(read, root);
    if !dropped.is_empty() {
        let shown: Vec<&str> = dropped.iter().take(3).map(String::as_str).collect();
        notes.push(format!(
            "top から届かない {} 個のファイルは読んでいない（{}{}）",
            dropped.len(),
            shown.join("、"),
            if dropped.len() > 3 { " ほか" } else { "" }
        ));
    }
    let files: Vec<PathBuf> = kept.iter().map(|p| PathBuf::from(rel(root, p))).collect();
    // Yosys の -I は空白入りのフォルダを受けない（rtl2sch の `validate_include_dir`）ので、外して注意に書く
    let mut includes = Vec::new();
    for dir in include_dirs {
        let r = PathBuf::from(rel(root, dir));
        if rtl2sch::frontend::yosys::validate_include_dir(&r).is_ok() {
            includes.push(r);
        } else {
            notes.push(format!(
                "ヘッダのフォルダ {} は名前に空白などを含むので、読み込みの探し先に入れていない",
                r.display()
            ));
        }
    }
    Prepared { files, kept, include_dirs: includes, notes }
}

/// RTLScope が読んだ設計から、回路図を作る（Yosys を回す）。
///
/// `root` は相対パスの基準（Yosys を回すフォルダ。理由の中の置き場所もここからの相対にする）。
/// `bare` は、題と凡例を描かない（画面が自分で出すとき）。設計書は `rtl2doc::build_document` が描き直すので、どちらでもよい
pub fn build(
    read: &Read,
    root: &Path,
    include_dirs: &[PathBuf],
    tools: &Tools,
    bare: bool,
) -> Result<Built, Failed> {
    let Some(design) = read.design.as_ref() else {
        return Err(Failed {
            problem: Problem::new(
                ProblemKind::Other,
                "設計を読めていない（top を選ぶか、読めなかった所を直す）",
            ),
            yosys_log: None,
        });
    };
    let top = design.top_module().base_name.clone();
    let Prepared { files, kept, include_dirs, notes } = prepare(read, root, include_dirs);
    let frontend = YosysFrontend {
        yosys: tools.yosys.clone(),
        include_dirs,
        work_dir: Some(root.to_path_buf()),
        timeout: tools.timeout.or_else(rtl2sch::frontend::yosys::timeout_from_env),
        ..Default::default()
    };
    match rtl2sch::build(&frontend, &files, rtl2sch::Options { top, bare, ..Default::default() }) {
        Ok(schematic) => Ok(Built { schematic, files: kept, notes }),
        Err(e) => Err(Failed { problem: problem_of(&e, root), yosys_log: e.yosys_log() }),
    }
}

/// `` `include `` の探し先：渡されたもの（`-I`）に、読んだヘッダ（`.svh`・`.vh`）のあるフォルダを足したもの（重なりは除く）
pub fn include_dirs(read: &Read, given: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = given.to_vec();
    for (_, p) in read.uir.files.iter() {
        let is_header = p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("svh") || x.eq_ignore_ascii_case("vh"));
        if let (true, Some(dir)) = (is_header, p.parent())
            && !out.iter().any(|d| d == dir)
        {
            out.push(dir.to_path_buf());
        }
    }
    out
}
