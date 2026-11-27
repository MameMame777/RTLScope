//! FSM の解読・状態遷移図（dot）・FSM とメモリの記号の試験。Yosys が無くても通る
//! （CLI を通す試験だけは、Yosys か dot が無ければ `skipping` と出して抜ける）。
//!
//! - 突き合わせ：`golden/*.fsm.txt` は移植元の Python 版から `golden/make_fsm_golden.py` で作った
//!   （Rust 版の出力を写したものではない）。状態名と符号・リセット状態・入力名・ピンのラベル・出力名・遷移の表・
//!   `.dot` の全文を、同じ JSON から読んだ Rust 版と比べる。2 例（mac_pipe・axis_proc）と小さな RTL 7 本（FSM が無いものは空）。
//! - 仕様書 §7 の事実：状態と符号・主な遷移を、仕様書から手で書いた期待値で確かめる（Python 版の出力に頼らない）。
//! - zip の `out/*.dot`（Yosys 0.71 で作られた Python 版の出力）：`golden/*.zip.fsm.dot`。
//! - 仕様書 §6.1 の FSM とメモリの記号：塗りの色・題・ピン名・状態名の一覧を、図形から手で確かめる。
//! - dot の起動：無いとき `.dot` だけ出して警告・成功で終わる／あるとき `.svg` が XML として読める。

mod common;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::check_xml;
use rtl2sch::fsm::{self, FsmInfo, OutputForm, Tri};
use rtl2sch::scene::{Anchor, Color, Shape, What};
use rtl2sch::{Options, Schematic, from_netlist, netlist_from_json};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(dir().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

fn schematic_from(main: &str, pre: &str, top: &str) -> Schematic {
    let nl = netlist_from_json(&read(main), &read(pre), top).expect("fixture netlist");
    from_netlist(nl, Options { top: top.to_string(), ..Options::default() })
}

fn schematic(name: &str, top: &str) -> Schematic {
    schematic_from(
        &format!("fixtures/{name}.netlist.json"),
        &format!("fixtures/{name}.netlist.json.pre"),
        top,
    )
}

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

fn infos(s: &Schematic) -> Vec<&FsmInfo> {
    s.netlist.nodes.iter().filter_map(|n| n.fsm_info.as_ref()).collect()
}

fn info_named<'a>(s: &'a Schematic, name: &str) -> &'a FsmInfo {
    infos(s).into_iter().find(|i| i.name == name).unwrap_or_else(|| panic!("no FSM named {name}"))
}

// ---------------------------------------------------------------- Python 版との突き合わせ

/// `make_fsm_golden.py` と同じ形のテキストにする。
fn fsm_text(s: &Schematic) -> String {
    let mut o = String::new();
    for n in &s.netlist.nodes {
        let Some(info) = &n.fsm_info else { continue };
        let _ = writeln!(o, "fsm\t{}\t{}", n.id, n.name);
        for (i, st) in info.states.iter().enumerate() {
            let _ = writeln!(o, "state\t{i}\t{}\t{}", st.name, st.code);
        }
        let _ = writeln!(o, "reset\t{}", info.reset.map_or("none".to_string(), |r| r.to_string()));
        for (k, name) in info.inputs.iter().enumerate() {
            let _ = writeln!(o, "input\t{k}\t{name}");
        }
        for p in &n.ins {
            let _ = writeln!(o, "inlabel\t{}\t{}", p.name, p.label);
        }
        for p in &n.outs {
            let _ = writeln!(o, "output\t{}\t{}", p.name, p.label.as_deref().unwrap_or(&p.name));
        }
        for t in &info.transitions {
            // Yosys の表の並び（右がビット 0）に戻す
            let ci: String = t
                .ctrl_in
                .iter()
                .rev()
                .map(|c| match c {
                    Tri::One => '1',
                    Tri::Zero => '0',
                    Tri::Any => '-',
                })
                .collect();
            let co: String = t.ctrl_out.iter().rev().collect();
            let _ = writeln!(o, "trans\t{}\t{ci}\t{}\t{co}", t.from, t.to);
        }
        let _ = writeln!(o, "dot\n{}\nenddot", fsm::dot(info));
    }
    o
}

/// 最初の食い違いの行だけを見せる。
fn first_diff(a: &str, b: &str) -> String {
    let (la, lb): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    for i in 0..la.len().max(lb.len()) {
        if la.get(i) != lb.get(i) {
            return format!("line {}: rust={:?} python={:?}", i + 1, la.get(i), lb.get(i));
        }
    }
    "same".to_string()
}

