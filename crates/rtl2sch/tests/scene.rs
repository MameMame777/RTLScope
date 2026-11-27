//! Scene と SVG の「絵の中身」を守る試験。Yosys は使わない。
//!
//! - 突き合わせ（Python 由来）：`golden/*.none.scene.txt` は移植元の Python 版が `--labels none`（全部線で描く）で出す SVG から
//!   `golden/make_scene_golden.py` で作った（Rust 版の出力を写したものではない）。図形を 1 行ずつ
//!   「種類・座標・塗り・線の色・線幅・不透明度・線端・文字」にして並べ替えたもので、Rust の Scene を同じ行にして比べる。
//!   比べる設定は `labels = none`・`names = full`（旗が無く、名前は階層つきの全部）。前のフェーズの Python 由来の期待値と同じ決まりのまま。
//!   FSM とメモリの記号（薄黄色/薄青色の塗り・題・ピン名・状態名の一覧）も含めて、全部の図形を比べる。
//!   メモリの枠の幅だけは Python 版と違う（Rust 版は題の長さに合わせる）ので、Python 側の `layout_pins` を同じ式で
//!   包んでから作ってある（axis_proc・c1 の期待値がそれ。メモリを含まない例は Python 版のまま）。
//!   対象は mac_pipe・axis_proc・c1・c2・c4〜c7（c3 はラッチが Python では FF のため対象外）。
//! - 旗のある図（`golden/*.scene.txt`＝labels auto、`golden/*.all.scene.txt`＝labels all）は **Rust の出力から作った**スナップショット
//!   （`RTL2SCH_BLESS=1 cargo test -p rtl2sch --test scene` で作り直す）。Python の側が持たない決まりが入ったため、Python と突き合わせられない：
//!   同じ入力ピンに来る旗を 1 つにまとめて連結 `{a, b}` で書く・そのピンに来る辺を全部旗にする・下向きのピンの旗を部品の左下に置き
//!   部品の下に旗の分の高さを空ける・名前を図の範囲からの相対にする。作ったあとに画像にして目で確かめ（旗が重ならない・
//!   記号に重ならない・下向きのピンの旗が隣の線に重ならない）、重なりの検査（`flag_overlap.rs`）と性質の試験（`labels.rs`）で守っている。
//! - 何の絵か（`What`）：図形がさしているノード・ネット・レーンが合っていること。SVG の `data-` 属性も同じ。
//! - レーン：Rust 版は仕様書 §5.5（Python 版）と違い、ノードの持ち主のレーンに置く（依頼者が 2026-11-22 に決めた）ので、axis_proc の期待値は
//!   Python 側の `assign_lanes` の代わりに、同じ規則を独立に書いた `golden/owner_lanes.py` で作った（ほかの例は Python 版のまま）。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use rtl2sch::netlist::NodeKind;
use rtl2sch::render::svg;
use rtl2sch::scene::{Anchor, Color, LineCap, PathCmd, Scene, Shape, Style, What};
use rtl2sch::{Options, Schematic, from_netlist, netlist_from_json};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

fn schematic(name: &str, top: &str) -> Schematic {
    let main = read(&format!("fixtures/{name}.netlist.json"));
    let pre = read(&format!("fixtures/{name}.netlist.json.pre"));
    let nl = netlist_from_json(&main, &pre, top).expect("fixture netlist");
    from_netlist(nl, Options { top: top.to_string(), ..Options::default() })
}

