//! 段数・領域・深さ・レーンの解析（仕様書 §5）。
//!
//! Python 版は dict の挿入順と再帰の訪問順に結果が依る箇所がある（同点の `max`、ループを
//! 仮の値で切る ASAP/ALAP/深さ）。同じ結果になるよう、ノードと辺は `Vec`/`IndexMap` の並びのまま
//! 回し、再帰は明示スタックで同じ順に辿る。同点は「先に見たもの」を取る
//! （`Iterator::max_by_key` は同点で最後を返すので使わない）。

use std::collections::HashSet;

use indexmap::IndexMap;

use crate::netlist::{Netlist, NodeId, NodeKind, PinKind, TOP_OWNER};

mod sources;

/// 解析の結果。ノードごとの値は `Netlist::nodes` と同じ添字。
#[derive(Debug, Clone)]
pub struct Analysis {
    /// FF・FSM・メモリの段数（それ以外は 0）
    pub stage: Vec<u32>,
    /// ⟲（ループの中、または自己ループ）
    pub looped: Vec<bool>,
    /// 組み合わせセルの領域。FF は段数、入力ポートは 0、出力ポートは `out_zone`
    pub zone: Vec<u32>,
    /// 領域内の論理段の深さ（組み合わせセルだけ。それ以外は 0）
    pub depth: Vec<u32>,
    /// 最大の段数
    pub max_stage: u32,
    /// 出力ポートの領域（`max_stage + 1`）
    pub out_zone: u32,
    /// 機能（レーン）。どこにもつながらないポートは `None`（描かない）
    pub lane: Vec<Option<String>>,
    /// ノードごとの入ってくる辺（`Netlist::edges` の添字）
    pub preds: Vec<Vec<usize>>,
    /// ノードごとの出ていく辺
    pub succs: Vec<Vec<usize>>,
    /// FF ごとの前段（FF・入力ポート）と接続の種類。並びは前段のノード番号の昇順（意味は無い）
    pub sources: Vec<IndexMap<NodeId, PinKind>>,
}

/// 段数表の 1 行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageRow {
    /// 機能（レーン）の名前。
    pub lane: String,
    /// FF の段数（1 から）。
    pub stage: u32,
    /// FF（レジスタ）の名前。
    pub name: String,
}