#[test]
fn every_fsm_matches_the_python_values_including_the_whole_dot_text() {
    for (name, top) in CASES {
        let s = schematic(name, top);
        let got = fsm_text(&s);
        let want = read(&format!("golden/{name}.fsm.txt"));
        assert!(got == want, "{name}: {}", first_diff(&got, &want));
    }
}

#[test]
fn the_fixtures_contain_the_fsms_the_golden_files_describe() {
    let count = |n: &str, t: &str| infos(&schematic(n, t)).len();
    assert_eq!(count("mac_pipe", "mac_pipe"), 1);
    assert_eq!(count("axis_proc", "axis_proc"), 1);
    assert_eq!(count("c2", "top2"), 1);
    assert_eq!(count("c6", "top6"), 1);
    assert_eq!(count("c7", "top7"), 2);
    assert_eq!(count("c1", "top"), 0);
}

#[test]
fn no_fixture_produces_a_decoding_warning() {
    for (name, top) in CASES {
        let s = schematic(name, top);
        assert!(s.warnings().is_empty(), "{name}: {:?}", s.warnings());
    }
}

/// zip の `out/*.dot`（Yosys 0.71 で作られた Python 版の出力）と、全文が同じ。
/// 状態の番号の振り方（S0 = IDLE、S1 = DONE/DRAIN、S2 = RUN）まで同じになる。
#[test]
fn the_dot_files_equal_the_zip_output_made_with_yosys_071() {
    let mac = schematic("mac_pipe", "mac_pipe");
    assert_eq!(fsm::dot(info_named(&mac, "state")), read("golden/mac_pipe.zip.fsm.dot"));
    let axis = schematic("axis_proc", "axis_proc");
    assert_eq!(fsm::dot(info_named(&axis, "u_ctrl.st")), read("golden/axis_proc.zip.fsm.dot"));
    // Yosys 0.71 の JSON（Python 版が使ったもの）から作っても同じ
    let axis071 = schematic_from(
        "fixtures/axis_proc.yosys071.netlist.json",
        "fixtures/axis_proc.netlist.json.pre",
        "axis_proc",
    );
    assert_eq!(fsm::dot(info_named(&axis071, "u_ctrl.st")), read("golden/axis_proc.zip.fsm.dot"));
}

// ---------------------------------------------------------------- 仕様書 §7（手で書いた期待値）

/// 元の状態から先の状態への条件（合流した条件は ` | ` の前後で分ける）。
fn conditions(info: &FsmInfo, from: &str, to: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in &info.transitions {
        if info.states[t.from].name != from || info.states[t.to].name != to {
            continue;
        }
        let mut terms = Vec::new();
        for (k, c) in t.ctrl_in.iter().enumerate() {
            match c {
                Tri::One => terms.push(info.inputs[k].clone()),
                Tri::Zero => terms.push(format!("!{}", info.inputs[k])),
                Tri::Any => {}
            }
        }
        out.push(if terms.is_empty() { "1".to_string() } else { terms.join(" & ") });
    }
    out
}

fn states_of(info: &FsmInfo) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> =
        info.states.iter().map(|s| (s.name.clone(), s.code.clone())).collect();
    v.sort();
    v
}

/// 異なる状態どうしの遷移の組（自己遷移は除く）。
fn moves(info: &FsmInfo) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = info
        .transitions
        .iter()
        .filter(|t| t.from != t.to)
        .map(|t| (info.states[t.from].name.clone(), info.states[t.to].name.clone()))
        .collect();
    v.sort();
    v.dedup();
    v
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect()
}

#[test]
fn mac_pipe_fsm_is_idle_run_done_as_in_the_spec() {
    let s = schematic("mac_pipe", "mac_pipe");
    let f = info_named(&s, "state");
    assert_eq!(states_of(f), pairs(&[("DONE", "10"), ("IDLE", "00"), ("RUN", "01")]));
    assert_eq!(f.states[f.reset.expect("reset state")].name, "IDLE");
    // IDLE→RUN start、RUN→DONE v2 & cnt==3'd3、DONE→IDLE 1
    assert_eq!(conditions(f, "IDLE", "RUN"), ["start"]);
    assert_eq!(conditions(f, "RUN", "DONE"), ["v2 & cnt==3'd3"]);
    assert_eq!(conditions(f, "DONE", "IDLE"), ["1"]);
    assert_eq!(moves(f), pairs(&[("DONE", "IDLE"), ("IDLE", "RUN"), ("RUN", "DONE")]));
    // 入力は start・v2・cnt==3'd3 の 3 つ
    let mut ins = f.inputs.clone();
    ins.sort();
    assert_eq!(ins, ["cnt==3'd3", "start", "v2"]);
}

