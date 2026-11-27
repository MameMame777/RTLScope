//! A design, written down as a specification.
//!
//! Everything RTLScope reads from the RTL, laid out the way a specification
//! is read: what the design is made of, what each module's interface is, what
//! it remembers and when that changes, how its state machines move, which
//! clocks it runs on and where they meet. Markdown pages for the words and
//! SVG files for the pictures, so the result sits in a repository next to the
//! RTL and a change to one shows up as a diff in the other.
//!
//! It is an *as-built* specification. What the design does is in the RTL, and
//! this says it; why it does it is not, and this does not pretend to know. The
//! one prose it carries is the author's own: the comment written above a
//! module or a port, or beside it. Where there is none, the page says that a
//! person is to write it, rather than writing something plausible itself.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use rtlscope_analyse::role::Roles;
use rtlscope_analyse::{CrossingKind, cdc, fsm, lint, pipeline, registers};
use rtlscope_graph::block::ClockPorts;
use rtlscope_graph::{Stages, SvgOptions, WireKind};
use rtlscope_ir::{Design, FileId, FileTable, ModuleId, PortDir, PortId, Span};

/// What a section says where the RTL has nothing to say.
const TO_BE_WRITTEN: &str = "_To be written: the RTL says what this does, not why._";

/// What was written, for the caller to report.
#[derive(Debug, Clone, Default)]
pub struct Written {
    pub pages: Vec<PathBuf>,
    pub diagrams: Vec<PathBuf>,
}

/// What a specification can carry besides what the RTL says, brought by the
/// caller: timing charts somebody drew or cut from a run, and what a recording
/// showed each state machine doing.
#[derive(Debug, Clone, Default)]
pub struct Extras {
    pub timing: Vec<TimingChart>,
    pub recordings: Vec<Recording>,
}

/// A timing chart, already drawn.
#[derive(Debug, Clone)]
pub struct TimingChart {
    /// The module it belongs to, by any of its names; `None` puts it on the index.
    pub module: Option<String>,
    pub title: String,
    pub svg: String,
    /// What it was drawn from, said under it.
    pub source: String,
}

/// What a recording showed one state machine doing.
#[derive(Debug, Clone)]
pub struct Recording {
    pub module: String,
    pub state: String,
    pub recorded: fsm::Recorded,
    /// The dump, as it is to be named on the page.
    pub source: String,
}

/// Writes the specification of a design into a folder: `index.md`, a page
/// per module under `modules/`, and every diagram under `diagrams/`.
pub fn write(design: &Design, out: &Path) -> io::Result<Written> {
    write_with(design, out, &Extras::default())
}

