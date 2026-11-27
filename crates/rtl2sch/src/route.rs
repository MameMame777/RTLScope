//! 直角配線：経路 A/B/C・チャネルのトラック・レーン下の横トラック・x 座標・線分・分岐点（仕様書 §6.3）。
//!
//! SVG の文字列は作らない。線分の座標だけを返す。
//!
//! Python 版（`route`・`junctions`）と座標を変えずに、毎回全ノードをなめる所を索引に直してある：
//! - 経路 B の「間の列のその高さに部品が無いか」は、列ごとの y の範囲の表（重なりを併せたもの）を二分探索する。
//! - トラックの番号は、最初に出た順に足して高さで安定ソートした並びを、表（`HashMap`）で引く。
//!   並び自体は Python 版と同じ（番号を決めるのは並びで、表は引くためだけに使う）。
//! - 分岐点は、同じ高さの横線・同じ x の縦線を区間の表にまとめて二分探索で引く（枝が N 本でも N log N）。

use std::collections::{HashMap, HashSet};

use crate::labels::{DrawSettings, ExtLink, FlagPart, LabelMode, flag_text, flag_width, merged_flag_full, pin_position};
use crate::layout::{BOTTOM_FLAG_DROP, LANE_PAD, LEFT, Layout, TRACK};
use crate::netlist::{Bit, Netlist, NodeId, PinKind, Side};

/// 線分（水平か垂直）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seg {
    /// 始点の x（px）。
    pub x1: f64,
    /// 始点の y（px）。
    pub y1: f64,
    /// 終点の x（px）。
    pub x2: f64,
    /// 終点の y（px）。
    pub y2: f64,
}

/// 経路の種類（仕様書 §6.3）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteKind {
    /// 隣の列
    A,
    /// 離れた列で、間の列のその高さに部品が無い
    B,
    /// それ以外・後ろ向き（レーン下の横領域を回る）
    C,
}

/// ネット（駆動ノードと出力ピン）ごとの配線。同じネットの枝は 1 つにまとめる。
#[derive(Debug, Clone)]
pub struct NetRoute {
    /// 駆動するノード。
    pub src: NodeId,
    /// 駆動する出力ピンの名前。
    pub spin: String,
    /// 出力ピンの幅（ビット数）。バスなら太線にする
    pub width: usize,
    /// 線分（水平か垂直。枝をまとめたもの）。全部の枝が旗のネットでは空
    pub segs: Vec<Seg>,
    /// 分岐点（同じネットの線分が 3 方向以上に出る点）。x, y の昇順
    pub junctions: Vec<(f64, f64)>,
    /// 枝ごとの経路の種類（`Netlist::edges` の添字, 種類）。旗にした枝も、線で描いたとしたときの種類で入る
    pub kinds: Vec<(usize, RouteKind)>,
    /// 線で描かずに旗にした枝（`Netlist::edges` の添字）。`segs` はそれ以外の枝の線分だけ
    pub flagged_edges: Vec<usize>,
    /// このネットに旗があるか。あるときは、バス幅の斜線と名前の文字を描かない（旗に書いてある）
    pub flagged: bool,
}

/// 旗の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagKind {
    /// 駆動側（出力ピンの右。右向きの五角形）
    Source,
    /// 受け側（入力ピンの手前。右向きの五角形）。下向きのピンの旗は部品の左下に置き、`Flag::bottom` が `true`
    Sink,
}

/// 旗（ネットラベル）1 つ。座標は図全体の絶対座標（px）。形はどれも右向きの五角形（高さ 14）。
#[derive(Debug, Clone)]
pub struct Flag {
    /// 旗の種類。
    pub kind: FlagKind,
    /// 下向きのピンの旗か（部品の左下に置き、ピンの下端から下へ、左へ折れた線でつなぐ）。
    pub bottom: bool,
    /// 左端の x。
    pub x: f64,
    /// 中心の y。
    pub y: f64,
    /// 幅（px）。書く文字（バス幅を含む）で決めてあり、チャネルの幅と同じ値。
    pub w: f64,
    /// 書く文字（バスなら ` [幅]` を含む。同じピンに来るネットをまとめたものは `{a, b} [17]`）。
    pub text: String,
    /// 連結が長くて縮めて書いたとき、全部の名前を書いた文字（`{a, b, c, d} [16]`）。SVG の `<title>`（ポインタを置くと出る）に入る。
    pub title: Option<String>,
    /// バス幅（ビット数）。2 以上なら太い枠。
    pub width: usize,
    /// ピンから旗までの短い線（折れていれば複数。ピン側から旗側の順）。
    pub stub: Vec<Seg>,
    /// 旗が表す配線のネット（配置に使ったネットリストの駆動ノードと出力ピン名）。受け側の旗は、同じピンに来るネットの全部。
    /// 図の外から入るネットは入らない（`ext` の `ExtLink::nets`）。
    pub nets: Vec<(NodeId, String)>,
    /// 図の外とのつながり（`ExtLink` の添字）。範囲の外から入る旗と、外へ出る旗（外へ出る配線は、図の中の受け手があればその旗と同じ旗）。
    pub ext: Option<usize>,
    /// 受け側の旗が表す枝（`Netlist::edges` の添字。同じピンに来る枝の全部）。図の外から入るだけの旗と駆動側の旗は空。
    pub edges: Vec<usize>,
}

