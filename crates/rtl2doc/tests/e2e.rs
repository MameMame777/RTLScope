//! Yosys を通す試験（Yosys が見つからなければ飛ばす）：ファイルと top から作って書く `generate` と CLI。

use std::path::PathBuf;
use std::process::Command;

use rtl2doc::{DotMode, GenerateInput, Rules, generate};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn out_dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rtl2doc-e2e").join(name);
    if d.exists() {
        std::fs::remove_dir_all(&d).expect("remove old output");
    }
    d
}

fn have_yosys() -> bool {
    if rtl2sch::frontend::yosys::locate(None).is_none() {
        eprintln!("skipping: yosys not found (set RTL2SCH_YOSYS or put yosys on PATH)");
        return false;
    }
    true
}

fn tree(dir: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).expect("read_dir").flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn generate_writes_the_documented_files_and_leaves_no_netlist() {
    if !have_yosys() {
        return;
    }
    let out = out_dir("axis");
    let input = GenerateInput {
        files: vec![fixtures().join("axis_proc.sv")],
        top: "axis_proc".into(),
        out: out.clone(),
        rules: Rules::default(),
        yosys: None,
        include_dirs: vec![],
        dot: DotMode::Auto,
    };
    let (doc, first) = generate(&input).expect("generate");
    let files = tree(&out);
    for must in [
        "index.md",
        "index.html",
        "axis_proc.intent.md",
        "img/overview.svg",
        "img/schematic_all.svg",
        "img/func_u_dp.svg",
        "img/fsm_u_ctrl_st.dot",
    ] {
        assert!(files.contains(&must.to_string()), "{must} が無い: {files:?}");
    }
    assert!(
        files
            .iter()
            .all(|f| !f.contains("netlist") && !f.ends_with(".json") && !f.ends_with(".pre")),
        "{files:?}"
    );
    assert!(!first.written.is_empty());
    // dot があれば状態遷移図が付く（無ければ表だけ）
    let has_dot = rtl2sch::fsm::locate_dot().is_some();
    assert_eq!(files.contains(&"img/fsm_u_ctrl_st.svg".to_string()), has_dot);
    assert_eq!(doc.index_md.contains("![u_ctrl.st](img/fsm_u_ctrl_st.svg)"), has_dot);

    // 設計意図は人が書く。書き換えたあとに作り直しても、消えない
    let intent = out.join("axis_proc.intent.md");
    let mine = std::fs::read_to_string(&intent)
        .unwrap()
        .replace("## 全体\n\n（未記入）", "## 全体\n\n私が書いた全体の説明");
    std::fs::write(&intent, &mine).unwrap();
    let (doc2, second) = generate(&input).expect("generate again");
    assert_eq!(std::fs::read_to_string(&intent).unwrap(), mine);
    assert!(doc2.index_md.contains("私が書いた全体の説明"));
    // 同じ入力で 2 回作ると、書き直すファイルは 1 つ（設計意図を反映した index.md / index.html）だけ
    assert!(
        second.written.iter().all(|f| f == "index.md" || f == "index.html"),
        "{:?}",
        second.written
    );
    let third = generate(&input).expect("generate third").1;
    assert!(third.written.is_empty(), "{:?}", third.written);
}

#[test]
fn cli_prints_the_summary_line_and_reports_errors() {
    if !have_yosys() {
        return;
    }
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_rtl2doc"));
    let out = out_dir("cli");
    let ok = Command::new(&exe)
        .arg(fixtures().join("mac_pipe.sv"))
        .args(["--top", "mac_pipe", "-o"])
        .arg(&out)
        .output()
        .expect("run");
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let stdout = String::from_utf8_lossy(&ok.stdout);
    assert!(stdout.starts_with("→ "), "{stdout}");
    assert!(
        stdout.contains("/index.md, index.html（機能: input, u_mul, acc, output, ctrl）"),
        "{stdout}"
    );
    assert!(out.join("index.md").exists());

    // 知らない top：失敗して、メッセージを出す（出力は作らない）
    let bad_out = out_dir("cli-bad");
    let bad = Command::new(&exe)
        .arg(fixtures().join("mac_pipe.sv"))
        .args(["--top", "nope", "-o"])
        .arg(&bad_out)
        .output()
        .expect("run");
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("エラー: ") && stderr.contains("nope"), "{stderr}");
    assert!(!bad_out.join("index.md").exists());

    // ルールの型が違う
    let rules = out.join("bad.toml");
    std::fs::write(&rules, "[schematic]\nlong_span = \"x\"\n").unwrap();
    let r = Command::new(&exe)
        .arg(fixtures().join("mac_pipe.sv"))
        .args(["--top", "mac_pipe", "-o"])
        .arg(&out)
        .arg("--rules")
        .arg(&rules)
        .output()
        .expect("run");
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("long_span"));
}
