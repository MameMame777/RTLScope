//! 選んだインスタンスだけを描く（絞った図）。
//!
//! 解析（段数・領域・深さ・レーン・⟲）は設計全体で 1 回だけやり、ここでは **配置・配線・Scene に渡すネットリスト**
//! を選んだ範囲から作る。選び直すたびに Yosys も解析もやり直さない（`Schematic` が持つ索引から、選んだ部品の周りだけを辿る）。
//!
//! 絞った図のネットリスト（`View`）の作り方：
//! - 選んだ部品（持ち主が選んだインスタンスのノード）と、それにつながる本物のポート（入力・出力）を、全体の添字の順のまま写す。
//!   全部を選ぶと、ノードも辺も全体と同じ並びになり、絞らない図と同じ配置になる。
//! - 辺は、両端が選んだ部品かポートのもの（選んだもの同士の配線）を残す。
//!   外の部品から中のピンへ入る配線は受け側のピンの旗に、中から外のピンへ出る配線は駆動側のピンの旗にする（`ExtLink`）。
//!   入る旗は受け側のピンごとに 1 つ（連結の複数の駆動元は 1 つの旗にまとめる）、出る旗は駆動元（ノードと出力ピン）ごとに 1 つ。
//!   旗の名前は、全体の図と同じ信号の名前（`NetNames`）。外どうしの配線は描かない。
//! - 段数・領域・深さ・⟲・部品のレーンは全体の値を写す。ポートのレーンだけは、残った配線で全体と同じ規則で決め直す。

use std::collections::{BTreeSet, HashMap};

use indexmap::IndexMap;

use crate::analysis::Analysis;
use crate::labels::{ExtLink, ExtNet, NetNames, pin_position};
use crate::netlist::{Edge, Netlist, Node, NodeId, NodeKind, PinKind, TOP_OWNER};
use crate::scene::Peer;
use crate::{Error, NothingReason};

/// 選ぶ範囲の広さ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// そのインスタンスと、下の入れ子の全部（`u_a`）。
    Tree,
    /// そのインスタンスに直接書かれた論理だけ。入れ子の子は含めない（`u_a.`）。
    OwnOnly,
}

/// 選ぶもの 1 つ（インスタンス 1 つと、下も含むか）。
///
/// トップ自身の論理は `Pick::top()`（名前は `.`）。インスタンスの階層名は `Schematic::instances` の `path`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    /// インスタンスの階層名（トップ自身は `.`）。
    pub path: String,
    /// 下の入れ子を含むか。
    pub scope: Scope,
}

impl Pick {
    /// インスタンスと、その下の入れ子の全部。
    pub fn tree(path: impl Into<String>) -> Pick {
        Pick { path: path.into(), scope: Scope::Tree }
    }

    /// インスタンスに直接書かれた論理だけ（入れ子の子は含めない）。
    pub fn own(path: impl Into<String>) -> Pick {
        Pick { path: path.into(), scope: Scope::OwnOnly }
    }

    /// トップに直接書かれた論理（どのインスタンスにも入らないもの）。
    pub fn top() -> Pick {
        Pick { path: TOP_OWNER.to_string(), scope: Scope::OwnOnly }
    }

    /// 文字列の書き方から作る（CLI の `--only` の 1 つ分）。`.` はトップ自身、`u_a.`（末尾に `.`）は `u_a` 自身だけ、
    /// `u_a` は `u_a` と下の全部。
    pub fn parse(text: &str) -> Pick {
        if text == TOP_OWNER {
            Pick::top()
        } else if let Some(path) = text.strip_suffix('.') {
            Pick::own(path)
        } else {
            Pick::tree(text)
        }
    }

    /// 書き方（`parse` の逆。トップは `.`、自身だけは末尾に `.`）。
    pub fn name(&self) -> String {
        if self.path == TOP_OWNER {
            return TOP_OWNER.to_string();
        }
        match self.scope {
            Scope::Tree => self.path.clone(),
            Scope::OwnOnly => format!("{}.", self.path),
        }
    }
}

