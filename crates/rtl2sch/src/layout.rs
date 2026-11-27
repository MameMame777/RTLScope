//! 記号の形・寸法・ピンの相対座標・列の割り当て・レーンの順・レーン内の y（仕様書 §6.1・§6.2、§5.4・§5.5）。
//!
//! SVG の文字列は作らない。数値の結果だけを返し、配線は `route`、図形は `scene` が受け持つ。
//!
//! Python 版（`shape_of`・`layout_pins`・`place`）と座標を変えずに、毎回全ノードをなめる所を索引に直してある：
//! 列ごとの部品の表（`col_members`）を先に作り、レーン内の y はその表を列の順に回して決める。

use std::collections::HashMap;

use indexmap::IndexMap;

use crate::analysis::Analysis;
use crate::netlist::{CellOp, Netlist, Node, NodeId, NodeKind, Side};

/// ピン間隔
pub const PITCH: f64 = 18.0;
/// 配線トラック間隔
pub const TRACK: f64 = 8.0;
/// 縦に並ぶ部品の間（名前などを書く余白）
pub const GAP: f64 = 30.0;
/// レーンの帯の上下の余白（px）。
pub const LANE_PAD: f64 = 26.0;
/// 左余白
pub const LEFT: f64 = 100.0;
/// 下向きのピンの旗：部品の下端から旗の中心までの距離（px）。ここまで線を下ろして、左へ折れる。
pub const BOTTOM_FLAG_DROP: f64 = 12.0;
/// 下向きのピンに旗を置くために、部品の下に空ける高さ（px。線＋旗の半分の高さ＋すき間）。
pub const BOTTOM_FLAG_SPACE: f64 = 24.0;

/// 記号の形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symbol {
    /// 状態機械（薄黄色の角丸矩形）
    Fsm,
    /// メモリ（薄青色の角丸矩形）
    Mem,
    /// FF（矩形に三角のクロック印）
    Ff,
    /// 選択器（台形）
    Mux,
    /// 加減乗算（円に + − ×）
    Arith,
    /// AND ゲート
    And,
    /// OR ゲート
    Or,
    /// XOR ゲート
    Xor,
    /// NOT ゲート（三角に○）
    Not,
    /// 比較（角丸矩形に `== 2'd1` のように定数ごと書く）
    Cmp,
    /// 入力・出力ポート
    Port,
    /// その他（矩形に型名）
    Box,
}

/// ノードの記号を決める（Python 版の `shape_of`）。
///
/// ラッチは FF ではない（依頼者の決定）ので、`Other("$dlatch")` として `Box` になる。
pub fn symbol_of(n: &Node) -> Symbol {
    match n.kind {
        NodeKind::Fsm => Symbol::Fsm,
        NodeKind::Mem => Symbol::Mem,
        NodeKind::Ff => Symbol::Ff,
        NodeKind::In | NodeKind::Out => Symbol::Port,
        NodeKind::Comb => match &n.op {
            Some(op) => match op {
                CellOp::Mux | CellOp::Pmux => Symbol::Mux,
                CellOp::Add | CellOp::Sub | CellOp::Mul | CellOp::Neg => Symbol::Arith,
                CellOp::And | CellOp::LogicAnd | CellOp::ReduceAnd => Symbol::And,
                CellOp::Or | CellOp::LogicOr | CellOp::ReduceOr | CellOp::ReduceBool => Symbol::Or,
                CellOp::Xor | CellOp::Xnor | CellOp::ReduceXor | CellOp::ReduceXnor => Symbol::Xor,
                CellOp::Not | CellOp::LogicNot => Symbol::Not,
                CellOp::Eq
                | CellOp::Ne
                | CellOp::Lt
                | CellOp::Le
                | CellOp::Gt
                | CellOp::Ge
                | CellOp::Eqx
                | CellOp::Nex => Symbol::Cmp,
                CellOp::Other(_) => Symbol::Box,
            },
            None => Symbol::Box,
        },
    }
}