/// 比べる 8 例（c3 を除く）と、全 9 例（性質の試験用）。
const GOLDEN_CASES: [(&str, &str); 8] = [
    ("mac_pipe", "mac_pipe"),
    ("axis_proc", "axis_proc"),
    ("c1", "top"),
    ("c2", "top2"),
    ("c4", "top4"),
    ("c5", "top5"),
    ("c6", "top6"),
    ("c7", "top7"),
];
const ALL_CASES: [(&str, &str); 9] = [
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

fn f1(v: f64) -> String {
    let s = format!("{v:.1}");
    if s == "-0.0" { "0.0".to_string() } else { s }
}

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn style_text(s: &Style) -> String {
    let fill = s.fill.map_or("none".to_string(), hex);
    let stroke = s.stroke.map_or("none".to_string(), hex);
    let sw = if s.stroke.is_some() { f1(s.stroke_width) } else { "-".to_string() };
    let cap = match s.cap {
        LineCap::Butt => "butt",
        LineCap::Square => "square",
    };
    format!("fill={fill} stroke={stroke} sw={sw} op={:.2} cap={cap}", s.opacity)
}

fn path_text(cmds: &[PathCmd]) -> String {
    let mut v: Vec<String> = Vec::new();
    for c in cmds {
        match *c {
            PathCmd::MoveTo(x, y) => v.push(format!("M {} {}", f1(x), f1(y))),
            PathCmd::LineTo(x, y) => v.push(format!("L {} {}", f1(x), f1(y))),
            PathCmd::QuadTo { cx, cy, x, y } => {
                v.push(format!("Q {} {} {} {}", f1(cx), f1(cy), f1(x), f1(y)));
            }
            PathCmd::ArcTo { rx, ry, rotation, large, sweep, x, y } => v.push(format!(
                "A {} {} {} {} {} {} {}",
                f1(rx),
                f1(ry),
                f1(rotation),
                f1(f64::from(u8::from(large))),
                f1(f64::from(u8::from(sweep))),
                f1(x),
                f1(y)
            )),
            PathCmd::Close => v.push("Z".to_string()),
        }
    }
    v.join(" ")
}

/// 図形 1 つを `make_scene_golden.py` と同じ形の行にする。
fn shape_line(shape: &Shape) -> String {
    match shape {
        Shape::Rect { x, y, w, h, rx, style } => {
            format!(
                "rect {} {} {} {} rx={} {}",
                f1(*x),
                f1(*y),
                f1(*w),
                f1(*h),
                f1(*rx),
                style_text(style)
            )
        }
        Shape::Line { x1, y1, x2, y2, style } => {
            format!("line {} {} {} {} {}", f1(*x1), f1(*y1), f1(*x2), f1(*y2), style_text(style))
        }
        Shape::Circle { cx, cy, r, style } => {
            format!("circle {} {} {} {}", f1(*cx), f1(*cy), f1(*r), style_text(style))
        }
        Shape::Path { cmds, style } => format!("path {} {}", path_text(cmds), style_text(style)),
        Shape::RichText { x, y, runs, size } => {
            let t: String = runs.iter().map(|r| r.0.as_str()).collect();
            let c = runs.first().map_or("#000000".to_string(), |r| hex(r.1));
            format!(
                "text {} {} anchor=start size={} bold=0 color={c} | {}",
                f1(*x),
                f1(*y),
                f1(*size),
                t.trim()
            )
        }
        Shape::Text { x, y, text, anchor, size, bold, color } => {
            let a = match anchor {
                Anchor::Start => "start",
                Anchor::Middle => "middle",
                Anchor::End => "end",
            };
            format!(
                "text {} {} anchor={a} size={} bold={} color={} | {}",
                f1(*x),
                f1(*y),
                f1(*size),
                u8::from(*bold),
                hex(*color),
                text.trim()
            )
        }
    }
}

/// Scene を行テキストにする。
fn scene_lines(_s: &Schematic, sc: &Scene) -> String {
    let mut lines: Vec<String> = sc.items.iter().map(|it| shape_line(&it.shape)).collect();
    lines.sort();
    let mut o = String::new();
    let _ = writeln!(o, "size {} {}", f1(sc.width), f1(sc.height));
    for l in lines {
        let _ = writeln!(o, "{l}");
    }
    o
}

fn first_diff(got: &str, want: &str) -> String {
    use std::collections::BTreeMap;
    let mut cnt: BTreeMap<&str, i64> = BTreeMap::new();
    for l in got.lines() {
        *cnt.entry(l).or_default() += 1;
    }
    for l in want.lines() {
        *cnt.entry(l).or_default() -= 1;
    }
    let mut out = String::new();
    let mut n = 0;
    for (l, c) in cnt {
        if c != 0 && n < 6 {
            let _ = writeln!(
                out,
                "{} x{}: {l}",
                if c > 0 { "rust only" } else { "python only" },
                c.abs()
            );
            n += 1;
        }
    }
    out
}

/// Python 由来の期待値と比べる設定：旗なし・名前は全部。
fn python_draw() -> rtl2sch::DrawSettings {
    rtl2sch::DrawSettings {
        labels: rtl2sch::LabelMode::None,
        names: rtl2sch::NameMode::Full,
        ..Default::default()
    }
}

#[test]
fn every_shape_of_the_scene_matches_the_python_svg() {
    for (name, top) in GOLDEN_CASES {
        let s = schematic(name, top);
        let got = scene_lines(&s, &s.diagram_with(&python_draw()).scene);
        let want = read(&format!("golden/{name}.none.scene.txt"));
        assert!(
            got == want,
            "{name}: scene differs from the Python SVG (labels none)
{}",
            first_diff(&got, &want)
        );
    }
}

fn check_snapshot(name: &str, text: &str) {
    let path = dir().join("golden").join(name);
    if std::env::var_os("RTL2SCH_BLESS").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let want = read(&format!("golden/{name}"));
    assert!(
        want == text,
        "{name} differs
{}
(RTL2SCH_BLESS=1 で作り直せる)",
        first_diff(text, &want)
    );
}

/// 旗のある図のスナップショット（Rust の出力。上の説明のとおり、Python と突き合わせない）。
#[test]
fn scene_snapshots_with_flags() {
    for (name, top) in GOLDEN_CASES {
        let s = schematic(name, top);
        check_snapshot(&format!("{name}.scene.txt"), &scene_lines(&s, &s.scene()));
    }
    for (name, top) in [("mac_pipe", "mac_pipe"), ("axis_proc", "axis_proc")] {
        let s = schematic(name, top);
        let draw = rtl2sch::DrawSettings { labels: rtl2sch::LabelMode::All, ..Default::default() };
        check_snapshot(
            &format!("{name}.all.scene.txt"),
            &scene_lines(&s, &s.diagram_with(&draw).scene),
        );
    }
}

// ---- 何の絵か ----

/// 図形の「代表の点」（ノードの絵がノードの近くにあることを確かめるのに使う）。
fn anchor_point(shape: &Shape) -> (f64, f64) {
    match shape {
        Shape::Rect { x, y, .. } => (*x, *y),
        Shape::Line { x1, y1, .. } => (*x1, *y1),
        Shape::Circle { cx, cy, .. } => (*cx, *cy),
        Shape::Text { x, y, .. } | Shape::RichText { x, y, .. } => (*x, *y),
        Shape::Path { cmds, .. } => match cmds.first() {
            Some(PathCmd::MoveTo(x, y)) => (*x, *y),
            _ => (f64::NAN, f64::NAN),
        },
    }
}

/// ノードの絵は、そのノードの枠のまわり（名前・ピン名・定数・○ が出る範囲）にある。
#[test]
fn a_shape_that_says_node_i_is_drawn_around_node_i() {
    for (name, top) in ALL_CASES {
        let s = schematic(name, top);
        let d = s.diagram();
        let sc = &d.scene;
        for it in &sc.items {
            let What::Node(i) = &it.what else { continue };
            let g = &d.layout.geoms[*i];
            let (x, y) = (d.routing.x[*i], d.routing.y[*i]);
            let (px, py) = anchor_point(&it.shape);
            let ok =
                px >= x - 60.0 && px <= x + g.w + 20.0 && py >= y - 20.0 && py <= y + g.h + 20.0;
            assert!(
                ok,
                "{name}: {:?} of node {} ({}) is far from the node",
                it.shape, i, s.netlist.nodes[*i].id
            );
        }
    }
}

/// FF・ポートの名前の文字を持つ図形が、その名前のノードをさす。
#[test]
fn the_text_of_a_register_or_port_belongs_to_that_node() {
    for (name, top) in ALL_CASES {
        let s = schematic(name, top);
        let sc = s.scene();
        let mut seen = std::collections::BTreeSet::new();
        for it in &sc.items {
            let (What::Node(i), Shape::Text { text, bold: true, size, anchor: Anchor::Middle, .. }) =
                (&it.what, &it.shape)
            else {
                continue;
            };
            if *size != 11.0 {
                continue;
            }
            let n = &s.netlist.nodes[*i];
            if matches!(n.kind, NodeKind::Ff | NodeKind::In | NodeKind::Out) {
                assert!(
                    text == &n.name || text == &format!("{} ⟲", n.name),
                    "{name}: text {text:?} is attached to node {} named {:?}",
                    i,
                    n.name
                );
                seen.insert(*i);
            }
        }
        // 描いたノードは、名前の文字を 1 つずつ持つ
        for (i, n) in s.netlist.nodes.iter().enumerate() {
            if matches!(n.kind, NodeKind::Ff | NodeKind::In | NodeKind::Out)
                && s.analysis.lane[i].is_some()
            {
                assert!(seen.contains(&i), "{name}: node {} ({}) has no name text", i, n.id);
            }
        }
    }
}

/// 配線の図形（線・分岐点・バスの斜線・文字）が、`Net { src, pin }` のピンから出ている。
#[test]
fn a_wire_shape_says_the_node_and_pin_it_starts_from() {
    for (name, top) in ALL_CASES {
        let s = schematic(name, top);
        let d = s.diagram();
        let mut paths = 0;
        for it in &d.scene.items {
            let What::Net { src, pin } = &it.what else { continue };
            let g = &d.layout.geoms[*src];
            let p = g.pin(pin).unwrap_or_else(|| panic!("{name}: node {src} has no pin {pin}"));
            let start = (d.routing.x[*src] + p.dx, d.routing.y[*src] + p.dy);
            // この（ノード, ピン）のネットの線分の端点
            let net = d
                .routing
                .nets
                .iter()
                .find(|n| n.src == *src && &n.spin == pin)
                .unwrap_or_else(|| panic!("{name}: no net {src}:{pin}"));
            match &it.shape {
                Shape::Path { cmds, .. } => {
                    paths += 1;
                    // 最初の線分は駆動元のピンから始まる
                    assert_eq!(
                        cmds.first(),
                        Some(&PathCmd::MoveTo(start.0, start.1)),
                        "{name}: net {src}:{pin}"
                    );
                }
                Shape::Circle { cx, cy, .. } => assert!(
                    net.segs
                        .iter()
                        .any(|sg| (sg.x1, sg.y1) == (*cx, *cy) || (sg.x2, sg.y2) == (*cx, *cy)),
                    "{name}: junction of net {src}:{pin} is not on its wire"
                ),
                Shape::Line { x1, y1, .. } => {
                    // バスの斜線：ピンの少し右
                    assert_eq!((*x1 - 9.0, *y1 - 5.0), (net.segs[0].x1, net.segs[0].y1), "{name}");
                }
                Shape::Text { x, y, .. } => {
                    assert_eq!((*x - 17.0, *y + 4.0), (net.segs[0].x1, net.segs[0].y1), "{name}")
                }
                other => panic!("{name}: unexpected shape for a net: {other:?}"),
            }
        }
        let wired = d.routing.nets.iter().filter(|n| !n.segs.is_empty()).count();
        assert_eq!(paths, wired, "{name}: one path per net that has a wire");
    }
}

#[test]
fn lane_shapes_name_their_lane() {
    for (name, top) in ALL_CASES {
        let s = schematic(name, top);
        let sc = s.scene();
        for it in &sc.items {
            if let (What::Lane(l), Shape::Text { text, bold, .. }) = (&it.what, &it.shape) {
                assert_eq!(l, text, "{name}");
                assert!(*bold, "{name}: lane names are bold");
            }
        }
        for l in s.layout().lanes {
            assert!(
                sc.items.iter().any(|it| matches!((&it.what, &it.shape), (What::Lane(n), Shape::Text { text, .. }) if *n == l && *text == l)),
                "{name}: lane {l} has no name"
            );
        }
    }
}

/// SVG の `data-` 属性も、図形がさすものと合っている。
#[test]
fn the_svg_data_attributes_point_at_the_right_node_net_and_lane() {
    for (name, top) in ALL_CASES {
        let s = schematic(name, top);
        let d = s.diagram();
        let out = svg::render(&d.scene);
        let mut checked = 0;
        for line in out.lines() {
            // 文字：data-node="i">名前</text>
            if line.starts_with("<text")
                && line.contains("font-weight=\"bold\"")
                && line.contains("data-node=\"")
            {
                let i: usize = line
                    .split("data-node=\"")
                    .nth(1)
                    .and_then(|r| r.split('"').next())
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(usize::MAX);
                let text =
                    line.split('>').nth(1).and_then(|r| r.split("</text").next()).unwrap_or("");
                let n = &s.netlist.nodes[i];
                if matches!(n.kind, NodeKind::Ff | NodeKind::In | NodeKind::Out)
                    && line.contains("font-size=\"11\"")
                {
                    let want = svg::escape(&n.name);
                    assert!(
                        text == want || text == format!("{want} ⟲"),
                        "{name}: data-node {i} on text {text:?}"
                    );
                    checked += 1;
                }
            }
            // 配線：data-net="src:pin"。最初の M がそのピンの位置
            if line.starts_with("<path d=\"M")
                && line.contains("data-net=\"")
                && !line.contains("data-flag")
            {
                let key = line
                    .split("data-net=\"")
                    .nth(1)
                    .and_then(|r| r.split('"').next())
                    .unwrap_or("");
                let (src, pin) = key.split_once(':').unwrap_or(("", ""));
                let src: usize = src.parse().unwrap_or(usize::MAX);
                let g = &d.layout.geoms[src];
                let p = g.pin(pin).unwrap_or_else(|| panic!("{name}: data-net {key}"));
                let want = format!(
                    "d=\"M{},{} ",
                    svg::num(d.routing.x[src] + p.dx),
                    svg::num(d.routing.y[src] + p.dy)
                );
                assert!(line.contains(&want), "{name}: {line} should start at {want}");
                checked += 1;
            }
            // レーン：data-lane="名前"。文字ならその名前
            if line.starts_with("<text") && line.contains("data-lane=\"") {
                let l = line
                    .split("data-lane=\"")
                    .nth(1)
                    .and_then(|r| r.split('"').next())
                    .unwrap_or("");
                assert!(line.contains(&format!(">{l}</text>")), "{name}: {line}");
                checked += 1;
            }
        }
        assert!(checked > 10, "{name}: only {checked} attributes checked");
    }
}
