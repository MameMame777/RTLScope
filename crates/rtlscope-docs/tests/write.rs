//! 仕様書と設計書を書く（Yosys を回さない：回路図は rtl2doc の試験の netlist JSON から作る）。

use std::path::{Path, PathBuf};

use rtlscope_docs::{Built, Places, Project, Tools, spec};
use rtlscope_read::{Read, StaleTop};
use rtlscope_sv::ParseOptions;

fn read(files: &[PathBuf]) -> Read {
    rtlscope_read::read(files, &ParseOptions::default(), None, StaleTop::Keep)
}

fn rtl2doc_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rtl2doc/tests/fixtures").join(name)
}

/// axis_proc を一時フォルダに置き、Yosys を回したのと同じ回路図（試験の netlist JSON から）を作る
fn axis_proc(root: &Path) -> (Read, Built) {
    let sv = root.join("rtl/axis_proc.sv");
    std::fs::create_dir_all(sv.parent().unwrap()).unwrap();
    std::fs::copy(rtl2doc_fixture("axis_proc.sv"), &sv).unwrap();
    let r = read(std::slice::from_ref(&sv));
    assert!(r.design.is_some(), "axis_proc を読めない: {:?}", r.diags);
    let text = |n: &str| std::fs::read_to_string(rtl2doc_fixture(n)).unwrap();
    let (nl, info) = rtl2sch::netlist_and_design_from_json(
        &text("axis_proc.netlist.json"),
        &text("axis_proc.netlist.json.pre"),
        "axis_proc",
    )
    .unwrap();
    let schematic = rtl2sch::from_netlist_with_design(
        nl,
        rtl2sch::Options { top: "axis_proc".into(), bare: true, ..Default::default() },
        info,
    );
    (r, Built { schematic, files: vec![sv], notes: Vec::new() })
}

