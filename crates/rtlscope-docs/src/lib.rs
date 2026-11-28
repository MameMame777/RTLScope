//! 設計を 2 通りに書き出す：仕様書（`rtlscope-spec`。モジュールごとのページ・ブロック図・状態遷移図・タイミング図）と、
//! 設計書（`rtl2doc`。機能ごとの章に回路図・表。`index.md` と、図を埋め込んだ 1 枚の `index.html`）。
//! 設計書は、仕様書にあるモジュールのページへリンクを張る。回路図（`rtl2sch`。Yosys を回す）もここで作る。
//!
//! CLI（`rtlscope design`・`rtlscope spec`）・GUI（「設計書を書く」と回路図のタブ）・MCP（`design_doc`・`schematic`）が使う。
//! Decision Hub の `dh-rtl` も、これで書く（回路図のキャッシュ・書いたときの印・画面向けの言い方は、向こうが持つ）。
//! 向こうはこのクレートをパスで参照するので、公開の形を変えたら、向こうも通ること。
//!
//! 置き場所は、基準のフォルダ（プロジェクトの一番上）からの相対パスで、Decision Hub と同じ：
//!
//! - `docs/spec/`：仕様書
//! - `docs/timing/*.wavedrom.json`：仕様書に載せるタイミング図（人が書く）
//! - `docs/design/<top>/index.md`・`index.html`・`img/`：設計書
//! - `docs/design/<top>/<top>.intent.md`：設計意図（人が書く。作り直しても消えない。足りない節だけ足す）
//! - `docs/design/rules.toml`：作り方のルール（top をまたいで 1 つ。無ければ雛形を 1 回だけ書く）

pub mod design;
pub mod paths;
pub mod schematic;
pub mod sources;
pub mod spec;

use std::path::{Path, PathBuf};

use rtlscope_read::Read;
use serde::Serialize;

pub use design::Output;
pub use schematic::{Built, Failed, Problem, ProblemKind, Tools};
pub use spec::SpecWritten;

pub const SPEC_DIR: &str = "docs/spec";
pub const TIMING_DIR: &str = "docs/timing";
pub const DESIGN_DIR: &str = "docs/design";
pub const RULES_FILE: &str = "docs/design/rules.toml";

/// 書く場所（基準のフォルダからの相対パス。`/` 区切り）
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Places {
    pub top: String,
    pub spec_dir: String,
    pub timing_dir: String,
    pub design_dir: String,
    /// 設計書の `index.md`
    pub index: String,
    /// 設計書の `index.html`
    pub html: String,
    /// 設計意図
    pub intent: String,
    /// ルール
    pub rules: String,
}

impl Places {
    pub fn of(top: &str) -> Places {
        let design_dir = format!("{DESIGN_DIR}/{top}");
        Places {
            top: top.to_string(),
            spec_dir: SPEC_DIR.to_string(),
            timing_dir: TIMING_DIR.to_string(),
            index: format!("{design_dir}/index.md"),
            html: format!("{design_dir}/index.html"),
            intent: format!("{design_dir}/{top}.intent.md"),
            rules: RULES_FILE.to_string(),
            design_dir,
        }
    }

    /// 設計書のフォルダから見た、仕様書のフォルダ
    pub fn spec_from_design(&self) -> String {
        "../../spec".to_string()
    }
}

/// top の名前をフォルダ名に使えるか。`..`・`/`・`\`・`:` などを含むものは断る（基準のフォルダの外に書かないため）
pub fn check_top(top: &str) -> anyhow::Result<()> {
    let bad = top.is_empty()
        || top.contains("..")
        || top.chars().any(|c| {
            matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
        })
        || top.ends_with('.')
        || top.ends_with(' ')
        || top.starts_with(' ');
    if bad {
        anyhow::bail!("top の名前 {top:?} はフォルダの名前に使えない");
    }
    Ok(())
}

/// 読んだ設計の top の名前（特化される前の名前）
pub fn top_of(read: &Read) -> anyhow::Result<String> {
    let design = read.design.as_ref().ok_or_else(|| {
        anyhow::anyhow!("設計を読めていない（top を選ぶか、読めなかった所を直す）")
    })?;
    let top = design.top_module().base_name.clone();
    check_top(&top)?;
    Ok(top)
}