/// どのインスタンスを描くかの選び方。
///
/// 名前はインスタンスの階層名（`u_dp`・`u_a.u_b`）。`u_dp` は下の入れ子も含み、末尾に `.` を付けた `u_dp.` は
/// `u_dp` に直接書かれた論理だけ（入れ子の子は含めない）。`.` はトップに直接書かれた論理（どのインスタンスにも入らないもの）。
/// 文字列の書き方は `Selection::new` と CLI だけのもので、プログラムからは `Selection::from_picks` で
/// `Pick::tree` / `Pick::own` / `Pick::top` を明示して作れる。名前は `Schematic::instances` の `path` と同じ。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    picks: Vec<Pick>,
}

impl Selection {
    /// 文字列の書き方（`Pick::parse`）の並びから作る。同じものが重なっていたら最初のものだけ残す。
    pub fn new<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Selection::from_picks(names.into_iter().map(|n| Pick::parse(n.as_ref())))
    }

    /// 選ぶものの並びから作る。同じものが重なっていたら最初のものだけ残す。
    pub fn from_picks<I: IntoIterator<Item = Pick>>(picks: I) -> Self {
        let mut out: Vec<Pick> = Vec::new();
        for p in picks {
            // トップは「自身だけ」しか無いので、書き方に依らず同じものとして重ねる
            let p = if p.path == TOP_OWNER { Pick::top() } else { p };
            if !out.contains(&p) {
                out.push(p);
            }
        }
        Selection { picks: out }
    }

    /// 選んだもの（書かれた順）。
    pub fn picks(&self) -> &[Pick] {
        &self.picks
    }

    /// 選んだものの書き方（書かれた順。`u_dp`・`u_dp.`・`.`）。
    pub fn names(&self) -> Vec<String> {
        self.picks.iter().map(Pick::name).collect()
    }

    /// 絞った図の題の既定（`<top> / u_dp, u_fifo`）。
    pub fn title(&self, top: &str) -> String {
        format!("{top} / {}", self.names().join(", "))
    }
}

/// 絞った図のためのネットリストと解析（配置・配線・Scene の入力）。
///
/// ノードの添字が 2 通りある。どの値がどちらかは次のとおり（全体 = `Schematic::netlist`、絞った = `View::netlist`）：
///
/// | 値 | 添字 |
/// |---|---|
/// | `Diagram::scene` の `What::Node`・`What::Net::src`・`What::Flag::nets`・`FlagBoundary::peers` | 全体 |
/// | `Selection` で選んだ部品（`Schematic::selected_nodes`） | 全体 |
/// | `Diagram::layout`・`Diagram::routing` の配列、`Routing::nets` の `src` と `kinds` の辺 | 絞った |
/// | `View::netlist`・`View::analysis` の配列（`ExtLink::peers`・`ExtNet::src` の中だけは全体） | 絞った |
/// | `View::origin`（絞った → 全体） | 配列の添字が絞った、値が全体 |
/// | `View::sub_index`（全体 → 絞った） | 引数が全体、値が絞った |
#[derive(Debug, Clone)]
pub struct View {
    /// 選んだ部品・つながる本物のポートだけのネットリスト。範囲の外とのつながりは旗（`ext`）で、ノードにはしない。
    pub netlist: Netlist,
    /// 全体の解析から写した値（レーンのうちポートの分だけ決め直してある）。`netlist` と同じ添字。
    pub analysis: Analysis,
    /// ノードごとの、全体の `Netlist::nodes` の添字。
    pub origin: Vec<Option<NodeId>>,
    /// 描く範囲の外とのつながり。旗で描く（外から入るものは受け側のピン、外へ出るものは駆動側のピン）。
    pub ext: Vec<ExtLink>,
    /// 選んだ範囲が全体と同じか（全インスタンスと `.` を選んだ）。そのときは絞らない図と同じ図になる
    /// （空の列も残し、凡例も足さない）。
    pub whole: bool,
    /// 選んだもののうち、描く部品が 1 つも無いもの（図は残りで描く）の説明。呼び出し側が警告として見せる。
    pub warnings: Vec<String>,
    /// 全体の添字 → 絞った図での添字（`sub_index` で引く）。
    sub_of: HashMap<NodeId, usize>,
}