#[test]
fn axis_proc_fsm_is_idle_run_drain_as_in_the_spec() {
    let s = schematic("axis_proc", "axis_proc");
    let f = info_named(&s, "u_ctrl.st");
    assert_eq!(states_of(f), pairs(&[("DRAIN", "10"), ("IDLE", "00"), ("RUN", "01")]));
    assert_eq!(f.states[f.reset.expect("reset state")].name, "IDLE");
    assert_eq!(conditions(f, "IDLE", "RUN"), ["start"]);
    assert_eq!(conditions(f, "RUN", "DRAIN"), ["stop"]);
    assert_eq!(conditions(f, "DRAIN", "IDLE"), ["u_ctrl.beat_last"]);
    assert_eq!(moves(f), pairs(&[("DRAIN", "IDLE"), ("IDLE", "RUN"), ("RUN", "DRAIN")]));
    assert_eq!(f.signal, "st");
}

/// 同じ表を、状態の欄を 1 つずつ手で読んで確かめる（符号は右から。TRANS_TABLE は右端がエントリ 0）。
#[test]
fn the_mac_pipe_tables_read_by_hand_give_the_same_transitions() {
    // Yosys 0.66 が mac_pipe に書いたパラメータをそのまま手で置く
    // （STATE_BITS=2, STATE_NUM_LOG2=2, CTRL_IN_WIDTH=3, CTRL_OUT_WIDTH=2, 6 遷移）
    let mut raw = fsm::FsmRaw::default();
    let bin = |n: usize| format!("{n:032b}");
    for (k, v) in [
        ("STATE_BITS", bin(2)),
        ("STATE_NUM", bin(3)),
        ("STATE_NUM_LOG2", bin(2)),
        ("CTRL_IN_WIDTH", bin(3)),
        ("CTRL_OUT_WIDTH", bin(2)),
        ("TRANS_NUM", bin(6)),
        ("STATE_RST", bin(0)),
        ("STATE_TABLE", "011000".to_string()),
        ("TRANS_TABLE", "1001-100110-0-10011011-010101---000000--1101000--00010".to_string()),
    ] {
        raw.params.insert(k.to_string(), v);
    }
    for (code, name) in [("00", "IDLE"), ("10", "DONE"), ("01", "RUN")] {
        raw.enum_names.insert(code.to_string(), name.to_string());
    }
    let names: Vec<String> =
        ["start", "v2", "cnt==3'd3"].iter().map(|s| (*s).to_string()).collect();
    let decoded = fsm::decode("state", &raw, &names, &[None, None]);
    let f = &decoded;
    // STATE_TABLE "011000"：右から 2 文字ずつ → 状態 0 = "00"、状態 1 = "10"、状態 2 = "01"
    let codes: Vec<&str> = f.states.iter().map(|s| s.code.as_str()).collect();
    assert_eq!(codes, ["00", "10", "01"]);
    // 1 エントリ = 2 + 3 + 2 + 2 = 9 文字。TRANS_TABLE（54 文字）を右から 9 文字ずつ切って、手で読んだもの：
    //   エントリ 0 = "00--00010" → 元 00、条件 --0、先 00、出力 10
    //   エントリ 1 = "00--11010" → 元 00、条件 --1、先 10、出力 10
    //   エントリ 2 = "01---0000" → 元 01、条件 ---、先 00、出力 00
    //   エントリ 3 = "1011-0101" → 元 10、条件 11-、先 01、出力 01
    //   エントリ 4 = "10-0-1001" → 元 10、条件 -0-、先 10、出力 01
    //   エントリ 5 = "1001-1001" → 元 10、条件 01-、先 10、出力 01
    // 状態の欄は状態の番号（符号ではない）。条件・出力は、右から k 番目の文字がビット k
    use Tri::{Any, One, Zero};
    let want: [(usize, usize, [Tri; 3], [char; 2]); 6] = [
        (0, 0, [Zero, Any, Any], ['0', '1']),
        (0, 2, [One, Any, Any], ['0', '1']),
        (1, 0, [Any, Any, Any], ['0', '0']),
        (2, 1, [Any, One, One], ['1', '0']),
        (2, 2, [Any, Zero, Any], ['1', '0']),
        (2, 2, [Any, One, Zero], ['1', '0']),
    ];
    assert_eq!(f.transitions.len(), want.len());
    for (i, (from, to, ci, co)) in want.iter().enumerate() {
        let t = &f.transitions[i];
        assert_eq!((t.from, t.to), (*from, *to), "entry {i}");
        assert_eq!(t.ctrl_in, ci, "entry {i}");
        assert_eq!(t.ctrl_out, co, "entry {i}");
    }
    // 状態の番号 → 名前：0 = IDLE（00）、1 = DONE（10）、2 = RUN（01）。入力 = [start, v2, cnt==3'd3]
    assert_eq!(f.inputs, ["start", "v2", "cnt==3'd3"]);
    assert_eq!(f.states[0].name, "IDLE");
    assert_eq!(f.states[2].name, "RUN");
}