/// [`write`], with timing charts and recordings in their modules' pages.
pub fn write_with(design: &Design, out: &Path, extras: &Extras) -> io::Result<Written> {
    let modules = reachable(design);
    let names = file_names(design, &modules);
    let mut comments = Comments::new(&design.files);
    let mut written = Written::default();

    std::fs::create_dir_all(out.join("modules"))?;
    std::fs::create_dir_all(out.join("diagrams"))?;

    let roles = Roles::of(design);
    let clock_ports = ClockPorts::of(design);
    let stages = Stages::of(design);
    let machines = fsm::find(design);

    let mut save = |path: PathBuf, text: String, diagram: bool| -> io::Result<()> {
        std::fs::write(&path, text)?;
        match diagram {
            true => written.diagrams.push(path),
            false => written.pages.push(path),
        }
        Ok(())
    };

    let mut index = index_page(design, &modules, &names, &machines);
    // どのモジュールにも当たらないタイミング図は、目次に載せる
    let belongs = |chart: &TimingChart, id: ModuleId| {
        let m = design.module(id);
        chart.module.as_deref().is_some_and(|n| n == m.name || n == m.base_name || n == m.shown())
    };
    let loose: Vec<&TimingChart> =
        extras.timing.iter().filter(|c| !modules.iter().any(|id| belongs(c, *id))).collect();
    if !loose.is_empty() {
        let _ = writeln!(index, "## Timing charts\n");
        for (i, chart) in loose.iter().enumerate() {
            let file = format!("timing.{}.svg", sanitise(&format!("{i}-{}", chart.title)));
            save(out.join("diagrams").join(&file), chart.svg.clone(), true)?;
            let _ = writeln!(
                index,
                "### {}\n\n![{}](diagrams/{file})\n\n_From {}._\n",
                chart.title, chart.title, chart.source
            );
        }
    }
    save(out.join("index.md"), index, false)?;

    for id in &modules {
        let module = design.module(*id);
        if module.is_blackbox {
            continue;
        }
        let name = &names[id];
        let context = Context { design, names: &names, roles: &roles, clock_ports: &clock_ports };
        let mut page = String::new();
        module_page(&mut page, &context, *id, &mut comments, &machines);
        // 波形と突き合わせた FSM：通過の回数と、通らなかった遷移・入らなかった状態
        for machine in machines.iter().filter(|m| m.module == *id) {
            let Some(rec) = extras
                .recordings
                .iter()
                .find(|r| r.module == machine.module_name && r.state == machine.state_name)
            else {
                continue;
            };
            let file = format!("{name}.{}.recorded.svg", sanitise(&machine.state_name));
            let geom = rtlscope_graph::state_diagram(machine);
            let options = rtlscope_graph::StateOptions {
                links: false,
                recorded: Some(&rec.recorded),
                at: None,
            };
            save(
                out.join("diagrams").join(&file),
                rtlscope_graph::render_states_with(&geom, &design.files, &options),
                true,
            )?;
            recording_section(&mut page, machine, rec, &file);
        }
        let charts: Vec<&TimingChart> = extras.timing.iter().filter(|c| belongs(c, *id)).collect();
        if !charts.is_empty() {
            let _ = writeln!(page, "## Timing\n");
            for (i, chart) in charts.iter().enumerate() {
                let file =
                    format!("{name}.timing.{}.svg", sanitise(&format!("{i}-{}", chart.title)));
                save(out.join("diagrams").join(&file), chart.svg.clone(), true)?;
                let _ = writeln!(
                    page,
                    "### {}\n\n![{}](../diagrams/{file})\n\n_From {}._\n",
                    chart.title, chart.title, chart.source
                );
            }
        }

        if !module.insts.is_empty() || !module.procs.is_empty() {
            let geom = rtlscope_graph::diagram_staged(design, *id, &stages);
            let svg = rtlscope_graph::render(&geom, &design.files, &SvgOptions::default());
            save(out.join("diagrams").join(format!("{name}.svg")), svg, true)?;
        }
        for machine in machines.iter().filter(|m| m.module == *id) {
            let geom = rtlscope_graph::state_diagram(machine);
            let svg = rtlscope_graph::render_states(&geom, &design.files);
            let file = format!("{name}.{}.svg", sanitise(&machine.state_name));
            save(out.join("diagrams").join(file), svg, true)?;
        }
        save(out.join("modules").join(format!("{name}.md")), page, false)?;
    }
    Ok(written)
}

/// The tables every module page reads from, worked out once for the design.
struct Context<'a> {
    design: &'a Design,
    names: &'a HashMap<ModuleId, String>,
    roles: &'a Roles,
    clock_ports: &'a ClockPorts,
}

// ---------------------------------------------------------------- the index