impl View {
    /// 全体のノードの添字から、絞った図でのノードの添字を引く。絞った図に描かれていない
    /// （選んでいない部品・つながっていないポート）ときは `None`。
    pub fn sub_index(&self, original: NodeId) -> Option<usize> {
        self.sub_of.get(&original).copied()
    }
}

/// 解決した選び方（持ち主の名前の集まり）。
#[derive(Debug, Clone)]
pub(crate) struct Resolved {
    owners: BTreeSet<String>,
    /// 選んだものごとの (書き方, 覆う持ち主)
    picks: Vec<(String, Vec<String>)>,
    whole: bool,
}

/// 選ぶ・絞るための索引。解析と同じく設計ごとに 1 回だけ作る。
///
/// 引くだけで回さないので、`HashMap` を使っても結果の並びには出ない（回す所は `BTreeMap` か整列した `Vec`）。
#[derive(Debug, Clone, Default)]
pub(crate) struct SelectIndex {
    /// 持ち主 → そのノード（ポートを除く。添字の昇順）
    owner_nodes: HashMap<String, Vec<NodeId>>,
    /// 入力ポート（添字の昇順）
    in_ports: Vec<NodeId>,
    /// 駆動元の無い出力ポート（定数や未接続。添字の昇順）
    floating_out_ports: Vec<NodeId>,
    /// レーン（機能）→ そのノード（ポートを含む。添字の昇順。レーンの無いポートは入らない）。レーンの出現順
    lane_nodes: IndexMap<String, Vec<NodeId>>,
}

impl SelectIndex {
    pub(crate) fn new(nl: &Netlist, an: &Analysis) -> Self {
        let mut idx = SelectIndex::default();
        for (i, l) in an.lane.iter().enumerate() {
            if let Some(l) = l {
                idx.lane_nodes.entry(l.clone()).or_default().push(i);
            }
        }
        let mut has_pred = vec![false; nl.nodes.len()];
        for e in &nl.edges {
            has_pred[e.dst] = true;
        }
        for (i, n) in nl.nodes.iter().enumerate() {
            match n.kind {
                NodeKind::In => idx.in_ports.push(i),
                NodeKind::Out => {
                    if !has_pred[i] {
                        idx.floating_out_ports.push(i);
                    }
                }
                _ => idx.owner_nodes.entry(n.owner.clone()).or_default().push(i),
            }
        }
        idx
    }
}

fn is_port(kind: NodeKind) -> bool {
    matches!(kind, NodeKind::In | NodeKind::Out)
}

/// 選び方を、持ち主の名前の集まりにする。知らない名前や空の選び方は `Error`。
pub(crate) fn resolve(sel: &Selection, nl: &Netlist) -> Result<Resolved, Error> {
    if sel.picks.is_empty() {
        return Err(Error::NothingSelected { names: Vec::new(), reason: NothingReason::NoNames });
    }
    let mut owners: BTreeSet<String> = BTreeSet::new();
    let mut picks: Vec<(String, Vec<String>)> = Vec::new();
    for pick in &sel.picks {
        let name = pick.name();
        let mut covered: Vec<String> = Vec::new();
        if pick.path == TOP_OWNER {
            covered.push(TOP_OWNER.to_string());
        } else {
            if !nl.instances.iter().any(|i| i.path == pick.path) {
                let mut known = vec![TOP_OWNER.to_string()];
                known.extend(nl.instances.iter().map(|i| i.path.clone()));
                return Err(Error::UnknownInstance { name, known });
            }
            let below = format!("{}.", pick.path);
            for i in &nl.instances {
                if i.path == pick.path || (pick.scope == Scope::Tree && i.path.starts_with(&below))
                {
                    covered.push(i.path.clone());
                }
            }
        }
        owners.extend(covered.iter().cloned());
        picks.push((name, covered));
    }
    let whole = owners.contains(TOP_OWNER) && nl.instances.iter().all(|i| owners.contains(&i.path));
    Ok(Resolved { owners, picks, whole })
}

/// 選んだ範囲の部品（ポートを除く。添字の昇順）。
pub(crate) fn selected_nodes(idx: &SelectIndex, r: &Resolved) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::new();
    for o in &r.owners {
        if let Some(v) = idx.owner_nodes.get(o) {
            out.extend(v.iter().copied());
        }
    }
    out.sort_unstable();
    out
}