// ---------------------------------------------------------------- 足した例（c2・c6・c7）

#[test]
fn c2_is_a_synchronous_reset_fsm_with_a_constant_arst() {
    let s = schematic("c2", "top2");
    let f = info_named(&s, "st");
    assert_eq!(states_of(f), pairs(&[("A", "00"), ("B", "01"), ("C", "10")]));
    // 名前の無い入力はどちらも名前が付く（srst_n の反転は式 !srst_n ではなく、Yosys が MUX の選択に畳んだ）
    assert_eq!(f.inputs.len(), 2);
    // 同期リセットなので ARST は定数（Yosys が $fsm の ARST に 0 を入れる）
    let n = s.netlist.nodes.iter().find(|n| n.fsm_info.is_some()).expect("fsm");
    let arst = n.ins.iter().find(|p| p.name == "ARST").expect("ARST pin");
    assert!(arst.bits.iter().all(|b| !b.is_net()), "ARST is constant");
    // busy = (st != A) は名前の付いた出力
    assert!(
        f.outputs.iter().any(|o| o.label == "busy" && o.form == OutputForm::Net),
        "{:?}",
        f.outputs
    );
}

#[test]
fn c6_has_expression_inputs_five_states_and_all_the_loaded_output_forms() {
    let s = schematic("c6", "top6");
    let f = info_named(&s, "st");
    assert_eq!(
        states_of(f),
        pairs(&[
            ("DONE", "100"),
            ("FLUSH", "011"),
            ("IDLE", "000"),
            ("LOAD", "001"),
            ("RUN", "010"),
        ])
    );
    assert_eq!(f.states[f.reset.expect("reset")].name, "IDLE");
    // RTL（cases/c6.sv）から手で読んだ入力：名前のある a、(a && b)、cnt_in == 4'd9、cnt_in < 4'd3、
    // !(b && c) の項、XOR（式にできないので、つないでいるネットの自動の名前 xor_1。以前は in5 だった。
    // golden/c6.fsm.txt の in5 はこの 1 点だけ xor_1 に変えた：名前が決まらない入力は駆動元の名前にする決まり）
    assert_eq!(f.inputs[0], "a");
    assert_eq!(f.inputs[1], "(a&b)");
    assert_eq!(f.inputs[2], "cnt_in==4'd9");
    assert_eq!(f.inputs[3], "cnt_in<4'd3");
    assert_eq!(f.inputs[4], "(a&!(b&c))");
    assert_eq!(f.inputs[5], "xor_1");
    // 出力：名前のある 2 つ、st==X、st!=X
    let labels: Vec<&str> = f.outputs.iter().map(|o| o.label.as_str()).collect();
    assert_eq!(labels, ["o_load", "o_notidle", "st==RUN", "st==FLUSH", "st!=DONE"]);
    assert_eq!(f.outputs[0].form, OutputForm::Net);
    assert!(matches!(f.outputs[2].form, OutputForm::Equals(_)));
    assert!(matches!(f.outputs[4].form, OutputForm::NotEquals(_)));
    // 否定は名前の前に ! を付けるだけ（括弧なし）
    let dot = fsm::dot(f);
    assert!(dot.contains("[label=\"!a\", penwidth=1.6]"), "{dot}");
    assert!(dot.contains("!cnt_in<4'd3 & (a&!(b&c))"), "{dot}");
    assert!(dot.contains("!(a&b) & !cnt_in==4'd9"), "{dot}");
    // 自己遷移は灰色
    assert!(
        dot.contains("S2 -> S2 [label=\"cnt_in<4'd3\", color=\"#999999\", fontcolor=\"#777777\"];"),
        "{dot}"
    );
}

