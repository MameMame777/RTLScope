//! 仕様書（`rtlscope-spec`）を、タイミング図と波形の突き合わせを添えて書く。

use std::path::Path;

use rtlscope_ir::Design;
use rtlscope_spec::{Extras, Recording, TimingChart};
use rtlscope_wave::Dump;
use serde::Serialize;

use crate::paths::{rel, relativize_locs, scrub_root};

/// 書いた仕様書
#[derive(Debug, Clone, Serialize)]
pub struct SpecWritten {
    /// `index.md`（基準のフォルダからの相対パス）
    pub index: String,
    pub pages: usize,
    pub diagrams: usize,
    /// 載せたタイミング図の数
    pub timing: usize,
    /// 読めずに載せなかったタイミング図（ファイルと理由）
    pub skipped: Vec<String>,
    /// 波形と突き合わせた FSM の数
    pub recorded: usize,
    /// 注意（波形を読めなかった、など）
    pub warnings: Vec<String>,
    /// モジュールのページ（基準のフォルダからの相対パス。設計書からのリンクに使う）
    #[serde(skip)]
    pub page_files: Vec<String>,
}

/// `dir` の `*.wavedrom.json` を描く。名前の頭（最初の `.` の前）がモジュールの名前なら、そのモジュールのもの
pub fn timing_charts(
    root: &Path,
    dir: &Path,
    modules: &[String],
    skipped: &mut Vec<String>,
) -> Vec<TimingChart> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name().is_some_and(|n| {
                n.to_string_lossy().to_ascii_lowercase().ends_with(".wavedrom.json")
            })
        })
        .collect();
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let stem = &name[..name.len() - ".wavedrom.json".len()];
        let (module, title) = match stem.split_once('.') {
            Some((m, t)) if modules.iter().any(|x| x == m) => (Some(m.to_string()), t.to_string()),
            _ => (None, stem.to_string()),
        };
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| rtlscope_timing::wavedrom::parse(&t))
        {
            Ok((chart, _)) => out.push(TimingChart {
                module,
                title,
                svg: rtlscope_timing::svg::render(&chart),
                source: format!("`{}`", rel(root, &path)),
            }),
            Err(e) => skipped.push(format!("{}：{e}", rel(root, &path))),
        }
    }
    out
}

/// 仕様書を `out` に書く。
///
/// - `timing_dir` の `*.wavedrom.json` をタイミング図として載せる（無ければ載せない）
/// - `dump` を添えると、FSM を波形と突き合わせ、通った遷移の表を載せる（波形が読めなければ、突き合わせだけやめる）
/// - 図の中の置き場所は `root` からの相対パスにする
pub fn write(
    design: &Design,
    root: &Path,
    out: &Path,
    timing_dir: Option<&Path>,
    dump: Option<&Path>,
) -> anyhow::Result<SpecWritten> {
    let mut skipped = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for (_, m) in design.modules.iter_enumerated() {
        names.push(m.name.clone());
        names.push(m.base_name.clone());
    }
    let timing =
        timing_dir.map(|d| timing_charts(root, d, &names, &mut skipped)).unwrap_or_default();
    let mut recordings = Vec::new();
    let mut warnings = Vec::new();
    if let Some(d) = dump {
        let shown = rel(root, d);
        // 無いファイルを渡すと、波形の読み手（wellen）は理由を返さずに panic するので、先に確かめる
        let wave = if d.is_file() {
            Dump::open(d).map_err(|e| e.to_string())
        } else {
            Err(format!("{shown} が無い"))
        };
        match wave {
            Ok(mut wave) => {
                for machine in rtlscope_analyse::fsm::find(design) {
                    match rtlscope_wave::state_machine::record(&mut wave, &machine, None) {
                        Ok(Some((_, recorded))) => {
                            recordings.push(Recording {
                                module: machine.module_name.clone(),
                                state: machine.state_name.clone(),
                                recorded,
                                source: shown.clone(),
                            });
                        }
                        Ok(None) => {}
                        Err(e) => {
                            recordings.clear();
                            warnings.push(format!("波形 {shown} を突き合わせられなかったので、FSM の表は載せていない（{}）", scrub_root(&e.to_string(), root)));
                            break;
                        }
                    }
                }
            }
            Err(e) => warnings.push(format!(
                "波形 {shown} を読めなかったので、波形との突き合わせはしていない（{}）",
                scrub_root(&e, root)
            )),
        }
    }
    let extras = Extras { timing, recordings };
    let written = rtlscope_spec::write_with(design, out, &extras)?;
    for svg in &written.diagrams {
        if let Ok(text) = std::fs::read_to_string(svg) {
            let relative = relativize_locs(&text, root);
            if relative != text {
                std::fs::write(svg, relative)?;
            }
        }
    }
    Ok(SpecWritten {
        index: rel(root, &out.join("index.md")),
        pages: written.pages.len(),
        diagrams: written.diagrams.len(),
        timing: extras.timing.len(),
        skipped,
        recorded: extras.recordings.len(),
        warnings,
        page_files: written.pages.iter().map(|p| rel(root, p)).collect(),
    })
}
