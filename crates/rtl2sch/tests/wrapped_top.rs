//! 包みの top（中にインスタンスが 1 つあるだけの top）では、1 つ下でレーンを分ける。
//!
//! 期待値は Rust の出力を写したものではなく、「包まない設計のレーン分けに、階層名の頭を足したものと同じ」という関係：
//! 包む前の設計の FF とレーンの対応を取り、包んだあとで各 FF のレーンが同じレーンに頭を足したものであること、段数が同じであること。
//! （`top`（そのモジュールに直接書かれた論理のレーン）は、階層名ではないので頭を足さない。）
//!
//! `fixtures/wrap/*.sv` は包みの RTL、`fixtures/wrap/*.netlist.json(.pre)` はそれを手元の Yosys 0.66 で回したもの
//! （`fixtures/` から相対パスで `rtl2sch axis_proc.sv wrap/w1.sv --top w1`）。Yosys 無しの試験はこの JSON から作る。
//! Yosys を通す試験は、Yosys が無ければ飛ばす。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rtl2sch::{
    Frontend, Options, Schematic, Selection, YosysFrontend, from_netlist, netlist_from_json,
};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read(rel: &str) -> String {
    std::fs::read_to_string(fixtures().join(rel))
        .unwrap_or_else(|e| panic!("{rel}: {e}"))
        .replace("\r\n", "\n")
}

fn from_json(name: &str, top: &str) -> Schematic {
    let nl = netlist_from_json(
        &read(&format!("{name}.netlist.json")),
        &read(&format!("{name}.netlist.json.pre")),
        top,
    )
    .expect("fixture netlist");
    from_netlist(nl, Options { top: top.to_string(), ..Options::default() })
}

fn from_yosys(files: &[&str], top: &str) -> Option<Schematic> {
    if rtl2sch::frontend::yosys::locate(None).is_none() {
        eprintln!("skipping: yosys not found (set RTL2SCH_YOSYS or put yosys on PATH)");
        return None;
    }
    let fe = YosysFrontend {
        json_path: Some(
            PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                .join("rtl2sch-wrap")
                .join(format!("{top}.netlist.json")),
        ),
        ..Default::default()
    };
    let files: Vec<PathBuf> = files.iter().map(|f| fixtures().join(f)).collect();
    Some(
        rtl2sch::build(
            &fe as &dyn Frontend,
            &files,
            Options { top: top.to_string(), ..Options::default() },
        )
        .expect("yosys run"),
    )
}

/// FF の名前 → (レーン, 段数)
fn table(s: &Schematic) -> BTreeMap<String, (String, u32)> {
    s.stage_rows().into_iter().map(|r| (r.name, (r.lane, r.stage))).collect()
}

/// 包んだ設計の FF が、包む前の FF に `prefix`（階層名）を足したものと、レーンも段数も合うこと。
/// `rest` は、包みに直接書かれた FF（下りない包みのとき）の数。
fn assert_prefixed(orig: &Schematic, wrapped: &Schematic, prefix: &str, rest: usize) {
    let (o, w) = (table(orig), table(wrapped));
    assert!(!o.is_empty());
    assert_eq!(w.len(), o.len() + rest, "FF の数が違う: {:?}", w.keys().collect::<Vec<_>>());
    for (name, (lane, stage)) in &o {
        let (wl, ws) = w
            .get(&format!("{prefix}{name}"))
            .unwrap_or_else(|| panic!("{prefix}{name} が無い: {:?}", w.keys().collect::<Vec<_>>()));
        let want = if lane == "top" { "top".to_string() } else { format!("{prefix}{lane}") };
        assert_eq!(*wl, want, "{name} のレーン");
        assert_eq!(ws, stage, "{name} の段数");
    }
}

// ---- Yosys 無し（fixtures の JSON から） ----

#[test]
fn one_wrapper_splits_lanes_one_level_down() {
    let orig = from_json("axis_proc", "axis_proc");
    let w1 = from_json("wrap/w1", "w1");
    assert_prefixed(&orig, &w1, "u_wrap.", 0);
    // 包みの下の機能が、全部 1 本のレーンになってはいない
    let lanes: std::collections::BTreeSet<_> = table(&w1).into_values().map(|(l, _)| l).collect();
    assert_eq!(lanes.len(), 4, "{lanes:?}");
}

#[test]
fn two_wrappers_are_both_skipped() {
    let orig = from_json("axis_proc", "axis_proc");
    let w2 = from_json("wrap/w2", "w2");
    assert_prefixed(&orig, &w2, "u_outer.u_wrap.", 0);
    assert!(table(&w2).values().any(|(l, _)| l == "u_outer.u_wrap.u_dp"));
}

#[test]
fn a_wrapper_with_only_combinational_logic_is_still_skipped() {
    let orig = from_json("axis_proc", "axis_proc");
    let w3 = from_json("wrap/w3", "w3");
    assert_prefixed(&orig, &w3, "u_wrap.", 0);
}

