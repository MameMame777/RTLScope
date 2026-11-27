//! ノードの持ち主（どのインスタンスの部品か）と、名前付きのネットの持ち主を決める。
//!
//! 持ち主は、絞って描くときに「選んだインスタンスの部品か」を引く手がかりになる。解析・配置・描画は
//! Yosys の名前を見ない決まりなので、名前を読むのはここ（フロントエンド）だけで、結果は `Node::owner` に入れて渡す。
//!
//! 名前からの決め方（Yosys が flatten したあとの名前の付き方に基づく）：
//! - `$flatten\u_dp.$…`：flatten が子のセルに付ける接頭辞が持ち主（`$flatten\u_a.\u_b.$…` は `u_a.u_b`）。
//! - FSM・メモリ：名前（`u_ctrl.st`・`u_fifo.mem`）の階層。名前が素ならトップ。
//! - `$` で始まる素の名前（`$add$x.sv:3$4`・`$procdff$44`）：flatten の接頭辞が無い = トップのセル
//!   （子のセルは必ず `$flatten\…` が付く）。
//! - `$auto$…`（flatten のあとの最適化が作ったセル）：FF は名前（レジスタ名）の階層、組み合わせは名前に手がかりが無い。
//!   手がかりの無いセルは、つながり先の持ち主で決める（まず出力側の多数決、無ければ入力側）。

use std::collections::{HashSet, VecDeque};

use super::build::written_in;
use super::json::YModule;
use super::pre::PreInfo;
use crate::netlist::{NetName, Netlist, NodeId, NodeKind, OwnerBasis, TOP_OWNER};

/// `name`（`u_a.u_b.x[3]`）の、最も長いインスタンスの接頭辞（`u_a.u_b`）。
pub(super) fn instance_prefix(name: &str, insts: &HashSet<&str>) -> Option<String> {
    let mut end = name.len();
    while let Some(pos) = name[..end].rfind('.') {
        let cand = &name[..pos];
        if insts.contains(cand) {
            return Some(cand.to_string());
        }
        end = pos;
    }
    None
}

/// 名前から決まる持ち主。名前に手がかりが無ければ `None`。
fn owner_by_name(n: &crate::netlist::Node, insts: &HashSet<&str>) -> Option<String> {
    match n.kind {
        NodeKind::In | NodeKind::Out => Some(TOP_OWNER.to_string()),
        NodeKind::Fsm | NodeKind::Mem => {
            Some(instance_prefix(&n.name, insts).unwrap_or_else(|| TOP_OWNER.to_string()))
        }
        NodeKind::Ff | NodeKind::Comb => {
            if let Some(w) = written_in(&n.id) {
                // 知らない階層名（壊れた入力）は、名前では決められないことにする
                return insts.contains(w.as_str()).then_some(w);
            }
            if n.id.starts_with("$flatten\\") {
                return None;
            }
            if n.id.starts_with("$auto$") {
                // 最適化が作ったセル。FF はレジスタ名の階層が手がかり。名前がセル名のままなら手がかりが無い
                if n.kind == NodeKind::Ff && !n.name.starts_with('$') {
                    return Some(
                        instance_prefix(&n.name, insts).unwrap_or_else(|| TOP_OWNER.to_string()),
                    );
                }
                return None;
            }
            if n.id.starts_with('$') {
                // flatten の接頭辞が付かない素の名前 = トップのセル
                return Some(TOP_OWNER.to_string());
            }
            // 名前付きのセル（`u_fifo.mem` のように階層が名前に入る）
            Some(instance_prefix(&n.id, insts).unwrap_or_else(|| TOP_OWNER.to_string()))
        }
    }
}