fn index_page(
    design: &Design,
    modules: &[ModuleId],
    names: &HashMap<ModuleId, String>,
    machines: &[fsm::Fsm],
) -> String {
    let top = design.top_module();
    let mut out = String::new();
    let _ = writeln!(out, "# {} — design specification\n", top.shown());
    let _ = writeln!(
        out,
        "> Written by RTLScope from the RTL. Every table and diagram is read from the source; \
         the sections marked _to be written_ are for the people who know why.\n"
    );

    let _ = writeln!(out, "## Purpose\n\n{TO_BE_WRITTEN}\n");

    let _ = writeln!(out, "## Hierarchy\n");
    hierarchy(&mut out, design, names, design.top, None, 0);
    out.push('\n');

    let _ = writeln!(out, "## Modules\n");
    let _ = writeln!(out, "| Module | Ports | Registers | State machines | Source |");
    let _ = writeln!(out, "|---|---|---|---|---|");
    for id in modules {
        let module = design.module(*id);
        let link = match module.is_blackbox {
            true => format!("`{}` (no source)", module.shown()),
            false => format!("[`{}`](modules/{}.md)", module.shown(), names[id]),
        };
        let registers = registers::of_module(module).len();
        let fsms = machines.iter().filter(|m| m.module == *id).count();
        let _ = writeln!(
            out,
            "| {link} | {} | {registers} | {fsms} | {} |",
            module.ports.len(),
            cell(&location(&design.files, module.span))
        );
    }
    out.push('\n');

    let domains = cdc::analyse(design);
    let depth = pipeline::analyse(design);
    let _ = writeln!(out, "## Clocks\n");
    if domains.domains.is_empty() {
        let _ = writeln!(out, "No clocked logic.\n");
    } else {
        let _ = writeln!(out, "| Clock | Registers | Pipeline depth |");
        let _ = writeln!(out, "|---|---|---|");
        for domain in &domains.domains {
            let deep = depth
                .domains
                .iter()
                .find(|d| d.clock == domain.clock)
                .map_or("—".to_string(), |d| d.depth.to_string());
            let _ = writeln!(out, "| `{}` | {} | {deep} |", domain.clock, domain.flops);
        }
        out.push('\n');
    }
    if !domains.crossings.is_empty() {
        let _ = writeln!(out, "### Clock crossings\n");
        let _ = writeln!(out, "| Signal | From | To | Width | How | Where |");
        let _ = writeln!(out, "|---|---|---|---|---|---|");
        for crossing in &domains.crossings {
            let how = match crossing.kind {
                CrossingKind::TwoFlopSynchroniser => "two-flop synchroniser",
                CrossingKind::Unsynchronised => "**not synchronised**",
                CrossingKind::MultiBitUnsynchronised => "**several bits, not synchronised**",
            };
            let _ = writeln!(
                out,
                "| `{}` | `{}` | `{}` | {} | {how} | {} |",
                crossing.signal,
                crossing.from,
                crossing.to,
                crossing.width,
                cell(&location(&design.files, crossing.span))
            );
        }
        out.push('\n');
    }

    let findings = lint::analyse(design);
    let _ = writeln!(out, "## Findings\n");
    if findings.is_empty() {
        let _ = writeln!(out, "Nothing to report: no inferred latch, unread signal or loop.\n");
    } else {
        for latch in &findings.latches {
            let _ = writeln!(
                out,
                "- **Latch** `{}.{}` — {}",
                latch.module,
                latch.net,
                cell(&latch.because)
            );
        }
        for comb in &findings.comb_loops {
            let _ =
                writeln!(out, "- **Loop without a clock** through `{}`", comb.signals.join("`, `"));
        }
        for dead in &findings.dead_nets {
            let _ = writeln!(out, "- **Never read** `{}.{}`", dead.module, dead.net);
        }
        for module in &findings.dead_modules {
            let _ = writeln!(out, "- **Never instantiated** `{module}`");
        }
        out.push('\n');
    }
    out
}

fn hierarchy(
    out: &mut String,
    design: &Design,
    names: &HashMap<ModuleId, String>,
    id: ModuleId,
    instance: Option<&str>,
    depth: usize,
) {
    let module = design.module(id);
    let link = match module.is_blackbox {
        true => format!("`{}`", module.shown()),
        false => format!("[`{}`](modules/{}.md)", module.shown(), names[&id]),
    };
    let indent = "  ".repeat(depth);
    let _ = match instance {
        Some(instance) => writeln!(out, "{indent}- `{instance}` : {link}"),
        None => writeln!(out, "{indent}- {link}"),
    };
    for inst in &module.insts {
        hierarchy(out, design, names, inst.of, Some(inst.shown()), depth + 1);
    }
}

// ----------------------------------------------------------- a module page

