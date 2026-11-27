//! FF の前段探索（Python 版の `ff_sources`）。
//!
//! Python 版は FF ごとに入力側へ組み合わせ回路を全部たどる。多くの FF が大きな共有の塊を使うと、
//! 塊の大きさ × FF の数で伸びる（3000 セルの塊を 1000 個の FF が共有して 0.16 秒、3 万 × 3 万で 41 秒）。
//! ここでは、組み合わせセルごとに「そこから入力側へ届く前段（FF・入力ポート）の集合」を 1 回だけ求めて使い回す。
//!
//! 経路の種類は、途中に control ピンの辺が 1 本でもあれば control、全部 data の辺なら data。
//! 前段 s への経路に data だけのものが 1 本でもあれば s は data、無ければ（届くが全部 control を通る）control になる。
//! なので、次の 2 つの集合を持てば足りる。
//! - `any(c)`：c の入力側へ、どの辺を通ってもよいときに届く前段
//! - `data(c)`：c の入力側へ、data の辺だけを通って届く前段
//!
//! FF `f` の答えは、`f` の入ってくる辺について（前段ならその前段を、組み合わせセルならその `any`/`data` の集合を足して）
//! 求めた `any(f)` の各要素を、`data(f)` にあれば data、無ければ control とする（`data(f)` には data の辺だけを足す）。
//! 組み合わせループは、強連結成分にまとめてから、依存される側の成分から順に集合を作る（成分の中は同じ集合）。
//!
//! 集合は、小さいうちは整列した添字の列、大きくなったらビット集合にする（前段の数が多い設計でも、
//! 組み合わせセル 1 つあたりのメモリがビット集合 1 つぶんを超えない）。同じ集合は `Rc` で共有する
//! （セルが直列に並ぶだけなら、集合は前のセルのものをそのまま使う）。
//!
//! 返す表の並びは、前段のノード番号の昇順。元の実装は探索の訪問順だったが、この表の並びを使う側
//! （SCC の辺の並び）は、段数・⟲・領域・レーンの値に影響しない（乱数比較と全ノードの期待値で確かめてある）。

use std::rc::Rc;

use indexmap::IndexMap;

use crate::netlist::{Edge, Netlist, NodeId, NodeKind, PinKind};

/// 前段の添字（`endpoints` の何番目か）の集合。
enum Set {
    /// 昇順で重複の無い添字
    Sparse(Vec<u32>),
    /// ビット集合（1 語 64 個）
    Dense(Vec<u64>),
}

impl Set {
    /// 中身が同じか。同じ中身は必ず同じ持ち方になる（小さければ列、`sparse_max` を超えればビット集合）ので、
    /// 持ち方ごとに比べれば足りる。
    fn same(&self, other: &Set) -> bool {
        match (self, other) {
            (Set::Sparse(a), Set::Sparse(b)) => a == b,
            (Set::Dense(a), Set::Dense(b)) => a == b,
            _ => false,
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Set::Sparse(v) => v.is_empty(),
            Set::Dense(w) => w.iter().all(|&x| x == 0),
        }
    }

    fn contains(&self, i: u32) -> bool {
        match self {
            Set::Sparse(v) => v.binary_search(&i).is_ok(),
            Set::Dense(w) => w
                .get(i as usize / 64)
                .is_some_and(|x| (x >> (i % 64)) & 1 == 1),
        }
    }

    /// 昇順に呼ぶ。
    fn for_each(&self, mut f: impl FnMut(u32)) {
        match self {
            Set::Sparse(v) => v.iter().for_each(|&i| f(i)),
            Set::Dense(w) => {
                for (k, &word) in w.iter().enumerate() {
                    let mut x = word;
                    while x != 0 {
                        let b = x.trailing_zeros();
                        f(k as u32 * 64 + b);
                        x &= x - 1;
                    }
                }
            }
        }
    }
}

/// 集合を作る道具（ビット集合の長さと、整列した列で持つ上限）。
struct Maker {
    words: usize,
    sparse_max: usize,
    empty: Rc<Set>,
}

