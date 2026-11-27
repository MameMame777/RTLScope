use super::*;

/// `120`（刻み）・`120ns`・`1.5us` を、ダンプの刻みにする
pub(super) fn moment_of(dump: &rtlscope_wave::Dump, text: &str) -> anyhow::Result<u64> {
    let t = text.trim();
    let (number, scale) = if let Some(n) = t.strip_suffix("ns") {
        (n, Some(1.0))
    } else if let Some(n) = t.strip_suffix("us").or_else(|| t.strip_suffix("µs")) {
        (n, Some(1000.0))
    } else if let Some(n) = t.strip_suffix("ps") {
        (n, Some(0.001))
    } else {
        (t, None)
    };
    let value: f64 = number
        .trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("時刻 {text} が読めない（120・120ns・1.5us の形）"))?;
    match scale {
        None => Ok(value as u64),
        Some(k) => dump.ticks_of_ns(value * k).ok_or_else(|| {
            anyhow::anyhow!(
                "このダンプは timescale を書いていないので、{text} を刻みにできない（刻みで書く）"
            )
        }),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_timing(
    wave: PathBuf,
    signals: Vec<String>,
    from: Option<String>,
    to: Option<String>,
    out: Option<PathBuf>,
    wavedrom: Option<PathBuf>,
    clock: Option<String>,
) -> anyhow::Result<ExitCode> {
    let mut dump =
        rtlscope_wave::Dump::open(&wave).map_err(|e| anyhow::anyhow!("{}: {e}", wave.display()))?;
    let from = from.as_deref().map(|t| moment_of(&dump, t)).transpose()?.unwrap_or(0);
    let to = to.as_deref().map(|t| moment_of(&dump, t)).transpose()?.unwrap_or(dump.max_time());
    let picks: Vec<rtlscope_timing::dump::Pick> =
        signals.iter().map(|s| rtlscope_timing::dump::Pick::new(s)).collect();
    let chart = rtlscope_timing::dump::from_dump(&mut dump, &picks, from, to)
        .map_err(|e| anyhow::anyhow!(e))?;
    write_out(out.as_deref(), &rtlscope_timing::svg::render(&chart))?;
    if let Some(path) = wavedrom {
        let description = rtlscope_timing::dump::to_wavedrom(&chart, clock.as_deref(), 64);
        write_out(Some(&path), &serde_json::to_string_pretty(&description)?)?;
    }
    Ok(ExitCode::SUCCESS)
}

/// `STAGE=SIGNAL` pairs, where the stage is a number and the signal is a name.
pub(super) fn parse_stage_pairs(
    given: &[String],
    flag: &str,
) -> anyhow::Result<Vec<(usize, String)>> {
    use rtlscope_wave::stages::StagePairError;
    rtlscope_wave::stages::parse_stage_pairs(given).map_err(|error| match error {
        StagePairError::NoEquals(entry) => {
            anyhow::anyhow!("{flag} wants STAGE=SIGNAL, got `{entry}`")
        }
        StagePairError::NotAStage { stage, .. } => {
            anyhow::anyhow!("{flag} wants a stage number, got `{stage}`")
        }
    })
}

/// `NAME=VALUE` pairs from the command line.
pub(super) fn parse_pairs(given: &[String], flag: &str) -> anyhow::Result<Vec<(String, i64)>> {
    given
        .iter()
        .map(|pair| {
            let Some((name, value)) = pair.split_once('=') else {
                anyhow::bail!("{flag} wants NAME=VALUE, got `{pair}`");
            };
            let value: i64 = value
                .parse()
                .map_err(|_| anyhow::anyhow!("{flag} wants a number, got `{value}`"))?;
            Ok((name.to_string(), value))
        })
        .collect()
}

/// What a dump holds, and what of the design is in it.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_wave_info(
    dump: PathBuf,
    sources: SourceArgs,
    top: Option<String>,
    prefix: Option<String>,
    module: Option<String>,
    instance: String,
    json: bool,
    pretty: bool,
) -> anyhow::Result<ExitCode> {
    let dump_file = rtlscope_wave::Dump::open(&dump)?;
    let variables = dump_file.vars().count();

    // Without sources there is nothing to match against, so list what is there.
    let paths = sources.resolve_paths()?;
    if paths.is_empty() {
        let mut names: Vec<&str> = dump_file.vars().map(|(name, _)| name).collect();
        names.sort_unstable();
        if json {
            println!("{}", serde_json::to_string(&names)?);
        } else {
            println!("{variables} variable(s)");
            if let Some((factor, unit)) = dump_file.timescale() {
                println!("one tick is {factor} {unit}; the dump ends at {}", dump_file.max_time());
            }
            for name in &names {
                println!("  {name}");
            }
            println!("\nPass the sources to match these against the design.");
        }
        return Ok(ExitCode::SUCCESS);
    }

    let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
    let Some(design) = design else {
        return no_design(&diags.1, &diags.0, &sources);
    };

    let flat = rtlscope_analyse::flat::flatten(&design);
    let report = rtlscope_wave::match_signals(&dump_file, &design, &flat, prefix.as_deref());

    let suggestions = match &module {
        Some(name) => {
            let Some((module_id, _)) = design.module_by_name(name) else {
                let known: Vec<&str> = design.modules.iter().map(|m| m.name.as_str()).collect();
                anyhow::bail!("no module `{name}` in the design; have {known:?}");
            };
            rtlscope_wave::bind::suggest(&design, module_id, &instance)
        }
        None => Vec::new(),
    };

    if json {
        let value = serde_json::json!({ "matching": &report, "buses": &suggestions });
        print_json(&value, pretty)?;
    } else {
        print!("{}", cmd::wave::info_text(&report, variables));
        if module.is_some() {
            println!();
            print!("{}", cmd::wave::suggestions_text(&suggestions, &report.prefix));
        }
    }

    finish(&diags.1, &design.files, &sources)
}

