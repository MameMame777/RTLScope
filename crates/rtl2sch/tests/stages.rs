//! 段数表のゴールデンと、⟲・レーン・メモリの確かめ。
//!
//! fixtures の `*.netlist.json` と `*.netlist.json.pre` は、手元の Yosys 0.66
//! （`Yosys 0.66 (git sha1 7f8fdfd8d7bc08c749a2a969388d3425d4f369d5, x86_64-w64-mingw32-g++ 16.1.0 …)`）で
//! 仕様書 §3 のスクリプトを、このフォルダから相対パスで回して作った。JSON に利用者のフォルダ名が入らない。
//! `axis_proc.yosys071.netlist.json` は Python 版が使った YoWASP の Yosys 0.71 の出力（zip の `t.json`）で、
//! 0.66 と 0.71 の差が段数表に出ないことを確かめるのに使う。
//!
//! 期待値（`golden/*.stages.txt`）は仕様書 §7 の表と zip の `out/axis_proc.report.txt` から手で作った。
//! Rust 版の出力を写したものではない。

use std::path::{Path, PathBuf};

use rtl2sch::netlist::{CellOp, NodeKind};
use rtl2sch::{Frontend, Options, Schematic, YosysFrontend, from_netlist, netlist_from_json};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// 改行コードの違い（git の autocrlf）で落ちないようにそろえる。
fn norm(s: &str) -> String {
    s.replace("\r\n", "\n")
}

fn from_fixtures(name: &str, top: &str) -> Schematic {
    let main = read(&format!("fixtures/{name}.netlist.json"));
    let pre = read(&format!("fixtures/{name}.netlist.json.pre"));
    let nl = netlist_from_json(&main, &pre, top).expect("fixture netlist");
    from_netlist(
        nl,
        Options {
            top: top.to_string(),
            order: vec![],
            ..Options::default()
        },
    )
}

fn node_index(s: &Schematic, name: &str) -> usize {
    s.netlist
        .nodes
        .iter()
        .position(|n| n.kind.is_state() && n.name == name)
        .unwrap_or_else(|| panic!("no state node named {name}"))
}

fn is_loop(s: &Schematic, name: &str) -> bool {
    s.analysis.looped[node_index(s, name)]
}

// ---- 試験 1：Yosys 無しで、JSON から段数表 ----

#[test]
fn mac_pipe_stage_table_matches_the_golden() {
    let s = from_fixtures("mac_pipe", "mac_pipe");
    assert_eq!(s.stage_table(), norm(&read("golden/mac_pipe.stages.txt")));
}

#[test]
fn axis_proc_stage_table_matches_the_golden() {
    let s = from_fixtures("axis_proc", "axis_proc");
    assert_eq!(s.stage_table(), norm(&read("golden/axis_proc.stages.txt")));
}

/// Yosys 0.71（Python 版の出力）の JSON でも同じ段数表になる。
#[test]
fn axis_proc_stage_table_is_the_same_for_yosys_071() {
    let main = read("fixtures/axis_proc.yosys071.netlist.json");
    let pre = read("fixtures/axis_proc.netlist.json.pre");
    let nl = netlist_from_json(&main, &pre, "axis_proc").expect("0.71 netlist");
    let s = from_netlist(nl, Options::default());
    assert_eq!(s.stage_table(), norm(&read("golden/axis_proc.stages.txt")));
}

// ---- 試験 2：Yosys を通す ----

