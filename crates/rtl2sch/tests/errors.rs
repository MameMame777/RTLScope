//! エラー処理の試験。外から来る入力（ファイル・Yosys・JSON）が悪いときに、
//! 「何が悪いか・どうすればよいか」が分かる日本語のメッセージが出て、panic せず、終了コードが 0 以外になること。
//! ライブラリ側は、呼び出し側が場合分けできる `Error` の種類で返ること。
//!
//! Yosys が要る試験は、見つからなければ飛ばす（`yosys_found`）。偽の Yosys（`examples/fake_yosys.rs`）を使うものは
//! Yosys が無くても動く。`.cmd` の Yosys の試験は Windows だけで動かす。

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rtl2sch::frontend::yosys::locate;
use rtl2sch::{
    Error, Frontend, Netlist, Options, YosysFrontend, build, netlist_from_files, netlist_from_json,
};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn tmp(tag: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rtl2sch-err-{tag}"));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp dir");
    d
}

fn mac_pipe_sv() -> PathBuf {
    dir().join("fixtures/mac_pipe.sv")
}

fn yosys_found() -> bool {
    locate(None).is_some()
}

/// 試験用の偽の Yosys（`examples/fake_yosys.rs`）。
fn fake_yosys() -> PathBuf {
    let bin = PathBuf::from(env!("CARGO_BIN_EXE_rtl2sch"));
    let name = format!("fake_yosys{}", std::env::consts::EXE_SUFFIX);
    let p = bin.parent().expect("bin dir").join("examples").join(name);
    assert!(
        p.is_file(),
        "fake_yosys is not built (cargo test -p rtl2sch builds examples): {}",
        p.display()
    );
    p
}

fn cli() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rtl2sch"));
    c.env_remove("RTL2SCH_YOSYS")
        .env_remove("RTL2SCH_DOT")
        .env_remove("RTL2SCH_DOT_TIMEOUT");
    c
}

fn stderr_of(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// 失敗していて（終了コード 0 以外）、panic せず、`エラー:` で始まる日本語のメッセージを標準エラーに出し、標準出力は空。
fn assert_clean_failure(o: &Output) -> String {
    let err = stderr_of(o);
    assert!(!o.status.success(), "must fail: {err}");
    assert_eq!(o.status.code(), Some(1), "exit code: {err}");
    assert!(
        !err.contains("panicked") && !err.contains("RUST_BACKTRACE"),
        "panic: {err}"
    );
    assert!(err.contains("エラー:"), "message: {err}");
    assert!(o.stdout.is_empty(), "nothing on stdout when failing");
    err
}

// ---------------------------------------------------------------- 入力ファイル

#[test]
fn a_missing_input_file_is_reported_before_yosys_runs() {
    let d = tmp("nofile");
    let missing = d.join("nope.sv");
    let o = cli()
        .arg(&missing)
        .args(["--top", "t", "-o"])
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(
        err.contains("入力ファイルが無い") && err.contains("nope.sv"),
        "{err}"
    );
    assert!(err.contains("確かめて"), "what to do: {err}");

    let fe = YosysFrontend {
        yosys: Some(fake_yosys()),
        json_path: None,
        ..Default::default()
    };
    let e = fe
        .netlist(std::slice::from_ref(&missing), "t")
        .expect_err("must fail");
    assert!(
        matches!(&e, Error::InputNotFound { path } if path == &missing),
        "{e:?}"
    );
    // 入力の確認は Yosys の探索より先（Yosys が無くても、ファイルが無いことを先に言う）
    let fe = YosysFrontend {
        yosys: Some(PathBuf::from("no-such-yosys")),
        json_path: None,
        ..Default::default()
    };
    let e = fe
        .netlist(std::slice::from_ref(&missing), "t")
        .expect_err("must fail");
    assert!(matches!(e, Error::InputNotFound { .. }), "{e:?}");
}

#[test]
fn a_directory_given_as_an_input_file_is_reported_like_a_missing_one() {
    let d = tmp("dirinput");
    let o = cli()
        .arg(&d)
        .args(["--top", "t", "-o"])
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("入力ファイルが無い"), "{err}");
}