/// 段数・⟲・領域・深さ・レーンを求める（Python 版の `analyze` と `assign_lanes`）。
///
/// 同点は先に見たものを取り、結果はノードと辺の並びだけで決まる（`HashMap` の順には依らない）。
pub fn analyze(nl: &Netlist) -> Analysis {
    let n = nl.nodes.len();
    let mut preds = vec![Vec::new(); n];
    let mut succs = vec![Vec::new(); n];
    for (i, e) in nl.edges.iter().enumerate() {
        preds[e.dst].push(i);
        succs[e.src].push(i);
    }

    let states: Vec<NodeId> = (0..n).filter(|&i| nl.nodes[i].kind.is_state()).collect();

    // FF ごとの前段
    let sources = sources::all(nl, &preds, &states);

    // data 接続だけのグラフで強連結成分を求める
    let mut sidx = vec![usize::MAX; n];
    for (i, &ff) in states.iter().enumerate() {
        sidx[ff] = i;
    }
    let mut self_loop = vec![false; n];
    let mut scc_edges: Vec<(usize, usize)> = Vec::new();
    for &dst in &states {
        for (&src, &k) in &sources[dst] {
            if k == PinKind::Data && nl.nodes[src].kind.is_state() {
                scc_edges.push((sidx[src], sidx[dst]));
                if src == dst {
                    self_loop[dst] = true;
                }
            }
        }
    }
    // 逆トポロジカル順（消費側の成分が先）で返る。Python 版の `reversed` と同じ向きで数える。
    // 再帰しない実装（FF が一直線に何万段続いてもスタックがあふれない）
    let sccs: Vec<Vec<NodeId>> = crate::scc::strongly_connected_components(states.len(), scc_edges)
        .into_iter()
        .map(|c| c.into_iter().map(|i| states[i]).collect())
        .collect();
    let mut comp = vec![usize::MAX; n];
    let mut looped = vec![false; n];
    for (ci, c) in sccs.iter().enumerate() {
        let is_loop = c.len() > 1 || self_loop[c[0]];
        for &v in c {
            comp[v] = ci;
            looped[v] = is_loop;
        }
    }
    let mut comp_stage = vec![0u32; sccs.len()];
    for ci in (0..sccs.len()).rev() {
        let mut best = 0;
        for &v in &sccs[ci] {
            for (&s, &k) in &sources[v] {
                if k == PinKind::Data && nl.nodes[s].kind.is_state() && comp[s] != ci {
                    best = best.max(comp_stage[comp[s]]);
                }
            }
        }
        // 同期読み出しのメモリは、アドレスを受けてから 2 クロック後にデータが出る
        let inc = if sccs[ci].iter().any(|&v| nl.nodes[v].sync_read()) {
            2
        } else {
            1
        };
        comp_stage[ci] = best + inc;
    }
    let mut stage = vec![0u32; n];
    for &v in &states {
        stage[v] = comp_stage[comp[v]];
    }
    let max_stage = stage.iter().copied().max().unwrap_or(0);
    let out_zone = max_stage + 1;

    // 領域。ASAP/ALAP は互いに独立のメモなので、ノード順に全部求めてよい
    let comb: Vec<NodeId> = (0..n)
        .filter(|&i| nl.nodes[i].kind == NodeKind::Comb)
        .collect();
    let mut memo_a: Vec<Option<u32>> = vec![None; n];
    let mut memo_l: Vec<Option<u32>> = vec![None; n];
    for &c in &comb {
        asap(nl, &preds, &stage, &mut memo_a, c);
        alap(nl, &succs, &stage, out_zone, &mut memo_l, c);
    }
    let mut zone = vec![0u32; n];
    for i in 0..n {
        zone[i] = match nl.nodes[i].kind {
            k if k.is_state() => stage[i],
            NodeKind::In => 0,
            NodeKind::Out => out_zone,
            _ => {
                let a = memo_a[i].unwrap_or(0);
                let l = memo_l[i].unwrap_or(out_zone);
                // ループの中の加算器は、帰還の ALAP が遅くても FF の手前（ASAP 側）に置く
                1.max(if a > 0 { a.min(l) } else { l })
            }
        };
    }

    // 領域内の深さ
    let mut memo_d: Vec<Option<u32>> = vec![None; n];
    for &c in &comb {
        depth_of(nl, &succs, &zone, &mut memo_d, c);
    }
    let depth: Vec<u32> = memo_d.iter().map(|d| d.unwrap_or(0)).collect();

    let lane = assign_lanes(nl, &preds, &succs, &stage);

    Analysis {
        stage,
        looped,
        zone,
        depth,
        max_stage,
        out_zone,
        lane,
        preds,
        succs,
        sources,
    }
}

/// FF から入力側へ組み合わせ回路をたどり、前段の FF / 入力ポートを求める（元の実装。`sources::all` の答え合わせ用）。
///
/// 途中で control ピンを通った経路は control になる。同じ前段へ data の経路が 1 本でもあれば data。
#[cfg(test)]
fn ff_sources(nl: &Netlist, preds: &[Vec<usize>], ff: NodeId) -> IndexMap<NodeId, PinKind> {
    let mut found: IndexMap<NodeId, PinKind> = IndexMap::new();
    let mut stack: Vec<(NodeId, PinKind)> = preds[ff]
        .iter()
        .map(|&ei| (nl.edges[ei].src, nl.edges[ei].dkind))
        .collect();
    // 先へ進むかどうかは src と経路の種類だけで決まる（出力ピンの名前は関係ない）
    let mut seen: HashSet<(NodeId, PinKind)> = HashSet::new();
    while let Some((src, k)) = stack.pop() {
        if !seen.insert((src, k)) {
            continue;
        }
        let s = &nl.nodes[src];
        if s.kind.is_state() || s.kind == NodeKind::In {
            if found.get(&src) != Some(&PinKind::Data) {
                found.insert(src, k);
            }
            continue;
        }
        for &ei in &preds[src] {
            let e = &nl.edges[ei];
            let k2 = if e.dkind == PinKind::Control {
                PinKind::Control
            } else {
                k
            };
            stack.push((e.src, k2));
        }
    }
    found
}