/// 範囲の外とのつながり（旗）を集める。入るものは受け側のピンごと、出るものは駆動元のピンごとに 1 つにまとめる。
#[derive(Default)]
struct Links {
    links: Vec<ExtLink>,
    /// (絞った図の受け側のノード, 入力ピン) → `links` の添字
    in_at: HashMap<(usize, String), usize>,
    /// (駆動元（全体の添字）, 出力ピン) → `links` の添字
    out_at: HashMap<(NodeId, String), usize>,
}

impl Links {
    /// 駆動元のピンの幅（ビット数）。
    fn net_of(nl: &Netlist, names: &NetNames, e: &Edge) -> ExtNet {
        ExtNet {
            src: e.src,
            src_pin: e.spin.clone(),
            name: names.name(nl, e.src, &e.spin),
            width: pin_width(nl, e.src, &e.spin),
            hi: None,
            used: 0,
        }
    }

    /// 範囲の外のノードから、絞った図のノード（添字 `inside`）の入力ピンへ入る辺。
    fn inbound(&mut self, nl: &Netlist, names: &NetNames, e: &Edge, inside: usize) {
        let li = *self.in_at.entry((inside, e.dpin.clone())).or_insert_with(|| {
            self.links.push(ExtLink {
                input: true,
                node: inside,
                pin: e.dpin.clone(),
                nets: Vec::new(),
                peers: Vec::new(),
            });
            self.links.len() - 1
        });
        let l = &mut self.links[li];
        if !l.nets.iter().any(|n| n.src == e.src && n.src_pin == e.spin) {
            let mut net = Links::net_of(nl, names, e);
            let pin_bits = nl.nodes[e.dst]
                .ins
                .iter()
                .find(|p| p.name == e.dpin)
                .map(|p| p.bits.as_slice())
                .unwrap_or(&[]);
            let driver_bits = nl.nodes[e.src]
                .outs
                .iter()
                .find(|o| o.name == e.spin)
                .map(|o| o.bits.as_slice())
                .unwrap_or(&[]);
            (net.hi, net.used) = pin_position(pin_bits, driver_bits);
            l.nets.push(net);
        }
        let peer = Peer { node: e.src, owner: nl.nodes[e.src].owner.clone() };
        if !l.peers.contains(&peer) {
            l.peers.push(peer);
        }
    }

    /// 絞った図のノード（添字 `inside`）から、範囲の外のノードへ出る辺。
    fn outbound(&mut self, nl: &Netlist, names: &NetNames, e: &Edge, inside: usize) {
        let li = *self.out_at.entry((e.src, e.spin.clone())).or_insert_with(|| {
            self.links.push(ExtLink {
                input: false,
                node: inside,
                pin: e.spin.clone(),
                nets: vec![Links::net_of(nl, names, e)],
                peers: Vec::new(),
            });
            self.links.len() - 1
        });
        let peer = Peer { node: e.dst, owner: nl.nodes[e.dst].owner.clone() };
        let l = &mut self.links[li];
        if !l.peers.contains(&peer) {
            l.peers.push(peer);
        }
    }
}

/// 選んだ部品の値（段数・領域・深さ・⟲）を全体の解析から写した、絞った図の解析。レーンは部品の分だけ写す
/// （`ports_too` なら、ポートのレーンも写す）。
fn sub_analysis(
    an: &Analysis,
    node_ids: &[NodeId],
    nodes: &[Node],
    edges: &[Edge],
    ports_too: bool,
) -> Analysis {
    let m = nodes.len();
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); m];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); m];
    for (i, e) in edges.iter().enumerate() {
        preds[e.dst].push(i);
        succs[e.src].push(i);
    }
    let mut stage = vec![0u32; m];
    let mut looped = vec![false; m];
    let mut zone = vec![0u32; m];
    let mut depth = vec![0u32; m];
    let mut lane: Vec<Option<String>> = vec![None; m];
    for (k, &id) in node_ids.iter().enumerate() {
        stage[k] = an.stage[id];
        looped[k] = an.looped[id];
        zone[k] = an.zone[id];
        depth[k] = an.depth[id];
        if ports_too || !is_port(nodes[k].kind) {
            lane[k] = an.lane[id].clone();
        }
    }
    Analysis {
        stage,
        looped,
        zone,
        depth,
        max_stage: an.max_stage,
        out_zone: an.out_zone,
        lane,
        preds,
        succs,
        sources: vec![IndexMap::new(); m],
    }
}

