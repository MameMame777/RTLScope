//! `rtlscope design`: the specification and the design document, written together.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rtlscope_docs::{Project, Tools, Written};

use super::print_json;

pub(super) fn run_design(
    read: &rtlscope_read::Read,
    include_paths: &[PathBuf],
    out: &Path,
    dump: Option<&Path>,
    yosys: Option<PathBuf>,
    json: bool,
    pretty: bool,
) -> anyhow::Result<ExitCode> {
    std::fs::create_dir_all(out)?;
    let root = dunce::canonicalize(out)?;
    // The dump is named from where the command was run, not from the base folder.
    let dump = dump.map(std::path::absolute).transpose()?;
    let project = Project { root: &root, read, include_dirs: include_paths };
    let tools = Tools { yosys, timeout: None };
    let written = rtlscope_docs::write_both(&project, &tools, dump.as_deref(), None)?;
    if json {
        print_json(&written, pretty)?;
    } else {
        print_text(&written, &root);
    }
    Ok(if written.complete() { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

fn print_text(w: &Written, root: &Path) {
    let at = |rel: &str| {
        rel.split('/').fold(root.to_path_buf(), |p, part| p.join(part)).display().to_string()
    };
    match (&w.spec, &w.spec_problem) {
        (Some(s), _) => {
            println!(
                "specification: {} page(s), {} diagram(s), {} timing chart(s), {} state machine(s) played against the dump",
                s.pages, s.diagrams, s.timing, s.recorded
            );
            println!("  start at {}", at(&s.index));
            for line in s.skipped.iter().chain(&s.warnings) {
                eprintln!("warning: {line}");
            }
        }
        (None, Some(p)) => eprintln!("error: {p}"),
        (None, None) => {}
    }
    match (&w.output, &w.problem) {
        (Some(o), _) => {
            println!(
                "design document: {} chapter(s); {} file(s) written, {} unchanged, {} removed",
                o.lanes.len(),
                o.written,
                o.unchanged,
                o.removed
            );
            println!("  start at {}", at(&w.places.html));
            if o.rules_created {
                println!("  wrote a template for the rules at {}", at(&w.places.rules));
            }
            for line in &o.warnings {
                eprintln!("warning: {line}");
            }
        }
        (None, Some(p)) => {
            eprintln!("error: {p}");
            if let Some(path) = &p.path {
                eprintln!("  in {}", at(path));
            }
            if let Some(log) = &w.yosys_log {
                eprintln!("  Yosys said all of it in {}", at(log));
            }
        }
        (None, None) => {}
    }
}