#[test]
fn a_wrapper_with_a_flip_flop_does_not_descend() {
    let orig = from_json("axis_proc", "axis_proc");
    let w4 = from_json("wrap/w4", "w4");
    // 包みに FF があるので、根は top のまま。中の機能は全部 `u_wrap` の 1 本に入り、包みの FF は top
    let (o, w) = (table(&orig), table(&w4));
    assert_eq!(w.len(), o.len() + 1);
    for (name, (_, stage)) in &o {
        let (wl, ws) = &w[&format!("u_wrap.{name}")];
        assert_eq!(wl, "u_wrap", "{name}");
        assert_eq!(ws, stage, "{name}");
    }
    assert_eq!(w["m_tdata"].0, "top");
}

#[test]
fn a_wrapped_flat_module_has_the_lanes_it_has_as_a_top() {
    let flat = from_json("wrap/flat", "flat");
    let w5 = from_json("wrap/w5", "w5");
    assert_prefixed(&flat, &w5, "u_wrap.", 0);
    assert!(table(&w5).values().all(|(l, _)| l == "top"), "{:?}", table(&w5));
}

#[test]
fn instances_whose_names_share_a_prefix_get_separate_lanes() {
    // u_a と u_ab は前方一致するが、別のインスタンス。`u_wrap.u_a` のレーンに `u_wrap.u_ab` の FF が入らない
    let w6 = from_json("wrap/w6", "w6");
    let t = table(&w6);
    let lane = |n: &str| t[n].0.clone();
    assert_eq!(lane("u_wrap.u_a.a_r"), "u_wrap.u_a");
    assert_eq!(lane("u_wrap.u_a.b_r"), "u_wrap.u_a");
    assert_eq!(lane("u_wrap.u_ab.a_r"), "u_wrap.u_ab");
    assert_eq!(lane("u_wrap.u_ab.b_r"), "u_wrap.u_ab");
    let lanes: std::collections::BTreeSet<_> = t.into_values().map(|(l, _)| l).collect();
    assert_eq!(lanes.len(), 2, "{lanes:?}");
}

#[test]
fn a_design_that_is_not_wrapped_keeps_its_lanes() {
    // 包みでない設計（top に FF が直接ある・インスタンスが複数ある）は、いつもの規則
    let s = from_json("axis_proc", "axis_proc");
    let lanes: std::collections::BTreeSet<_> = table(&s).into_values().map(|(l, _)| l).collect();
    assert_eq!(lanes.into_iter().collect::<Vec<_>>(), ["u_ctrl", "u_dp", "u_fifo", "u_slice"]);
}

#[test]
fn choosing_instances_uses_the_same_lanes() {
    let w1 = from_json("wrap/w1", "w1");
    let rows = w1.stage_rows_of(&Selection::new(["u_wrap.u_dp", "u_wrap.u_fifo"])).expect("選べる");
    assert!(!rows.is_empty());
    let all = table(&w1);
    for r in rows {
        assert_eq!(all[&r.name], (r.lane.clone(), r.stage), "{}", r.name);
        assert!(r.lane == "u_wrap.u_dp" || r.lane == "u_wrap.u_fifo", "{}: {}", r.name, r.lane);
    }
}

#[test]
fn the_picture_carries_the_dotted_lane_names() {
    let w1 = from_json("wrap/w1", "w1");
    let svg = w1.svg();
    assert!(svg.contains("u_wrap.u_dp"), "レーンの名前は階層名のまま出る");
}

// ---- Yosys を通す ----

#[test]
fn yosys_wrapped_designs_follow_the_same_relation() {
    let Some(orig) = from_yosys(&["axis_proc.sv"], "axis_proc") else { return };
    let cases: [(&[&str], &str, &str, usize); 3] = [
        (&["axis_proc.sv", "wrap/w1.sv"], "w1", "u_wrap.", 0),
        (&["axis_proc.sv", "wrap/w1.sv", "wrap/w2.sv"], "w2", "u_outer.u_wrap.", 0),
        (&["axis_proc.sv", "wrap/w3.sv"], "w3", "u_wrap.", 0),
    ];
    for (files, top, prefix, rest) in cases {
        let w = from_yosys(files, top).unwrap();
        assert_prefixed(&orig, &w, prefix, rest);
    }
    // w4 は包みに FF があるので下りない
    let w4 = from_yosys(&["axis_proc.sv", "wrap/w4.sv"], "w4").unwrap();
    assert_eq!(table(&w4)["m_tdata"].0, "top");
    assert!(
        table(&w4)
            .iter()
            .filter(|(n, _)| n.starts_with("u_wrap."))
            .all(|(_, (l, _))| l == "u_wrap")
    );
    let flat = from_yosys(&["wrap/flat.sv"], "flat").unwrap();
    let w5 = from_yosys(&["wrap/flat.sv", "wrap/w5.sv"], "w5").unwrap();
    assert_prefixed(&flat, &w5, "u_wrap.", 0);
}