/// `ids` に触れる辺だけを、全体の並びの順に集める（全部の辺をなめない）。
fn edges_touching(an: &Analysis, ids: &[NodeId]) -> Vec<usize> {
    let mut eids: Vec<usize> = Vec::new();
    for &s in ids {
        eids.extend(an.preds[s].iter().copied());
        eids.extend(an.succs[s].iter().copied());
    }
    eids.sort_unstable();
    eids.dedup();
    eids
}

/// 定数ピンの表記（本物の部品の分だけ引く）。
fn sub_consts(nl: &Netlist, node_ids: &[NodeId]) -> IndexMap<(NodeId, String), String> {
    let mut consts: IndexMap<(NodeId, String), String> = IndexMap::new();
    for (k, &id) in node_ids.iter().enumerate() {
        for pin in &nl.nodes[id].ins {
            if let Some(c) = nl.consts.get(&(id, pin.name.clone())) {
                consts.insert((k, pin.name.clone()), c.clone());
            }
        }
    }
    consts
}

fn sub_netlist(
    nl: &Netlist,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    consts: IndexMap<(NodeId, String), String>,
) -> Netlist {
    // 階層とネット名の情報は全体のネットリストにある。絞った図のほうには持たせない（コピーが設計の大きさに比例するため）
    Netlist { top: nl.top.clone(), nodes, edges, consts, instances: Vec::new(), nets: Vec::new() }
}

