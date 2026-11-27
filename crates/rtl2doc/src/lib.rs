//! rtl2doc：RTL から「設計書」をルールだけで作る（AI は使わない）。`rtl2sch`（回路図）の上に載る。
//!
//! 作ることと書くことを分けてある：
//!
//! - [`build_document`]：解析済みの `&rtl2sch::Schematic`・[`Rules`]・設計意図から、[`Document`] を作る。
//!   Yosys は回さず、ファイルも書かない。
//! - [`write_document`]：[`Document`] をフォルダに書く。変わらないファイルは書かず、古い図を消す。
//! - [`generate`]：ファイルと top から（Yosys を回して）作って書く。CLI `rtl2doc` が使う。
//!
//! 出力は入力だけで決まる（日時・絶対パスを入れない。改行は LF、UTF-8 の BOM なし）。
//!
//! ```no_run
//! use rtl2doc::{DocOptions, Rules, build_document};
//!
//! # fn demo(schematic: &rtl2sch::Schematic) {
//! // アプリがキャッシュしている `Schematic` から、Yosys を回さずに作る
//! let doc = build_document(schematic, &Rules::default(), &DocOptions::default());
//! assert!(doc.index_md.starts_with("# "));
//! # }
//! ```

mod comments;
mod doc;
mod html;
mod intent;
mod md;
mod overview;
mod rules;
mod trace;
mod write;

use std::path::{Path, PathBuf};

use thiserror::Error;

pub use comments::{PortComments, read_sources};
pub use doc::{DocOptions, Document, DotMode, OutFile, build_document};
pub use intent::{Intent, UNWRITTEN, updated as updated_intent};
pub use rules::{
    Chapter, DocumentRules, InterfaceRules, LaneRules, Rules, RulesError, SchematicRules,
    rules_template,
};
pub use write::{WriteReport, write_document};

/// 失敗の種類。
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// ファイル・フォルダを読み書きできない。
    #[error("{} を読み書きできない: {source}", .path.display())]
    Io {
        /// 読み書きしようとした場所
        path: PathBuf,
        /// OS のエラー
        source: std::io::Error,
    },
    /// 設計意図のファイルが UTF-8 として読めない（Shift_JIS・Latin-1 など）。何も書き換えていない。
    /// UTF-8 で保存し直してから、もう一度作る。
    #[error("設計意図のファイル {} が UTF-8 として読めない（{valid_up_to} バイト目まで読めた）。何も書き換えていない。UTF-8 で保存し直してください", .path.display())]
    IntentNotUtf8 {
        /// 読めなかったファイル
        path: PathBuf,
        /// 先頭からここまでは UTF-8 として読めた（バイト数）
        valid_up_to: usize,
    },
    /// top の名前がファイル名に使えない（`..`・`/`・`\`・`:` などを含む。出力フォルダの外に書かないため）。
    #[error(
        "top の名前 {top:?} は、ファイル名に使えない（空・`..`・`/`・`\\`・`:` を含む）。出力フォルダの外に書かないように断った"
    )]
    UnsafeTop {
        /// 渡された top
        top: String,
    },
    /// ルールを読めない。
    #[error(transparent)]
    Rules(#[from] RulesError),
    /// 回路図（Yosys・解析）の失敗。
    #[error(transparent)]
    Schematic(#[from] rtl2sch::Error),
}

/// ファイルと top から設計書を作って書くときの指定。
#[derive(Debug, Clone)]
pub struct GenerateInput {
    /// RTL のファイル
    pub files: Vec<PathBuf>,
    /// top のモジュール名
    pub top: String,
    /// 出力フォルダ
    pub out: PathBuf,
    /// ルール
    pub rules: Rules,
    /// Yosys の指定（無ければ `RTL2SCH_YOSYS`、PATH の順）
    pub yosys: Option<PathBuf>,
    /// `` `include `` を探すフォルダ
    pub include_dirs: Vec<PathBuf>,
    /// dot の使い方
    pub dot: DotMode,
}

/// top の名前が、出力フォルダの中のファイル名（`<top>.intent.md`・`<top>.yosys.log`）に使えるか確かめる。
/// 空・`..`・`/`・`\`・`:`・制御文字を含むものは `Error::UnsafeTop`。
pub fn check_top(top: &str) -> Result<(), Error> {
    let bad = top.is_empty()
        || top.contains("..")
        || top.contains(['/', '\\', ':'])
        || top.chars().any(char::is_control);
    if bad { Err(Error::UnsafeTop { top: top.to_string() }) } else { Ok(()) }
}

/// 設計意図のファイルを読む。無ければ `Ok(None)`。UTF-8 でなければ `Error::IntentNotUtf8`（読むだけで、何も書き換えない）。
/// 先頭の BOM は残したまま返す（中身は変えない）。アプリが `build_document` に渡す前に、これで読むとよい。
pub fn read_intent(path: &Path) -> Result<Option<String>, Error> {
    match std::fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(Some(text)),
            Err(e) => Err(Error::IntentNotUtf8 {
                path: path.to_path_buf(),
                valid_up_to: e.utf8_error().valid_up_to(),
            }),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(Error::Io { path: path.to_path_buf(), source }),
    }
}

/// 通し：Yosys を回して回路図を作り、設計書を作って、出力フォルダに書く。
///
/// 出力フォルダの `<top>.intent.md` があれば読み、足りない節だけ末尾に足す。UTF-8 でなければ、Yosys を回す前に
/// `Error::IntentNotUtf8` で止まり、何も書かない。Yosys の JSON は一時フォルダに書いて消す（出力フォルダに残さない）。
pub fn generate(input: &GenerateInput) -> Result<(Document, WriteReport), Error> {
    check_top(&input.top)?;
    let intent_path = input.out.join(format!("{}.intent.md", input.top));
    let intent_text = read_intent(&intent_path)?;
    let frontend = rtl2sch::YosysFrontend {
        yosys: input.yosys.clone(),
        json_path: None,
        include_dirs: input.include_dirs.clone(),
        timeout: rtl2sch::frontend::yosys::timeout_from_env(),
        ..Default::default()
    };
    let sch = rtl2sch::build(
        &frontend,
        &input.files,
        rtl2sch::Options {
            top: input.top.clone(),
            order: input.rules.lanes.order.clone(),
            ..Default::default()
        },
    )?;
    let doc = build_document(
        &sch,
        &input.rules,
        &DocOptions {
            files: &input.files,
            intent: intent_text.as_deref(),
            links: None,
            dot: input.dot.clone(),
            base_dir: common_parent(&input.files).as_deref(),
        },
    );
    let report = write_document(&doc, &input.out)?;
    Ok((doc, report))
}

/// ファイルの共通の親フォルダ（絶対パスにして求める）。置き場所が変わっても同じ出力になる基準として使う。
fn common_parent(files: &[PathBuf]) -> Option<PathBuf> {
    let mut common: Option<PathBuf> = None;
    for f in files {
        let abs = std::path::absolute(f).ok()?;
        let dir = abs.parent()?.to_path_buf();
        common = Some(match common {
            None => dir,
            Some(c) => c
                .components()
                .zip(dir.components())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect(),
        });
    }
    common
}

/// ルールのファイルを読む。`None` なら既定値。
pub fn load_rules(path: Option<&Path>) -> Result<Rules, Error> {
    match path {
        None => Ok(Rules::default()),
        Some(p) => {
            let text = std::fs::read_to_string(p)
                .map_err(|source| Error::Io { path: p.to_path_buf(), source })?;
            Ok(Rules::from_toml(&text)?)
        }
    }
}