// ---------------------------------------------------------------- --top

#[test]
fn a_missing_top_module_names_the_modules_that_exist() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("notop");
    let o = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "no_such_top", "-o"])
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(
        err.contains("モジュール no_such_top が見つからない"),
        "{err}"
    );
    assert!(
        err.contains("mac_pipe"),
        "the existing module name is listed: {err}"
    );
    assert!(err.contains("--top"), "{err}");

    let fe = YosysFrontend {
        yosys: None,
        json_path: None,
        ..Default::default()
    };
    let e = fe
        .netlist(&[mac_pipe_sv()], "no_such_top")
        .expect_err("must fail");
    match e {
        Error::MissingModule { top, found } => {
            assert_eq!(top, "no_such_top");
            assert!(found.iter().any(|m| m == "mac_pipe"), "{found:?}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_json_without_the_top_module_lists_the_modules_it_has() {
    let main = r#"{"modules":{"a":{"ports":{},"cells":{},"netnames":{}},"b":{"ports":{},"cells":{},"netnames":{}}}}"#;
    let e = netlist_from_json(main, main, "c").expect_err("must fail");
    match &e {
        Error::MissingModule { top, found } => {
            assert_eq!(top, "c");
            assert_eq!(found, &["a".to_string(), "b".to_string()]);
        }
        other => panic!("{other:?}"),
    }
    assert!(e.to_string().contains("ある名前: a, b"), "{e}");
}

// ---------------------------------------------------------------- 文法エラー

#[test]
fn a_syntax_error_shows_the_tail_of_the_yosys_output_and_saves_the_whole_text() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("syntax");
    let sv = d.join("bad.sv");
    std::fs::write(
        &sv,
        "module bad(input a, output b);\n  assign b = a +;\nendmodule\n",
    )
    .expect("write");
    let out = d.join("x.sch.svg");
    let o = cli()
        .arg(&sv)
        .args(["--top", "bad", "-o"])
        .arg(&out)
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("文法エラー"), "{err}");
    assert!(
        err.contains("ERROR: syntax error"),
        "the line that matters is shown: {err}"
    );
    assert!(err.contains("bad.sv:2"), "with the place: {err}");
    let log = d.join("x.sch.yosys.log");
    assert!(
        err.contains("x.sch.yosys.log"),
        "says where the whole text is: {err}"
    );
    let text = std::fs::read_to_string(&log).expect("the log file");
    assert!(text.contains("ERROR: syntax error"), "{text}");
    assert!(!out.exists(), "no schematic is written");

    // 次に成功したら、古い全文は残さない
    let ok = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(&out)
        .output()
        .expect("run");
    assert!(ok.status.success(), "{}", stderr_of(&ok));
    assert!(!log.exists(), "the stale log is removed");
}

#[test]
fn a_long_yosys_output_is_cut_to_its_tail_but_kept_whole_in_the_error() {
    let stderr: String = (1..=100).map(|i| format!("line {i}\n")).collect();
    let e = Error::YosysFailed {
        status: "exit code: 1".into(),
        stdout: "out\n".into(),
        stderr: stderr.clone(),
    };
    let shown = e.to_string();
    assert!(
        shown.contains("line 100") && shown.contains("line 71"),
        "{shown}"
    );
    assert!(
        !shown.contains("line 70\n") && !shown.ends_with("line 70"),
        "only the last 30 lines: {shown}"
    );
    assert!(shown.contains("前の 70 行は省略"), "{shown}");
    let all = e.yosys_log().expect("the whole text");
    assert!(
        all.contains("line 1\n") && all.contains("line 100") && all.contains("out"),
        "{all}"
    );
    assert!(
        Error::NothingToDraw { top: "t".into() }
            .yosys_log()
            .is_none()
    );
}