/// 絞った図のネットリストを作る。
pub(crate) fn narrow(
    nl: &Netlist,
    an: &Analysis,
    idx: &SelectIndex,
    r: &Resolved,
    names: &NetNames,
) -> Result<View, Error> {
    let selected = selected_nodes(idx, r);
    let top_sel = r.owners.contains(TOP_OWNER);
    let is_sel = |id: NodeId| -> bool {
        let n = &nl.nodes[id];
        !is_port(n.kind) && r.owners.contains(n.owner.as_str())
    };

    // 1) 選んだ部品の周りの辺だけを集める。全体の辺の並びのまま
    let mut eids: Vec<usize> = edges_touching(an, &selected);
    if top_sel {
        // 入力ポートから出力ポートへ直結する配線は、トップの論理として描く
        for &p in &idx.in_ports {
            for &ei in &an.succs[p] {
                if nl.nodes[nl.edges[ei].dst].kind == NodeKind::Out {
                    eids.push(ei);
                }
            }
        }
    }
    eids.sort_unstable();
    eids.dedup();

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Class {
        Sel,
        Port,
        Other,
    }
    let class = |id: NodeId| -> Class {
        if is_port(nl.nodes[id].kind) {
            Class::Port
        } else if is_sel(id) {
            Class::Sel
        } else {
            Class::Other
        }
    };
    #[derive(Clone, Copy)]
    enum Kind {
        Keep,
        Inbound,
        Outbound,
    }
    let mut node_ids: Vec<NodeId> = selected.clone();
    let mut plan: Vec<(usize, Kind)> = Vec::new();
    for &ei in &eids {
        let e = &nl.edges[ei];
        match (class(e.src), class(e.dst)) {
            (Class::Sel, Class::Sel) => plan.push((ei, Kind::Keep)),
            (Class::Port, Class::Sel) | (Class::Sel, Class::Port) => {
                node_ids.push(if class(e.src) == Class::Port { e.src } else { e.dst });
                plan.push((ei, Kind::Keep));
            }
            (Class::Port, Class::Port) => {
                if top_sel {
                    node_ids.push(e.src);
                    node_ids.push(e.dst);
                    plan.push((ei, Kind::Keep));
                }
            }
            (Class::Other, Class::Sel) => plan.push((ei, Kind::Inbound)),
            (Class::Sel, Class::Other) => plan.push((ei, Kind::Outbound)),
            // 外の部品とポートの間・外どうしは、選んだ部品に触れないので描かない
            _ => {}
        }
    }
    if top_sel {
        node_ids.extend(idx.floating_out_ports.iter().copied());
    }
    node_ids.sort_unstable();
    node_ids.dedup();
    if selected.is_empty() && node_ids.is_empty() {
        let only_top = r.picks.iter().all(|(n, _)| n == TOP_OWNER);
        return Err(Error::NothingSelected {
            names: r.picks.iter().map(|p| p.0.clone()).collect(),
            reason: if only_top { NothingReason::NoTopLogic } else { NothingReason::NoParts },
        });
    }

    // 2) 部品とポートを、全体の添字の順に写す
    let mut sub_of: HashMap<NodeId, usize> = HashMap::with_capacity(node_ids.len());
    let mut nodes: Vec<Node> = Vec::with_capacity(node_ids.len());
    let mut origin: Vec<Option<NodeId>> = Vec::with_capacity(node_ids.len());
    for (k, &id) in node_ids.iter().enumerate() {
        sub_of.insert(id, k);
        nodes.push(nl.nodes[id].clone());
        origin.push(Some(id));
    }

    // 3) 辺。範囲の外とのつながり（旗）は、入るものは受け側のピンごとに、出るものは駆動元ごとに作る
    let mut edges: Vec<Edge> = Vec::new();
    let mut links = Links::default();
    for &(ei, kind) in &plan {
        let e = &nl.edges[ei];
        match kind {
            Kind::Keep => {
                let (Some(&s), Some(&d)) = (sub_of.get(&e.src), sub_of.get(&e.dst)) else {
                    continue;
                };
                edges.push(Edge {
                    src: s,
                    spin: e.spin.clone(),
                    dst: d,
                    dpin: e.dpin.clone(),
                    dkind: e.dkind,
                    width: e.width,
                });
            }
            Kind::Inbound => {
                if let Some(&inside) = sub_of.get(&e.dst) {
                    links.inbound(nl, names, e, inside);
                }
            }
            Kind::Outbound => {
                if let Some(&inside) = sub_of.get(&e.src) {
                    links.outbound(nl, names, e, inside);
                }
            }
        }
    }
    let ext = links.links;

    // 5) 解析：段数・領域・深さ・⟲・部品のレーンは全体の値。ポートのレーンは残った配線で決め直す
    let consts = sub_consts(nl, &node_ids);
    let mut analysis = sub_analysis(an, &node_ids, &nodes, &edges, false);
    let m = nodes.len();
    {
        let Analysis { preds, succs, lane, .. } = &mut analysis;
        // 出力ポートは最初の駆動元のレーン。入力ポート直結は、この時点で入力ポートに機能が無いので top になる
        for i in 0..m {
            if nodes[i].kind == NodeKind::Out {
                let first = preds[i].iter().map(|&ei| edges[ei].src).find(|&s| lane[s].is_some());
                lane[i] =
                    Some(first.and_then(|s| lane[s].clone()).unwrap_or_else(|| "top".to_string()));
            }
        }
        // 入力ポートは、行き先のレーンの重み付き多数決（data = 2、control = 1。同数は先に票が入ったもの）
        for i in 0..m {
            if nodes[i].kind != NodeKind::In {
                continue;
            }
            let mut votes: Vec<(String, usize)> = Vec::new();
            for &ei in &succs[i] {
                let e = &edges[ei];
                if let Some(l) = &lane[e.dst] {
                    let w = if e.dkind == PinKind::Data { 2 } else { 1 };
                    match votes.iter_mut().find(|(k, _)| k == l) {
                        Some(v) => v.1 += w,
                        None => votes.push((l.clone(), w)),
                    }
                }
            }
            let mut best: Option<&(String, usize)> = None;
            for v in &votes {
                if best.is_none_or(|b| v.1 > b.1) {
                    best = Some(v);
                }
            }
            if let Some((l, _)) = best {
                lane[i] = Some(l.clone());
            }
        }
    }
    let netlist = sub_netlist(nl, nodes, edges, consts);
    // 描く部品が 1 つも無いものは、図を描いたうえで知らせる（黙って無視しない）
    let mut warnings: Vec<String> = Vec::new();
    for (name, covered) in &r.picks {
        let has_parts =
            covered.iter().any(|o| idx.owner_nodes.get(o).is_some_and(|v| !v.is_empty()));
        if !has_parts {
            warnings.push(if name == TOP_OWNER {
                format!("{name}: トップに直接書かれた論理が無いので、描く部品が無い")
            } else {
                format!(
                    "{name}: 描く部品が無い（中身が配線だけ・定数だけ、最適化で消えた、または同じ中身の別のインスタンスに Yosys がまとめた）"
                )
            });
        }
    }
    Ok(View { netlist, analysis, origin, ext, whole: r.whole, warnings, sub_of })
}