struct Frame {
    node: NodeId,
    next: usize,
    best: u32,
}

/// 入力側の最大値。ループは先に仮の値 0 を入れて切る。訪問の順は Python 版の再帰と同じ。
fn asap(nl: &Netlist, preds: &[Vec<usize>], stage: &[u32], memo: &mut [Option<u32>], start: NodeId) {
    if memo[start].is_some() {
        return;
    }
    memo[start] = Some(0);
    let mut stack = vec![Frame {
        node: start,
        next: 0,
        best: 0,
    }];
    while let Some(top) = stack.last_mut() {
        if let Some(&ei) = preds[top.node].get(top.next) {
            top.next += 1;
            let src = nl.edges[ei].src;
            let s = &nl.nodes[src];
            if s.kind.is_state() {
                top.best = top.best.max(stage[src] + 1);
            } else if s.kind == NodeKind::In {
                top.best = top.best.max(1);
            } else if let Some(v) = memo[src] {
                top.best = top.best.max(v);
            } else {
                memo[src] = Some(0);
                stack.push(Frame {
                    node: src,
                    next: 0,
                    best: 0,
                });
            }
        } else {
            let done = stack.pop().expect("loop condition guarantees a frame");
            memo[done.node] = Some(done.best);
            if let Some(parent) = stack.last_mut() {
                parent.best = parent.best.max(done.best);
            }
        }
    }
}

/// 出力側の最小値。ループは先に仮の値 `out_zone` を入れて切る。
fn alap(
    nl: &Netlist,
    succs: &[Vec<usize>],
    stage: &[u32],
    out_zone: u32,
    memo: &mut [Option<u32>],
    start: NodeId,
) {
    if memo[start].is_some() {
        return;
    }
    memo[start] = Some(out_zone);
    let mut stack = vec![Frame {
        node: start,
        next: 0,
        best: out_zone,
    }];
    while let Some(top) = stack.last_mut() {
        if let Some(&ei) = succs[top.node].get(top.next) {
            top.next += 1;
            let dst = nl.edges[ei].dst;
            let d = &nl.nodes[dst];
            if d.kind.is_state() {
                top.best = top.best.min(stage[dst]);
            } else if d.kind == NodeKind::Out {
                top.best = top.best.min(out_zone);
            } else if let Some(v) = memo[dst] {
                top.best = top.best.min(v);
            } else {
                memo[dst] = Some(out_zone);
                stack.push(Frame {
                    node: dst,
                    next: 0,
                    best: out_zone,
                });
            }
        } else {
            let done = stack.pop().expect("loop condition guarantees a frame");
            memo[done.node] = Some(done.best);
            if let Some(parent) = stack.last_mut() {
                parent.best = parent.best.min(done.best);
            }
        }
    }
}

/// 同じ領域の中での、FF 側から数えた論理段の深さ。ループは先に仮の値 1 を入れて切る。
fn depth_of(nl: &Netlist, succs: &[Vec<usize>], zone: &[u32], memo: &mut [Option<u32>], start: NodeId) {
    if memo[start].is_some() {
        return;
    }
    memo[start] = Some(1);
    let mut stack = vec![Frame {
        node: start,
        next: 0,
        best: 1,
    }];
    while let Some(top) = stack.last_mut() {
        if let Some(&ei) = succs[top.node].get(top.next) {
            top.next += 1;
            let dst = nl.edges[ei].dst;
            if nl.nodes[dst].kind == NodeKind::Comb && zone[dst] == zone[top.node] {
                if let Some(v) = memo[dst] {
                    top.best = top.best.max(v + 1);
                } else {
                    memo[dst] = Some(1);
                    stack.push(Frame {
                        node: dst,
                        next: 0,
                        best: 1,
                    });
                }
            }
        } else {
            let done = stack.pop().expect("loop condition guarantees a frame");
            memo[done.node] = Some(done.best);
            if let Some(parent) = stack.last_mut() {
                parent.best = parent.best.max(done.best + 1);
            }
        }
    }
}

