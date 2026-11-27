//! 設計書（rtl2doc）が使う入口：並びだけ替えた Schematic・図で使う名前・縮めた旗の `<title>`・FSM の入力の名前。Yosys は使わない。

use rtl2sch::netlist::{Bit, CellOp, InPin, Netlist, Node, NodeKind, OutPin, PinKind, Side};
use rtl2sch::scene::{Shape, What};
use rtl2sch::{DrawSettings, NameMode, Options, Schematic, from_netlist, netlist_from_json};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name),
    )
    .expect("fixture")
    .replace("\r\n", "\n")
}

fn axis() -> Schematic {
    let nl = netlist_from_json(
        &fixture("axis_proc.netlist.json"),
        &fixture("axis_proc.netlist.json.pre"),
        "axis_proc",
    )
    .unwrap();
    from_netlist(nl, Options { top: "axis_proc".into(), ..Options::default() })
}

#[test]
fn with_order_rebuilds_only_the_lane_order() {
    let s = axis();
    let base = s.lanes();
    assert_ne!(base[0], "u_ctrl");
    let o = s.with_order(&["u_ctrl".to_string(), "u_fifo".to_string(), "nothing".to_string()]);
    assert_eq!(&o.lanes()[..2], ["u_ctrl", "u_fifo"]);
    let mut a = o.lanes();
    let mut b = base.clone();
    a.sort();
    b.sort();
    assert_eq!(a, b, "機能の集合は同じ（知らない名前は増やさない）");
    // 解析・名前は同じ。元は変わらない
    assert_eq!(s.lanes(), base);
    assert_eq!(o.analysis.max_stage, s.analysis.max_stage);
    assert_eq!(o.options.order.len(), 3);
}

#[test]
fn a_lane_diagram_tells_which_names_it_draws() {
    let s = axis();
    let lane = "u_dp".to_string();
    let short = s.diagram_of_lanes(std::slice::from_ref(&lane), &DrawSettings::default()).unwrap();
    let full = s
        .diagram_of_lanes(
            std::slice::from_ref(&lane),
            &DrawSettings { names: NameMode::Full, ..Default::default() },
        )
        .unwrap();
    assert_eq!(short.shown_name("u_dp.mul_r"), "mul_r");
    assert_eq!(full.shown_name("u_dp.mul_r"), "u_dp.mul_r");
    // 図に出る FF の名前の文字と同じ
    let texts = |d: &rtl2sch::Diagram| -> Vec<String> {
        d.scene
            .items
            .iter()
            .filter_map(|i| {
                if let Shape::Text { text, .. } = &i.shape { Some(text.clone()) } else { None }
            })
            .collect()
    };
    assert!(
        texts(&short).iter().any(|t| t == "mul_r")
            && texts(&full).iter().any(|t| t == "u_dp.mul_r")
    );
    // 範囲の外の名前は、そのまま
    assert_eq!(short.shown_name("u_fifo.wp"), "u_fifo.wp");
}

fn pin(name: &str, bits: Vec<Bit>) -> InPin {
    InPin {
        name: name.into(),
        bits,
        side: Side::Left,
        label: String::new(),
        inverted: false,
        kind: PinKind::Data,
    }
}

/// 入力 n 個 → それぞれ別の名前の FF → 1 つの FF の D に連結（1 ビットずつ）。
fn wide_concat(parts: usize) -> Schematic {
    let mut nodes: Vec<Node> = Vec::new();
    let mut qs: Vec<Bit> = Vec::new();
    // 入力 d → 各 FF（r0..）→ ここでは別の機能（レーン）の FF に連結で渡す
    let mut d = Node::new("in:d", NodeKind::In, "d");
    d.outs.push(OutPin { name: "Y".into(), bits: vec![Bit::Net(1)], label: None });
    nodes.push(d);
    for k in 0..parts {
        let mut ff = Node::new(format!("$dff${k}"), NodeKind::Ff, format!("u_a.r{k}"));
        ff.owner = "u_a".into();
        ff.ins.push(pin("D", vec![Bit::Net(1)]));
        ff.outs.push(OutPin {
            name: "Q".into(),
            bits: vec![Bit::Net(100 + k as u64)],
            label: None,
        });
        qs.push(Bit::Net(100 + k as u64));
        nodes.push(ff);
    }
    let mut sink = Node::new("$dff$sink", NodeKind::Ff, "u_b.sink");
    sink.owner = "u_b".into();
    sink.ins.push(pin("D", qs));
    sink.outs.push(OutPin { name: "Q".into(), bits: vec![Bit::Net(9999)], label: None });
    nodes.push(sink);
    let mut out = Node::new("out:o", NodeKind::Out, "o");
    out.ins.push(pin("A", vec![Bit::Net(9999)]));
    nodes.push(out);
    let _ = CellOp::Not;
    from_netlist(Netlist::new("cat", nodes), Options { top: "cat".into(), ..Options::default() })
}

#[test]
fn a_long_concatenation_flag_is_shortened_and_its_title_has_every_name() {
    let s = wide_concat(14);
    let d = s.diagram_with(&DrawSettings {
        labels: rtl2sch::LabelMode::All,
        names: NameMode::Full,
        ..Default::default()
    });
    let flags: Vec<(&What, String)> = d
        .scene
        .items
        .iter()
        .filter_map(|i| match (&i.what, &i.shape) {
            (w @ What::Flag { title: Some(_), .. }, Shape::Text { text, .. }) => {
                Some((w, text.clone()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(flags.len(), 1, "縮めた旗が 1 つ");
    let (what, text) = &flags[0];
    assert!(text.starts_with("{") && text.contains("…+11}") && text.ends_with("[14]"), "{text}");
    let What::Flag { title: Some(full), .. } = what else { unreachable!() };
    for k in 0..14 {
        assert!(full.contains(&format!("u_a.r{k}")), "{full}");
    }
    // SVG：旗の文字と形に `<title>`（ポインタを置くと出る）。縮めていない旗には付けない
    let svg = rtl2sch::render::svg::render(&d.scene);
    assert!(svg.contains("<title>{") && svg.contains("u_a.r13"), "{svg}");
    assert!(svg.matches("<title>").count() >= 2);
}