fn module_page(
    out: &mut String,
    context: &Context<'_>,
    id: ModuleId,
    comments: &mut Comments<'_>,
    machines: &[fsm::Fsm],
) {
    let design = context.design;
    let module = design.module(id);
    let name = &context.names[&id];
    let files = &design.files;

    let _ = writeln!(out, "# `{}`\n", module.shown());
    let _ = writeln!(out, "Written at {}.\n", location(files, module.span));
    let _ = writeln!(out, "[Back to the design](../index.md)\n");

    let _ = writeln!(out, "## Description\n");
    match comments.above(module.span) {
        Some(text) => {
            let _ = writeln!(out, "{text}\n");
        }
        None => {
            let _ = writeln!(out, "{TO_BE_WRITTEN}\n");
        }
    }

    let params: Vec<_> = module.params.iter().filter(|p| !p.is_local).collect();
    if !params.is_empty() {
        let _ = writeln!(out, "## Parameters\n");
        let _ = writeln!(out, "| Parameter | Value here |");
        let _ = writeln!(out, "|---|---|");
        for param in params {
            let _ = writeln!(out, "| `{}` | {} |", param.name, param.value);
        }
        out.push('\n');
    }

    let _ = writeln!(out, "## Ports\n");
    if module.ports.is_empty() {
        let _ = writeln!(out, "None.\n");
    } else {
        let _ = writeln!(out, "| Port | Direction | Width | Kind | Description |");
        let _ = writeln!(out, "|---|---|---|---|---|");
        let clocks = context.clock_ports.of_module(id);
        for (position, port) in module.ports.iter().enumerate() {
            let at = PortId(position as u32);
            let width = module.net(port.net).width;
            let kind = match (port.dir, clocks.get(&at)) {
                (_, Some(WireKind::Clock)) => "clock",
                (_, Some(WireKind::Reset)) => "reset",
                (PortDir::Input, _) if context.roles.port_decides(id, at) => "control",
                (PortDir::Input, _) => "data",
                (PortDir::Output, _) => "output",
                (PortDir::Inout, _) => "inout",
            };
            let direction = match port.dir {
                PortDir::Input => "in",
                PortDir::Output => "out",
                PortDir::Inout => "inout",
            };
            let description = comments.about(port.span).unwrap_or_default();
            let _ = writeln!(
                out,
                "| `{}` | {direction} | {} | {kind} | {} |",
                port.shown(),
                width_text(width),
                cell(&description)
            );
        }
        let _ = writeln!(
            out,
            "\n_control_: read only to decide — a condition, an enable, a select. \
             _data_: carried into a value.\n"
        );
    }

    if !module.insts.is_empty() || !module.procs.is_empty() {
        let _ = writeln!(out, "## Structure\n");
        let _ = writeln!(out, "![Block diagram of {}](../diagrams/{name}.svg)\n", module.shown());
        let _ = writeln!(out, "Dash-dot wires only decide; solid wires carry data.\n");
    }

    if !module.insts.is_empty() {
        let _ = writeln!(out, "### Instances\n");
        let _ = writeln!(out, "| Instance | Module |");
        let _ = writeln!(out, "|---|---|");
        for inst in &module.insts {
            let child = design.module(inst.of);
            let link = match child.is_blackbox {
                true => format!("`{}` (no source)", child.shown()),
                false => format!("[`{}`]({}.md)", child.shown(), context.names[&inst.of]),
            };
            let _ = writeln!(out, "| `{}` | {link} |", inst.shown());
        }
        out.push('\n');
    }

    let regs = registers::of_module(module);
    if !regs.is_empty() {
        let _ = writeln!(out, "## Registers\n");
        let _ = writeln!(out, "| Register | Width | Clock | Reset | Changes |");
        let _ = writeln!(out, "|---|---|---|---|---|");
        for register in &regs {
            let mut changes: Vec<String> = register
                .updates
                .iter()
                .map(|update| {
                    let target = update.part.as_deref().unwrap_or(&register.name);
                    match update.guard.is_empty() {
                        true => format!("`{target} <= {}`", update.value),
                        false => format!(
                            "`{target} <= {}` when `{}`",
                            update.value,
                            update.guard.join(" && ")
                        ),
                    }
                })
                .collect();
            if register.can_hold() {
                changes.push("otherwise keeps its value".to_string());
            }
            let _ = writeln!(
                out,
                "| `{}` | {} | `{}` | {} | {} |",
                register.name,
                width_text(register.width),
                register.clock,
                register.reset.as_deref().map_or("—".to_string(), |r| format!("`{r}`")),
                changes.iter().map(|c| cell(c)).collect::<Vec<_>>().join("<br>")
            );
        }
        out.push('\n');
    }

    for machine in machines.iter().filter(|m| m.module == id) {
        let _ = writeln!(out, "## State machine `{}`\n", machine.state_name);
        let _ = writeln!(
            out,
            "On `{}`{}. Written at {}.\n",
            machine.clock,
            machine.reset_state.as_deref().map_or(String::new(), |r| format!(", reset to `{r}`")),
            location(files, machine.span)
        );
        let _ = writeln!(
            out,
            "![States of {}](../diagrams/{name}.{}.svg)\n",
            machine.state_name,
            sanitise(&machine.state_name)
        );
        let _ = writeln!(out, "| From | To | When |");
        let _ = writeln!(out, "|---|---|---|");
        for transition in &machine.transitions {
            let when = match transition.guard.is_empty() {
                true => "always".to_string(),
                false => format!("`{}`", transition.guard.join(" && ")),
            };
            let _ =
                writeln!(out, "| `{}` | `{}` | {} |", transition.from, transition.to, cell(&when));
        }
        out.push('\n');
        if !machine.actions.is_empty() {
            let _ = writeln!(out, "What each state does:\n");
            let _ = writeln!(out, "| State | Assigns |");
            let _ = writeln!(out, "|---|---|");
            for state in machine.states.iter().map(|s| s.name.as_str()).chain([fsm::ANY_OTHER]) {
                let mine: Vec<String> = machine
                    .actions
                    .iter()
                    .filter(|action| action.state == state)
                    .map(|action| {
                        let arrow = if action.blocking { "=" } else { "<=" };
                        match action.guard.is_empty() {
                            true => format!("`{} {arrow} {}`", action.target, action.value),
                            false => format!(
                                "`{} {arrow} {}` when `{}`",
                                action.target,
                                action.value,
                                action.guard.join(" && ")
                            ),
                        }
                    })
                    .collect();
                if !mine.is_empty() {
                    let _ = writeln!(
                        out,
                        "| `{state}` | {} |",
                        mine.iter().map(|m| cell(m)).collect::<Vec<_>>().join("<br>")
                    );
                }
            }
            out.push('\n');
        }
    }
}