/// 全ノードに持ち主を付ける。インスタンスが無い設計は、持ち主がトップしか無いので何もしない（全部 `.`）。
pub(super) fn assign_owners(nl: &mut Netlist) {
    if nl.instances.is_empty() {
        return;
    }
    let insts: HashSet<String> = nl.instances.iter().map(|i| i.path.clone()).collect();
    let inst_refs: HashSet<&str> = insts.iter().map(String::as_str).collect();
    let n = nl.nodes.len();
    let mut owner: Vec<Option<String>> =
        nl.nodes.iter().map(|nd| owner_by_name(nd, &inst_refs)).collect();
    let mut basis = vec![OwnerBasis::Name; n];

    if owner.iter().any(Option::is_none) {
        let mut succ: Vec<Vec<NodeId>> = vec![Vec::new(); n];
        let mut pred: Vec<Vec<NodeId>> = vec![Vec::new(); n];
        for e in &nl.edges {
            succ[e.src].push(e.dst);
            pred[e.dst].push(e.src);
        }
        let is_port = |i: NodeId| matches!(nl.nodes[i].kind, NodeKind::In | NodeKind::Out);
        // 多数決（同数なら先に出たもの）。ポートは持ち主を持たないので票に数えない
        let vote = |owner: &[Option<String>], around: &[NodeId]| -> Option<String> {
            let mut tally: Vec<(&str, usize)> = Vec::new();
            for &j in around {
                if is_port(j) {
                    continue;
                }
                let Some(o) = owner[j].as_deref() else { continue };
                match tally.iter_mut().find(|(k, _)| *k == o) {
                    Some(t) => t.1 += 1,
                    None => tally.push((o, 1)),
                }
            }
            let mut best: Option<(&str, usize)> = None;
            for t in tally {
                if best.is_none_or(|b| t.1 > b.1) {
                    best = Some(t);
                }
            }
            best.map(|(o, _)| o.to_string())
        };
        // 1 周目は出力側だけ、2 周目は出力側→入力側。決まったノードの隣を調べ直す（作業の列は決まった数だけ増える）
        for use_preds in [false, true] {
            let mut queue: VecDeque<NodeId> = (0..n).filter(|&i| owner[i].is_none()).collect();
            while let Some(x) = queue.pop_front() {
                if owner[x].is_some() {
                    continue;
                }
                let found = vote(&owner, &succ[x])
                    .or_else(|| if use_preds { vote(&owner, &pred[x]) } else { None });
                if let Some(o) = found {
                    owner[x] = Some(o);
                    basis[x] = OwnerBasis::Neighbors;
                    for &j in pred[x].iter().chain(succ[x].iter()) {
                        if owner[j].is_none() && !is_port(j) {
                            queue.push_back(j);
                        }
                    }
                }
            }
        }
    }
    for (i, nd) in nl.nodes.iter_mut().enumerate() {
        match owner[i].take() {
            Some(o) => {
                nd.owner = o;
                nd.owner_basis = basis[i];
            }
            None => {
                nd.owner = TOP_OWNER.to_string();
                nd.owner_basis = OwnerBasis::Top;
            }
        }
    }
}

/// 名前付きのネットを集める（隠れた名前とビットを持たないものは除く）。並びは `netnames` のまま。
pub(super) fn net_names(m: &YModule, pre: &PreInfo) -> Vec<NetName> {
    let insts: HashSet<&str> = pre.instances.iter().map(|i| i.path.as_str()).collect();
    let mut out = Vec::new();
    for (name, nn) in &m.netnames {
        if nn.hide_name != 0 || !nn.bits.iter().any(crate::netlist::Bit::is_net) {
            continue;
        }
        let owner = instance_prefix(name, &insts).unwrap_or_else(|| TOP_OWNER.to_string());
        let instance_port = owner != TOP_OWNER && pre.port_nets.contains(name);
        out.push(NetName { name: name.clone(), bits: nn.bits.clone(), owner, instance_port });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::{Bit, InPin, Instance, Node, OutPin, PinKind, Side};

    fn inst(path: &str) -> Instance {
        Instance {
            path: path.to_string(),
            module: "m".to_string(),
            base_module: "m".to_string(),
            parent: TOP_OWNER.to_string(),
        }
    }

    fn ff(id: &str, d: u64) -> Node {
        let mut n = Node::new(id, NodeKind::Ff, "r");
        n.ins.push(InPin {
            name: "D".to_string(),
            bits: vec![Bit::Net(d)],
            side: Side::Left,
            label: "D".to_string(),
            inverted: false,
            kind: PinKind::Data,
        });
        n.outs.push(OutPin { name: "Q".to_string(), bits: vec![Bit::Net(100 + d)], label: None });
        n
    }

    /// 名前に手がかりが無いセルの持ち主は、出力先の持ち主の多数決で決める。最初の出力先と多数が食い違う例：
    /// 出力先は a の FF が 1 つ（先）、b の FF が 2 つ。
    #[test]
    fn an_unnamed_cell_follows_the_majority_of_its_consumers_not_the_first() {
        let mut x = Node::new("$auto$opt_dff.cc:1:make_patterns_logic$1", NodeKind::Comb, "x");
        x.outs.push(OutPin { name: "Y".to_string(), bits: vec![Bit::Net(1)], label: None });
        let nodes = vec![
            x,
            ff("$flatten\\a.$dff$1", 1),
            ff("$flatten\\b.$dff$2", 1),
            ff("$flatten\\b.$dff$3", 1),
        ];
        let mut nl = Netlist::new("top", nodes);
        nl.instances = vec![inst("a"), inst("b")];
        assign_owners(&mut nl);
        assert_eq!(nl.nodes[1].owner, "a");
        assert_eq!(nl.nodes[2].owner, "b");
        assert_eq!(nl.nodes[0].owner, "b");
        assert_eq!(nl.nodes[0].owner_basis, OwnerBasis::Neighbors);
    }

    #[test]
    fn a_cell_with_no_hint_and_no_neighbours_goes_to_the_top() {
        let mut x = Node::new("$auto$x$1", NodeKind::Comb, "x");
        x.outs.push(OutPin { name: "Y".to_string(), bits: vec![Bit::Net(9)], label: None });
        let mut nl = Netlist::new("top", vec![x, ff("$flatten\\a.$dff$1", 5)]);
        nl.instances = vec![inst("a")];
        assign_owners(&mut nl);
        assert_eq!(nl.nodes[0].owner, TOP_OWNER);
        assert_eq!(nl.nodes[0].owner_basis, OwnerBasis::Top);
    }
}
