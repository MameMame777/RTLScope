//! ネットラベル（旗）・レーンで選んで描く・信号の名前の試験。Yosys は使わない（fixtures の JSON から作る）。
//!
//! Python 版（新）との突き合わせは `scene.rs`（`golden/*.scene.txt`。旗・凡例・レーンの並びを含む）と `layout.rs`（旗なしの配線）。
//! ここは Python に頼らない性質：
//! 1. `labels = none` なら、全体の図に旗は無く、Python の旗なしの版と同じ配線（layout.rs の期待値と同じ設定）
//! 2. 旗は、どの記号とも重ならない（バス幅の ` [16]` を含む幅で位置を決める）
//! 3. 全部のレーンを選ぶと、絞らない図と同じ図になる
//! 4. 同じ信号は、全体の図でも一部の図でも同じ名前（自動の名前は `Schematic` を作ったときに決める）
//! 5. 設定を変えても `Schematic` は作り直さずに描き直せる

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use rtl2sch::NameMode;
use rtl2sch::netlist::NodeKind;
use rtl2sch::route::FlagKind;
use rtl2sch::scene::{Shape, What};
use rtl2sch::{
    DrawSettings, Error, LabelMode, Options, Schematic, Selection, from_netlist, netlist_from_json,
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
    from_netlist(
        nl,
        Options { top: top.to_string(), title: Some(top.to_string()), ..Options::default() },
    )
}

fn modes() -> [DrawSettings; 3] {
    [LabelMode::Auto, LabelMode::All, LabelMode::None]
        .map(|labels| DrawSettings { labels, ..DrawSettings::default() })
}

/// 旗の枠（左端, 上端, 右端, 下端）。
fn flag_box(f: &rtl2sch::route::Flag) -> (f64, f64, f64, f64) {
    (f.x, f.y - 7.0, f.x + f.w, f.y + 7.0)
}

fn check_flags_do_not_overlap_parts(tag: &str, d: &rtl2sch::Diagram) {
    let (lay, rt) = (&d.layout, &d.routing);
    for f in &rt.flags {
        let (l, t, r, b) = flag_box(f);
        for (i, g) in lay.geoms.iter().enumerate() {
            if lay.col_of[i].is_none() {
                continue;
            }
            let (nl, nt, nr, nb) = (rt.x[i], rt.y[i], rt.x[i] + g.w, rt.y[i] + g.h);
            let apart = r <= nl + 0.001 || l >= nr - 0.001 || b <= nt + 0.001 || t >= nb - 0.001;
            assert!(apart, "{tag}: flag {:?} {:?} overlaps node {i}", f.text, (l, t, r, b));
        }
        // 旗の文字（バス幅を含む）が旗の枠に収まる幅
        assert!(f.w >= 6.2 * f.text.chars().count() as f64, "{tag}: flag {:?} too narrow", f.text);
        if f.width > 1 {
            assert!(f.text.ends_with(&format!(" [{}]", f.width)), "{tag}: {:?}", f.text);
        }
    }
}

#[test]
fn no_flag_overlaps_a_symbol_in_any_view_or_mode() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        let lanes = s.lanes();
        for draw in modes() {
            check_flags_do_not_overlap_parts(
                &format!("{n} whole {:?}", draw.labels),
                &s.diagram_with(&draw),
            );
            for l in &lanes {
                let d = s.diagram_of_lanes(std::slice::from_ref(l), &draw).unwrap();
                check_flags_do_not_overlap_parts(&format!("{n} lane {l} {:?}", draw.labels), &d);
            }
            for i in s.instances() {
                let d = s.diagram_of_with(&Selection::new([i.path.clone()]), &draw);
                if let Ok(d) = d {
                    check_flags_do_not_overlap_parts(
                        &format!("{n} {} {:?}", i.path, draw.labels),
                        &d,
                    );
                }
            }
        }
    }
}

#[test]
fn labels_none_draws_every_wire_and_no_flag_in_the_whole_diagram() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        let none = DrawSettings { labels: LabelMode::None, ..DrawSettings::default() };
        let d = s.diagram_with(&none);
        assert!(d.routing.flags.is_empty(), "{n}");
        assert!(
            d.routing
                .nets
                .iter()
                .all(|x| !x.flagged && x.flagged_edges.is_empty() && !x.segs.is_empty()),
            "{n}"
        );
        // 旗にした枝の数は、auto ≤ all
        let count = |m: LabelMode| -> usize {
            s.diagram_with(&DrawSettings { labels: m, ..DrawSettings::default() })
                .routing
                .nets
                .iter()
                .map(|x| x.flagged_edges.len())
                .sum()
        };
        assert!(count(LabelMode::Auto) <= count(LabelMode::All), "{n}");
        // 絞らない図の旗は、旗にした枝ごとの受け側の旗と、ネットごとの駆動側の旗
        let all =
            s.diagram_with(&DrawSettings { labels: LabelMode::All, ..DrawSettings::default() });
        let sinks = all.routing.flags.iter().filter(|f| f.kind != FlagKind::Source).count();
        let sink_edges: usize = all.routing.flags.iter().map(|f| f.edges.len()).sum();
        assert_eq!(
            sink_edges,
            count(LabelMode::All),
            "{n}: every flagged edge is in exactly one sink flag"
        );
        assert!(sinks <= sink_edges, "{n}: one sink flag per input pin");
        for f in &all.routing.flags {
            assert!(
                f.ext.is_none() && !f.nets.is_empty(),
                "{n}: the whole diagram has no outside links"
            );
        }
    }
}

