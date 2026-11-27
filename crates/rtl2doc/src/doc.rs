//! 設計書（Markdown）を作る。`&Schematic` と `Rules` から、ファイルを書かずに `Document` を返す。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

use rtl2sch::netlist::{NodeId, NodeKind, PinKind, PortDirection};
use rtl2sch::{Schematic, Shortener, fsm};

use crate::comments::{PortComments, read_sources};
use crate::html::to_html;
use crate::intent::{self, Intent, UNWRITTEN};
use crate::md::{code_span, esc, limited, squeeze};
use crate::overview::overview_svg;
use crate::rules::{Chapter, Rules};
use crate::trace::{Ctx, Found, Stop, is_named};

/// 名前を並べる行に出す個数の上限（超えたら「ほか N 個」）。
const LIST_MAX: usize = 12;
/// 「機能をまたぐ制御」の記憶素子の欄に出す個数の上限。
const CONTROL_CELL_MAX: usize = 8;

/// 出力するファイル 1 つ（出力フォルダからの相対パス・`/` 区切りと、中身）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutFile {
    /// 出力フォルダからの相対パス（`img/overview.svg`）
    pub path: String,
    /// 中身
    pub content: String,
}

/// 作った設計書。ファイルは書いていない（書くのは `write_document`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// top のモジュール名
    pub top: String,
    /// `index.md`
    pub index_md: String,
    /// `index.html`（SVG を埋め込んだ 1 ファイル）
    pub index_html: String,
    /// 図（SVG）。`img/overview.svg`・`img/schematic_all.svg`・`img/func_*.svg`・`img/fsm_*.svg`（dot があって描けたもの）
    pub figures: Vec<OutFile>,
    /// 状態遷移図の dot（`img/fsm_*.dot`）
    pub fsm_dots: Vec<OutFile>,
    /// 設計意図のファイル（`<top>.intent.md`）の新しい中身。書き直す必要があるとき（無い・節が足りない）だけ `Some`
    pub intent: Option<OutFile>,
    /// 機能（レーン）の並び（設計書の章の順）
    pub lanes: Vec<String>,
    /// 警告（「警告と情報」の ⚠）
    pub warnings: Vec<String>,
    /// 情報（「警告と情報」の ℹ）
    pub info: Vec<String>,
}

/// 状態遷移図を `dot` で SVG にするか。
#[derive(Debug, Clone, Default)]
pub enum DotMode {
    /// 環境変数 `RTL2SCH_DOT`、PATH の `dot` の順に探す（既定）。無ければ表だけにして警告
    #[default]
    Auto,
    /// 使わない（表だけにして警告）
    Off,
    /// この dot を使う
    Tool(PathBuf),
}

/// 設計書の作り方の指定。
#[derive(Debug, Clone, Default)]
pub struct DocOptions<'a> {
    /// ソースのファイル（ポートの行末コメントを読む。見出しの行のファイル名にも使う）。無くてもよい
    pub files: &'a [PathBuf],
    /// 設計意図のファイルのいまの中身（無ければ `None`）
    pub intent: Option<&'a str>,
    /// モジュール名 → リンク先（機能の章の「ポート（module X）」の X をリンクにする）。無ければ `None`
    pub links: Option<&'a BTreeMap<String, String>>,
    /// dot の使い方
    pub dot: DotMode,
    /// 基準のフォルダ（任意）。出力（Markdown・HTML・図・警告）に入ったソースのファイルの絶対パスを、この下のファイルは
    /// 基準からの相対パス（`/` 区切り）に、基準が無い・基準の外のファイルはファイル名だけにして出す。
    /// 置き場所が変わっても同じ出力になる（`files` に絶対パスを渡しても、出力に置き場所が残らない）
    pub base_dir: Option<&'a std::path::Path>,
}

