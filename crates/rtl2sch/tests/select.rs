//! 選んだインスタンスだけを描く機能（フェーズ 5）の試験。Yosys は使わない（fixtures の JSON から作る）。
//!
//! Python 版に同じ機能が無いので、突き合わせはできない。代わりに次を確かめる：
//! 1. 全部選ぶと、絞らない図と Scene も SVG も同じ
//! 2. 描かれる部品が、ちょうど選んだインスタンスのもの
//! 3. 境界をまたぐ配線の全部に境界の旗がある（中どうしは残り、外どうしは出ない）
//! 4. 見出しの段数が全体の段数と同じ（同じ段は同じ列、列の順は全体と同じ）
//! 5. 手で書いた期待値（RTL を読んで書いたもの。Rust の出力を写していない）
//! 6. 配置・配線の性質（水平か垂直・重ならない・ピンまで届く・レーンの帯の中）を、全部の選び方で
//! 7. 図形のスナップショット（`golden/*.only_*.scene.txt`）。これは Rust の出力から作った：
//!    作ったあとに画像にして目で確かめ（境界が旗・旗が記号に重ならない・列が詰まる・凡例が欠けない）、
//!    おかしくないことを見てから置いた。作り直すときは `RTL2SCH_BLESS=1 cargo test -p rtl2sch --test select`。

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use rtl2sch::layout::ColumnKind;
use rtl2sch::netlist::{NodeKind, TOP_OWNER};
use rtl2sch::scene::{Shape, What};
use rtl2sch::{
    Error, NothingReason, Options, Pick, Schematic, Selection, from_netlist, netlist_from_json,
};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

const CASES: [(&str, &str); 15] = [
    ("mac_pipe", "mac_pipe"),
    ("axis_proc", "axis_proc"),
    ("c1", "top"),
    ("c2", "top2"),
    ("c3", "top3"),
    ("c4", "top4"),
    ("c5", "top5"),
    ("c6", "top6"),
    ("c7", "top7"),
    // 持ち主・境界の名前・ビットの範囲・駆動元の無い出力・ループ（`tests/fixtures/cases/*.sv`）
    ("r1", "r1"),
    ("r2", "r2"),
    ("r10", "r10"),
    ("r12", "r12"),
    ("k1", "k1"),
    ("l1", "l1"),
];

fn schematic(name: &str, top: &str) -> Schematic {
    let main = read(&format!("fixtures/{name}.netlist.json"));
    let pre = read(&format!("fixtures/{name}.netlist.json.pre"));
    let nl = netlist_from_json(&main, &pre, top).expect("fixture netlist");
    // 題は固定する（絞った図の既定の題は `top / 名前` で、絞らない図と変わるため）
    from_netlist(
        nl,
        Options { top: top.to_string(), title: Some(top.to_string()), ..Options::default() },
    )
}

fn sel(names: &[&str]) -> Selection {
    Selection::new(names.iter().copied())
}

fn all_names(s: &Schematic) -> Vec<String> {
    let mut v: Vec<String> = s.instances().iter().map(|i| i.path.clone()).collect();
    v.push(TOP_OWNER.to_string());
    v
}

/// 選ぶもの（各インスタンスの「下も含む」と「自身だけ」、トップ）。
fn all_picks(s: &Schematic) -> Vec<Pick> {
    let mut v: Vec<Pick> = s
        .instances()
        .iter()
        .flat_map(|i| [Pick::tree(i.path.clone()), Pick::own(i.path.clone())])
        .collect();
    v.push(Pick::top());
    v
}

/// 選び方の組み合わせ（空を除く）。選ぶものが 10 以下なら全部、多ければ乱数（毎回同じ）で 80 通りと 1 つずつ。
fn all_selections(s: &Schematic) -> Vec<Selection> {
    let picks = all_picks(s);
    let pick_set = |mask: u64| -> Selection {
        Selection::from_picks(
            picks.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, p)| p.clone()),
        )
    };
    if picks.len() <= 10 {
        return (1u64..(1 << picks.len())).map(pick_set).collect();
    }
    let mut out: Vec<Selection> = (0..picks.len()).map(|i| pick_set(1 << i)).collect();
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..80 {
        x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let mask = (x >> 20) & ((1u64 << picks.len()) - 1);
        if mask != 0 {
            out.push(pick_set(mask));
        }
    }
    out
}

// ---------------------------------------------------------------- 1. 全部選ぶと同じ

#[test]
fn selecting_everything_gives_the_same_scene_and_svg_for_every_case() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        let all = Selection::new(all_names(&s));
        assert_eq!(s.scene(), s.scene_of(&all).unwrap(), "{n}: scene");
        assert_eq!(s.svg(), s.svg_of(&all).unwrap(), "{n}: svg");
        // トップ階層のインスタンス（親が `.`）と `.` だけでも同じ（下の入れ子は含まれる）
        let mut top_level: Vec<String> = s
            .instances()
            .iter()
            .filter(|i| i.parent == TOP_OWNER)
            .map(|i| i.path.clone())
            .collect();
        top_level.push(TOP_OWNER.to_string());
        assert_eq!(s.svg(), s.svg_of(&Selection::new(top_level)).unwrap(), "{n}: top-level + .");
        // 全インスタンスの「自身だけ」と `.` でも同じ（下の入れ子は別々に選んだことになる）
        let mut own: Vec<String> = s.instances().iter().map(|i| format!("{}.", i.path)).collect();
        own.push(TOP_OWNER.to_string());
        assert_eq!(s.svg(), s.svg_of(&Selection::new(own)).unwrap(), "{n}: own only + .");
        // 順序を変えても同じ
        let mut rev = all_names(&s);
        rev.reverse();
        assert_eq!(s.svg(), s.svg_of(&Selection::new(rev)).unwrap(), "{n}: reversed");
    }
}

#[test]
fn the_default_title_is_top_slash_the_chosen_names_and_title_overrides_it() {
    let main = read("fixtures/axis_proc.netlist.json");
    let pre = read("fixtures/axis_proc.netlist.json.pre");
    let nl = netlist_from_json(&main, &pre, "axis_proc").unwrap();
    let s = from_netlist(nl, Options { top: "axis_proc".into(), ..Options::default() });
    let sc = s.scene_of(&sel(&["u_dp", "u_fifo"])).unwrap();
    let title = sc.items.iter().find_map(|it| match (&it.what, &it.shape) {
        (What::Decoration(rtl2sch::scene::Decoration::Title), Shape::Text { text, .. }) => {
            Some(text.clone())
        }
        _ => None,
    });
    assert_eq!(title.as_deref(), Some("axis_proc / u_dp, u_fifo"));
}