impl Maker {
    fn new(endpoints: usize) -> Self {
        let words = endpoints.div_ceil(64);
        Maker {
            words,
            // 整列した列は 1 要素 4 バイト、ビット集合は 8 バイト × words。損得が逆になる所で切り替える
            sparse_max: (words * 2).max(32),
            empty: Rc::new(Set::Sparse(Vec::new())),
        }
    }

    /// `leaves`（前段の添字。重複・順不同でよい）と `parts`（ほかの集合）の和。
    fn union(&self, leaves: &[u32], parts: &[Rc<Set>]) -> Rc<Set> {
        // 足すものが 1 つだけなら、新しく作らずに共有する
        if leaves.is_empty() {
            let mut nonempty = parts.iter().filter(|p| !p.is_empty());
            match (nonempty.next(), nonempty.next()) {
                (None, _) => return self.empty.clone(),
                (Some(p), None) => return p.clone(),
                _ => {}
            }
        }
        let sparse_total: Option<usize> = parts
            .iter()
            .try_fold(leaves.len(), |acc, p| match &**p {
                Set::Sparse(v) => Some(acc + v.len()),
                Set::Dense(_) => None,
            })
            .filter(|&t| t <= self.sparse_max);
        if let Some(total) = sparse_total {
            let mut out: Vec<u32> = Vec::with_capacity(total);
            out.extend_from_slice(leaves);
            for p in parts {
                if let Set::Sparse(v) = &**p {
                    out.extend_from_slice(v);
                }
            }
            out.sort_unstable();
            out.dedup();
            return Rc::new(Set::Sparse(out));
        }
        let mut bits = vec![0u64; self.words];
        for &i in leaves {
            bits[i as usize / 64] |= 1 << (i % 64);
        }
        for p in parts {
            match &**p {
                Set::Sparse(v) => {
                    for &i in v {
                        bits[i as usize / 64] |= 1 << (i % 64);
                    }
                }
                Set::Dense(w) => {
                    for (a, b) in bits.iter_mut().zip(w) {
                        *a |= b;
                    }
                }
            }
        }
        let count: usize = bits.iter().map(|w| w.count_ones() as usize).sum();
        let set = Set::Dense(bits);
        if count <= self.sparse_max {
            let mut v = Vec::with_capacity(count);
            set.for_each(|i| v.push(i));
            return Rc::new(Set::Sparse(v));
        }
        Rc::new(set)
    }
}

/// 前段になれるノード（FF・FSM・メモリ・入力ポート）。探索はここで止まる。
fn is_endpoint(nl: &Netlist, i: NodeId) -> bool {
    let k = nl.nodes[i].kind;
    k.is_state() || k == NodeKind::In
}

