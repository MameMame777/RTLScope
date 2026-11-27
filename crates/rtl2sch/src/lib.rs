//! rtl2sch：SystemVerilog の RTL を、列 = FF の段数・行 = 機能の回路図にする。
//!
//! 流れ：`Frontend`（RTL → `Netlist`）→ `analysis::analyze`（段数・領域・レーン）→ `Schematic`
//! → `layout::place`（列・レーン・y）→ `route::route`（直角配線）→ `scene::build`（図形リスト `Scene`）
//! → `render::svg::render`（SVG の文字列）。FSM は `fsm` で解読して、状態遷移図（dot）にする。
//!
//! 使い方（Yosys を起動しない入口。Yosys が書いた JSON から作る）：
//!
//! ```
//! use rtl2sch::{from_netlist, netlist_from_json, Options};
//!
//! let main = include_str!("../tests/fixtures/mac_pipe.netlist.json");
//! let pre = include_str!("../tests/fixtures/mac_pipe.netlist.json.pre");
//! let netlist = netlist_from_json(main, pre, "mac_pipe")?;
//! let schematic = from_netlist(
//!     netlist,
//!     Options { top: "mac_pipe".into(), ..Options::default() },
//! );
//!
//! // 段数表（機能・段・FF の名前）
//! assert!(schematic.stage_table().starts_with("機能\t段\tFF\n"));
//! // 図形のリスト（図形ごとに「何の絵か」を持つ。SVG の文字列は作らない）
//! let scene = schematic.scene();
//! assert!(!scene.items.is_empty());
//! // SVG
//! assert!(schematic.svg().starts_with("<svg"));
//! // 解読した FSM（状態・遷移・リセット状態）
//! let fsms: Vec<_> = schematic.netlist.nodes.iter().filter_map(|n| n.fsm_info.as_ref()).collect();
//! assert_eq!(fsms[0].states.len(), 3);
//! // 状態遷移図（dot の文字列）
//! assert!(schematic.fsm_diagrams()[0].dot.starts_with("digraph"));
//! # Ok::<(), rtl2sch::Error>(())
//! ```
//!
//! RTL から作るときは、Yosys を起動する `YosysFrontend` を `build` に渡す（`examples/library.rs`）。

pub mod analysis;
/// CLI（実行ファイル rtl2sch と、Decision Hub の `decision-hub rtl sch`）
pub mod cli;
pub mod frontend;
pub mod fsm;
pub mod labels;
pub mod layout;
pub mod netlist;
pub mod render;
pub mod route;
mod scc;
pub mod scene;
pub mod select;
mod tool;

use std::path::PathBuf;

use thiserror::Error;

pub use analysis::{Analysis, StageRow};
pub use frontend::yosys::{
    YosysFrontend, netlist_and_design_from_files, netlist_and_design_from_json, netlist_from_files,
    netlist_from_json, script_with,
};
pub use frontend::{Frontend, tidy_name};
pub use labels::{DrawSettings, ExtLink, ExtNet, LabelMode, NameMode, NetNames, Shortener};
pub use layout::Layout;
pub use netlist::{
    DesignInfo, Instance, InstanceInfo, ModuleInfo, Netlist, PortDirection, PortInfo,
};
pub use route::Routing;
pub use scene::Scene;
pub use select::{Pick, Scope, Selection, View};