/// 同点なら先に見たものを返す最大（`max_by_key` は同点で最後を返す）。
fn first_max_by_key<T, K: Ord>(items: impl IntoIterator<Item = T>, key: impl Fn(&T) -> K) -> Option<T> {
    let mut best: Option<(K, T)> = None;
    for item in items {
        let k = key(&item);
        match &best {
            Some((bk, _)) if *bk >= k => {}
            _ => best = Some((k, item)),
        }
    }
    best.map(|(_, t)| t)
}

/// 同点なら先に見たものを返す最小。
fn first_min_by_key<T, K: Ord>(items: impl IntoIterator<Item = T>, key: impl Fn(&T) -> K) -> Option<T> {
    let mut best: Option<(K, T)> = None;
    for item in items {
        let k = key(&item);
        match &best {
            Some((bk, _)) if *bk <= k => {}
            _ => best = Some((k, item)),
        }
    }
    best.map(|(_, t)| t)
}

/// 票の表で、最多の機能（同点なら先に票が入ったもの）。
fn top_vote(votes: &IndexMap<String, usize>) -> Option<String> {
    first_max_by_key(votes.iter(), |(_, c)| **c).map(|(k, _)| k.clone())
}

/// レーンの根：機能の区分を数え始める階層（トップからの階層名。トップそのものは空）。
///
/// トップから始めて、いまの階層に直接あるインスタンス（中に部品を持つもの）がちょうど 1 つで、その階層に直接書かれた
/// FF・FSM・メモリが 1 つも無いあいだ、その 1 つのインスタンスへ下りる（`u_gpu_top` だけを置いた包みの top など）。
/// 下りた先に子のインスタンスが無ければ、そこで止まる。包みでない設計では、いつも空（トップ）。
pub(crate) fn lane_root(nl: &Netlist) -> String {
    let mut root = String::new();
    loop {
        // root の下（root 自身は含まない）にある持ち主の、root の次の要素
        let mut children: Vec<&str> = Vec::new();
        let mut direct_state = false;
        for node in &nl.nodes {
            let owner = node.owner.as_str();
            let rest = if root.is_empty() {
                if owner == TOP_OWNER {
                    if node.kind.is_state() {
                        direct_state = true;
                    }
                    continue;
                }
                owner
            } else if owner == root {
                if node.kind.is_state() {
                    direct_state = true;
                }
                continue;
            } else if let Some(r) = owner.strip_prefix(root.as_str()).and_then(|r| r.strip_prefix('.')) {
                r
            } else {
                // 根より上（包み）に直接書かれたもの。根の直下の論理と同じ扱い
                if node.kind.is_state() {
                    direct_state = true;
                }
                continue;
            };
            let first = rest.split('.').next().unwrap_or(rest);
            if !children.contains(&first) {
                children.push(first);
            }
        }
        if direct_state || children.len() != 1 {
            return root;
        }
        root = if root.is_empty() { children[0].to_string() } else { format!("{root}.{}", children[0]) };
    }
}

/// 持ち主のインスタンスの、根の次の要素までの階層名（根がトップなら `u_a.u_b` → `u_a`。根が `u_w` なら `u_w.u_a.u_b` → `u_w.u_a`）。
/// 根に直接書かれた論理と、根より上（包み）に直接書かれた論理は `None`。
fn owner_lane(owner: &str, root: &str) -> Option<String> {
    if owner == TOP_OWNER {
        return None;
    }
    if root.is_empty() {
        return Some(owner.split('.').next().unwrap_or(owner).to_string());
    }
    let rest = owner.strip_prefix(root)?.strip_prefix('.')?;
    Some(format!("{root}.{}", rest.split('.').next().unwrap_or(rest)))
}

