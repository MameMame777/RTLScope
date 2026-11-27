//! 配置・配線・Scene・SVG の試験。Yosys は使わない。
//!
//! - 突き合わせ：`golden/*.layout.txt` は移植元の Python 版から `golden/make_layout_golden.py` で作った
//!   （Rust 版の出力を写したものではない）。ノードごとの列・レーン・座標・寸法・ピンの位置、列の x と幅、
//!   レーンの y と高さ、ネットごとの線分と分岐点、全体の幅と高さを比べる。
//!   FSM の幅はピン名（式・出力の名前）の文字数で決まるが、Python 側を直さずにそのまま比べる。
//!   メモリの枠の幅は、Python 版が 96 固定なのに対し Rust 版は題の長さに合わせる。Python 側の
//!   `layout_pins` を同じ式で包んでから期待値を作ってあるので、メモリを含む例（axis_proc・c1）だけ、メモリの列から
//!   右の x が Python 版そのままの値とは変わっている。メモリを含まない例は Python 版のままの値。
//! - 性質：どの入力でも成り立つこと（線分は水平か垂直・同じ段の FF は同じ x・同じ列で重ならない・
//!   配線は駆動元のピンから行き先のピンまで・列見出し・部品はレーンの帯の中）。
//! - Scene と SVG：エスケープ・丸め・XML として読めること。
//! - レーン：Rust 版は仕様書 §5.5（Python 版）と違い、ノードの持ち主のレーンに置く（依頼者が 2026-11-22 に決めた）ので、axis_proc の期待値は
//!   Python 側の `assign_lanes` の代わりに、同じ規則を独立に書いた `golden/owner_lanes.py` で作った（ほかの例は Python 版のまま）。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

mod common;

use common::check_xml;
use rtl2sch::layout::ColumnKind;
use rtl2sch::netlist::NodeKind;
use rtl2sch::scene::{Anchor, Shape, What};
use rtl2sch::{Options, Schematic, from_netlist, netlist_from_json};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

/// (名前, top)。c1〜c4 は fixtures に置いた小さな RTL。
const CASES: [(&str, &str); 9] = [
    ("mac_pipe", "mac_pipe"),
    ("axis_proc", "axis_proc"),
    ("c1", "top"),
    ("c2", "top2"),
    ("c3", "top3"),
    ("c4", "top4"),
    ("c5", "top5"),
    ("c6", "top6"),
    ("c7", "top7"),
];

fn schematic(name: &str, top: &str, order: &[&str]) -> Schematic {
    let main = read(&format!("fixtures/{name}.netlist.json"));
    let pre = read(&format!("fixtures/{name}.netlist.json.pre"));
    let nl = netlist_from_json(&main, &pre, top).expect("fixture netlist");
    from_netlist(
        nl,
        Options {
            top: top.to_string(),
            order: order.iter().map(|s| s.to_string()).collect(),
            // 配線の期待値は旗なし（labels = none）の Python 版。旗は scene.rs の期待値で比べる
            draw: rtl2sch::DrawSettings { labels: rtl2sch::LabelMode::None, ..Default::default() },
            ..Options::default()
        },
    )
}

/// 小数 4 桁に丸めて、末尾の 0 を落とす（Python 側の `f` と同じ）。
fn f(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".to_string() } else { s.to_string() }
}

fn kind_name(k: ColumnKind) -> &'static str {
    match k {
        ColumnKind::In => "in",
        ColumnKind::Comb => "comb",
        ColumnKind::Ff => "ff",
        ColumnKind::Out => "out",
    }
}

fn symbol_name(s: rtl2sch::layout::Symbol) -> &'static str {
    use rtl2sch::layout::Symbol::*;
    match s {
        Fsm => "fsm",
        Mem => "mem",
        Ff => "ff",
        Mux => "mux",
        Arith => "arith",
        And => "and",
        Or => "or",
        Xor => "xor",
        Not => "not",
        Cmp => "cmp",
        Port => "port",
        Box => "box",
    }
}