#[test]
fn unknown_names_and_empty_selections_are_errors() {
    let s = schematic("axis_proc", "axis_proc");
    match s.diagram_of(&sel(&["u_dp", "u_nope"])) {
        Err(Error::UnknownInstance { name, known }) => {
            assert_eq!(name, "u_nope");
            assert!(known.contains(&"u_dp".to_string()) && known.contains(&".".to_string()));
        }
        other => panic!("{other:?}"),
    }
    let e = s.diagram_of(&sel(&["u_nope"])).unwrap_err();
    assert!(e.to_string().contains("u_nope"), "{e}");
    assert!(matches!(
        s.diagram_of(&Selection::new(Vec::<String>::new())),
        Err(Error::NothingSelected { .. })
    ));
    // 子のインスタンスの名前は、親の名前の接頭辞だけでは通らない
    let c1 = schematic("c1", "top");
    assert!(matches!(c1.diagram_of(&sel(&["u_mid.u_lea"])), Err(Error::UnknownInstance { .. })));
    // 部品が 1 つも無いインスタンスだけを選ぶと「描くものが無い」（c2 のトップ直下には論理があるので、子の無い設計の `.` は通る）
    assert!(c1.diagram_of(&sel(&["."])).is_ok());
}

// ---------------------------------------------------------------- 共通の道具

fn view_of(d: &rtl2sch::Diagram) -> &rtl2sch::View {
    d.view.as_ref().expect("narrowed diagram has a view")
}

fn selected_set(s: &Schematic, sl: &Selection) -> HashSet<usize> {
    s.selected_nodes(sl).unwrap().into_iter().collect()
}

// ---------------------------------------------------------------- 2. 描かれる部品

#[test]
fn drawn_parts_are_exactly_the_chosen_instances_parts() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for sl in all_selections(&s) {
            let Ok(d) = s.diagram_of(&sl) else { continue };
            let v = view_of(&d);
            let want: BTreeSet<usize> = selected_set(&s, &sl).into_iter().collect();
            let mut got = BTreeSet::new();
            for (k, node) in v.netlist.nodes.iter().enumerate() {
                let o =
                    v.origin[k].expect("every drawn node is a real node (the boundary is a flag)");
                if !matches!(node.kind, NodeKind::In | NodeKind::Out) {
                    got.insert(o);
                    assert!(
                        want.contains(&o),
                        "{n} {:?}: part {} of {} is not in the chosen instances",
                        sl.names(),
                        node.id,
                        node.owner
                    );
                }
            }
            assert_eq!(got, want, "{n} {:?}", sl.names());
            // Scene に出る部品（What::Node）も同じ集合。全体の添字で、持ち主が選んだ側
            let mut seen = BTreeSet::new();
            for it in &d.scene.items {
                if let What::Node(i) = &it.what
                    && !matches!(s.netlist.nodes[*i].kind, NodeKind::In | NodeKind::Out)
                {
                    seen.insert(*i);
                }
            }
            assert_eq!(seen, want, "{n} {:?}: scene nodes", sl.names());
        }
    }
}

// ---------------------------------------------------------------- 3. 境界

#[test]
fn every_edge_crossing_the_boundary_has_a_boundary_flag() {
    /// 外から入る (駆動元, 出力ピン, 受け側のノード, ピン) の数
    fn expect_in_nets(nl: &rtl2sch::Netlist, v: &rtl2sch::View, chosen: &HashSet<usize>) -> usize {
        let sub = |orig: usize| v.origin.iter().position(|o| *o == Some(orig));
        let mut set: BTreeSet<(usize, String, usize, String)> = BTreeSet::new();
        for e in &nl.edges {
            let is_port = |i: usize| matches!(nl.nodes[i].kind, NodeKind::In | NodeKind::Out);
            if chosen.contains(&e.dst) && !chosen.contains(&e.src) && !is_port(e.src) {
                set.insert((e.src, e.spin.clone(), sub(e.dst).unwrap(), e.dpin.clone()));
            }
        }
        set.len()
    }
    for (n, t) in CASES {
        let s = schematic(n, t);
        let nl = &s.netlist;
        for sl in all_selections(&s) {
            let Ok(d) = s.diagram_of(&sl) else { continue };
            let v = view_of(&d);
            let chosen = selected_set(&s, &sl);
            let top_sel = sl.names().iter().any(|x| x == TOP_OWNER);
            let sub_of = |orig: usize| v.origin.iter().position(|o| *o == Some(orig));
            let is_port = |i: usize| matches!(nl.nodes[i].kind, NodeKind::In | NodeKind::Out);
            let mut expect_edges = 0usize;
            let mut expect_in = 0usize;
            let mut out_keys: BTreeSet<(usize, String)> = BTreeSet::new();
            for e in &nl.edges {
                let (ss, ds) = (chosen.contains(&e.src), chosen.contains(&e.dst));
                if ss && ds
                    || (ss && is_port(e.dst))
                    || (ds && is_port(e.src))
                    || (top_sel && is_port(e.src) && is_port(e.dst))
                {
                    // 中どうし（とポート）：そのまま残っている
                    expect_edges += 1;
                    let (a, b) =
                        (sub_of(e.src).expect("src drawn"), sub_of(e.dst).expect("dst drawn"));
                    assert!(
                        v.netlist.edges.iter().any(|x| x.src == a
                            && x.dst == b
                            && x.spin == e.spin
                            && x.dpin == e.dpin),
                        "{n} {:?}: inside edge lost",
                        sl.names()
                    );
                } else if ds && !is_port(e.src) {
                    // 外 → 中：受け側のピンの旗（辺ごと）
                    expect_in += 1;
                    let dst = sub_of(e.dst).unwrap();
                    assert!(
                        v.ext.iter().any(|l| l.input
                            && l.nets.iter().any(|x| x.src == e.src && x.src_pin == e.spin)
                            && l.node == dst
                            && l.pin == e.dpin
                            && l.peers.iter().any(|p| p.node == e.src)),
                        "{n} {:?}: no input flag for {}",
                        sl.names(),
                        nl.nodes[e.src].id
                    );
                } else if ss && !is_port(e.dst) {
                    // 中 → 外：駆動側のピンの旗（受け手が何本でも 1 つ）
                    out_keys.insert((e.src, e.spin.clone()));
                    let src = sub_of(e.src).unwrap();
                    let ok = v.ext.iter().any(|l| {
                        !l.input
                            && l.node == src
                            && l.pin == e.spin
                            && l.peers.iter().any(|p| p.node == e.dst)
                    });
                    assert!(
                        ok,
                        "{n} {:?}: no output flag for edge from {}",
                        sl.names(),
                        nl.nodes[e.src].id
                    );
                }
            }
            // 外どうしの配線は 1 本も無い：辺の数と旗の数がちょうど期待どおり。境界のノードは作らない
            assert_eq!(v.netlist.edges.len(), expect_edges, "{n} {:?}: edge count", sl.names());
            // 外から入る旗は受け側のピンごとに 1 つ（連結の複数の駆動元は 1 つの旗）
            let in_pins: BTreeSet<(usize, String)> =
                v.ext.iter().filter(|l| l.input).map(|l| (l.node, l.pin.clone())).collect();
            assert_eq!(
                in_pins.len(),
                v.ext.iter().filter(|l| l.input).count(),
                "{n} {:?}: one input flag per pin",
                sl.names()
            );
            let in_nets: usize = v.ext.iter().filter(|l| l.input).map(|l| l.nets.len()).sum();
            assert_eq!(in_nets, expect_in_nets(nl, v, &chosen), "{n} {:?}: input nets", sl.names());
            let _ = expect_in;
            assert_eq!(
                v.ext.iter().filter(|l| !l.input).count(),
                out_keys.len(),
                "{n} {:?}: output flag count",
                sl.names()
            );
            assert!(v.origin.iter().all(|o| o.is_some()));
            // 旗は 1 つずつ図形になり、図形の種類は向きと相手を持つ。旗の名前に Yosys の内部名（`$…`・`\`）は出ない
            for (li, l) in v.ext.iter().enumerate() {
                assert!(!l.peers.is_empty());
                assert!(!l.nets.is_empty());
                for x in &l.nets {
                    assert!(
                        !x.name.starts_with('$') && !x.name.contains('\\'),
                        "{n} {:?}: {}",
                        sl.names(),
                        x.name
                    );
                    assert_eq!(
                        x.name,
                        s.net_name(x.src, &x.src_pin),
                        "{n} {:?}: boundary names are net names",
                        sl.names()
                    );
                }
                let flags: Vec<_> = d.routing.flags.iter().filter(|f| f.ext == Some(li)).collect();
                assert!(!flags.is_empty(), "{n} {:?}: link {li} has no flag", sl.names());
                let seen = d.scene.items.iter().any(|it| {
                    matches!(&it.what, What::Flag { nets, boundary: Some(b), .. }
                        if l.nets.iter().all(|x| nets.contains(&(x.src, x.src_pin.clone()))) && b.input == l.input && b.peers == l.peers)
                });
                assert!(seen, "{n} {:?}: link {li} has no flag shape", sl.names());
            }
            // 全部の辺がどちらかで描かれている（線か旗）
            let drawn: usize = d.routing.nets.iter().map(|x| x.kinds.len()).sum();
            let drawable = d.layout.edge_pins.iter().filter(|p| p.is_some()).count();
            assert_eq!(drawn, drawable, "{n} {:?}: every edge is routed", sl.names());
        }
    }
}

