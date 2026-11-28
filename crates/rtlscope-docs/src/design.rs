//! 設計書（rtl2doc）を、ルール・設計意図を読んで書く。
//!
//! 書いたときの印（「変わったか」）は Decision Hub の画面のためのものなので、ここには無い。
//! 入力を読む（`read_inputs`）と書く（`write_with`）を分けてあるのは、Decision Hub の `dh-rtl` が、その間に
//! 自分のキャッシュから回路図を借り、書いたあとに印を付けるため。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rtl2sch::Schematic;
use rtlscope_ir::Design;
use serde::Serialize;

use crate::Places;
use crate::paths::{relativize_locs, scrub_root};
use crate::schematic::{Built, Problem, ProblemKind};
use crate::spec::SpecWritten;

/// 書けた設計書
#[derive(Debug, Clone, Serialize)]
pub struct Output {
    /// 機能（レーン）の並び（設計書の章の順）
    pub lanes: Vec<String>,
    pub written: usize,
    pub unchanged: usize,
    pub removed: usize,
    /// ルールの雛形を、今回、書いた
    pub rules_created: bool,
    /// 注意（設計意図が未記入の機能・top から届かずに読まなかったファイル・ルールの知らない鍵、など）
    pub warnings: Vec<String>,
}

/// 仕様書のモジュールのページの名前（`rtlscope-spec` のページの名前の元の形：表示名の英数字と `_` 以外を `_` にする）
fn page_name(shown: &str) -> String {
    shown.chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect()
}

/// モジュール名（書かれた名前）→ 設計書（`docs/design/<top>/index.md`）からの、仕様書のページへの相対パス。
/// その仕様書に実際にあるページだけ。同じ書かれた名前のモジュールが 2 つ以上ある（`fifo #(4)` と `fifo #(8)` など）ときは、
/// どの版のページか決められないので、リンクにしない。ページの名前が別のモジュールと重なるものも、リンクにしない
pub fn spec_links(
    design: &Design,
    places: &Places,
    spec: Option<&SpecWritten>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(spec) = spec else { return out };
    let pages: std::collections::BTreeSet<&str> =
        spec.page_files.iter().map(String::as_str).collect();
    let mut by_page: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_base: BTreeMap<String, usize> = BTreeMap::new();
    let names: Vec<(String, String)> = design
        .modules
        .iter_enumerated()
        .map(|(_, m)| (m.base_name.clone(), page_name(&m.shown())))
        .collect();
    for (base, n) in &names {
        *by_page.entry(n.clone()).or_default() += 1;
        *by_base.entry(base.clone()).or_default() += 1;
    }
    for (base, n) in names {
        let file = format!("{}/modules/{n}.md", places.spec_dir);
        if by_page[&n] == 1 && by_base[&base] == 1 && pages.contains(file.as_str()) {
            out.insert(base, format!("{}/modules/{n}.md", places.spec_from_design()));
        }
    }
    out
}

fn fail(
    root: &Path,
    kind: ProblemKind,
    message: impl AsRef<str>,
    detail: Option<String>,
    path: Option<&str>,
) -> Problem {
    Problem {
        kind,
        message: scrub_root(message.as_ref(), root),
        detail: detail.map(|d| scrub_root(&d, root)),
        path: path.map(str::to_string),
    }
}