#[test]
fn a_failing_yosys_with_no_stderr_shows_its_stdout_tail() {
    let e = Error::YosysFailed {
        status: "exit code: 2".into(),
        stdout: "only stdout\n".into(),
        stderr: String::new(),
    };
    assert!(e.to_string().contains("only stdout"), "{e}");
}

// ---------------------------------------------------------------- Yosys が無い

#[test]
fn yosys_not_found_lists_where_it_looked_in_order() {
    let d = tmp("noyosys");
    let empty = d.join("empty-path");
    std::fs::create_dir_all(&empty).expect("dir");
    let o = cli()
        .env("PATH", &empty)
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    let at = |s: &str| err.find(s).unwrap_or_else(|| panic!("{s} missing: {err}"));
    assert!(
        at("--yosys") < at("RTL2SCH_YOSYS")
            && at("RTL2SCH_YOSYS") < at("PATH の yosys")
            && at("PATH の yosys") < at("yowasp-yosys"),
        "{err}"
    );
    assert!(err.contains("指定してください"), "what to do: {err}");

    // 空の環境変数は「指定なし」と同じ
    let o = cli()
        .env("PATH", &empty)
        .env("RTL2SCH_YOSYS", "")
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    assert!(stderr_of(&o).contains("探した順"), "{}", stderr_of(&o));
}

#[test]
fn a_yosys_path_that_does_not_exist_is_not_replaced_by_another_yosys() {
    let d = tmp("badyosys");
    let missing = d.join("no-such-yosys.exe");
    let o = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "--yosys"])
        .arg(&missing)
        .arg("-o")
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(
        err.contains("--yosys で指定された yosys が無い") && err.contains("no-such-yosys"),
        "{err}"
    );

    let o = cli()
        .env("RTL2SCH_YOSYS", &missing)
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(
        err.contains("環境変数 RTL2SCH_YOSYS で指定された yosys が無い"),
        "{err}"
    );

    let fe = YosysFrontend {
        yosys: Some(missing.clone()),
        json_path: None,
        ..Default::default()
    };
    let e = fe
        .netlist(&[mac_pipe_sv()], "mac_pipe")
        .expect_err("must fail");
    assert!(
        matches!(&e, Error::YosysSpecNotFound { origin, path } if origin == "--yosys" && path == &missing),
        "{e:?}"
    );
}

#[test]
fn a_yosys_that_cannot_be_started_is_reported_as_such() {
    let d = tmp("notexe");
    let not_exe = d.join("yosys.exe");
    std::fs::write(&not_exe, "this is not an executable").expect("write");
    let fe = YosysFrontend {
        yosys: Some(not_exe),
        json_path: None,
        ..Default::default()
    };
    let e = fe
        .netlist(&[mac_pipe_sv()], "mac_pipe")
        .expect_err("must fail");
    assert!(matches!(e, Error::YosysSpawn { .. }), "{e:?}");
    assert!(e.to_string().contains("起動できない"), "{e}");
}

// ---------------------------------------------------------------- 出力先

#[test]
fn an_output_path_that_cannot_be_written_is_reported_before_yosys_runs() {
    let d = tmp("outputs");
    // 親にあたるものがファイル
    let file = d.join("afile");
    std::fs::write(&file, "x").expect("write");
    let o = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(file.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(
        err.contains("afile") && err.contains("読み書きできない"),
        "{err}"
    );

    // 出力先がフォルダ
    let o = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(&d)
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("出力先がフォルダ"), "{err}");

    // 読み取り専用のファイル
    let ro = d.join("ro.svg");
    std::fs::write(&ro, "old").expect("write");
    let mut perm = std::fs::metadata(&ro).expect("meta").permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&ro, perm).expect("set readonly");
    let o = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(&ro)
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("読み取り専用"), "{err}");
    assert_eq!(std::fs::read_to_string(&ro).expect("read"), "old");
    let mut perm = std::fs::metadata(&ro).expect("meta").permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(false);
    std::fs::set_permissions(&ro, perm).expect("clear readonly");
}