/// 描くピン 1 本。座標はノードの左上からの相対。
#[derive(Debug, Clone)]
pub struct PinGeom {
    /// ピン名（Yosys のピン名）。
    pub name: String,
    /// 横の位置（px。左端が 0）。
    pub dx: f64,
    /// 縦の位置（px。上端が 0）。
    pub dy: f64,
    /// 入力ピンなら `Node::ins` の添字。出力ピンは `None`。
    pub input: Option<usize>,
}

/// ノード 1 つの寸法とピンの位置。
#[derive(Debug, Clone)]
pub struct NodeGeom {
    /// 記号の形。
    pub symbol: Symbol,
    /// 幅（px）。
    pub w: f64,
    /// 高さ（px。名前を書く `label_h` は含まない）。
    pub h: f64,
    /// 名前を上に書くぶんの高さ（FF・FSM・メモリは 14）
    pub label_h: f64,
    /// 部品の下に空ける高さ（px）。下向きのピンに信号がつながっていて旗を置くとき（`PlaceOptions::bottom_flags`）だけ
    /// `BOTTOM_FLAG_SPACE`、ほかは 0。部品の下に並ぶ部品・配線の空き・レーンの高さは、`h` にこの分を足して決める
    pub below: f64,
    /// 描くピン（入力は左→下の順、出力は最後）。配線しない定数ピンは入っていない。
    pub pins: Vec<PinGeom>,
    /// ピン名 → `pins` の添字。同じ名前があれば後のもの（Python 版の dict と同じ）。
    pub by_name: HashMap<String, usize>,
    /// 全ビットが定数のピンの表記（ピンの横に青字で出す）。
    pub const_in: IndexMap<String, String>,
}

impl NodeGeom {
    /// 名前でピンを探す。描かないピン（配線しない定数ピン）は `None`。
    pub fn pin(&self, name: &str) -> Option<&PinGeom> {
        self.by_name.get(name).and_then(|&i| self.pins.get(i))
    }
}

/// 列の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnKind {
    /// 入力ポートの列
    In,
    /// 組み合わせの小列（`sub` は FF 側から数えた深さ）
    Comb,
    /// FF の列
    Ff,
    /// 出力ポートの列
    Out,
}

/// 列 1 つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// 領域（k 段目の FF の手前が領域 k。入力は 0、出力は `out_zone`）
    pub zone: u32,
    /// 列の種類。
    pub kind: ColumnKind,
    /// 組み合わせの小列のとき、FF 側から数えた深さ（それ以外は 0）。
    pub sub: u32,
}

/// 配置の結果。
#[derive(Debug, Clone)]
pub struct Layout {
    /// ノードごとの寸法・ピン（`Netlist::nodes` と同じ添字）
    pub geoms: Vec<NodeGeom>,
    /// 列（左から右の順）。
    pub cols: Vec<Column>,
    /// ノードの列。レーンの無いノード（どこにもつながらないポート）は描かないので `None`。
    pub col_of: Vec<Option<usize>>,
    /// レーンの名前（上から下の順）
    pub lanes: Vec<String>,
    /// ノードのレーンの添字（`lanes` の）
    pub lane_of: Vec<Option<usize>>,
    /// レーン内の相対 y（レーンの上端が 0）
    pub ly: Vec<f64>,
    /// 列ごとの部品（ノードの並びの順）
    pub col_members: Vec<Vec<NodeId>>,
    /// 辺ごとの (出力ピンの添字, 入力ピンの添字)。どちらかのピンを描かないなら `None`。
    pub edge_pins: Vec<Option<(usize, usize)>>,
}

/// メモリの記号の枠の最小幅（Python 版の固定幅）。
pub const MEM_MIN_WIDTH: f64 = 96.0;
/// 題（太字 10px）の半角（U+024F まで）1 文字の幅の見積もり。実測では `RAM 16×17b ` の 11 文字が約 62px（平均 5.7）で、
/// 大文字の多い題でも足りるように 6.0 にした。
const TITLE_NARROW_EM: f64 = 6.0;
/// 題の全角 1 文字の幅（10px の全角は 10px）。
const TITLE_WIDE_EM: f64 = 10.0;
/// 題の左右の余白（片側）。題が枠線にかからず、広がりすぎない最小の値。
pub const TITLE_SIDE_MARGIN: f64 = 6.0;

