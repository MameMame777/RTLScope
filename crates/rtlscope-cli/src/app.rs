//! RTLScope command line: everything the `rtlscope` binary does, as a library,
//! so Decision Hub's own executable can run it as `decision-hub rtl …` (the
//! agents Decision Hub starts call it that way, with nothing else to install).
//!
//! Analysis results go to stdout as JSON; diagnostics go to stderr. Keeping the
//! two streams apart is what lets `rtlscope dump-ports top.sv | jq` work on a
//! design that also produced warnings.

use crate::{cmd, filelist};

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context as _;
use clap::{Args, Parser, Subcommand, ValueEnum};
use rtlscope_ir::{Diagnostics, Severity};
use rtlscope_sv::ParseOptions;

mod args;
mod docs;
mod misc;
mod tb;
mod wave;

use args::{Cli, Command, DiagFormat, Flavor, SimEngine, SourceArgs};
use misc::{concern_text, run_diagram, run_yosys_check, write_out};
use tb::{Bench, run_sim, run_tb_init, run_tb_results};
use wave::{measure_depth, run_decode, run_stages, run_timing, run_wave_diff, run_wave_info};

/// Runs one command line. The first item is the program's name, as clap
/// expects: `rtlscope`, or `decision-hub rtl` when Decision Hub runs it.
pub fn main_from<I, T>(args: I) -> ExitCode
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    // On its own thread with room to spare: in a debug build, the parser clap
    // derives for this many commands, and `run`'s one frame for all of them,
    // outgrow the 1 MiB Windows gives the main thread — `--version` alone
    // overflowed it once `design` and `sch` were added.
    let worker = std::thread::Builder::new().name("rtlscope".into()).stack_size(MAIN_STACK).spawn(
        move || {
            let cli = Cli::parse_from(args);
            match run(cli) {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("error: {error:#}");
                    ExitCode::from(2)
                }
            }
        },
    );
    match worker.map(|w| w.join()) {
        Ok(Ok(code)) => code,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        Err(error) => {
            eprintln!("error: could not start: {error}");
            ExitCode::from(2)
        }
    }
}

/// The stack [`main_from`] runs on.
const MAIN_STACK: usize = 16 * 1024 * 1024;