// ---------------------------------------------------------------- 4. 見出しと列

fn headings(d: &rtl2sch::Diagram) -> Vec<(usize, String)> {
    d.scene
        .items
        .iter()
        .filter_map(|it| match (&it.what, &it.shape) {
            (What::Column { index, .. }, Shape::Text { text, .. }) => Some((*index, text.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn headings_keep_the_global_stage_numbers_and_columns_keep_their_order() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        let full = s.diagram();
        for sl in all_selections(&s) {
            let Ok(d) = s.diagram_of(&sl) else { continue };
            let v = view_of(&d);
            let want: BTreeSet<String> = s
                .selected_nodes(&sl)
                .unwrap()
                .into_iter()
                .filter(|&i| s.netlist.nodes[i].kind.is_state())
                .map(|i| format!("FF {}段目", s.analysis.stage[i]))
                .collect();
            let got: BTreeSet<String> =
                headings(&d).into_iter().map(|h| h.1).filter(|t| t.starts_with("FF ")).collect();
            if v.whole {
                continue;
            }
            // 描く FF の段の見出しがある。FF の無い段の列は FF の列として出ない
            assert!(want.is_subset(&got), "{n} {:?}: {want:?} vs {got:?}", sl.names());
            // FF の列は、FF のある段だけ（空の列は詰める）。ほかの段の FF 列は出ない
            assert_eq!(want, got, "{n} {:?}", sl.names());
            // 空の列が無い
            for (ci, m) in d.layout.col_members.iter().enumerate() {
                assert!(!m.is_empty(), "{n} {:?}: empty column {ci}", sl.names());
            }
            // 同じ段の FF は同じ列。列の左右の順（領域の順）は全体と同じ
            let mut col_of_stage = std::collections::BTreeMap::new();
            for (k, node) in v.netlist.nodes.iter().enumerate() {
                if node.kind.is_state() {
                    let c = d.layout.col_of[k].unwrap();
                    assert_eq!(*col_of_stage.entry(v.analysis.stage[k]).or_insert(c), c);
                    assert_eq!(d.layout.cols[c].kind, ColumnKind::Ff);
                    assert_eq!(d.layout.cols[c].zone, v.analysis.stage[k]);
                }
            }
            let order: Vec<(u32, bool)> =
                d.layout.cols.iter().map(|c| (c.zone, c.kind == ColumnKind::Comb)).collect();
            let full_order: Vec<(u32, bool)> =
                full.layout.cols.iter().map(|c| (c.zone, c.kind == ColumnKind::Comb)).collect();
            // 絞った列の並びは、全体の列の並びの部分列
            let mut it = full_order.iter();
            for o in &order {
                assert!(
                    it.any(|f| f == o),
                    "{n} {:?}: column order differs from the full diagram",
                    sl.names()
                );
            }
        }
    }
}

// ---------------------------------------------------------------- 5. 手で書いた期待値

/// 入力・出力の本物のポート（`boundary` が `false`）か、選んだ範囲の外とのつながりの旗の名前（`true`）。
fn port_names(d: &rtl2sch::Diagram, input: bool, boundary: bool) -> BTreeSet<String> {
    let v = view_of(d);
    if boundary {
        return v
            .ext
            .iter()
            .filter(|l| l.input == input)
            .flat_map(|l| l.nets.iter().map(|n| n.name.clone()))
            .collect();
    }
    v.netlist
        .nodes
        .iter()
        .filter(|n| n.kind == if input { NodeKind::In } else { NodeKind::Out })
        .map(|n| n.name.clone())
        .collect()
}

fn set(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn axis_proc_only_u_dp_matches_the_hand_written_expectation() {
    let s = schematic("axis_proc", "axis_proc");
    let sl = sel(&["u_dp"]);
    // RTL（datapath）：mul_r は 2 段目、add_r 3 段、sat_r 4 段。l_r・v_r は 3 ビットのシフトレジスタで 2/3/4 段
    let rows: Vec<(u32, String)> =
        s.stage_rows_of(&sl).unwrap().into_iter().map(|r| (r.stage, r.name)).collect();
    let mut want: Vec<(u32, String)> =
        vec![(2, "u_dp.mul_r".into()), (3, "u_dp.add_r".into()), (4, "u_dp.sat_r".into())];
    for (k, st) in [2u32, 3, 4].into_iter().enumerate() {
        want.push((st, format!("u_dp.l_r[{k}]")));
        want.push((st, format!("u_dp.v_r[{k}]")));
    }
    want.sort();
    let mut got = rows.clone();
    got.sort();
    assert_eq!(got, want);
    assert_eq!(s.stage_table_of(&sl).unwrap().lines().count(), 1 + 9);

    let d = s.diagram_of(&sl).unwrap();
    let h: Vec<String> = headings(&d).into_iter().map(|x| x.1).collect();
    // 範囲の外とのつながりは旗なので、入力・出力の列は無い（本物のポートが無ければ列ごと外す）
    assert_eq!(h, ["入力", "FF 2段目", "FF 3段目", "FF 4段目"]);
    // 入力：スライスのデータ・last（FF）と valid（名前付きの配線）、en を作る FIFO の full。名前は駆動元の名前（`net_name`）。gain・offset・rst_n は本物のポート
    assert_eq!(port_names(&d, true, false), set(&["gain", "offset", "rst_n"]));
    assert_eq!(
        port_names(&d, true, true),
        set(&["u_slice.data_r", "u_slice.last_r", "u_dp.in_valid", "full"])
    );
    // 出力：FIFO へのデータ・last・valid を駆動する FF
    assert_eq!(port_names(&d, false, true), set(&["u_dp.sat_r", "u_dp.l_r[2]", "u_dp.v_r[2]"]));
    assert!(port_names(&d, false, false).is_empty());
    // 相手は選んでいないインスタンスのノード
    let v = view_of(&d);
    let b = v.ext.iter().find(|l| l.nets.iter().any(|n| n.name == "u_slice.data_r")).unwrap();
    assert_eq!(b.peers.len(), 1);
    assert_eq!(b.peers[0].owner, "u_slice");
    // 同じピンに来る図の外のネットは 1 つの旗（連結の WD に当たるものは u_fifo を選んだときに出る）
    assert!(v.ext.iter().filter(|l| l.input).all(|l| !l.nets.is_empty()));
    let b = v.ext.iter().find(|l| l.nets.iter().any(|n| n.name == "u_dp.sat_r")).unwrap();
    assert!(b.peers.iter().all(|p| p.owner == "u_fifo"));
}

#[test]
fn axis_proc_only_u_dp_and_u_fifo_keeps_the_wire_between_them() {
    let s = schematic("axis_proc", "axis_proc");
    let d = s.diagram_of(&sel(&["u_dp", "u_fifo"])).unwrap();
    let ins = port_names(&d, true, true);
    let outs = port_names(&d, false, true);
    // u_dp → u_fifo の配線は境界にならない
    // （RTL：out_data は u_fifo だけに行くので境界が消える。out_valid・out_last は u_ctrl の beat_last にも行くので、
    //  その分だけ出力の境界が残り、相手は u_fifo ではなく u_ctrl かトップ）
    assert!(!outs.contains("u_dp.sat_r"));
    assert!(outs.contains("u_dp.v_r[2]") && outs.contains("u_dp.l_r[2]"), "{outs:?}");
    let vw = view_of(&d);
    for n in ["u_dp.v_r[2]", "u_dp.l_r[2]"] {
        let b = vw.ext.iter().find(|x| x.nets.iter().any(|m| m.name == n)).unwrap();
        assert!(
            b.peers.iter().all(|p| p.owner != "u_fifo" && p.owner != "u_dp"),
            "{n}: {:?}",
            b.peers
        );
    }
    assert!(!ins.iter().any(|n| n.starts_with("u_fifo.wr_data")), "{ins:?}");
    // u_fifo.mem は FF 5 段目
    let v = view_of(&d);
    let mem = v.netlist.nodes.iter().position(|n| n.name == "u_fifo.mem").unwrap();
    assert_eq!(d.layout.cols[d.layout.col_of[mem].unwrap()].zone, 5);
    let h: Vec<String> = headings(&d).into_iter().map(|x| x.1).collect();
    assert_eq!(h, ["入力", "FF 1段目", "FF 2段目", "FF 3段目", "FF 4段目", "FF 5段目", "出力"]);
    // u_dp のデータが FIFO の書き込みデータにつながっている（辺が残っている）
    let sat = v.netlist.nodes.iter().position(|n| n.name == "u_dp.sat_r").unwrap();
    assert!(v.netlist.edges.iter().any(|e| e.src == sat && e.dst == mem && e.dpin == "WR_DATA"));
}

#[test]
fn mac_pipe_only_u_mul_and_only_top_are_the_hand_written_split() {
    let s = schematic("mac_pipe", "mac_pipe");
    let sl = sel(&["u_mul"]);
    let rows: Vec<(u32, String)> =
        s.stage_rows_of(&sl).unwrap().into_iter().map(|r| (r.stage, r.name)).collect();
    assert_eq!(rows, vec![(2, "u_mul.prod_r".to_string())]);
    let d = s.diagram_of(&sl).unwrap();
    assert_eq!(port_names(&d, true, true), set(&["a_r", "b_r"]));
    assert_eq!(port_names(&d, false, true), set(&["u_mul.prod_r"]));
    assert!(port_names(&d, true, false).is_empty() && port_names(&d, false, false).is_empty());
    // 乗算器（×）が 1 つ
    let muls = d
        .scene
        .items
        .iter()
        .filter(|it| matches!(&it.shape, Shape::Text { text, .. } if text == "×"))
        .count();
    assert_eq!(muls, 1);
    let h: Vec<String> = headings(&d).into_iter().map(|x| x.1).collect();
    assert_eq!(h, ["FF 2段目"]);

    // `.`：u_mul 以外の全部
    let top = sel(&["."]);
    let rows: Vec<String> = s.stage_rows_of(&top).unwrap().into_iter().map(|r| r.name).collect();
    assert_eq!(rows.len(), 10, "{rows:?}");
    assert!(!rows.iter().any(|n| n.starts_with("u_mul")));
    let d = s.diagram_of(&top).unwrap();
    assert_eq!(port_names(&d, true, true), set(&["u_mul.prod_r"]));
    assert_eq!(port_names(&d, false, true), set(&["a_r", "b_r"]));
    assert_eq!(s.stage_rows().len(), 11);
}

#[test]
fn a_nested_instance_is_included_with_its_parent_and_can_be_chosen_alone() {
    let s = schematic("c1", "top");
    let paths: Vec<&str> = s.instances().iter().map(|i| i.path.as_str()).collect();
    assert_eq!(paths, ["u_mid", "u_mid.u_leaf"]);
    assert_eq!(s.instances()[1].parent, "u_mid");
    assert_eq!(s.instances()[0].parent, ".");
    let mid = s.selected_nodes(&sel(&["u_mid"])).unwrap();
    let leaf = s.selected_nodes(&sel(&["u_mid.u_leaf"])).unwrap();
    assert!(!leaf.is_empty());
    assert_eq!(mid, leaf, "mid has no logic of its own, so its parts are the leaf's");
    let top = s.selected_nodes(&sel(&["."])).unwrap();
    assert!(top.iter().all(|i| !mid.contains(i)));
    assert!(s.netlist.nodes[leaf[0]].owner == "u_mid.u_leaf");
    // 親だけを選んでも子の FF が出る
    let names: Vec<String> =
        s.stage_rows_of(&sel(&["u_mid"])).unwrap().into_iter().map(|r| r.name).collect();
    assert!(names.iter().all(|n| n.starts_with("u_mid.u_leaf.")), "{names:?}");
    assert!(!names.is_empty());
}

#[test]
fn instance_list_has_the_base_module_name_of_parameterised_modules() {
    let s = schematic("axis_proc", "axis_proc");
    let got: Vec<(&str, &str)> =
        s.instances().iter().map(|i| (i.path.as_str(), i.base_module.as_str())).collect();
    assert_eq!(
        got,
        [
            ("u_ctrl", "ctrl_fsm"),
            ("u_dp", "datapath"),
            ("u_fifo", "sync_fifo"),
            ("u_slice", "axis_slice")
        ]
    );
    let dp = s.instances().iter().find(|i| i.path == "u_dp").unwrap();
    assert!(dp.module.starts_with("$paramod"), "{}", dp.module);
}

// ---------------------------------------------------------------- 持ち主の数え方

/// 名前から持ち主が決まらず、つながりで決めたノードの数（例ごと）。手で確かめた値：
/// mac_pipe の 4 つは FF（cnt・state・acc_r）の許可を作る `$auto$opt_dff…`（トップの論理）、
/// axis_proc の 4 つは `ctrl_fsm` の `pkt_cnt` の許可を作る `$auto$opt_dff…`（u_ctrl）、
/// c2 の 1 つは `st != A` から作られた定数畳み込みの `$not`（トップ）。
#[test]
fn nodes_whose_owner_does_not_come_from_the_name_are_few_and_resolved_by_their_neighbours() {
    use rtl2sch::netlist::OwnerBasis;
    let want: [(&str, usize, &str); 3] =
        [("mac_pipe", 4, "."), ("axis_proc", 4, "u_ctrl"), ("c2", 1, ".")];
    for (n, t) in CASES {
        let s = schematic(n, t);
        let by_neighbours: Vec<_> =
            s.netlist.nodes.iter().filter(|x| x.owner_basis != OwnerBasis::Name).collect();
        let (count, owner) = want.iter().find(|w| w.0 == n).map_or((0, ""), |w| (w.1, w.2));
        assert_eq!(by_neighbours.len(), count, "{n}");
        assert!(
            by_neighbours
                .iter()
                .all(|x| x.owner_basis == OwnerBasis::Neighbors && x.owner == owner),
            "{n}"
        );
    }
}

// ---------------------------------------------------------------- 選び方：下も含む／自身だけ

#[test]
fn a_selection_has_typed_picks_and_a_string_form_only_for_the_cli() {
    let a = Selection::new(["u_a", "u_a.", ".", "u_a"]);
    assert_eq!(a.picks(), [Pick::tree("u_a"), Pick::own("u_a"), Pick::top()]);
    assert_eq!(a.names(), ["u_a", "u_a.", "."]);
    // 重なりは最初のものだけ残す（`Pick::own(".")` は `.` と同じ）
    let b = Selection::from_picks([Pick::tree("x"), Pick::tree("x"), Pick::top(), Pick::own(".")]);
    assert_eq!(b.picks().len(), 2);
    assert_eq!(Selection::new(["u_dp", "u_dp"]).names(), ["u_dp"]);
    assert_eq!(Selection::new(["u_a", "u_b."]).title("top"), "top / u_a, u_b.");
    assert_eq!(Pick::parse("u_a.u_b.").name(), "u_a.u_b.");
    assert_eq!(Pick::parse("u_a.u_b"), Pick::tree("u_a.u_b"));
}

#[test]
fn own_only_takes_the_logic_written_in_that_instance_and_not_its_children() {
    // c1：u_mid は自分の論理を持たず、u_mid.u_leaf だけが部品を持つ（3 段の入れ子）
    let c1 = schematic("c1", "top");
    let tree = c1.selected_nodes(&sel(&["u_mid"])).unwrap();
    assert!(!tree.is_empty());
    assert_eq!(c1.selected_nodes(&sel(&["u_mid.u_leaf."])).unwrap(), tree);
    assert_eq!(c1.selected_nodes(&sel(&["u_mid.u_leaf"])).unwrap(), tree);
    match c1.diagram_of(&sel(&["u_mid."])) {
        Err(Error::NothingSelected { reason: NothingReason::NoParts, names }) => {
            assert_eq!(names, ["u_mid."])
        }
        other => panic!("{other:?}"),
    }
    // r1：mid（u_o1.u_m）は FF `m_r` と加算・AND を自分で持ち、葉（u_l1・u_l2）が FF を 2 つずつ（r と rv）持つ
    let r1 = schematic("r1", "r1");
    let names = |sl: &Selection| -> Vec<String> {
        let mut v: Vec<String> =
            r1.stage_rows_of(sl).unwrap().into_iter().map(|r| r.name).collect();
        v.sort();
        v
    };
    assert_eq!(names(&sel(&["u_o1.u_m."])), ["u_o1.u_m.m_r"]);
    assert_eq!(names(&sel(&["u_o1.u_m"])).len(), 5);
    assert_eq!(names(&sel(&["u_o1.u_m.u_l1."])).len(), 2);
    // 「自身だけ」と「子の全部」を足すと、下も含む選び方と同じ図になる
    let tree = r1.svg_of(&sel(&["u_o1.u_m"])).unwrap();
    let parts = r1.svg_of(&sel(&["u_o1.u_m.", "u_o1.u_m.u_l1", "u_o1.u_m.u_l2"])).unwrap();
    assert_eq!(tree, parts);
    assert_eq!(
        r1.svg_of(&sel(&["u_o1"])).unwrap(),
        r1.svg_of(&sel(&["u_o1.", "u_o1.u_m", "u_o1.u_n"])).unwrap()
    );
    // 知らない名前は、自身だけの書き方でもエラー（名前は書いたまま）
    match r1.diagram_of(&sel(&["u_nope."])) {
        Err(Error::UnknownInstance { name, .. }) => assert_eq!(name, "u_nope."),
        other => panic!("{other:?}"),
    }
}

#[test]
fn own_only_makes_the_wires_to_its_children_boundaries() {
    let r1 = schematic("r1", "r1");
    let d = r1.diagram_of(&sel(&["u_o1.u_m."])).unwrap();
    let v = view_of(&d);
    // 子（u_l2）が作る v2・y2 は入力の旗になる。名前は駆動元の名前（`net_name`）で、相手は子の u_l2
    let from_child: Vec<_> = v
        .ext
        .iter()
        .filter(|l| l.input && l.peers.iter().all(|p| p.owner == "u_o1.u_m.u_l2"))
        .collect();
    assert!(!from_child.is_empty());
    for l in &from_child {
        for n in &l.nets {
            assert_eq!(n.name, r1.net_name(n.src, &n.src_pin));
        }
    }
    // 出力の旗は、u_m の出力の駆動元の名前
    assert!(!port_names(&d, false, true).is_empty());
    // 題・段数表・状態遷移図も同じ選び方で絞る
    assert_eq!(
        r1.scene_of(&sel(&["u_o1.u_m."])).unwrap().items.iter().find_map(|it| match &it.shape {
            Shape::Text { text, .. }
                if matches!(it.what, What::Decoration(rtl2sch::scene::Decoration::Title)) =>
                Some(text.clone()),
            _ => None,
        }),
        Some("r1".to_string()) // 題は schematic() が固定している
    );
    assert_eq!(r1.stage_table_of(&sel(&["u_o1.u_m."])).unwrap().lines().count(), 2);
}

// ---------------------------------------------------------------- 境界の名前

#[test]
fn a_boundary_flag_is_named_by_its_driver_whatever_the_range() {
    // 旗の名前は、選び方に依らず駆動元の名前（`net_name`）。Yosys の内部名（`$…`）は出ない。
    // r2：FSM（u_f）の出力が u_c の中の名前の無い論理へ行く旗は、駆動元（FSM の出力）の名前
    let s = schematic("r2", "r2");
    for sl in [sel(&["u_f"]), sel(&["u_c"]), sel(&["."])] {
        let d = s.diagram_of(&sl).unwrap();
        for l in &view_of(&d).ext {
            for n in &l.nets {
                assert_eq!(n.name, s.net_name(n.src, &n.src_pin));
                assert!(!n.name.starts_with('$'), "{}", n.name);
            }
        }
    }
}

#[test]
fn a_boundary_flag_is_as_wide_as_its_driver_not_only_the_crossing_bits() {
    // r10：y = q[3] & q[0]。u_b の出力 q（8 ビット）のうち 3 と 0 だけが外へ出るが、旗は駆動元の名前と幅
    let s = schematic("r10", "r10");
    let full = rtl2sch::DrawSettings { names: rtl2sch::NameMode::Full, ..Default::default() };
    let d = s.diagram_of_with(&sel(&["u_b"]), &full).unwrap();
    let l = view_of(&d).ext.iter().find(|l| !l.input).unwrap();
    assert_eq!(l.nets[0].width, 8);
    assert!(
        d.routing
            .flags
            .iter()
            .any(|f| f.ext.is_some() && f.text == format!("{} [8]", l.nets[0].name))
    );
    let d = s.diagram_of_with(&sel(&["."]), &full).unwrap();
    let v = view_of(&d);
    let l = v.ext.iter().find(|l| l.input).unwrap();
    assert_eq!(l.nets[0].width, 8);
    assert!(
        d.routing.flags.iter().any(|f| f.text == format!("{} [8]", l.nets[0].name) && f.width == 8)
    );
}

// ---------------------------------------------------------------- 描くものが無い理由と警告

#[test]
fn nothing_to_draw_says_why_and_a_partly_empty_selection_warns() {
    let r12 = schematic("r12", "r12");
    // r12 のトップには論理が無い（インスタンスだけ）
    match r12.diagram_of(&sel(&["."])) {
        Err(Error::NothingSelected { reason: NothingReason::NoTopLogic, .. }) => {}
        other => panic!("{other:?}"),
    }
    match r12.diagram_of(&Selection::new(Vec::<String>::new())) {
        Err(Error::NothingSelected { reason: NothingReason::NoNames, .. }) => {}
        other => panic!("{other:?}"),
    }
    // 一部だけ空なら図は描いて、その名前を警告に入れる（空でないものだけなら警告は無い）
    let d = r12.diagram_of(&sel(&["u_x", "."])).unwrap();
    let w = &view_of(&d).warnings;
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].starts_with(".:"), "{w:?}");
    assert!(view_of(&r12.diagram_of(&sel(&["u_x"])).unwrap()).warnings.is_empty());
    let c1 = schematic("c1", "top");
    let d = c1.diagram_of(&sel(&["u_mid.", "u_mid.u_leaf"])).unwrap();
    assert!(view_of(&d).warnings.iter().any(|w| w.starts_with("u_mid.:")));
    // 駆動元の無い出力ポート（定数に固定）は、`.` を選んだときだけ描く。ほかには何も無いので警告は付く
    let k1 = schematic("k1", "k1");
    let d = k1.diagram_of(&sel(&["."])).unwrap();
    assert_eq!(
        view_of(&d).netlist.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(),
        ["z"],
        "a constant output port is drawn for ."
    );
    assert!(
        view_of(&k1.diagram_of(&sel(&["u_s"])).unwrap())
            .netlist
            .nodes
            .iter()
            .all(|n| n.name != "z")
    );
    // メッセージに理由が入る
    let e = r12.diagram_of(&sel(&["."])).unwrap_err().to_string();
    assert!(e.contains("トップに直接書かれた論理が無い"), "{e}");
}

// ---------------------------------------------------------------- 添字の逆引き

#[test]
fn the_view_maps_global_indices_to_view_indices_and_back() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for sl in all_selections(&s).into_iter().take(60) {
            let Ok(d) = s.diagram_of(&sl) else { continue };
            let v = view_of(&d);
            for (k, o) in v.origin.iter().enumerate() {
                if let Some(o) = o {
                    assert_eq!(v.sub_index(*o), Some(k), "{n}");
                }
            }
            let chosen = selected_set(&s, &sl);
            for i in 0..s.netlist.nodes.len() {
                let kind = s.netlist.nodes[i].kind;
                if !matches!(kind, NodeKind::In | NodeKind::Out) && !chosen.contains(&i) {
                    assert_eq!(v.sub_index(i), None, "{n}: an unchosen part has no view index");
                }
            }
        }
    }
}