#[test]
fn a_missing_output_folder_is_created() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("newdir");
    let out = d.join("a/b/c/x.sch.svg");
    let o = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "mac_pipe", "-o"])
        .arg(&out)
        .output()
        .expect("run");
    assert!(o.status.success(), "{}", stderr_of(&o));
    assert!(out.is_file());
}

// ---------------------------------------------------------------- 壊れた JSON・壊れた $fsm・描くものが無い設計

#[test]
fn a_broken_netlist_json_is_an_error_not_a_panic() {
    for broken in [
        "",
        "{ \"modules\": ",
        "[]",
        "null",
        "{\"modules\": 3}",
        "{\"modules\":{\"top\":{\"cells\":{\"c\":{\"type\":5}}}}}",
    ] {
        let r = netlist_from_json(broken, "{\"modules\":{}}", "top");
        // 壊れた文字列は Json、読めても modules が空・型が違うものは Json か MissingModule
        assert!(
            matches!(r, Err(Error::Json { .. } | Error::MissingModule { .. })),
            "{broken:?} -> {r:?}"
        );
        if broken.is_empty() || broken.starts_with("{ ") {
            assert!(matches!(r, Err(Error::Json { .. })), "{broken:?} -> {r:?}");
        }
    }
    let e = netlist_from_json("{ \"modules\": ", "{\"modules\":{}}", "top").expect_err("must fail");
    assert!(
        e.to_string().contains("JSON") && e.to_string().contains("netlist.json"),
        "{e}"
    );
    let e =
        netlist_from_json("{\"modules\":{\"top\":{}}}", "{ broken", "top").expect_err("must fail");
    assert!(e.to_string().contains(".pre"), "which file is broken: {e}");
}

#[test]
fn a_broken_netlist_file_is_reported_with_its_name() {
    let d = tmp("brokenfile");
    let p = d.join("n.json");
    std::fs::write(&p, "{ \"modules\": ").expect("write");
    std::fs::write(d.join("n.json.pre"), "{\"modules\":{}}").expect("write");
    let e = netlist_from_files(&p, "top").expect_err("must fail");
    assert!(matches!(e, Error::Json { .. }), "{e:?}");
    // .pre が無い
    std::fs::remove_file(d.join("n.json.pre")).expect("rm");
    let e = netlist_from_files(&p, "top").expect_err("must fail");
    assert!(
        matches!(&e, Error::Io { path, .. } if path.to_string_lossy().ends_with("n.json.pre")),
        "{e:?}"
    );
}