#[test]
fn c7_has_two_fsms_and_merged_conditions() {
    let s = schematic("c7", "top7");
    let all = fsm::diagrams(&s.netlist);
    assert_eq!(all.len(), 2);
    let stems: Vec<&str> = all.iter().map(|d| d.file_stem.as_str()).collect();
    assert_eq!(stems, ["fsm_pa", "fsm_pb"]);
    // pa は同期リセット（srst が入力に出る）。同じ (元, 先) の遷移が ` |\n` でまとまる
    let pa = info_named(&s, "pa");
    assert!(pa.inputs.contains(&"srst".to_string()));
    let dot = &all[0].dot;
    assert!(
        dot.contains(
            "S0 -> S0 [label=\"!srst & !go |\\nsrst\", color=\"#999999\", fontcolor=\"#777777\"];"
        ),
        "{dot}"
    );
    assert!(dot.contains("S1 -> S0 [label=\"!srst & stop |\\nsrst\", penwidth=1.6];"), "{dot}");
    // pb の入力 (go&!stop) は式
    let pb = info_named(&s, "pb");
    assert!(pb.inputs.contains(&"(go&!stop)".to_string()), "{:?}", pb.inputs);
}

/// FSM の幅はピン名の文字数で決まる：110 と 6.2 × (入力の最長 + 出力の最長) + 26 の大きいほう。
/// ピン名が式になると幅が広がる（mac_pipe：`cnt==3'd3`）。
#[test]
fn the_fsm_width_follows_the_pin_names() {
    for (name, top) in CASES {
        let s = schematic(name, top);
        let d = s.diagram();
        for (i, n) in s.netlist.nodes.iter().enumerate() {
            let Some(info) = &n.fsm_info else { continue };
            if d.layout.col_of[i].is_none() {
                continue;
            }
            let mut li = info.inputs.iter().map(|x| x.chars().count()).max().unwrap_or(2);
            if n.ins.iter().any(|p| p.name == "ARST") {
                li = li.max(3); // CLR
            }
            let lo = info.outputs.iter().map(|o| o.label.chars().count()).max().unwrap_or(2);
            let want = 110.max((6.2 * (li + lo) as f64) as i64 + 26) as f64;
            assert_eq!(d.layout.geoms[i].w, want, "{name}: {}", info.name);
        }
    }
    // mac_pipe は式の入力で、既定の 110 より広い
    let s = schematic("mac_pipe", "mac_pipe");
    let i = s.netlist.nodes.iter().position(|n| n.fsm_info.is_some()).expect("fsm");
    assert!(s.diagram().layout.geoms[i].w > 110.0);
}

// ---------------------------------------------------------------- FSM とメモリの記号（仕様書 §6.1）

fn items_of(s: &Schematic, id: usize) -> Vec<Shape> {
    s.scene().items.into_iter().filter(|it| it.what == What::Node(id)).map(|it| it.shape).collect()
}

fn texts(shapes: &[Shape]) -> Vec<(String, Anchor, f64, bool)> {
    shapes
        .iter()
        .filter_map(|s| match s {
            Shape::Text { text, anchor, size, bold, .. } => {
                Some((text.clone(), *anchor, *size, *bold))
            }
            _ => None,
        })
        .collect()
}

fn has_text(t: &[(String, Anchor, f64, bool)], s: &str) -> bool {
    t.iter().any(|(x, ..)| x == s)
}