// ---------------------------------------------------------------- レーン（持ち主のインスタンスのレーン）

fn lane_names(d: &rtl2sch::Diagram) -> BTreeSet<String> {
    d.layout.lanes.iter().cloned().collect()
}

#[test]
fn parts_go_to_the_lane_of_the_instance_that_owns_them() {
    let s = schematic("axis_proc", "axis_proc");
    // Yosys が作り直した論理（名前が $auto$…）も、持ち主 u_ctrl のレーンに入る（以前は u_dp）。u_ctrl だけの図は帯が 1 つ
    let lane = |frag: &str| {
        let i = s.netlist.nodes.iter().position(|n| n.id.contains(frag)).unwrap();
        s.analysis.lane[i].clone().unwrap()
    };
    assert_eq!(lane("opt_dff.cc:235:make_patterns_logic$197"), "u_ctrl");
    assert_eq!(lane("opt_dff.cc:252:make_patterns_logic$199"), "u_ctrl");
    assert_eq!(lane_names(&s.diagram_of(&sel(&["u_ctrl"])).unwrap()), set(&["u_ctrl"]));
    assert_eq!(lane_names(&s.diagram_of(&sel(&["u_dp"])).unwrap()), set(&["u_dp"]));
    // 子のレジスタがそのまま出力ポートで、名前が親側の信号名（w）になる FF も、持ち主のレーン
    let r12 = schematic("r12", "r12");
    let w = r12.netlist.nodes.iter().position(|n| n.name == "w").unwrap();
    assert_eq!(r12.analysis.lane[w].as_deref(), Some("u_x"));
    assert_eq!(lane_names(&r12.diagram_of(&sel(&["u_x"])).unwrap()), set(&["u_x"]));
    // 持ち主がトップの論理は、今までの規則（後段・前段の FF のレーン）：mac_pipe の `.` の論理に、u_mul のレーンは出ない
    let m = schematic("mac_pipe", "mac_pipe");
    assert!(!lane_names(&m.diagram_of(&sel(&["."])).unwrap()).contains("u_mul"));
}