fn assign_lanes(nl: &Netlist, preds: &[Vec<usize>], succs: &[Vec<usize>], stage: &[u32]) -> Vec<Option<String>> {
    let n = nl.nodes.len();
    let mut lane: Vec<Option<String>> = vec![None; n];
    let root = lane_root(nl);
    // 根に FF・FSM・メモリが 1 つも直接書かれず（部品をつなぐだけ）、根より下にはある：
    // 根に直接書かれた組み合わせ論理は、近くの FF の多数決でなく結線の論理としてレーン `top` に置く
    let pure_structural_top = {
        let mut direct = false;
        let mut below = false;
        for node in nl.nodes.iter().filter(|n| n.kind.is_state()) {
            if owner_lane(&node.owner, &root).is_some() {
                below = true;
            } else {
                direct = true;
            }
        }
        !direct && below
    };

    for (i, node) in nl.nodes.iter().enumerate() {
        if node.kind.is_state() {
            lane[i] = Some(match node.func.as_deref().filter(|f| !f.is_empty()) {
                Some(f) => f.to_string(),
                None => owner_lane(&node.owner, &root).unwrap_or_else(|| "top".to_string()),
            });
        }
    }

    // 規則 3（後段 FF のうち段数が最小）と規則 4（前段 FF のうち段数が最大）の答えを、セルごとの探索でなく
    // 1 回の伝播で求める。ループに関わらないセルだけ（`None` は元の探索に任せる）
    let fast_cons = best_reachable_state(nl, succs, stage, Direction::Forward);
    let fast_ups = best_reachable_state(nl, preds, stage, Direction::Backward);

    // インスタンス階層ごとの、その中の FF のレーンの票
    let mut inst_lane: IndexMap<String, IndexMap<String, usize>> = IndexMap::new();
    for (i, node) in nl.nodes.iter().enumerate() {
        if node.kind.is_state() && node.owner != TOP_OWNER {
            let parts: Vec<&str> = node.owner.split('.').collect();
            let l = lane[i].clone().unwrap_or_default();
            for k in 1..=parts.len() {
                *inst_lane
                    .entry(parts[..k].join("."))
                    .or_default()
                    .entry(l.clone())
                    .or_insert(0) += 1;
            }
        }
    }

    for i in 0..n {
        let node = &nl.nodes[i];
        if node.kind != NodeKind::Comb {
            continue;
        }
        if let Some(f) = node.func.as_deref().filter(|f| !f.is_empty()) {
            lane[i] = Some(f.to_string());
            continue;
        }
        if let Some(first) = owner_lane(&node.owner, &root) {
            lane[i] = Some(match inst_lane.get(node.owner.as_str()).and_then(top_vote) {
                Some(l) => l,
                None => first,
            });
            continue;
        }
        if pure_structural_top {
            lane[i] = Some("top".to_string());
            continue;
        }
        // 組み合わせループの先にある（または通る）セルだけは、元の深さ優先の探索で求める
        let cons = match &fast_cons[i] {
            Some(ans) => *ans,
            None => first_min_by_key(data_ff_consumers(nl, succs, i), |&f| stage[f]),
        };
        if let Some(f) = cons {
            lane[i] = lane[f].clone();
            continue;
        }
        let ups = match &fast_ups[i] {
            Some(ans) => *ans,
            None => first_max_by_key(upstream_ffs(nl, preds, i), |&f| stage[f]),
        };
        if let Some(f) = ups {
            lane[i] = lane[f].clone();
            continue;
        }
        lane[i] = Some("top".to_string());
    }

    // 出力ポートは最初の駆動元のレーン（この時点で入力ポートにはまだ機能が無いので、入力ポート直結は top になる）
    for i in 0..n {
        if nl.nodes[i].kind == NodeKind::Out {
            let first = preds[i]
                .iter()
                .map(|&ei| nl.edges[ei].src)
                .find(|&s| lane[s].is_some());
            lane[i] = Some(match first {
                Some(s) => lane[s].clone().unwrap_or_else(|| "top".to_string()),
                None => "top".to_string(),
            });
        }
    }

    for i in 0..n {
        if nl.nodes[i].kind != NodeKind::In {
            continue;
        }
        let mut votes: IndexMap<String, usize> = IndexMap::new();
        for &ei in &succs[i] {
            let e = &nl.edges[ei];
            if let Some(l) = &lane[e.dst] {
                let w = if e.dkind == PinKind::Data { 2 } else { 1 };
                *votes.entry(l.clone()).or_insert(0) += w;
            }
        }
        if let Some(l) = top_vote(&votes) {
            lane[i] = Some(l);
        }
    }
    lane
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    /// 後段へ（data 経路だけ）。段数が最小の FF を探す
    Forward,
    /// 前段へ（全経路）。段数が最大の FF を探す
    Backward,
}