/// メモリの記号の題（`RAM 16×17b 非同期読出` など）。記号の幅の見積もりと、描くときの文字で同じものを使う。
pub fn mem_title(mem: Option<&crate::netlist::MemInfo>) -> String {
    let (depth, width, sync) = mem.map_or((0, 0, false), |m| (m.depth, m.width, m.sync_read));
    let read = if sync {
        "同期読出"
    } else {
        "非同期読出"
    };
    format!("RAM {depth}×{width}b {read}")
}

/// メモリの記号の枠の幅（96 と、題が収まる幅の大きいほう）。題の幅は文字数から見積もる
/// （フォントの実測は描画の側にしか無いため、半角と全角で 1 文字の幅を分けて数える）。
/// 整数に切り上げて、座標が 96 のときと同じく端数にならないようにする。
pub fn mem_frame_width(title: &str) -> f64 {
    MEM_MIN_WIDTH.max((title_text_width(title) + 2.0 * TITLE_SIDE_MARGIN).ceil())
}

/// 題の文字の幅の見積もり（余白を含まない。px）。
pub fn title_text_width(title: &str) -> f64 {
    title
        .chars()
        .map(|c| {
            if (c as u32) < 0x250 {
                TITLE_NARROW_EM
            } else {
                TITLE_WIDE_EM
            }
        })
        .sum()
}

/// ポートの記号の幅の下限（px）。名前が短いときはこの幅のまま。
pub const PORT_WIDTH: f64 = 86.0;
/// ポートの名前（太字 11px）の半角 1 文字の幅の見積もり。
const PORT_NARROW_EM: f64 = 7.0;
/// ポートの名前の全角 1 文字の幅（11px の全角は 11px）。
const PORT_WIDE_EM: f64 = 11.0;
/// ポートの記号の片側の余白。五角形の先の斜め（10px）と、文字と枠の間（4px）。名前は記号の中央に置くので、両側に同じだけ取る。
const PORT_SIDE_MARGIN: f64 = 14.0;

/// ポートの記号の幅：名前が収まる幅と、下限（`PORT_WIDTH`）の大きいほう。文字の幅は文字数から見積もり、整数に切り上げる。
pub fn port_width(name: &str) -> f64 {
    let text: f64 = name
        .chars()
        .map(|c| if (c as u32) < 0x250 { PORT_NARROW_EM } else { PORT_WIDE_EM })
        .sum();
    PORT_WIDTH.max((text + 2.0 * PORT_SIDE_MARGIN).ceil())
}

/// 配置の指定。
#[derive(Debug, Clone, Copy, Default)]
pub struct PlaceOptions {
    /// 描く部品の無い列を外す。絞った図で使う（段数の見出しは全体の段数のまま、列だけ詰める）。
    /// 外さなければ、全体の図と同じく全部の列を残す。
    pub drop_empty_columns: bool,
    /// 下向きのピンに信号がつながっている部品の下に、旗の分の高さを空ける（旗を描くとき。`labels = none` では不要）。
    pub bottom_flags: bool,
}

/// 下向きのピンに信号（定数でないビット）がつながっているか。
fn has_bottom_signal(nl: &Netlist, g: &NodeGeom, id: NodeId) -> bool {
    g.pins.iter().any(|p| {
        p.input.is_some_and(|k| {
            let pin = &nl.nodes[id].ins[k];
            pin.side == Side::Bottom && pin.bits.iter().any(|b| b.is_net())
        })
    })
}