fn yosys_or_skip() -> Option<YosysFrontend> {
    if rtl2sch::frontend::yosys::locate(None).is_none() {
        eprintln!("skipping: yosys not found (set RTL2SCH_YOSYS or put yosys on PATH)");
        return None;
    }
    Some(YosysFrontend {
        yosys: None,
        // 出力は target の下に置く
        json_path: Some(PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rtl2sch-e2e")),
        ..Default::default()
    })
}

fn end_to_end(name: &str, top: &str, golden: &str) {
    let Some(mut fe) = yosys_or_skip() else {
        return;
    };
    fe.json_path = Some(
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("rtl2sch-e2e")
            .join(format!("{name}.netlist.json")),
    );
    let sv = dir().join(format!("fixtures/{name}.sv"));
    let s = rtl2sch::build(
        &fe as &dyn Frontend,
        &[sv],
        Options {
            top: top.to_string(),
            order: vec![],
            ..Options::default()
        },
    )
    .expect("yosys run");
    assert_eq!(s.stage_table(), norm(&read(golden)));
}

#[test]
fn mac_pipe_end_to_end_with_yosys() {
    end_to_end("mac_pipe", "mac_pipe", "golden/mac_pipe.stages.txt");
}

#[test]
fn axis_proc_end_to_end_with_yosys() {
    end_to_end("axis_proc", "axis_proc", "golden/axis_proc.stages.txt");
}

// ---- 試験 3：⟲ ----

#[test]
fn loops_are_marked_only_where_they_exist_in_mac_pipe() {
    let s = from_fixtures("mac_pipe", "mac_pipe");
    for name in ["acc_r", "cnt"] {
        assert!(is_loop(&s, name), "{name} should carry the loop mark");
    }
    for name in ["a_r", "b_r", "u_mul.prod_r", "out_r", "ov_r", "v1", "v2", "v3", "state"] {
        assert!(!is_loop(&s, name), "{name} should not carry the loop mark");
    }
}

#[test]
fn loops_are_marked_only_where_they_exist_in_axis_proc() {
    let s = from_fixtures("axis_proc", "axis_proc");
    for name in ["u_fifo.wp", "u_fifo.rp", "u_ctrl.pkt_cnt"] {
        assert!(is_loop(&s, name), "{name} should carry the loop mark");
    }
    for name in [
        "u_slice.data_r",
        "u_slice.last_r",
        "u_slice.valid_r",
        "u_dp.mul_r",
        "u_dp.add_r",
        "u_dp.sat_r",
        "u_dp.l_r[0]",
        "u_dp.v_r[2]",
        "u_fifo.mem",
        "u_ctrl.st",
    ] {
        assert!(!is_loop(&s, name), "{name} should not carry the loop mark");
    }
}

// ---- 試験 4：full 判定とメモリ ----

#[test]
fn the_full_check_belongs_to_the_fifo_lane() {
    let s = from_fixtures("axis_proc", "axis_proc");
    // full = (wp[AW-1:0] == rp[AW-1:0]) && (wp[AW] != rp[AW])：u_fifo の中に書かれた ==・!=・AND
    let mut found = Vec::new();
    for (i, n) in s.netlist.nodes.iter().enumerate() {
        if n.kind != NodeKind::Comb || n.written_in.as_deref() != Some("u_fifo") {
            continue;
        }
        if matches!(n.op, Some(CellOp::Eq | CellOp::Ne | CellOp::LogicAnd)) {
            assert_eq!(
                s.analysis.lane[i].as_deref(),
                Some("u_fifo"),
                "{} ({:?}) is in the wrong lane",
                n.id,
                n.op
            );
            found.push(n.op.clone());
        }
    }
    assert!(found.contains(&Some(CellOp::Eq)), "no == in u_fifo: {found:?}");
    assert!(found.contains(&Some(CellOp::Ne)), "no != in u_fifo: {found:?}");
    assert!(found.contains(&Some(CellOp::LogicAnd)), "no AND in u_fifo: {found:?}");
}

#[test]
fn the_fifo_memory_is_16_by_17_with_asynchronous_read() {
    let s = from_fixtures("axis_proc", "axis_proc");
    let i = node_index(&s, "u_fifo.mem");
    let node = &s.netlist.nodes[i];
    assert_eq!(node.kind, NodeKind::Mem);
    let mem = node.mem.as_ref().expect("mem info");
    assert_eq!((mem.depth, mem.width, mem.sync_read), (16, 17, false));
    // 非同期読み出しなので、段数の増分は 1（アドレスの wp・rp は 1 段）
    assert_eq!(s.analysis.stage[i], 5);
}

#[test]
fn the_fsm_nodes_carry_the_decoded_states_with_their_enum_names() {
    let s = from_fixtures("mac_pipe", "mac_pipe");
    let n = &s.netlist.nodes[node_index(&s, "state")];
    assert_eq!(n.kind, NodeKind::Fsm);
    let info = n.fsm_info.as_ref().expect("fsm info");
    assert!(!info.transitions.is_empty());
    let names: Vec<&str> = info.states.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names.len(), 3, "{names:?}");
    for want in ["IDLE", "RUN", "DONE"] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
}

