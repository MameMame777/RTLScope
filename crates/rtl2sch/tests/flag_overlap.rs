//! 旗（ネットラベル）が、ほかの図形に重ならないことを、全部の入力・全部の図・全部の設定で数える試験。Yosys は使わない。
//!
//! 数えるのは次の 4 つ（どれも 0 件でなければならない）：
//! - (a) 旗と旗が重ならない（同じ位置の二重も）
//! - (b) 旗が記号（部品の枠）に重ならない。ピンから旗までの線（折れた線も）が、ほかの部品の枠を通らない
//! - (c) 旗の中を、ほかのネットの線が通らない
//! - (d) 旗が、図の外・レーンの帯の外にはみ出さない
//!
//! 入力は fixtures の全部（c1〜c7・axis_proc・mac_pipe・k1・l1・r*・wrap）。図は、全体・全レーン・全インスタンス（1 つずつと、隣り合う 2 つ）・トップの論理。
//! 設定は labels = auto・all、名前は短く・全部。さらに **名前が長い入力**も試す：fixtures の名前は短いので、そのままでは、
//! 下向きのピンの旗が列の幅に入っていないなど、名前が長いときだけ出る重なりが見つからない（レビューで見つかった）。
//! ポートの名前も長くする（ポートの記号の幅が名前に合うことと、広がった記号が旗・ほかの部品に重ならないことを見る）。
//! 長い入力は、netlist（と `.pre`）のインスタンス名・FF などの名前を試験の中で長い名前に付け替えて作る。

use std::path::{Path, PathBuf};

use rtl2sch::layout::{LANE_PAD, TRACK};
use rtl2sch::netlist::NodeKind;
use rtl2sch::route::{Flag, Seg};
use rtl2sch::{
    DrawSettings, LabelMode, NameMode, Netlist, Options, Schematic, Selection, from_netlist,
    netlist_from_json,
};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

/// (fixtures の名前, top)
const CASES: [(&str, &str); 22] = [
    ("mac_pipe", "mac_pipe"),
    ("axis_proc", "axis_proc"),
    ("c1", "top"),
    ("c2", "top2"),
    ("c3", "top3"),
    ("c4", "top4"),
    ("c5", "top5"),
    ("c6", "top6"),
    ("c7", "top7"),
    ("k1", "k1"),
    ("l1", "l1"),
    ("r1", "r1"),
    ("r2", "r2"),
    ("r10", "r10"),
    ("r12", "r12"),
    ("wrap/w1", "w1"),
    ("wrap/w2", "w2"),
    ("wrap/w3", "w3"),
    ("wrap/w4", "w4"),
    ("wrap/w5", "w5"),
    ("wrap/w6", "w6"),
    ("wrap/flat", "flat"),
];

const LONG_INSTANCE: &str = "_with_a_rather_long_instance_name_for_this_test";
const LONG_SUFFIX: &str = "_and_a_very_long_signal_name_to_make_the_flags_wide";

/// 名前が長い入力にする：インスタンス名（階層名の部品）と、FF・FSM・メモリ・入出力ポート・名前付きの配線の名前を長くする。
fn longify(main: &str, pre: &str, top: &str) -> (Netlist, String, String) {
    let nl = netlist_from_json(main, pre, top).expect("fixture netlist");
    let mut main = main.to_string();
    let mut pre = pre.to_string();
    let mut bases: Vec<String> = nl
        .instances
        .iter()
        .flat_map(|i| i.path.split('.').map(str::to_string).collect::<Vec<_>>())
        .collect();
    bases.sort();
    bases.dedup();
    // 長い名前から付け替える（`u_a` が `u_a2` の頭に当たっても、`u_a.` と `"u_a"` の形だけを直す）
    for b in &bases {
        for text in [&mut main, &mut pre] {
            *text = text
                .replace(&format!("{b}."), &format!("{b}{LONG_INSTANCE}."))
                .replace(&format!("\"{b}\""), &format!("\"{b}{LONG_INSTANCE}\""));
        }
    }
    let mut nl = netlist_from_json(&main, &pre, top).expect("long netlist");
    for n in &mut nl.nodes {
        if matches!(
            n.kind,
            NodeKind::Ff | NodeKind::Fsm | NodeKind::Mem | NodeKind::In | NodeKind::Out
        ) {
            n.name.push_str(LONG_SUFFIX);
        }
        if let Some(net) = n.net.as_mut() {
            net.push_str(LONG_SUFFIX);
        }
        for o in &mut n.outs {
            if let Some(l) = o.label.as_mut() {
                l.push_str(LONG_SUFFIX);
            }
        }
    }
    for net in &mut nl.nets {
        net.name.push_str(LONG_SUFFIX);
    }
    (nl, main, pre)
}

fn schematic(name: &str, top: &str, long: bool) -> Schematic {
    let main = read(&format!("fixtures/{name}.netlist.json"));
    let pre = read(&format!("fixtures/{name}.netlist.json.pre"));
    let nl = if long {
        longify(&main, &pre, top).0
    } else {
        netlist_from_json(&main, &pre, top).expect("fixture netlist")
    };
    from_netlist(
        nl,
        Options { top: top.to_string(), title: Some(top.to_string()), ..Options::default() },
    )
}