#[test]
fn a_yosys_that_writes_a_broken_json_makes_the_cli_fail_cleanly() {
    let d = tmp("fakejson");
    let o = cli()
        .arg(mac_pipe_sv())
        .args(["--top", "top", "--yosys"])
        .arg(fake_yosys())
        .arg("-o")
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(
        err.contains("JSON") && err.contains("netlist.json"),
        "{err}"
    );
    assert!(!d.join("a.svg").exists());

    // Yosys 自身が失敗する場合
    let o = cli()
        .env("FAKE_YOSYS_FAIL", "1")
        .arg(mac_pipe_sv())
        .args(["--top", "top", "--yosys"])
        .arg(fake_yosys())
        .arg("-o")
        .arg(d.join("b.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(
        err.contains("fake yosys failing on purpose") && err.contains("b.yosys.log"),
        "{err}"
    );
}

/// FF も組み合わせ回路も無い設計（ポートだけ）。Yosys を使わず、ネットリストを返すだけのフロントエンドで確かめる。
struct Canned(String);

impl Frontend for Canned {
    fn netlist(&self, _files: &[PathBuf], top: &str) -> Result<Netlist, Error> {
        netlist_from_json(&self.0, "{\"modules\":{}}", top)
    }
}

#[test]
fn a_design_with_nothing_to_draw_is_an_error() {
    let ports_only = r#"{"modules":{"top":{"ports":{"a":{"direction":"input","bits":[2]},"b":{"direction":"output","bits":[2]}},"cells":{},"netnames":{}}}}"#;
    let opts = Options {
        top: "top".into(),
        ..Options::default()
    };
    let e = build(&Canned(ports_only.into()), &[], opts.clone()).expect_err("must fail");
    assert!(
        matches!(&e, Error::NothingToDraw { top } if top == "top"),
        "{e:?}"
    );
    assert!(e.to_string().contains("描くものが無い"), "{e}");
    // 空のモジュールも同じ
    let empty = r#"{"modules":{"top":{"ports":{},"cells":{},"netnames":{}}}}"#;
    let e = build(&Canned(empty.into()), &[], opts.clone()).expect_err("must fail");
    assert!(matches!(e, Error::NothingToDraw { .. }), "{e:?}");
    // 組み合わせが 1 つあれば描く
    let one = r#"{"modules":{"top":{"ports":{"a":{"direction":"input","bits":[2]},"y":{"direction":"output","bits":[3]}},
        "cells":{"n":{"type":"$not","parameters":{},"attributes":{},"port_directions":{"A":"input","Y":"output"},"connections":{"A":[2],"Y":[3]}}},"netnames":{}}}}"#;
    assert!(build(&Canned(one.into()), &[], opts).is_ok());
}

#[test]
fn a_design_with_nothing_to_draw_fails_the_cli() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("wire");
    let sv = d.join("wire.sv");
    std::fs::write(
        &sv,
        "module wire_only(input a, output b);\n  assign b = a;\nendmodule\n",
    )
    .expect("write");
    let o = cli()
        .arg(&sv)
        .args(["--top", "wire_only", "-o"])
        .arg(d.join("w.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("描くものが無い"), "{err}");
    assert!(!d.join("w.svg").exists());
}

/// 壊れた `$fsm`（表が短い・文字が違う・数が大きすぎる・パラメータが無い）は、警告にして続ける。panic しない。
#[test]
fn a_broken_fsm_gives_warnings_and_the_rest_is_still_drawn() {
    let base = std::fs::read_to_string(dir().join("fixtures/mac_pipe.netlist.json"))
        .expect("fixture")
        .replace("\r\n", "\n");
    let pre =
        std::fs::read_to_string(dir().join("fixtures/mac_pipe.netlist.json.pre")).expect("fixture");
    let good = rtl2sch::from_netlist(
        netlist_from_json(&base, &pre, "mac_pipe").expect("good"),
        Options {
            top: "mac_pipe".into(),
            ..Options::default()
        },
    );
    assert!(good.warnings().is_empty());
    let rows_good = good.stage_rows();

    let state_table = "\"STATE_TABLE\": \"011000\"";
    let trans_table = "\"TRANS_TABLE\": \"1001-100110-0-10011011-010101---000000--1101000--00010\"";
    assert!(
        base.contains(state_table) && base.contains(trans_table),
        "the fixture changed"
    );
    let mutations: Vec<(&str, String)> = vec![
        (
            "short state table",
            base.replace(state_table, "\"STATE_TABLE\": \"01\""),
        ),
        (
            "non-binary state table",
            base.replace(state_table, "\"STATE_TABLE\": \"0z1000\""),
        ),
        (
            "empty state table",
            base.replace(state_table, "\"STATE_TABLE\": \"\""),
        ),
        (
            "short transition table",
            base.replace(trans_table, "\"TRANS_TABLE\": \"1001\""),
        ),
        (
            "garbage transition table",
            base.replace(
                trans_table,
                "\"TRANS_TABLE\": \"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\"",
            ),
        ),
        (
            "no transition table",
            base.replace(trans_table, "\"X_TRANS_TABLE\": \"0\""),
        ),
        (
            "huge state number",
            base.replace(
                "\"STATE_NUM\": \"00000000000000000000000000000011\"",
                "\"STATE_NUM\": \"11111111111111111111111111111111\"",
            ),
        ),
        (
            "huge ctrl width",
            base.replace(
                "\"CTRL_IN_WIDTH\": \"00000000000000000000000000000010\"",
                "\"CTRL_IN_WIDTH\": \"11111111111111111111111111111111\"",
            ),
        ),
    ];
    let mut warned = 0;
    for (what, json) in &mutations {
        let nl =
            netlist_from_json(json, &pre, "mac_pipe").unwrap_or_else(|e| panic!("{what}: {e}"));
        let s = rtl2sch::from_netlist(
            nl,
            Options {
                top: "mac_pipe".into(),
                ..Options::default()
            },
        );
        // 図も状態遷移図も、panic せずに作れる
        let _ = s.svg();
        let _ = s.fsm_diagrams();
        let warnings = s.warnings();
        if !warnings.is_empty() {
            warned += 1;
            assert!(
                warnings.iter().all(|w| w.starts_with("FSM ")),
                "{what}: {warnings:?}"
            );
        }
        // FSM が壊れていても、ほかの FF の段数表は変わらない
        assert_eq!(s.stage_rows().len(), rows_good.len(), "{what}");
    }
    assert!(
        warned >= 6,
        "most broken tables must warn ({warned} of {})",
        mutations.len()
    );
}

// ---------------------------------------------------------------- .cmd の Yosys（Windows だけ）

/// 本物の `yosys.exe` を呼ぶだけの `.cmd`（YoWASP は `.cmd` の包みで配られる）を `dir` に作る。
#[cfg(windows)]
fn make_cmd(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).expect("dir");
    let real = locate(None).expect("yosys");
    let p = dir.join("yosys.cmd");
    std::fs::write(
        &p,
        format!(
            "@\"{}\" %*\r\n",
            real.display().to_string().replace('/', "\\")
        ),
    )
    .expect("write cmd");
    p
}