/// 失敗の種類。呼び出し側は `match` で場合分けできる（メッセージは日本語で、何が悪いか・どうすればよいかを書いてある）。
///
/// 外から来るデータ（RTL・Yosys の出力・JSON）が原因の失敗は、panic せずここに入る。
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// 入力の RTL ファイルが無い（またはファイルではない）。Yosys を起動する前に見つける。
    #[error("入力ファイルが無い（{}）。パスを確かめてください", .path.display())]
    InputNotFound {
        /// 見つからなかったファイル（渡されたまま）
        path: PathBuf,
    },
    /// Yosys を探したが無かった。`searched` は探した順（`--yosys`、環境変数、PATH の順）。
    #[error(
        "yosys が見つからない。探した順: {}。Yosys を PATH に入れるか、--yosys または環境変数 RTL2SCH_YOSYS で場所を指定してください",
        .searched.join(" → ")
    )]
    YosysNotFound {
        /// 探した場所を、探した順に日本語で書いたもの
        searched: Vec<String>,
    },
    /// `--yosys` か `RTL2SCH_YOSYS` で指定された場所に、ファイルが無い（ほかの候補へは落とさない）。
    #[error("{origin} で指定された yosys が無い（{}）。パスを確かめてください（拡張子は .exe/.cmd/.bat を補って探した）", .path.display())]
    YosysSpecNotFound {
        /// 指定の出どころ（`--yosys` か `環境変数 RTL2SCH_YOSYS`）
        origin: String,
        /// 指定されたパス（渡されたまま。拡張子を補う前）
        path: PathBuf,
    },
    /// Yosys を起動できなかった（実行権限が無い・実行形式でないなど）。
    #[error("yosys を起動できない（{}）: {source}。実行できるファイルか確かめてください", .tool.display())]
    YosysSpawn {
        /// 起動しようとした Yosys のパス
        tool: PathBuf,
        /// OS のエラー
        source: std::io::Error,
    },
    /// Yosys がエラーで終わった。多くは RTL の文法エラーだが、出力先に書けないときなども含む。表示は出力の末尾だけで、全文は `stdout`/`stderr` の欄にある。
    #[error("{}（{status}）。Yosys の出力の末尾:
{}", yosys_cause(.stderr), yosys_tail(.stdout, .stderr))]
    YosysFailed {
        /// 終了状態（`exit code: 1` など）
        status: String,
        /// 標準出力の全文
        stdout: String,
        /// 標準エラーの全文（エラーの理由はふつうここにある）
        stderr: String,
    },
    /// Yosys が期限（`YosysFrontend::timeout`）を過ぎても終わらなかったので止めた。
    #[error(
        "Yosys が {secs} 秒たっても終わらなかったので、止めた。設計が大きいか、Yosys が止まっている可能性があります"
    )]
    YosysTimeout {
        /// 待った秒数
        secs: u64,
    },
    /// ファイルを読めない・書けない（出力先のフォルダが無くて作れない・書き込めない・ほかのプログラムが開いている、など）。
    #[error("{} を読み書きできない: {source}", .path.display())]
    Io {
        /// 読み書きしようとしたファイルかフォルダ
        path: PathBuf,
        /// OS のエラー
        source: std::io::Error,
    },
    /// ネットリストの JSON が壊れている（途中で切れている・Yosys の出力ではない）。
    #[error(
        "{what}が Yosys の JSON として読めない: {source}。Yosys が途中で止まった、または別の形式のファイルの可能性があります"
    )]
    Json {
        /// どの JSON か（`ネットリスト（netlist.json）` か `flatten 前のネットリスト（netlist.json.pre）`）
        what: String,
        /// 読めなかった位置と理由
        source: serde_json::Error,
    },
    /// `--top` のモジュールが無い。`found` は見つかった候補（Yosys を使うときは、Yosys が読んだモジュールの名前。
    /// 2 回目の Yosys が失敗したなど、拾えなければ空）。
    #[error("モジュール {top} が見つからない{}。--top に正しいモジュール名を指定してください", found_hint(.found))]
    MissingModule {
        /// 指定されたモジュール名
        top: String,
        /// 見つかった候補（並びは見つけた順）
        found: Vec<String>,
    },
    /// `top`（トップのモジュール名）に、Yosys のスクリプトの区切りや引用になる文字などが入っている。
    /// Yosys を起動する前に断る（スクリプトに入って任意のコマンドが走るのを防ぐ）。
    #[error(
        "モジュール名 {top:?} は使えない（{reason}）。--top には、空白・`;`・引用符・`#`・制御文字を含まない名前を指定してください"
    )]
    InvalidTop {
        /// 渡された名前
        top: String,
        /// 使えない理由
        reason: String,
    },
    /// 入力ファイル・出力先のパスに、Yosys のスクリプトの引用を破る文字（`"`・改行などの制御文字）が入っている。
    #[error("パス {} は使えない（{reason}）。`\"` や改行を含まない名前にしてください", .path.display())]
    InvalidPath {
        /// 渡されたパス
        path: PathBuf,
        /// 使えない理由
        reason: String,
    },
    /// FF も組み合わせ回路も無く、描くものが無い（ポートだけの設計）。
    #[error(
        "トップ {top} には FF も組み合わせ回路も無く、描くものが無い（ポートだけ）。--top が正しいか、RTL が空でないかを確かめてください"
    )]
    NothingToDraw {
        /// 指定されたモジュール名
        top: String,
    },
    /// 選んだ名前（`--only`）が、インスタンスの階層名にも `.`（トップの論理）にも無い。
    #[error("インスタンス {name} が無い（ある名前: {}）。`--list-instances` で一覧を確かめてください", .known.join(", "))]
    UnknownInstance {
        /// 選ばれた名前
        name: String,
        /// 選べる名前（`.` と、インスタンスの階層名）
        known: Vec<String>,
    },
    /// 選んだレーン（機能）の名前が、設計のレーンに無い。
    #[error("レーン {name} が無い（ある名前: {}）", .known.join(", "))]
    UnknownLane {
        /// 選ばれた名前
        name: String,
        /// 選べる名前（出現順）
        known: Vec<String>,
    },
    /// 選んだ範囲に描くものが無い。`reason` で場合分けできる。
    #[error("選んだ範囲（{}）に描くものが無い: {reason}", names_hint(.names))]
    NothingSelected {
        /// 選ばれたものの書き方（`u_dp`・`u_dp.`・`.`）
        names: Vec<String>,
        /// 描くものが無い理由
        reason: NothingReason,
    },
}

