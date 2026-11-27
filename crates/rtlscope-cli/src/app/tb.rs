use super::wave::parse_pairs;
use super::*;

/// Writes a testbench for one module.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_tb_init(
    module: String,
    sources: SourceArgs,
    top: Option<String>,
    out_dir: Option<PathBuf>,
    cycles: u64,
    overrides: Vec<String>,
    clocks: Vec<String>,
    dump_scope: Option<String>,
    flavor: Flavor,
    pattern: Option<PathBuf>,
    force: bool,
) -> anyhow::Result<ExitCode> {
    let drawn = pattern.as_deref().map(read_pattern).transpose()?;
    // What the simulator is handed: the SystemVerilog, which for a Veryl
    // project is what Veryl wrote rather than what the reader named.
    let paths = sources.expand()?.sources;
    let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
    let Some(design) = design else {
        return no_design(&diags.1, &diags.0, &sources);
    };

    let Some((module_id, _)) = design.module_by_name(&module) else {
        let known: Vec<&str> = design.modules.iter().map(|m| m.name.as_str()).collect();
        anyhow::bail!("no module `{module}` in the design; have {known:?}");
    };

    let options = rtlscope_tb::TbOptions {
        cycles,
        overrides: parse_pairs(&overrides, "--override")?,
        periods: parse_pairs(&clocks, "--clock")?
            .into_iter()
            .map(|(name, value)| (name, value as u32))
            .collect(),
        // Absolute, because the generated script is run from its own directory.
        sources: paths
            .iter()
            .map(|path| {
                dunce::canonicalize(path).unwrap_or_else(|_| path.clone()).display().to_string()
            })
            .collect(),
        dump_scope: dump_scope.clone(),
        stimulus: match drawn {
            Some(pattern) => rtlscope_tb::Stimulus::Drawn(Box::new(pattern)),
            // The point of this command without a drawing: a harness with the
            // places to write stimulus marked rather than guessed at.
            None => rtlscope_tb::Stimulus::TieOff,
        },
    };

    let base = design.modules[module_id].base_name.clone();
    let flavor = match flavor {
        Flavor::Cocotb => rtlscope_tb::Flavor::Cocotb,
        Flavor::Sv => rtlscope_tb::Flavor::Sv,
    };
    let mut generated = rtlscope_tb::generate_with(&design, module_id, &options, flavor)?;
    // The SystemVerilog harness dumps from inside itself; cocotb's needs a
    // module of its own added to the sources.
    if let Some(scope) = &dump_scope
        && flavor == rtlscope_tb::Flavor::Cocotb
    {
        let file = format!("{base}_scope.fst");
        generated.files.push((
            "rtlscope_dump.sv".into(),
            rtlscope_tb::cocotb::dump_module(&base, scope, &file),
        ));
    }

    let dir = out_dir.unwrap_or_else(|| PathBuf::from("tb").join(&base));
    std::fs::create_dir_all(&dir)?;
    for (name, contents) in &generated.files {
        let path = dir.join(name);
        if path.exists() && !force {
            eprintln!("kept   {} (already there; --force to overwrite)", path.display());
            continue;
        }
        // A generated name may hold a directory of its own — the Perl shim goes
        // one level down, away from the working directory. See
        // `rtlscope_tb::toolchain::SHIM`.
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, contents)?;
        eprintln!("wrote  {}", path.display());
    }
    for note in &generated.notes {
        eprintln!("note:  {note}");
    }
    eprintln!();
    match flavor {
        rtlscope_tb::Flavor::Cocotb => eprintln!(
            "run it from PowerShell:  <venv>/Scripts/python.exe {}",
            dir.join("run.py").display()
        ),
        rtlscope_tb::Flavor::Sv => {
            eprintln!("run it from PowerShell:  {}", dir.join("run.ps1").display())
        }
    }

    finish(&diags.1, &design.files, &sources)
}