#[test]
fn the_fsm_symbol_is_a_pale_yellow_rounded_box_with_a_title_pins_and_state_names() {
    let s = schematic("axis_proc", "axis_proc");
    let id = s.netlist.nodes.iter().position(|n| n.fsm_info.is_some()).expect("fsm");
    let shapes = items_of(&s, id);
    // 薄黄色の角丸矩形
    let rect = shapes
        .iter()
        .find_map(|sh| match sh {
            Shape::Rect { rx, style, .. } => Some((*rx, style.fill)),
            _ => None,
        })
        .expect("rect");
    assert_eq!(rect, (4.0, Some(Color::hex(0xfffbe6))));
    // 上部の仕切り線（水平な線が 1 本）
    assert!(shapes.iter().any(|sh| matches!(sh, Shape::Line { y1, y2, .. } if y1 == y2)));
    // 左下の ▷（3 点のパス）
    assert!(shapes.iter().any(|sh| matches!(sh, Shape::Path { cmds, .. } if cmds.len() == 3)));
    let t = texts(&shapes);
    // 題 FSM（太字・中央）、名前（太字）、状態名を / でつないだもの（状態遷移図は別図）
    assert!(t.iter().any(|(x, a, sz, b)| x == "FSM" && *a == Anchor::Middle && *sz == 10.0 && *b));
    assert!(has_text(&t, "u_ctrl.st"));
    let states = t.iter().find(|(x, ..)| x.ends_with("（状態遷移図は別図）")).expect("state list");
    let names: Vec<&str> = states.0.trim_end_matches("（状態遷移図は別図）").split('/').collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, ["DRAIN", "IDLE", "RUN"]);
    // 左右のピン名：入力の名前・CLR、出力の名前
    for want in ["start", "stop", "u_ctrl.beat_last", "CLR"] {
        assert!(has_text(&t, want), "{want} missing: {t:?}");
    }
    let f = info_named(&s, "u_ctrl.st");
    for o in &f.outputs {
        assert!(has_text(&t, &o.label), "{} missing", o.label);
    }
}

#[test]
fn the_memory_symbol_is_pale_blue_with_a_ram_title_and_the_five_left_pins() {
    let s = schematic("axis_proc", "axis_proc");
    let id = s.netlist.nodes.iter().position(|n| n.mem.is_some()).expect("mem");
    let shapes = items_of(&s, id);
    let fill = shapes
        .iter()
        .find_map(|sh| match sh {
            Shape::Rect { style, .. } => Some(style.fill),
            _ => None,
        })
        .expect("rect");
    assert_eq!(fill, Some(Color::hex(0xeef6ff)));
    let t = texts(&shapes);
    assert!(has_text(&t, "RAM 16×17b 非同期読出"), "{t:?}");
    for pin in ["WD", "WA", "WE", "RA", "RD"] {
        assert!(has_text(&t, pin), "{pin} missing: {t:?}");
    }
    // c1 のメモリは同期読出
    let c1 = schematic("c1", "top");
    let id = c1.netlist.nodes.iter().position(|n| n.mem.is_some()).expect("mem");
    let t = texts(&items_of(&c1, id));
    assert!(has_text(&t, "RAM 16×4b 同期読出"), "{t:?}");
    assert!(!t.iter().any(|(x, ..)| x.contains("非同期")));
    // メモリには状態名の一覧が無い
    assert!(!t.iter().any(|(x, ..)| x.contains("状態遷移図")));
}

// ---------------------------------------------------------------- dot の起動

fn yosys_found() -> bool {
    rtl2sch::frontend::yosys::locate(None).is_some()
}

/// 試験用の偽の dot（`examples/fake_dot.rs`）。`cargo test` が examples も作るので、bin と同じ `target/<profile>` の下の
/// `examples/` にある。
fn fake_dot() -> PathBuf {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rtl2sch"));
    let name = format!("fake_dot{}", std::env::consts::EXE_SUFFIX);
    let p = bin.parent().expect("bin dir").join("examples").join(name);
    assert!(
        p.is_file(),
        "fake_dot is not built (cargo test -p rtl2sch builds examples; `--test fsm` alone does not): {}",
        p.display()
    );
    p
}

fn tmp(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rtl2sch-{tag}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

/// プロセスが生きているか（Windows は tasklist、ほかは kill -0）。
fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .expect("tasklist");
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    } else {
        Command::new("kill").args(["-0", &pid.to_string()]).status().is_ok_and(|s| s.success())
    }
}

fn read_pid(path: &Path) -> u32 {
    std::fs::read_to_string(path).expect("the fake dot writes its pid").trim().parse().expect("pid")
}