/// 選んだ範囲に描くものが無い理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum NothingReason {
    /// 何も選んでいない（名前が空）。
    #[error("何も選んでいない。名前を 1 つ以上指定してください")]
    NoNames,
    /// 選んだインスタンスに描く部品が残っていない（中身が配線だけ・定数だけ、最適化で消えた、
    /// または同じ中身の別のインスタンスに Yosys がまとめた）。
    #[error(
        "選んだインスタンスに描く部品が残っていない（中身が配線だけ・定数だけ、最適化で消えた、または同じ中身の別のインスタンスに Yosys がまとめた可能性がある）"
    )]
    NoParts,
    /// トップに直接書かれた論理（`.`）が無い。
    #[error(
        "トップに直接書かれた論理が無い（`.` はどのインスタンスにも入らない論理。論理は全部インスタンスの中にある）"
    )]
    NoTopLogic,
}

impl Error {
    /// Yosys の出力の全文（`YosysFailed` のときだけ）。表示は末尾だけなので、全部が要る呼び出し側はこれを使う。
    pub fn yosys_log(&self) -> Option<String> {
        match self {
            Error::YosysFailed { stdout, stderr, .. } => Some(format!(
                "--- stdout ---
{stdout}
--- stderr ---
{stderr}
"
            )),
            _ => None,
        }
    }
}

/// Yosys の出力の末尾（エラーは普通いちばん後ろにある）。標準エラーが空なら標準出力を使う。
const YOSYS_TAIL_LINES: usize = 30;

fn yosys_tail(stdout: &str, stderr: &str) -> String {
    let text = if stderr.trim().is_empty() { stdout } else { stderr };
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(YOSYS_TAIL_LINES);
    let mut out = String::new();
    if skip > 0 {
        out.push_str(&format!(
            "（前の {skip} 行は省略）
"
        ));
    }
    out.push_str(&lines[skip..].join(
        "
",
    ));
    out
}

/// Yosys の失敗の言い方。出力先を開けなかったときは、文法エラーとは言わない。
fn yosys_cause(stderr: &str) -> &'static str {
    if stderr.contains("Can't open") || stderr.contains("Can not open") {
        "Yosys がファイルを開けなかった（出力先の名前に使えない文字や権限などの可能性がある）"
    } else {
        "yosys がエラーで終わった。RTL の文法エラーのことが多い"
    }
}

fn names_hint(names: &[String]) -> String {
    if names.is_empty() { "何も選んでいない".to_string() } else { names.join(", ") }
}

fn found_hint(found: &[String]) -> String {
    if found.is_empty() {
        "（候補を拾えなかった）".to_string()
    } else {
        format!("（ある名前: {}）", found.join(", "))
    }
}

