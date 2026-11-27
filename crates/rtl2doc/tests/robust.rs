//! 壊れた入力・書き込みの失敗・絶対パス・パラメータの表記など、設計書を作る入口の堅さの試験。

use std::path::{Path, PathBuf};

use rtl2doc::{
    DocOptions, DotMode, Error, GenerateInput, Rules, build_document, generate, write_document,
};
use rtl2sch::{Options, from_netlist_with_design, netlist_and_design_from_json};

fn manifest() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn out_dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rtl2doc-robust").join(name);
    if d.exists() {
        std::fs::remove_dir_all(&d).expect("remove old output");
    }
    std::fs::create_dir_all(&d).expect("mkdir");
    d
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(manifest().join("tests/fixtures").join(name))
        .expect("fixture")
        .replace("\r\n", "\n")
}

fn schematic(name: &str) -> rtl2sch::Schematic {
    let (nl, design) = netlist_and_design_from_json(
        &fixture(&format!("{name}.netlist.json")),
        &fixture(&format!("{name}.netlist.json.pre")),
        name,
    )
    .expect("netlist");
    from_netlist_with_design(nl, Options { top: name.to_string(), ..Options::default() }, design)
}

fn input(out: &Path, top: &str) -> GenerateInput {
    GenerateInput {
        files: vec![manifest().join("tests/fixtures/mac_pipe.sv")],
        top: top.into(),
        out: out.to_path_buf(),
        rules: Rules::default(),
        yosys: None,
        include_dirs: vec![],
        dot: DotMode::Off,
    }
}

fn have_yosys() -> bool {
    rtl2sch::frontend::yosys::locate(None).is_some()
}

// ---- 設計意図のファイルが UTF-8 でない

#[test]
fn a_non_utf8_intent_file_stops_everything_and_is_not_overwritten() {
    // Shift_JIS と Latin-1。節が足りなくても、何も書かない（文字化けした全文で上書きしない）
    let cases: [(&str, Vec<u8>); 2] = [
        ("sjis", vec![b'#', b' ', b't', b'\n', b'\n', 0x83, 0x65, 0x83, 0x58, 0x83, 0x67, b'\n']),
        ("latin1", b"## \xe5\x85\xa8\xe4\xbd\x93\n\ncaf\xe9\n".to_vec()),
    ];
    for (name, bytes) in cases {
        let out = out_dir(name);
        let path = out.join("mac_pipe.intent.md");
        std::fs::write(&path, &bytes).unwrap();
        // Yosys を回す前に止まる（Yosys が無くても同じ）
        let err = generate(&input(&out, "mac_pipe")).expect_err("UTF-8 でないので止まる");
        assert!(
            matches!(&err, Error::IntentNotUtf8 { path: p, .. } if p == &path),
            "{name}: {err:?}"
        );
        assert!(err.to_string().contains("UTF-8"), "{err}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}: 設計意図のファイルを書き換えた");
        let names: Vec<String> = std::fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["mac_pipe.intent.md"], "{name}: ほかのファイルを書いた");
    }
    // 読むだけの入口も同じ
    assert!(matches!(rtl2doc::read_intent(&out_dir("sjis").join("none.md")), Ok(None)));
}

// ---- top の名前

#[test]
fn a_top_that_could_escape_the_output_folder_is_refused() {
    for top in ["..", "../x", "a/b", "a\\b", "c:x", "x..y", ""] {
        let out = out_dir("badtop");
        let err = generate(&input(&out, top)).expect_err(top);
        assert!(matches!(err, Error::UnsafeTop { .. }), "{top}: {err:?}");
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0, "{top}: 何か書いた");
    }
    // 書く入口でも（Document の top を書き換えた）
    let sch = schematic("mac_pipe");
    let mut doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions { dot: DotMode::Off, ..Default::default() },
    );
    doc.top = "..\\evil".into();
    let out = out_dir("badtop2");
    assert!(matches!(write_document(&doc, &out), Err(Error::UnsafeTop { .. })));
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
}

// ---- 書く順

#[test]
fn writing_stops_at_the_first_failure_and_index_md_comes_last() {
    let sch = schematic("mac_pipe");
    let doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions { dot: DotMode::Off, ..Default::default() },
    );
    let out = out_dir("order");
    // index.md の場所がフォルダ：そこで書けない。設計意図と図は先に書き、index.html は（index.md の後なので）書かない
    std::fs::create_dir_all(out.join("index.md")).unwrap();
    assert!(write_document(&doc, &out).is_err());
    assert!(out.join("mac_pipe.intent.md").exists() && out.join("img/overview.svg").exists());
    assert!(!out.join("index.html").exists(), "失敗した先を書いた");
    // 図の置き場所（img）がファイルで書けない：index.md も index.html も書かない
    let out = out_dir("order2");
    std::fs::write(out.join("img"), "file").unwrap();
    assert!(write_document(&doc, &out).is_err());
    assert!(
        !out.join("index.md").exists() && !out.join("index.html").exists(),
        "図より先に index を書いた"
    );
}

// ---- 絶対パス