#[test]
fn a_boundary_flag_sits_on_a_drawn_part_and_the_ports_lane_is_the_vote() {
    // axis_proc の u_dp：旗は、描いている部品（u_dp の部品）のピンについている
    let s = schematic("axis_proc", "axis_proc");
    let d = s.diagram_of(&sel(&["u_dp"])).unwrap();
    let v = view_of(&d);
    for l in &v.ext {
        assert_eq!(v.analysis.lane[l.node].as_deref(), Some("u_dp"), "{}", l.nets[0].name);
    }
    // mac_pipe の `.`：a_r・b_r は `(* func = "input" *)`、本物の入力ポート prod ではなく、旗が acc_r（`(* func = "acc" *)`）へ入る
    let m = schematic("mac_pipe", "mac_pipe");
    let d = m.diagram_of(&sel(&["."])).unwrap();
    let v = view_of(&d);
    let lane_of = |name: &str| {
        let k = v.netlist.nodes.iter().position(|n| n.name == name).unwrap();
        v.analysis.lane[k].clone().unwrap()
    };
    assert_eq!(lane_of("a_r"), "input");
    assert_eq!(lane_of("b_r"), "input");
    let prod = v.ext.iter().find(|l| l.nets.iter().any(|n| n.name == "u_mul.prod_r")).unwrap();
    assert_eq!(v.analysis.lane[prod.node].as_deref(), Some("acc"));
}