/// Python 側の `make_layout_golden.py` と同じ形のテキストにする。
fn layout_text(s: &Schematic) -> String {
    let d = s.diagram();
    let nl = &s.netlist;
    let (lay, rt) = (&d.layout, &d.routing);
    let mut o = String::new();
    let _ = writeln!(o, "size\t{}\t{}", f(rt.width), f(rt.height));
    let _ = writeln!(
        o,
        "stages\t{}\t{}\t{}",
        s.analysis.max_stage,
        s.analysis.out_zone,
        lay.cols.len()
    );
    for (i, c) in lay.cols.iter().enumerate() {
        let _ = writeln!(
            o,
            "col\t{i}\t{}\t{}\t{}\t{}\t{}",
            c.zone,
            kind_name(c.kind),
            c.sub,
            f(rt.xcol[i]),
            f(rt.colw[i])
        );
    }
    for (i, l) in lay.lanes.iter().enumerate() {
        let _ = writeln!(
            o,
            "lane\t{i}\t{l}\t{}\t{}\t{}",
            f(rt.lane_y[i]),
            f(rt.lane_body[i]),
            rt.lane_extra[i]
        );
    }
    for (id, n) in nl.nodes.iter().enumerate() {
        let (Some(c), Some(l)) = (lay.col_of[id], lay.lane_of[id]) else {
            continue;
        };
        let g = &lay.geoms[id];
        let _ = writeln!(
            o,
            "node\t{}\t{c}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            n.id,
            lay.lanes[l],
            symbol_name(g.symbol),
            f(rt.x[id]),
            f(rt.y[id]),
            f(g.w),
            f(g.h),
            f(g.label_h)
        );
        for p in &g.pins {
            let _ = writeln!(
                o,
                "pin\t{}\t{}\t{}\t{}\t{}",
                n.id,
                p.name,
                f(p.dx),
                f(p.dy),
                if p.input.is_some() { "in" } else { "out" }
            );
        }
    }
    let mut nets: Vec<_> = rt.nets.iter().collect();
    nets.sort_by(|a, b| {
        nl.nodes[a.src]
            .id
            .cmp(&nl.nodes[b.src].id)
            .then_with(|| a.spin.cmp(&b.spin))
    });
    for net in nets {
        let _ = writeln!(o, "net\t{}\t{}\t{}", nl.nodes[net.src].id, net.spin, net.width);
        for sg in &net.segs {
            let _ = writeln!(o, "seg\t{}\t{}\t{}\t{}", f(sg.x1), f(sg.y1), f(sg.x2), f(sg.y2));
        }
        for (x, y) in &net.junctions {
            let _ = writeln!(o, "junction\t{}\t{}", f(*x), f(*y));
        }
    }
    o
}

/// 最初の食い違いの行だけを見せる（全体を出すと読めない）。
fn first_diff(a: &str, b: &str) -> String {
    let (la, lb): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    for i in 0..la.len().max(lb.len()) {
        if la.get(i) != lb.get(i) {
            return format!(
                "line {}: rust={:?} python={:?} (rust {} lines, python {} lines)",
                i + 1,
                la.get(i),
                lb.get(i),
                la.len(),
                lb.len()
            );
        }
    }
    "same".to_string()
}

fn check_layout(name: &str, top: &str) {
    let s = schematic(name, top, &[]);
    let got = layout_text(&s);
    let want = read(&format!("golden/{name}.layout.txt"));
    assert!(got == want, "{name}: {}", first_diff(&got, &want));
}

#[test]
fn mac_pipe_layout_and_routes_match_the_python_values() {
    check_layout("mac_pipe", "mac_pipe");
}

#[test]
fn axis_proc_layout_and_routes_match_the_python_values() {
    check_layout("axis_proc", "axis_proc");
}

// ---- メモリの枠の幅 ----

fn mem_title_of(depth: u64, width: u64, sync_read: bool) -> String {
    rtl2sch::layout::mem_title(Some(&rtl2sch::netlist::MemInfo {
        depth,
        width,
        sync_read,
    }))
}