#[test]
fn no_absolute_path_of_the_sources_is_left_in_any_output() {
    // 置き場所のフォルダの名前が、出力のどこにも出ない
    let work = out_dir("abs");
    let secret = work.join("secret_folder_name_77").join("rtl");
    std::fs::create_dir_all(&secret).unwrap();
    let src = secret.join("mac_pipe.sv");
    std::fs::copy(manifest().join("tests/fixtures/mac_pipe.sv"), &src).unwrap();
    // 名前に絶対パス（Yosys の `$eq$<パス>:<行>$<番号>`）が入っている設計を模す
    let mut sch = schematic("mac_pipe");
    let abs = src.to_string_lossy().replace('\\', "/");
    for n in sch.netlist.nodes.iter_mut().filter(|n| n.kind == rtl2sch::netlist::NodeKind::Ff) {
        n.name = format!("{}${abs}:12$3", n.name);
    }
    let missing = secret.join("gone.sv");
    let files = vec![src.clone(), missing];
    let doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions {
            files: &files,
            dot: DotMode::Off,
            base_dir: Some(&work.join("secret_folder_name_77")),
            ..Default::default()
        },
    );
    let out = work.join("out");
    write_document(&doc, &out).unwrap();
    let mut all = String::new();
    for e in walk(&out) {
        all.push_str(&String::from_utf8_lossy(&std::fs::read(&e).unwrap()));
    }
    assert!(!all.contains("secret_folder_name_77"), "置き場所が出力に残った");
    // 名前の中のパスは、基準からの相対パスになって残る（試験が空振りでないこと）
    assert!(all.contains("rtl/mac_pipe.sv:12$3"), "名前が出力に出ていない");
    assert!(
        doc.warnings.iter().any(|w| w.contains("gone.sv") && !w.contains("secret")),
        "{:?}",
        doc.warnings
    );
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() { out.extend(walk(&p)) } else { out.push(p) }
    }
    out
}

#[test]
fn generate_from_an_absolute_path_leaves_no_folder_name_in_the_output() {
    if !have_yosys() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let work = out_dir("abs_cli");
    let src_dir = work.join("distinct_src_dir_91");
    std::fs::create_dir_all(&src_dir).unwrap();
    let src = src_dir.join("sym.sv");
    std::fs::copy(manifest().join("tests/fixtures/sym.sv"), &src).unwrap();
    let mut inp = input(&work.join("out"), "sym");
    inp.files = vec![src];
    inp.dot = DotMode::Auto;
    generate(&inp).expect("generate");
    for f in walk(&work.join("out")) {
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).into_owned();
        assert!(!text.contains("distinct_src_dir_91"), "{} に置き場所が出た", f.display());
        assert!(
            !text.contains(&work.to_string_lossy().replace('\\', "/")),
            "{} に絶対パスが出た",
            f.display()
        );
    }
}

// ---- 情報

#[test]
fn a_schematic_without_design_info_says_so_in_the_info_lines() {
    let (nl, _) = netlist_and_design_from_json(
        &fixture("axis_proc.netlist.json"),
        &fixture("axis_proc.netlist.json.pre"),
        "axis_proc",
    )
    .unwrap();
    let sch = rtl2sch::from_netlist(nl, Options { top: "axis_proc".into(), ..Options::default() });
    let doc = build_document(
        &sch,
        &Rules::default(),
        &DocOptions { dot: DotMode::Off, ..Default::default() },
    );
    assert!(
        doc.info.iter().any(|i| i.contains("ポートとパラメータの表は出していない")),
        "{:?}",
        doc.info
    );
    assert!(doc.index_md.contains("- ℹ ポートとパラメータの表は出していない"));
    // 情報のある Schematic では出ない
    let full = build_document(
        &schematic("axis_proc"),
        &Rules::default(),
        &DocOptions { dot: DotMode::Off, ..Default::default() },
    );
    assert!(!full.info.iter().any(|i| i.contains("ポートとパラメータの表")));
}

// ---- パラメータの表記

#[test]
fn parameters_with_x_or_wide_values_are_kept_as_written() {
    if !have_yosys() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let dir = out_dir("params");
    let sv = dir.join("p.sv");
    let wide = "1".repeat(65);
    std::fs::write(
        &sv,
        format!(
            "module p #(parameter W = 8, parameter [3:0] MODE = 4'b10x0, parameter [3:0] ZZ = 4'bzzzz, parameter [64:0] BIG = 65'h1ffffffffffffffff, parameter [63:0] OK64 = 64'hffffffffffffffff)\n\
             (input logic clk, input logic [W-1:0] d, output logic [W-1:0] q);\n  always_ff @(posedge clk) q <= d;\nendmodule\n// {wide}\n"
        ),
    )
    .unwrap();
    let mut inp = input(&dir.join("out"), "p");
    inp.files = vec![sv];
    let (doc, _) = generate(&inp).expect("generate");
    let md = &doc.index_md;
    assert!(md.contains("| MODE | 4'b10x0 |"), "{md}");
    assert!(md.contains("| ZZ | 4'bzzzz |"), "{md}");
    assert!(md.contains(&format!("| BIG | 65'b{} |", "1".repeat(65))), "{md}");
    assert!(md.contains("| OK64 | 18446744073709551615 |") && md.contains("| W | 8 |"), "{md}");
}