// ---------------------------------------------------------------- ループ

#[test]
fn the_loop_mark_stays_when_the_loops_partner_is_outside_and_the_feedback_goes_through_boundaries()
{
    // l1：u_a.q → u_b.q → 親の加算（a + fb）→ u_a.q が 1 つのループ。u_a だけ選んでも ⟲ が付く
    let s = schematic("l1", "l1");
    let d = s.diagram_of(&sel(&["u_a"])).unwrap();
    let v = view_of(&d);
    let ff = v.netlist.nodes.iter().position(|n| n.kind == NodeKind::Ff).unwrap();
    assert!(v.analysis.looped[ff]);
    assert!(
        d.scene
            .items
            .iter()
            .any(|it| matches!(&it.shape, Shape::Text { text, .. } if text.ends_with(" ⟲"))),
        "the loop mark is drawn"
    );
    // 帰還は、出力の境界（相手は u_b）と入力の境界（相手はトップの加算）を通る
    let outs: Vec<_> = v.ext.iter().filter(|l| !l.input).collect();
    let ins: Vec<_> = v.ext.iter().filter(|l| l.input).collect();
    assert!(outs.iter().any(|b| b.peers.iter().any(|p| p.owner == "u_b")));
    assert!(ins.iter().any(|b| b.peers.iter().any(|p| p.owner == ".")));
    // 両方選べば、帰還は境界を通らず内側の配線になる
    let d = s.diagram_of(&sel(&["u_a", "u_b", "."])).unwrap();
    assert!(view_of(&d).whole);
}