#[test]
fn the_memory_frame_is_wide_enough_for_its_title() {
    use rtl2sch::layout::{MEM_MIN_WIDTH, TITLE_SIDE_MARGIN, mem_frame_width, title_text_width};
    let cases = [
        (16, 17, false, 128.0),
        (1024, 32, true, 130.0),
        (65536, 128, false, 152.0),
    ];
    for (depth, width, sync, want) in cases {
        let title = mem_title_of(depth, width, sync);
        let frame = mem_frame_width(&title);
        assert!(
            title_text_width(&title) + 2.0 * TITLE_SIDE_MARGIN <= frame,
            "{title}: 題 {} + 余白が枠 {frame} に収まらない",
            title_text_width(&title)
        );
        assert!(frame >= MEM_MIN_WIDTH);
        assert_eq!(frame, want, "{title}");
    }
    // 短い題は今までの 96 のまま
    assert_eq!(mem_frame_width("RAM"), 96.0);
}

#[test]
fn the_memory_node_uses_the_frame_width_and_its_read_pin_sits_on_the_right_edge() {
    let s = schematic("axis_proc", "axis_proc", &[]);
    let layout = s.layout();
    let mut seen = 0;
    for (i, n) in s.netlist.nodes.iter().enumerate() {
        if n.mem.is_none() {
            continue;
        }
        seen += 1;
        let g = &layout.geoms[i];
        assert_eq!(
            g.w,
            rtl2sch::layout::mem_frame_width(&rtl2sch::layout::mem_title(n.mem.as_ref()))
        );
        for p in g.pins.iter().filter(|p| p.input.is_none()) {
            assert_eq!(p.dx, g.w, "出力ピン {} は枠の右端", p.name);
        }
    }
    assert!(seen >= 1, "axis_proc にメモリがある");
}

#[test]
fn case_c1_layout_and_routes_match_the_python_values() {
    check_layout("c1", "top");
}

#[test]
fn case_c2_layout_and_routes_match_the_python_values() {
    check_layout("c2", "top2");
}

#[test]
fn case_c5_layout_and_routes_match_the_python_values() {
    check_layout("c5", "top5");
}

#[test]
fn case_c6_layout_and_routes_match_the_python_values() {
    check_layout("c6", "top6");
}

#[test]
fn case_c7_layout_and_routes_match_the_python_values() {
    check_layout("c7", "top7");
}

#[test]
fn case_c4_layout_and_routes_match_the_python_values() {
    check_layout("c4", "top4");
}

/// c3 は一致しなくてよい：Python 版はラッチ（`$dlatch`）を FF として列に置くが、Rust 版は FF ではない
/// （依頼者の決定）ので「その他」の矩形になる。`golden/c3.layout.txt` は Python 版の出力のまま。
/// ここでは、ラッチを除いた部分（ラッチ以外のノードの寸法とピン）が一致することだけ確かめる。
#[test]
fn case_c3_differs_from_python_only_around_the_latch() {
    let s = schematic("c3", "top3", &[]);
    let got = layout_text(&s);
    let want = read("golden/c3.layout.txt");
    // ラッチ以外のノードの寸法・ピンの行（列・レーン・座標・記号は、ラッチが FF の列に居るか居ないかで変わるので比べない）
    let shape_lines = |t: &str| -> Vec<String> {
        let mut out = Vec::new();
        let mut keep = false;
        for l in t.lines() {
            let c: Vec<&str> = l.split('\t').collect();
            match c[0] {
                "node" => {
                    keep = !c[1].contains("dlatch");
                    if keep {
                        out.push(format!("node {} w={} h={} label_h={}", c[1], c[7], c[8], c[9]));
                    }
                }
                "pin" if keep => out.push(l.to_string()),
                _ => {}
            }
        }
        out
    };
    assert_eq!(shape_lines(&got), shape_lines(&want), "c3 differs outside the latch");
    // ラッチは Rust では「その他」の矩形
    assert!(got.contains("dlatch") && got.lines().any(|l| l.starts_with("node\t") && l.contains("\tbox\t") && l.contains("dlatch")),
        "the latch should be a box");
}