#[cfg(windows)]
fn run_with_cmd(sv: &Path, cmd: &Path, out: &Path) -> Output {
    cli()
        .arg(sv)
        .args(["--top", "mac_pipe", "--yosys"])
        .arg(cmd)
        .arg("-o")
        .arg(out)
        .output()
        .expect("run")
}

#[cfg(windows)]
fn assert_ok_with_stage_table(o: &Output, out: &Path) {
    assert!(o.status.success(), "{}", stderr_of(o));
    assert!(out.is_file());
    assert!(
        String::from_utf8_lossy(&o.stdout).starts_with("機能\t段\tFF"),
        "{}",
        String::from_utf8_lossy(&o.stdout)
    );
}

#[cfg(windows)]
#[test]
fn a_cmd_yosys_works_with_an_ordinary_path() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("cmd-plain");
    let cmd = make_cmd(&d.join("tool"));
    let out = d.join("x.sch.svg");
    assert_ok_with_stage_table(&run_with_cmd(&mac_pipe_sv(), &cmd, &out), &out);
}

#[cfg(windows)]
#[test]
fn a_cmd_yosys_works_when_the_input_and_output_folders_contain_spaces() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("cmd-space-io");
    let cmd = make_cmd(&d.join("tool"));
    let sv_dir = d.join("in dir");
    std::fs::create_dir_all(&sv_dir).expect("dir");
    let sv = sv_dir.join("mac pipe.sv");
    std::fs::copy(mac_pipe_sv(), &sv).expect("copy");
    let out = d.join("out dir").join("x y.sch.svg");
    assert_ok_with_stage_table(&run_with_cmd(&sv, &cmd, &out), &out);
}