type Rect = (f64, f64, f64, f64);

fn flag_box(f: &Flag) -> Rect {
    (f.x, f.y - 7.0, f.x + f.w, f.y + 7.0)
}

const EPS: f64 = 0.01;

fn overlap(a: Rect, b: Rect) -> bool {
    a.0 < b.2 - EPS && b.0 < a.2 - EPS && a.1 < b.3 - EPS && b.1 < a.3 - EPS
}

/// 水平か垂直の線分が、矩形の内側を通るか（縁に触れるだけは通らない）。
fn passes_through(b: Rect, s: &Seg) -> bool {
    let (x1, x2) = (s.x1.min(s.x2), s.x1.max(s.x2));
    let (y1, y2) = (s.y1.min(s.y2), s.y1.max(s.y2));
    if (y1 - y2).abs() < EPS {
        y1 > b.1 + EPS && y1 < b.3 - EPS && x2 > b.0 + EPS && x1 < b.2 - EPS
    } else {
        x1 > b.0 + EPS && x1 < b.2 - EPS && y2 > b.1 + EPS && y1 < b.3 - EPS
    }
}

/// 1 つの図の違反を集める。
fn violations(tag: &str, d: &rtl2sch::Diagram) -> Vec<String> {
    let (lay, rt) = (&d.layout, &d.routing);
    let mut out = Vec::new();
    let boxes: Vec<Rect> = rt.flags.iter().map(flag_box).collect();
    // (a) 旗と旗
    for i in 0..boxes.len() {
        for j in i + 1..boxes.len() {
            if overlap(boxes[i], boxes[j]) {
                out.push(format!(
                    "{tag}: flags overlap {:?} / {:?}",
                    rt.flags[i].text, rt.flags[j].text
                ));
            }
        }
    }
    let nodes: Vec<(usize, Rect)> = (0..lay.geoms.len())
        .filter(|&i| lay.col_of[i].is_some())
        .map(|i| (i, (rt.x[i], rt.y[i], rt.x[i] + lay.geoms[i].w, rt.y[i] + lay.geoms[i].h)))
        .collect();
    let lane_band = |l: usize| {
        let top = rt.lane_y[l];
        (top, top + rt.lane_body[l] + 2.0 * LANE_PAD + rt.lane_extra[l] as f64 * TRACK)
    };
    for (f, &b) in rt.flags.iter().zip(&boxes) {
        // (b) 旗と記号、旗のピンからの線とほかの部品
        for &(i, nb) in &nodes {
            if overlap(b, nb) {
                out.push(format!("{tag}: flag {:?} overlaps node {i}", f.text));
            }
        }
        // (c) 旗の中をほかのネットの線が通らない
        for n in &rt.nets {
            if f.nets.iter().any(|(s, p)| *s == n.src && *p == n.spin) {
                continue;
            }
            for s in &n.segs {
                if passes_through(b, s) {
                    out.push(format!(
                        "{tag}: a wire of net {}:{} crosses flag {:?}",
                        n.src, n.spin, f.text
                    ));
                }
            }
        }
        // (d) 図の外・レーンの帯の外
        if b.0 < 8.0 || b.2 > rt.width - 8.0 || b.1 < 0.0 || b.3 > rt.height {
            out.push(format!(
                "{tag}: flag {:?} {b:?} is outside the figure {}x{}",
                f.text, rt.width, rt.height
            ));
        }
        let cy = (b.1 + b.3) / 2.0;
        if let Some(l) =
            (0..lay.lanes.len()).find(|&l| (lane_band(l).0..=lane_band(l).1).contains(&cy))
        {
            let (top, bot) = lane_band(l);
            if b.1 < top - EPS || b.3 > bot + EPS {
                out.push(format!(
                    "{tag}: flag {:?} leaves the band of lane {}",
                    f.text, lay.lanes[l]
                ));
            }
        } else {
            out.push(format!("{tag}: flag {:?} is in no lane", f.text));
        }
    }
    out
}

/// ピンから旗までの線が、ほかの部品の枠を通らない（旗を置く部品自身は、線の始点が枠に触れるだけ）。
fn stub_violations(tag: &str, d: &rtl2sch::Diagram) -> Vec<String> {
    let (lay, rt) = (&d.layout, &d.routing);
    let mut out = Vec::new();
    for f in &rt.flags {
        for s in &f.stub {
            for i in (0..lay.geoms.len()).filter(|&i| lay.col_of[i].is_some()) {
                let nb = (rt.x[i], rt.y[i], rt.x[i] + lay.geoms[i].w, rt.y[i] + lay.geoms[i].h);
                if passes_through(nb, s) {
                    out.push(format!(
                        "{tag}: the stub of flag {:?} passes through node {i}",
                        f.text
                    ));
                }
            }
        }
    }
    out
}