/// 設計書を作る（Yosys は回さない）。`sch` は `rtl2sch` で作った解析済みの設計。
///
/// `rules.lanes.order` が `sch` の並びと違うとき、`Schematic::with_order` で並びだけ替えた複製を使う（解析のやり直しはしない）。
/// 図の描き方（旗のしきい値・名前の出し方）は `rules.schematic`。
pub fn build_document(sch: &Schematic, rules: &Rules, opts: &DocOptions<'_>) -> Document {
    // 設計書の図は、題と凡例つき・機能の並びは rules のもの。違うときだけ複製する（解析はやり直さない）
    let owned;
    let sch = if sch.options.order != rules.lanes.order
        || sch.options.bare
        || sch.options.title.is_some()
    {
        let mut s = sch.with_order(&rules.lanes.order);
        s.options.title = None;
        s.options.bare = false;
        owned = s;
        &owned
    } else {
        sch
    };
    let top = sch.netlist.top.clone();
    let lanes = sch.lanes();
    let cx = Ctx::new(sch, lanes.clone());
    let mut warnings: Vec<String> = Vec::new();
    let mut info: Vec<String> = Vec::new();
    let draw = rules.schematic.draw_settings();

    // ---- 図
    let mut figures: Vec<OutFile> = Vec::new();
    let mut fsm_dots: Vec<OutFile> = Vec::new();
    figures.push(OutFile { path: "img/overview.svg".into(), content: overview_svg(&cx, &top) });
    figures.push(OutFile {
        path: "img/schematic_all.svg".into(),
        content: rtl2sch::render::svg::render(&sch.diagram_with(&draw).scene),
    });
    let mut used_stems: BTreeSet<String> = BTreeSet::new();
    let mut lane_fig: Vec<Option<String>> = Vec::new();
    // 機能ごとの章の表に出す名前は、その章の図と同じ（図の短い名前の表を持っておく。図を作れなかった機能は全部の名前）
    let mut lane_names: Vec<Shortener> = Vec::new();
    for l in &lanes {
        let stem = unique_stem("func_", l, &mut used_stems);
        match sch.diagram_of_lanes(std::slice::from_ref(l), &draw) {
            Ok(d) => {
                let path = format!("img/{stem}.svg");
                figures.push(OutFile {
                    path: path.clone(),
                    content: rtl2sch::render::svg::render(&d.scene),
                });
                lane_fig.push(Some(path));
                lane_names.push(d.shortener().clone());
            }
            Err(e) => {
                warnings
                    .push(format!("機能 {l} の回路図を作れなかった: {}", no_paths(&e.to_string())));
                lane_fig.push(None);
                lane_names.push(Shortener::identity());
            }
        }
    }

    // ---- 状態遷移図
    let fsm_nodes: Vec<NodeId> =
        (0..cx.nl.nodes.len()).filter(|&i| cx.node(i).fsm_info.is_some()).collect();
    let dot_tool: Option<PathBuf> = match &opts.dot {
        DotMode::Auto => fsm::locate_dot(),
        DotMode::Off => None,
        DotMode::Tool(p) => Some(p.clone()),
    };
    if !fsm_nodes.is_empty() && dot_tool.is_none() {
        warnings.push(
            "dot（Graphviz）が見つからない（または使わない指定）ので、状態遷移図は作らず、遷移の表だけにした。.dot ファイルは出す".to_string(),
        );
    }
    let timeout: Duration = fsm::dot_timeout_from_env();
    let mut used_fsm: BTreeSet<String> = BTreeSet::new();
    let mut fsm_fig: BTreeMap<NodeId, String> = BTreeMap::new();
    // (ノード, ファイル名の中ほど, 名前, dot の文字列)
    let mut jobs: Vec<(NodeId, String, String, String)> = Vec::new();
    for &id in &fsm_nodes {
        let n = cx.node(id);
        let Some(finfo) = &n.fsm_info else { continue };
        let stem = unique_stem("fsm_", &n.name, &mut used_fsm);
        let dot_text = fsm::dot(finfo);
        fsm_dots.push(OutFile { path: format!("img/{stem}.dot"), content: dot_text.clone() });
        jobs.push((id, stem, n.name.clone(), dot_text));
    }
    if let Some(tool) = &dot_tool {
        // dot は起動に時間がかかる（1 回 0.7 秒ほどのこともある）ので、4 つずつ並べて回す
        for chunk in jobs.chunks(4) {
            let results: Vec<Result<String, fsm::DotError>> = std::thread::scope(|s| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|(_, _, _, text)| {
                        s.spawn(move || fsm::render_svg_with(tool, text, timeout))
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| {
                        h.join().unwrap_or_else(|_| {
                            Err(fsm::DotError::Io(std::io::Error::other("dot のスレッドが落ちた")))
                        })
                    })
                    .collect()
            });
            for ((id, stem, name, _), r) in chunk.iter().zip(results) {
                match r {
                    Ok(svg) => {
                        let path = format!("img/{stem}.svg");
                        figures.push(OutFile { path: path.clone(), content: svg });
                        fsm_fig.insert(*id, path);
                    }
                    Err(e) => warnings.push(format!(
                        "状態遷移図 {name} を SVG にできなかった（表だけにした）: {}",
                        dot_message(&e)
                    )),
                }
            }
        }
    }

    // 図の旗に書かれた自動の名前も、「自動命名」に数える
    cx.note_auto_names_in(
        figures.iter().filter(|f| f.path.ends_with(".svg")).map(|f| f.content.as_str()),
    );

    // ---- 設計意図
    let mut keys: Vec<String> = vec!["全体".to_string()];
    keys.extend(lanes.iter().cloned());
    let intent_text = opts.intent;
    let intent_new = intent::updated(&top, intent_text, &keys);
    let intent_path = format!("{top}.intent.md");
    let intent_now = Intent::parse(intent_new.as_deref().or(intent_text).unwrap_or(""));

    // ---- ソースのコメント
    let mut texts: Vec<String> = Vec::new();
    for f in opts.files {
        match std::fs::read(f) {
            Ok(b) => texts.push(String::from_utf8_lossy(&b).into_owned()),
            Err(e) => warnings.push(format!(
                "ソース {} を読めなかった（ポートの説明は付かない）: {}",
                file_label(f),
                no_paths(&e.to_string())
            )),
        }
    }
    let comments = read_sources(texts.iter().map(String::as_str));

    let b = Builder {
        cx: &cx,
        top: &top,
        rules,
        intent: &intent_now,
        comments: &comments,
        links: opts.links,
        lane_fig: &lane_fig,
        lane_names: &lane_names,
        fsm_fig: &fsm_fig,
    };
    let mut md = b.markdown(opts.files, &mut warnings, &mut info, &intent_path, &keys);
    // ソースの絶対パスは、出力のどこにも残さない
    let scrub = PathScrub::new(opts.files, opts.base_dir);
    scrub.apply(&mut md);
    for f in figures.iter_mut().chain(fsm_dots.iter_mut()) {
        scrub.apply(&mut f.content);
    }
    for w in warnings.iter_mut().chain(info.iter_mut()) {
        scrub.apply(w);
    }
    let index_html = to_html(&top, &md, &figures);
    Document {
        top,
        index_md: md,
        index_html,
        figures,
        fsm_dots,
        intent: intent_new.map(|content| OutFile { path: intent_path, content }),
        lanes,
        warnings,
        info,
    }
}

/// 出力に入ったソースの絶対パスを、相対パス（基準の下）かファイル名に置き換える。
struct PathScrub {
    /// (置き換える文字, 置き換え先)。長い順
    pairs: Vec<(String, String)>,
}

impl PathScrub {
    fn new(files: &[PathBuf], base: Option<&std::path::Path>) -> PathScrub {
        let base_abs = base.map(|b| std::path::absolute(b).unwrap_or_else(|_| b.to_path_buf()));
        let mut pairs: Vec<(String, String)> = Vec::new();
        for f in files {
            let abs = std::path::absolute(f).unwrap_or_else(|_| f.clone());
            let shown = match base_abs.as_ref().and_then(|b| abs.strip_prefix(b).ok()) {
                Some(rel) => rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
                None => file_label(f),
            };
            for form in [f.as_path(), abs.as_path()] {
                let raw = form.to_string_lossy().into_owned();
                for v in [
                    raw.clone(),
                    raw.replace('\\', "/"),
                    raw.replace('/', "\\"),
                    raw.replace('\\', "\\\\"),
                ] {
                    if v != shown && !pairs.iter().any(|(a, _)| *a == v) {
                        pairs.push((v, shown.clone()));
                    }
                }
            }
        }
        pairs.sort_by_key(|(a, _)| std::cmp::Reverse(a.len()));
        PathScrub { pairs }
    }