// ---- --order ----

#[test]
fn the_order_option_puts_the_named_lanes_first_and_keeps_the_rest_in_default_order() {
    let default = schematic("axis_proc", "axis_proc", &[]).layout().lanes;
    assert!(default.len() >= 3, "{default:?}");
    // 既定の最後のレーンを先頭に出す
    let last = default.last().cloned().unwrap_or_default();
    let s = schematic("axis_proc", "axis_proc", &[last.as_str()]);
    let lanes = s.layout().lanes;
    assert_eq!(lanes[0], last);
    let mut rest: Vec<String> = default.iter().filter(|l| **l != last).cloned().collect();
    rest.insert(0, last.clone());
    assert_eq!(lanes, rest);
    // 無いレーン名と重複は無視する
    let s = schematic("axis_proc", "axis_proc", &["nope", last.as_str(), last.as_str()]);
    assert_eq!(s.layout().lanes, rest);
    // 全部を逆順にする
    let rev: Vec<&str> = default.iter().rev().map(String::as_str).collect();
    let s = schematic("axis_proc", "axis_proc", &rev);
    let mut want = default.clone();
    want.reverse();
    assert_eq!(s.layout().lanes, want);
}

// ---- 性質 ----

fn all_cases() -> Vec<(String, Schematic)> {
    CASES
        .iter()
        .map(|(n, t)| (n.to_string(), schematic(n, t, &[])))
        .collect()
}

#[test]
fn every_segment_is_horizontal_or_vertical() {
    for (name, s) in all_cases() {
        let d = s.diagram();
        for net in &d.routing.nets {
            for sg in &net.segs {
                assert!(
                    sg.x1 == sg.x2 || sg.y1 == sg.y2,
                    "{name}: diagonal segment {sg:?}"
                );
                assert!(sg.x1 != sg.x2 || sg.y1 != sg.y2, "{name}: empty segment");
            }
        }
    }
}

#[test]
fn flip_flops_of_the_same_stage_share_a_column() {
    for (name, s) in all_cases() {
        let d = s.diagram();
        let mut by_stage: std::collections::BTreeMap<u32, f64> = Default::default();
        for (i, n) in s.netlist.nodes.iter().enumerate() {
            if !n.kind.is_state() || d.layout.col_of[i].is_none() {
                continue;
            }
            let x = d.routing.x[i];
            let st = s.analysis.stage[i];
            let e = by_stage.entry(st).or_insert(x);
            assert_eq!(*e, x, "{name}: stage {st} has two x values");
        }
    }
}

#[test]
fn parts_in_the_same_column_do_not_overlap() {
    for (name, s) in all_cases() {
        let d = s.diagram();
        for (ci, members) in d.layout.col_members.iter().enumerate() {
            let mut boxes: Vec<(f64, f64, usize)> = members
                .iter()
                .map(|&i| (d.routing.y[i], d.routing.y[i] + d.layout.geoms[i].h, i))
                .collect();
            boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
            for w in boxes.windows(2) {
                assert!(
                    w[0].1 <= w[1].0,
                    "{name}: column {ci}: {} overlaps {}",
                    s.netlist.nodes[w[0].2].id,
                    s.netlist.nodes[w[1].2].id
                );
            }
        }
    }
}