/// 固まった dot は、期限で kill され、`Timeout` が返り、子プロセスが残らない。
#[test]
fn a_hanging_dot_times_out_and_is_killed() {
    let d = tmp("hang");
    let pidfile = d.join("pid.txt");
    let start = std::time::Instant::now();
    let r = fsm::render_svg_with(
        &fake_dot(),
        &format!("digraph x {{}}\n// FAKE_SLEEP PIDFILE={}\n", pidfile.display()),
        std::time::Duration::from_millis(1500),
    );
    let took = start.elapsed();
    assert!(matches!(r, Err(fsm::DotError::Timeout { .. })), "{r:?}");
    assert!(
        took >= std::time::Duration::from_millis(1400) && took < std::time::Duration::from_secs(20),
        "{took:?}"
    );
    // 子が書いた pid のプロセスはもう無い（kill して wait した）
    let pid = read_pid(&pidfile);
    assert!(!alive(pid), "the fake dot (pid {pid}) is still running");
}

#[test]
fn a_working_or_failing_dot_returns_normally_within_the_timeout() {
    let t = std::time::Duration::from_secs(20);
    let svg = fsm::render_svg_with(&fake_dot(), "digraph x {}", t).expect("svg");
    assert!(svg.contains("<svg"));
    let e =
        fsm::render_svg_with(&fake_dot(), "digraph x {}\n// FAKE_FAIL\n", t).expect_err("failure");
    assert!(matches!(e, fsm::DotError::Failed { .. }), "{e:?}");
    assert!(e.to_string().contains("failing on purpose"), "{e}");
    // 見つからない dot
    let e = fsm::render_svg_with(Path::new("no-such-dir/no-such-dot"), "digraph x {}", t)
        .expect_err("spawn");
    assert!(matches!(e, fsm::DotError::Spawn { .. }), "{e:?}");
}

/// CLI を回す。`envs` は追加の環境変数、`dot_env` が `None` なら `RTL2SCH_DOT` は外す。`pre` は実行前に出力フォルダを整える。
fn run_cli(
    tag: &str,
    sv: &Path,
    top: &str,
    dot_env: Option<&Path>,
    envs: &[(&str, &str)],
    pre: impl FnOnce(&Path),
) -> (std::process::Output, PathBuf) {
    let out_dir = tmp(tag);
    pre(&out_dir);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rtl2sch"));
    cmd.arg(sv).args(["--top", top, "-o"]).arg(out_dir.join("x.sch.svg"));
    match dot_env {
        Some(v) => cmd.env("RTL2SCH_DOT", v),
        None => cmd.env_remove("RTL2SCH_DOT"),
    };
    cmd.env_remove("RTL2SCH_DOT_TIMEOUT");
    for (k, v) in envs {
        cmd.env(k, v);
    }
    (cmd.output().expect("run the CLI"), out_dir)
}

fn mac_pipe_sv() -> PathBuf {
    dir().join("fixtures/mac_pipe.sv")
}

/// 標準出力は段数表だけ。書いたファイルの名前と警告は標準エラー。
fn assert_stdout_is_the_stage_table(out: &std::process::Output) {
    let stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
    assert_eq!(stdout, read("golden/mac_pipe.stages.txt"), "stdout must be the stage table only");
    assert!(stdout.starts_with("機能\t段\tFF\n"));
}

#[test]
fn without_dot_only_the_dot_file_is_written_with_a_warning_and_success() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let stale = "x.sch.fsm_state.svg";
    let (out, d) = run_cli(
        "nodot",
        &mac_pipe_sv(),
        "mac_pipe",
        Some(Path::new("no-such-dir/no-such-dot")),
        &[],
        |d| std::fs::write(d.join(stale), "stale svg from an earlier run").expect("stale"),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let dot = std::fs::read_to_string(d.join("x.sch.fsm_state.dot")).expect(".dot");
    assert_eq!(dot.replace("\r\n", "\n"), read("golden/mac_pipe.zip.fsm.dot"));
    // 前の実行で残った .svg は消える（.dot が新しいのに .svg が古い、を残さない）
    assert!(!d.join(stale).exists(), "the stale .svg must be removed");
    assert!(d.join("x.sch.svg").exists());
    assert!(stderr.contains("警告") && stderr.contains("dot"), "{stderr}");
    assert!(stderr.contains("x.sch.svg"), "file names go to stderr: {stderr}");
    assert_stdout_is_the_stage_table(&out);
}