/// UTF-8 のファイルを読む。無ければ `None`。UTF-8 でなければ、`what` の理由
fn read_utf8(
    root: &Path,
    rel: &str,
    kind: ProblemKind,
    what: &str,
) -> Result<Option<String>, Problem> {
    match std::fs::read(root.join(rel)) {
        Ok(b) => String::from_utf8(b).map(Some).map_err(|_| {
            fail(
                root,
                kind,
                format!("{what}が UTF-8 で読めない"),
                Some(format!(
                    "{what}のファイルを UTF-8 で保存し直してください（上書きはしていません）"
                )),
                Some(rel),
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(fail(root, kind, format!("{what}を読めない（{e}）"), None, Some(rel))),
    }
}

/// 設計書に描く回路図と、それを作ったときに Yosys に渡したもの。回路図を持っている人（`Built`・画面のキャッシュ）から借りる
#[derive(Debug, Clone, Copy)]
pub struct Parts<'a> {
    pub schematic: &'a Schematic,
    /// Yosys に渡したソース（絶対パス）
    pub files: &'a [PathBuf],
    /// 回路図は作れたが、入力を一部外したときなどの注意（設計書の注意の頭に載せる）
    pub notes: &'a [String],
}

impl<'a> From<&'a Built> for Parts<'a> {
    fn from(b: &'a Built) -> Parts<'a> {
        Parts { schematic: &b.schematic, files: &b.files, notes: &b.notes }
    }
}

/// 設計書の、人が書く入力（ルールと設計意図）
#[derive(Debug, Clone)]
pub struct Inputs {
    pub rules: rtl2doc::Rules,
    /// ルールのファイルが無かった（書くときに雛形を 1 回だけ置く）
    pub rules_absent: bool,
    /// 設計意図（無ければ `None`）
    pub intent: Option<String>,
}

/// ルールと設計意図を読む。読めなければ理由。
///
/// Yosys を回す前に呼べば、壊れたルール・UTF-8 でない設計意図を、Yosys を待たずに言える
pub fn read_inputs(root: &Path, places: &Places) -> Result<Inputs, Problem> {
    // ルール（読めなければ、ここで止める）
    let rules_text = read_utf8(root, &places.rules, ProblemKind::Rules, "ルール")?;
    let rules = match &rules_text {
        Some(t) => rtl2doc::Rules::from_toml(t).map_err(|e| {
            fail(
                root,
                ProblemKind::Rules,
                format!("ルールが読めない（{e}）"),
                None,
                Some(&places.rules),
            )
        })?,
        None => rtl2doc::Rules::default(),
    };
    // 設計意図（UTF-8 でなければ、作らない・上書きしない）
    let intent = read_utf8(root, &places.intent, ProblemKind::Intent, "設計意図")?;
    Ok(Inputs { rules, rules_absent: rules_text.is_none(), intent })
}

/// 設計書を書く。書けなければ理由
pub fn write(
    design: &Design,
    built: &Built,
    root: &Path,
    places: &Places,
    spec: Option<&SpecWritten>,
) -> Result<Output, Problem> {
    let inputs = read_inputs(root, places)?;
    write_with(design, built.into(), root, places, spec, inputs)
}

/// 読んだ入力（`read_inputs`）と、借りた回路図から、設計書を書く。書けなければ理由
pub fn write_with(
    design: &Design,
    parts: Parts<'_>,
    root: &Path,
    places: &Places,
    spec: Option<&SpecWritten>,
    inputs: Inputs,
) -> Result<Output, Problem> {
    let Inputs { rules, rules_absent, intent } = inputs;

    // 1. ルールの雛形（無いときだけ、1 回）
    let mut rules_created = false;
    if rules_absent {
        let rules_path = root.join(&places.rules);
        let put = || -> std::io::Result<()> {
            if let Some(parent) = rules_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            // 同時に作られていても、あるものは書かない
            let mut f =
                std::fs::OpenOptions::new().write(true).create_new(true).open(&rules_path)?;
            std::io::Write::write_all(&mut f, rtl2doc::rules_template().as_bytes())
        };
        match put() {
            Ok(()) => rules_created = true,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(fail(
                    root,
                    ProblemKind::Write,
                    format!("ルールの雛形を書けない（{e}）"),
                    None,
                    Some(&places.rules),
                ));
            }
        }
    }

    // 2. 作って書く。ソースの絶対パスは、rtl2doc が基準からの相対パスにして出す
    let links = spec_links(design, places, spec);
    let mut doc = rtl2doc::build_document(
        parts.schematic,
        &rules,
        &rtl2doc::DocOptions {
            files: parts.files,
            intent: intent.as_deref(),
            links: Some(&links),
            base_dir: Some(root),
            ..Default::default()
        },
    );
    // 図の部品の場所（ツールチップ・data-loc）は、Yosys が絶対パスで持っている。ヘッダなどの場所も残さないよう、書く前に直す
    for f in doc.figures.iter_mut() {
        f.content = relativize_locs(&f.content, root);
    }
    doc.index_html = relativize_locs(&doc.index_html, root);
    let report = rtl2doc::write_document(&doc, &root.join(&places.design_dir)).map_err(|e| {
        fail(root, ProblemKind::Write, format!("設計書を書けなかった（{e}）"), None, None)
    })?;
    let mut notes: Vec<String> = parts.notes.to_vec();
    notes.extend(doc.warnings.iter().cloned());
    let mut seen = std::collections::BTreeSet::new();
    let warnings = notes
        .into_iter()
        .map(|w| scrub_root(&w, root))
        .filter(|w| seen.insert(w.clone()))
        .collect();
    Ok(Output {
        lanes: doc.lanes,
        written: report.written.len(),
        unchanged: report.unchanged.len(),
        removed: report.removed.len(),
        rules_created,
        warnings,
    })
}