/// 書く設計
pub struct Project<'a> {
    /// 基準のフォルダ（`docs/` を置く。出力の中の置き場所はここからの相対パスにする）
    pub root: &'a Path,
    /// RTLScope が読んだもの
    pub read: &'a Read,
    /// `` `include `` の探し先（`-I`。読んだヘッダのあるフォルダは足される）
    pub include_dirs: &'a [PathBuf],
}

impl Project<'_> {
    /// 回路図を作る（Yosys を回す）
    pub fn schematic(&self, tools: &Tools, bare: bool) -> Result<Built, Failed> {
        let includes = schematic::include_dirs(self.read, self.include_dirs);
        schematic::build(self.read, self.root, &includes, tools, bare)
    }
}

/// 「設計書を書く」の結果。設計書と仕様書は、それぞれ「書けた」か「書けなかった理由」を持つ（片方だけ書けることがある）
#[derive(Debug, Clone, Serialize)]
pub struct Written {
    #[serde(flatten)]
    pub places: Places,
    /// 設計書を書けたときだけ
    pub output: Option<Output>,
    /// 設計書を作れなかった理由
    pub problem: Option<Problem>,
    /// Yosys が読めなかったときに書いた、Yosys の出力（基準のフォルダからの相対パス）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub yosys_log: Option<String>,
    /// 仕様書を書けたときだけ
    pub spec: Option<SpecWritten>,
    /// 仕様書を書けなかった理由
    pub spec_problem: Option<Problem>,
}

impl Written {
    /// 両方書けた
    pub fn complete(&self) -> bool {
        self.output.is_some() && self.spec.is_some()
    }
}

/// 仕様書を書いてから、設計書を書く。一方が書けなくても、他方は書く。
///
/// `dump`（波形）を添えると、仕様書の FSM を波形と突き合わせる。`built` に回路図があれば、Yosys を回し直さずにそれを使う。
/// 設計が読めていない・top の名前が使えないときだけ `Err`
pub fn write_both(
    project: &Project,
    tools: &Tools,
    dump: Option<&Path>,
    built: Option<&Built>,
) -> anyhow::Result<Written> {
    let top = top_of(project.read)?;
    let design = project.read.design.as_ref().expect("top_of で確かめた");
    let root = project.root;
    let places = Places::of(&top);

    // 1. 仕様書（書けなくても、設計書は作る）
    let (spec, spec_problem) = match spec::write(
        design,
        root,
        &root.join(&places.spec_dir),
        Some(&root.join(&places.timing_dir)),
        dump,
    ) {
        Ok(s) => (Some(s), None),
        Err(e) => (
            None,
            Some(Problem::new(
                ProblemKind::Write,
                paths::scrub_root(&format!("仕様書を書けなかった（{e:#}）"), root),
            )),
        ),
    };

    // 2. ルールと設計意図（読めなければ、Yosys を待たずに止める）
    let mut yosys_log = None;
    let written = design::read_inputs(root, &places).and_then(|inputs| {
        // 3. 回路図（無ければ Yosys を回す）
        let fresh;
        let built = match built {
            Some(b) => b,
            None => match project.schematic(tools, true) {
                Ok(b) => {
                    fresh = b;
                    &fresh
                }
                Err(f) => {
                    if let Some(log) = &f.yosys_log {
                        let at = format!("{}/{top}.yosys.log", places.design_dir);
                        let put = std::fs::create_dir_all(root.join(&places.design_dir))
                            .and_then(|_| std::fs::write(root.join(&at), log));
                        if put.is_ok() {
                            yosys_log = Some(at);
                        }
                    }
                    return Err(f.problem);
                }
            },
        };
        // 4. 設計書
        design::write_with(design, built.into(), root, &places, spec.as_ref(), inputs)
    });
    let (output, problem) = match written {
        Ok(o) => (Some(o), None),
        Err(p) => (None, Some(p)),
    };
    Ok(Written { places, output, problem, yosys_log, spec, spec_problem })
}