    fn apply(&self, text: &mut String) {
        for (from, to) in &self.pairs {
            // 相対パス 1 語（`sym.sv`）だけの指定は、置き換えても同じなので飛ばす
            if from.contains(['/', '\\']) && text.contains(from.as_str()) {
                *text = text.replace(from.as_str(), to);
            }
        }
    }
}

/// ファイルの名前（フォルダは出さない）。
fn file_label(f: &std::path::Path) -> String {
    f.file_name().map_or_else(|| f.display().to_string(), |s| s.to_string_lossy().into_owned())
}

/// 文の中の絶対パスらしい語（`E:\a\b.sv`・`/home/x/y`）を、ファイル名だけにする（設計書に置き場所を出さない）。
fn no_paths(s: &str) -> String {
    const EDGE: &[char] = &['"', '\'', '`', '(', ')', '（', '）', ',', '、', ';', ':'];
    let is_abs = |w: &str| {
        let b = w.as_bytes();
        let drive = b.len() > 2
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/');
        drive || w.starts_with("\\\\") || (w.starts_with('/') && w[1..].contains('/'))
    };
    let mut out = String::with_capacity(s.len());
    let flush = |word: &str, out: &mut String| {
        let core = word.trim_matches(EDGE);
        if is_abs(core) {
            let lead = &word[..word.find(core).unwrap_or(0)];
            let trail = &word[lead.len() + core.len()..];
            out.push_str(lead);
            out.push_str(core.rsplit(['/', '\\']).next().unwrap_or(core));
            out.push_str(trail);
        } else {
            out.push_str(word);
        }
    };
    let mut word = String::new();
    for c in s.chars() {
        if c.is_whitespace() {
            flush(&word, &mut out);
            word.clear();
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&word, &mut out);
    out
}

/// dot の失敗を、警告の文にする（dot の置き場所は出さない）。
fn dot_message(e: &fsm::DotError) -> String {
    match e {
        fsm::DotError::NotFound { .. } => "dot が見つからない".to_string(),
        fsm::DotError::Spawn { source, .. } => {
            format!("dot を起動できない: {}", no_paths(&source.to_string()))
        }
        other => no_paths(&other.to_string()),
    }
}

/// SVG の文字（`>` と `<` のあいだ）を英数と `_` の語に分け、`wanted` にある語を `found` に入れる（語ごとの確保はしない）。
pub(crate) fn find_words_in_svgs<'a>(
    svgs: impl Iterator<Item = &'a str>,
    wanted: &std::collections::HashSet<String>,
    mut found: impl FnMut(&str),
) {
    for svg in svgs {
        for seg in svg.split('<') {
            let Some((_, text)) = seg.split_once('>') else { continue };
            for w in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                if !w.is_empty() && wanted.contains(w) {
                    found(w);
                }
            }
        }
    }
}

/// ファイル名に使う部分。英数と `_` 以外の連なりを `_` 1 つにする。長すぎるものは切る。
pub(crate) fn safe(s: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('_');
            in_run = true;
        }
    }
    out.chars().take(80).collect()
}

/// `prefix + safe(name)`。同じ名前（大文字小文字を区別しない。Windows のため）になったら、2 つ目から `_2`・`_3` を付ける。
fn unique_stem(prefix: &str, name: &str, used: &mut BTreeSet<String>) -> String {
    let base = format!("{prefix}{}", safe(name));
    let mut stem = base.clone();
    let mut k = 2;
    while used.contains(&stem.to_lowercase()) {
        stem = format!("{base}_{k}");
        k += 1;
    }
    used.insert(stem.to_lowercase());
    stem
}

/// Markdown の表。行が無ければ「（該当なし）」。セルの文字は呼び出し側でエスケープ済み（`md::esc`）のものを渡す。
fn md_table(head: &[&str], rows: &[Vec<String>]) -> String {
    if rows.is_empty() {
        return "（該当なし）\n".to_string();
    }
    let mut out = String::new();
    out.push_str(&format!("| {} |\n", head.join(" | ")));
    out.push_str(&format!("|{}|\n", head.iter().map(|_| "---").collect::<Vec<_>>().join("|")));
    for r in rows {
        out.push_str(&format!("| {} |\n", r.join(" | ")));
    }
    out
}

/// 信号の送り元。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Sender {
    External,
    Lane(usize),
    Unknown,
}

struct Builder<'a, 'b> {
    cx: &'b Ctx<'a>,
    top: &'b str,
    rules: &'b Rules,
    intent: &'b Intent,
    comments: &'b PortComments,
    links: Option<&'b BTreeMap<String, String>>,
    lane_fig: &'b [Option<String>],
    /// 機能ごとの図の名前の短縮の表（機能の並びと同じ）
    lane_names: &'b [Shortener],
    fsm_fig: &'b BTreeMap<NodeId, String>,
}

/// 機能の境界を越える信号の表（1 機能ぶん）。キーは（相手の並び, 信号名）。値は（データがあるか, 制御があるか, 相手の名前）。
#[derive(Default)]
struct Crossing {
    ins: BTreeMap<(usize, String), (bool, bool, String)>,
    outs: BTreeMap<(usize, String), (bool, bool, String)>,
}

fn kinds_text(data: bool, control: bool) -> String {
    match (data, control) {
        (true, true) => "データ・制御".to_string(),
        (true, false) => "データ".to_string(),
        _ => "制御".to_string(),
    }
}

impl Builder<'_, '_> {
    fn sender(&self, id: NodeId) -> Sender {
        if self.cx.node(id).kind == NodeKind::In {
            Sender::External
        } else {
            match self.cx.lane_of[id] {
                Some(l) => Sender::Lane(l),
                None => Sender::Unknown,
            }
        }
    }

    fn sender_name(&self, s: Sender) -> String {
        match s {
            Sender::External => "外部入力".to_string(),
            Sender::Lane(l) => self.cx.lanes[l].clone(),
            Sender::Unknown => "?".to_string(),
        }
    }

    /// 並び（外部入力が先、機能の並び順、不明が最後）。
    fn rank(&self, s: Sender) -> usize {
        match s {
            Sender::External => 0,
            Sender::Lane(l) => 1 + l,
            Sender::Unknown => 1 + self.cx.lanes.len(),
        }
    }

