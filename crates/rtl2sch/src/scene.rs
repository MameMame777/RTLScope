//! 描画に依存しない図形リスト `Scene`と、配置・配線の結果から Scene を組み立てる処理
//! （Python 版の `draw_node` と `render` の中身）。
//!
//! この中に SVG の知識は無い。文字列にするのは `render::svg` だけで、画面（egui のキャンバスなど）も
//! 同じ Scene を描ける。図形は 1 つずつ「何の絵か」（[`What`]）を持つので、画面でクリックされた図形から
//! ノード・ネット・レーン・列を引ける。

use crate::analysis::Analysis;
use crate::labels::ExtLink;
use crate::layout::{Layout, Symbol, ColumnKind};
use crate::netlist::{CellOp, Netlist, NodeId, NodeKind, Side};
use crate::route::{Flag, Routing};

/// 色（RGB）。文字列では持たない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    /// 赤（0〜255）。
    pub r: u8,
    /// 緑（0〜255）。
    pub g: u8,
    /// 青（0〜255）。
    pub b: u8,
}

impl Color {
    /// `0xRRGGBB` から。
    pub const fn hex(v: u32) -> Color {
        Color {
            r: ((v >> 16) & 0xff) as u8,
            g: ((v >> 8) & 0xff) as u8,
            b: (v & 0xff) as u8,
        }
    }

    /// 黒（文字）
    pub const BLACK: Color = Color::hex(0x000000);
    /// 白
    pub const WHITE: Color = Color::hex(0xffffff);
    /// 記号の枠（`#111`）
    pub const INK: Color = Color::hex(0x111111);
    /// 配線（`#1a1a1a`）
    pub const WIRE: Color = Color::hex(0x1a1a1a);
    /// 定数（青字）
    pub const CONST: Color = Color::hex(0x0066cc);
    /// ネットラベル（旗）の枠（`#8a6d00`）
    pub const FLAG_EDGE: Color = Color::hex(0x8a6d00);
    /// ネットラベル（旗）の塗り（`#fff7d6`）
    pub const FLAG_FILL: Color = Color::hex(0xfff7d6);
    /// ネットラベル（旗）の文字（`#5a4600`）
    pub const FLAG_TEXT: Color = Color::hex(0x5a4600);
}

/// 線の端。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineCap {
    /// 線の端で切る
    #[default]
    Butt,
    /// 線の端を線幅の半分だけ延ばす
    Square,
}

/// 塗りと線。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    /// 塗り（`None` なら塗らない）。
    pub fill: Option<Color>,
    /// 線の色（`None` なら線なし）。
    pub stroke: Option<Color>,
    /// 線幅（px）。
    pub stroke_width: f64,
    /// 不透明度（0.0〜1.0）。
    pub opacity: f64,
    /// 線の端。
    pub cap: LineCap,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            fill: None,
            stroke: None,
            stroke_width: 1.0,
            opacity: 1.0,
            cap: LineCap::Butt,
        }
    }
}

impl Style {
    fn filled(c: Color) -> Style {
        Style {
            fill: Some(c),
            ..Style::default()
        }
    }

    fn line(c: Color, w: f64) -> Style {
        Style {
            stroke: Some(c),
            stroke_width: w,
            ..Style::default()
        }
    }

    fn shape(fill: Color, stroke: Color, w: f64) -> Style {
        Style {
            fill: Some(fill),
            stroke: Some(stroke),
            stroke_width: w,
            ..Style::default()
        }
    }
}

/// パスの命令。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathCmd {
    /// 移動（x, y）
    MoveTo(f64, f64),
    /// 直線（x, y）
    LineTo(f64, f64),
    /// 2 次ベジェ（制御点, 終点）
    QuadTo {
        /// 制御点
        cx: f64,
        /// 中心の y
        cy: f64,
        /// 終点
        x: f64,
        /// 位置の y（px）。
        y: f64,
    },
    /// 円弧（SVG の `A` と同じ意味）
    ArcTo {
        /// 半径 x（`Rect` では角の丸み）
        rx: f64,
        /// 半径 y
        ry: f64,
        /// 楕円の回転（度）
        rotation: f64,
        /// 大きいほうの弧か
        large: bool,
        /// 時計回りか
        sweep: bool,
        /// 位置の x（px）。
        x: f64,
        /// 位置の y（px）。
        y: f64,
    },
    /// 閉じる
    Close,
}