/// 配線の結果。座標は図全体の絶対座標（px）。
#[derive(Debug, Clone)]
pub struct Routing {
    /// ノードの左上の絶対座標（描かないノードは 0）
    pub x: Vec<f64>,
    /// ノードの左上の絶対 y（`x` と同じ添字）。
    pub y: Vec<f64>,
    /// 列の x（部品の左端）と幅
    pub xcol: Vec<f64>,
    /// 列の幅（`xcol` と同じ添字）。
    pub colw: Vec<f64>,
    /// 列の左の配線チャネルの x
    pub xch: Vec<f64>,
    /// レーンの上端の y・部品の高さ・下の横トラックの数
    pub lane_y: Vec<f64>,
    /// レーンの部品の高さ（`lane_y` と同じ添字）。
    pub lane_body: Vec<f64>,
    /// レーンの下の横トラックの数。
    pub lane_extra: Vec<usize>,
    /// 図全体の幅（px）。
    pub width: f64,
    /// 図全体の高さ（px）。
    pub height: f64,
    /// 線分のあるネット（初めて線分が出た順）
    pub nets: Vec<NetRoute>,
    /// チャネルごとのトラックの並び（上から。ネットの (駆動ノード, 出力ピン名)）
    pub chan_tracks: Vec<Vec<(NodeId, String)>>,
    /// レーンごとの下の横トラックの並び
    pub gap_tracks: Vec<Vec<(NodeId, String)>>,
    /// 旗（ネットラベル）。駆動側・受け側・図の外とのつながり
    pub flags: Vec<Flag>,
}

/// 配線の指定。
#[derive(Clone, Copy)]
pub struct RouteOptions<'a> {
    /// 旗の設定。
    pub draw: &'a DrawSettings,
    /// 信号の名前（配置に使ったネットリストの駆動ノードと出力ピン名から）。旗に書く。
    pub name_of: &'a dyn Fn(NodeId, &str) -> String,
    /// 描く範囲の外とのつながり（`labels` が `None` でも旗にする）。
    pub ext: &'a [ExtLink],
    /// 全部の名前を、図に書く名前にする（範囲からの相対の名前。`NameMode::Full` なら何もしない）。
    pub shorten: &'a dyn Fn(&str) -> String,
}

struct Plan {
    label: bool,
    edge: usize,
    net: usize,
    kind: RouteKind,
    cs: usize,
    ct: usize,
    py: f64,
    qy: f64,
    side_b: bool,
    sp: usize,
    dp: usize,
}

/// 線分を引く（旗なし。全部線で描く）。
pub fn route(nl: &Netlist, lay: &Layout) -> Routing {
    let draw = DrawSettings { labels: LabelMode::None, ..DrawSettings::default() };
    let name_of = |node: NodeId, _pin: &str| nl.nodes[node].name.clone();
    let same = |s: &str| s.to_string();
    route_with(nl, lay, &RouteOptions { draw: &draw, name_of: &name_of, ext: &[], shorten: &same })
}

/// この接続を線で描かずに旗にするか（Python 版の `want_label`）。
fn want_label(d: &DrawSettings, same_lane: bool, ctrl: bool, kind: RouteKind, fanout: usize, span: usize) -> bool {
    match d.labels {
        LabelMode::None => false,
        LabelMode::All => !(kind == RouteKind::A && same_lane),
        LabelMode::Auto => {
            let far = !same_lane || kind == RouteKind::C;
            fanout >= d.fanout_global
                || (fanout >= d.fanout_label && far)
                || (ctrl && far)
                || (kind == RouteKind::C && (!same_lane || span > d.long_span))
        }
    }
}

/// 同じ入力ピンに来る旗 1 つ分（受け側のノードとピン）。そのピンに来る辺を全部旗にして、1 つにまとめる。
struct SinkGroup {
    /// 受け側のノード。
    node: NodeId,
    /// 受け側のピン（`NodeGeom::pins` の添字）。
    pin: usize,
    /// 旗にした辺（`Netlist::edges` の添字）。
    edges: Vec<usize>,
    /// 図の中のネット（ネットの添字。出現順）。
    nets: Vec<usize>,
    /// 図の外から入るつながり（`ExtLink` の添字）。
    exts: Vec<usize>,
    /// 旗の文字・バス幅・旗の幅（px）。
    text: String,
    /// 縮めて書いたときの、全部の名前の文字。
    title: Option<String>,
    width: usize,
    t: f64,
}