#[cfg(windows)]
#[test]
fn a_cmd_yosys_works_when_the_cmd_itself_is_in_a_folder_with_spaces() {
    if !yosys_found() {
        eprintln!("skipping: yosys not found");
        return;
    }
    let d = tmp("cmd-space-tool");
    let cmd = make_cmd(&d.join("tool dir"));
    let out = d.join("x.sch.svg");
    assert_ok_with_stage_table(&run_with_cmd(&mac_pipe_sv(), &cmd, &out), &out);
    // 相対パスで、`/` 区切り・`./` つき・`\` 区切りのどれで指しても通る
    // （`cmd /C` で包んでいたときは、`/` 区切りの相対パスが「コマンド名 + スイッチ」と読まれて失敗した）
    let rel = pathdiff(&cmd);
    for (k, spec) in [rel.clone(), format!("./{rel}"), rel.replace('/', "\\")].into_iter().enumerate() {
        let out2 = d.join(format!("y{k}.sch.svg"));
        let o = cli()
            .current_dir(&d)
            .arg(mac_pipe_sv())
            .args(["--top", "mac_pipe", "--yosys", &spec, "-o"])
            .arg(&out2)
            .output()
            .expect("run");
        assert_ok_with_stage_table(&o, &out2);
    }
}

/// `tool dir/yosys.cmd` のように、`/` 区切りの相対パス（カレントは `d`）。
#[cfg(windows)]
fn pathdiff(cmd: &Path) -> String {
    let parent = cmd
        .parent()
        .and_then(Path::file_name)
        .expect("dir name")
        .to_string_lossy()
        .into_owned();
    format!("{parent}/yosys.cmd")
}

// ---------------------------------------------------------------- Yosys の時間切れ

#[test]
fn a_hung_yosys_is_killed_at_the_deadline_and_leaves_no_child() {
    let d = tmp("yosys-timeout");
    let started = std::time::Instant::now();
    // 眠る偽の Yosys（2 秒）に、0.3 秒の期限。kill されていれば、眠りが覚めたあとに書くはずの JSON は出ない
    let o = cli()
        .env("FAKE_YOSYS_SLEEP", "2")
        .env("RTL2SCH_YOSYS_TIMEOUT", "0.3")
        .arg(mac_pipe_sv())
        .args(["--top", "top", "--yosys"])
        .arg(fake_yosys())
        .arg("-o")
        .arg(d.join("a.svg"))
        .output()
        .expect("run");
    let err = assert_clean_failure(&o);
    assert!(err.contains("止めた"), "{err}");
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "待ちすぎ: {:?}", started.elapsed());
    std::thread::sleep(std::time::Duration::from_millis(2500));
    assert!(!d.join("a.netlist.json").exists(), "Yosys の子が残って書いた");
    assert!(!d.join("a.svg").exists());
}

#[test]
fn the_library_reports_a_timeout_as_its_own_error_and_can_be_called_again() {
    let d = tmp("yosys-timeout-lib");
    let sleepy = d.join("sleepy.sv");
    std::fs::copy(mac_pipe_sv(), &sleepy).unwrap();
    let fe = YosysFrontend {
        yosys: Some(fake_yosys()),
        json_path: None,
        timeout: Some(std::time::Duration::from_millis(300)),
        ..Default::default()
    };
    let started = std::time::Instant::now();
    let e = fe.netlist(std::slice::from_ref(&sleepy), "top").expect_err("must time out");
    assert!(matches!(e, Error::YosysTimeout { .. }), "{e:?}");
    assert!(started.elapsed() < std::time::Duration::from_secs(3), "{:?}", started.elapsed());
    // 期限は成功を妨げない：眠らない入力は期限内に終わり、期限の Error にならない
    let r = fe.netlist(&[mac_pipe_sv()], "top");
    assert!(!matches!(r, Err(Error::YosysTimeout { .. })), "{r:?}");
}