/// What a testbench run came to, and where in a dump each test sits.
pub(super) fn run_tb_results(
    results: PathBuf,
    dump: Option<PathBuf>,
    json: bool,
    pretty: bool,
) -> anyhow::Result<ExitCode> {
    let run = rtlscope_tb::results::read(&results)?;

    let opened = match &dump {
        Some(path) => Some((
            rtlscope_wave::Dump::open(path)?,
            path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        )),
        None => None,
    };

    if json {
        let value = serde_json::json!({
            "tests": &run.tests,
            "problems": &run.problems,
            "basis": rtlscope_tb::results::BASIS,
            "ticks": opened.as_ref().map(|(dump, _)| {
                run.tests.iter().map(|test| dump.ticks_of_ns(test.end_ns)).collect::<Vec<_>>()
            }),
        });
        print_json(&value, pretty)?;
    } else {
        let (dump_file, name) = match &opened {
            Some((dump, name)) => (Some(dump), name.as_str()),
            None => (None, ""),
        };
        print!("{}", cmd::tb::results_text(&run, dump_file, name));
    }

    // A failing test is worth a non-zero exit, so this can gate a build.
    Ok(if run.counts().1 > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// Builds and runs a testbench the reader wrote.
///
/// The design is still elaborated first, and still has to be a design: this
/// reports on the same sources every other command reads, and a testbench that
/// runs against sources RTLScope could not make sense of would be a waveform
/// with nothing to read it against.
pub(super) fn run_written_testbench(
    bench: &Bench,
    sources: &[PathBuf],
    module: &str,
    engine: SimEngine,
    out_dir: Option<PathBuf>,
    verbose: bool,
    ignored: (u64, u32, bool, bool),
) -> anyhow::Result<ExitCode> {
    let files: Vec<PathBuf> = bench
        .files
        .iter()
        .map(|path| dunce::canonicalize(path).unwrap_or_else(|_| path.clone()))
        .collect();
    let (uir, _) = rtlscope_sv::lower_files(&files, &rtlscope_sv::ParseOptions::default());
    let read = rtlscope_tb::bench::read(&files, &uir, bench.top.as_deref())?;
    for note in &read.notes {
        eprintln!("note:  {note}");
    }
    // Said rather than silently dropped. Somebody who passed `--cycles 5000`
    // and got a run of a different length should be told which of the two
    // decided it, not left to work it out from the waveform.
    let (cycles, seed, drawn, tuned) = ignored;
    if drawn {
        eprintln!("note:  `--pattern` is ignored: your testbench decides the stimulus");
    }
    if tuned {
        eprintln!("note:  `--override` and `--clock` are ignored: your testbench sets those");
    }
    let _ = (cycles, seed);

    let work = out_dir.unwrap_or_else(|| PathBuf::from("rtlscope-sim").join(&read.top));
    eprintln!("running `{}` on {} with {}…", read.top, module, engine_name(engine));
    let outcome = rtlscope_tb::bench::simulate(
        engine.into(),
        &work,
        &read,
        sources,
        &rtlscope_tb::Tools::default(),
    )?;
    if verbose {
        eprint!("{}", outcome.log);
    }
    println!("{}", outcome.dump.display());
    Ok(ExitCode::SUCCESS)
}

/// A testbench the reader wrote, as the command line spells it.
pub(super) struct Bench {
    pub(super) files: Vec<PathBuf>,
    pub(super) top: Option<String>,
}

/// Simulates a module and says where the waveform is.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_sim(
    module: String,
    sources: SourceArgs,
    top: Option<String>,
    engine: SimEngine,
    cycles: u64,
    seed: u32,
    pattern: Option<PathBuf>,
    python: Option<PathBuf>,
    overrides: Vec<String>,
    clocks: Vec<String>,
    bench: Bench,
    out_dir: Option<PathBuf>,
    verbose: bool,
) -> anyhow::Result<ExitCode> {
    let drawn = pattern.as_deref().map(read_pattern).transpose()?;
    // What the simulator is handed: the SystemVerilog, which for a Veryl
    // project is what Veryl wrote rather than what the reader named.
    let paths = sources.expand()?.sources;
    let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
    let Some(design) = design else {
        return no_design(&diags.1, &diags.0, &sources);
    };

    let Some((module_id, _)) = design.module_by_name(&module) else {
        let known: Vec<&str> = design.modules.iter().map(|m| m.name.as_str()).collect();
        anyhow::bail!("no module `{module}` in the design; have {known:?}");
    };

    // Absolute, because the simulator is run from its own directory.
    let absolute: Vec<PathBuf> = paths
        .iter()
        .map(|path| dunce::canonicalize(path).unwrap_or_else(|_| path.clone()))
        .collect();

    // A testbench the reader wrote takes over from here: it decides the
    // stimulus, the cycles and when to stop, so nothing is generated and none
    // of the knobs for a generated harness apply.
    if !bench.files.is_empty() {
        return run_written_testbench(
            &bench,
            &absolute,
            &module,
            engine,
            out_dir,
            verbose,
            (cycles, seed, drawn.is_some(), !overrides.is_empty() || !clocks.is_empty()),
        );
    }
    // A drawing says how long it is, and running fewer cycles than it has
    // columns would leave part of it unplayed without saying so.
    let cycles = match &drawn {
        Some(pattern) => cycles.max(pattern.cycles + 4),
        None => cycles,
    };
    let options = rtlscope_tb::TbOptions {
        cycles,
        overrides: parse_pairs(&overrides, "--override")?,
        periods: parse_pairs(&clocks, "--clock")?
            .into_iter()
            .map(|(name, value)| (name, value as u32))
            .collect(),
        sources: absolute.iter().map(|path| path.display().to_string()).collect(),
        dump_scope: None,
        stimulus: match drawn.clone() {
            Some(pattern) => rtlscope_tb::Stimulus::Drawn(Box::new(pattern)),
            // Without a drawing: an untouched harness ties its inputs off and
            // nothing flows, which makes a dump with nothing in it.
            None => rtlscope_tb::Stimulus::Random { seed },
        },
    };

    let base = design.modules[module_id].base_name.clone();
    // A drawing is played by cocotb, which reads it as data; random stimulus
    // goes straight to a simulator, which needs no Python at all.
    let flavor = match drawn {
        Some(_) => rtlscope_tb::Flavor::Cocotb,
        None => rtlscope_tb::Flavor::Sv,
    };
    let generated = rtlscope_tb::generate_with(&design, module_id, &options, flavor)?;
    for note in &generated.notes {
        eprintln!("note:  {note}");
    }

    // A command line comes with a shell's PATH, so the simulator is found the
    // ordinary way and there is nothing here to say about it. What this adds is
    // the design's own directory as somewhere to look for a `.venv-cocotb`, so
    // `--pattern` works from anywhere under a checkout rather than only from
    // the one directory the venv happens to sit in.
    let tools =
        rtlscope_tb::Tools { python, ..rtlscope_tb::Tools::default() }.near_sources(&absolute);

    let work = out_dir.unwrap_or_else(|| PathBuf::from("rtlscope-sim").join(&base));
    let outcome = match flavor {
        rtlscope_tb::Flavor::Cocotb => {
            eprintln!("playing the pattern on `{base}` with cocotb…");
            rtlscope_tb::run::play(&work, &base, &generated.files, &tools, engine.into())?
        }
        rtlscope_tb::Flavor::Sv => {
            eprintln!("running {} on `{base}` for {cycles} cycle(s)…", engine_name(engine));
            rtlscope_tb::simulate(engine.into(), &work, &base, &generated.files, &absolute, &tools)?
        }
    };

    if verbose {
        eprint!("{}", outcome.log);
    }

    // What came out, measured against the design — the same question
    // `wave-info` answers, asked here so a bad harness cannot look like a good
    // run.
    let dump = rtlscope_wave::Dump::open(&outcome.dump)?;
    let flat = rtlscope_analyse::flat::flatten(&design);
    let matched = rtlscope_wave::match_signals(&dump, &design, &flat, None);

    // What the drawing said should happen, and whether it did. Reported before
    // the dump so the answer is the first thing read.
    let mut failed = false;
    if drawn.is_some() {
        let verdict_at = work.join(format!("{base}_verdict.json"));
        match rtlscope_tb::Verdict::read(&verdict_at) {
            Ok(verdict) => {
                eprintln!("\n{}", verdict.summary());
                for miss in &verdict.failures {
                    eprintln!(
                        "  column {:<5} {:<20} expected {:<10} got {}",
                        miss.cycle, miss.port, miss.expected, miss.got
                    );
                }
                failed = !verdict.passed();
            }
            // The run happened; only the verdict is missing. Saying so beats
            // reporting a pass that was never checked.
            Err(why) => eprintln!("\nthe run left no verdict: {why}"),
        }
    }

    println!("{}", outcome.dump.display());
    eprintln!(
        "\n{} of {} signal(s) matched; the dump ends at {}",
        matched.matched.len(),
        matched.prefix_score.1,
        dump.max_time()
    );
    eprintln!("\nlook at it with:");
    eprintln!("  rtlscope stages {} <sources> --top {}", outcome.dump.display(), base);
    eprintln!("  rtlscope-gui <sources> --top {base} --dump {}", outcome.dump.display());

    report_diagnostics(&diags.1, &design.files, sources.diag_format)?;
    if failed {
        // A drawing that did not hold is the answer, and a shell has to be
        // able to see it.
        return Ok(ExitCode::FAILURE);
    }
    Ok(exit_code(&diags.1, sources.deny_warnings))
}

/// Reads a drawn pattern, saying which file was wrong when it is.
pub(super) fn read_pattern(path: &std::path::Path) -> anyhow::Result<rtlscope_tb::Pattern> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading the pattern {}", path.display()))?;
    rtlscope_tb::Pattern::from_json(&text)
        .map_err(|why| anyhow::anyhow!("{} is not a pattern: {why}", path.display()))
}

pub(super) fn engine_name(engine: SimEngine) -> &'static str {
    match engine {
        SimEngine::Verilator => "verilator",
        SimEngine::Icarus => "icarus",
    }
}