/// 解析の指定。
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// トップのモジュール名。
    pub top: String,
    /// 機能（レーン）の並び。無ければ「そのレーンの最左の列」順
    pub order: Vec<String>,
    /// 図の題。無ければ `top`
    pub title: Option<String>,
    /// 図の題と凡例を描かない（既定は描く）。画面が自分の言葉で題と凡例を出すときに使う。
    /// 描かないときは、凡例のために図の幅を広げない。CLI の出力は変わらない
    pub bare: bool,
    /// 描き方の既定（旗の設定）。`Schematic::diagram_with` などで、解析をやり直さずに変えて描き直せる
    pub draw: DrawSettings,
}

/// 解析まで済んだ結果。
#[derive(Debug, Clone)]
pub struct Schematic {
    /// 読み込んだネットリスト（ノードと辺）。
    pub netlist: Netlist,
    /// 段数・領域・深さ・レーンなどの解析の結果（`netlist` と同じ添字）。
    pub analysis: Analysis,
    /// 解析の指定（`order` と `title` は配置・描画で使う）。
    pub options: Options,
    /// 選んで描くための索引（`from_netlist` が 1 回だけ作る）。
    index: select::SelectIndex,
    /// 名前の無い組み合わせ出力の名前（`from_netlist` が 1 回だけ決める）。
    names: NetNames,
    /// 設計のレーン（機能）の名前（`from_netlist` が 1 回だけ決める。`options.order` の並び）。
    lanes: Vec<String>,
    /// レーンの根（包みの top の下の、機能の区分を数え始める階層。包みでなければ空）。全体の図の名前の範囲。
    lane_root: String,
    /// flatten 前の設計の情報（ポート・パラメータ・インスタンスの接続先）。設計書（`rtl2doc`）が使う。
    /// `from_netlist` で作ったものは空（Yosys の JSON を持たないので）
    pub design: DesignInfo,
}

impl Schematic {
    /// 段数表の行（機能, 段, 名前の昇順）。
    pub fn stage_rows(&self) -> Vec<StageRow> {
        analysis::stage_rows(&self.netlist, &self.analysis)
    }

    /// 列・レーン・y（配置。`options.draw` の設定で）。
    pub fn layout(&self) -> Layout {
        self.layout_for(&self.options.draw)
    }

    /// 配置を、描き方の設定を替えて。旗を描くとき（`labels` が `None` でない）は、下向きのピンに信号がつながっている部品の下に、
    /// 旗の分の高さを空ける。
    pub fn layout_for(&self, draw: &DrawSettings) -> Layout {
        layout::place_with(
            &self.netlist,
            &self.analysis,
            &self.options.order,
            layout::PlaceOptions {
                bottom_flags: draw.labels != LabelMode::None,
                ..Default::default()
            },
        )
    }

    /// 信号（駆動ノードと出力ピン）の名前。旗や設計書の表に書く名前で、全体の図・一部の図・表のどれでも同じ。
    /// 名前の無い組み合わせ出力は、`Schematic` を作ったときに決めた自動の名前（`reduce_and_1`）。
    pub fn net_name(&self, node: netlist::NodeId, pin: &str) -> String {
        self.names.name(&self.netlist, node, pin)
    }

    /// 名前の表（`net_name` と同じ）。
    pub fn net_names(&self) -> &NetNames {
        &self.names
    }

    /// 設計のレーン（機能）の名前。図の並び（`options.order` があればそれ、無ければ既定の並び）の順。
    /// `Schematic` を作るときに 1 回だけ決める。`diagram_of_lanes` が選べる名前と `Error::UnknownLane::known` はこれと同じ。
    pub fn lanes(&self) -> Vec<String> {
        self.lanes.clone()
    }

    /// 機能（レーン）の並びだけを替えた `Schematic`。解析（段数・領域・レーン割り当て・名前）はやり直さず、
    /// 持っている並び（`lanes`）だけを新しい `order` で作り直す。`options` のほかの欄は変えない。
    /// 並びに無い名前は無視され、書いていない機能は既定の順で後ろに付く（`Schematic::lanes` を見る）。
    pub fn with_order(&self, order: &[String]) -> Schematic {
        let mut s = self.clone();
        s.options.order = order.to_vec();
        s.lanes = layout::place(&s.netlist, &s.analysis, &s.options.order).lanes;
        s
    }

