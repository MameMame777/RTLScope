//! 旗のまとめ・名前（短い名前・全部の名前・境界の旗の名前）・自動の名前・レーンの一覧・ソースのパスの試験。Yosys は使わない。
//!
//! 守っていること：
//! 1. 同じ入力ピンに来る旗は 1 つ（旗の線の端が同じピンの旗は 2 つ無い）。そのピンに来る辺は全部旗（線と旗が混ざらない）
//! 2. まとめた旗の文字は、上位ビットから `{a, b}`、幅は合計。押したとき光る鍵（`What::Flag::nets`・SVG の `data-net2`…）は含むネット全部
//! 3. 範囲の外から入るつながりは、辺ごとでなくピンごと。相手（`peers`）は全部の和で重複が無い
//! 4. 下向きのピンの旗も受け側の旗で、そのチャネルの受け側の旗の幅に入っている（旗が列の左のチャネルに収まる）
//! 5. 名前：図の範囲からの相対（既定）・`full` で全部・短くすると別のものと同じ文字になるときは短くしない・
//!    同じ図の中で同じ文字の旗は必ず同じネット・境界の旗と図の中の旗が同じ名前（`net_name`）
//! 6. 自動の名前（`and_1`）は、設計にもとからある名前と同じ番号を飛ばす
//! 7. `lanes()` は 1 回決めた同じ並びで、`UnknownLane::known` と同じ
//! 8. `$func$<パス>:<行>` の名前から、ソースのパス（フォルダ）が図・SVG に出ない

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use rtl2sch::labels::pin_position;
use rtl2sch::netlist::{NetName, NodeKind};
use rtl2sch::route::FlagKind;
use rtl2sch::scene::{Shape, What};
use rtl2sch::{
    DrawSettings, Error, LabelMode, NameMode, Options, Schematic, Selection, from_netlist,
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

fn load(name: &str, top: &str) -> rtl2sch::Netlist {
    netlist_from_json(
        &read(&format!("fixtures/{name}.netlist.json")),
        &read(&format!("fixtures/{name}.netlist.json.pre")),
        top,
    )
    .expect("fixture")
}

fn schematic(name: &str, top: &str) -> Schematic {
    from_netlist(
        load(name, top),
        Options { top: top.to_string(), title: Some(top.to_string()), ..Options::default() },
    )
}

fn draw(labels: LabelMode, names: NameMode) -> DrawSettings {
    DrawSettings { labels, names, ..Default::default() }
}

/// 全部の入力（相手の重複のような、まれな形を探す試験用）。
const EVERY_CASE: [(&str, &str); 22] = [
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

const CASES: [(&str, &str); 9] = [
    ("mac_pipe", "mac_pipe"),
    ("axis_proc", "axis_proc"),
    ("c1", "top"),
    ("c2", "top2"),
    ("c5", "top5"),
    ("c6", "top6"),
    ("r1", "r1"),
    ("r2", "r2"),
    ("l1", "l1"),
];

/// 全体・全レーン・全インスタンスの図。
fn all_views(s: &Schematic, dr: &DrawSettings) -> Vec<(String, rtl2sch::Diagram)> {
    let mut v = vec![("whole".to_string(), s.diagram_with(dr))];
    for l in s.lanes() {
        v.push((format!("lane {l}"), s.diagram_of_lanes(std::slice::from_ref(&l), dr).unwrap()));
    }
    let mut sels: Vec<String> = s.instances().iter().map(|i| i.path.clone()).collect();
    sels.push(".".to_string());
    for p in sels {
        if let Ok(d) = s.diagram_of_with(&Selection::new([p.clone()]), dr) {
            v.push((format!("sel {p}"), d));
        }
    }
    v
}

/// 旗がつながるピンの位置（受け側の旗のピン側の端）。
fn pin_point(f: &rtl2sch::route::Flag) -> (i64, i64) {
    let p = if f.bottom { (f.stub[0].x1, f.stub[0].y1) } else { (f.stub[0].x2, f.stub[0].y2) };
    ((p.0 * 100.0).round() as i64, (p.1 * 100.0).round() as i64)
}

// ---------------------------------------------------------------- 1. 同じピンの旗は 1 つ

#[test]
fn one_flag_per_input_pin_and_every_edge_of_a_flagged_pin_is_a_flag() {
    let mut merged = 0;
    for (n, t) in CASES {
        let s = schematic(n, t);
        for labels in [LabelMode::Auto, LabelMode::All] {
            for (name, d) in all_views(&s, &draw(labels, NameMode::Short)) {
                let tag = format!("{n} {name} {labels:?}");
                // 受け側の旗は、ピンごとに 1 つ
                let mut seen = HashSet::new();
                for f in d.routing.flags.iter().filter(|f| f.kind == FlagKind::Sink) {
                    assert!(
                        seen.insert(pin_point(f)),
                        "{tag}: two flags on one pin ({:?})",
                        f.text
                    );
                    merged += usize::from(f.nets.len() + usize::from(f.ext.is_some()) > 1);
                }
                // 旗にした辺のあるピンに来る辺は、全部旗（線と旗が混ざらない）
                let nl = d.view.as_ref().map_or(&s.netlist, |v| &v.netlist);
                let flagged: HashSet<usize> =
                    d.routing.nets.iter().flat_map(|x| x.flagged_edges.iter().copied()).collect();
                let flagged_pins: HashSet<(usize, &str)> =
                    flagged.iter().map(|&e| (nl.edges[e].dst, nl.edges[e].dpin.as_str())).collect();
                for (ei, e) in nl.edges.iter().enumerate() {
                    if d.layout.edge_pins[ei].is_some()
                        && flagged_pins.contains(&(e.dst, e.dpin.as_str()))
                    {
                        assert!(
                            flagged.contains(&ei),
                            "{tag}: edge {ei} goes to a flagged pin by a wire"
                        );
                    }
                }
            }
        }
    }
    assert!(merged > 0, "まとめた旗が 1 つも出ない入力では、確かめられない");
}

/// 図の外から入る旗が付くピンに、図の中の駆動元の線が混ざるときも、そのピンの辺は全部旗（`labels = none` でも）。
#[test]
fn a_pin_with_an_outside_flag_has_no_wire_even_with_labels_none() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for (name, d) in all_views(&s, &draw(LabelMode::None, NameMode::Short)) {
            let Some(v) = d.view.as_ref() else { continue };
            let in_pins: HashSet<(usize, &str)> =
                v.ext.iter().filter(|l| l.input).map(|l| (l.node, l.pin.as_str())).collect();
            for (ei, e) in v.netlist.edges.iter().enumerate() {
                if in_pins.contains(&(e.dst, e.dpin.as_str())) && d.layout.edge_pins[ei].is_some() {
                    let flagged = d.routing.nets.iter().any(|x| x.flagged_edges.contains(&ei));
                    assert!(
                        flagged,
                        "{n} {name}: edge {ei} reaches a pin that has an outside flag by a wire"
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------- 2. 文字・幅・鍵

#[test]
fn a_merged_flag_lists_the_top_bits_first_and_its_width_is_the_sum() {
    let mut checked = 0;
    for (n, t) in CASES {
        let s = schematic(n, t);
        let dr = draw(LabelMode::All, NameMode::Full);
        let d = s.diagram_with(&dr);
        for f in d.routing.flags.iter().filter(|f| f.kind == FlagKind::Sink && f.edges.len() > 1) {
            let e0 = &s.netlist.edges[f.edges[0]];
            let pin_bits =
                &s.netlist.nodes[e0.dst].ins.iter().find(|p| p.name == e0.dpin).unwrap().bits;
            // 駆動元ごとの (上位の位置, 名前, ビット数)
            let mut parts: Vec<(Option<usize>, String, usize)> = Vec::new();
            for &ei in &f.edges {
                let e = &s.netlist.edges[ei];
                let drv =
                    &s.netlist.nodes[e.src].outs.iter().find(|o| o.name == e.spin).unwrap().bits;
                let (hi, used) = pin_position(pin_bits, drv);
                let name = s.net_name(e.src, &e.spin);
                match parts.iter_mut().find(|p| p.1 == name) {
                    Some(p) => {
                        p.0 = p.0.max(hi);
                        p.2 += used;
                    }
                    None => parts.push((hi, name, used)),
                }
            }
            parts.sort_by_key(|p| std::cmp::Reverse(p.0));
            let total: usize = parts.iter().map(|p| p.2).sum();
            // まとめたあと 1 つの名前になるときは `name [幅]`、複数なら連結の書き方
            let names: Vec<&str> = parts.iter().map(|p| p.1.as_str()).collect();
            let want_body = if names.len() == 1 {
                names[0].to_string()
            } else {
                format!("{{{}}}", names.join(", "))
            };
            let want = if total > 1 { format!("{want_body} [{total}]") } else { want_body };
            // 1 ビットずつ並ぶレジスタは `r[3:0]` にまとめて書くので、その場合は幅だけ見る
            if !f.text.contains(':') {
                assert_eq!(f.text, want, "{n}");
                checked += 1;
            }
            assert_eq!(f.width, total, "{n}: {:?}", f.text);
        }
    }
    assert!(checked >= 3, "{checked}");
}

#[test]
fn a_merged_flag_carries_every_net_and_the_svg_has_a_key_for_each() {
    let s = schematic("mac_pipe", "mac_pipe");
    let d = s.diagram_with(&draw(LabelMode::Auto, NameMode::Full));
    let merged: Vec<_> = d
        .scene
        .items
        .iter()
        .filter_map(|it| match &it.what {
            What::Flag { nets, .. } if nets.len() >= 2 => Some(nets.clone()),
            _ => None,
        })
        .collect();
    assert!(!merged.is_empty());
    // 受け側のピンの旗の全部のネットが、旗の鍵に入る（図の形 1 つにつき、鍵は同じ）
    for f in d.routing.flags.iter().filter(|f| f.nets.len() >= 2) {
        let keys: BTreeSet<(usize, String)> = f.nets.iter().cloned().collect();
        assert_eq!(keys.len(), f.nets.len(), "{:?}: a net twice", f.text);
        for &ei in &f.edges {
            let e = &s.netlist.edges[ei];
            assert!(keys.contains(&(e.src, e.spin.clone())), "{:?}: edge {ei} is missing", f.text);
        }
    }
    // SVG：1 つ目は data-net、2 つ目から data-net2・data-net3…（鍵の中の文字で区切らない）
    let svg = rtl2sch::render::svg::render(&d.scene);
    let shapes: usize = d
        .scene
        .items
        .iter()
        .filter(|it| matches!(&it.what, What::Flag { nets, .. } if nets.len() >= 2))
        .count();
    assert_eq!(svg.matches("data-net2=\"").count(), shapes);
    let triple = d
        .scene
        .items
        .iter()
        .filter(|it| matches!(&it.what, What::Flag { nets, .. } if nets.len() >= 3))
        .count();
    assert_eq!(svg.matches("data-net3=\"").count(), triple);
    // 鍵は、配線の線の鍵と同じ形（`ノード:ピン`）
    for (src, pin) in merged.iter().flatten() {
        assert!(svg.contains(&format!("=\"{src}:{pin}\"")));
    }
    // 画面が引く鍵は、ネットの線にも付いている：旗のネットの線（線を描いたネット）の鍵が、旗の鍵と同じ
    for it in &d.scene.items {
        if let What::Net { src, pin } = &it.what {
            assert!(svg.contains(&format!("data-net=\"{src}:{pin}\"")));
        }
    }
}

// ---------------------------------------------------------------- 3. 外から入る旗はピンごと・相手は和

#[test]
fn outside_flags_are_per_pin_and_their_peers_are_the_union_without_repeats() {
    let mut multi_driver_pins = 0;
    let mut repeated_edges_to_one_peer = 0;
    for (n, t) in EVERY_CASE {
        let s = schematic(n, t);
        let nl = &s.netlist;
        for (name, d) in all_views(&s, &draw(LabelMode::Auto, NameMode::Short)) {
            let Some(v) = d.view.as_ref() else { continue };
            // 入るものは受け側のピンごとに 1 つ
            let mut pins = HashSet::new();
            for l in v.ext.iter().filter(|l| l.input) {
                assert!(
                    pins.insert((l.node, l.pin.clone())),
                    "{n} {name}: two input flags on one pin"
                );
                multi_driver_pins += usize::from(l.nets.len() > 1);
                // 相手は駆動元の全部（持ち主つき）で、重複が無い
                let drivers: BTreeSet<usize> = l.nets.iter().map(|x| x.src).collect();
                let peers: BTreeSet<usize> = l.peers.iter().map(|p| p.node).collect();
                assert_eq!(drivers, peers, "{n} {name}");
                assert_eq!(l.peers.len(), peers.len(), "{n} {name}: repeated peer");
            }
            // 出るものは駆動元のピンごとに 1 つ。相手は受け手の全部で、重複が無い
            for l in v.ext.iter().filter(|l| !l.input) {
                assert_eq!(l.nets.len(), 1);
                let src = l.nets[0].src;
                let outside: Vec<&rtl2sch::netlist::Edge> = nl
                    .edges
                    .iter()
                    .filter(|e| {
                        e.src == src && e.spin == l.nets[0].src_pin && v.sub_index(e.dst).is_none()
                    })
                    .collect();
                let want: BTreeSet<usize> = outside.iter().map(|e| e.dst).collect();
                let got: Vec<usize> = l.peers.iter().map(|p| p.node).collect();
                assert_eq!(got.iter().copied().collect::<BTreeSet<_>>(), want, "{n} {name}");
                assert_eq!(got.len(), want.len(), "{n} {name}: repeated peer {got:?}");
                repeated_edges_to_one_peer += usize::from(outside.len() > want.len());
            }
        }
    }
    assert!(multi_driver_pins > 0, "連結の入力が外から来る例が無い");
    assert!(
        repeated_edges_to_one_peer > 0,
        "同じ相手へ 2 本以上の辺が出る例が無い（相手の重複を除く処理を確かめられない）"
    );
}

// ---------------------------------------------------------------- 4. 下向きのピンの旗

#[test]
fn a_flag_on_a_bottom_pin_sits_at_the_lower_left_of_the_part_inside_its_channel() {
    let mut bottoms = 0;
    for (n, t) in CASES {
        let s = schematic(n, t);
        for (name, d) in all_views(&s, &draw(LabelMode::All, NameMode::Short)) {
            let (lay, rt) = (&d.layout, &d.routing);
            for f in rt.flags.iter().filter(|f| f.kind == FlagKind::Sink) {
                // 旗は、どれも列の左のチャネルの、受け側の旗の幅の中に収まる（下向きのピンの旗も）
                let c = (0..lay.cols.len())
                    .find(|&c| f.x + f.w <= rt.xcol[c] + 0.01 && f.x + 0.01 >= rt.xch[c])
                    .unwrap_or_else(|| {
                        panic!("{n} {name}: flag {:?} is outside every channel", f.text)
                    });
                assert!(
                    f.x + f.w <= rt.xcol[c] - 8.0 + 0.01,
                    "{n} {name}: flag {:?} does not leave the 8px stub",
                    f.text
                );
                if !f.bottom {
                    continue;
                }
                bottoms += 1;
                // 部品の左下：旗は部品の下端より下、先は部品の左 8px。線はピンの下端から下りて、左へ折れて旗の先につながる
                let owner = (0..lay.geoms.len()).find(|&i| {
                    lay.col_of[i] == Some(c)
                        && (rt.x[i] + lay.geoms[i].w / 2.0 - f.stub[0].x1).abs() < 0.01
                        && (rt.y[i] + lay.geoms[i].h - f.stub[0].y1).abs() < 0.01
                });
                let i = owner.unwrap_or_else(|| {
                    panic!("{n} {name}: no part above the bottom flag {:?}", f.text)
                });
                assert!(
                    f.y - 7.0 >= rt.y[i] + lay.geoms[i].h,
                    "{n} {name}: the flag is not below the part"
                );
                assert_eq!(f.stub.len(), 2);
                assert!(
                    (f.stub[1].x2 - (f.x + f.w)).abs() < 0.01 && (f.stub[1].y2 - f.y).abs() < 0.01,
                    "{n} {name}: the line does not reach the flag tip"
                );
                assert!((f.x + f.w - (rt.x[i] - 8.0)).abs() < 0.01);
                // 部品の下に空けた高さの中に旗がある（下の部品・レーンの下端に当たらない）
                assert!(f.y + 7.0 <= rt.y[i] + lay.geoms[i].h + lay.geoms[i].below + 0.01);
            }
        }
    }
    assert!(bottoms > 0);
}

#[test]
fn labels_none_keeps_the_placement_and_labels_other_than_none_make_room_below_bottom_pins() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        let none = s.layout_for(&draw(LabelMode::None, NameMode::Short));
        assert!(none.geoms.iter().all(|g| g.below == 0.0), "{n}: labels none reserves no room");
        let auto = s.layout_for(&draw(LabelMode::Auto, NameMode::Short));
        for (i, g) in auto.geoms.iter().enumerate() {
            let bottom_signal = s.netlist.nodes[i].ins.iter().any(|p| {
                p.side == rtl2sch::netlist::Side::Bottom && p.bits.iter().any(|b| b.is_net())
            });
            assert_eq!(g.below > 0.0, bottom_signal, "{n}: node {i}");
        }
    }
}

// ---------------------------------------------------------------- 5. 名前

/// 旗の文字から、バス幅の ` [n]` を除いた名前。
fn name_part(text: &str) -> &str {
    match text.rsplit_once(" [") {
        Some((h, tail))
            if tail
                .strip_suffix(']')
                .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) =>
        {
            h
        }
        _ => text,
    }
}

#[test]
fn a_figure_writes_names_relative_to_its_scope_and_full_gives_the_whole_names() {
    let s = schematic("axis_proc", "axis_proc");
    let texts = |d: &rtl2sch::Diagram| -> BTreeSet<String> {
        d.scene
            .items
            .iter()
            .filter_map(|it| match &it.shape {
                Shape::Text { text, .. }
                    if matches!(it.what, What::Flag { .. } | What::Node(_)) =>
                {
                    Some(text.clone())
                }
                _ => None,
            })
            .collect()
    };
    let sel = Selection::new(["u_dp"]);
    let short = s.diagram_of_with(&sel, &draw(LabelMode::Auto, NameMode::Short)).unwrap();
    let full = s.diagram_of_with(&sel, &draw(LabelMode::Auto, NameMode::Full)).unwrap();
    let (ts, tf) = (texts(&short), texts(&full));
    // FF の上の名前：u_dp の下の名前は u_dp. を取る
    assert!(ts.contains("mul_r") && !ts.contains("u_dp.mul_r"), "{ts:?}");
    assert!(tf.contains("u_dp.mul_r") && !tf.contains("mul_r"), "{tf:?}");
    // u_dp の外の名前（スライスの FF・トップの信号）は、どちらもそのまま
    assert!(ts.contains("full") && tf.contains("full"));
    assert!(
        ts.iter().any(|t| t.starts_with("u_slice."))
            && tf.iter().any(|t| t.starts_with("u_slice."))
    );
    // 全体の図（レーンの根はトップ）は、どちらも同じ名前
    let w = |m| s.diagram_with(&draw(LabelMode::Auto, m));
    assert_eq!(texts(&w(NameMode::Short)), texts(&w(NameMode::Full)));
    // 図の題・レーンの帯の名前は短くしない
    let title = |d: &rtl2sch::Diagram| {
        d.scene.items.iter().find_map(|it| match (&it.what, &it.shape) {
            (What::Decoration(rtl2sch::scene::Decoration::Title), Shape::Text { text, .. }) => {
                Some(text.clone())
            }
            _ => None,
        })
    };
    assert_eq!(title(&short), title(&full));
    assert_eq!(title(&short).as_deref(), Some("axis_proc"), "題は schematic() が固定している");
    // Schematic::net_name は変わらない（全部の名前）
    let k = s.netlist.nodes.iter().position(|n| n.name == "u_dp.mul_r").unwrap();
    assert_eq!(s.net_name(k, "Q"), "u_dp.mul_r");
}

#[test]
fn a_shortened_name_that_would_equal_another_name_is_not_shortened() {
    // u_dp の FF `u_dp.mul_r` を `u_dp.full` に付け替える。u_dp の図には、外の信号 `full`（FIFO から）の旗もある
    let mut nl = load("axis_proc", "axis_proc");
    let k = nl.nodes.iter().position(|n| n.name == "u_dp.mul_r").unwrap();
    nl.nodes[k].name = "u_dp.full".to_string();
    let s = from_netlist(
        nl,
        Options { top: "axis_proc".into(), title: Some("axis_proc".into()), ..Options::default() },
    );
    let d = s
        .diagram_of_with(&Selection::new(["u_dp"]), &draw(LabelMode::Auto, NameMode::Short))
        .unwrap();
    let labels: Vec<(String, &What)> = d
        .scene
        .items
        .iter()
        .filter_map(|it| match &it.shape {
            Shape::Text { text, bold: true, size, .. }
                if *size == 11.0 && matches!(it.what, What::Node(_)) =>
            {
                Some((text.clone(), &it.what))
            }
            _ => None,
        })
        .collect();
    assert!(
        labels.iter().any(|(t, _)| t == "u_dp.full"),
        "短くすると外の `full` と同じ文字になるので、どちらも短くしない: {labels:?}"
    );
    assert!(!labels.iter().any(|(t, _)| t == "full"));
    let flags: BTreeSet<String> = d
        .scene
        .items
        .iter()
        .filter_map(|it| match &it.shape {
            Shape::Text { text, .. } if matches!(it.what, What::Flag { .. }) => {
                Some(name_part(text).to_string())
            }
            _ => None,
        })
        .collect();
    assert!(flags.contains("full"), "{flags:?}");
    // 付け替えなければ短くなる
    let s0 = schematic("axis_proc", "axis_proc");
    let d0 = s0
        .diagram_of_with(&Selection::new(["u_dp"]), &draw(LabelMode::Auto, NameMode::Short))
        .unwrap();
    assert!(
        d0.scene
            .items
            .iter()
            .any(|it| matches!(&it.shape, Shape::Text { text, .. } if text == "mul_r"))
    );
}

/// どの図でも、短くした名前と全部の名前が 1 対 1：同じ文字の旗は同じ名前のネット、同じ名前のネットは同じ文字。
#[test]
fn within_a_figure_the_same_text_is_always_the_same_net() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for labels in [LabelMode::Auto, LabelMode::All] {
            for (name, d) in all_views(&s, &draw(labels, NameMode::Short)) {
                let mut shown_of: BTreeMap<String, String> = BTreeMap::new();
                let mut full_of: BTreeMap<String, String> = BTreeMap::new();
                for f in &d.routing.flags {
                    // 1 つのネットだけを表す旗（まとめた旗は中の名前を数えない）
                    let mut keys: Vec<(usize, String)> = f
                        .nets
                        .iter()
                        .map(|(a, p)| {
                            (d.view.as_ref().map_or(*a, |v| v.origin[*a].unwrap()), p.clone())
                        })
                        .collect();
                    if let Some(li) = f.ext {
                        keys.extend(
                            d.view.as_ref().unwrap().ext[li]
                                .nets
                                .iter()
                                .map(|x| (x.src, x.src_pin.clone())),
                        );
                    }
                    keys.sort();
                    keys.dedup();
                    let [(src, pin)] = keys.as_slice() else { continue };
                    let (full, shown) = (s.net_name(*src, pin), name_part(&f.text).to_string());
                    if shown.starts_with('{') {
                        continue;
                    }
                    if let Some(old) = shown_of.insert(full.clone(), shown.clone()) {
                        assert_eq!(old, shown, "{n} {name}: {full} is written two ways");
                    }
                    if let Some(old) = full_of.insert(shown.clone(), full.clone()) {
                        assert_eq!(
                            old, full,
                            "{n} {name}: the text {shown} is two different names"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn boundary_flags_and_flags_inside_a_figure_use_the_same_name_for_the_same_signal() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for names in [NameMode::Full, NameMode::Short] {
            let whole_names: BTreeMap<(usize, String), String> = {
                // 全体の図の旗が書く名前（全部の名前のときは net_name そのもの）
                let mut m = BTreeMap::new();
                for f in s
                    .diagram_with(&draw(LabelMode::All, NameMode::Full))
                    .routing
                    .flags
                    .iter()
                    .filter(|f| f.nets.len() == 1 && f.kind == FlagKind::Source)
                {
                    m.insert(f.nets[0].clone(), name_part(&f.text).to_string());
                }
                m
            };
            for (name, d) in all_views(&s, &draw(LabelMode::All, names)) {
                let Some(v) = d.view.as_ref() else { continue };
                for l in &v.ext {
                    for net in &l.nets {
                        // 境界の旗が表す名前は net_name。全部の名前のときは、全体の図の旗と同じ名前
                        assert_eq!(net.name, s.net_name(net.src, &net.src_pin), "{n} {name}");
                        if names == NameMode::Full
                            && let Some(w) = whole_names.get(&(net.src, net.src_pin.clone()))
                        {
                            assert_eq!(&net.name, w, "{n} {name}");
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- 6. 自動の名前

#[test]
fn an_auto_name_skips_the_number_when_the_design_already_has_that_name() {
    let base = schematic("mac_pipe", "mac_pipe");
    let (k, pin) = base
        .netlist
        .nodes
        .iter()
        .enumerate()
        .find_map(|(i, n)| {
            (n.kind == NodeKind::Comb
                && n.net.as_deref().is_none_or(|x| x.is_empty() || x.contains('$')))
            .then(|| (i, n.outs[0].name.clone()))
        })
        .unwrap();
    let first = base.net_name(k, &pin);
    assert!(first.ends_with("_1"), "{first}");
    // 設計にもとから `<型>_1` という名前のネットがあるとき、自動の名前は _1 を飛ばして _2 から
    let mut nl = load("mac_pipe", "mac_pipe");
    nl.nets.push(NetName {
        name: first.clone(),
        bits: Vec::new(),
        owner: ".".to_string(),
        instance_port: false,
    });
    let s = from_netlist(nl, Options { top: "mac_pipe".into(), ..Options::default() });
    let renamed = s.net_name(k, &pin);
    assert_ne!(renamed, first);
    assert!(renamed.ends_with("_2"), "{renamed}");
    // 自動の名前は重ならず、元からある名前とも重ならない
    let mut seen = HashSet::new();
    for (i, n) in s.netlist.nodes.iter().enumerate() {
        if n.kind == NodeKind::Comb
            && n.net.as_deref().is_none_or(|x| x.is_empty() || x.contains('$'))
        {
            for o in &n.outs {
                let nm = s.net_name(i, &o.name);
                assert!(seen.insert(nm.clone()) && nm != first, "{nm}");
            }
        }
    }
}

// ---------------------------------------------------------------- 7. レーンの一覧

#[test]
fn lanes_are_decided_once_and_match_what_diagram_of_lanes_accepts() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        let lanes = s.lanes();
        assert_eq!(lanes, s.layout().lanes, "{n}: the cached order is the layout order");
        assert_eq!(lanes, s.lanes(), "{n}: same every call");
        // 選べる名前は全部通り、知らない名前の known は同じ集合・同じ順
        for l in &lanes {
            assert!(
                s.diagram_of_lanes(std::slice::from_ref(l), &DrawSettings::default()).is_ok(),
                "{n} {l}"
            );
        }
        match s.diagram_of_lanes(&["no_such_lane".to_string()], &DrawSettings::default()) {
            Err(Error::UnknownLane { known, .. }) => assert_eq!(known, lanes, "{n}"),
            other => panic!("{n}: {other:?}"),
        }
    }
    // order を指定した並びも、そのまま持つ
    let nl = load("axis_proc", "axis_proc");
    let s = from_netlist(
        nl,
        Options {
            top: "axis_proc".into(),
            order: vec!["u_fifo".into(), "u_dp".into()],
            ..Options::default()
        },
    );
    assert_eq!(&s.lanes()[..2], ["u_fifo", "u_dp"]);
    match s.diagram_of_lanes(&["x".to_string()], &DrawSettings::default()) {
        Err(Error::UnknownLane { known, .. }) => assert_eq!(known, s.lanes()),
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------- 8. ソースのパス

/// `acc_r` の名前を、Yosys が関数の局所変数に付ける形（`$func$<パス>:<行>$<番号>`）にして、図・SVG にパスが出ないことを確かめる。
fn schematic_with_func_name(path: &str) -> (Schematic, String) {
    let func = format!("minimise$func${path}:59$712.$result");
    let json_escaped = func.replace('\\', "\\\\");
    let main = read("fixtures/mac_pipe.netlist.json").replace("acc_r", &json_escaped);
    let pre = read("fixtures/mac_pipe.netlist.json.pre").replace("acc_r", &json_escaped);
    let nl =
        netlist_from_json(&main, &pre, "mac_pipe").expect("netlist with a function-local name");
    (from_netlist(nl, Options { top: "mac_pipe".into(), ..Options::default() }), func)
}

fn assert_no_path(svg: &str, what: &str) {
    let svg = svg.replace("http://www.w3.org/2000/svg", "");
    for bad in [":/", ":\\", "Users", "C:", "E:"] {
        assert!(!svg.contains(bad), "{what}: the SVG has {bad:?}");
    }
    for text in svg.split('>').filter(|t| t.contains("$func$")) {
        assert!(!text.contains("/rtl/") && !text.contains("/home/"), "{what}: {text}");
    }
}

#[test]
fn a_function_local_name_loses_the_source_folder_everywhere_it_is_drawn() {
    for path in [
        "E:/Users/someone/project/rtl/tmds_encoder.sv",
        "E:\\Users\\someone\\project\\rtl\\tmds_encoder.sv",
        "/home/someone/project/rtl/tmds_encoder.sv",
    ] {
        let (s, func) = schematic_with_func_name(path);
        let file = path.rsplit(['/', '\\']).next().unwrap();
        let tidy = format!("minimise$func${file}:59$712.$result");
        assert_ne!(func, tidy);
        // ノード名・ネット名・net_name（図の外の名前）・段数表
        let k = s.netlist.nodes.iter().position(|n| n.name == tidy).unwrap_or_else(|| {
            panic!(
                "{path}: no node named {tidy}: {:?}",
                s.netlist.nodes.iter().map(|n| n.name.clone()).collect::<Vec<_>>()
            )
        });
        assert_eq!(s.net_name(k, "Q"), tidy);
        assert!(!s.stage_table().contains("someone"), "{}", s.stage_table());
        // 図：全部の設定・全体・レーン・インスタンス。短い名前の設定でも壊れない
        for labels in [LabelMode::Auto, LabelMode::All, LabelMode::None] {
            for names in [NameMode::Short, NameMode::Full] {
                for (name, d) in all_views(&s, &draw(labels, names)) {
                    assert_no_path(
                        &rtl2sch::render::svg::render(&d.scene),
                        &format!("{path} {name} {labels:?} {names:?}"),
                    );
                }
            }
        }
        // 名前の文字は、短くしても長くしても、ファイル名だけのまま
        let svg = s.svg();
        assert!(svg.contains(&format!("minimise$func${file}:59$712")), "{path}");
    }
}

#[test]
fn tidy_name_keeps_only_the_file_name_of_every_func_path() {
    use rtl2sch::tidy_name;
    assert_eq!(tidy_name("m$func$E:/a/b/c.sv:59$712.$result[0]"), "m$func$c.sv:59$712.$result[0]");
    assert_eq!(tidy_name("m$func$E:\\a\\b\\c.sv:59$712.$result"), "m$func$c.sv:59$712.$result");
    assert_eq!(tidy_name("u_x.m$func$/home/u/c.sv:1$2.$result"), "u_x.m$func$c.sv:1$2.$result");
    assert_eq!(tidy_name("m$func$c.sv:59$712.$result"), "m$func$c.sv:59$712.$result");
    assert_eq!(tidy_name("plain_name"), "plain_name");
    assert_eq!(
        tidy_name("a$func$/x/y.sv:1$2.b$func$/z/w.sv:3$4"),
        "a$func$y.sv:1$2.b$func$w.sv:3$4"
    );
    assert_eq!(tidy_name("m$func$E:/no/line/number"), "m$func$E:/no/line/number");
}