    fn width_of(&self, id: NodeId) -> usize {
        let n = self.cx.node(id);
        if n.kind == NodeKind::Fsm {
            return n.fsm_info.as_ref().and_then(|f| f.states.first()).map_or(0, |s| s.code.len());
        }
        match n.kind {
            NodeKind::Out => n.ins.first().map_or(1, |p| p.bits.len()),
            _ => n.outs.first().map_or(1, |p| p.bits.len()),
        }
    }

    fn markdown(
        &self,
        files: &[PathBuf],
        warnings: &mut Vec<String>,
        info: &mut Vec<String>,
        intent_path: &str,
        keys: &[String],
    ) -> String {
        let cx = self.cx;
        let nl = cx.nl;
        let an = cx.an;
        let lanes = &cx.lanes;
        let mut ch: BTreeMap<Chapter, String> = BTreeMap::new();

        ch.insert(
            Chapter::IntentOverall,
            format!("## 設計意図（全体）\n\n{}\n", self.intent.get("全体")),
        );
        ch.insert(Chapter::Interface, self.interface());
        ch.insert(Chapter::Overview, self.overview());
        ch.insert(Chapter::Functions, self.functions());
        ch.insert(Chapter::Latency, self.latency());
        ch.insert(Chapter::Fsm, self.fsm());
        ch.insert(Chapter::Control, self.control());

        // 警告と情報（Python 版の順に、この版で足したものを後ろへ）
        let mut clks: Vec<&Vec<rtl2sch::netlist::Bit>> = Vec::new();
        for n in &nl.nodes {
            if n.kind == NodeKind::Ff && !n.clk.is_empty() && !clks.contains(&&n.clk) {
                clks.push(&n.clk);
            }
        }
        if clks.len() > 1 {
            warnings.push(format!("クロック {} 系統（系統間の段数は無効）", clks.len()));
        }
        let latches: Vec<String> = squeeze(
            nl.nodes
                .iter()
                .filter(|n| matches!(&n.op, Some(rtl2sch::netlist::CellOp::Other(t)) if t.contains("dlatch")))
                .map(|n| n.net.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| n.name.clone())),
        );
        if !latches.is_empty() {
            warnings.push(format!("ラッチ: {}", limited(&latches, LIST_MAX)));
        }
        let odd: BTreeSet<String> = nl
            .nodes
            .iter()
            .filter_map(|n| match &n.op {
                Some(rtl2sch::netlist::CellOp::Other(t)) if !t.contains("dlatch") => {
                    Some(t.clone())
                }
                _ => None,
            })
            .collect();
        if !odd.is_empty() {
            warnings.push(format!(
                "記号なしのセル: {}",
                odd.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        let auto = squeeze(cx.used_auto_names());
        if !auto.is_empty() {
            info.push(format!("自動命名: {}", limited(&auto, LIST_MAX)));
        }
        let loops = squeeze(
            (0..nl.nodes.len()).filter(|&i| an.looped[i]).map(|i| nl.nodes[i].name.clone()),
        );
        if !loops.is_empty() {
            info.push(format!("ループ（1段扱い）: {}", limited(&loops, LIST_MAX)));
        }
        let mems =
            squeeze(nl.nodes.iter().filter(|n| n.kind == NodeKind::Mem).map(|n| n.name.clone()));
        if !mems.is_empty() {
            info.push(format!(
                "メモリは語単位（語内のビットを区別しない）: {}",
                limited(&mems, LIST_MAX)
            ));
        }
        if self.rules.document.warn_missing_intent {
            // 節の名前は書かれた順のまま（機能の並びに意味があるので、並べ替えない）
            let miss: Vec<String> = self
                .intent
                .sections
                .iter()
                .filter(|(_, v)| v.trim() == UNWRITTEN)
                .map(|(k, _)| k.clone())
                .collect();
            if !miss.is_empty() {
                warnings.push(format!("意図未記入（{intent_path}）: {}", limited(&miss, LIST_MAX)));
            }
        }
        if cx.sch.design.modules.is_empty() {
            info.push(
                "ポートとパラメータの表は出していない（flatten 前の設計の情報が無い Schematic から作ったため。Yosys の JSON から作ると出る）"
                    .to_string(),
            );
        }
        let stray: Vec<&str> =
            self.intent.sections.keys().filter(|k| !keys.contains(k)).map(String::as_str).collect();
        if !stray.is_empty() {
            warnings.push(format!("意図があるが機能が無い（{intent_path}）: {}", stray.join(", ")));
        }
        for w in cx.sch.warnings() {
            warnings.push(w);
        }
        for u in &self.rules.unknown {
            warnings.push(u.clone());
        }
        for o in &self.rules.lanes.order {
            if !lanes.contains(o) {
                warnings.push(format!(
                    "lanes.order に書いた機能 {o} が設計に無い（無視した。ある機能: {}）",
                    limited(lanes, LIST_MAX)
                ));
            }
        }
        ch.insert(
            Chapter::Warnings,
            format!(
                "## 警告と情報\n\n{}{}",
                if warnings.is_empty() {
                    "- なし\n".to_string()
                } else {
                    warnings.iter().map(|w| format!("- ⚠ {}\n", esc(w))).collect::<String>()
                },
                info.iter().map(|w| format!("- ℹ {}\n", esc(w))).collect::<String>()
            ),
        );

        let ff_count = nl.nodes.iter().filter(|n| n.kind.is_state()).count();
        let file_part = if files.is_empty() {
            String::new()
        } else if files.len() >= 6 {
            format!("{} ファイル ／ ", files.len())
        } else {
            format!(
                "{} ／ ",
                files.iter().map(|f| esc(&file_label(f))).collect::<Vec<_>>().join(", ")
            )
        };
        let head = format!(
            "# {} 設計書\n\n{}機能 {} ／ 記憶素子 {} ／ 最大 {} 段 ／ 自動生成\n\n",
            esc(self.top),
            file_part,
            lanes.len(),
            ff_count,
            an.max_stage
        );
        let chapters = &self.rules.document.chapters;
        let toc = chapters.iter().map(|c| c.title()).collect::<Vec<_>>().join(" ／ ");
        let body = chapters
            .iter()
            .filter_map(|c| ch.get(c).map(String::as_str))
            .collect::<Vec<_>>()
            .join("\n");
        format!("{head}{toc}\n\n{body}")
    }

    // ---- インタフェース

    fn interface(&self) -> String {
        let cx = self.cx;
        let nl = cx.nl;
        let ports: Vec<NodeId> = (0..nl.nodes.len())
            .filter(|&i| matches!(nl.nodes[i].kind, NodeKind::In | NodeKind::Out))
            .collect();
        // 束：同じ接頭辞（最初の `_` まで）のポート。接頭辞の昇順
        let mut groups: Vec<(String, Vec<NodeId>)> = Vec::new();
        if self.rules.interface.bundle_by_prefix {
            let mut pref: BTreeMap<String, Vec<NodeId>> = BTreeMap::new();
            for &id in &ports {
                let name = &nl.nodes[id].name;
                let p = name.split_once('_').map_or(name.as_str(), |(a, _)| a);
                pref.entry(p.to_string()).or_default().push(id);
            }
            for (p, ns) in pref {
                if ns.len() >= self.rules.interface.min_bundle && nl.nodes[ns[0]].name.contains('_')
                {
                    groups.push((format!("{}_*", esc(&p)), ns));
                } else {
                    for id in ns {
                        groups.push((esc(&nl.nodes[id].name), vec![id]));
                    }
                }
            }
        } else {
            for &id in &ports {
                groups.push((esc(&nl.nodes[id].name), vec![id]));
            }
        }
        let top_comments = self.comments.get(self.top);
        let mut rows: Vec<Vec<String>> = Vec::new();
        for (g, mut ns) in groups {
            ns.sort_by(|a, b| nl.nodes[*a].name.cmp(&nl.nodes[*b].name));
            let multi = ns.len() > 1;
            for id in ns {
                let n = &nl.nodes[id];
                rows.push(vec![
                    if multi { g.clone() } else { String::new() },
                    esc(&n.name),
                    if n.kind == NodeKind::In { "入力" } else { "出力" }.to_string(),
                    self.width_of(id).to_string(),
                    cx.an.lane[id].as_deref().map_or_else(|| "（未接続）".to_string(), esc),
                    esc(top_comments.and_then(|c| c.get(&n.name)).map_or("", String::as_str)),
                ]);
            }
        }
        let params: Vec<Vec<String>> = cx
            .sch
            .design
            .modules
            .get(self.top)
            .map(|m| m.parameters.iter().map(|(k, v)| vec![esc(k), esc(v)]).collect())
            .unwrap_or_default();
        format!(
            "## インタフェース\n\n### ポート\n\n{}\n### パラメータ（既定値）\n\n{}",
            md_table(&["束", "ポート", "向き", "幅", "機能", "説明"], &rows),
            md_table(&["名前", "値"], &params)
        )
    }

    // ---- 全体図

    fn overview(&self) -> String {
        let cx = self.cx;
        let nl = cx.nl;
        let mut rows: Vec<Vec<String>> = Vec::new();
        for (i, l) in cx.lanes.iter().enumerate() {
            let ffs: Vec<NodeId> = (0..nl.nodes.len())
                .filter(|&id| cx.lane_of[id] == Some(i) && nl.nodes[id].kind.is_state())
                .collect();
            let ss: Vec<u32> = ffs.iter().map(|&id| cx.an.stage[id]).collect();
            let mut kinds: Vec<&str> = Vec::new();
            if ffs.iter().any(|&id| nl.nodes[id].kind == NodeKind::Fsm) {
                kinds.push("FSM");
            }
            if ffs.iter().any(|&id| nl.nodes[id].kind == NodeKind::Mem) {
                kinds.push("RAM");
            }
            let bits: usize = ffs
                .iter()
                .filter(|&&id| nl.nodes[id].kind != NodeKind::Fsm)
                .map(|&id| self.width_of(id))
                .sum();
            rows.push(vec![
                esc(l),
                ffs.len().to_string(),
                bits.to_string(),
                match (ss.iter().min(), ss.iter().max()) {
                    (Some(a), Some(b)) => format!("{a}–{b}"),
                    _ => "-".to_string(),
                },
                kinds.join(" "),
            ]);
        }
        format!(
            "## 全体図\n\n![全体図](img/overview.svg)\n\n### 機能の一覧\n\n{}\n全体の回路図: [img/schematic_all.svg](img/schematic_all.svg)\n",
            md_table(&["機能", "FF数", "FFビット数", "段の範囲", "含む要素"], &rows)
        )
    }

    // ---- 機能ごと

    /// 機能の境界を越える信号。各記憶素子・出力ポート・名前のある組み合わせ出力から、境界の外の名前のある信号までたどる。
    fn crossings(&self) -> Vec<Crossing> {
        let cx = self.cx;
        let nl = cx.nl;
        let mut crossing: Vec<Crossing> =
            (0..cx.lanes.len()).map(|_| Crossing::default()).collect();
        let ext = cx.lanes.len() + 1; // 「外部出力」の並び
        for (id, n) in nl.nodes.iter().enumerate() {
            let Some(l) = cx.lane_of[id] else { continue };
            if !(n.kind.is_state() || n.kind == NodeKind::Out || is_named(n)) {
                continue;
            }
            for f in cx.trace(id, None, Stop::Named { lane: Some(l), cross_only: true }) {
                let sl = self.sender(f.node);
                if sl == Sender::Lane(l)
                    || (cx.node(f.node).kind == NodeKind::In && n.kind == NodeKind::Out)
                {
                    continue;
                }
                let nm = cx.name(&f);
                let add = |m: &mut BTreeMap<(usize, String), (bool, bool, String)>,
                           rank: usize,
                           other: String| {
                    let e = m.entry((rank, nm.clone())).or_insert((false, false, other));
                    if f.data {
                        e.0 = true;
                    } else {
                        e.1 = true;
                    }
                };
                add(&mut crossing[l].ins, self.rank(sl), self.sender_name(sl));
                if let Sender::Lane(s) = sl {
                    add(&mut crossing[s].outs, 1 + l, cx.lanes[l].clone());
                }
            }
            if n.kind == NodeKind::Out {
                let e = crossing[l].outs.entry((ext, n.name.clone())).or_insert((
                    false,
                    false,
                    "外部出力".to_string(),
                ));
                e.0 = true;
            }
        }
        crossing
    }

    /// 記憶素子の CE の欄の文字。名前は `names`（その章の図の名前）で書く。
    fn ce_text(&self, id: NodeId, names: &Shortener) -> String {
        let cx = self.cx;
        let n = cx.node(id);
        let l = cx.lane_of[id];
        let ce = cx.trace(id, Some(&["EN"]), Stop::Named { lane: l, cross_only: false });
        let inv = n.ins.iter().any(|p| p.name == "EN" && p.inverted);
        let mut shown: Vec<String> = ce.iter().map(|f| names.apply(&cx.name(f))).collect();
        shown.sort();
        if shown.is_empty() {
            "常時".to_string()
        } else if inv && shown.len() == 1 {
            format!("!{}", esc(&shown[0]))
        } else if inv {
            format!("!({})", shown.iter().map(|x| esc(x)).collect::<Vec<_>>().join(", "))
        } else {
            shown.iter().map(|x| esc(x)).collect::<Vec<_>>().join(", ")
        }
    }

    fn reset_text(&self, id: NodeId) -> String {
        let n = self.cx.node(id);
        let mut parts: Vec<String> = Vec::new();
        for p in &n.ins {
            if (p.name == "ARST" || p.name == "SRST") && p.bits.iter().any(|b| b.is_net()) {
                let kind = if p.name == "ARST" { "非同期" } else { "同期" };
                let mut s = format!("{kind}{}", if p.inverted { "・負" } else { "" });
                if let Some(v) = &n.reset_value {
                    s.push_str(&format!(" → {}", pint(v)));
                }
                parts.push(s);
            }
        }
        if parts.is_empty() { "-".to_string() } else { parts.join(" / ") }
    }

    fn kind_text(&self, id: NodeId) -> String {
        let n = self.cx.node(id);
        match n.kind {
            NodeKind::Fsm => {
                format!("FSM（{}状態）", n.fsm_info.as_ref().map_or(0, |f| f.states.len()))
            }
            NodeKind::Mem => {
                let m = n.mem.as_ref();
                format!(
                    "RAM {}×{}b・{}",
                    m.map_or(0, |m| m.depth),
                    m.map_or(0, |m| m.width),
                    if n.sync_read() { "同期読出" } else { "非同期読出" }
                )
            }
            _ => "FF".to_string(),
        }
    }

    /// 機能のポートの表（インスタンスに当たるときだけ）。
    fn port_table(&self, lane: &str) -> String {
        let design = &self.cx.sch.design;
        let Some((module, inst)) = design.instance(self.top, lane) else { return String::new() };
        let sub = design.modules.get(&inst.module);
        let Some(sub) = sub else { return String::new() };
        if sub.ports.is_empty() {
            return String::new();
        }
        let cm = self.comments.get(&module.base_name);
        let rows: Vec<Vec<String>> = sub
            .ports
            .iter()
            .map(|p| {
                vec![
                    esc(&p.name),
                    match p.direction {
                        PortDirection::Input => "入力",
                        PortDirection::Output => "出力",
                        PortDirection::Inout => "双方向",
                    }
                    .to_string(),
                    p.width.to_string(),
                    inst.connections
                        .get(&p.name)
                        .map_or_else(|| "（未接続）".to_string(), |c| esc(c)),
                    esc(cm.and_then(|c| c.get(&p.name)).map_or("", String::as_str)),
                ]
            })
            .collect();
        let name = match self.links.and_then(|m| m.get(&module.base_name)) {
            Some(url) => format!("[{}]({url})", esc(&module.base_name)),
            None => esc(&module.base_name),
        };
        format!(
            "**ポート**（module {name}）\n\n{}\n",
            md_table(&["ポート", "向き", "幅", "接続", "説明"], &rows)
        )
    }

    fn functions(&self) -> String {
        let cx = self.cx;
        let nl = cx.nl;
        let crossing = self.crossings();
        let mut parts: Vec<String> = vec!["## 機能ごとの詳細\n".to_string()];
        for (i, l) in cx.lanes.iter().enumerate() {
            // この章の表の名前は、この章の図と同じ（図の旗・FF の上の名前と同じ決め方）
            let names = &self.lane_names[i];
            let mut ffs: Vec<NodeId> = (0..nl.nodes.len())
                .filter(|&id| cx.lane_of[id] == Some(i) && nl.nodes[id].kind.is_state())
                .collect();
            ffs.sort_by(|&a, &b| {
                (cx.an.stage[a], &nl.nodes[a].name).cmp(&(cx.an.stage[b], &nl.nodes[b].name))
            });
            let frows: Vec<Vec<String>> = ffs
                .iter()
                .map(|&id| {
                    let n = &nl.nodes[id];
                    vec![
                        esc(&names.apply(&n.name)),
                        self.kind_text(id),
                        self.width_of(id).to_string(),
                        cx.an.stage[id].to_string(),
                        self.reset_text(id),
                        if n.kind == NodeKind::Fsm {
                            "-".to_string()
                        } else {
                            self.ce_text(id, names)
                        },
                        if cx.an.looped[id] { "⟲" } else { "" }.to_string(),
                    ]
                })
                .collect();
            let c = &crossing[i];
            let cross_rows =
                |m: &BTreeMap<(usize, String), (bool, bool, String)>| -> Vec<Vec<String>> {
                    m.iter()
                        .map(|((_, nm), (d, k, other))| {
                            vec![esc(&names.apply(nm)), esc(other), kinds_text(*d, *k)]
                        })
                        .collect()
                };
            let (in_rows, out_rows) = (cross_rows(&c.ins), cross_rows(&c.outs));
            let fig = match &self.lane_fig[i] {
                Some(p) => format!("![{} の回路図]({p})\n\n", esc(l)),
                None => String::new(),
            };
            parts.push(format!(
                "### {}. {}\n\n**設計意図**\n\n{}\n\n{}{fig}**記憶素子**\n\n{}\n**入力**\n\n{}\n**出力**\n\n{}\n",
                i + 1,
                esc(l),
                self.intent.get(l),
                self.port_table(l),
                md_table(&["名前", "種類", "幅", "段", "リセット", "CE", "ループ"], &frows),
                md_table(&["信号", "送り元", "種類"], &in_rows),
                md_table(&["信号", "行き先", "種類"], &out_rows),
            ));
        }
        parts.join("\n")
    }

    // ---- レイテンシ

    /// 入力ポート → 出力ポートの、データ経路で通る記憶素子の最大数。
    ///
    /// 記憶素子を段の順に 1 度ずつ見て、入力ポートごとの距離（最大）を行にして持つ。入力ポートの数が多くても、
    /// 「記憶素子の前段の数 × 入力ポートの数」の足し算とその最大を取るだけで済む。メモリを節約するため、入力ポートは
    /// 一定の数ずつの組に分けて回す。
    fn latency(&self) -> String {
        const CHUNK: usize = 256;
        let cx = self.cx;
        let nl = cx.nl;
        let an = cx.an;
        let n = nl.nodes.len();
        let mut ffs: Vec<NodeId> = (0..n).filter(|&i| nl.nodes[i].kind.is_state()).collect();
        ffs.sort_by_key(|&i| an.stage[i]);
        let ins: Vec<NodeId> = (0..n).filter(|&i| nl.nodes[i].kind == NodeKind::In).collect();
        let outs: Vec<NodeId> = (0..n).filter(|&i| nl.nodes[i].kind == NodeKind::Out).collect();
        let mut in_idx = vec![usize::MAX; n];
        for (j, &p) in ins.iter().enumerate() {
            in_idx[p] = j;
        }
        let mut ff_idx = vec![usize::MAX; n];
        for (k, &f) in ffs.iter().enumerate() {
            ff_idx[f] = k;
        }
        // 記憶素子・出力ポートごとの、データ経路で届く前段（記憶素子・入力ポート）。重複は 1 度だけ
        let mut seen = vec![0u32; n];
        let mut generation = 0u32;
        let mut data_src = |id: NodeId| -> Vec<NodeId> {
            generation += 1;
            let mut v: Vec<NodeId> = Vec::new();
            for f in cx.trace(id, None, Stop::States) {
                if f.data && seen[f.node] != generation {
                    seen[f.node] = generation;
                    v.push(f.node);
                }
            }
            v
        };
        let ff_src: Vec<Vec<NodeId>> = ffs.iter().map(|&f| data_src(f)).collect();
        let out_src: Vec<Vec<NodeId>> = outs.iter().map(|&o| data_src(o)).collect();
        let inc: Vec<i32> =
            ffs.iter().map(|&f| if nl.nodes[f].sync_read() { 2 } else { 1 }).collect();
        let mut rows: Vec<(String, String, i64)> = Vec::new();
        for c0 in (0..ins.len()).step_by(CHUNK) {
            let w = CHUNK.min(ins.len() - c0);
            // dist[k * w + j]：記憶素子 k まで、入力ポート c0 + j から通る記憶素子の最大数（届かなければ -1）
            let mut dist = vec![-1i32; ffs.len() * w];
            for (k, &f) in ffs.iter().enumerate() {
                let (done, rest) = dist.split_at_mut(k * w);
                let row = &mut rest[..w];
                for &sid in &ff_src[k] {
                    let j = in_idx[sid];
                    if j != usize::MAX {
                        if (c0..c0 + w).contains(&j) {
                            row[j - c0] = row[j - c0].max(0);
                        }
                    } else if ff_idx[sid] != usize::MAX && an.stage[sid] < an.stage[f] {
                        let src = &done[ff_idx[sid] * w..ff_idx[sid] * w + w];
                        for (r, &d) in row.iter_mut().zip(src) {
                            *r = (*r).max(d);
                        }
                    }
                }
                for r in row.iter_mut().filter(|r| **r >= 0) {
                    *r += inc[k];
                }
            }
            for (ok, &o) in outs.iter().enumerate() {
                let mut best = vec![-1i32; w];
                for &sid in &out_src[ok] {
                    let j = in_idx[sid];
                    if j != usize::MAX {
                        if (c0..c0 + w).contains(&j) {
                            best[j - c0] = best[j - c0].max(0);
                        }
                    } else if ff_idx[sid] != usize::MAX {
                        let src = &dist[ff_idx[sid] * w..ff_idx[sid] * w + w];
                        for (b, &d) in best.iter_mut().zip(src) {
                            *b = (*b).max(d);
                        }
                    }
                }
                for (j, &b) in best.iter().enumerate() {
                    if b >= 0 {
                        rows.push((
                            nl.nodes[ins[c0 + j]].name.clone(),
                            nl.nodes[o].name.clone(),
                            i64::from(b),
                        ));
                    }
                }
            }
        }
        rows.sort_by(|a, b| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
        let reached: BTreeSet<&str> = rows.iter().map(|r| r.1.as_str()).collect();
        let no_path: Vec<String> = squeeze(
            outs.iter()
                .map(|&o| nl.nodes[o].name.as_str())
                .filter(|o| !reached.contains(o))
                .map(str::to_string),
        );
        let trows: Vec<Vec<String>> =
            rows.iter().map(|(a, b, c)| vec![esc(a), esc(b), c.to_string()]).collect();
        format!(
            "## レイテンシ\n\n{}{}",
            md_table(&["入力", "出力", "サイクル"], &trows),
            if no_path.is_empty() {
                String::new()
            } else {
                format!("\nデータ経路なし: {}\n", esc(&limited(&no_path, LIST_MAX)))
            }
        )
    }

    // ---- 状態遷移

    fn fsm(&self) -> String {
        let cx = self.cx;
        let fsms: Vec<NodeId> =
            (0..cx.nl.nodes.len()).filter(|&i| cx.node(i).fsm_info.is_some()).collect();
        if fsms.is_empty() {
            return "## 状態遷移\n\nなし\n".to_string();
        }
        let mut parts = vec!["## 状態遷移\n".to_string()];
        for id in fsms {
            let n = cx.node(id);
            let Some(f) = &n.fsm_info else { continue };
            let lane = cx.an.lane[id].clone().unwrap_or_else(|| "?".to_string());
            let img = match self.fsm_fig.get(&id) {
                Some(p) => format!("![{}]({p})\n\n", esc(&n.name)),
                None => String::new(),
            };
            let reset = match f.reset.and_then(|r| f.states.get(r)) {
                Some(s) => esc(&s.name),
                None => "（不明）".to_string(),
            };
            let outputs = outputs_line(f);
            parts.push(format!(
                "### {}（{}）\n\n{img}リセット: {reset}\n\n{}{outputs}",
                esc(&n.name),
                esc(&lane),
                md_table(&["状態", "符号", "遷移先", "条件", ""], &fsm_rows(f))
            ));
        }
        parts.join("\n")
    }

    // ---- 機能をまたぐ制御

    fn control(&self) -> String {
        let cx = self.cx;
        let nl = cx.nl;
        // (受け側の並び, 信号, 送り元の並び, ピン) → (記憶素子の名前, 最初に出る段)
        type Key = (usize, String, usize, String);
        /// 1 行ぶん：記憶素子の名前・記憶素子の最初の段・送り元の名前・ピンの名前
        type Row = (BTreeSet<String>, u32, String, String);
        let mut rows: BTreeMap<Key, Row> = BTreeMap::new();
        for (id, n) in nl.nodes.iter().enumerate() {
            let Some(l) = cx.lane_of[id] else { continue };
            if !n.kind.is_state() {
                continue;
            }
            for pin in &n.ins {
                let found: Vec<Found> = cx.trace(
                    id,
                    Some(&[pin.name.as_str()]),
                    Stop::Named { lane: Some(l), cross_only: true },
                );
                for f in found {
                    let sl = self.sender(f.node);
                    if f.data || sl == Sender::Lane(l) {
                        continue;
                    }
                    let mut sig = cx.name(&f);
                    let plab = if n.kind == NodeKind::Fsm {
                        "FSM入力".to_string()
                    } else if pin.kind == PinKind::Control {
                        if pin.inverted {
                            sig = format!("!{sig}");
                        }
                        pin.label.clone()
                    } else {
                        format!("{}（MUX選択）", pin.label)
                    };
                    let key: Key = (l, sig.clone(), self.rank(sl), plab.clone());
                    let e = rows
                        .entry(key)
                        .or_insert_with(|| (BTreeSet::new(), u32::MAX, self.sender_name(sl), plab));
                    e.0.insert(n.name.clone());
                    e.1 = e.1.min(cx.an.stage[id]);
                }
            }
        }
        // 並び：受け側の機能の並び → 記憶素子が最初に出る段 → 信号名 → ピン（→ 送り元の並び）
        let mut list: Vec<(&Key, &Row)> = rows.iter().collect();
        list.sort_by(|a, b| {
            (a.0.0, a.1.1, &a.0.1, &a.1.3, a.0.2).cmp(&(b.0.0, b.1.1, &b.0.1, &b.1.3, b.0.2))
        });
        let trows: Vec<Vec<String>> = list
            .iter()
            .map(|(k, v)| {
                // 記憶素子の欄：1 ビットずつの名前をまとめて、8 個まで
                let cells = squeeze(v.0.iter().cloned());
                vec![
                    esc(&k.1),
                    esc(&v.2),
                    esc(&cx.lanes[k.0]),
                    esc(&v.3),
                    esc(&limited(&cells, CONTROL_CELL_MAX)),
                ]
            })
            .collect();
        format!(
            "## 機能をまたぐ制御\n\n{}",
            md_table(&["信号", "送り元", "受け側", "ピン", "記憶素子"], &trows)
        )
    }
}

/// FSM の「出力:」の行（空なら何も書かない）。同じ名前は 1 つにする（初めて出た順）。名前はコードの囲いに入れる。
fn outputs_line(f: &fsm::FsmInfo) -> String {
    let mut labels: Vec<&str> = Vec::new();
    for o in &f.outputs {
        if !labels.contains(&o.label.as_str()) {
            labels.push(&o.label);
        }
    }
    if labels.is_empty() {
        String::new()
    } else {
        format!("\n出力: {}\n", labels.iter().map(|o| code_span(o)).collect::<Vec<_>>().join(", "))
    }
}

/// 2 進の文字列を、表に書く形にする。64 ビット以内の 0・1 だけなら 10 進。`x`・`z` を含む・64 ビットを超えるものは
/// 数にせず `4'b10x0` の形（Python 版は 0 にしていた）。
fn pint(v: &str) -> String {
    match u64::from_str_radix(v, 2) {
        Ok(n) if v.len() <= 64 => n.to_string(),
        _ if v.is_empty() => "0".to_string(),
        _ => format!("{}'b{v}", v.len()),
    }
}

/// 状態遷移の表（元の状態・先の状態ごとに条件を `／` でつなぐ）。
fn fsm_rows(f: &fsm::FsmInfo) -> Vec<Vec<String>> {
    let mut merged: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    for t in &f.transitions {
        let terms: Vec<String> = t
            .ctrl_in
            .iter()
            .enumerate()
            .filter_map(|(k, tri)| {
                let name = f.inputs.get(k).cloned().unwrap_or_else(|| format!("in{k}"));
                match tri {
                    fsm::Tri::One => Some(esc(&name)),
                    // 式（`a==3'd1` など）の否定は、かっこでくくる（`!a==3'd1` は読み違える）
                    fsm::Tri::Zero
                        if name.contains(['=', '<', '>', '&', '|']) && !name.starts_with('(') =>
                    {
                        Some(format!("!({})", esc(&name)))
                    }
                    fsm::Tri::Zero => Some(format!("!{}", esc(&name))),
                    fsm::Tri::Any => None,
                }
            })
            .collect();
        merged.entry((t.from, t.to)).or_default().push(if terms.is_empty() {
            "常に".to_string()
        } else {
            terms.join(" & ")
        });
    }
    merged
        .into_iter()
        .map(|((si, so), conds)| {
            let name = |i: usize| f.states.get(i).map_or_else(|| format!("?{i}"), |s| esc(&s.name));
            vec![
                name(si),
                f.states.get(si).map(|s| esc(&s.code)).unwrap_or_default(),
                name(so),
                conds.join(" ／ "),
                if si == so { "（とどまる）" } else { "" }.to_string(),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fsm_outputs_are_listed_once_and_backticks_grow_the_fence() {
        let out = |l: &str| fsm::FsmOutput { label: l.to_string(), form: fsm::OutputForm::Net };
        let f = fsm::FsmInfo {
            name: "st".into(),
            signal: "st".into(),
            states: vec![],
            reset: None,
            inputs: vec![],
            outputs: vec![out("st==RUN"), out("busy"), out("st==RUN"), out("a`b")],
            transitions: vec![],
            warnings: vec![],
        };
        assert_eq!(outputs_line(&f), "\n出力: `st==RUN`, `busy`, ``a`b``\n");
        let none = fsm::FsmInfo { outputs: vec![], ..f };
        assert_eq!(outputs_line(&none), "");
    }
}
