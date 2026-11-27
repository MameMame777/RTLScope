//! include のフォルダ（`-I`）と作業フォルダ。Yosys が無ければ飛ばす。

use std::path::{Path, PathBuf};

use rtl2sch::{Frontend, YosysFrontend, script_with};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/include")
}

fn have_yosys() -> bool {
    if rtl2sch::frontend::yosys::locate(None).is_none() {
        eprintln!("skipping: yosys not found");
        return false;
    }
    true
}

#[test]
fn script_gets_an_include_flag_on_every_read_and_is_unchanged_without() {
    let files = [PathBuf::from("a.sv"), PathBuf::from("b.sv")];
    let json = Path::new("o.json");
    assert_eq!(
        script_with(&files, &[], "t", json),
        rtl2sch::frontend::yosys::script(&files, "t", json)
    );
    let s = script_with(&files, &[PathBuf::from(r"E:\proj\inc")], "t", json);
    assert!(
        s.starts_with(r#"read_verilog -sv -I E:/proj/inc "a.sv"; read_verilog -sv -I E:/proj/inc "b.sv"; hierarchy"#),
        "{s}"
    );
}

#[test]
fn include_dir_lets_yosys_resolve_an_include() {
    if !have_yosys() {
        return;
    }
    let files = [root().join("rtl/inc_top.sv")];
    // フォルダを渡さないと `include が見つからず失敗する
    assert!(YosysFrontend::default().netlist(&files, "inc_top").is_err());
    let fe = YosysFrontend { include_dirs: vec![root().join("inc")], ..Default::default() };
    let nl = fe.netlist(&files, "inc_top").expect("include を解決できる");
    let r = nl.nodes.iter().find(|n| n.name == "r").expect("FF r");
    // `WIDTH は 4
    assert_eq!(r.outs[0].bits.len(), 4);
}

#[test]
fn work_dir_makes_src_relative_and_resolves_relative_inputs_and_includes() {
    if !have_yosys() {
        return;
    }
    let fe = YosysFrontend {
        work_dir: Some(root()),
        include_dirs: vec![PathBuf::from("inc")],
        ..Default::default()
    };
    let nl = fe.netlist(&[PathBuf::from("rtl/inc_top.sv")], "inc_top").expect("相対パスで回せる");
    let r = nl.nodes.iter().find(|n| n.name == "r").expect("FF r");
    let src = r.src.as_deref().expect("src");
    assert!(src.starts_with("rtl/inc_top.sv:"), "src が相対パス: {src}");
    // 入力が作業フォルダに無ければ、Yosys を起こす前に断る
    let e = fe.netlist(&[PathBuf::from("rtl/none.sv")], "inc_top").unwrap_err();
    assert!(matches!(e, rtl2sch::Error::InputNotFound { .. }), "{e}");
}

#[test]
fn include_dir_with_a_space_is_refused_before_yosys_runs() {
    let fe = YosysFrontend { include_dirs: vec![PathBuf::from("my inc")], ..Default::default() };
    let e = fe.netlist(&[root().join("rtl/inc_top.sv")], "inc_top").unwrap_err();
    assert!(matches!(e, rtl2sch::Error::InvalidPath { .. }), "{e}");
}