#[test]
fn a_hanging_dot_does_not_stop_the_cli() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d0 = tmp("hang-pid");
    let pidfile = d0.join("pid.txt");
    let stale = "x.sch.fsm_state.svg";
    let (out, d) = run_cli(
        "hang-cli",
        &mac_pipe_sv(),
        "mac_pipe",
        Some(&fake_dot()),
        &[
            ("FAKE_DOT_MODE", "sleep"),
            ("FAKE_DOT_PIDFILE", &pidfile.display().to_string()),
            ("RTL2SCH_DOT_TIMEOUT", "1"),
        ],
        |d| std::fs::write(d.join(stale), "stale").expect("stale"),
    );
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("警告") && stderr.contains("秒"), "{stderr}");
    assert!(d.join("x.sch.fsm_state.dot").exists());
    assert!(!d.join(stale).exists());
    assert!(d.join("x.sch.svg").exists(), "the schematic is still written");
    assert_stdout_is_the_stage_table(&out);
    let pid = read_pid(&pidfile);
    assert!(!alive(pid), "the fake dot (pid {pid}) is still running after the CLI ended");
}

#[test]
fn a_failing_dot_is_treated_like_a_missing_one() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let (out, d) = run_cli(
        "fail-cli",
        &mac_pipe_sv(),
        "mac_pipe",
        Some(&fake_dot()),
        &[("FAKE_DOT_MODE", "fail")],
        |_| {},
    );
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("failing on purpose"));
    assert!(d.join("x.sch.fsm_state.dot").exists() && !d.join("x.sch.fsm_state.svg").exists());
}

#[test]
fn with_dot_the_state_diagram_svg_is_written_and_is_xml() {
    if !yosys_found() || fsm::locate_dot().is_none() {
        eprintln!("skipping: yosys or dot not found");
        return;
    }
    let (out, d) = run_cli("dot", &mac_pipe_sv(), "mac_pipe", None, &[], |_| {});
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let svg = std::fs::read_to_string(d.join("x.sch.fsm_state.svg")).expect(".svg");
    assert!(svg.contains("<svg"));
    check_xml(&svg).expect("the dot SVG is well-formed");
    for s in ["IDLE", "RUN", "DONE", "reset", "start"] {
        assert!(svg.contains(s), "{s} missing in the dot SVG");
    }
    assert!(d.join("x.sch.fsm_state.dot").exists());
    assert_stdout_is_the_stage_table(&out);
}

/// 名前が 300 文字の FSM でも、ファイル名は 80 文字に切って書ける。書けない FSM（`.dot` の場所がフォルダ）は
/// 警告を出して次へ進み、終了コードは 0。
#[test]
fn long_fsm_names_and_unwritable_diagrams_do_not_stop_the_cli() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let long = "n".repeat(300);
    let rtl = format!(
        "typedef enum logic [1:0] {{A0, B0, C0}} t_t;\n\
         module topl(input logic clk, input logic arst_n, input logic go, output logic busy);\n\
           t_t {long};\n\
           always_ff @(posedge clk or negedge arst_n)\n\
             if (!arst_n) {long} <= A0;\n\
             else case ({long}) A0: if (go) {long} <= B0; B0: {long} <= C0; C0: {long} <= A0; default: {long} <= A0; endcase\n\
           assign busy = ({long} != A0);\n\
         endmodule\n"
    );
    let src_dir = tmp("long-src");
    let sv = src_dir.join("long.sv");
    std::fs::write(&sv, rtl).expect("write rtl");
    let (out, d) =
        run_cli("long", &sv, "topl", Some(Path::new("no-such-dir/no-such-dot")), &[], |_| {});
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let stem = format!("x.sch.fsm_{}", "n".repeat(80));
    assert!(
        d.join(format!("{stem}.dot")).exists(),
        "{:?}",
        std::fs::read_dir(&d).map(|r| r.count())
    );
    // 書けない場合：その名前の .dot をフォルダにしておく
    let (out2, d2) =
        run_cli("unwritable", &sv, "topl", Some(Path::new("no-such-dir/no-such-dot")), &[], |d| {
            std::fs::create_dir_all(d.join(format!("{stem}.dot"))).expect("dir in the way");
        });
    assert!(out2.status.success(), "{}", String::from_utf8_lossy(&out2.stderr));
    assert!(String::from_utf8_lossy(&out2.stderr).contains("書けなかった"));
    assert!(d2.join("x.sch.svg").exists(), "the schematic is still written");
}