/// 線分と旗を引く（Python 版の `route`）。
pub fn route_with(nl: &Netlist, lay: &Layout, opt: &RouteOptions<'_>) -> Routing {
    let n = nl.nodes.len();
    let ncols = lay.cols.len();
    let nlanes = lay.lanes.len();
    let g = &lay.geoms;
    let shorten = opt.shorten;

    // 1) レーンの高さ（下の横トラックの数は後で足す）。部品の下に旗の分を空けた部品は、その分も高さに入れる
    let mut lane_body = vec![0.0f64; nlanes];
    for (i, gi) in g.iter().enumerate() {
        if let (Some(_), Some(l)) = (lay.col_of[i], lay.lane_of[i]) {
            lane_body[l] = lane_body[l].max(lay.ly[i] + gi.h + gi.below);
        }
    }

    // ネット = (駆動ノード, 出力ピン) ごとに枝を集める（最初に出た順）
    let mut net_index: HashMap<(NodeId, usize), usize> = HashMap::new();
    let mut net_keys: Vec<(NodeId, usize)> = Vec::new();
    let mut net_edges: Vec<Vec<usize>> = Vec::new();
    for (ei, e) in nl.edges.iter().enumerate() {
        let Some((sp, _)) = lay.edge_pins[ei] else { continue };
        if lay.col_of[e.src].is_none() || lay.col_of[e.dst].is_none() {
            continue;
        }
        let idx = *net_index.entry((e.src, sp)).or_insert_with(|| {
            net_keys.push((e.src, sp));
            net_edges.push(Vec::new());
            net_keys.len() - 1
        });
        net_edges[idx].push(ei);
    }
    // 図の外へ出る接続（駆動側の旗）は、そのネットが線の枝を持たなくても、ネットとして数える
    let mut ext_out_net: Vec<Option<usize>> = Vec::new(); // ネット → ExtLink の添字
    let mut ext_ok: Vec<bool> = vec![false; opt.ext.len()];
    let mut ext_pin: Vec<usize> = vec![0; opt.ext.len()];
    let mut ext_net: Vec<usize> = vec![usize::MAX; opt.ext.len()];
    for (li, l) in opt.ext.iter().enumerate() {
        let Some(&pi) = lay.geoms.get(l.node).and_then(|gn| gn.by_name.get(&l.pin)) else { continue };
        if lay.col_of.get(l.node).copied().flatten().is_none() {
            continue;
        }
        if l.input && g[l.node].pins[pi].input.is_none() {
            continue;
        }
        if l.nets.is_empty() {
            continue;
        }
        ext_ok[li] = true;
        ext_pin[li] = pi;
        if !l.input {
            let idx = *net_index.entry((l.node, pi)).or_insert_with(|| {
                net_keys.push((l.node, pi));
                net_edges.push(Vec::new());
                net_keys.len() - 1
            });
            ext_net[li] = idx;
        }
    }
    let nnets = net_keys.len();
    ext_out_net.resize(nnets, None);
    for (li, l) in opt.ext.iter().enumerate() {
        if ext_ok[li] && !l.input && ext_out_net[ext_net[li]].is_none() {
            ext_out_net[ext_net[li]] = Some(li);
        }
    }
    // 図の外から入るピン（そのピンに来る図の中の辺も、線でなく旗にする）
    let ext_in_pins: HashSet<(NodeId, usize)> =
        opt.ext.iter().enumerate().filter(|(li, l)| ext_ok[*li] && l.input).map(|(li, l)| (l.node, ext_pin[li])).collect();
    // 旗に書く文字（バス幅を含む）の元になる幅と名前は、ネットごとに 1 回だけ引く
    let net_width = |ni: usize| -> usize {
        let (sid, sp) = net_keys[ni];
        let pin = &g[sid].pins[sp].name;
        nl.nodes[sid].outs.iter().filter(|o| &o.name == pin).map(|o| o.bits.len()).max().unwrap_or(0)
    };

    // 2) 経路の種類とトラックの割り当て。y はレーンの原点が決まってから出るので、
    //    トラック数の見積もりを入れて 2 周する。
    //    この形は Python 版をそのまま移したもの（座標を Python 版と一致させるため、変えない）。
    //    1 周目は下の横トラックの数 `extra` を 0 と見て y を出し、2 周目はその `extra` で y を出し直す。
    //    実際には 2 周目で `extra` は変わらない：経路 B か C かの判定に効くのは、同じレーンの部品との相対位置だけで
    //    （別レーンの部品の y の範囲は 17px 以上離れていて、レーンを動かしても判定は変わらない）、
    //    レーンの下に回る C 経路の本数は、1 周目と 2 周目で同じになる。乱数の入力 1040 本でずれは 0 件だった。
    //    2 周目の最後にも `extra` を書き直しているのは Python 版の形のまま（同じ値で上書きするだけ）。
    let mut lane_y = vec![0.0f64; nlanes];
    let mut extra = vec![0usize; nlanes];
    let mut total_h = 0.0;
    let mut absy = vec![0.0f64; n];
    let mut plans: Vec<Plan> = Vec::new();
    let mut chan: Vec<Vec<usize>> = vec![Vec::new(); ncols + 1];
    let mut gap: Vec<Vec<usize>> = vec![Vec::new(); nlanes];
    for _ in 0..2 {
        let mut y = 80.0;
        for l in 0..nlanes {
            lane_y[l] = y;
            y += lane_body[l] + LANE_PAD * 2.0 + extra[l] as f64 * TRACK + 10.0;
        }
        total_h = y;
        for (i, a) in absy.iter_mut().enumerate() {
            if let (Some(_), Some(l)) = (lay.col_of[i], lay.lane_of[i]) {
                *a = lane_y[l] + LANE_PAD + lay.ly[i];
            }
        }
        plans.clear();
        for c in chan.iter_mut() {
            c.clear();
        }
        for c in gap.iter_mut() {
            c.clear();
        }
        let rows = occupied_rows(lay, &absy);
        let mut in_chan: HashSet<(usize, usize)> = HashSet::new();
        let mut in_gap: Vec<bool> = vec![false; nnets];

        for (ni, &(sid, sp)) in net_keys.iter().enumerate() {
            let cs = lay.col_of[sid].unwrap_or(0);
            let py = absy[sid] + g[sid].pins[sp].dy;
            for &ei in &net_edges[ni] {
                let e = &nl.edges[ei];
                let dp = lay.edge_pins[ei].map_or(0, |p| p.1);
                let ct = lay.col_of[e.dst].unwrap_or(0);
                let dpin = &g[e.dst].pins[dp];
                let side_b = dpin
                    .input
                    .is_some_and(|k| nl.nodes[e.dst].ins[k].side == Side::Bottom);
                let qy = absy[e.dst] + dpin.dy;
                let kind = if ct == cs + 1 {
                    RouteKind::A
                } else if ct > cs + 1 {
                    let free = (cs + 1..ct).all(|c| !rows[c].contains(py));
                    if free { RouteKind::B } else { RouteKind::C }
                } else {
                    RouteKind::C
                };
                let same_lane = lay.lane_of[e.src] == lay.lane_of[e.dst];
                let label = want_label(
                    opt.draw,
                    same_lane,
                    e.dkind == PinKind::Control,
                    kind,
                    net_edges[ni].len(),
                    ct.abs_diff(cs),
                );
                plans.push(Plan {
                    label,
                    edge: ei,
                    net: ni,
                    kind,
                    cs,
                    ct,
                    py,
                    qy,
                    side_b,
                    sp,
                    dp,
                });
            }
        }
        // 同じ入力ピンに旗にする辺が 1 本でもあれば、そのピンに来る辺を全部旗にする
        // （線が旗の中を通らないように。図の外から入る旗があるピンも同じ）
        let mut flagged_pins: HashSet<(NodeId, usize)> = ext_in_pins.clone();
        for p in &plans {
            if p.label {
                flagged_pins.insert((nl.edges[p.edge].dst, p.dp));
            }
        }
        for p in plans.iter_mut() {
            if !p.label && flagged_pins.contains(&(nl.edges[p.edge].dst, p.dp)) {
                p.label = true;
            }
        }
        for p in &plans {
            // 旗にした枝は、チャネルのトラックも下の横トラックも使わない
            if p.label {
                continue;
            }
            let ni = p.net;
            let mut add = |ch: usize, chan: &mut Vec<Vec<usize>>| {
                if in_chan.insert((ch, ni)) {
                    chan[ch].push(ni);
                }
            };
            if p.kind == RouteKind::C {
                add(p.cs + 1, &mut chan);
                add(p.ct, &mut chan);
                let sl = lay.lane_of[net_keys[ni].0].unwrap_or(0);
                if !in_gap[ni] {
                    in_gap[ni] = true;
                    gap[sl].push(ni);
                }
            } else {
                add(p.ct, &mut chan);
            }
        }
        for l in 0..nlanes {
            extra[l] = gap[l].len();
        }
    }

    // 3) トラックの並び（駆動元の高さ順。同じ高さは先に出た方が上）
    let src_y = |ni: usize| -> f64 {
        let (sid, sp) = net_keys[ni];
        absy[sid] + g[sid].pins[sp].dy
    };
    for ks in chan.iter_mut() {
        ks.sort_by(|&a, &b| src_y(a).total_cmp(&src_y(b)));
    }
    let chan_idx: HashMap<(usize, usize), usize> = chan
        .iter()
        .enumerate()
        .flat_map(|(ch, ks)| ks.iter().enumerate().map(move |(k, &ni)| ((ch, ni), k)))
        .collect();
    let gap_idx: HashMap<(usize, usize), usize> = gap
        .iter()
        .enumerate()
        .flat_map(|(l, ks)| ks.iter().enumerate().map(move |(k, &ni)| ((l, ni), k)))
        .collect();

    // 4) x 座標。チャネル = [駆動側の旗][配線トラック][受け側の旗]。旗の幅は、書く文字（バス幅を含む）で決める
    let mut srcw = vec![0.0f64; ncols + 2];
    let mut snkw = vec![0.0f64; ncols + 2];
    let mut src_flag: Vec<Option<(String, usize, f64)>> = vec![None; nnets]; // (旗の文字, 幅, 旗の幅)
    // 図の中のネットの名前（旗に書くもの）。ネットごとに 1 回だけ作る
    let net_name = |ni: usize| -> String {
        let (sid, sp) = net_keys[ni];
        shorten(&(opt.name_of)(sid, &g[sid].pins[sp].name))
    };
    let mut groups: Vec<SinkGroup> = Vec::new();
    let mut group_of: HashMap<(NodeId, usize), usize> = HashMap::new();
    let mut group_at = |node: NodeId, pin: usize, groups: &mut Vec<SinkGroup>| -> usize {
        *group_of.entry((node, pin)).or_insert_with(|| {
            groups.push(SinkGroup {
                node,
                pin,
                edges: Vec::new(),
                nets: Vec::new(),
                exts: Vec::new(),
                text: String::new(),
                title: None,
                width: 0,
                t: 0.0,
            });
            groups.len() - 1
        })
    };
    for p in &plans {
        if !p.label {
            continue;
        }
        let width = net_width(p.net);
        if src_flag[p.net].is_none() {
            let text = flag_text(&net_name(p.net), width);
            let t = flag_width(&text);
            src_flag[p.net] = Some((text, width, t));
        }
        let t = src_flag[p.net].as_ref().map_or(0.0, |f| f.2);
        srcw[p.cs + 1] = srcw[p.cs + 1].max(t + 10.0);
        let gi = group_at(nl.edges[p.edge].dst, p.dp, &mut groups);
        groups[gi].edges.push(p.edge);
        if !groups[gi].nets.contains(&p.net) {
            groups[gi].nets.push(p.net);
        }
    }
    // 図の外へ出る接続：駆動側の旗（同じネットが図の中でも旗になっていれば、その旗と同じ）
    for (li, l) in opt.ext.iter().enumerate() {
        if !ext_ok[li] || l.input {
            continue;
        }
        let ni = ext_net[li];
        if src_flag[ni].is_none() {
            let net = &l.nets[0];
            let text = flag_text(&shorten(&net.name), net.width);
            let t = flag_width(&text);
            src_flag[ni] = Some((text, net.width, t));
        }
        let t = src_flag[ni].as_ref().map_or(0.0, |f| f.2);
        let cs = lay.col_of[l.node].unwrap_or(0);
        srcw[cs + 1] = srcw[cs + 1].max(t + 10.0);
    }
    // 図の外から入る接続：受け側のピンの旗（同じピンに来る図の中の旗と 1 つにまとめる）
    for (li, l) in opt.ext.iter().enumerate() {
        if !ext_ok[li] || !l.input {
            continue;
        }
        let gi = group_at(l.node, ext_pin[li], &mut groups);
        groups[gi].exts.push(li);
    }
    // 旗の文字：同じピンに来るネットを、上位ビットから `{a, b}` にまとめる
    for gr in groups.iter_mut() {
        let k = g[gr.node].pins[gr.pin].input;
        let pin_bits: &[Bit] = k.map_or(&[] as &[Bit], |k| nl.nodes[gr.node].ins[k].bits.as_slice());
        let mut parts: Vec<FlagPart> = Vec::new();
        for &ni in &gr.nets {
            let (sid, sp) = net_keys[ni];
            let pin = &g[sid].pins[sp].name;
            let driver_bits: &[Bit] =
                nl.nodes[sid].outs.iter().find(|o| &o.name == pin).map_or(&[] as &[Bit], |o| o.bits.as_slice());
            let (hi, used) = pin_position(pin_bits, driver_bits);
            parts.push(FlagPart { name: net_name(ni), width: net_width(ni), hi, used });
        }
        for &li in &gr.exts {
            for net in &opt.ext[li].nets {
                parts.push(FlagPart { name: shorten(&net.name), width: net.width, hi: net.hi, used: net.used });
            }
        }
        let (text, width, title) = merged_flag_full(&parts);
        gr.t = flag_width(&text);
        gr.text = text;
        gr.title = title;
        gr.width = width;
        // 下向きのピンの旗も、ほかの受け側の旗と同じに、そのチャネルの受け側の旗の幅に入れる
        let ct = lay.col_of[gr.node].unwrap_or(0);
        snkw[ct] = snkw[ct].max(gr.t + 10.0);
    }
    let mut colw = vec![10.0f64; ncols];
    for (ci, members) in lay.col_members.iter().enumerate() {
        if let Some(w) = members.iter().map(|&i| g[i].w).reduce(f64::max) {
            colw[ci] = w;
        }
    }
    let chw = |ci: usize| -> f64 { f64::max(chan[ci].len() as f64 * TRACK + 22.0, 30.0) + srcw[ci] + snkw[ci] };
    let mut xch = Vec::with_capacity(ncols + 1);
    let mut xcol = Vec::with_capacity(ncols);
    let mut x = LEFT;
    for (ci, cw) in colw.iter().enumerate() {
        xch.push(x);
        x += chw(ci);
        xcol.push(x);
        x += cw;
    }
    xch.push(x);
    let width = x + chw(ncols) + 20.0;
    let mut nx = vec![0.0f64; n];
    for (v, c) in nx.iter_mut().zip(&lay.col_of) {
        if let Some(c) = c {
            *v = xcol[*c];
        }
    }
    let ny = absy.clone();

    let tx = |ch: usize, ni: usize| -> f64 {
        xch[ch] + srcw[ch] + 11.0 + chan_idx.get(&(ch, ni)).copied().unwrap_or(0) as f64 * TRACK
    };
    let gy = |l: usize, ni: usize| -> f64 {
        lane_y[l]
            + LANE_PAD
            + lane_body[l]
            + 14.0
            + gap_idx.get(&(l, ni)).copied().unwrap_or(0) as f64 * TRACK
    };

    // 5) 線分
    let mut segs: Vec<Vec<Seg>> = vec![Vec::new(); nnets];
    let mut kinds: Vec<Vec<(usize, RouteKind)>> = vec![Vec::new(); nnets];
    let mut flagged_edges: Vec<Vec<usize>> = vec![Vec::new(); nnets];
    let mut flags: Vec<Flag> = Vec::new();
    // 駆動側の旗（ネットごとに 1 つ）
    for (ni, f) in src_flag.iter().enumerate() {
        let Some((text, width, t)) = f else { continue };
        let (sid, sp) = net_keys[ni];
        let px = nx[sid] + g[sid].pins[sp].dx;
        let py = ny[sid] + g[sid].pins[sp].dy;
        flags.push(Flag {
            kind: FlagKind::Source,
            bottom: false,
            x: px + 8.0,
            y: py,
            w: *t,
            text: text.clone(),
            title: None,
            width: *width,
            stub: vec![Seg { x1: px, y1: py, x2: px + 8.0, y2: py }],
            nets: vec![(sid, g[sid].pins[sp].name.clone())],
            ext: ext_out_net[ni],
            edges: Vec::new(),
        });
    }
    for p in &plans {
        let e = &nl.edges[p.edge];
        let (s, d) = (e.src, e.dst);
        let px = nx[s] + g[s].pins[p.sp].dx;
        let pinx = nx[d] + g[d].pins[p.dp].dx;
        if p.label {
            // 受け側の旗は、ピンごとにまとめて、あとで置く
            kinds[p.net].push((p.edge, p.kind));
            flagged_edges[p.net].push(p.edge);
            continue;
        }
        // S ピン（下側）へは、部品の下 9px まで降りてから横に行き、上へ入る
        let endy = if p.side_b { ny[d] + g[d].h + 9.0 } else { p.qy };
        let mut pts: Vec<(f64, f64)> = vec![(px, p.py)];
        if p.kind == RouteKind::C {
            let t1 = tx(p.cs + 1, p.net);
            let t2 = tx(p.ct, p.net);
            let gv = gy(lay.lane_of[s].unwrap_or(0), p.net);
            pts.extend([(t1, p.py), (t1, gv), (t2, gv), (t2, endy)]);
        } else {
            let t = tx(p.ct, p.net);
            pts.extend([(t, p.py), (t, endy)]);
        }
        if p.side_b {
            pts.push((pinx, endy));
            pts.push((pinx, ny[d] + g[d].pins[p.dp].dy));
        } else {
            pts.push((pinx, p.qy));
        }
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            if a != b {
                segs[p.net].push(Seg {
                    x1: a.0,
                    y1: a.1,
                    x2: b.0,
                    y2: b.1,
                });
            }
        }
        kinds[p.net].push((p.edge, p.kind));
    }

    // 受け側の旗（入力ピンごとに 1 つ）。ふつうのピンはピンのすぐ手前、下のピンは部品の左下
    for gr in &groups {
        let d = gr.node;
        let pin = &g[d].pins[gr.pin];
        let pinx = nx[d] + pin.dx;
        let pin_y = ny[d] + pin.dy;
        let side_b = pin.input.is_some_and(|k| nl.nodes[d].ins[k].side == Side::Bottom);
        let (x, y, stub) = if side_b {
            // ピンの下端から線を下ろし、左へ折れて旗の先（部品の左 8px）につなぐ
            let by = ny[d] + g[d].h;
            let fy = by + BOTTOM_FLAG_DROP;
            let tip = nx[d] - 8.0;
            (tip - gr.t, fy, vec![Seg { x1: pinx, y1: by, x2: pinx, y2: fy }, Seg { x1: pinx, y1: fy, x2: tip, y2: fy }])
        } else {
            (pinx - 8.0 - gr.t, pin_y, vec![Seg { x1: pinx - 8.0, y1: pin_y, x2: pinx, y2: pin_y }])
        };
        flags.push(Flag {
            kind: FlagKind::Sink,
            bottom: side_b,
            x,
            y,
            w: gr.t,
            text: gr.text.clone(),
            title: gr.title.clone(),
            width: gr.width,
            stub,
            nets: gr.nets.iter().map(|&ni| (net_keys[ni].0, g[net_keys[ni].0].pins[net_keys[ni].1].name.clone())).collect(),
            ext: gr.exts.first().copied(),
            edges: gr.edges.clone(),
        });
    }

    let mut nets = Vec::new();
    for (ni, ss) in segs.into_iter().enumerate() {
        // 全部の枝が旗のネットは、線分が空のまま入れる（枝の種類と旗にした枝の記録を残すため）
        if ss.is_empty() && flagged_edges[ni].is_empty() {
            continue;
        }
        let (sid, sp) = net_keys[ni];
        let spin = g[sid].pins[sp].name.clone();
        let width = nl.nodes[sid]
            .outs
            .iter()
            .filter(|o| o.name == spin)
            .map(|o| o.bits.len())
            .max()
            .unwrap_or(0);
        let junctions = junctions(&ss);
        nets.push(NetRoute {
            src: sid,
            spin,
            width,
            segs: ss,
            junctions,
            kinds: std::mem::take(&mut kinds[ni]),
            flagged_edges: std::mem::take(&mut flagged_edges[ni]),
            flagged: src_flag[ni].is_some(),
        });
    }
    let name_of = |ni: usize| -> (NodeId, String) {
        let (sid, sp) = net_keys[ni];
        (sid, g[sid].pins[sp].name.clone())
    };
    Routing {
        x: nx,
        y: ny,
        xcol,
        colw,
        xch,
        lane_y,
        lane_body,
        lane_extra: extra,
        width,
        height: total_h,
        nets,
        chan_tracks: chan
            .iter()
            .map(|ks| ks.iter().map(|&ni| name_of(ni)).collect())
            .collect(),
        gap_tracks: gap
            .iter()
            .map(|ks| ks.iter().map(|&ni| name_of(ni)).collect())
            .collect(),
        flags,
    }
}