/// ノードの寸法とピンの相対座標を決める（Python 版の `layout_pins`）。
///
/// FSM の幅はピン名の文字数で決まる（入力は式やネット名、出力はネット名か遷移表から決めた名前）。
/// ピン名が式に変わると FSM が広がり、FSM の列から右の x が変わる。
pub fn layout_pins(nl: &Netlist, id: NodeId) -> NodeGeom {
    let n = &nl.nodes[id];
    let sh = symbol_of(n);

    // 定数だけのピンは配線しない（ラベルで示す）。比較器・算術の定数側は記号に書き込む
    let mut const_in: IndexMap<String, String> = IndexMap::new();
    let mut live: Vec<usize> = Vec::new();
    for (i, p) in n.ins.iter().enumerate() {
        let all_const = !p.bits.iter().any(|b| b.is_net());
        if all_const {
            let c = nl
                .consts
                .get(&(id, p.name.clone()))
                .cloned()
                .unwrap_or_else(|| "?".to_string());
            const_in.insert(p.name.clone(), c);
            if matches!(sh, Symbol::Cmp | Symbol::Arith) {
                continue;
            }
            if sh == Symbol::Ff && matches!(p.name.as_str(), "SRST" | "ARST" | "EN") {
                continue;
            }
        }
        live.push(i);
    }
    let left: Vec<usize> = live
        .iter()
        .copied()
        .filter(|&i| n.ins[i].side == Side::Left)
        .collect();
    let bottom: Vec<usize> = live
        .iter()
        .copied()
        .filter(|&i| n.ins[i].side == Side::Bottom)
        .collect();
    let nl_ = left.len().max(1);
    let nout = n.outs.len().max(1);
    let nlf = nl_ as f64;

    let (w, h) = match sh {
        Symbol::Fsm => {
            let li = left
                .iter()
                .map(|&i| n.ins[i].label.chars().count())
                .max()
                .unwrap_or(2);
            let lo = n
                .outs
                .iter()
                .map(|o| o.label.as_deref().unwrap_or(&o.name).chars().count())
                .max()
                .unwrap_or(2);
            let w = 110i64.max((6.2 * (li + lo) as f64) as i64 + 26) as f64;
            (w, nl_.max(nout) as f64 * PITCH + 34.0)
        }
        Symbol::Mem => (
            mem_frame_width(&mem_title(n.mem.as_ref())),
            (nlf * PITCH + 34.0).max(70.0),
        ),
        Symbol::Ff => (64.0, (nlf * PITCH + 22.0).max(52.0)),
        Symbol::Mux => (30.0, (nlf * PITCH + 10.0).max(46.0)),
        Symbol::Port => (port_width(&n.name), 22.0),
        Symbol::Arith => (34.0, if nl_ <= 2 { 34.0 } else { nlf * PITCH }),
        Symbol::And | Symbol::Or | Symbol::Xor => (38.0, (nlf * PITCH + 4.0).max(30.0)),
        Symbol::Not => (30.0, 24.0),
        Symbol::Cmp => (54.0, (nlf * PITCH + 6.0).max(26.0)),
        Symbol::Box => (60.0, (nlf * PITCH + 8.0).max(30.0)),
    };

    let mut pins: Vec<PinGeom> = Vec::new();
    let mut push = |name: &str, dx: f64, dy: f64, input: Option<usize>| {
        pins.push(PinGeom {
            name: name.to_string(),
            dx,
            dy,
            input,
        });
    };
    match sh {
        Symbol::Fsm | Symbol::Mem => {
            let top = 30.0;
            for (i, &pi) in left.iter().enumerate() {
                push(&n.ins[pi].name, 0.0, top + i as f64 * PITCH, Some(pi));
            }
            for (j, o) in n.outs.iter().enumerate() {
                push(&o.name, w, top + j as f64 * PITCH, None);
            }
        }
        Symbol::Ff => {
            for (i, &pi) in left.iter().enumerate() {
                push(&n.ins[pi].name, 0.0, 14.0 + i as f64 * PITCH, Some(pi));
            }
            // Q は D と同じ高さ → パイプラインが一直線になる
            push("Q", w, 14.0, None);
        }
        _ => {
            if nl_ == 1 && !left.is_empty() {
                push(&n.ins[left[0]].name, 0.0, h / 2.0, Some(left[0]));
            } else {
                for (i, &pi) in left.iter().enumerate() {
                    let off = (h - (nlf - 1.0) * PITCH) / 2.0;
                    push(&n.ins[pi].name, 0.0, off + i as f64 * PITCH, Some(pi));
                }
            }
            for &pi in &bottom {
                let dy = h - if sh == Symbol::Mux { 5.0 } else { 0.0 };
                push(&n.ins[pi].name, w / 2.0, dy, Some(pi));
            }
            for o in &n.outs {
                push(&o.name, w, h / 2.0, None);
            }
        }
    }
    let mut by_name = HashMap::new();
    for (i, p) in pins.iter().enumerate() {
        by_name.insert(p.name.clone(), i);
    }
    let label_h = if matches!(sh, Symbol::Ff | Symbol::Fsm | Symbol::Mem) {
        14.0
    } else {
        0.0
    };
    NodeGeom {
        symbol: sh,
        w,
        h,
        label_h,
        below: 0.0,
        pins,
        by_name,
        const_in,
    }
}

