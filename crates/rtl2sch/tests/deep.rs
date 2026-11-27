//! 深い・長い入力でスタックがあふれないこと。Yosys は使わない（JSON を試験の中で作る）。
//!
//! 強連結成分の再帰（petgraph の `tarjan_scc`）は、一直線に 8000 段ほど続くとスタックがあふれて、プロセスごと落ちた
//! （panic ではないので拾えない）。試験のスレッドのスタックは既定の 2 MB と小さいので、ここで通れば、
//! ライブラリを小さいスタックのスレッドから呼んでも落ちない。
//! 前は落ちた大きさ：組み合わせの直列（行き先側が先に並ぶ）5 万・10 万、後ろ向きの辺が多い乱数 2 万、FF の直列 5 万。

use serde_json::{Map, Value, json};

use rtl2sch::{Options, from_netlist, netlist_from_json};

const DFF: [(&str, &str); 3] = [("CLK", "input"), ("D", "input"), ("Q", "output")];

fn cell(ty: &str, dirs: &[(&str, &str)], conn: Vec<(&str, Vec<usize>)>) -> Value {
    let d: Map<String, Value> = dirs.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    let c: Map<String, Value> = conn.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
    json!({"type": ty, "parameters": {}, "attributes": {}, "port_directions": d, "connections": c})
}

fn module(cells: Vec<(String, Value)>, last: usize) -> (String, String) {
    let ports = json!({
        "clk": {"direction": "input", "bits": [2]},
        "i": {"direction": "input", "bits": [3]},
        "o": {"direction": "output", "bits": [last]},
    });
    let cells: Map<String, Value> = cells.into_iter().collect();
    let main = json!({"modules": {"top": {"ports": ports, "cells": cells, "netnames": {}}}});
    let pre = json!({"modules": {"top": {"ports": ports, "cells": {}, "netnames": {}}}});
    (main.to_string(), pre.to_string())
}

fn analyse(main: &str, pre: &str) -> rtl2sch::Schematic {
    let nl = netlist_from_json(main, pre, "top").expect("netlist");
    from_netlist(nl, Options { top: "top".into(), ..Options::default() })
}

/// FF の間に `$not` が n 個。セルは「行き先側が先」の並び（逆順）か、順に並べる。
fn not_chain(n: usize, reversed: bool) -> (String, String) {
    let nets = |k: usize| 4 + k; // nets(0) = ffa の Q、nets(k + 1) = k 番目の not の出力
    let mut cells = vec![(
        "ffa".to_string(),
        cell("$dff", &DFF, vec![("CLK", vec![2]), ("D", vec![3]), ("Q", vec![nets(0)])]),
    )];
    for k in 0..n {
        cells.push((
            format!("n{k}"),
            cell(
                "$not",
                &[("A", "input"), ("Y", "output")],
                vec![("A", vec![nets(k)]), ("Y", vec![nets(k + 1)])],
            ),
        ));
    }
    cells.push((
        "ffb".to_string(),
        cell("$dff", &DFF, vec![("CLK", vec![2]), ("D", vec![nets(n)]), ("Q", vec![nets(n + 1)])]),
    ));
    if reversed {
        cells.reverse();
    }
    module(cells, nets(n + 1))
}

#[test]
fn a_long_chain_of_gates_listed_sink_first_does_not_overflow_the_stack() {
    for n in [50_000, 100_000] {
        let (m, p) = not_chain(n, true);
        let s = analyse(&m, &p);
        let rows = s.stage_rows();
        let stages: Vec<u32> = rows.iter().map(|r| r.stage).collect();
        assert_eq!(stages, vec![1, 2], "n = {n}");
    }
}

#[test]
fn the_same_chain_listed_in_order_gives_the_same_answer() {
    let (m, p) = not_chain(50_000, false);
    let (m2, p2) = not_chain(50_000, true);
    assert_eq!(analyse(&m, &p).stage_table(), analyse(&m2, &p2).stage_table());
}

#[test]
fn a_long_chain_of_flip_flops_does_not_overflow_the_stack() {
    let n = 50_000;
    let q = |k: usize| 4 + k;
    let mut cells = Vec::new();
    let mut prev = 3;
    for k in 0..n {
        cells.push((
            format!("f{k}"),
            cell("$dff", &DFF, vec![("CLK", vec![2]), ("D", vec![prev]), ("Q", vec![q(k)])]),
        ));
        prev = q(k);
    }
    cells.reverse();
    let (m, p) = module(cells, q(n - 1));
    let s = analyse(&m, &p);
    assert_eq!(s.analysis.max_stage as usize, n);
}

/// 組み合わせの入力が、後ろのセルの出力（後ろ向きの辺）を多く指す乱数のネットリスト 2 万セル。
#[test]
fn a_random_netlist_with_many_backward_edges_does_not_overflow_the_stack() {
    let n = 20_000;
    let mut state = 12345u64;
    let mut next = move |m: usize| {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((state >> 33) as usize) % m
    };
    let y = |k: usize| 100 + k;
    let mut cells = vec![(
        "ff".to_string(),
        cell("$dff", &DFF, vec![("CLK", vec![2]), ("D", vec![y(n - 1)]), ("Q", vec![4])]),
    )];
    for k in 0..n {
        // 半分は後ろのセル（後ろ向きの辺）を指す。直前のセルを指す辺で、長い連なりもできる
        let a = if k + 1 < n && next(2) == 0 {
            y(k + 1 + next((n - k - 1).min(50)))
        } else if k > 0 {
            y(k - 1)
        } else {
            4
        };
        cells.push((
            format!("c{k}"),
            cell(
                "$not",
                &[("A", "input"), ("Y", "output")],
                vec![("A", vec![a]), ("Y", vec![y(k)])],
            ),
        ));
    }
    let (m, p) = module(cells, 4);
    let s = analyse(&m, &p);
    assert!(s.analysis.max_stage >= 1);
}
