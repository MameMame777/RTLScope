//! `rtlscope sch` and `rtlscope design`, run as the binary. Both need Yosys; when
//! it cannot be found they say so and pass rather than fail on a machine
//! without it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn yosys() -> bool {
    let found = rtl2sch::frontend::yosys::locate(None).is_some();
    if !found {
        eprintln!("skipping: yosys not found (set RTL2SCH_YOSYS or put yosys on PATH)");
    }
    found
}

fn axis_proc() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../rtl2doc/tests/fixtures/axis_proc.sv")
}

fn rtlscope(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rtlscope"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("rtlscope runs")
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rtlscope-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("rtl")).unwrap();
    std::fs::copy(axis_proc(), d.join("rtl/axis_proc.sv")).unwrap();
    d
}

#[test]
fn sch_hands_its_arguments_to_rtl2sch() {
    // Parsed by rtl2sch, not by rtlscope: its own usage error, and its own exit code.
    let d = std::env::temp_dir();
    let out = rtlscope(&d, &["sch", "--no-such-flag"]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    let help = rtlscope(&d, &["sch", "--help"]);
    assert_eq!(help.status.code(), Some(0), "{help:?}");
    assert!(String::from_utf8_lossy(&help.stdout).contains("--list-instances"));
}

#[test]
fn sch_lists_the_instances_and_draws() {
    if !yosys() {
        return;
    }
    let d = scratch("sch");
    let list = rtlscope(&d, &["sch", "--list-instances", "rtl/axis_proc.sv", "--top", "axis_proc"]);
    assert!(list.status.success(), "{list:?}");
    let text = String::from_utf8_lossy(&list.stdout);
    for inst in ["u_ctrl", "u_dp", "u_fifo", "u_slice"] {
        assert!(text.contains(inst), "{text}");
    }
    let draw = rtlscope(
        &d,
        &["sch", "rtl/axis_proc.sv", "--top", "axis_proc", "--only", "u_dp", "-o", "dp.svg"],
    );
    assert!(draw.status.success(), "{draw:?}");
    let svg = std::fs::read_to_string(d.join("dp.svg")).unwrap();
    assert!(svg.starts_with("<svg") || svg.contains("<svg"), "not an SVG");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn design_writes_the_spec_and_the_design_document() {
    if !yosys() {
        return;
    }
    let d = scratch("design");
    let out = rtlscope(&d, &["design", "rtl/axis_proc.sv", "--top", "axis_proc", "--json"]);
    assert!(out.status.success(), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
    assert_eq!(json["html"], "docs/design/axis_proc/index.html");
    assert!(json["problem"].is_null() && json["spec_problem"].is_null(), "{json}");
    for file in [
        "docs/spec/index.md",
        "docs/design/axis_proc/index.md",
        "docs/design/axis_proc/index.html",
        "docs/design/rules.toml",
    ] {
        assert!(d.join(file).is_file(), "{file} was not written");
    }
    let md = std::fs::read_to_string(d.join("docs/design/axis_proc/index.md")).unwrap();
    assert!(md.contains("../../spec/modules/datapath.md"), "no link to the spec");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn design_without_a_yosys_still_writes_the_spec_and_exits_1() {
    let d = scratch("noyosys");
    let out = rtlscope(
        &d,
        &[
            "design",
            "rtl/axis_proc.sv",
            "--top",
            "axis_proc",
            "--yosys",
            "no/such/yosys.exe",
            "--json",
        ],
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
    assert_eq!(json["problem"]["kind"], "no_yosys", "{json}");
    assert!(d.join("docs/spec/index.md").is_file());
    assert!(!d.join("docs/design/axis_proc/index.md").exists());
    let _ = std::fs::remove_dir_all(&d);
}
