//! What the `rtlscope` binary prints and exits with.
//!
//! The other golden tests call the renderers in `cmd::*`. These start the
//! binary itself, so the branches of `app::run` that choose between text and
//! JSON, report diagnostics and pick the exit code are held in place too.
//! Each snapshot records the exit code, stdout and stderr together.
//!
//! The binary runs inside the fixtures directory with relative paths, so the
//! paths in a diagnostic do not depend on where the repository is checked out.

use std::process::Command;

/// Runs `rtlscope` with these arguments and writes down what came back.
fn run(args: &[&str]) -> String {
    let dir = rtlscope_fixtures::dir();
    let output = Command::new(env!("CARGO_BIN_EXE_rtlscope"))
        .args(args)
        .current_dir(&dir)
        .output()
        .expect("the binary starts");
    let code = output.status.code().map_or("none".to_string(), |c| c.to_string());
    let text = format!(
        "exit: {code}\n--- stdout ---\n{}--- stderr ---\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    // The directory is written out in full by some commands, and escaped inside
    // JSON by others.
    let absolute = dunce::canonicalize(&dir).expect("the fixtures directory").display().to_string();
    let escaped = absolute.replace('\\', "\\\\");
    text.replace(&format!("{escaped}\\\\"), "<fixtures>/")
        .replace(&format!("{absolute}\\"), "<fixtures>/")
        .replace(&absolute.replace('\\', "/"), "<fixtures>")
}

/// Takes the folder a test wrote into out of what was printed: it is named
/// after the process.
fn hide(shown: &str, out: &std::path::Path) -> String {
    let out = out.display().to_string();
    shown
        .replace(&out, "<out>")
        .replace(&out.replace('\\', "/"), "<out>")
        .replace("<out>\\", "<out>/")
}

macro_rules! case {
    ($name:ident, [$($arg:expr),* $(,)?]) => {
        #[test]
        fn $name() {
            insta::assert_snapshot!(run(&[$($arg),*]));
        }
    };
}

// --- dump-ports, dump-ir ---
case!(dump_ports_prints_compact_json, ["dump-ports", "adder.sv"]);
case!(dump_ports_pretty, ["dump-ports", "adder.sv", "--pretty"]);
case!(dump_ir_prints_the_summary, ["dump-ir", "hier.sv", "--top", "hier_top"]);
case!(dump_ir_raw_prints_compact_json, ["dump-ir", "adder.sv", "--raw"]);
case!(dump_ir_raw_pretty, ["dump-ir", "adder.sv", "--raw", "--pretty"]);

// --- analyses: text, json, and the exit code ---
case!(fsm_text, ["fsm", "fsm.sv"]);
case!(fsm_json, ["fsm", "fsm.sv", "--json"]);
case!(fsm_pretty_json, ["fsm", "fsm.sv", "--json", "--pretty"]);
case!(fsm_held_against_a_dump, ["fsm", "fsm.sv", "--wave", "waves/fsm.vcd"]);
case!(cdc_text, ["cdc", "cdc.sv"]);
case!(cdc_json, ["cdc", "cdc.sv", "--json"]);
case!(lint_text, ["lint", "latch.sv", "--top", "latch_check"]);
case!(lint_json, ["lint", "latch.sv", "--top", "latch_check", "--json"]);
case!(lint_pretty_json, ["lint", "latch.sv", "--top", "latch_check", "--json", "--pretty"]);
case!(lint_asks_for_a_top_when_there_are_two, ["lint", "latch.sv"]);
case!(lint_asks_for_a_top_in_json, ["lint", "latch.sv", "--diag-format", "json"]);
case!(pipeline_text, ["pipeline", "pipeline3.sv"]);
case!(pipeline_json, ["pipeline", "pipeline3.sv", "--json"]);
case!(cone_text, ["cone", "out_data", "pipeline3.sv"]);
case!(cone_loads, ["cone", "in_data", "pipeline3.sv", "--loads"]);
case!(cone_json, ["cone", "out_data", "pipeline3.sv", "--json"]);
case!(cone_pretty_json, ["cone", "out_data", "pipeline3.sv", "--json", "--pretty"]);
case!(cone_unknown_signal, ["cone", "nothing_like_it", "pipeline3.sv"]);
case!(depth_text, ["depth", "in_data", "out_data", "pipeline3.sv"]);
case!(depth_json, ["depth", "in_data", "out_data", "pipeline3.sv", "--json"]);
case!(depth_pretty_json, ["depth", "in_data", "out_data", "pipeline3.sv", "--json", "--pretty"]);
case!(depth_unknown_signal, ["depth", "in_data", "nothing_like_it", "pipeline3.sv"]);
case!(
    depth_against_a_dump,
    ["depth", "in_data", "out_data", "pipeline3.sv", "--dump", "waves/pipeline3.vcd",]
);
case!(depth_demo_crossing, ["depth", "sample_in", "sample_out", "depth_demo.sv"]);
case!(diagram_prints_svg, ["diagram", "adder.sv"]);
case!(
    diagram_of_a_named_module,
    ["diagram", "hier.sv", "--top", "hier_top", "--module", "hier_ctrl"]
);

// --- diagnostics and exit codes ---
case!(no_sources_is_an_error, ["dump-ports"]);
case!(a_missing_file_is_an_error, ["dump-ports", "there_is_no_such_file.sv"]);
case!(unsupported_constructs_are_reported_in_text, ["dump-ports", "unsupported.sv"]);
case!(
    unsupported_constructs_are_reported_in_json,
    ["dump-ports", "unsupported.sv", "--diag-format", "json",]
);
case!(
    deny_warnings_turns_a_warning_into_a_failure,
    ["dump-ports", "unsupported.sv", "--deny-warnings",]
);
case!(an_unknown_top_fails, ["dump-ir", "hier.sv", "--top", "no_such_module"]);
case!(an_unknown_top_fails_for_every_analysis, ["lint", "hier.sv", "--top", "no_such_module"]);
case!(a_comb_loop_is_diagnosed, ["lint", "comb_loop.sv"]);
case!(dump_ir_infers_the_top, ["dump-ir", "hier.sv"]);
case!(a_bad_flag_is_a_usage_error, ["dump-ports", "adder.sv", "--no-such-flag"]);
case!(a_define_reaches_the_parser, ["dump-ports", "adder.sv", "-D", "FOO=1", "-I", "."]);

// --- waves ---
case!(wave_info_text, ["wave-info", "waves/pipeline3.vcd", "pipeline3.sv"]);
case!(wave_info_json, ["wave-info", "waves/pipeline3.vcd", "pipeline3.sv", "--json"]);
case!(
    wave_info_pretty_json,
    ["wave-info", "waves/pipeline3.vcd", "pipeline3.sv", "--json", "--pretty"]
);
case!(wave_diff_of_a_dump_with_itself, ["wave-diff", "waves/fsm.vcd", "waves/fsm.vcd"]);
case!(
    wave_diff_of_two_different_dumps_fails,
    ["wave-diff", "waves/fsm.vcd", "waves/pipeline3.vcd"]
);
case!(wave_diff_json, ["wave-diff", "waves/fsm.vcd", "waves/pipeline3.vcd", "--json"]);
case!(decode_lists_the_protocols, ["decode", "--list"]);
case!(decode_lists_the_protocols_as_json, ["decode", "--list", "--json"]);
case!(decode_without_a_protocol_is_an_error, ["decode", "waves/fsm.vcd"]);
case!(decode_an_unknown_protocol_is_an_error, ["decode", "waves/fsm.vcd", "--protocol", "nope"]);
case!(stages_text, ["stages", "waves/pipeline3.vcd", "pipeline3.sv", "--count", "16"]);
case!(stages_json, ["stages", "waves/pipeline3.vcd", "pipeline3.sv", "--count", "16", "--json"]);
case!(
    stages_pretty_json,
    ["stages", "waves/pipeline3.vcd", "pipeline3.sv", "--count", "16", "--json", "--pretty",]
);
case!(
    stages_with_an_unknown_clock,
    ["stages", "waves/pipeline3.vcd", "pipeline3.sv", "--clock", "no_such_clock",]
);
case!(
    stages_with_a_named_valid_bit,
    ["stages", "waves/pipeline3.vcd", "pipeline3.sv", "--count", "16", "--valid", "1=valid_d1",]
);
case!(
    stages_with_a_malformed_pair,
    ["stages", "waves/pipeline3.vcd", "pipeline3.sv", "--valid", "valid_d1",]
);
case!(tb_results_text, ["tb-results", "waves/results.xml"]);
case!(tb_results_json, ["tb-results", "waves/results.xml", "--json"]);
case!(
    tb_results_against_a_dump,
    ["tb-results", "waves/results.xml", "--dump", "waves/pipeline3.vcd"]
);
case!(
    timing_draws_a_window,
    ["timing", "--wave", "waves/fsm.vcd", "--signals", "tb.dut.clk,tb.dut.state",]
);
case!(
    timing_with_an_unknown_signal,
    ["timing", "--wave", "waves/fsm.vcd", "--signals", "tb.dut.nothing",]
);

// --- yosys, testbench ---
case!(yosys_check_agrees, ["yosys-check", "netlists/hier.json", "hier.sv", "--top", "hier_top"]);
case!(
    yosys_check_json,
    ["yosys-check", "netlists/hier.json", "hier.sv", "--top", "hier_top", "--json"]
);
case!(
    yosys_check_with_the_wrong_netlist,
    ["yosys-check", "netlists/params.json", "hier.sv", "--top", "hier_top",]
);
case!(
    tb_init_for_an_unknown_module,
    ["tb-init", "no_such_module", "adder.sv", "--out-dir", "never_written"]
);

// --- spec writes files, so it is checked against a folder of its own ---
#[test]
fn spec_writes_the_pages_and_says_so() {
    let out = std::env::temp_dir().join(format!("rtlscope-binary-golden-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let shown = run(&["spec", "hier.sv", "--top", "hier_top", "-o", out.to_str().unwrap()]);
    let mut pages: Vec<String> = std::fs::read_dir(&out)
        .expect("the folder was made")
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    pages.sort();
    let _ = std::fs::remove_dir_all(&out);
    let shown = hide(&shown, &out);
    insta::assert_snapshot!(format!("{shown}pages: {pages:?}\n"));
}

/// `tb-init` writes into the folder it is given, so the files it wrote are
/// listed beside what it said.
#[test]
fn tb_init_writes_a_testbench() {
    let out =
        std::env::temp_dir().join(format!("rtlscope-binary-golden-tb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let shown = run(&["tb-init", "adder", "adder.sv", "--out-dir", out.to_str().unwrap()]);
    let mut files: Vec<String> = std::fs::read_dir(&out)
        .expect("the folder was made")
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    let _ = std::fs::remove_dir_all(&out);
    let shown = hide(&shown, &out);
    insta::assert_snapshot!(format!("{shown}files: {files:?}\n"));
}
