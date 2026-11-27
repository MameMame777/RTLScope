//! `Document` をフォルダに書く。変わらないファイルは書かず（更新時刻を変えない）、今回作らなかった古い図を消す。

use std::path::Path;

use crate::Error;
use crate::doc::{Document, OutFile};

/// 書いたもの・書かなかったもの・消したものの報告。パスは出力フォルダからの相対（`/` 区切り）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteReport {
    /// 新しく書いた・中身が変わって書き直した
    pub written: Vec<String>,
    /// 中身が同じなので書かなかった
    pub unchanged: Vec<String>,
    /// 今回作らなかった古い図（`img/func_*.svg`・`img/fsm_*.svg`・`img/fsm_*.dot`）を消した
    pub removed: Vec<String>,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> Error + '_ {
    move |source| Error::Io { path: path.to_path_buf(), source }
}

fn put(dir: &Path, f: &OutFile, report: &mut WriteReport) -> Result<(), Error> {
    let path = dir.join(&f.path);
    if std::fs::read(&path).is_ok_and(|old| old == f.content.as_bytes()) {
        report.unchanged.push(f.path.clone());
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io(parent))?;
    }
    std::fs::write(&path, f.content.as_bytes()).map_err(io(&path))?;
    report.written.push(f.path.clone());
    Ok(())
}

/// 消してよい古い図の名前か（この 3 つの形だけ）。
fn is_generated_name(name: &str) -> bool {
    (name.starts_with("func_") && name.ends_with(".svg"))
        || (name.starts_with("fsm_") && (name.ends_with(".svg") || name.ends_with(".dot")))
}

/// 設計書を出力フォルダに書く。
///
/// - 書く順：設計意図（`Document::intent` が `Some` のときだけ）→ 図と dot（`img/`）→ `index.md` → `index.html`。
///   途中で失敗したら、その先は書かない（古い `index.md` と新しい図が混ざる時間を短くする。`index.md` は、参照する図が
///   全部できてから書き換わる）。中身が同じファイルは書かない。
/// - 消す：`img/` にある `func_*.svg`・`fsm_*.svg`・`fsm_*.dot` のうち、今回の `Document` に無いもの（書き終えたあと）。
///   ほかのファイルには触らない。
/// - `doc.top` が `..`・`/`・`\`・`:` などを含むときは、何も書かずに `Error::UnsafeTop`。
pub fn write_document(doc: &Document, dir: &Path) -> Result<WriteReport, Error> {
    crate::check_top(&doc.top)?;
    let mut report = WriteReport::default();
    std::fs::create_dir_all(dir).map_err(io(dir))?;
    if let Some(f) = &doc.intent {
        put(dir, f, &mut report)?;
    }
    for f in doc.figures.iter().chain(doc.fsm_dots.iter()) {
        put(dir, f, &mut report)?;
    }
    put(dir, &OutFile { path: "index.md".into(), content: doc.index_md.clone() }, &mut report)?;
    put(dir, &OutFile { path: "index.html".into(), content: doc.index_html.clone() }, &mut report)?;
    // 古い図
    let img = dir.join("img");
    let keep: std::collections::BTreeSet<String> = doc
        .figures
        .iter()
        .chain(doc.fsm_dots.iter())
        .filter_map(|f| f.path.strip_prefix("img/").map(str::to_lowercase))
        .collect();
    if let Ok(rd) = std::fs::read_dir(&img) {
        let mut stale: Vec<String> = Vec::new();
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_generated_name(&name)
                && !keep.contains(&name.to_lowercase())
                && entry.path().is_file()
            {
                stale.push(name);
            }
        }
        stale.sort();
        for name in stale {
            let p = img.join(&name);
            std::fs::remove_file(&p).map_err(io(&p))?;
            report.removed.push(format!("img/{name}"));
        }
    }
    Ok(report)
}
