//! 深い組み合わせの鎖を多くの FF が共有する設計でも、設計書が数秒で作れること（2 乗の時間にならない）。
//! 回路は合成する（入力 → NOT を N 段 → M 個の FF が鎖の末尾を D と CE に受ける → 出力）。Yosys は使わない。

use std::time::Instant;

use rtl2doc::{DocOptions, DotMode, Rules, build_document};
use rtl2sch::netlist::{Bit, CellOp, InPin, Netlist, Node, NodeKind, OutPin, PinKind, Side};
use rtl2sch::{Options, from_netlist};

fn pin_in(name: &str, bits: Vec<Bit>, kind: PinKind, label: &str) -> InPin {
    InPin { name: name.into(), bits, side: Side::Left, label: label.into(), inverted: false, kind }
}

fn synthetic(chain: usize, ffs: usize) -> Netlist {
    let mut nodes: Vec<Node> = Vec::new();
    let mut input = Node::new("in:a", NodeKind::In, "a");
    input.outs.push(OutPin { name: "Y".into(), bits: vec![Bit::Net(1)], label: None });
    nodes.push(input);
    // 鎖：ネット k → ネット k+1
    for k in 0..chain {
        let mut c = Node::new(format!("$not${k}"), NodeKind::Comb, format!("$not${k}"));
        c.op = Some(CellOp::Not);
        c.ins.push(pin_in("A", vec![Bit::Net(1 + k as u64)], PinKind::Data, ""));
        c.outs.push(OutPin { name: "Y".into(), bits: vec![Bit::Net(2 + k as u64)], label: None });
        nodes.push(c);
    }
    let tail = Bit::Net(1 + chain as u64);
    for f in 0..ffs {
        let mut ff = Node::new(format!("$dff${f}"), NodeKind::Ff, format!("r{f}"));
        ff.ins.push(pin_in("D", vec![tail], PinKind::Data, "D"));
        ff.ins.push(pin_in("EN", vec![tail], PinKind::Control, "CE"));
        ff.outs.push(OutPin {
            name: "Q".into(),
            bits: vec![Bit::Net(10_000_000 + f as u64)],
            label: None,
        });
        nodes.push(ff);
        let mut out = Node::new(format!("out:o{f}"), NodeKind::Out, format!("o{f}"));
        out.ins.push(pin_in("A", vec![Bit::Net(10_000_000 + f as u64)], PinKind::Data, ""));
        nodes.push(out);
    }
    Netlist::new("deep", nodes)
}

#[test]
fn deep_shared_chain_is_not_quadratic() {
    let (chain, ffs) = (4000, 1500);
    let sch =
        from_netlist(synthetic(chain, ffs), Options { top: "deep".into(), ..Default::default() });
    let t = Instant::now();
    let doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions { dot: DotMode::Off, ..Default::default() },
    );
    let el = t.elapsed();
    assert!(doc.index_md.contains("## レイテンシ"));
    // 1500 × 4000 = 600 万回の訪問を数回するだけで済むこと（目安は 5 秒。デバッグビルドでも通る余裕を見てある）
    assert!(el.as_secs_f64() < 20.0, "遅すぎる: {el:?}");
    eprintln!("deep chain ({chain} 段 × FF {ffs}): {el:?}");
}

/// 入力ポート `ins` 個 → XOR の鎖 → FF k が、それより前の全部の FF（と全部の入力）にデータで依存する形
/// （`s_{k+1} = s_k ^ Q_k`、FF k の D は `s_k`）。「前の全部の FF」の依存が 2 乗に増える形と、入力ポートが多い形の両方。
fn prefix_dependent(ffs: usize, ins: usize, outs: usize) -> Netlist {
    let mut nodes: Vec<Node> = Vec::new();
    let mut next_net = 1u64;
    let mut fresh = || {
        next_net += 1;
        next_net - 1
    };
    let mut a_nets = Vec::new();
    for j in 0..ins {
        let n = fresh();
        let mut input = Node::new(format!("in:a{j}"), NodeKind::In, format!("a{j}"));
        input.outs.push(OutPin { name: "Y".into(), bits: vec![Bit::Net(n)], label: None });
        nodes.push(input);
        a_nets.push(n);
    }
    let xor = |nodes: &mut Vec<Node>, name: String, a: u64, b: u64, y: u64| {
        let mut c = Node::new(name.clone(), NodeKind::Comb, name);
        c.op = Some(CellOp::Xor);
        c.ins.push(pin_in("A", vec![Bit::Net(a)], PinKind::Data, ""));
        c.ins.push(pin_in("B", vec![Bit::Net(b)], PinKind::Data, ""));
        c.outs.push(OutPin { name: "Y".into(), bits: vec![Bit::Net(y)], label: None });
        nodes.push(c);
    };
    let mut s = a_nets[0];
    for (j, &a) in a_nets.iter().enumerate().skip(1) {
        let y = fresh();
        xor(&mut nodes, format!("$xin${j}"), s, a, y);
        s = y;
    }
    let mut last_q = s;
    for k in 0..ffs {
        let q = fresh();
        let mut ff = Node::new(format!("$dff${k}"), NodeKind::Ff, format!("r{k}"));
        ff.ins.push(pin_in("D", vec![Bit::Net(s)], PinKind::Data, "D"));
        ff.outs.push(OutPin { name: "Q".into(), bits: vec![Bit::Net(q)], label: None });
        nodes.push(ff);
        let y = fresh();
        xor(&mut nodes, format!("$xff${k}"), s, q, y);
        s = y;
        last_q = q;
    }
    for o in 0..outs {
        let mut out = Node::new(format!("out:o{o}"), NodeKind::Out, format!("o{o}"));
        out.ins.push(pin_in("A", vec![Bit::Net(last_q)], PinKind::Data, ""));
        nodes.push(out);
    }
    Netlist::new("pref", nodes)
}

#[test]
fn prefix_dependence_with_many_inputs_is_fast_and_the_latency_is_right() {
    // 入力が 256 を超える（レイテンシの計算は入力ポートを 256 個ずつの組に分ける）
    let (ffs, ins, outs) = (150, 300, 3);
    let sch = from_netlist(
        prefix_dependent(ffs, ins, outs),
        Options { top: "pref".into(), ..Default::default() },
    );
    let t = Instant::now();
    let doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions { dot: DotMode::Off, ..Default::default() },
    );
    let el = t.elapsed();
    assert!(el.as_secs_f64() < 20.0, "遅すぎる: {el:?}");
    eprintln!("prefix (FF {ffs}, 入力 {ins}): {el:?}");
    // どの入力から出力へも、通る FF は ffs 個（k 番目の FF は、前の FF の出力を通って 1 つずつ遅れる）
    let latency =
        doc.index_md.split("## レイテンシ").nth(1).unwrap().split("\n## ").next().unwrap();
    let rows: Vec<&str> = latency.lines().filter(|l| l.starts_with("| a")).collect();
    assert_eq!(rows.len(), ins * outs, "入力 × 出力の行");
    assert!(
        rows.iter().all(|r| r.ends_with(&format!("| {ffs} |"))),
        "{:?}",
        rows.iter().find(|r| !r.ends_with(&format!("| {ffs} |")))
    );
    assert!(rows.contains(&"| a299 | o2 | 150 |"));
}
