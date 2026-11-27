//! Yosys のスクリプトに入る文字列（`--top`・パス）の確かめと、エラーの文の形、SVG が書けないときの標準出力、
//! `--top` の候補、`RTL2SCH_DOT` の空。`tests/errors.rs` の続き。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rtl2sch::frontend::yosys::{locate, validate_path, validate_top};
use rtl2sch::{Error, Frontend, YosysFrontend, netlist_from_json};

fn tmp(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rtl2sch-si-{tag}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn mac_pipe_sv() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mac_pipe.sv")
}

fn yosys_found() -> bool {
    locate(None).is_some()
}

fn fake_yosys() -> PathBuf {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rtl2sch"));
    let name = format!("fake_yosys{}", std::env::consts::EXE_SUFFIX);
    let p = bin.parent().expect("bin dir").join("examples").join(name);
    assert!(p.is_file(), "fake_yosys is not built: {}", p.display());
    p
}

fn cli() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rtl2sch"));
    c.env_remove("RTL2SCH_YOSYS").env_remove("RTL2SCH_DOT").env_remove("RTL2SCH_DOT_TIMEOUT");
    c
}

fn stderr_of(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn assert_clean_failure(o: &Output) -> String {
    let err = stderr_of(o);
    assert!(!o.status.success(), "must fail: {err}");
    assert_eq!(o.status.code(), Some(1), "exit code: {err}");
    assert!(!err.contains("panicked"), "panic: {err}");
    assert!(err.contains("エラー:"), "message: {err}");
    assert!(o.stdout.is_empty(), "nothing on stdout when failing");
    err
}

// ---------------------------------------------------------------- コマンド注入

const INJECTION: &str = "top; exec -- cmd /c echo hi > injected.txt; hierarchy -top top";

#[test]
fn a_top_name_that_would_inject_yosys_commands_is_refused_before_yosys_starts() {
    let d = tmp("inject");
    let out = d.join("a.sch.svg");
    // 偽の Yosys は、起動されれば JSON を書く。書かれていなければ起動されていない
    let o = cli()
        .current_dir(&d)
        .arg(mac_pipe_sv())
        .args(["--top", INJECTION, "--yosys"])
        .arg(fake_yosys())
        .arg("-o")
        .arg(&out)
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("モジュール名") && err.contains("使えない"), "{err}");
    assert!(!d.join("injected.txt").exists());
    assert!(!d.join("a.sch.netlist.json").exists(), "Yosys must not have been started");
    assert!(!out.exists());

    let fe = YosysFrontend {
        yosys: Some(fake_yosys()),
        json_path: Some(d.join("n.json")),
        ..Default::default()
    };
    for bad in [INJECTION, "a b", "a;b", "a\"b", "a'b", "a\nb", "a#b", "a`b", "", "-top", "a\tb"] {
        let e = fe.netlist(&[mac_pipe_sv()], bad).expect_err("must fail");
        assert!(matches!(&e, Error::InvalidTop { top, .. } if top == bad), "{bad:?}: {e:?}");
    }
    assert!(!d.join("n.json").exists(), "Yosys must not have been started");
}