/// What a recording showed a machine doing: how often each move was made, and
/// what it never did.
fn recording_section(out: &mut String, machine: &fsm::Fsm, rec: &Recording, file: &str) {
    let _ = writeln!(out, "### `{}` in `{}`\n", machine.state_name, rec.source);
    let _ = writeln!(out, "![States of {} as recorded](../diagrams/{file})\n", machine.state_name);
    let _ = writeln!(out, "| From | To | Made |");
    let _ = writeln!(out, "|---|---|---|");
    for t in &machine.transitions {
        let made = match rec.recorded.count(&t.from, &t.to) {
            Some(0) => "**never**".to_string(),
            Some(n) => format!("{n}"),
            None => "—".to_string(),
        };
        let _ = writeln!(out, "| `{}` | `{}` | {made} |", t.from, t.to);
    }
    out.push('\n');
    let concerns = fsm::concerns(machine, Some(&rec.recorded));
    if !concerns.is_empty() {
        for c in concerns {
            let line = match c {
                fsm::Concern::Unreachable { state } => {
                    format!("`{state}` is reached only through reset")
                }
                fsm::Concern::Terminal { state } => format!("`{state}` has no way out"),
                fsm::Concern::NoReturn { state, reset } => {
                    format!("no path leads from `{state}` back to `{reset}`")
                }
                fsm::Concern::NeverTaken { from, to, .. } => {
                    format!("`{from}` → `{to}` was never made")
                }
                fsm::Concern::NeverEntered { state } => format!("`{state}` was never entered"),
                fsm::Concern::Unnamed { count } => {
                    format!("the register held {count} value(s) no state is named for")
                }
            };
            let _ = writeln!(out, "- {line}");
        }
        out.push('\n');
    }
}