#[test]
fn settings_change_the_drawing_without_rebuilding_the_schematic() {
    let s = schematic("axis_proc", "axis_proc");
    let none = DrawSettings { labels: LabelMode::None, ..DrawSettings::default() };
    let a = s.diagram_with(&none);
    let b = from_netlist(
        s.netlist.clone(),
        Options {
            top: "axis_proc".into(),
            title: Some("axis_proc".into()),
            draw: none,
            ..Options::default()
        },
    )
    .diagram();
    assert_eq!(a.scene, b.scene, "diagram_with(none) == a schematic built with labels none");
    // しきい値：受け側の数を大きくすると、旗は減る。どちらも同じ `Schematic` から
    let many = DrawSettings {
        fanout_label: usize::MAX,
        fanout_global: usize::MAX,
        long_span: usize::MAX,
        ..DrawSettings::default()
    };
    let n_default: usize = s.diagram().routing.nets.iter().map(|x| x.flagged_edges.len()).sum();
    let n_many: usize =
        s.diagram_with(&many).routing.nets.iter().map(|x| x.flagged_edges.len()).sum();
    assert!(n_many < n_default, "{n_many} < {n_default}");
    // 同じ設定なら、いつも同じ図
    assert_eq!(s.diagram().scene, s.diagram_with(&DrawSettings::default()).scene);
}

#[test]
fn choosing_every_lane_gives_the_whole_diagram() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        for draw in modes() {
            let whole = s.diagram_with(&draw);
            let all = s.diagram_of_lanes(&s.lanes(), &draw).unwrap();
            // 題は違う（`top / レーン…`）。固定してから比べる
            let mut t = all.scene.clone();
            t.items.retain(|i| !matches!(i.what, What::Decoration(_)));
            let mut w = whole.scene.clone();
            w.items.retain(|i| !matches!(i.what, What::Decoration(_)));
            assert_eq!(t, w, "{n} {:?}", draw.labels);
            assert!(all.view.as_ref().unwrap().ext.is_empty());
        }
    }
}

#[test]
fn a_lane_drawing_has_its_own_parts_and_ports_and_flags_for_everything_else() {
    let s = schematic("mac_pipe", "mac_pipe");
    assert_eq!(
        s.lanes(),
        ["input", "u_mul", "acc", "output", "ctrl"],
        "FSM のレーン（ctrl）は一番下、あとは FF の最終段が早い順"
    );
    for l in s.lanes() {
        let d = s
            .diagram_of_lanes(
                std::slice::from_ref(&l),
                &DrawSettings { labels: LabelMode::None, ..Default::default() },
            )
            .unwrap();
        let v = d.view.as_ref().unwrap();
        // 描く部品とポートは、全部そのレーンのもの
        for (k, o) in v.origin.iter().enumerate() {
            let o = o.unwrap();
            assert_eq!(s.analysis.lane[o].as_deref(), Some(l.as_str()), "{l}: node {k}");
        }
        // 範囲の外とつながる配線は、全部旗（線で描いた配線は、同じレーンの中だけ）
        for e in &s.netlist.edges {
            let (a, b) = (
                s.analysis.lane[e.src].as_deref() == Some(&l),
                s.analysis.lane[e.dst].as_deref() == Some(&l),
            );
            if a && b {
                continue;
            }
            if b {
                assert!(
                    v.ext
                        .iter()
                        .any(|x| x.input
                            && x.nets.iter().any(|n| n.src == e.src && n.src_pin == e.spin)),
                    "{l}: input flag"
                );
            } else if a {
                assert!(
                    v.ext.iter().any(|x| !x.input
                        && x.nets.iter().any(|n| n.src == e.src && n.src_pin == e.spin)),
                    "{l}: output flag"
                );
            }
        }
        assert!(
            !d.routing.flags.is_empty() || v.ext.is_empty(),
            "{l}: flags exist even when labels = none"
        );
        // 列は、描く部品のあるものだけ。見出しの段数は設計全体のまま
        for m in &d.layout.col_members {
            assert!(!m.is_empty(), "{l}");
        }
    }
    // 知らない名前・空の選び方
    assert!(matches!(
        s.diagram_of_lanes(&["nope".to_string()], &DrawSettings::default()),
        Err(Error::UnknownLane { .. })
    ));
    assert!(matches!(
        s.diagram_of_lanes(&[], &DrawSettings::default()),
        Err(Error::NothingSelected { .. })
    ));
}