    /// 図に書く名前の短縮の表。範囲 `scope`（階層名。空なら短くしない）からの相対の名前にする。
    /// 図に出うる名前（`nl` の部品の出力・FF などの名前と `ext` の名前）のうち、短くすると別の名前と同じ文字になるものは短くしない。
    /// `origin` は `nl` の添字から全体の添字への対応（絞らない図は `None`）。
    fn shortener(
        &self,
        draw: &DrawSettings,
        nl: &Netlist,
        origin: Option<&[Option<netlist::NodeId>]>,
        ext: &[ExtLink],
        whole: bool,
    ) -> Shortener {
        if draw.names == NameMode::Full {
            return Shortener::identity();
        }
        let scope = if whole { self.lane_root.clone() } else { common_owner_prefix(nl) };
        if scope.is_empty() {
            return Shortener::identity();
        }
        let mut names: Vec<String> = Vec::new();
        for (i, n) in nl.nodes.iter().enumerate() {
            let full = origin.and_then(|o| o.get(i).copied().flatten()).unwrap_or(i);
            for o in &n.outs {
                names.push(self.names.name(&self.netlist, full, &o.name));
            }
            if matches!(
                n.kind,
                netlist::NodeKind::Ff | netlist::NodeKind::Fsm | netlist::NodeKind::Mem
            ) {
                names.push(n.name.clone());
            }
        }
        for l in ext {
            names.extend(l.nets.iter().map(|n| n.name.clone()));
        }
        Shortener::new(&scope, names)
    }

    /// 配置・配線・Scene を一度に作る（`options.draw` の設定で）。
    pub fn diagram(&self) -> Diagram {
        self.diagram_with(&self.options.draw)
    }

    /// `diagram` を、描き方の設定を替えて。解析（Yosys も段数も）はやり直さない。
    pub fn diagram_with(&self, draw: &DrawSettings) -> Diagram {
        let layout = self.layout_for(draw);
        let name_of = |node: netlist::NodeId, pin: &str| self.names.name(&self.netlist, node, pin);
        let sh = self.shortener(draw, &self.netlist, None, &[], true);
        let shorten = |s: &str| sh.apply(s);
        let routing = route::route_with(
            &self.netlist,
            &layout,
            &route::RouteOptions { draw, name_of: &name_of, ext: &[], shorten: &shorten },
        );
        let title = self.options.title.as_deref().unwrap_or(self.options.top.as_str());
        let scene = scene::build_with(
            &self.netlist,
            &self.analysis,
            &layout,
            &routing,
            title,
            scene::SceneView {
                bare: self.options.bare,
                shorten: Some(&shorten),
                ..Default::default()
            },
        );
        Diagram { layout, routing, scene, view: None, names: sh }
    }

    /// インスタンスの一覧（階層名・モジュール名・親。親が先の順）。選ぶ名前（`Selection`）はこの `path`。
    /// 画面がブロック図のブロックと対応づけるのに使う。
    pub fn instances(&self) -> &[Instance] {
        &self.netlist.instances
    }

    /// 選んだ範囲の部品（持ち主が選んだインスタンスのノード。ポートを除く。`netlist.nodes` の添字の昇順）。
    pub fn selected_nodes(&self, sel: &Selection) -> Result<Vec<netlist::NodeId>, Error> {
        let r = select::resolve(sel, &self.netlist)?;
        Ok(select::selected_nodes(&self.index, &r))
    }

    /// 選んだインスタンスだけの配置・配線・Scene。解析（段数・領域・深さ・レーン）は設計全体のまま使い、
    /// 選び方を変えて何度呼んでも Yosys も解析もやり直さない。
    ///
    /// 段数は全体の段数のまま（見出しの「FF k段目」の k は変わらない）で、部品の無い列は詰める。
    /// 選んだ範囲の外とのつながりは、ネットラベル（旗）にする。題は `options.title` が無ければ
    /// `<top> / <選んだ名前をカンマと空白でつないだもの>`。
    /// 全インスタンスと `.` を選ぶと、絞らない図（`diagram`）と同じ図になる。
    ///
    /// 知らない名前は `Error::UnknownInstance`、選んだ範囲に描くものが無いときは `Error::NothingSelected`（`reason` で理由が分かる）。
    /// 選んだもののうち一部だけに部品が無いときは、図は描いて、`Diagram::view` の `warnings` にその名前を入れる。
    pub fn diagram_of(&self, sel: &Selection) -> Result<Diagram, Error> {
        self.diagram_of_with(sel, &self.options.draw)
    }