/// どの配線も、駆動元の出力ピンから始まり、行き先のピンで終わる。
#[test]
fn every_wire_starts_at_the_source_pin_and_ends_at_a_destination_pin() {
    for (name, s) in all_cases() {
        let d = s.diagram();
        let (lay, rt) = (&d.layout, &d.routing);
        for net in &rt.nets {
            let g = &lay.geoms[net.src];
            let sp = g.pin(&net.spin).expect("source pin");
            let start = (rt.x[net.src] + sp.dx, rt.y[net.src] + sp.dy);
            // 枝ごとに、始点は駆動元のピン。終点は行き先のピン（S ピンは下から入るので、ピンの真下からの縦線の端）
            let mut starts = 0;
            for sg in &net.segs {
                if (sg.x1, sg.y1) == start {
                    starts += 1;
                }
            }
            assert!(starts >= 1, "{name}: net {}:{} does not start at its pin", net.src, net.spin);
            for &(ei, _) in &net.kinds {
                let e = &s.netlist.edges[ei];
                let (_, dp) = lay.edge_pins[ei].expect("pins");
                let dg = &lay.geoms[e.dst];
                let p = &dg.pins[dp];
                let end = (rt.x[e.dst] + p.dx, rt.y[e.dst] + p.dy);
                assert!(
                    net.segs.iter().any(|sg| (sg.x2, sg.y2) == end),
                    "{name}: net {}:{} has no segment ending at pin {} of {}",
                    net.src,
                    net.spin,
                    p.name,
                    s.netlist.nodes[e.dst].id
                );
            }
        }
    }
}

#[test]
fn column_headings_show_ff_stage_k_for_every_k() {
    for (name, s) in all_cases() {
        let sc = s.scene();
        let texts: Vec<String> = sc
            .items
            .iter()
            .filter_map(|it| match (&it.what, &it.shape) {
                (What::Column { .. }, Shape::Text { text, .. }) => Some(text.clone()),
                _ => None,
            })
            .collect();
        let stages = s.analysis.max_stage;
        for k in 1..=stages {
            let want = format!("FF {k}段目");
            assert_eq!(
                texts.iter().filter(|t| **t == want).count(),
                1,
                "{name}: heading {want} should appear once ({texts:?})"
            );
        }
        assert!(texts.contains(&"入力".to_string()), "{name}");
        assert!(texts.contains(&"出力".to_string()), "{name}");
        assert_eq!(texts.len() as u32, stages + 2, "{name}: {texts:?}");
    }
}

#[test]
fn every_part_is_inside_its_lane_band() {
    for (name, s) in all_cases() {
        let d = s.diagram();
        let (lay, rt) = (&d.layout, &d.routing);
        for (i, n) in s.netlist.nodes.iter().enumerate() {
            let (Some(_), Some(l)) = (lay.col_of[i], lay.lane_of[i]) else {
                continue;
            };
            let g = &lay.geoms[i];
            // 帯は lane_y から高さ（部品 + 上下の余白 + 下の横トラック）
            let top = rt.lane_y[l];
            let bottom = top + rt.lane_body[l] + 2.0 * rtl2sch::layout::LANE_PAD
                + rt.lane_extra[l] as f64 * rtl2sch::layout::TRACK;
            assert!(rt.y[i] - g.label_h >= top, "{name}: {} above its lane", n.id);
            assert!(rt.y[i] + g.h <= bottom, "{name}: {} below its lane", n.id);
            assert_eq!(s.analysis.lane[i].as_deref(), Some(lay.lanes[l].as_str()));
        }
        // 帯どうしは重ならない
        for l in 1..lay.lanes.len() {
            let prev_bottom = rt.lane_y[l - 1]
                + rt.lane_body[l - 1]
                + 2.0 * rtl2sch::layout::LANE_PAD
                + rt.lane_extra[l - 1] as f64 * rtl2sch::layout::TRACK;
            assert!(prev_bottom <= rt.lane_y[l], "{name}: lanes {} and {l} overlap", l - 1);
        }
    }
}

/// 列は左から、入力・(小列 + FF)×段・出力の順。
#[test]
fn columns_run_input_then_zones_then_output() {
    for (name, s) in all_cases() {
        let lay = s.layout();
        assert_eq!(lay.cols[0].kind, ColumnKind::In, "{name}");
        assert_eq!(lay.cols.last().map(|c| c.kind), Some(ColumnKind::Out), "{name}");
        let ffs: Vec<u32> = lay
            .cols
            .iter()
            .filter(|c| c.kind == ColumnKind::Ff)
            .map(|c| c.zone)
            .collect();
        assert_eq!(ffs, (1..=s.analysis.max_stage).collect::<Vec<_>>(), "{name}");
    }
}