// ---------------------------------------------------------------- 6. 性質

#[test]
fn layout_properties_hold_for_every_selection_of_every_case() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for sl in all_selections(&s) {
            let Ok(d) = s.diagram_of(&sl) else { continue };
            let v = view_of(&d);
            let (lay, rt) = (&d.layout, &d.routing);
            let tag = format!("{n} {:?}", sl.names());
            // 線分は水平か垂直
            for net in &rt.nets {
                for sg in &net.segs {
                    assert!(sg.x1 == sg.x2 || sg.y1 == sg.y2, "{tag}: diagonal");
                }
            }
            // 同じ列で部品が重ならない
            for members in &lay.col_members {
                let mut boxes: Vec<(f64, f64)> =
                    members.iter().map(|&i| (rt.y[i], rt.y[i] + lay.geoms[i].h)).collect();
                boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
                for w in boxes.windows(2) {
                    assert!(w[0].1 <= w[1].0, "{tag}: overlap");
                }
            }
            // 配線が駆動元のピンから行き先のピンまでつながる
            for net in rt.nets.iter().filter(|n| !n.segs.is_empty()) {
                let sp = lay.geoms[net.src].pin(&net.spin).expect("pin");
                let start = (rt.x[net.src] + sp.dx, rt.y[net.src] + sp.dy);
                assert!(net.segs.iter().any(|sg| (sg.x1, sg.y1) == start), "{tag}: start");
                for &(ei, _) in net.kinds.iter().filter(|k| !net.flagged_edges.contains(&k.0)) {
                    let e = &v.netlist.edges[ei];
                    let (_, dp) = lay.edge_pins[ei].unwrap();
                    let p = &lay.geoms[e.dst].pins[dp];
                    let end = (rt.x[e.dst] + p.dx, rt.y[e.dst] + p.dy);
                    assert!(net.segs.iter().any(|sg| (sg.x2, sg.y2) == end), "{tag}: end");
                }
            }
            // 部品がレーンの帯の中。レーンは描く部品のあるものだけ
            let mut used = BTreeSet::new();
            for i in 0..v.netlist.nodes.len() {
                let (Some(_), Some(l)) = (lay.col_of[i], lay.lane_of[i]) else { continue };
                used.insert(l);
                let g = &lay.geoms[i];
                let top = rt.lane_y[l];
                let bottom = top
                    + rt.lane_body[l]
                    + 2.0 * rtl2sch::layout::LANE_PAD
                    + rt.lane_extra[l] as f64 * rtl2sch::layout::TRACK;
                assert!(
                    rt.y[i] - g.label_h >= top && rt.y[i] + g.h <= bottom,
                    "{tag}: out of lane"
                );
            }
            assert_eq!(used.len(), lay.lanes.len(), "{tag}: a lane without parts");
        }
    }
}