/// 各組み合わせセルについて、`data_ff_consumers`（Forward）/ `upstream_ffs`（Backward）の深さ優先の列から
/// `first_min_by_key` / `first_max_by_key` で選んだ FF を、元の探索を繰り返さずに求める。
/// 戻りは、セルごとに `Some(答え)`（FF が無ければ `Some(None)`）か、`None`（組み合わせループに関わるので元の探索に任せる）。
///
/// 同じになる理由（ループが無い場合）：セル v から届く FF の段数の最小を m とする。元の探索は辺を順に辿り、
/// 「その辺の先から届く FF に段数 m があるのは、最初にどの辺か」が決める最初の m を見つける。
/// それより前の辺の先から届く FF は、探索のその時点までにすべて見つかっていて m ではない。
/// 前の辺で訪問済みになったセルは、そこから届く FF が前の辺の先に含まれるので m に届かず、
/// 訪問済みで飛ばされても m の FF の出会う順は変わらない。したがって答えは、
/// 「届く最小が m に等しい最初の辺」の先（FF ならそれ、セルならそのセルの答え）に再帰的に等しく、
/// 子の答えを使う 1 回の後ろ向きの走査で求まる。ループがあると、スタックに載っているセルが訪問済みで飛ばされて
/// この性質が崩れるので、ループに関わる（ループへ届く）セルは `None` にして元の探索に戻す。
fn best_reachable_state(
    nl: &Netlist,
    adj: &[Vec<usize>],
    stage: &[u32],
    dir: Direction,
) -> Vec<Option<Option<NodeId>>> {
    let n = nl.nodes.len();
    let neighbor = |ei: usize| match dir {
        Direction::Forward => nl.edges[ei].dst,
        Direction::Backward => nl.edges[ei].src,
    };
    let relevant = |ei: usize| dir == Direction::Backward || nl.edges[ei].dkind == PinKind::Data;
    let better = |a: u32, b: u32| match dir {
        Direction::Forward => a < b,
        Direction::Backward => a > b,
    };
    // 0 = 未訪問、1 = 探索中、2 = 済み
    let mut color = vec![0u8; n];
    let mut tainted = vec![false; n];
    let mut ans: Vec<Option<(u32, NodeId)>> = vec![None; n];
    for start in 0..n {
        if nl.nodes[start].kind != NodeKind::Comb || color[start] != 0 {
            continue;
        }
        color[start] = 1;
        let mut stack: Vec<(NodeId, usize)> = vec![(start, 0)];
        while let Some(top) = stack.last_mut() {
            let v = top.0;
            if let Some(&ei) = adj[v].get(top.1) {
                top.1 += 1;
                if !relevant(ei) {
                    continue;
                }
                let w = neighbor(ei);
                if nl.nodes[w].kind != NodeKind::Comb {
                    continue;
                }
                match color[w] {
                    0 => {
                        color[w] = 1;
                        stack.push((w, 0));
                    }
                    1 => tainted[v] = true,
                    _ => {
                        if tainted[w] {
                            tainted[v] = true;
                        }
                    }
                }
            } else {
                if !tainted[v] {
                    let mut best: Option<(u32, NodeId)> = None;
                    for &ei in &adj[v] {
                        if !relevant(ei) {
                            continue;
                        }
                        let w = neighbor(ei);
                        let cand = if nl.nodes[w].kind.is_state() {
                            Some((stage[w], w))
                        } else if nl.nodes[w].kind == NodeKind::Comb {
                            ans[w]
                        } else {
                            None
                        };
                        // 厳密に良いときだけ置き換える（同点は先に見たもの）
                        if let Some(c) = cand
                            && best.is_none_or(|b| better(c.0, b.0))
                        {
                            best = Some(c);
                        }
                    }
                    ans[v] = best;
                }
                color[v] = 2;
                let t = tainted[v];
                stack.pop();
                if t && let Some(parent) = stack.last() {
                    tainted[parent.0] = true;
                }
            }
        }
    }
    (0..n)
        .map(|i| {
            if nl.nodes[i].kind != NodeKind::Comb || tainted[i] {
                None
            } else {
                Some(ans[i].map(|(_, f)| f))
            }
        })
        .collect()
}