/// 設計のレーン（機能）の名前で選んで、絞った図のネットリストを作る。
///
/// 部品もポートも、そのレーンに割り当てられたものだけを描く。範囲の外とつながる配線は旗（`ExtLink`）にする：
/// 外から入る配線は受け側のピンの旗、外へ出る配線は駆動側のピンの旗（出るものは駆動元ごとに 1 つ）。
/// 旗の名前は `names`（全体の図と同じ名前）。段数・領域・深さ・⟲・レーンは全体の値。
/// `known` は選べるレーンの名前（図の既定の並びの順。知らない名前の `Error::UnknownLane` に入れる）。
pub(crate) fn narrow_lanes(
    nl: &Netlist,
    an: &Analysis,
    idx: &SelectIndex,
    lane_names: &[String],
    known: &[String],
    names: &NetNames,
) -> Result<View, Error> {
    if lane_names.is_empty() {
        return Err(Error::NothingSelected { names: Vec::new(), reason: NothingReason::NoNames });
    }
    let mut chosen: Vec<&str> = Vec::new();
    let mut node_ids: Vec<NodeId> = Vec::new();
    for l in lane_names {
        let Some(v) = idx.lane_nodes.get(l.as_str()).filter(|_| known.contains(l)) else {
            return Err(Error::UnknownLane { name: l.clone(), known: known.to_vec() });
        };
        if !chosen.contains(&l.as_str()) {
            chosen.push(l);
            node_ids.extend(v.iter().copied());
        }
    }
    let whole = chosen.len() == idx.lane_nodes.len();
    node_ids.sort_unstable();
    node_ids.dedup();

    let mut sub_of: HashMap<NodeId, usize> = HashMap::with_capacity(node_ids.len());
    let mut nodes: Vec<Node> = Vec::with_capacity(node_ids.len());
    let mut origin: Vec<Option<NodeId>> = Vec::with_capacity(node_ids.len());
    for (k, &id) in node_ids.iter().enumerate() {
        sub_of.insert(id, k);
        nodes.push(nl.nodes[id].clone());
        origin.push(Some(id));
    }
    let mut edges: Vec<Edge> = Vec::new();
    let mut links = Links::default();
    for ei in edges_touching(an, &node_ids) {
        let e = &nl.edges[ei];
        match (sub_of.get(&e.src), sub_of.get(&e.dst)) {
            (Some(&s), Some(&d)) => edges.push(Edge {
                src: s,
                spin: e.spin.clone(),
                dst: d,
                dpin: e.dpin.clone(),
                dkind: e.dkind,
                width: e.width,
            }),
            (None, Some(&d)) => links.inbound(nl, names, e, d),
            (Some(&s), None) => links.outbound(nl, names, e, s),
            (None, None) => {}
        }
    }
    let ext = links.links;
    let consts = sub_consts(nl, &node_ids);
    let analysis = sub_analysis(an, &node_ids, &nodes, &edges, true);
    Ok(View {
        netlist: sub_netlist(nl, nodes, edges, consts),
        analysis,
        origin,
        ext,
        whole,
        warnings: Vec::new(),
        sub_of,
    })
}

/// 出力ピンの幅（ビット数）。
fn pin_width(nl: &Netlist, node: NodeId, pin: &str) -> usize {
    nl.nodes[node].outs.iter().filter(|o| o.name == pin).map(|o| o.bits.len()).max().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_removes_repeats_and_keeps_the_written_order() {
        let s = Selection::new(["b", "a.", "b", "a.", "a"]);
        assert_eq!(s.names(), ["b", "a.", "a"]);
    }
}