/// 列の割り当て・レーンの順・レーン内の y（Python 版の `place`）。
///
/// `order` があればレーンの並びはそれ（重複は最初のものだけ）。無ければ「そのレーンの最左の列」の順。
pub fn place(nl: &Netlist, an: &Analysis, order: &[String]) -> Layout {
    place_with(nl, an, order, PlaceOptions::default())
}

/// `place` の、列を詰められる形（絞った図で使う）。
pub fn place_with(nl: &Netlist, an: &Analysis, order: &[String], opts: PlaceOptions) -> Layout {
    let n = nl.nodes.len();
    let mut geoms: Vec<NodeGeom> = (0..n).map(|i| layout_pins(nl, i)).collect();
    if opts.bottom_flags {
        for (i, g) in geoms.iter_mut().enumerate() {
            if has_bottom_signal(nl, g, i) {
                g.below = BOTTOM_FLAG_SPACE;
            }
        }
    }
    let out_zone = an.out_zone.max(1);
    let max_stage = an.max_stage;

    // 辺の両端のピンを先に引いておく（毎回名前で探さない）
    let edge_pins: Vec<Option<(usize, usize)>> = nl
        .edges
        .iter()
        .map(|e| {
            let sp = geoms[e.src].by_name.get(&e.spin).copied()?;
            let dp = geoms[e.dst].by_name.get(&e.dpin).copied()?;
            Some((sp, dp))
        })
        .collect();

    // 領域ごとの最大の深さ → 列
    let zone_of = |i: NodeId| an.zone[i].clamp(1, out_zone);
    let nz = out_zone as usize + 1;
    let mut cz = vec![0u32; nz];
    for i in 0..n {
        if nl.nodes[i].kind == NodeKind::Comb {
            let z = zone_of(i) as usize;
            cz[z] = cz[z].max(an.depth[i]);
        }
    }
    let mut cols = vec![Column {
        zone: 0,
        kind: ColumnKind::In,
        sub: 0,
    }];
    let mut base = vec![0usize; nz];
    for z in 1..=out_zone {
        base[z as usize] = cols.len();
        for d in (1..=cz[z as usize]).rev() {
            cols.push(Column {
                zone: z,
                kind: ColumnKind::Comb,
                sub: d,
            });
        }
        cols.push(Column {
            zone: z,
            kind: if z <= max_stage {
                ColumnKind::Ff
            } else {
                ColumnKind::Out
            },
            sub: 0,
        });
    }

    // ノードの列（レーンの無いノードは描かない）
    let mut col_of: Vec<Option<usize>> = vec![None; n];
    for (i, slot) in col_of.iter_mut().enumerate() {
        if an.lane[i].is_none() {
            continue;
        }
        let nd = &nl.nodes[i];
        *slot = Some(match nd.kind {
            NodeKind::Comb => {
                let z = zone_of(i) as usize;
                let d = an.depth[i].clamp(1, cz[z].max(1));
                base[z] + (cz[z] - d.min(cz[z])) as usize
            }
            NodeKind::In => 0,
            NodeKind::Out => base[out_zone as usize] + cz[out_zone as usize] as usize,
            _ => {
                let z = zone_of(i) as usize;
                base[z] + cz[z] as usize
            }
        });
    }
    if opts.drop_empty_columns {
        // 部品の無い列を外す（列の左右の順は変えない）。見出しは `Column::zone` から出すので、段数は全体のまま残る
        let mut used = vec![false; cols.len()];
        for c in col_of.iter().flatten() {
            used[*c] = true;
        }
        let mut remap = vec![usize::MAX; cols.len()];
        let mut kept: Vec<Column> = Vec::new();
        for (i, c) in cols.iter().enumerate() {
            if used[i] {
                remap[i] = kept.len();
                kept.push(*c);
            }
        }
        cols = kept;
        for c in col_of.iter_mut().flatten() {
            *c = remap[*c];
        }
    }
    let mut col_members: Vec<Vec<NodeId>> = vec![Vec::new(); cols.len()];
    for (i, c) in col_of.iter().enumerate() {
        if let Some(c) = c {
            col_members[*c].push(i);
        }
    }

    // レーンの既定の並び：FSM を含むレーン（制御系）は下。それ以外は「FF の最終段が早い順 → 最初の段 → 一番左の列 → 名前」
    // （= データの流れ順）。FF・FSM・メモリの無いレーンは段を 99 として扱う
    struct LaneAcc {
        has_fsm: bool,
        max_stage: u32,
        min_stage: u32,
        has_state: bool,
        leftmost: usize,
    }
    let mut acc: IndexMap<&str, LaneAcc> = IndexMap::new();
    for (i, c) in col_of.iter().enumerate() {
        if let (Some(c), Some(l)) = (c, an.lane[i].as_deref()) {
            let a = acc.entry(l).or_insert(LaneAcc {
                has_fsm: false,
                max_stage: 0,
                min_stage: u32::MAX,
                has_state: false,
                leftmost: *c,
            });
            a.leftmost = a.leftmost.min(*c);
            if nl.nodes[i].kind.is_state() {
                a.has_state = true;
                a.has_fsm |= nl.nodes[i].kind == NodeKind::Fsm;
                a.max_stage = a.max_stage.max(an.stage[i]);
                a.min_stage = a.min_stage.min(an.stage[i]);
            }
        }
    }
    let key = |a: &LaneAcc| -> (bool, u32, u32, usize) {
        if a.has_state { (a.has_fsm, a.max_stage, a.min_stage, a.leftmost) } else { (a.has_fsm, 99, 99, a.leftmost) }
    };
    let mut lanes: Vec<String> = acc.keys().map(|s| s.to_string()).collect();
    lanes.sort_by(|a, b| key(&acc[a.as_str()]).cmp(&key(&acc[b.as_str()])).then_with(|| a.cmp(b)));
    if !order.is_empty() {
        let mut ordered: Vec<String> = Vec::new();
        for l in order {
            if lanes.contains(l) && !ordered.contains(l) {
                ordered.push(l.clone());
            }
        }
        for l in &lanes {
            if !order.contains(l) {
                ordered.push(l.clone());
            }
        }
        lanes = ordered;
    }
    let lane_index: HashMap<&str, usize> = lanes
        .iter()
        .enumerate()
        .map(|(i, l)| (l.as_str(), i))
        .collect();
    let lane_of: Vec<Option<usize>> = (0..n)
        .map(|i| {
            if col_of[i].is_some() {
                an.lane[i].as_deref().and_then(|l| lane_index.get(l).copied())
            } else {
                None
            }
        })
        .collect();

    // レーン内の相対 y：左の列から順に、同じレーンの前段ピンに高さを合わせる。
    // ly に入っているのは「もう置いたノード」だけ（Python 版の dict と同じ。同じ列で先に置いたものも効く）
    let mut ly: Vec<f64> = vec![0.0; n];
    let mut placed: Vec<bool> = vec![false; n];
    for members in &col_members {
        if members.is_empty() {
            continue;
        }
        // 同じ列の中をレーンごとに（レーンの並びの順に）分ける。レーンどうしは影響しない
        let mut sorted: Vec<NodeId> = members.clone();
        sorted.sort_by_key(|&i| lane_of[i]);
        let mut start = 0;
        while start < sorted.len() {
            let ln = lane_of[sorted[start]];
            let mut end = start;
            while end < sorted.len() && lane_of[sorted[end]] == ln {
                end += 1;
            }
            place_group(nl, an, &geoms, &edge_pins, &lane_of, &mut ly, &mut placed, &sorted[start..end]);
            start = end;
        }
    }

    // 入力ポートは接続先にそろえる（右から）
    for li in 0..lanes.len() {
        let mut ports: Vec<NodeId> = col_members[0]
            .iter()
            .copied()
            .filter(|&i| lane_of[i] == Some(li))
            .collect();
        let target = |i: NodeId, ly: &[f64]| -> f64 {
            let mut best: Option<f64> = None;
            for &ei in &an.succs[i] {
                let e = &nl.edges[ei];
                if lane_of[e.dst] != Some(li) {
                    continue;
                }
                let Some((_, dp)) = edge_pins[ei] else { continue };
                let y = ly[e.dst] + geoms[e.dst].pins[dp].dy;
                best = Some(best.map_or(y, |b| if y < b { y } else { b }));
            }
            best.unwrap_or(0.0)
        };
        let keys: HashMap<NodeId, f64> = ports.iter().map(|&i| (i, target(i, &ly))).collect();
        ports.sort_by(|a, b| keys[a].partial_cmp(&keys[b]).unwrap_or(std::cmp::Ordering::Equal));
        let mut cur = 0.0;
        for &i in &ports {
            let want = f64::max(cur, keys[&i] - geoms[i].h / 2.0);
            ly[i] = want;
            cur = want + geoms[i].h + GAP;
        }
    }

    // 上端を 0 にそろえる
    let mut min_top: Vec<f64> = vec![f64::INFINITY; lanes.len()];
    for i in 0..n {
        if let Some(l) = lane_of[i] {
            let v = ly[i] - geoms[i].label_h;
            if v < min_top[l] {
                min_top[l] = v;
            }
        }
    }
    for i in 0..n {
        if let Some(l) = lane_of[i] {
            ly[i] -= min_top[l];
        }
    }

    Layout {
        geoms,
        cols,
        col_of,
        lanes,
        lane_of,
        ly,
        col_members,
        edge_pins,
    }
}