/// Measures over a recording what the structure already counted.
///
/// The clock is the road's own when the structure found one, because that is
/// the clock the stages were counted in and cycles counted in another would not
/// be the same unit.
pub(super) fn measure_depth(
    dump: &std::path::Path,
    design: &rtlscope_ir::Design,
    report: &rtlscope_analyse::DepthReport,
    prefix: Option<String>,
    clock: Option<String>,
    from: &str,
    to: &str,
) -> anyhow::Result<rtlscope_wave::LatencyReport> {
    let mut dump_file = rtlscope_wave::Dump::open(dump)?;
    let flat = rtlscope_analyse::flat::flatten(design);
    let matches = rtlscope_wave::match_signals(&dump_file, design, &flat, prefix.as_deref());

    let named = clock.or_else(|| report.clock.clone());
    let Some(named) = named else {
        anyhow::bail!(
            "no clock was crossed between these two, so there are no cycles to measure in.               Pass --clock to count in one anyway."
        );
    };
    let cycles = rtlscope_wave::stages::cycles(&mut dump_file, &matches, &named)?;
    Ok(rtlscope_wave::latency::latency(&mut dump_file, &matches, &cycles, from, to)?)
}

/// Reads a protocol off a dump.
pub(super) fn run_decode(
    dump: Option<PathBuf>,
    protocol: Option<String>,
    maps: Vec<String>,
    list: bool,
    json: bool,
    pretty: bool,
) -> anyhow::Result<ExitCode> {
    if list {
        print!("{}", cmd::wave::protocols_text());
        return Ok(ExitCode::SUCCESS);
    }
    let Some(protocol) = protocol else {
        anyhow::bail!("pass --protocol NAME, or --list to see them");
    };
    let Some(dump) = dump else {
        anyhow::bail!("pass the dump to read");
    };
    let Some(decoder) = rtlscope_wave::decode::by_name(&protocol) else {
        let known: Vec<&'static str> =
            rtlscope_wave::decode::all().iter().map(|d| d.protocol()).collect();
        anyhow::bail!("no protocol `{protocol}`; there is {}", known.join(", "));
    };

    let bindings: Vec<rtlscope_wave::Binding> =
        maps.iter().map(|text| rtlscope_wave::Binding::parse(text)).collect::<Result<_, _>>()?;

    let mut dump_file = rtlscope_wave::Dump::open(&dump)?;
    let resolved =
        rtlscope_wave::ResolvedBindings::resolve(&mut dump_file, decoder.channels(), &bindings)?;
    let report = decoder.decode(&dump_file, &resolved);

    if json {
        print_json(&report, pretty)?;
    } else {
        print!("{}", cmd::wave::decode_text(&report));
    }

    // Anything the decoder called an error is worth a non-zero exit, so this
    // can gate a build.
    Ok(if report.errors() > 0 { ExitCode::FAILURE } else { ExitCode::SUCCESS })
}