#[test]
fn ordinary_and_yosys_style_top_names_are_accepted() {
    for ok in ["mac_pipe", "_a1", "top1", "top$x", "a.b", "$paramod\\mod\\W=8", "\\ext_id", "A:B"] {
        validate_top(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    // 通った名前は Yosys まで進む（偽の Yosys が壊れた JSON を書くので Json になる）
    let d = tmp("okname");
    let fe = YosysFrontend {
        yosys: Some(fake_yosys()),
        json_path: Some(d.join("n.json")),
        ..Default::default()
    };
    for ok in ["top$x", "_a1"] {
        let e = fe.netlist(&[mac_pipe_sv()], ok).expect_err("fake yosys writes broken json");
        assert!(matches!(e, Error::Json { .. }), "{ok}: {e:?}");
    }
}

#[test]
fn paths_that_break_the_script_quoting_are_refused() {
    for bad in ["a\"b.sv", "a\nb.sv", "a\rb.sv", "a\0b.sv"] {
        assert!(matches!(validate_path(Path::new(bad)), Err(Error::InvalidPath { .. })), "{bad:?}");
    }
    // 引用の中なら安全な文字は通る
    for ok in ["a b.sv", "a;b.sv", "a#b.sv", "dir with space/x_1$.sv", "日本語.sv"] {
        validate_path(Path::new(ok)).unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    // 出力先（JSON を書く場所）が引用を破るなら、Yosys を起動しない
    let d = tmp("badpath");
    let fe = YosysFrontend {
        yosys: Some(fake_yosys()),
        json_path: Some(d.join("a\"b.json")),
        ..Default::default()
    };
    let e = fe.netlist(&[mac_pipe_sv()], "top").expect_err("must fail");
    assert!(matches!(e, Error::InvalidPath { .. }), "{e:?}");
    assert!(!d.join("a\"b.json").exists());
}

/// 引用の中の `;`・`#`・空白は、スクリプトとして分かれずに Yosys に渡る（入力ファイル名と出力先のフォルダ名）。
#[test]
fn quoted_paths_with_semicolons_and_spaces_reach_yosys_intact() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("oddnames");
    let dir = d.join("in; dir #1");
    std::fs::create_dir_all(&dir).expect("dir");
    let sv = dir.join("a;b c.sv");
    std::fs::copy(mac_pipe_sv(), &sv).expect("copy");
    let out = d.join("o; p").join("x.sch.svg");
    let o = cli().arg(&sv).args(["--top", "mac_pipe", "-o"]).arg(&out).output().expect("run");
    assert!(o.status.success(), "{}", stderr_of(&o));
    assert!(out.is_file());
}

// ---------------------------------------------------------------- 文の形

#[test]
fn error_messages_have_no_stray_spaces_and_no_unfitting_hints() {
    let e = Error::InputNotFound { path: PathBuf::from("nofile.sv") };
    assert!(e.to_string().contains("（nofile.sv）。"), "{e}");
    let e =
        Error::YosysSpecNotFound { origin: "--yosys".into(), path: PathBuf::from("nope/yosys") };
    assert!(e.to_string().contains("（nope/yosys）。"), "{e}");
    let e = netlist_from_json("{ \"modules\": ", "{\"modules\":{}}", "top").expect_err("must fail");
    assert!(e.to_string().starts_with("ネットリスト（netlist.json）が"), "{e}");
    // 出力先がフォルダのとき、権限の話は付けない
    let d = tmp("folderout");
    let o =
        cli().arg(mac_pipe_sv()).args(["--top", "mac_pipe", "-o"]).arg(&d).output().expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("出力先がフォルダ") && !err.contains("権限"), "{err}");
}

#[test]
fn a_yosys_failure_that_is_not_a_syntax_error_is_not_called_one() {
    let e = Error::YosysFailed {
        status: "exit code: 1".into(),
        stdout: String::new(),
        stderr: "ERROR: Can't open output file `x.json' for writing: Invalid argument\n".into(),
    };
    let t = e.to_string();
    assert!(t.contains("開けなかった") && !t.contains("文法エラー"), "{t}");
    let e = Error::YosysFailed {
        status: "exit code: 1".into(),
        stdout: String::new(),
        stderr: "a.sv:2: ERROR: syntax error\n".into(),
    };
    assert!(e.to_string().contains("文法エラー"), "{e}");
}

// ---------------------------------------------------------------- SVG が書けないとき

/// 出力の SVG を別のプロセスが排他で開いていて書けないとき、終了コードは 1 で、標準出力は空（段数表を出さない）。
#[cfg(windows)]
#[test]
fn when_the_svg_cannot_be_written_nothing_goes_to_stdout() {
    use std::os::windows::fs::OpenOptionsExt;
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("locked");
    let out = d.join("x.sch.svg");
    // 共有なし（share_mode(0)）で開いておく。読み取り専用の事前判定はすり抜けるが、書き込みは失敗する
    let _held = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(&out)
        .expect("lock");
    let o =
        cli().arg(mac_pipe_sv()).args(["--top", "mac_pipe", "-o"]).arg(&out).output().expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("x.sch.svg"), "{err}");
}

// ---------------------------------------------------------------- RTL2SCH_DOT が空

#[test]
fn an_empty_rtl2sch_dot_means_not_set() {
    if !yosys_found() || rtl2sch::fsm::locate_dot().is_none() {
        eprintln!("skipping: yosys or dot not found");
        return;
    }
    let d = tmp("emptydot");
    let out = d.join("x.sch.svg");
    let o = cli()
        .env("RTL2SCH_DOT", "")
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(&out)
        .output()
        .expect("run");
    assert!(o.status.success(), "{}", stderr_of(&o));
    assert!(d.join("x.sch.fsm_state.svg").is_file(), "dot was found on PATH: {}", stderr_of(&o));
}

// ---------------------------------------------------------------- ライブラリの出力先と --top の候補

#[test]
fn the_library_creates_the_folder_for_the_json_it_asks_yosys_to_write() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("libdir");
    let json = d.join("no/such/dir/n.json");
    let fe = YosysFrontend { yosys: None, json_path: Some(json.clone()), ..Default::default() };
    let nl = fe.netlist(&[mac_pipe_sv()], "mac_pipe").expect("netlist");
    assert!(nl.has_logic());
    assert!(json.is_file());
}

#[test]
fn the_candidates_for_a_missing_top_come_from_yosys_not_from_scanning_the_text() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("cands2");
    let sv = d.join("m.sv");
    std::fs::write(
        &sv,
        "// module commented_out;\n`ifdef NOPE\nmodule disabled(input a, output b); assign b = a; endmodule\n`endif\nmodule real_one(input a, output b);\n  localparam S = \"module in_string\";\n  assign b = a;\nendmodule\n",
    )
    .expect("write");
    let fe = YosysFrontend { yosys: None, json_path: Some(d.join("n.json")), ..Default::default() };
    match fe.netlist(&[sv], "nope").expect_err("must fail") {
        Error::MissingModule { found, .. } => assert_eq!(found, vec!["real_one".to_string()]),
        other => panic!("{other:?}"),
    }
    assert!(!d.join("n.json.modules.json").exists(), "the temporary file is removed");
}
