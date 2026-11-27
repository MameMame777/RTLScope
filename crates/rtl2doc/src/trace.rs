//! 解析の補助：記憶素子・出力ポートから、組み合わせ回路を逆にたどる。
//!
//! Python 版の `trace`・`trace_named` と同じ規則で、再帰せず（深い鎖でスタックがあふれない）、
//! 同じ（駆動元・ピン・種類）は二度たどらない。結果は発見の順に返し、`HashMap` の順には依らない。

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use rtl2sch::netlist::{Netlist, Node, NodeId, NodeKind, PinKind};
use rtl2sch::{Analysis, Schematic};

/// たどる範囲の止め方。
#[derive(Clone, Copy)]
pub(crate) enum Stop {
    /// 記憶素子・入力ポートで止まる（`trace`）
    States,
    /// 名前のある組み合わせ出力でも止まる（`trace_named`）。`cross_only` のときは、`lane` と同じ機能の中の名前では止まらずに先へ進む
    Named { lane: Option<usize>, cross_only: bool },
}

/// たどって見つけた信号。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Found {
    /// 駆動するノード（記憶素子・入力ポート・名前のある組み合わせ出力）
    pub node: NodeId,
    /// 駆動する出力ピン（`Node::outs` の添字。名前は `Ctx::pin_name`）
    pub oi: usize,
    /// データの経路で届くか（`false` は制御だけ）
    pub data: bool,
}

/// 設計と解析、機能の添字。設計書を作る間ずっと使う。
pub(crate) struct Ctx<'a> {
    pub sch: &'a Schematic,
    pub nl: &'a Netlist,
    pub an: &'a Analysis,
    /// 機能（レーン）の並び
    pub lanes: Vec<String>,
    /// ノード → 機能の添字（`lanes` の。機能に入らないものは `None`）
    pub lane_of: Vec<Option<usize>>,
    /// 表に書いた、名前の無い組み合わせ出力の自動の名前（「警告と情報」に出す）
    used_auto: RefCell<BTreeSet<String>>,
    /// ノードごとの出力ピンの通し番号の先頭（訪問済みの印の場所）
    out_base: Vec<usize>,
    /// 辺ごとの、駆動側の出力ピンの添字（`Node::outs` の。見つからなければ 0）
    edge_oi: Vec<usize>,
    scratch: RefCell<Scratch>,
}

struct Scratch {
    stamp: Vec<u32>,
    /// 出力ピンごとの、`found` での位置（`found_gen` が今回の世代のときだけ有効）
    found_pos: Vec<u32>,
    found_gen: Vec<u32>,
    generation: u32,
}

/// 組み合わせセルの出力に付いている名前（`$` を含まないもの）か。
pub(crate) fn is_named(n: &Node) -> bool {
    n.kind == NodeKind::Comb && n.net.as_deref().is_some_and(|s| !s.is_empty() && !s.contains('$'))
}