/// 文字の基準位置（`x` が文字のどこに当たるか）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// 左端
    Start,
    /// 中央
    Middle,
    /// 右端
    End,
}

/// 図形そのもの。
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// 角丸つきの矩形（`rx` が 0 なら角は丸めない）
    Rect {
        /// 位置の x（px）。
        x: f64,
        /// 位置の y（px）。
        y: f64,
        /// 幅（px）。
        w: f64,
        /// 高さ（px）。
        h: f64,
        /// 半径 x（`Rect` では角の丸み）
        rx: f64,
        /// 塗りと線。
        style: Style,
    },
    /// 折れ線・曲線・多角形
    Path {
        /// 命令の並び。
        cmds: Vec<PathCmd>,
        /// 塗りと線。
        style: Style,
    },
    /// 線分
    Line {
        /// 始点の x
        x1: f64,
        /// 始点の y
        y1: f64,
        /// 終点の x
        x2: f64,
        /// 終点の y
        y2: f64,
        /// 塗りと線。
        style: Style,
    },
    /// 円
    Circle {
        /// 中心の x
        cx: f64,
        /// 中心の y
        cy: f64,
        /// 半径
        r: f64,
        /// 塗りと線。
        style: Style,
    },
    /// 文字
    Text {
        /// 位置の x（px）。
        x: f64,
        /// 位置の y（px）。
        y: f64,
        /// 文字列。
        text: String,
        /// `x` が文字のどこに当たるか。
        anchor: Anchor,
        /// 文字の大きさ（px）。
        size: f64,
        /// 太字か。
        bold: bool,
        /// 文字の色。
        color: Color,
    },
    /// 色の違う文字を 1 行につないだもの（凡例）。SVG では `<tspan>` になる
    RichText {
        /// 位置の x（px）。
        x: f64,
        /// 位置の y（px）。
        y: f64,
        /// 文字の並び（文字列, 色）。
        runs: Vec<(String, Color)>,
        /// 文字の大きさ（px）。
        size: f64,
    },
}

/// 飾り（ノード・ネット・レーン・列のどれでもないもの）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoration {
    /// 図の題と凡例の文章
    Title,
    /// 凡例の記号
    Legend,
}

/// 図形が「何の絵か」。画面でクリックされたとき、元のコードへ飛ぶのに使う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// ノード（`Netlist::nodes` の添字）の記号・ピン名・名前・定数
    Node(NodeId),
    /// ネット（駆動ノードと出力ピン名）の線・分岐点・バス幅・ネット名
    Net {
        /// 駆動するノード
        src: NodeId,
        /// その出力ピンの名前
        pin: String,
    },
    /// レーンの帯と名前
    Lane(String),
    /// 列（`index` は列の並びの添字、`zone` は領域 = FF の段数）の見出しと帯
    Column {
        /// 列の並びの添字
        index: usize,
        /// 領域（FF の段数）
        zone: u32,
    },
    /// 飾り
    Decoration(Decoration),
    /// ネットラベル（旗）と、ピンから旗までの短い線。同じネットの線と同じ鍵（駆動するノードと出力ピン）を持つので、
    /// 画面は旗を押したときに同じネットの線と旗を全部光らせられる。同じ入力ピンに来る旗は 1 つにまとめてあるので、鍵は複数ある。
    Flag {
        /// 旗が表すネット（駆動するノード（設計全体の添字）と、その出力ピンの名前）。1 つ以上。
        /// 同じピンに来る図の中のネットを先に、図の外から入るネットを後に並べる
        nets: Vec<(NodeId, String)>,
        /// 選んだ範囲の外とのつながりの旗なら、その向きと外側の相手。範囲の中どうしの旗は `None`。
        boundary: Option<FlagBoundary>,
        /// 連結が長くて縮めて書いたとき、全部の名前（SVG の `<title>`）。縮めていなければ `None`。
        title: Option<String>,
    },
}

/// 選んだ範囲の外とのつながりの旗が持つ、向きと外側の相手。画面で押したとき、`peers` の持ち主のブロックへ移るのに使う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagBoundary {
    /// 外から入る（受け側のピンの旗）なら `true`、外へ出る（駆動側のピンの旗）なら `false`
    pub input: bool,
    /// 外側の相手。入るときは駆動元のノード 1 つ、出るときは受け手のノード（出現順）
    pub peers: Vec<Peer>,
}