    /// `diagram_of` を、描き方の設定を替えて。
    pub fn diagram_of_with(&self, sel: &Selection, draw: &DrawSettings) -> Result<Diagram, Error> {
        let r = select::resolve(sel, &self.netlist)?;
        let view = select::narrow(&self.netlist, &self.analysis, &self.index, &r, &self.names)?;
        let title = match self.options.title.as_deref() {
            Some(t) => t.to_string(),
            None => sel.title(&self.options.top),
        };
        Ok(self.draw_view(view, &title, draw))
    }

    /// レーン（機能）の名前で選んだものだけの配置・配線・Scene。`lanes` は `Schematic::lanes` の名前。
    ///
    /// 部品も入力・出力ポートも、そのレーンに割り当てられたものだけを描く。描く範囲の外とつながる配線は旗にする
    /// （外から入るものは受け側のピンの旗、外へ出るものは駆動側のピンの旗。`labels` が `None` でも）。
    /// 列は、描く部品が無いものを外し、見出しの段数は設計全体のまま。題は `options.title` が無ければ `<top> / <レーン名をカンマと空白でつないだもの>`。
    /// 全部のレーンを選ぶと、絞らない図（`diagram`）と同じ図になる。
    ///
    /// 知らない名前は `Error::UnknownLane`、何も選んでいないときは `Error::NothingSelected`。
    pub fn diagram_of_lanes(
        &self,
        lanes: &[String],
        draw: &DrawSettings,
    ) -> Result<Diagram, Error> {
        let view = select::narrow_lanes(
            &self.netlist,
            &self.analysis,
            &self.index,
            lanes,
            &self.lanes,
            &self.names,
        )?;
        let title = match self.options.title.as_deref() {
            Some(t) => t.to_string(),
            None => format!("{} / {}", self.options.top, lanes.join(", ")),
        };
        Ok(self.draw_view(view, &title, draw))
    }

    /// 絞った図（`View`）を配置・配線・Scene にする。
    fn draw_view(&self, view: View, title: &str, draw: &DrawSettings) -> Diagram {
        // 下向きのピンの旗を置く部品の下に、旗の分の高さを空ける。旗を描かないとき（`labels = none`）でも、
        // 図の外から入る旗が下向きのピンにあれば空ける
        let ext_bottom = view.ext.iter().any(|l| {
            l.input
                && view.netlist.nodes[l.node]
                    .ins
                    .iter()
                    .any(|p| p.name == l.pin && p.side == netlist::Side::Bottom)
        });
        let layout = layout::place_with(
            &view.netlist,
            &view.analysis,
            &self.options.order,
            layout::PlaceOptions {
                drop_empty_columns: !view.whole,
                bottom_flags: draw.labels != LabelMode::None || ext_bottom,
            },
        );
        // 旗に書く名前：自動の名前は全体のネットリストで決めたもの（絞った図の添字を全体の添字に直して引く）
        let name_of =
            |node: netlist::NodeId, pin: &str| match view.origin.get(node).copied().flatten() {
                Some(full) => self.names.name(&self.netlist, full, pin),
                None => view.netlist.nodes[node].name.clone(),
            };
        let sh = self.shortener(draw, &view.netlist, Some(&view.origin), &view.ext, view.whole);
        let shorten = |s: &str| sh.apply(s);
        let routing = route::route_with(
            &view.netlist,
            &layout,
            &route::RouteOptions { draw, name_of: &name_of, ext: &view.ext, shorten: &shorten },
        );
        let scene = scene::build_with(
            &view.netlist,
            &view.analysis,
            &layout,
            &routing,
            title,
            scene::SceneView {
                origin: Some(&view.origin),
                narrowed: !view.whole,
                bare: self.options.bare,
                ext: &view.ext,
                shorten: Some(&shorten),
            },
        );
        Diagram { layout, routing, scene, view: Some(view), names: sh }
    }

    /// 絞った図の Scene。
    pub fn scene_of(&self, sel: &Selection) -> Result<Scene, Error> {
        Ok(self.diagram_of(sel)?.scene)
    }

    /// 絞った図の SVG の文字列。
    pub fn svg_of(&self, sel: &Selection) -> Result<String, Error> {
        Ok(render::svg::render(&self.diagram_of(sel)?.scene))
    }