// ---- 単体：レジスタ名・シフトレジスタ ----

#[test]
fn the_register_called_sat_r_is_not_named_after_a_port_of_the_fifo() {
    let s = from_fixtures("axis_proc", "axis_proc");
    let names: Vec<&str> = s
        .netlist
        .nodes
        .iter()
        .filter(|n| n.kind.is_state())
        .map(|n| n.name.as_str())
        .collect();
    assert!(names.contains(&"u_dp.sat_r"), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("wr_data")), "{names:?}");
}

#[test]
fn shift_registers_are_split_one_bit_per_stage() {
    let s = from_fixtures("axis_proc", "axis_proc");
    for (name, stage) in [
        ("u_dp.l_r[0]", 2),
        ("u_dp.l_r[1]", 3),
        ("u_dp.l_r[2]", 4),
        ("u_dp.v_r[0]", 2),
        ("u_dp.v_r[1]", 3),
        ("u_dp.v_r[2]", 4),
    ] {
        assert_eq!(s.analysis.stage[node_index(&s, name)], stage, "{name}");
    }
}

#[test]
fn the_unconnected_clock_port_is_not_drawn() {
    let s = from_fixtures("mac_pipe", "mac_pipe");
    for (i, n) in s.netlist.nodes.iter().enumerate() {
        if n.kind == NodeKind::In && n.name == "clk" {
            assert_eq!(s.analysis.lane[i], None);
        }
    }
}

// ---- 全ノードの領域・深さ・段数・⟲・レーン ----
//
// 配置はこれらの値に乗る。段数表（FF だけ）では見えない、組み合わせセルの領域・深さと
// 入力ポートのレーンを、全ノードの 1 行ずつのテキストで比べる。
//
// 期待値（`golden/*.nodes.txt`）は、移植元の Python 版から `golden/make_nodes_golden.py` で作った。
// Rust 版の出力は写していない。各行は `id kind name zone depth stage loop lane`（無い値は -）。
// レーンだけは、Rust 版が仕様書 §5.5（Python 版）と違い、ノードの持ち主のレーンに置く（依頼者が 2026-11-22 に決めた）ので、
// Python 側の `assign_lanes` の代わりに、同じ規則を独立に書いた `golden/owner_lanes.py` を使って作った（axis_proc の 2 ノードだけが変わる）。
//
// 2 例が踏まない規則のために、`fixtures/cases/c1.sv`〜`c4.sv`（Yosys 0.66 で回した JSON が `c1〜c4.netlist.json`）を足した。
//  - c1：組み合わせループ（x と y）・同期読み出しメモリ（段数の増分 2）・リセット値つきシフトレジスタ・
//        3 段の入れ子・func 付きレジスタと入力ポートの票・入力ポートが出力ポートへ直結
//  - c2：同じ機能が同点になる票・複数の FF に使われる組み合わせセル・FSM
//  - c3：非同期セット/リセット・pmux・ラッチ
//  - c4：入力ポートの票の重み（data = 2、control = 1）。en は control で ctl へ・data で dat へつながり、en2 はその逆
//
// c3 のラッチ（`$dlatch`）だけは Python 版と違う。仕様書 §4.2 は「型名に ff を含む」ものだけを FF とし、
// 依頼者も 2026-11-22 に「ラッチは FF ではない」と決めた。Python 版はラッチを FF にするが、Rust 版のラッチは
// 組み合わせ側の「その他」のノードになる。そのため `c3.nodes.txt` のラッチの行だけは Python 版の出力ではなく、
// 仕様書どおりに手で直した：kind=comb・name=セル名・領域 1（ASAP=1: 入力 a と clk、ALAP=出力側の 2 の小さい方）・
// 深さ 1・stage と loop は無し・レーンは top（後段の FF も前段の FF も無い）。ほかの行は Python 版のまま。

fn kind_str(k: NodeKind) -> &'static str {
    match k {
        NodeKind::In => "in",
        NodeKind::Out => "out",
        NodeKind::Comb => "comb",
        NodeKind::Ff | NodeKind::Fsm | NodeKind::Mem => "ff",
    }
}