#[test]
fn the_same_selection_gives_the_same_bytes_every_time() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for sl in all_selections(&s).into_iter().take(40) {
            let (Ok(a), Ok(b)) = (s.svg_of(&sl), s.svg_of(&sl)) else { continue };
            assert_eq!(a, b, "{n}");
        }
    }
}

#[test]
fn a_narrowed_svg_has_flags_with_the_net_key_and_the_boundary_attributes() {
    let s = schematic("axis_proc", "axis_proc");
    let svg = s.svg_of(&sel(&["u_dp"])).unwrap();
    assert!(!svg.contains("stroke-dasharray"), "境界のポートは無い（旗だけ）");
    assert!(svg.contains("data-flag=\"1\""));
    assert!(
        svg.contains("data-boundary=\"in\" data-peers=\"") && svg.contains("data-boundary=\"out\"")
    );
    assert!(svg.contains("@u_slice"));
    assert!(svg.contains("▭ ネットラベル") && !svg.contains("破線の五角形"));
    // 境界の旗は配線と同じ data-net を持つ（同じネットの線と旗を一緒に光らせる鍵）
    let in_flag = svg
        .lines()
        .find(|l| l.contains("data-boundary=\"in\"") && l.contains("<path"))
        .expect("an input flag");
    assert!(in_flag.contains("data-net=\""), "{in_flag}");
    // 絞らない図には、境界の印が無い
    let full = s.svg();
    assert!(!full.contains("data-boundary") && !full.contains("stroke-dasharray"));
}

// ---------------------------------------------------------------- 7. スナップショット

fn scene_text(sc: &rtl2sch::Scene) -> String {
    let mut o = format!("size {:.1} {:.1}\n", sc.width, sc.height);
    for it in &sc.items {
        o.push_str(&format!("{:?} | {:?}\n", it.what, it.shape));
    }
    o
}

fn check_golden(name: &str, text: &str) {
    let path = dir().join("golden").join(name);
    if std::env::var_os("RTL2SCH_BLESS").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{name}: {e}"))
        .replace("\r\n", "\n");
    assert!(want == text, "{name} differs (RTL2SCH_BLESS=1 で作り直せる)");
}

#[test]
fn scene_snapshots_of_three_selections() {
    let a = schematic("axis_proc", "axis_proc");
    check_golden(
        "axis_proc.only_u_dp.scene.txt",
        &scene_text(&a.scene_of(&sel(&["u_dp"])).unwrap()),
    );
    check_golden(
        "axis_proc.only_u_dp+u_fifo.scene.txt",
        &scene_text(&a.scene_of(&sel(&["u_dp", "u_fifo"])).unwrap()),
    );
    let m = schematic("mac_pipe", "mac_pipe");
    check_golden(
        "mac_pipe.only_u_mul.scene.txt",
        &scene_text(&m.scene_of(&sel(&["u_mul"])).unwrap()),
    );
}

#[test]
fn a_bare_figure_has_no_title_or_legend_and_is_not_widened_for_the_legend() {
    let mut s = schematic("mac_pipe", "mac_pipe");
    let picks = sel(&["u_mul"]);
    let plain = s.diagram_of(&picks).unwrap();
    s.options.bare = true;
    let bare = s.diagram_of(&picks).unwrap();
    let decorations = |d: &rtl2sch::Diagram| {
        d.scene.items.iter().filter(|i| matches!(i.what, What::Decoration(_))).count()
    };
    assert!(decorations(&plain) > 0, "既定は題と凡例を描く");
    assert_eq!(decorations(&bare), 0);
    // 凡例のために広げていた幅が、広げられない。中身の幅のままになる（凡例より狭い図が、図の幅になる）
    assert!(bare.scene.width <= plain.scene.width);
    assert_eq!(bare.scene.width, bare.routing.width, "題と凡例を描かない図は、配線の幅のまま");
    // 描いたものは同じ（題と凡例以外の図形は、数も並びも変わらない）
    let strip = |d: &rtl2sch::Diagram| {
        d.scene.items.iter().filter(|i| !matches!(i.what, What::Decoration(_))).count()
    };
    assert_eq!(strip(&plain), strip(&bare));
}