    /// 選んだ範囲の FF・FSM・メモリの段数表の行。段数と機能は設計全体の値。
    pub fn stage_rows_of(&self, sel: &Selection) -> Result<Vec<StageRow>, Error> {
        let ids = self.selected_nodes(sel)?;
        Ok(analysis::stage_rows_for(&self.netlist, &self.analysis, &ids))
    }

    /// 選んだ範囲の段数表の文字列（`stage_table` と同じ形）。
    pub fn stage_table_of(&self, sel: &Selection) -> Result<String, Error> {
        Ok(analysis::table_of_rows(&self.stage_rows_of(sel)?))
    }

    /// 選んだ範囲の FSM の状態遷移図（dot の文字列）。
    pub fn fsm_diagrams_of(&self, sel: &Selection) -> Result<Vec<fsm::FsmDiagram>, Error> {
        let ids = self.selected_nodes(sel)?;
        Ok(fsm::diagrams_of(&self.netlist, &ids))
    }

    /// 描画に依存しない図形リスト。
    pub fn scene(&self) -> Scene {
        self.diagram().scene
    }

    /// SVG の文字列。
    pub fn svg(&self) -> String {
        render::svg::render(&self.scene())
    }

    /// FSM の状態遷移図（dot の文字列）。ファイル名の中ほどもここで決める。
    pub fn fsm_diagrams(&self) -> Vec<fsm::FsmDiagram> {
        fsm::diagrams(&self.netlist)
    }

    /// 解読で読めなかった所の警告（`FSM <名前>: 理由`）。
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        for n in &self.netlist.nodes {
            if let Some(info) = &n.fsm_info {
                for w in &info.warnings {
                    out.push(format!("FSM {}: {w}", info.name));
                }
            }
        }
        out
    }

    /// 段数表の文字列（1 行目 `機能\t段\tFF`、以下 `機能\t段\tFF名`）。
    pub fn stage_table(&self) -> String {
        analysis::stage_table(&self.netlist, &self.analysis)
    }
}

/// 配置・配線・Scene の結果。
#[derive(Debug, Clone)]
pub struct Diagram {
    /// 配置（列・レーン・y と、ノードごとの寸法）。
    pub layout: Layout,
    /// 直角配線（絶対座標のノードと線分）。
    pub routing: Routing,
    /// 図形リスト（描画に依存しない）。
    pub scene: Scene,
    /// 絞った図のとき、配置・配線に使ったネットリスト（`layout`・`routing` の添字はこちらのもの）と、
    /// 全体の添字との対応。絞らない図では `None`（添字は `Schematic::netlist` のまま）。
    pub view: Option<View>,
    /// この図に書く名前の短縮の表（`DrawSettings::names` が `Full` なら何も短くしない）。
    names: Shortener,
}

impl Diagram {
    /// この図で使う名前。`full` は `Schematic::net_name` の名前か、FF・FSM・メモリのノードの名前（階層つきの全部）。
    /// 図の旗と FF の上の名前と同じ文字を返す（同じ決め方を 1 か所で使う）。図に出ない名前は、そのまま返す。
    /// 設計書の機能ごとの章の表が、その章の図と同じ名前を書くのに使う。
    pub fn shown_name(&self, full: &str) -> String {
        self.names.apply(full)
    }

    /// この図の名前の短縮の表（`shown_name` と同じ。図を持ち回らずに、表だけ持っておきたいとき）。
    pub fn shortener(&self) -> &Shortener {
        &self.names
    }
}

/// 既にあるネットリストを解析する（Yosys を起動しない入口）。
pub fn from_netlist(netlist: Netlist, options: Options) -> Schematic {
    from_netlist_with_design(netlist, options, DesignInfo::default())
}

/// `from_netlist` に、flatten 前の設計の情報（`netlist_and_design_from_json` が返す）を持たせる。
pub fn from_netlist_with_design(
    mut netlist: Netlist,
    options: Options,
    design: DesignInfo,
) -> Schematic {
    let names = NetNames::new(&netlist);
    name_fsm_inputs(&mut netlist, &names);
    let analysis = analysis::analyze(&netlist);
    let index = select::SelectIndex::new(&netlist, &analysis);
    let lanes = layout::place(&netlist, &analysis, &options.order).lanes;
    let lane_root = analysis::lane_root(&netlist);
    Schematic { netlist, analysis, options, index, names, lanes, lane_root, design }
}