/// data 経路でつながる後段の FF（深さ優先の出会う順）。
fn data_ff_consumers(nl: &Netlist, succs: &[Vec<usize>], start: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut stack: Vec<(NodeId, usize)> = vec![(start, 0)];
    while let Some(top) = stack.last_mut() {
        let Some(&ei) = succs[top.0].get(top.1) else {
            stack.pop();
            continue;
        };
        top.1 += 1;
        let e = &nl.edges[ei];
        if e.dkind != PinKind::Data || !seen.insert(e.dst) {
            continue;
        }
        let d = &nl.nodes[e.dst];
        if d.kind.is_state() {
            out.push(e.dst);
        } else if d.kind == NodeKind::Comb {
            stack.push((e.dst, 0));
        }
    }
    out
}

/// 前段の FF（組み合わせ回路を逆にたどり、深さ優先の出会う順）。
fn upstream_ffs(nl: &Netlist, preds: &[Vec<usize>], start: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut stack: Vec<(NodeId, usize)> = vec![(start, 0)];
    while let Some(top) = stack.last_mut() {
        let Some(&ei) = preds[top.0].get(top.1) else {
            stack.pop();
            continue;
        };
        top.1 += 1;
        let src = nl.edges[ei].src;
        if !seen.insert(src) {
            continue;
        }
        let s = &nl.nodes[src];
        if s.kind.is_state() {
            out.push(src);
        } else if s.kind == NodeKind::Comb {
            stack.push((src, 0));
        }
    }
    out
}

/// 段数表の行を (機能, 段, 名前) の昇順に並べる。
pub fn stage_rows(nl: &Netlist, a: &Analysis) -> Vec<StageRow> {
    let all: Vec<NodeId> = (0..nl.nodes.len()).collect();
    stage_rows_for(nl, a, &all)
}

/// 段数表の行のうち、`ids` のノードの分だけ（選んで描くときの段数表）。段数と機能は全体の解析の値。
pub fn stage_rows_for(nl: &Netlist, a: &Analysis, ids: &[NodeId]) -> Vec<StageRow> {
    let mut rows: Vec<StageRow> = ids
        .iter()
        .copied()
        .filter(|&i| nl.nodes[i].kind.is_state())
        .map(|i| StageRow {
            lane: a.lane[i].clone().unwrap_or_else(|| "top".to_string()),
            stage: a.stage[i],
            name: nl.nodes[i].name.clone(),
        })
        .collect();
    rows.sort_by(|x, y| (&x.lane, x.stage, &x.name).cmp(&(&y.lane, y.stage, &y.name)));
    rows
}

/// 段数表の文字列。1 行目は見出し、以下 `機能\t段\tFF名`。
pub fn stage_table(nl: &Netlist, a: &Analysis) -> String {
    table_of_rows(&stage_rows(nl, a))
}