fn run(cli: Cli) -> anyhow::Result<ExitCode> {
    match cli.command {
        Command::DumpPorts { sources, pretty } => {
            let lowered = sources.lowered()?;
            let (design, diags) = (lowered.uir, lowered.diags);
            let report = cmd::dump_ports::build(&design);

            print_json(&report, pretty)?;

            finish(&diags, &design.files, &sources)
        }

        Command::DumpIr { sources, top, raw, pretty } => {
            let lowered = sources.lowered()?;
            let (uir, mut diags) = (lowered.uir, lowered.diags);
            let (design, elab_diags) = rtlscope_elab::elaborate(&uir, top.as_deref());
            diags.extend(elab_diags);

            // Elaboration can fail outright — no top, or a cycle — in which case
            // there is nothing to print but the reason.
            let Some(design) = design else {
                return no_design(&diags, &uir.files, &sources);
            };

            if raw {
                print_json(&design, pretty)?;
            } else {
                print_json(&cmd::dump_ir::build(&design), pretty)?;
            }

            finish(&diags, &design.files, &sources)
        }

        Command::Spec { sources, top, out, timing, dump } => {
            let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
            let Some(design) = design else {
                return no_design(&diags.1, &diags.0, &sources);
            };
            if timing.is_none() && dump.is_none() {
                let written = rtlscope_spec::write(&design, &out)?;
                println!(
                    "wrote {} page(s) and {} diagram(s) to {}",
                    written.pages.len(),
                    written.diagrams.len(),
                    out.display()
                );
            } else {
                let root = std::env::current_dir()?;
                let written = rtlscope_docs::spec::write(
                    &design,
                    &root,
                    &out,
                    timing.as_deref(),
                    dump.as_deref(),
                )?;
                println!(
                    "wrote {} page(s) and {} diagram(s) to {}",
                    written.pages,
                    written.diagrams,
                    out.display()
                );
                println!(
                    "  {} timing chart(s), {} state machine(s) played against the dump",
                    written.timing, written.recorded
                );
                for line in written.skipped.iter().chain(&written.warnings) {
                    eprintln!("warning: {line}");
                }
            }
            println!("  start at {}", out.join("index.md").display());
            finish(&diags.1, &design.files, &sources)
        }

        Command::Design { sources, top, out, dump, yosys, json, pretty } => {
            let read = sources.read(top.as_deref())?;
            if read.design.is_none() {
                return no_design(&read.diags, &read.uir.files, &sources);
            }
            let code = docs::run_design(
                &read,
                &sources.include_paths,
                &out,
                dump.as_deref(),
                yosys,
                json,
                pretty,
            )?;
            report_diagnostics(&read.diags, &read.uir.files, sources.diag_format)?;
            Ok(code)
        }

        Command::Sch { args } => {
            let argv = std::iter::once(OsString::from("rtlscope sch")).chain(args);
            Ok(ExitCode::from(rtl2sch::cli::run_from(argv)))
        }

        Command::Fsm { sources, top, module, json, pretty, wave, signal, svg } => {
            let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
            let Some(design) = design else {
                return no_design(&diags.1, &diags.0, &sources);
            };

            let mut fsms = rtlscope_analyse::fsm::find(&design);
            if let Some(name) = &module {
                // By whichever name the reader has: the one shown, the one read,
                // or the one before specialisation.
                fsms.retain(|f| {
                    let module = &design.modules[f.module];
                    f.module_name == *name || module.name == *name || module.base_name == *name
                });
            }

            // 波形と突き合わせる（FSM ごとに、波形の中の state のレジスタを名前で探す）
            let mut dump = match &wave {
                Some(path) => Some(
                    rtlscope_wave::Dump::open(path)
                        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?,
                ),
                None => None,
            };
            let mut recorded = Vec::new();
            for machine in &fsms {
                recorded.push(match dump.as_mut() {
                    Some(dump) => {
                        rtlscope_wave::state_machine::record(dump, machine, signal.as_deref())?
                    }
                    None => None,
                });
            }

            if let Some(dir) = &svg {
                std::fs::create_dir_all(dir)?;
                for (machine, rec) in fsms.iter().zip(&recorded) {
                    let geom = rtlscope_graph::state_diagram(machine);
                    let options = rtlscope_graph::StateOptions {
                        links: false,
                        recorded: rec.as_ref().map(|(_, r)| r),
                        at: None,
                    };
                    let path =
                        dir.join(format!("{}.{}.svg", machine.module_name, machine.state_name));
                    std::fs::write(
                        &path,
                        rtlscope_graph::render_states_with(&geom, &design.files, &options),
                    )?;
                    eprintln!("wrote {}", path.display());
                }
            }

            if json {
                // FSM ごとに、解析の結果と所見（と、波形を添えたら通過の回数と使った信号）
                let rows: Vec<serde_json::Value> = fsms
                    .iter()
                    .zip(&recorded)
                    .map(|(machine, rec)| {
                        let mut row = serde_json::to_value(machine).unwrap_or_default();
                        row["concerns"] = serde_json::to_value(rtlscope_analyse::concerns(
                            machine,
                            rec.as_ref().map(|(_, r)| r),
                        ))
                        .unwrap_or_default();
                        if let Some((name, r)) = rec {
                            row["signal"] = serde_json::json!(name);
                            row["taken"] = serde_json::json!(r.taken);
                        }
                        row
                    })
                    .collect();
                print_json(&rows, pretty)?;
            } else {
                print!("{}", cmd::analyse::fsms_text(&fsms, &design.files));
                for (machine, rec) in fsms.iter().zip(&recorded) {
                    let found = rtlscope_analyse::concerns(machine, rec.as_ref().map(|(_, r)| r));
                    if wave.is_some() && rec.is_none() {
                        println!(
                            "{}.{}: 波形に state のレジスタ（*.{}）が無い",
                            machine.module_name, machine.state_name, machine.state_name
                        );
                    }
                    if found.is_empty() {
                        continue;
                    }
                    match rec {
                        Some((name, _)) => println!(
                            "{}.{} の所見（RTL と波形 {name} から）:",
                            machine.module_name, machine.state_name
                        ),
                        None => println!(
                            "{}.{} の所見（RTL から）:",
                            machine.module_name, machine.state_name
                        ),
                    }
                    for c in found {
                        println!("  - {}", concern_text(&c, &design.files));
                    }
                }
            }

            finish(&diags.1, &design.files, &sources)
        }

        Command::Cdc { sources, top, json, pretty } => {
            let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
            let Some(design) = design else {
                return no_design(&diags.1, &diags.0, &sources);
            };

            let report = rtlscope_analyse::cdc::analyse(&design);
            if json {
                print_json(&report, pretty)?;
            } else {
                print!("{}", cmd::analyse::cdc_text(&report, &design.files));
            }

            finish(&diags.1, &design.files, &sources)
        }

        Command::Lint { sources, top, json, pretty } => {
            let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
            let Some(design) = design else {
                return no_design(&diags.1, &diags.0, &sources);
            };

            let report = rtlscope_analyse::lint::analyse(&design);
            if json {
                print_json(&report, pretty)?;
            } else {
                print!("{}", cmd::analyse::lint_text(&report, &design.files));
            }

            finish(&diags.1, &design.files, &sources)
        }

        Command::Pipeline { sources, top, json, pretty } => {
            let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
            let Some(design) = design else {
                return no_design(&diags.1, &diags.0, &sources);
            };

            let report = rtlscope_analyse::pipeline::analyse(&design);
            if json {
                print_json(&report, pretty)?;
            } else {
                print!("{}", cmd::analyse::pipeline_text(&report));
            }

            finish(&diags.1, &design.files, &sources)
        }

        Command::Cone { signal, sources, top, loads, depth, json, pretty } => {
            let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
            let Some(design) = design else {
                return no_design(&diags.1, &diags.0, &sources);
            };

            let flat = rtlscope_analyse::flat::flatten(&design);
            let Some(root) = cmd::analyse::signal_named(&flat, &design, &signal) else {
                eprintln!("no signal called `{signal}` in this design");
                return Ok(ExitCode::FAILURE);
            };

            let graph = rtlscope_analyse::depth::signal_graph(&design, &flat);
            let cone = match loads {
                true => rtlscope_analyse::cone::fan_out(&graph, root, depth),
                false => rtlscope_analyse::cone::fan_in(&graph, root, depth),
            };

            if json {
                let named = cmd::analyse::cone_json(&cone, &flat);
                print_json(&named, pretty)?;
            } else {
                print!("{}", cmd::analyse::cone_text(&cone, &flat));
            }

            report_diagnostics(&diags.1, &design.files, sources.diag_format)?;
            Ok(ExitCode::SUCCESS)
        }
        Command::Depth { from, to, sources, top, dump, prefix, clock, json, pretty } => {
            let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
            let Some(design) = design else {
                return no_design(&diags.1, &diags.0, &sources);
            };

            let report = rtlscope_analyse::depth::analyse(&design, &from, &to);

            // The recording, when there is one. Not attempted when the
            // structure already refused: measuring the distance between two
            // signals that have no road between them would put a number under a
            // refusal and invite it to be read as the answer.
            let measured = match (&dump, report.failed()) {
                (Some(path), false) => {
                    Some(measure_depth(path, &design, &report, prefix, clock, &from, &to)?)
                }
                _ => None,
            };
            let verdict = measured
                .as_ref()
                .map(|found| rtlscope_wave::cross_check(&report, found))
                .unwrap_or_default();

            if json {
                let both = serde_json::json!({
                    "static": &report,
                    "dynamic": &measured,
                    "cross_check": &verdict,
                });
                print_json(&both, pretty)?;
            } else {
                print!("{}", cmd::analyse::depth_text(&report, &design.files));
                if let Some(found) = &measured {
                    print!("{}", cmd::wave::latency_text(found, &verdict));
                }
            }

            report_diagnostics(&diags.1, &design.files, sources.diag_format)?;
            // A question that could not be answered is a failure of the run,
            // not a report with a gap in it: a build step asking "is this
            // still three deep" has to be able to fail.
            if report.failed() {
                return Ok(ExitCode::FAILURE);
            }
            Ok(exit_code(&diags.1, sources.deny_warnings))
        }

        Command::TbInit {
            module,
            sources,
            top,
            out_dir,
            cycles,
            overrides,
            clocks,
            dump_scope,
            flavor,
            pattern,
            force,
        } => run_tb_init(
            module, sources, top, out_dir, cycles, overrides, clocks, dump_scope, flavor, pattern,
            force,
        ),

        Command::WaveInfo { dump, sources, top, prefix, module, instance, json, pretty } => {
            run_wave_info(dump, sources, top, prefix, module, instance, json, pretty)
        }

        Command::WaveDiff { dump, against, json, pretty } => {
            run_wave_diff(dump, against, json, pretty)
        }

        Command::Decode { dump, protocol, maps, list, json, pretty } => {
            run_decode(dump, protocol, maps, list, json, pretty)
        }

        Command::Stages {
            dump,
            sources,
            top,
            prefix,
            clock,
            first,
            count,
            valids,
            values,
            json,
            pretty,
        } => run_stages(
            dump, sources, top, prefix, clock, first, count, valids, values, json, pretty,
        ),

        Command::TbResults { results, dump, json, pretty } => {
            run_tb_results(results, dump, json, pretty)
        }

        Command::Sim {
            module,
            sources,
            top,
            engine,
            cycles,
            seed,
            pattern,
            python,
            overrides,
            clocks,
            testbench,
            bench_top,
            out_dir,
            verbose,
        } => run_sim(
            module,
            sources,
            top,
            engine,
            cycles,
            seed,
            pattern,
            python,
            overrides,
            clocks,
            Bench { files: testbench, top: bench_top },
            out_dir,
            verbose,
        ),

        Command::YosysCheck { netlist, sources, top, json, pretty } => {
            run_yosys_check(netlist, sources, top, json, pretty)
        }

        Command::Diagram { sources, top, module, out, show_clocks } => {
            run_diagram(sources, top, module, out, show_clocks)
        }
        Command::Timing { wave, signals, from, to, out, wavedrom, clock } => {
            run_timing(wave, signals, from, to, out, wavedrom, clock)
        }
        Command::Wavedrom { input, out } => {
            let text = std::fs::read_to_string(&input)?;
            let (chart, warnings) = rtlscope_timing::wavedrom::parse(&text)
                .map_err(|e| anyhow::anyhow!("{}: {e}", input.display()))?;
            for w in &warnings {
                eprintln!("{}: {w}", input.display());
            }
            write_out(out.as_deref(), &rtlscope_timing::svg::render(&chart))?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// Parse and elaborate, which every command past `dump-ports` starts with.
///
/// The file table comes back alongside the diagnostics because when
/// elaboration fails there is no design to take it from, and the reason still
/// has to be printed against real file names.
type Elaborated = (Option<rtlscope_ir::Design>, (rtlscope_ir::FileTable, rtlscope_ir::Diagnostics));

fn elaborate_sources(sources: &SourceArgs, top: Option<&str>) -> anyhow::Result<Elaborated> {
    let read = sources.read(top)?;
    Ok((read.design, (read.uir.files, read.diags)))
}

/// JSON を標準出力に 1 行で書く。`pretty` なら整形して書く。
pub(super) fn print_json<T: serde::Serialize + ?Sized>(
    value: &T,
    pretty: bool,
) -> anyhow::Result<()> {
    let json =
        if pretty { serde_json::to_string_pretty(value)? } else { serde_json::to_string(value)? };
    println!("{json}");
    Ok(())
}

/// elaboration が design を返さなかったときの戻り。診断だけを出して失敗で終わる。
fn no_design(
    diags: &Diagnostics,
    files: &rtlscope_ir::FileTable,
    sources: &SourceArgs,
) -> anyhow::Result<ExitCode> {
    report_diagnostics(diags, files, sources.diag_format)?;
    Ok(ExitCode::FAILURE)
}

/// 診断を出して、その重さから終了コードを決める。
fn finish(
    diags: &Diagnostics,
    files: &rtlscope_ir::FileTable,
    sources: &SourceArgs,
) -> anyhow::Result<ExitCode> {
    report_diagnostics(diags, files, sources.diag_format)?;
    Ok(exit_code(diags, sources.deny_warnings))
}

fn report_diagnostics(
    diags: &Diagnostics,
    files: &rtlscope_ir::FileTable,
    format: DiagFormat,
) -> anyhow::Result<()> {
    if diags.is_empty() {
        return Ok(());
    }
    match format {
        DiagFormat::Text => {
            eprint!("{}", diags.render(files));
            eprintln!(
                "{} error(s), {} warning(s)",
                diags.count(Severity::Error),
                diags.count(Severity::Warning)
            );
        }
        DiagFormat::Json => eprintln!("{}", serde_json::to_string(diags)?),
    }
    Ok(())
}

fn exit_code(diags: &Diagnostics, deny_warnings: bool) -> ExitCode {
    let failed = diags.has_errors() || (deny_warnings && diags.count(Severity::Warning) > 0);
    if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