/// FSM の入力のうち、名前が決まらなかったもの（`in0`・`in3`）に、その入力をつないでいるネットの名前（`NetNames::name`。
/// 名前の無い組み合わせ出力は自動の名前）を付ける。駆動元が 1 つに決まらないもの（つながっていない）は `in<k>` のまま。
/// 回路図の FSM の箱のピンの文字・状態遷移図の条件・設計書の遷移の表の全部が同じ名前になる。
fn name_fsm_inputs(nl: &mut Netlist, names: &NetNames) {
    let mut fixes: Vec<(netlist::NodeId, usize, String)> = Vec::new();
    for (id, n) in nl.nodes.iter().enumerate() {
        let Some(info) = &n.fsm_info else { continue };
        for (k, cur) in info.inputs.iter().enumerate() {
            if *cur != format!("in{k}") {
                continue;
            }
            let pin = format!("I{k}");
            let mut drivers = nl.edges.iter().filter(|e| e.dst == id && e.dpin == pin);
            if let (Some(e), None) = (drivers.next(), drivers.next()) {
                let name = names.name(nl, e.src, &e.spin);
                if !name.is_empty() && name != *cur {
                    fixes.push((id, k, name));
                }
            }
        }
    }
    for (id, k, name) in fixes {
        let n = &mut nl.nodes[id];
        if let Some(info) = &mut n.fsm_info {
            info.inputs[k] = name.clone();
        }
        if let Some(p) = n.ins.iter_mut().find(|p| p.name == format!("I{k}")) {
            p.label = name;
        }
    }
}

/// 絞った図の部品（ポートを除く）の持ち主の階層名の、いちばん長い共通の接頭辞（階層の区切りで切る）。
/// トップに直接書かれた部品（持ち主が `.`）は数えない。数える部品が無ければ空。
fn common_owner_prefix(nl: &Netlist) -> String {
    let mut common: Option<Vec<&str>> = None;
    for n in &nl.nodes {
        if matches!(n.kind, netlist::NodeKind::In | netlist::NodeKind::Out) {
            continue;
        }
        // トップに直接書かれた部品（持ち主が `.`）の名前には階層の接頭辞が付かないので、範囲の決め方には数えない
        // （機能に混ざった `.` の部品が 1 つあるだけで、その機能の図の名前が 1 つも短くならないのを避ける）
        if n.owner == netlist::TOP_OWNER {
            continue;
        }
        let parts: Vec<&str> = n.owner.split('.').collect();
        common = Some(match common {
            None => parts,
            Some(c) => {
                let k = c.iter().zip(&parts).take_while(|(a, b)| a == b).count();
                c[..k].to_vec()
            }
        });
    }
    common.map(|c| c.join(".")).unwrap_or_default()
}

/// フロントエンドで RTL を読み、解析する。
///
/// FF も組み合わせ回路も無い設計（ポートだけ）は、描くものが無いので `Error::NothingToDraw` にする
/// （`from_netlist` は渡されたものをそのまま解析する）。
pub fn build(
    frontend: &dyn Frontend,
    files: &[PathBuf],
    options: Options,
) -> Result<Schematic, Error> {
    let (netlist, design) = frontend.netlist_with_design(files, &options.top)?;
    if !netlist.has_logic() {
        return Err(Error::NothingToDraw { top: options.top });
    }
    Ok(from_netlist_with_design(netlist, options, design))
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use netlist::{Node, NodeKind};

    fn node(owner: &str) -> Node {
        let mut n = Node::new(format!("n_{owner}"), NodeKind::Ff, format!("{owner}.r"));
        n.owner = owner.to_string();
        n
    }

    #[test]
    fn top_owned_parts_do_not_stop_names_from_being_shortened() {
        let nl =
            Netlist::new("t", vec![node("u_a.u_b"), node("u_a.u_c"), node(netlist::TOP_OWNER)]);
        assert_eq!(common_owner_prefix(&nl), "u_a");
        let only_top = Netlist::new("t", vec![node(netlist::TOP_OWNER)]);
        assert_eq!(common_owner_prefix(&only_top), "");
    }
}