/// 組み合わせセルごとの集合。`data_only` なら data の辺だけを通る。添字はノード番号（前段・ポートは空）。
fn cone_sets(
    nl: &Netlist,
    preds: &[Vec<usize>],
    eid: &[u32],
    maker: &Maker,
    data_only: bool,
    share_with: Option<&[Rc<Set>]>,
) -> Vec<Rc<Set>> {
    let n = nl.nodes.len();
    let keep = |e: &Edge| !data_only || e.dkind == PinKind::Data;

    // 依存の向き（行き先 → 入力側）の辺で作ると、強連結成分は依存される側から先に出てくる
    let graph_edges = nl
        .edges
        .iter()
        .filter(|e| keep(e) && !is_endpoint(nl, e.dst) && !is_endpoint(nl, e.src))
        .map(|e| (e.dst, e.src));
    // 再帰しない SCC（セルが一直線に何万個続いてもスタックがあふれない）
    let sccs = crate::scc::strongly_connected_components(n, graph_edges);
    let mut comp = vec![usize::MAX; n];
    let mut comp_sets: Vec<Rc<Set>> = Vec::with_capacity(sccs.len());
    let mut leaves: Vec<u32> = Vec::new();
    let mut parts: Vec<Rc<Set>> = Vec::new();
    for c in &sccs {
        // 前段・ポートは辺を持たない 1 点の成分。集合は要らない
        if c.iter().any(|&ix| is_endpoint(nl, ix)) {
            comp_sets.push(maker.empty.clone());
            continue;
        }
        let ci = comp_sets.len();
        for &ix in c {
            comp[ix] = ci;
        }
        leaves.clear();
        parts.clear();
        for &ix in c {
            for &ei in &preds[ix] {
                let e = &nl.edges[ei];
                if !keep(e) {
                    continue;
                }
                if is_endpoint(nl, e.src) {
                    leaves.push(eid[e.src]);
                } else if comp[e.src] != ci {
                    parts.push(comp_sets[comp[e.src]].clone());
                }
            }
        }
        let mut set = maker.union(&leaves, &parts);
        // `any` が `data` と同じ中身（その先に control の辺が無い）なら、`data` のものを共有して、集合の量を減らす。
        // ループの成分（2 つ以上）は、メンバーごとに `data` が違いうるので共有しない
        if let (Some(data), [only]) = (share_with, c.as_slice())
            && set.same(&data[*only])
        {
            set = data[*only].clone();
        }
        comp_sets.push(set);
    }
    (0..n)
        .map(|i| match comp[i] {
            usize::MAX => maker.empty.clone(),
            ci => comp_sets[ci].clone(),
        })
        .collect()
}

/// 全部の状態ノード（`states`）の前段。返す値の添字はノード番号で、状態でないものは空。
pub(super) fn all(
    nl: &Netlist,
    preds: &[Vec<usize>],
    states: &[NodeId],
) -> Vec<IndexMap<NodeId, PinKind>> {
    let n = nl.nodes.len();
    let mut out: Vec<IndexMap<NodeId, PinKind>> = vec![IndexMap::new(); n];
    if states.is_empty() {
        return out;
    }

    // 辺の元になっている前段だけに添字を振る（ノード番号の昇順）
    let mut eid = vec![u32::MAX; n];
    let mut used = vec![false; n];
    for e in &nl.edges {
        if is_endpoint(nl, e.src) {
            used[e.src] = true;
        }
    }
    let mut endpoints: Vec<NodeId> = Vec::new();
    for (i, &u) in used.iter().enumerate() {
        if u {
            eid[i] = endpoints.len() as u32;
            endpoints.push(i);
        }
    }
    let maker = Maker::new(endpoints.len());
    // data を先に作り、any は同じ中身のものを data と共有する
    let data = cone_sets(nl, preds, &eid, &maker, true, None);
    let any = cone_sets(nl, preds, &eid, &maker, false, Some(&data));

    let mut any_leaves: Vec<u32> = Vec::new();
    let mut data_leaves: Vec<u32> = Vec::new();
    let mut any_parts: Vec<Rc<Set>> = Vec::new();
    let mut data_parts: Vec<Rc<Set>> = Vec::new();
    for &ff in states {
        any_leaves.clear();
        data_leaves.clear();
        any_parts.clear();
        data_parts.clear();
        for &ei in &preds[ff] {
            let e = &nl.edges[ei];
            let is_data = e.dkind == PinKind::Data;
            if is_endpoint(nl, e.src) {
                any_leaves.push(eid[e.src]);
                if is_data {
                    data_leaves.push(eid[e.src]);
                }
            } else {
                any_parts.push(any[e.src].clone());
                if is_data {
                    data_parts.push(data[e.src].clone());
                }
            }
        }
        let a = maker.union(&any_leaves, &any_parts);
        let d = maker.union(&data_leaves, &data_parts);
        let mut found: IndexMap<NodeId, PinKind> = IndexMap::new();
        a.for_each(|i| {
            let kind = if d.contains(i) {
                PinKind::Data
            } else {
                PinKind::Control
            };
            found.insert(endpoints[i as usize], kind);
        });
        out[ff] = found;
    }
    out
}