fn draw(labels: LabelMode, names: NameMode) -> DrawSettings {
    DrawSettings { labels, names, ..Default::default() }
}

/// 全体・全レーン・全インスタンス・トップの論理の図を作って、違反を集める。
fn check_all_views(n: &str, s: &Schematic, dr: &DrawSettings, tag: &str, bad: &mut Vec<String>) {
    let mut views: Vec<(String, rtl2sch::Diagram)> =
        vec![(format!("{n} {tag} whole"), s.diagram_with(dr))];
    for l in s.lanes() {
        views.push((
            format!("{n} {tag} lane {l}"),
            s.diagram_of_lanes(std::slice::from_ref(&l), dr).unwrap(),
        ));
    }
    let inst: Vec<String> = s.instances().iter().map(|i| i.path.clone()).collect();
    let mut sels: Vec<Vec<String>> = vec![vec![".".to_string()]];
    sels.extend(inst.iter().map(|i| vec![i.clone()]));
    sels.extend(inst.windows(2).map(|w| w.to_vec()));
    for sel in sels {
        if let Ok(d) = s.diagram_of_with(&Selection::new(sel.clone()), dr) {
            views.push((format!("{n} {tag} sel {sel:?}"), d));
        }
    }
    for (name, d) in &views {
        bad.extend(violations(name, d));
        bad.extend(stub_violations(name, d));
    }
}

fn run(long: bool) {
    let mut bad: Vec<String> = Vec::new();
    for (n, t) in CASES {
        let s = schematic(n, t, long);
        for labels in [LabelMode::Auto, LabelMode::All] {
            for names in [NameMode::Short, NameMode::Full] {
                check_all_views(
                    n,
                    &s,
                    &draw(labels, names),
                    &format!("{labels:?}/{names:?}"),
                    &mut bad,
                );
            }
        }
    }
    bad.dedup();
    assert!(
        bad.is_empty(),
        "{} violations, e.g.\n{}",
        bad.len(),
        bad.iter().take(12).cloned().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn flags_do_not_overlap_anything_in_any_view_with_the_fixtures_names() {
    run(false);
}

#[test]
fn flags_do_not_overlap_anything_in_any_view_with_long_names() {
    run(true);
}

/// 長い名前の入力が、本当に長い旗を作っていること（この試験が、名前が長いときの重なりを見ていることの確かめ）。
#[test]
fn the_long_names_input_has_wider_flags_and_bottom_pin_flags() {
    let all = draw(LabelMode::All, NameMode::Full);
    let mut widest = (0.0f64, 0.0f64);
    let mut bottom = 0;
    for (n, t) in CASES {
        let short = schematic(n, t, false).diagram_with(&all);
        let long = schematic(n, t, true).diagram_with(&all);
        widest.0 = widest.0.max(short.routing.flags.iter().map(|f| f.w).fold(0.0, f64::max));
        widest.1 = widest.1.max(long.routing.flags.iter().map(|f| f.w).fold(0.0, f64::max));
        bottom += long.routing.flags.iter().filter(|f| f.bottom).count();
    }
    assert!(widest.1 > widest.0 + 100.0, "{widest:?}");
    assert!(
        bottom > 0,
        "下向きのピンの旗が 1 つも無い入力では、下向きのピンの旗の幅を確かめられない"
    );
}

/// ポートの記号の幅が名前に合っていること：名前が短いときは下限（86）のまま、長いときは文字（半角 7px・全角 11px の見積もり）が
/// 五角形の平らな部分（左右 10px の斜めを除いた幅）に収まる。
#[test]
fn the_port_symbol_is_wide_enough_for_its_name() {
    use rtl2sch::layout::{PORT_WIDTH, Symbol, port_width};
    let (mut short_ports, mut widened) = (0, 0);
    for (n, t) in CASES {
        for long in [false, true] {
            let s = schematic(n, t, long);
            let lay = s.layout();
            for (i, node) in s.netlist.nodes.iter().enumerate() {
                if !matches!(node.kind, NodeKind::In | NodeKind::Out) || lay.col_of[i].is_none() {
                    continue;
                }
                let g = &lay.geoms[i];
                assert_eq!(g.symbol, Symbol::Port);
                let text: f64 =
                    node.name.chars().map(|c| if (c as u32) < 0x250 { 7.0 } else { 11.0 }).sum();
                assert!(
                    g.w >= text + 20.0,
                    "{n} (long={long}) {}: w={} text={text}",
                    node.name,
                    g.w
                );
                assert_eq!(g.w, port_width(&node.name));
                if g.w == PORT_WIDTH {
                    short_ports += 1;
                } else {
                    widened += 1;
                    assert!(long || node.name.chars().count() > 8, "{n} {}", node.name);
                }
            }
        }
    }
    assert!(short_ports > 0, "名前が短いポートは下限の幅のまま");
    assert!(widened > 0, "名前が長いポートで幅が広がる");
    assert_eq!(port_width("m_axi_hp0_rdata"), 15.0 * 7.0 + 28.0);
    assert_eq!(port_width("clk"), PORT_WIDTH);
}
