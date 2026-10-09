//! The specification of the cpu fixture, written and read back.

use std::path::{Path, PathBuf};

use rtlscope_ir::Design;
use rtlscope_sv::ParseOptions;

fn cpu() -> Design {
    let dir = rtlscope_fixtures::dir().join("cpu");
    let files: Vec<PathBuf> =
        ["cpu_pkg.sv", "imem.sv", "alu.sv", "regfile.sv", "control.sv", "datapath.sv", "cpu.sv"]
            .iter()
            .map(|file| dir.join(file))
            .collect();
    let read = rtlscope_read::read(
        &files,
        &ParseOptions::default(),
        Some("cpu"),
        rtlscope_read::StaleTop::Keep,
    );
    read.design.expect("the cpu elaborates")
}

/// A folder of its own per test, so two running at once do not share one.
fn written(name: &str) -> PathBuf {
    let out = std::env::temp_dir().join(format!("rtlscope-spec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    rtlscope_spec::write(&cpu(), &out).expect("the specification is written");
    out
}

fn read(out: &Path, page: &str) -> String {
    std::fs::read_to_string(out.join(page)).unwrap_or_else(|_| panic!("{page} was written"))
}

#[test]
fn every_module_the_top_reaches_has_a_page_and_a_diagram() {
    let out = written("pages");
    let index = read(&out, "index.md");
    for module in ["cpu", "imem", "control", "datapath", "regfile", "alu"] {
        assert!(index.contains(&format!("(modules/{module}.md)")), "{module} is not linked");
        assert!(out.join("modules").join(format!("{module}.md")).is_file(), "{module}.md");
        assert!(out.join("diagrams").join(format!("{module}.svg")).is_file(), "{module}.svg");
    }
    assert!(out.join("diagrams/control.state.svg").is_file(), "the state diagram");
    assert!(index.contains("## Purpose"), "and the part a person writes is left for them");
}

#[test]
fn a_port_says_whether_it_steers_or_carries() {
    let out = written("ports");
    let datapath = read(&out, "modules/datapath.md");
    assert!(datapath.contains("| `ir_load` | in | 1 | control |"), "{datapath}");
    assert!(datapath.contains("| `insn_imm` | in | [7:0] | data |"), "{datapath}");
    assert!(datapath.contains("| `clk` | in | 1 | clock |"), "{datapath}");
}

#[test]
fn a_state_machine_is_written_with_what_each_state_does() {
    let out = written("fsm");
    let control = read(&out, "modules/control.md");
    assert!(control.contains("| `EXECUTE` | `HALT` | `(op == HLT)` |"), "{control}");
    assert!(control.contains("| `FETCH` | `ir_load = 1`<br>`pc_inc = 1` |"), "{control}");
    assert!(control.contains("| `state` | [2:0] | `clk` | `FETCH` |"), "the register table");
}

#[test]
fn the_authors_own_words_are_the_only_prose() {
    let out = written("prose");
    let control = read(&out, "modules/control.md");
    // The comment above `module control`, paragraph breaks kept.
    assert!(control.contains("The sequencer:"), "{control}");
    assert!(control.contains("\n\nOne instruction takes four clocks"), "{control}");
    // Nothing from the machine that wrote it: a path there means nothing here.
    let root = rtlscope_fixtures::dir();
    let root = root.to_string_lossy();
    for page in ["index.md", "modules/control.md", "modules/datapath.md"] {
        assert!(!read(&out, page).contains(root.as_ref()), "{page} names a local path");
    }
}