/// 列ごとの「部品が占める y の範囲」の表。範囲は名前の上の余白（`label_h` と 3）と下の余白（3）を含み、
/// 重なる範囲は 1 つにまとめてある（まとめても「どれかの範囲に入るか」の答えは変わらない）。
struct Rows {
    /// 上端の昇順で、重ならない (上端, 下端)
    spans: Vec<(f64, f64)>,
}

impl Rows {
    fn contains(&self, y: f64) -> bool {
        // 上端が y 以下の最後の範囲だけを見ればよい（重ならないので）
        let k = self.spans.partition_point(|s| s.0 <= y);
        k > 0 && y <= self.spans[k - 1].1
    }
}

fn occupied_rows(lay: &Layout, absy: &[f64]) -> Vec<Rows> {
    lay.col_members
        .iter()
        .map(|members| {
            let mut v: Vec<(f64, f64)> = members
                .iter()
                .map(|&i| {
                    let g = &lay.geoms[i];
                    (absy[i] - g.label_h - 3.0, absy[i] + g.h + g.below + 3.0)
                })
                .collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut spans: Vec<(f64, f64)> = Vec::new();
            for (t, b) in v {
                match spans.last_mut() {
                    Some(last) if t <= last.1 => last.1 = last.1.max(b),
                    _ => spans.push((t, b)),
                }
            }
            Rows { spans }
        })
        .collect()
}