/// 選んだ範囲の外側の相手。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    /// 相手のノード（全体の `Netlist::nodes` の添字）
    pub node: NodeId,
    /// 相手のノードの持ち主（インスタンスの階層名。トップは `.`）
    pub owner: String,
}

/// 図形 1 つと、それが何の絵か。
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// 何の絵か。
    pub what: What,
    /// 図形。
    pub shape: Shape,
}

/// 図形リスト。後ろの図形ほど上に描く。
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// 図全体の幅（px）。
    pub width: f64,
    /// 図全体の高さ（px）。
    pub height: f64,
    /// 背景色。
    pub background: Color,
    /// 図形（後ろのものほど上に描く）。
    pub items: Vec<Item>,
}

const PALETTE: [u32; 7] = [
    0xeaf2fb, 0xebf6ed, 0xfdf4e3, 0xf6ebf5, 0xe8f4f4, 0xf9eeea, 0xf0f0f8,
];

/// 凡例（11px）の文字。色の違うところで区切る（旗の見本は旗の枠の色、定数は青）。
const LEGEND_RUNS: [(&str, u32); 4] = [
    ("▷ clk　○ 反転入力　● 分岐　⟲ ループ　", 0x444444),
    ("▭ ネットラベル", 0x8a6d00),
    ("　", 0x444444),
    ("定数", 0x0066cc),
];

/// 配置・配線に使ったネットリストと、図の外の世界（全体のネットリスト）との対応。
///
/// 絞った図は、選んだ部品だけを並べ直した小さなネットリストで配置・配線する。図形が持つノードの添字は
/// 画面が全体の `Netlist` から引くので、ここで全体の添字に直す。
#[derive(Clone, Copy, Default)]
pub struct SceneView<'a> {
    /// 配置に使ったノードごとの、全体の添字。`None` なら配置と全体が同じ添字（絞らない図）。
    /// 絞った図で全体のノードに当たらないもの（今は無い）は `None`。
    pub origin: Option<&'a [Option<NodeId>]>,
    /// 絞った図か（凡例が収まる幅まで図を広げる）。
    pub narrowed: bool,
    /// 描く範囲の外とのつながり（旗にする）。`Flag::ext` の添字で引く。
    pub ext: &'a [ExtLink],
    /// 題と凡例を描かない（その分、凡例のために図の幅を広げることもしない）。
    pub bare: bool,
    /// FF・FSM・メモリの上の名前を、図に書く名前にする（範囲からの相対の名前）。無ければそのまま。
    pub shorten: Option<&'a dyn Fn(&str) -> String>,
}

impl SceneView<'_> {
    fn short(&self, name: &str) -> String {
        match self.shorten {
            Some(f) => f(name),
            None => name.to_string(),
        }
    }

    fn node(&self, id: NodeId) -> NodeId {
        match self.origin {
            Some(o) => o.get(id).copied().flatten().unwrap_or(id),
            None => id,
        }
    }
}

/// 凡例（11px）を左端 12px から書いたときの右端（余白 12px を含む）の見積もり。半角 6.0px・全角 11.0px。
fn legend_width(text: &str) -> f64 {
    let w: f64 = text.chars().map(|c| if (c as u32) < 0x250 { 6.0 } else { 11.0 }).sum();
    (12.0 + w + 12.0).ceil()
}

struct Builder {
    items: Vec<Item>,
}