/// 1 つの列の 1 つのレーンの部品を、前段ピンの高さの平均の順に上から詰めて置く。
#[allow(clippy::too_many_arguments)]
fn place_group(
    nl: &Netlist,
    an: &Analysis,
    geoms: &[NodeGeom],
    edge_pins: &[Option<(usize, usize)>],
    lane_of: &[Option<usize>],
    ly: &mut [f64],
    placed: &mut [bool],
    members: &[NodeId],
) {
    let Some(&first) = members.first() else { return };
    let ln = lane_of[first];

    // 並べ替えの鍵は、この列を 1 つも置く前の状態で全部求める（Python 版の `list.sort(key=…)`）
    let bary = |i: NodeId, ly: &[f64], placed: &[bool]| -> f64 {
        let mut sum = 0.0;
        let mut cnt = 0usize;
        for &ei in &an.preds[i] {
            let e = &nl.edges[ei];
            if !placed[e.src] || lane_of[e.src] != ln {
                continue;
            }
            let Some((sp, _)) = edge_pins[ei] else {
                // 行き先のピンを描かない辺でも、出力ピンがあれば高さの平均には入る
                if let Some(sp) = geoms[e.src].by_name.get(&e.spin) {
                    sum += ly[e.src] + geoms[e.src].pins[*sp].dy;
                    cnt += 1;
                }
                continue;
            };
            sum += ly[e.src] + geoms[e.src].pins[sp].dy;
            cnt += 1;
        }
        if cnt == 0 { 1e9 } else { sum / cnt as f64 }
    };
    let mut keyed: Vec<(f64, NodeId)> = members.iter().map(|&i| (bary(i, ly, placed), i)).collect();
    keyed.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| nl.nodes[a.1].name.cmp(&nl.nodes[b.1].name))
    });

    let mut cur = 0.0;
    for &(_, i) in &keyed {
        let g = &geoms[i];
        let mut want = cur;
        // 最初に見つかった「同じレーンの前段 → 左ピン」の辺に高さを合わせる
        for &ei in &an.preds[i] {
            let e = &nl.edges[ei];
            if !placed[e.src] || lane_of[e.src] != ln {
                continue;
            }
            let Some((sp, dp)) = edge_pins[ei] else { continue };
            let dpin = &g.pins[dp];
            let is_left = dpin
                .input
                .is_some_and(|k| nl.nodes[i].ins[k].side == Side::Left);
            if !is_left {
                continue;
            }
            let sy = ly[e.src] + geoms[e.src].pins[sp].dy;
            want = f64::max(cur, sy - dpin.dy);
            break;
        }
        ly[i] = want;
        placed[i] = true;
        cur = want + g.h + g.below + GAP;
    }
}