// ---- Scene と SVG ----

#[test]
fn the_scene_says_what_each_shape_is() {
    let s = schematic("mac_pipe", "mac_pipe", &[]);
    let sc = s.scene();
    let nodes = s.netlist.nodes.len();
    let mut drawn = std::collections::BTreeSet::new();
    for it in &sc.items {
        match &it.what {
            What::Node(i) => {
                assert!(*i < nodes);
                drawn.insert(*i);
            }
            What::Net { src, .. } => assert!(*src < nodes),
            What::Lane(name) => assert!(s.layout().lanes.contains(name)),
            What::Column { index, .. } => assert!(*index < s.layout().cols.len()),
            What::Decoration(_) => {}
            What::Flag { nets, boundary, .. } => {
                assert!(!nets.is_empty() && nets.iter().all(|(src, _)| *src < nodes));
                // 絞らない図には、範囲の外とのつながりの旗は無い
                assert!(boundary.is_none(), "boundary flag in a full diagram");
            }
        }
    }
    // 描いたノードは、レーンのあるものだけ
    for (i, l) in s.analysis.lane.iter().enumerate() {
        assert_eq!(drawn.contains(&i), l.is_some(), "node {i}");
    }
    // 題と凡例
    assert!(sc.items.iter().any(|it| matches!(&it.shape, Shape::Text { text, anchor: Anchor::Start, .. } if text == "mac_pipe")));
}

#[test]
fn a_registers_name_gets_the_loop_mark_and_the_bus_width_is_written() {
    let s = schematic("mac_pipe", "mac_pipe", &[]);
    let svg = s.svg();
    assert!(svg.contains("acc_r ⟲"), "loop mark");
    assert!(svg.contains("FF 1段目") && svg.contains("入力") && svg.contains("出力"));
    assert!(svg.contains("rst="), "reset value");
}

#[test]
fn the_svg_is_well_formed_xml_for_every_case() {
    for (name, s) in all_cases() {
        let svg = s.svg();
        check_xml(&svg).unwrap_or_else(|e| panic!("{name}: {e}"));
        // 数値は小数 1 桁まで（`.0` は無い）
        assert!(!svg.contains(".0\"") && !svg.contains(".0 ") && !svg.contains(".0,"), "{name}: unrounded number");
        for tok in svg.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
            if let Some((_, frac)) = tok.split_once('.') {
                assert!(frac.len() <= 2, "{name}: too many decimals in {tok}");
            }
        }
    }
}

#[test]
fn the_xml_checker_itself_notices_breakage() {
    assert!(check_xml("<a><b/></a>").is_ok());
    assert!(check_xml("<a><b></a>").is_err());
    assert!(check_xml("<a x=\"1></a>").is_err());
    assert!(check_xml("<a>x & y</a>").is_err());
    assert!(check_xml("<a>x &lt; y</a>").is_ok());
}

/// 名前に `<` `&` `"` が入ったレジスタ・ポートでも、SVG が壊れない。
#[test]
fn names_with_markup_characters_do_not_break_the_svg() {
    let mut s = schematic("mac_pipe", "mac_pipe", &[]);
    for n in s.netlist.nodes.iter_mut() {
        if matches!(n.kind, NodeKind::Ff | NodeKind::In | NodeKind::Out) {
            n.name = format!("{}<&\"x>", n.name);
        }
        if n.kind == NodeKind::Comb {
            n.net = Some("w<&\">".to_string());
        }
    }
    let svg = s.svg();
    check_xml(&svg).expect("still well-formed");
    assert!(svg.contains("&lt;&amp;&quot;x&gt;"));
}

/// 同じ入力からは、いつも同じ SVG（`HashMap` の反復順を結果に使っていない）。
#[test]
fn the_output_is_deterministic() {
    for (name, t) in [("axis_proc", "axis_proc"), ("c1", "top")] {
        let a = schematic(name, t, &[]).svg();
        for _ in 0..5 {
            assert!(a == schematic(name, t, &[]).svg(), "{name}: output changes between runs");
        }
    }
}