fn node_lines(s: &Schematic) -> String {
    let a = &s.analysis;
    let mut out = format!("S={} OUTZ={}
", a.max_stage, a.out_zone);
    for (i, n) in s.netlist.nodes.iter().enumerate() {
        let depth = if n.kind == NodeKind::Comb {
            a.depth[i].to_string()
        } else {
            "-".to_string()
        };
        let (stage, looped) = if n.kind.is_state() {
            (a.stage[i].to_string(), u8::from(a.looped[i]).to_string())
        } else {
            ("-".to_string(), "-".to_string())
        };
        out.push_str(&format!(
            "{}	{}	{}	{}	{}	{}	{}	{}
",
            n.id,
            kind_str(n.kind),
            n.name,
            a.zone[i],
            depth,
            stage,
            looped,
            a.lane[i].as_deref().unwrap_or("-")
        ));
    }
    out
}

fn check_nodes(name: &str, top: &str) {
    let s = from_fixtures(name, top);
    assert_eq!(node_lines(&s), norm(&read(&format!("golden/{name}.nodes.txt"))));
}

#[test]
fn every_node_of_mac_pipe_matches_the_python_values() {
    check_nodes("mac_pipe", "mac_pipe");
}

#[test]
fn every_node_of_axis_proc_matches_the_python_values() {
    check_nodes("axis_proc", "axis_proc");
}

/// 組み合わせループ・同期読み出しメモリ・シフトレジスタのリセット値・入れ子・入力ポートの票・入力→出力の直結。
#[test]
fn every_node_of_case_c1_matches_the_python_values() {
    check_nodes("c1", "top");
}

#[test]
fn every_node_of_case_c2_matches_the_python_values() {
    check_nodes("c2", "top2");
}

/// ラッチの行だけ仕様書どおり（上のコメント）。
#[test]
fn every_node_of_case_c3_matches_the_python_values_except_the_latch() {
    check_nodes("c3", "top3");
}

/// 同期読み出しメモリは段数の増分が 2（c1 の mem は、アドレスを作る FF の次の次）。
#[test]
fn a_synchronous_read_memory_adds_two_stages() {
    let s = from_fixtures("c1", "top");
    let i = node_index(&s, "mem");
    assert!(s.netlist.nodes[i].sync_read());
    // アドレス（raddr）と書き込みデータ（a）は入力ポートだけから来るので前段は 0。増分 2 で段 2
    assert_eq!(s.analysis.stage[i], 2);
}

/// 入力ポートのレーンは、接続先のレーンの重み付き多数決（data = 2、control = 1）。
/// c5：XNOR・reduce 系・減算・符号反転・シフト（その他の箱）・大小比較・pmux・SET と ALOAD のピンを持つ FF。
#[test]
fn every_node_of_case_c5_matches_the_python_values() {
    check_nodes("c5", "top5");
}

#[test]
fn every_node_of_case_c4_matches_the_python_values() {
    check_nodes("c4", "top4");
}

/// c6・c7：FSM の入力が式になるもの・状態が 5 つのもの・FSM が 2 つのもの。
#[test]
fn every_node_of_case_c6_matches_the_python_values() {
    check_nodes("c6", "top6");
}

#[test]
fn every_node_of_case_c7_matches_the_python_values() {
    check_nodes("c7", "top7");
}

// ---- 元のコードの位置（src） ----

/// `ファイル:行.列-行.列` を、元の `.sv` の行番号と、その範囲の文字列にする（列は 1 始まり、終わりは含まない）。
fn src_text(sv: &str, src: &str) -> (usize, String) {
    let (file, range) = src.rsplit_once(':').expect("file:range");
    assert_eq!(file, sv, "src is kept as Yosys wrote it (relative path)");
    let (from, to) = range.split_once('-').expect("from-to");
    let (l1, c1) = from.split_once('.').expect("line.col");
    let (l2, c2) = to.split_once('.').expect("line.col");
    assert_eq!(l1, l2, "single-line range");
    let line: usize = l1.parse().expect("line");
    let (c1, c2): (usize, usize) = (c1.parse().expect("col"), c2.parse().expect("col"));
    let text = read(&format!("fixtures/{sv}"));
    let l = text.lines().nth(line - 1).expect("line exists");
    (line, l.chars().skip(c1 - 1).take(c2 - c1).collect())
}

fn node_src(s: &Schematic, pred: impl Fn(&rtl2sch::netlist::Node) -> bool) -> String {
    s.netlist
        .nodes
        .iter()
        .find(|n| pred(n))
        .and_then(|n| n.src.clone())
        .expect("node with src")
}

#[test]
fn nodes_point_at_the_right_lines_of_the_source() {
    let s = from_fixtures("mac_pipe", "mac_pipe");
    // FF：名前に選んだネットの宣言（`(* func = "acc" *) logic [..] acc_r;` の 60 行目）
    let acc = node_src(&s, |n| n.name == "acc_r");
    assert_eq!(src_text("mac_pipe.sv", &acc), (60, "acc_r".to_string()));
    // サブモジュール内のレジスタ（flatten 後も、宣言の 9 行目）
    let prod = node_src(&s, |n| n.name == "u_mul.prod_r");
    assert_eq!(src_text("mac_pipe.sv", &prod), (9, "prod_r".to_string()));
    // 組み合わせセル：`acc_r <= acc_r + prod;` の加算（63 行目）
    let add = node_src(&s, |n| n.op == Some(CellOp::Add) && n.src.as_deref().is_some_and(|x| x.contains(":63.")));
    assert_eq!(src_text("mac_pipe.sv", &add), (63, "acc_r + prod".to_string()));
    // 入力ポート：18 行目のポート宣言
    let in_a = node_src(&s, |n| n.kind == NodeKind::In && n.name == "in_a");
    assert_eq!(src_text("mac_pipe.sv", &in_a), (18, "in_a".to_string()));
    // 出力ポートと、FSM（状態の信号は消えるので、あればネット、無ければセルの src）
    assert!(s.netlist.nodes.iter().all(|n| n.kind != NodeKind::Fsm || n.src.is_some()));
}

#[test]
fn split_shift_register_bits_share_one_src() {
    let s = from_fixtures("axis_proc", "axis_proc");
    let srcs: Vec<Option<String>> = ["u_dp.l_r[0]", "u_dp.l_r[1]", "u_dp.l_r[2]"]
        .iter()
        .map(|n| s.netlist.nodes[node_index(&s, n)].src.clone())
        .collect();
    assert!(srcs[0].is_some());
    assert!(srcs.iter().all(|x| *x == srcs[0]), "{srcs:?}");
}

// ---- 一時フォルダ ----

/// JSON の場所を指定しないとき、同じプロセスが 2 つの設計を同時に読んでも書き合わない。
#[test]
fn concurrent_reads_without_a_json_path_do_not_collide() {
    if rtl2sch::frontend::yosys::locate(None).is_none() {
        eprintln!("skipping: yosys not found (set RTL2SCH_YOSYS or put yosys on PATH)");
        return;
    }
    let run = |name: &'static str, top: &'static str| {
        std::thread::spawn(move || {
            let fe = YosysFrontend::default();
            let sv = dir().join(format!("fixtures/{name}.sv"));
            (0..3)
                .map(|_| {
                    rtl2sch::build(&fe, std::slice::from_ref(&sv), Options { top: top.to_string(), order: vec![], ..Options::default() })
                        .expect("yosys run")
                        .stage_table()
                })
                .collect::<Vec<_>>()
        })
    };
    let (a, b) = (run("mac_pipe", "mac_pipe"), run("axis_proc", "axis_proc"));
    let (a, b) = (a.join().expect("thread"), b.join().expect("thread"));
    let want_a = norm(&read("golden/mac_pipe.stages.txt"));
    let want_b = norm(&read("golden/axis_proc.stages.txt"));
    assert!(a.iter().all(|t| *t == want_a));
    assert!(b.iter().all(|t| *t == want_b));
}

/// ラッチは FF ではない（段数に数えず、FF の列に置かず、組み合わせ側の「その他」のノードになる）。
#[test]
fn a_latch_is_not_a_flip_flop() {
    let s = from_fixtures("c3", "top3");
    let i = s
        .netlist
        .nodes
        .iter()
        .position(|n| n.id.contains("dlatch"))
        .expect("the latch cell");
    let n = &s.netlist.nodes[i];
    assert_eq!(n.kind, NodeKind::Comb);
    assert!(matches!(&n.op, Some(CellOp::Other(t)) if t.contains("dlatch")), "{:?}", n.op);
    assert!(s.stage_rows().iter().all(|r| r.name != "l"));
}