/// 段数表の行から文字列を作る（1 行目は見出し）。
pub fn table_of_rows(rows: &[StageRow]) -> String {
    let mut s = String::from("機能\t段\tFF\n");
    for r in rows {
        s.push_str(&format!("{}\t{}\t{}\n", r.lane, r.stage, r.name));
    }
    s
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    /// 乱数（試験を毎回同じにするための小さな線形合同法）。
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((self.0 >> 33) as usize) % n.max(1)
        }
    }

    /// 入力・FF・組み合わせ（xor・mux）をランダムにつないだ Yosys の JSON。組み合わせの入力は後ろのセルの出力も選ぶので、
    /// 組み合わせループができる。mux の S（選択）は control の辺になる。
    fn random_netlist(seed: u64, n_in: usize, n_ff: usize, n_comb: usize) -> Netlist {
        let mut r = Lcg(seed);
        let total = 2 + n_in + n_ff + n_comb;
        let (clk, in0) = (2usize, 3usize);
        let ff_q = |k: usize| in0 + n_in + k;
        let comb_y = |k: usize| in0 + n_in + n_ff + k;
        let _ = total;
        let any_net = |r: &mut Lcg| in0 + r.next(n_in + n_ff + n_comb);
        let mut cells = serde_json::Map::new();
        for k in 0..n_ff {
            let d = any_net(&mut r);
            // 半分は許可（EN）つき。FF 自身の control の辺も試す
            let cell = if r.next(2) == 0 {
                json!({"type":"$dff","parameters":{},"attributes":{},
                       "port_directions":{"CLK":"input","D":"input","Q":"output"},
                       "connections":{"CLK":[clk],"D":[d],"Q":[ff_q(k)]}})
            } else {
                let en = any_net(&mut r);
                json!({"type":"$dffe","parameters":{},"attributes":{},
                       "port_directions":{"CLK":"input","D":"input","EN":"input","Q":"output"},
                       "connections":{"CLK":[clk],"D":[d],"EN":[en],"Q":[ff_q(k)]}})
            };
            cells.insert(format!("ff{k}"), cell);
        }
        for k in 0..n_comb {
            let (a, b) = (any_net(&mut r), any_net(&mut r));
            let cell = if r.next(2) == 0 {
                json!({"type":"$xor","parameters":{},"attributes":{},
                       "port_directions":{"A":"input","B":"input","Y":"output"},
                       "connections":{"A":[a],"B":[b],"Y":[comb_y(k)]}})
            } else {
                let s = any_net(&mut r);
                json!({"type":"$mux","parameters":{},"attributes":{},
                       "port_directions":{"A":"input","B":"input","S":"input","Y":"output"},
                       "connections":{"A":[a],"B":[b],"S":[s],"Y":[comb_y(k)]}})
            };
            cells.insert(format!("c{k}"), cell);
        }
        let mut ports = serde_json::Map::new();
        ports.insert("clk".into(), json!({"direction":"input","bits":[clk]}));
        for k in 0..n_in {
            ports.insert(
                format!("i{k}"),
                json!({"direction":"input","bits":[in0 + k]}),
            );
        }
        ports.insert(
            "o".into(),
            json!({"direction":"output","bits":[any_net(&mut r)]}),
        );
        let main = json!({"modules":{"top":{"ports":ports,"cells":cells,"netnames":{}}}});
        let pre = json!({"modules":{"top":{"ports":ports,"cells":{},"netnames":{}}}});
        crate::netlist_from_json(&main.to_string(), &pre.to_string(), "top")
            .expect("乱数のネットリスト")
    }

    fn as_map(m: &IndexMap<NodeId, PinKind>) -> BTreeMap<NodeId, PinKind> {
        m.iter().map(|(&k, &v)| (k, v)).collect()
    }

    fn check_same_as_the_original(nl: &Netlist) -> usize {
        let n = nl.nodes.len();
        let mut preds = vec![Vec::new(); n];
        for (i, e) in nl.edges.iter().enumerate() {
            preds[e.dst].push(i);
        }
        let states: Vec<NodeId> = (0..n).filter(|&i| nl.nodes[i].kind.is_state()).collect();
        let fast = sources::all(nl, &preds, &states);
        let mut control = 0;
        for &ff in &states {
            let slow = ff_sources(nl, &preds, ff);
            assert_eq!(as_map(&fast[ff]), as_map(&slow), "FF {ff} の前段");
            control += slow.values().filter(|&&k| k == PinKind::Control).count();
        }
        control
    }

    #[test]
    fn the_shared_cone_search_gives_the_same_sources_as_the_original_search() {
        // 小さいもの（ループが多い）から、ビット集合に切り替わる大きさ（前段が 100 以上）まで
        let mut control = 0;
        for seed in 0..400u64 {
            let (i, f, c) = match seed % 4 {
                0 => (2, 3, 6),
                1 => (3, 6, 30),
                2 => (5, 12, 60),
                _ => (60, 80, 240),
            };
            control += check_same_as_the_original(&random_netlist(seed, i, f, c));
        }
        assert!(
            control > 100,
            "control の経路も十分に試した（{control} 件）"
        );
    }
}