// ----------------------------------------------------------------- helpers

/// Every module the top reaches, top first and each once, in the order the
/// hierarchy meets them.
fn reachable(design: &Design) -> Vec<ModuleId> {
    let mut out = Vec::new();
    let mut stack = vec![design.top];
    while let Some(id) = stack.pop() {
        if out.contains(&id) {
            continue;
        }
        out.push(id);
        for inst in design.module(id).insts.iter().rev() {
            stack.push(inst.of);
        }
    }
    out
}

/// A file name per module: its shown name made safe for a path, and made
/// unique when two specialisations of one module come out alike.
fn file_names(design: &Design, modules: &[ModuleId]) -> HashMap<ModuleId, String> {
    let mut names = HashMap::new();
    let mut taken: Vec<String> = Vec::new();
    for id in modules {
        let base = sanitise(&design.module(*id).shown());
        let mut name = base.clone();
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{base}_{n}");
            n += 1;
        }
        taken.push(name.clone());
        names.insert(*id, name);
    }
    names
}

fn sanitise(name: &str) -> String {
    name.chars().map(|ch| if ch.is_ascii_alphanumeric() || ch == '_' { ch } else { '_' }).collect()
}

fn width_text(width: u32) -> String {
    match width {
        1 => "1".to_string(),
        w => format!("[{}:0]", w - 1),
    }
}

/// `file.sv:12`, with only the file's name: a path from the machine that wrote
/// the specification means nothing to the one that reads it.
fn location(files: &FileTable, span: Span) -> String {
    match files.path(span.file) {
        Some(path) if !span.is_unknown() => format!(
            "`{}:{}`",
            path.file_name()
                .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into()),
            span.line
        ),
        _ => "—".to_string(),
    }
}

/// Text made safe for one Markdown table cell.
fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

/// The comments an author wrote around declarations, read from the files.
///
/// The IR keeps where everything was written but not what was written next to
/// it, so this goes back to the text: the comment lines directly above a line,
/// and the comment at the end of it.
struct Comments<'a> {
    files: &'a FileTable,
    text: HashMap<FileId, Vec<String>>,
}

impl<'a> Comments<'a> {
    fn new(files: &'a FileTable) -> Self {
        Self { files, text: HashMap::new() }
    }

    fn lines(&mut self, file: FileId) -> &[String] {
        let files = self.files;
        self.text.entry(file).or_insert_with(|| {
            files
                .path(file)
                .and_then(|path| std::fs::read_to_string(path).ok())
                .map(|text| text.lines().map(str::to_string).collect())
                .unwrap_or_default()
        })
    }

    /// The run of `//` lines directly above a declaration, stopping at the
    /// first line that is not one.
    fn above(&mut self, span: Span) -> Option<String> {
        if span.is_unknown() || span.line < 2 {
            return None;
        }
        let lines = self.lines(span.file);
        let mut found = Vec::new();
        let mut at = span.line as usize - 1;
        while at > 0 {
            at -= 1;
            let Some(line) = lines.get(at) else { break };
            let Some(text) = line.trim_start().strip_prefix("//") else { break };
            found.push(text.trim_start_matches('/').trim().to_string());
        }
        found.reverse();
        // An empty comment line is the author's paragraph break, and stays one.
        let paragraphs: Vec<String> = found
            .split(|line| line.is_empty())
            .map(|lines| lines.join(" "))
            .filter(|paragraph| !paragraph.is_empty())
            .collect();
        let text = paragraphs.join("\n\n");
        (!text.is_empty()).then_some(text)
    }

    /// The comment at the end of a declaration's line, or else the ones above.
    fn about(&mut self, span: Span) -> Option<String> {
        if span.is_unknown() {
            return None;
        }
        let beside = self.lines(span.file).get(span.line as usize - 1).and_then(|line| {
            let (_, comment) = line.split_once("//")?;
            let text = comment.trim_start_matches('/').trim();
            (!text.is_empty()).then(|| text.to_string())
        });
        beside.or_else(|| self.above(span))
    }
}