impl Builder {
    fn push(&mut self, what: &What, shape: Shape) {
        self.items.push(Item {
            what: what.clone(),
            shape,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        what: &What,
        x: f64,
        y: f64,
        text: impl Into<String>,
        anchor: Anchor,
        size: f64,
        bold: bool,
        color: Color,
    ) {
        self.push(
            what,
            Shape::Text {
                x,
                y,
                text: text.into(),
                anchor,
                size,
                bold,
                color,
            },
        );
    }
}

/// 配置・配線の結果から Scene を作る。
pub fn build(nl: &Netlist, an: &Analysis, lay: &Layout, rt: &Routing, title: &str) -> Scene {
    build_with(nl, an, lay, rt, title, SceneView::default())
}

/// `build` の、絞った図にも使える形（図形が持つノードの添字を `view` で全体の添字に直す）。
pub fn build_with(nl: &Netlist, an: &Analysis, lay: &Layout, rt: &Routing, title: &str, view: SceneView<'_>) -> Scene {
    let mut b = Builder { items: Vec::new() };
    let legend: String = LEGEND_RUNS.iter().map(|r| r.0).collect();
    // 絞った図は幅が狭くなりやすく、凡例（1 行）が図の右端で切れるので、凡例が収まる幅まで広げる（絞らない図は変えない）
    let (w, h) = (
        if view.narrowed && !view.bare { rt.width.max(legend_width(&legend)) } else { rt.width },
        rt.height,
    );

    if !view.bare {
        let deco = What::Decoration(Decoration::Title);
        b.text(&deco, 12.0, 22.0, title, Anchor::Start, 16.0, true, Color::BLACK);
        let deco = What::Decoration(Decoration::Legend);
        b.push(
            &deco,
            Shape::RichText {
                x: 12.0,
                y: 40.0,
                runs: LEGEND_RUNS.iter().map(|(t, c)| (t.to_string(), Color::hex(*c))).collect(),
                size: 11.0,
            },
        );
    }

    // レーン
    for (i, name) in lay.lanes.iter().enumerate() {
        let what = What::Lane(name.clone());
        let y0 = rt.lane_y[i];
        let lh = rt.lane_body[i] + crate::layout::LANE_PAD * 2.0 + rt.lane_extra[i] as f64 * crate::layout::TRACK;
        b.push(
            &what,
            Shape::Rect {
                x: 8.0,
                y: y0,
                w: w - 16.0,
                h: lh,
                rx: 6.0,
                style: Style::shape(Color::hex(PALETTE[i % PALETTE.len()]), Color::hex(0xcccccc), 1.0),
            },
        );
        b.text(&what, 16.0, y0 + 18.0, name.clone(), Anchor::Start, 13.0, true, Color::BLACK);
    }

    // FF の列を帯で示し、見出しを付ける
    for (ci, col) in lay.cols.iter().enumerate() {
        let what = What::Column {
            index: ci,
            zone: col.zone,
        };
        let cx = rt.xcol[ci] + rt.colw[ci] / 2.0;
        let heading = match col.kind {
            ColumnKind::Ff => {
                b.push(
                    &what,
                    Shape::Rect {
                        x: rt.xcol[ci] - 6.0,
                        y: 58.0,
                        w: rt.colw[ci] + 12.0,
                        h: h - 66.0,
                        rx: 0.0,
                        style: Style {
                            opacity: 0.10,
                            ..Style::filled(Color::hex(0x888888))
                        },
                    },
                );
                format!("FF {}段目", col.zone)
            }
            ColumnKind::In => "入力".to_string(),
            ColumnKind::Out => "出力".to_string(),
            ColumnKind::Comb => continue,
        };
        b.text(&what, cx, 72.0, heading, Anchor::Middle, 11.0, true, Color::BLACK);
    }

    // 配線
    for net in &rt.nets {
        let what = What::Net {
            src: view.node(net.src),
            pin: net.spin.clone(),
        };
        if net.segs.is_empty() {
            continue;
        }
        let sw = if net.width > 1 { 2.6 } else { 1.2 };
        let mut cmds = Vec::with_capacity(net.segs.len() * 2);
        for s in &net.segs {
            cmds.push(PathCmd::MoveTo(s.x1, s.y1));
            cmds.push(PathCmd::LineTo(s.x2, s.y2));
        }
        b.push(
            &what,
            Shape::Path {
                cmds,
                style: Style {
                    cap: LineCap::Square,
                    ..Style::line(Color::WIRE, sw)
                },
            },
        );
        for &(x, y) in &net.junctions {
            b.push(
                &what,
                Shape::Circle {
                    cx: x,
                    cy: y,
                    r: 3.2,
                    style: Style::filled(Color::WIRE),
                },
            );
        }
        // バス幅と、名前付きネットのラベル
        let Some(first) = net.segs.first() else { continue };
        let (x1, y1) = (first.x1, first.y1);
        let mut lab: Vec<String> = Vec::new();
        if net.width > 1 && !net.flagged {
            b.push(
                &what,
                Shape::Line {
                    x1: x1 + 9.0,
                    y1: y1 + 5.0,
                    x2: x1 + 15.0,
                    y2: y1 - 5.0,
                    style: Style::line(Color::WIRE, 1.0),
                },
            );
            lab.push(net.width.to_string());
        }
        let src = &nl.nodes[net.src];
        if src.kind == NodeKind::Comb
            && !net.flagged
            && let Some(name) = src.net.as_deref().filter(|s| !s.is_empty())
        {
            lab.push(name.to_string());
        }
        if !lab.is_empty() {
            b.text(&what, x1 + 17.0, y1 - 4.0, lab.join(" "), Anchor::Start, 9.0, false, Color::hex(0x333333));
        }
    }

    // 旗（ネットラベル）
    for f in &rt.flags {
        draw_flag(&mut b, f, view);
    }

    // 部品（ノードの並びの順）
    for id in 0..nl.nodes.len() {
        if lay.col_of[id].is_some() {
            draw_node(&mut b, nl, an, lay, rt, id, view);
        }
    }

    Scene {
        width: w,
        height: h,
        background: Color::WHITE,
        items: b.items,
    }
}

/// 旗の図形（ピンからの短い線・五角形・文字）。
fn draw_flag(b: &mut Builder, f: &Flag, view: SceneView<'_>) {
    // 図の中のネットは配線と同じ鍵。図の外とつながる旗は、境界の情報と、外から入るネットの鍵も `ExtLink` から
    let mut nets: Vec<(NodeId, String)> = f.nets.iter().map(|(n, p)| (view.node(*n), p.clone())).collect();
    let mut boundary = None;
    if let Some(l) = f.ext.and_then(|i| view.ext.get(i)) {
        for n in &l.nets {
            let key = (n.src, n.src_pin.clone());
            if !nets.contains(&key) {
                nets.push(key);
            }
        }
        boundary = Some(FlagBoundary { input: l.input, peers: l.peers.clone() });
    }
    if nets.is_empty() {
        return;
    }
    let what = What::Flag { nets, boundary, title: f.title.clone() };
    let wire_w = if f.width > 1 { 2.6 } else { 1.2 };
    let style = Style { cap: LineCap::Square, ..Style::line(Color::WIRE, wire_w) };
    match f.stub.as_slice() {
        [one] => b.push(&what, Shape::Line { x1: one.x1, y1: one.y1, x2: one.x2, y2: one.y2, style }),
        many => {
            // 折れた線（下向きのピン）は 1 本の折れ線にする
            let mut cmds = Vec::with_capacity(many.len() + 1);
            for (k, s) in many.iter().enumerate() {
                if k == 0 {
                    cmds.push(PathCmd::MoveTo(s.x1, s.y1));
                }
                cmds.push(PathCmd::LineTo(s.x2, s.y2));
            }
            b.push(&what, Shape::Path { cmds, style });
        }
    }
    let sw = if f.width > 1 { 2.0 } else { 1.1 };
    let (x, y, t) = (f.x, f.y, f.w);
    let cmds = vec![
        PathCmd::MoveTo(x, y - 7.0),
        PathCmd::LineTo(x + t - 6.0, y - 7.0),
        PathCmd::LineTo(x + t, y),
        PathCmd::LineTo(x + t - 6.0, y + 7.0),
        PathCmd::LineTo(x, y + 7.0),
        PathCmd::Close,
    ];
    b.push(&what, Shape::Path { cmds, style: Style::shape(Color::FLAG_FILL, Color::FLAG_EDGE, sw) });
    b.text(&what, x + 5.0, y + 3.5, f.text.clone(), Anchor::Start, 10.0, false, Color::FLAG_TEXT);
}

/// 演算の記号（`+ − ×`、比較は `== !=` など）。
fn op_symbol(op: Option<&CellOp>) -> &'static str {
    match op {
        Some(CellOp::Add) => "+",
        Some(CellOp::Sub) | Some(CellOp::Neg) => "−",
        Some(CellOp::Mul) => "×",
        Some(CellOp::Eq) => "==",
        Some(CellOp::Ne) => "!=",
        Some(CellOp::Lt) => "<",
        Some(CellOp::Le) => "≤",
        Some(CellOp::Gt) => ">",
        Some(CellOp::Ge) => "≥",
        Some(CellOp::Eqx) => "===",
        Some(CellOp::Nex) => "!==",
        _ => "?",
    }
}

/// リセット値（2 進の文字列）を 10 進にする。読めなければ 0（Python 版の `pint`）。
fn reset_decimal(bits: &str) -> String {
    if bits.is_empty() || !bits.chars().all(|c| c == '0' || c == '1') {
        return "0".to_string();
    }
    crate::netlist::decimal_of_bits(bits.chars().rev().map(|c| c == '1'))
}

fn draw_node(b: &mut Builder, nl: &Netlist, an: &Analysis, lay: &Layout, rt: &Routing, id: NodeId, view: SceneView<'_>) {
    let n = &nl.nodes[id];
    let g = &lay.geoms[id];
    let what = What::Node(view.node(id));
    let (x, y, w, h) = (rt.x[id], rt.y[id], g.w, g.h);
    let st = Style::shape(Color::WHITE, Color::INK, 1.5);
    let ink = |wd: f64| Style::line(Color::INK, wd);
    let clock_mark = |b: &mut Builder| {
        b.push(
            &what,
            Shape::Path {
                cmds: vec![
                    PathCmd::MoveTo(x, y + h - 16.0),
                    PathCmd::LineTo(x + 9.0, y + h - 10.0),
                    PathCmd::LineTo(x, y + h - 4.0),
                ],
                style: ink(1.3),
            },
        );
    };
    let out_label = |pin: &str| -> String {
        n.outs
            .iter()
            .find(|o| o.name == pin)
            .map(|o| o.label.clone().unwrap_or_else(|| o.name.clone()))
            .unwrap_or_else(|| pin.to_string())
    };

    match g.symbol {
        Symbol::Fsm | Symbol::Mem => {
            // FSM は薄黄色、メモリは薄青色の角丸矩形。上部の仕切り線の上に題を書く
            let is_fsm = g.symbol == Symbol::Fsm;
            let fill = Color::hex(if is_fsm { 0xfffbe6 } else { 0xeef6ff });
            b.push(
                &what,
                Shape::Rect {
                    x,
                    y,
                    w,
                    h,
                    rx: 4.0,
                    style: Style::shape(fill, Color::INK, 1.8),
                },
            );
            b.push(
                &what,
                Shape::Line {
                    x1: x,
                    y1: y + 18.0,
                    x2: x + w,
                    y2: y + 18.0,
                    style: ink(1.0),
                },
            );
            let title = if is_fsm {
                "FSM".to_string()
            } else {
                crate::layout::mem_title(n.mem.as_ref())
            };
            b.text(&what, x + w / 2.0, y + 13.0, title, Anchor::Middle, 10.0, true, Color::BLACK);
            clock_mark(b);
            for pin in &g.pins {
                match pin.input {
                    None => b.text(
                        &what,
                        x + w - 5.0,
                        y + pin.dy + 3.0,
                        out_label(&pin.name),
                        Anchor::End,
                        9.0,
                        false,
                        Color::BLACK,
                    ),
                    Some(k) => b.text(
                        &what,
                        x + 6.0,
                        y + pin.dy + 3.0,
                        // FSM の入力の名前は、図のほかの名前と同じ短い名前の決まりで
                        if is_fsm { view.short(&n.ins[k].label) } else { n.ins[k].label.clone() },
                        Anchor::Start,
                        9.0,
                        false,
                        Color::BLACK,
                    ),
                }
            }
            b.text(&what, x + w / 2.0, y - 4.0, view.short(&n.name), Anchor::Middle, 11.0, true, Color::BLACK);
            if is_fsm && let Some(info) = &n.fsm_info {
                // 状態の一覧。遷移は別の図（状態遷移図）に出す
                let names: Vec<&str> = info.states.iter().map(|s| s.name.as_str()).collect();
                b.text(
                    &what,
                    x + w / 2.0,
                    y + h + 11.0,
                    format!("{}（状態遷移図は別図）", names.join("/")),
                    Anchor::Middle,
                    9.0,
                    false,
                    Color::hex(0x555555),
                );
            }
        }
        Symbol::Ff => {
            b.push(
                &what,
                Shape::Rect {
                    x,
                    y,
                    w,
                    h,
                    rx: 0.0,
                    style: st,
                },
            );
            clock_mark(b);
            for pin in &g.pins {
                match pin.input {
                    None => b.text(&what, x + w - 5.0, pin.dy + y + 4.0, "Q", Anchor::End, 10.0, false, Color::BLACK),
                    Some(k) => b.text(
                        &what,
                        x + 5.0,
                        pin.dy + y + 4.0,
                        n.ins[k].label.clone(),
                        Anchor::Start,
                        10.0,
                        false,
                        Color::BLACK,
                    ),
                }
            }
            let mark = if an.looped[id] { " ⟲" } else { "" };
            b.text(
                &what,
                x + w / 2.0,
                y - 4.0,
                format!("{}{}", view.short(&n.name), mark),
                Anchor::Middle,
                11.0,
                true,
                Color::BLACK,
            );
            let bw = n.outs.first().map_or(0, |o| o.bits.len());
            let mut info = format!("{bw}b");
            if let Some(rv) = n.reset_value.as_deref().filter(|s| !s.is_empty()) {
                info.push_str(&format!(" rst={}", reset_decimal(rv)));
            }
            b.text(&what, x + w / 2.0, y + h + 11.0, info, Anchor::Middle, 9.0, false, Color::hex(0x555555));
        }
        Symbol::Mux => {
            b.push(
                &what,
                Shape::Path {
                    cmds: vec![
                        PathCmd::MoveTo(x, y),
                        PathCmd::LineTo(x + w, y + 10.0),
                        PathCmd::LineTo(x + w, y + h - 10.0),
                        PathCmd::LineTo(x, y + h),
                        PathCmd::Close,
                    ],
                    style: st,
                },
            );
            for pin in &g.pins {
                if let Some(k) = pin.input
                    && n.ins[k].side == Side::Left
                {
                    b.text(
                        &what,
                        x + 4.0,
                        y + pin.dy + 3.0,
                        n.ins[k].label.clone(),
                        Anchor::Start,
                        8.0,
                        false,
                        Color::BLACK,
                    );
                }
            }
        }
        Symbol::Arith => {
            let r = w.min(h) / 2.0;
            b.push(
                &what,
                Shape::Circle {
                    cx: x + w / 2.0,
                    cy: y + h / 2.0,
                    r,
                    style: st,
                },
            );
            b.text(
                &what,
                x + w / 2.0,
                y + h / 2.0 + 6.0,
                op_symbol(n.op.as_ref()),
                Anchor::Middle,
                17.0,
                false,
                Color::BLACK,
            );
        }
        Symbol::Cmp => {
            b.push(
                &what,
                Shape::Rect {
                    x,
                    y,
                    w,
                    h,
                    rx: 4.0,
                    style: st,
                },
            );
            // 定数側のピンは描かず、記号に書き込む（B を優先）
            let c = g
                .const_in
                .get("B")
                .or_else(|| g.const_in.get("A"))
                .map_or("", String::as_str);
            let text = if c.is_empty() {
                op_symbol(n.op.as_ref()).to_string()
            } else {
                format!("{} {}", op_symbol(n.op.as_ref()), c)
            };
            b.text(&what, x + w / 2.0, y + h / 2.0 + 4.0, text, Anchor::Middle, 11.0, false, Color::BLACK);
        }
        Symbol::And | Symbol::Or | Symbol::Xor => {
            let cmds = if g.symbol == Symbol::And {
                vec![
                    PathCmd::MoveTo(x, y),
                    PathCmd::LineTo(x + w - h / 2.0, y),
                    PathCmd::ArcTo {
                        rx: h / 2.0,
                        ry: h / 2.0,
                        rotation: 0.0,
                        large: false,
                        sweep: true,
                        x: x + w - h / 2.0,
                        y: y + h,
                    },
                    PathCmd::LineTo(x, y + h),
                    PathCmd::Close,
                ]
            } else {
                vec![
                    PathCmd::MoveTo(x, y),
                    PathCmd::QuadTo {
                        cx: x + w * 0.55,
                        cy: y,
                        x: x + w,
                        y: y + h / 2.0,
                    },
                    PathCmd::QuadTo {
                        cx: x + w * 0.55,
                        cy: y + h,
                        x,
                        y: y + h,
                    },
                    PathCmd::QuadTo {
                        cx: x + w * 0.3,
                        cy: y + h / 2.0,
                        x,
                        y,
                    },
                    PathCmd::Close,
                ]
            };
            b.push(&what, Shape::Path { cmds, style: st });
            if g.symbol == Symbol::Xor {
                b.push(
                    &what,
                    Shape::Path {
                        cmds: vec![
                            PathCmd::MoveTo(x - 5.0, y),
                            PathCmd::QuadTo {
                                cx: x + w * 0.3 - 5.0,
                                cy: y + h / 2.0,
                                x: x - 5.0,
                                y: y + h,
                            },
                        ],
                        style: ink(1.5),
                    },
                );
            }
            let op = n.op.as_ref();
            if matches!(
                op,
                Some(CellOp::ReduceAnd | CellOp::ReduceOr | CellOp::ReduceBool | CellOp::ReduceXor | CellOp::ReduceXnor)
            ) {
                b.text(&what, x + w * 0.42, y + h / 2.0 + 4.0, "red", Anchor::Middle, 9.0, false, Color::hex(0x555555));
            }
            if matches!(op, Some(CellOp::Xnor | CellOp::ReduceXnor)) {
                b.push(
                    &what,
                    Shape::Circle {
                        cx: x + w + 4.0,
                        cy: y + h / 2.0,
                        r: 4.0,
                        style: st,
                    },
                );
            }
        }
        Symbol::Not => {
            b.push(
                &what,
                Shape::Path {
                    cmds: vec![
                        PathCmd::MoveTo(x, y),
                        PathCmd::LineTo(x + w - 8.0, y + h / 2.0),
                        PathCmd::LineTo(x, y + h),
                        PathCmd::Close,
                    ],
                    style: st,
                },
            );
            b.push(
                &what,
                Shape::Circle {
                    cx: x + w - 4.0,
                    cy: y + h / 2.0,
                    r: 4.0,
                    style: st,
                },
            );
        }
        Symbol::Port => {
            let cmds = if n.kind == NodeKind::In {
                vec![
                    PathCmd::MoveTo(x, y),
                    PathCmd::LineTo(x + w - 10.0, y),
                    PathCmd::LineTo(x + w, y + h / 2.0),
                    PathCmd::LineTo(x + w - 10.0, y + h),
                    PathCmd::LineTo(x, y + h),
                    PathCmd::Close,
                ]
            } else {
                vec![
                    PathCmd::MoveTo(x + 10.0, y),
                    PathCmd::LineTo(x + w, y),
                    PathCmd::LineTo(x + w, y + h),
                    PathCmd::LineTo(x + 10.0, y + h),
                    PathCmd::LineTo(x, y + h / 2.0),
                    PathCmd::Close,
                ]
            };
            let style = Style::shape(Color::WHITE, Color::INK, 1.3);
            b.push(&what, Shape::Path { cmds, style });
            b.text(&what, x + w / 2.0, y + h / 2.0 + 4.0, n.name.clone(), Anchor::Middle, 11.0, true, Color::BLACK);
        }
        Symbol::Box => {
            b.push(
                &what,
                Shape::Rect {
                    x,
                    y,
                    w,
                    h,
                    rx: 3.0,
                    style: st,
                },
            );
            let ty = match &n.op {
                Some(CellOp::Other(t)) => t.trim_start_matches('$').to_string(),
                _ => "?".to_string(),
            };
            b.text(&what, x + w / 2.0, y + h / 2.0 + 4.0, ty, Anchor::Middle, 9.0, false, Color::BLACK);
        }
    }

    // 反転入力の○と、定数入力のラベル
    for pin in &g.pins {
        let Some(k) = pin.input else { continue };
        let p = &n.ins[k];
        let (ax, ay) = (x + pin.dx, y + pin.dy);
        if p.inverted {
            b.push(
                &what,
                Shape::Circle {
                    cx: ax - 4.0,
                    cy: ay,
                    r: 3.5,
                    style: Style::shape(Color::WHITE, Color::INK, 1.2),
                },
            );
        }
        if g.symbol != Symbol::Cmp
            && let Some(v) = g.const_in.get(&p.name)
        {
            if p.side == Side::Bottom {
                b.text(&what, ax, ay + 18.0, v.clone(), Anchor::Middle, 9.0, false, Color::CONST);
            } else {
                b.push(
                    &what,
                    Shape::Line {
                        x1: ax - 10.0,
                        y1: ay,
                        x2: ax,
                        y2: ay,
                        style: Style::line(Color::CONST, 1.0),
                    },
                );
                b.text(&what, ax - 12.0, ay + 3.0, v.clone(), Anchor::End, 9.0, false, Color::CONST);
            }
        }
    }
}