#[test]
fn the_spec_carries_the_timing_charts_and_what_the_recording_showed() {
    let d = std::env::temp_dir().join(format!("rtlscope-docs-spec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("sim")).unwrap();
    std::fs::copy(rtlscope_fixtures::path("fsm.sv"), d.join("fsm.sv")).unwrap();
    std::fs::copy(rtlscope_fixtures::wave("fsm.vcd"), d.join("sim/fsm.vcd")).unwrap();
    let timing = d.join("docs/timing");
    std::fs::create_dir_all(&timing).unwrap();
    std::fs::write(
        timing.join("fsm.start.wavedrom.json"),
        r#"{signal: [{name: 'start', wave: '010'}]}"#,
    )
    .unwrap();
    std::fs::write(
        timing.join("overview.wavedrom.json"),
        r#"{"signal": [{"name": "a", "wave": "01"}]}"#,
    )
    .unwrap();
    std::fs::write(timing.join("broken.wavedrom.json"), "nope").unwrap();
    let r = read(&[d.join("fsm.sv")]);
    let design = r.design.as_ref().unwrap();
    let w =
        spec::write(design, &d, &d.join("docs/spec"), Some(&timing), Some(&d.join("sim/fsm.vcd")))
            .unwrap();
    assert_eq!(w.index, "docs/spec/index.md");
    assert_eq!(w.timing, 2);
    assert_eq!(w.recorded, 1);
    assert_eq!(w.skipped.len(), 1, "{:?}", w.skipped);
    let page = std::fs::read_to_string(d.join("docs/spec/modules/fsm.md")).unwrap();
    assert!(page.contains("## Timing") && page.contains("### start"), "{page}");
    assert!(page.contains("in `sim/fsm.vcd`"), "{page}");
    let index = std::fs::read_to_string(d.join("docs/spec/index.md")).unwrap();
    assert!(index.contains("## Timing charts") && index.contains("### overview"), "{index}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_missing_dump_only_drops_the_comparison() {
    let d = std::env::temp_dir().join(format!("rtlscope-docs-nodump-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::copy(rtlscope_fixtures::path("fsm.sv"), d.join("fsm.sv")).unwrap();
    let r = read(&[d.join("fsm.sv")]);
    let design = r.design.as_ref().unwrap();
    let w =
        spec::write(design, &d, &d.join("docs/spec"), None, Some(&d.join("sim/gone.vcd"))).unwrap();
    assert_eq!(w.recorded, 0);
    assert!(w.warnings.iter().any(|m| m.contains("sim/gone.vcd が無い")), "{:?}", w.warnings);
    let abs = d.to_string_lossy().replace('\\', "/");
    assert!(w.warnings.iter().all(|m| !m.replace('\\', "/").contains(&abs)), "{:?}", w.warnings);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn both_are_written_and_the_design_links_to_the_spec() {
    let d = std::env::temp_dir().join(format!("rtlscope-docs-both-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (r, built) = axis_proc(&d);
    let project = Project { root: &d, read: &r, include_dirs: &[] };
    let w = rtlscope_docs::write_both(&project, &Tools::default(), None, Some(&built)).unwrap();
    assert!(w.complete(), "{:?} / {:?}", w.problem, w.spec_problem);
    assert_eq!(w.places, Places::of("axis_proc"));
    let out = w.output.as_ref().unwrap();
    assert!(out.rules_created);
    assert!(!out.lanes.is_empty());

    let md = std::fs::read_to_string(d.join("docs/design/axis_proc/index.md")).unwrap();
    assert!(md.contains("../../spec/modules/"), "設計書から仕様書へのリンクが無い");
    let html = std::fs::read_to_string(d.join("docs/design/axis_proc/index.html")).unwrap();
    assert!(html.contains("<svg"), "index.html に図が埋め込まれていない");
    // 置き場所が漏れていない（基準のフォルダからの相対パスになっている）
    let abs = d.to_string_lossy().replace('\\', "/");
    assert!(!html.replace('\\', "/").contains(&abs), "index.html に絶対パスが残っている");
    assert!(d.join("docs/design/rules.toml").is_file());
    assert!(d.join("docs/design/axis_proc/axis_proc.intent.md").is_file());
    assert!(d.join("docs/spec/index.md").is_file());

    // 2 回目：ルールの雛形は書き直さず、設計意図は消えない
    std::fs::write(d.join("docs/design/axis_proc/axis_proc.intent.md"), "# 人が書いた\n").unwrap();
    let again = rtlscope_docs::write_both(&project, &Tools::default(), None, Some(&built)).unwrap();
    assert!(!again.output.unwrap().rules_created);
    let intent =
        std::fs::read_to_string(d.join("docs/design/axis_proc/axis_proc.intent.md")).unwrap();
    assert!(intent.starts_with("# 人が書いた"), "{intent}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn bad_rules_are_reported_before_yosys_is_tried() {
    let d = std::env::temp_dir().join(format!("rtlscope-docs-rules-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (r, _) = axis_proc(&d);
    std::fs::create_dir_all(d.join("docs/design")).unwrap();
    std::fs::write(d.join("docs/design/rules.toml"), "[lanes]\norder = 3\n").unwrap();
    let project = Project { root: &d, read: &r, include_dirs: &[] };
    // Yosys は無い。それでも、先に読むルールの理由が返る
    let tools = Tools { yosys: Some("Z:/no/such/yosys.exe".into()), ..Default::default() };
    let w = rtlscope_docs::write_both(&project, &tools, None, None).unwrap();
    let p = w.problem.expect("ルールが読めないのに書いた");
    assert_eq!(p.kind, rtlscope_docs::ProblemKind::Rules, "{p:?}");
    assert_eq!(p.path.as_deref(), Some("docs/design/rules.toml"));
    assert!(w.spec.is_some(), "{:?}", w.spec_problem);
    // 読めないルールはそのまま（雛形で上書きしない）。Yosys は回していないので、その出力も無い
    assert_eq!(
        std::fs::read_to_string(d.join("docs/design/rules.toml")).unwrap(),
        "[lanes]\norder = 3\n"
    );
    assert!(w.yosys_log.is_none());
    assert!(!d.join("docs/design/axis_proc/axis_proc.yosys.log").exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_intent_that_is_not_utf8_stops_the_design_but_not_the_spec() {
    let d = std::env::temp_dir().join(format!("rtlscope-docs-sjis-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let (r, built) = axis_proc(&d);
    std::fs::create_dir_all(d.join("docs/design/axis_proc")).unwrap();
    let bad = [0x82u8, 0xa0, 0x82, 0xa2];
    std::fs::write(d.join("docs/design/axis_proc/axis_proc.intent.md"), bad).unwrap();
    let project = Project { root: &d, read: &r, include_dirs: &[] };
    let w = rtlscope_docs::write_both(&project, &Tools::default(), None, Some(&built)).unwrap();
    assert!(w.spec.is_some());
    let p = w.problem.expect("設計意図が読めないのに書いた");
    assert_eq!(p.kind, rtlscope_docs::ProblemKind::Intent);
    assert_eq!(p.path.as_deref(), Some("docs/design/axis_proc/axis_proc.intent.md"));
    assert_eq!(
        std::fs::read(d.join("docs/design/axis_proc/axis_proc.intent.md")).unwrap(),
        bad,
        "上書きした"
    );
    let _ = std::fs::remove_dir_all(&d);
}