/// 座標を表の鍵にする。`-0.0` と `0.0` は同じ鍵にする。
fn key(v: f64) -> u64 {
    (v + 0.0).to_bits()
}

/// 3 方向以上に線が出る点 = 分岐点（●）。
///
/// 候補は線分の端点だけ。点ごとに、同じ高さの横線と同じ x の縦線だけを調べる。
/// 結果は x, y の昇順（Python 版は集合の順で出すので、順は決めていない）。
pub fn junctions(segs: &[Seg]) -> Vec<(f64, f64)> {
    junctions_with(segs, 3)
}

/// `min_dirs` 方向以上に出る点（試験で条件を変えるために分けてある）。
///
/// 同じ高さの横線・同じ x の縦線を、行ごと・列ごとに区間の表にまとめて二分探索で引く。
/// 区間は、重なるか端が接するものを 1 つにまとめてよい：点 x が結合した区間 [a, b] の中にあるとき、
/// 左へ線が出るのは a < x のとき、右へ出るのは x < b のとき、とどちらも結合の前と同じ答えになるため
/// （x が a と等しくなければ、x を含む成分か、それに接する成分が x の左まで伸びている）。
/// 1 つの信号が N 本の枝に分かれても、O(N log N) で済む。
pub fn junctions_with(segs: &[Seg], min_dirs: usize) -> Vec<(f64, f64)> {
    let mut hor: HashMap<u64, Vec<(f64, f64)>> = HashMap::new();
    let mut ver: HashMap<u64, Vec<(f64, f64)>> = HashMap::new();
    let mut cands: Vec<(f64, f64)> = Vec::new();
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    for s in segs {
        if s.y1 == s.y2 {
            hor.entry(key(s.y1))
                .or_default()
                .push((s.x1.min(s.x2), s.x1.max(s.x2)));
        }
        if s.x1 == s.x2 {
            ver.entry(key(s.x1))
                .or_default()
                .push((s.y1.min(s.y2), s.y1.max(s.y2)));
        }
        for p in [(s.x1, s.y1), (s.x2, s.y2)] {
            if seen.insert((key(p.0), key(p.1))) {
                cands.push(p);
            }
        }
    }
    for v in hor.values_mut().chain(ver.values_mut()) {
        merge_spans(v);
    }
    cands.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    // 結合した区間の中の点 t について (t の手前へ伸びるか, t の先へ伸びるか)
    let probe = |spans: Option<&Vec<(f64, f64)>>, t: f64| -> (bool, bool) {
        let Some(v) = spans else { return (false, false) };
        let k = v.partition_point(|s| s.0 <= t);
        match k.checked_sub(1).and_then(|k| v.get(k)) {
            Some(&(lo, hi)) if t <= hi => (lo < t, hi > t),
            _ => (false, false),
        }
    };
    let mut out = Vec::new();
    for (x, y) in cands {
        let (l, r) = probe(hor.get(&key(y)), x);
        let (u, d) = probe(ver.get(&key(x)), y);
        if [l, r, u, d].iter().filter(|b| **b).count() >= min_dirs {
            out.push((x, y));
        }
    }
    out
}