impl<'a> Ctx<'a> {
    pub fn new(sch: &'a Schematic, lanes: Vec<String>) -> Ctx<'a> {
        let nl = &sch.netlist;
        let an = &sch.analysis;
        let index: HashMap<&str, usize> = lanes.iter().enumerate().map(|(i, l)| (l.as_str(), i)).collect();
        let lane_of = an
            .lane
            .iter()
            .map(|l| l.as_deref().and_then(|l| index.get(l).copied()))
            .collect();
        let mut out_base = Vec::with_capacity(nl.nodes.len());
        let mut total = 0usize;
        for n in &nl.nodes {
            out_base.push(total);
            total += n.outs.len().max(1);
        }
        let edge_oi = nl
            .edges
            .iter()
            .map(|e| nl.nodes[e.src].outs.iter().position(|o| o.name == e.spin).unwrap_or(0))
            .collect();
        Ctx {
            sch,
            nl,
            an,
            lanes,
            lane_of,
            used_auto: RefCell::new(BTreeSet::new()),
            out_base,
            edge_oi,
            scratch: RefCell::new(Scratch {
                stamp: vec![0; total * 2],
                found_pos: vec![0; total],
                found_gen: vec![0; total],
                generation: 0,
            }),
        }
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nl.nodes[id]
    }

    /// 出力ピンの名前。
    pub fn pin_name(&self, f: &Found) -> &str {
        self.nl.nodes[f.node].outs.get(f.oi).map_or("", |o| o.name.as_str())
    }

    /// 信号の名前（`Schematic::net_name`。階層つきの全部の名前）。名前の無い組み合わせ出力の自動の名前は、使ったものを覚える。
    pub fn name(&self, f: &Found) -> String {
        self.name_pin(f.node, self.pin_name(f))
    }

    /// `name` を、ノードと出力ピンの名前で。
    pub fn name_pin(&self, node: NodeId, pin: &str) -> String {
        let name = self.sch.net_name(node, pin);
        let n = self.node(node);
        if n.kind == NodeKind::Comb && !is_named(n) {
            self.used_auto.borrow_mut().insert(name.clone());
        }
        name
    }

    /// 図（SVG）に書かれた文字の中にある自動の名前も、使ったものとして覚える。
    /// 旗の名前は `rtl2sch` が図の中で引くので、図の文字から拾う。
    pub fn note_auto_names_in<'s>(&self, svgs: impl Iterator<Item = &'s str>) {
        let mut wanted: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (id, n) in self.nl.nodes.iter().enumerate() {
            if n.kind != NodeKind::Comb || is_named(n) {
                continue;
            }
            for o in &n.outs {
                wanted.insert(self.sch.net_name(id, &o.name));
            }
        }
        if wanted.is_empty() {
            return;
        }
        let mut hit: Vec<String> = Vec::new();
        crate::doc::find_words_in_svgs(svgs, &wanted, |w| hit.push(w.to_string()));
        self.used_auto.borrow_mut().extend(hit);
    }

    /// 表に書いた自動の名前（昇順）。
    pub fn used_auto_names(&self) -> Vec<String> {
        self.used_auto.borrow().iter().cloned().collect()
    }

    /// `start` の入力ピン（`pins` が `Some` ならその名前のものだけ）から、組み合わせ回路を逆にたどる。
    pub fn trace(&self, start: NodeId, pins: Option<&[&str]>, stop: Stop) -> Vec<Found> {
        let mut sc = self.scratch.borrow_mut();
        sc.generation = sc.generation.wrapping_add(1);
        if sc.generation == 0 {
            sc.stamp.iter_mut().for_each(|s| *s = 0);
            sc.found_gen.iter_mut().for_each(|s| *s = 0);
            sc.generation = 1;
        }
        let generation = sc.generation;
        let mut found: Vec<Found> = Vec::new();
        // (辺, データか)
        let mut stack: Vec<(usize, bool)> = Vec::new();
        for &ei in &self.an.preds[start] {
            let e = &self.nl.edges[ei];
            if pins.is_some_and(|p| !p.contains(&e.dpin.as_str())) {
                continue;
            }
            stack.push((ei, e.dkind == PinKind::Data));
        }
        while let Some((ei, data)) = stack.pop() {
            let e = &self.nl.edges[ei];
            let sn = &self.nl.nodes[e.src];
            let oi = self.edge_oi[ei];
            let slot = (self.out_base[e.src] + oi) * 2 + usize::from(data);
            if sc.stamp[slot] == generation {
                continue;
            }
            sc.stamp[slot] = generation;
            let stop_here = sn.kind.is_state()
                || sn.kind == NodeKind::In
                || match stop {
                    Stop::States => false,
                    Stop::Named { lane, cross_only } => {
                        is_named(sn) && (!cross_only || self.lane_of[e.src] != lane)
                    }
                };
            if stop_here {
                let out_slot = self.out_base[e.src] + oi;
                if sc.found_gen[out_slot] == generation {
                    found[sc.found_pos[out_slot] as usize].data |= data;
                } else {
                    sc.found_gen[out_slot] = generation;
                    sc.found_pos[out_slot] = found.len() as u32;
                    found.push(Found { node: e.src, oi, data });
                }
                continue;
            }
            for &e2 in &self.an.preds[e.src] {
                let control = self.nl.edges[e2].dkind == PinKind::Control;
                stack.push((e2, data && !control));
            }
        }
        found
    }
}
