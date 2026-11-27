use super::*;

/// 所見の1行（エージェントが読む。画面の文と同じ言い方）
pub(super) fn concern_text(
    c: &rtlscope_analyse::Concern,
    files: &rtlscope_ir::FileTable,
) -> String {
    use rtlscope_analyse::Concern;
    match c {
        Concern::Unreachable { state } => format!("{state} にはリセット以外で入れない"),
        Concern::Terminal { state } => format!("{state} から出る遷移が無い"),
        Concern::NoReturn { state, reset } => {
            format!("{state} からリセットの状態 {reset} に戻る道が無い")
        }
        Concern::NeverTaken { from, to, guard, span } => {
            let guard = if guard.is_empty() {
                String::new()
            } else {
                format!("（{}）", guard.join(" && "))
            };
            format!("{from} → {to}{guard} を一度も通らなかった  {}", files.render(*span))
        }
        Concern::NeverEntered { state } => format!("{state} に一度も入らなかった"),
        Concern::Unnamed { count } => format!("どの状態の値でもない値を {count} 回取った"),
    }
}

/// SVG などを、ファイルか標準出力に書く
pub(super) fn write_out(out: Option<&std::path::Path>, text: &str) -> anyhow::Result<()> {
    match out {
        Some(path) => {
            if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, text)?;
            eprintln!("wrote {}", path.display());
        }
        None => print!("{text}"),
    }
    Ok(())
}

/// Checks the IR against a Yosys netlist of the same sources.
pub(super) fn run_yosys_check(
    netlist: PathBuf,
    sources: SourceArgs,
    top: Option<String>,
    json: bool,
    pretty: bool,
) -> anyhow::Result<ExitCode> {
    let paths = sources.expand()?.sources;
    let (design, diags) = elaborate_sources(&sources, top.as_deref())?;
    let Some(design) = design else {
        return no_design(&diags.1, &diags.0, &sources);
    };

    // A missing netlist is the usual first run, so say how to make one rather
    // than only that it is not there.
    if !netlist.exists() {
        let files: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        anyhow::bail!(
            "no netlist at `{}`. Produce it with:\n\n  {}\n",
            netlist.display(),
            cmd::yosys::yosys_command(
                &files,
                &design.top_module().base_name,
                &netlist.display().to_string()
            )
        );
    }

    let read = rtlscope_yosys::read(&netlist)?;
    let report = rtlscope_yosys::check(&design, &read);

    if json {
        print_json(&report, pretty)?;
    } else {
        print!("{}", cmd::yosys::check_text(&report));
    }

    report_diagnostics(&diags.1, &design.files, sources.diag_format)?;
    // A disagreement between two front ends is worth a non-zero exit: one of
    // them is wrong, and it is usually this one.
    Ok(if report.agrees() { exit_code(&diags.1, sources.deny_warnings) } else { ExitCode::FAILURE })
}

pub(super) fn run_diagram(
    sources: SourceArgs,
    top: Option<String>,
    module: Option<String>,
    out: Option<PathBuf>,
    show_clocks: bool,
) -> anyhow::Result<ExitCode> {
    let lowered = sources.lowered()?;
    let (uir, mut diags) = (lowered.uir, lowered.diags);
    let (design, elab_diags) = rtlscope_elab::elaborate(&uir, top.as_deref());
    diags.extend(elab_diags);

    let Some(design) = design else {
        return no_design(&diags, &uir.files, &sources);
    };

    let module_id = match &module {
        None => design.top,
        Some(name) => match design.module_by_name(name) {
            Some((id, _)) => id,
            None => {
                let known: Vec<&str> = design.modules.iter().map(|m| m.name.as_str()).collect();
                anyhow::bail!("no module `{name}` in the design; have {known:?}");
            }
        },
    };

    let geom = rtlscope_graph::diagram(&design, module_id);
    let svg =
        rtlscope_graph::render(&geom, &design.files, &rtlscope_graph::SvgOptions { show_clocks });

    match &out {
        Some(path) => {
            std::fs::write(path, &svg).with_context(|| format!("writing {}", path.display()))?;
            eprintln!(
                "{}: {} boxes, {} wires -> {}",
                geom.module,
                geom.boxes.len(),
                geom.wires.len(),
                path.display()
            );
        }
        None => println!("{svg}"),
    }

    finish(&diags, &design.files, &sources)
}