/// 区間を左端の昇順に並べ、重なるか端が接するものを 1 つにまとめる（結果は互いに離れている）。
fn merge_spans(v: &mut Vec<(f64, f64)>) {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(v.len());
    for &(lo, hi) in v.iter() {
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    *v = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(x1: f64, y1: f64, x2: f64, y2: f64) -> Seg {
        Seg { x1, y1, x2, y2 }
    }

    #[test]
    fn a_tee_is_a_junction_and_a_corner_is_not() {
        // 横線の途中から縦線が出る T 字：横の両側と縦の片側 = 3 方向
        let t = [seg(0.0, 0.0, 10.0, 0.0), seg(5.0, 0.0, 5.0, 8.0)];
        assert_eq!(junctions(&t), vec![(5.0, 0.0)]);
        // 曲がり角（L 字）は 2 方向なので分岐点にならない
        let l = [seg(0.0, 0.0, 10.0, 0.0), seg(10.0, 0.0, 10.0, 8.0)];
        assert!(junctions(&l).is_empty());
        // 候補は線分の端点だけ（Python 版と同じ）。どちらの端点でもない交差は分岐点にしない
        let x = [seg(0.0, 5.0, 10.0, 5.0), seg(5.0, 0.0, 5.0, 10.0)];
        assert!(junctions(&x).is_empty());
    }

    #[test]
    fn a_branch_that_ends_on_another_segments_end_counts_three_directions() {
        // 縦線の端点から、別の 2 本の横線が左右に出る：上 + 左 + 右
        let t = [
            seg(5.0, 0.0, 5.0, 4.0),
            seg(5.0, 4.0, 0.0, 4.0),
            seg(5.0, 4.0, 9.0, 4.0),
        ];
        assert_eq!(junctions(&t), vec![(5.0, 4.0)]);
        // 2 方向以上にすると、曲がり角も数えてしまう（条件が 3 であることの確かめ）
        let l = [seg(0.0, 0.0, 10.0, 0.0), seg(10.0, 0.0, 10.0, 8.0)];
        assert_eq!(junctions_with(&l, 2), vec![(10.0, 0.0)]);
    }

    #[test]
    fn the_free_check_uses_merged_ranges_correctly() {
        let rows = Rows {
            spans: vec![(0.0, 10.0), (20.0, 30.0)],
        };
        assert!(rows.contains(0.0) && rows.contains(10.0) && rows.contains(25.0));
        assert!(!rows.contains(-0.1) && !rows.contains(15.0) && !rows.contains(30.1));
    }
}