/// The pipeline's stages against the dump's cycles.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_stages(
    dump: PathBuf,
    sources: SourceArgs,
    top: Option<String>,
    prefix: Option<String>,
    clock: Option<String>,
    first: usize,
    count: usize,
    valids: Vec<String>,
    values: Vec<String>,
    json: bool,
    pretty: bool,
) -> anyhow::Result<ExitCode> {
    let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
    let Some(design) = design else {
        return no_design(&diags.1, &diags.0, &sources);
    };

    let mut dump_file = rtlscope_wave::Dump::open(&dump)?;
    let flat = rtlscope_analyse::flat::flatten(&design);
    let matches = rtlscope_wave::match_signals(&dump_file, &design, &flat, prefix.as_deref());

    let report = rtlscope_analyse::pipeline::analyse(&design);
    if report.domains.is_empty() {
        anyhow::bail!("nothing in this design is clocked, so it has no stages to lay out");
    }

    let domain = match rtlscope_wave::stages::pick_domain(&report, &matches, clock.as_deref()) {
        Ok(domain) => domain,
        Err(known) => anyhow::bail!(
            "no clock domain of this design was found in the dump; the design has {known:?}.              Pass --clock to name one, or --prefix if the scope was inferred wrongly."
        ),
    };

    let mut layout = rtlscope_wave::Layout::window(first, count);
    layout.valid = parse_stage_pairs(&valids, "--valid")?;
    layout.payload = parse_stage_pairs(&values, "--value")?;

    let cycles = rtlscope_wave::stages::cycles(&mut dump_file, &matches, &domain.clock)?;
    let view = rtlscope_wave::stages::occupancy(&mut dump_file, &matches, domain, &cycles, &layout);

    if json {
        print_json(&view, pretty)?;
    } else {
        print!("{}", cmd::wave::stages_text(&view));
    }

    finish(&diags.1, &design.files, &sources)
}

/// Two recordings, held against each other.
pub(super) fn run_wave_diff(
    dump: PathBuf,
    against: PathBuf,
    json: bool,
    pretty: bool,
) -> anyhow::Result<ExitCode> {
    let mut a = rtlscope_wave::Dump::open(&dump)?;
    let mut b = rtlscope_wave::Dump::open(&against)?;
    let report = rtlscope_wave::compare(&mut a, &mut b);

    let name = |path: &PathBuf| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (left, right) = (name(&dump), name(&against));
    if json {
        let value = serde_json::json!({
            "a": left,
            "b": right,
            "shared": report.shared,
            "only_in_a": report.only_in_a,
            "only_in_b": report.only_in_b,
            "differing": report.differing,
            "problems": report.problems,
        });
        print_json(&value, pretty)?;
    } else {
        print!("{}", cmd::wave::compare_text(&report, &left, &right));
    }

    // Non-zero when they part, so a regression can gate a build. A signal only
    // one of them has is not that: the two may simply have been dumped with
    // different settings, which is the reader's business and not a failure.
    Ok(match report.agrees() {
        true => ExitCode::SUCCESS,
        false => ExitCode::FAILURE,
    })
}