#[test]
fn a_signal_has_the_same_name_in_every_view() {
    for (n, t) in CASES {
        let s = schematic(n, t);
        // 旗に書く名前（`names = full`）は、全体の図から引いた名前（`net_name`）と同じ。同じピンにまとめた旗は、その全部の名前が入る
        let all =
            DrawSettings { labels: LabelMode::All, names: NameMode::Full, ..Default::default() };
        for l in s.lanes() {
            let d = s.diagram_of_lanes(std::slice::from_ref(&l), &all).unwrap();
            let v = d.view.as_ref().unwrap();
            for f in &d.routing.flags {
                let mut want: Vec<String> = f
                    .nets
                    .iter()
                    .map(|(src, pin)| s.net_name(v.origin[*src].unwrap(), pin))
                    .collect();
                if let Some(li) = f.ext {
                    want.extend(v.ext[li].nets.iter().map(|x| s.net_name(x.src, &x.src_pin)));
                }
                want.sort();
                want.dedup();
                if want.len() == 1 {
                    assert_eq!(
                        f.text.rsplit_once(" [").map_or(f.text.as_str(), |x| x.0),
                        want[0],
                        "{n} {l}"
                    );
                } else {
                    assert!(f.text.starts_with('{'), "{n} {l}: {:?}", f.text);
                    // 1 ビットずつのレジスタ `r[3], r[2]` は `r[3:2]` にまとめて書くので、`[` の前までで探す
                    for w in &want {
                        let base = w.rsplit_once('[').map_or(w.as_str(), |x| x.0);
                        assert!(f.text.contains(base), "{n} {l}: {:?} lacks {w}", f.text);
                    }
                }
            }
        }
        // 自動の名前は、型ごとの連番で、重ならない
        let mut seen = BTreeSet::new();
        for (i, node) in s.netlist.nodes.iter().enumerate() {
            if node.kind != NodeKind::Comb {
                continue;
            }
            for o in &node.outs {
                let name = s.net_name(i, &o.name);
                if node.net.as_deref().is_none_or(|x| x.is_empty() || x.contains('$')) {
                    assert!(seen.insert(name.clone()), "{n}: duplicate auto name {name}");
                    let ty = node.op.as_ref().unwrap().type_name();
                    assert!(name.starts_with(&format!("{ty}_")), "{n}: {name} for {ty}");
                }
            }
        }
    }
}

#[test]
fn auto_names_count_per_type_in_node_order() {
    let s = schematic("axis_proc", "axis_proc");
    let mut per_type: std::collections::BTreeMap<String, usize> = Default::default();
    for (i, node) in s.netlist.nodes.iter().enumerate() {
        if node.kind != NodeKind::Comb
            || node.net.as_deref().is_some_and(|x| !x.is_empty() && !x.contains('$'))
        {
            continue;
        }
        for o in &node.outs {
            let ty = node.op.as_ref().unwrap().type_name().to_string();
            let c = per_type.entry(ty.clone()).or_insert(0);
            *c += 1;
            assert_eq!(s.net_name(i, &o.name), format!("{ty}_{c}"));
        }
    }
    assert!(!per_type.is_empty());
}

#[test]
fn flag_shapes_carry_the_net_key_and_the_outside_peers() {
    let s = schematic("axis_proc", "axis_proc");
    let d = s.diagram_of_lanes(&["u_dp".to_string()], &DrawSettings::default()).unwrap();
    let mut with_boundary = 0;
    let mut texts = 0;
    for it in &d.scene.items {
        let What::Flag { nets, boundary, .. } = &it.what else { continue };
        assert!(!nets.is_empty() && nets.iter().all(|(src, _)| *src < s.netlist.nodes.len()));
        if boundary.is_some() {
            with_boundary += 1;
        }
        if matches!(it.shape, Shape::Text { .. }) {
            texts += 1;
        }
    }
    assert!(with_boundary > 0 && texts > 0);
    let svg = rtl2sch::render::svg::render(&d.scene);
    assert!(
        svg.contains("data-flag=\"1\"")
            && svg.contains("data-boundary=\"in\"")
            && svg.contains("data-boundary=\"out\"")
    );
}
