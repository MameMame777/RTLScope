use super::*;

#[derive(Parser)]
#[command(name = "rtlscope", version, about = "SystemVerilog design analysis")]
pub(super) struct Cli {
    #[command(subcommand)]
    pub(super) command: Command,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// Report the modules, parameters, ports and instances the front end found.
    ///
    /// Runs before elaboration, so widths and parameter values are printed as
    /// the expressions they still are.
    DumpPorts {
        #[command(flatten)]
        sources: SourceArgs,
        /// Indent the JSON.
        #[arg(long)]
        pretty: bool,
    },

    /// Elaborate the design and report it: widths resolved, parameters applied,
    /// `generate` blocks unrolled, connections bound to nets.
    DumpIr {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Emit the IR itself rather than the readable summary. This is the
        /// JSON the MCP server will serve.
        #[arg(long)]
        raw: bool,
        /// Indent the JSON.
        #[arg(long)]
        pretty: bool,
    },

    /// Write the design down as a specification: Markdown pages and SVG
    /// diagrams.
    ///
    /// `index.md` holds the hierarchy, the modules, the clocks and their
    /// crossings and what lint found; each module gets a page with its ports,
    /// block diagram, registers and state machines, read from the RTL. The
    /// only prose is the comment the author wrote above or beside a
    /// declaration; where there is none, the page says a person is to write it.
    Spec {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// The folder to write into. Created when it is not there.
        #[arg(short, long, value_name = "DIR", default_value = "spec")]
        out: std::path::PathBuf,
        /// A folder of WaveDrom files (`*.wavedrom.json`) to draw as timing
        /// charts. One named `<module>.<title>.wavedrom.json` goes on that
        /// module's page; any other on the index.
        #[arg(long, value_name = "DIR")]
        timing: Option<std::path::PathBuf>,
        /// A recorded dump (VCD or FST) to play each state machine against:
        /// the transitions it took go on the module's page.
        #[arg(long, value_name = "DUMP")]
        dump: Option<std::path::PathBuf>,
    },

    /// Write the design down twice, linked: the specification (Markdown, as
    /// `spec` writes it) and the design document (Markdown and one HTML page
    /// with the figures inside it, a chapter per function with its schematic).
    ///
    /// Everything goes under the base folder, where Decision Hub puts it too:
    /// `docs/spec/`, `docs/design/<top>/index.md` and `index.html`, the
    /// design intent `docs/design/<top>/<top>.intent.md` (a person writes it;
    /// only missing sections are added) and the rules
    /// `docs/design/rules.toml` (a template is written once when missing).
    /// Timing charts are read from `docs/timing/*.wavedrom.json`.
    ///
    /// The schematic needs Yosys: `--yosys`, then `RTL2SCH_YOSYS`, then
    /// `yosys` and `yowasp-yosys` on PATH. Exits 0 when both were written,
    /// 1 when either could not be (the other is still written).
    Design {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// The base folder. Paths in what is written are made relative to it.
        #[arg(short, long, value_name = "DIR", default_value = ".")]
        out: std::path::PathBuf,
        /// A recorded dump (VCD or FST) to play each state machine against.
        #[arg(long, value_name = "DUMP")]
        dump: Option<std::path::PathBuf>,
        /// The Yosys to run.
        #[arg(long, value_name = "PATH")]
        yosys: Option<std::path::PathBuf>,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
        /// Indent the JSON.
        #[arg(long)]
        pretty: bool,
    },

    /// Draw the design as a schematic: flip-flops in columns by how many
    /// clocks deep they sit, a lane per function, built from a Yosys netlist.
    ///
    /// The arguments are rtl2sch's own (`rtlscope sch --help` lists them):
    /// `rtlscope sch a.sv b.sv --top t -o t.svg`, `--only u_a` to draw one
    /// instance, `--list-instances` to see what can be chosen.
    #[command(disable_help_flag = true)]
    Sch {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, value_name = "ARGS")]
        args: Vec<std::ffi::OsString>,
    },

    /// Draw a module as a block diagram.
    /// List the state machines: their states, transitions and guards.
    ///
    /// A state machine is taken to be a register whose next value a `case` on
    /// itself decides — both the one-process and two-process styles. State
    /// names come from the enum or the localparams the source used.
    Fsm {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Only this module.
        #[arg(long)]
        module: Option<String>,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
        /// A recording (VCD or FST) to hold each machine against: how many
        /// times each move was made, the moves never made, the states never
        /// entered. Each machine's register is found by its name in the dump.
        #[arg(long, value_name = "DUMP")]
        wave: Option<PathBuf>,
        /// The register to read in the dump, by its full dotted path, when the
        /// machine has more than one instance there.
        #[arg(long, value_name = "PATH", requires = "wave")]
        signal: Option<String>,
        /// Write each machine's state diagram as SVG into this directory
        /// (`<module>.<state>.svg`), with the recording's counts when `--wave`
        /// is given.
        #[arg(long, value_name = "DIR")]
        svg: Option<PathBuf>,
    },

    /// Draw a timing chart from a window of a recording.
    ///
    /// The signals are named by their full dotted path in the dump (see
    /// `wave-info`). With `--wavedrom`, the same window is also written as a
    /// WaveDrom description, one character per period of `--clock`, as the
    /// first draft of a chart for a specification.
    Timing {
        /// The recording (VCD or FST).
        #[arg(long, value_name = "DUMP")]
        wave: PathBuf,
        /// The signals, comma separated, top to bottom.
        #[arg(long, value_delimiter = ',', required = true)]
        signals: Vec<String>,
        /// Start of the window: a tick, or a time with `ns`/`us`.
        #[arg(long)]
        from: Option<String>,
        /// End of the window: a tick, or a time with `ns`/`us`.
        #[arg(long)]
        to: Option<String>,
        /// Where to write the SVG. Defaults to stdout.
        #[arg(short = 'o', long)]
        out: Option<PathBuf>,
        /// Also write the window as WaveDrom here.
        #[arg(long, value_name = "FILE")]
        wavedrom: Option<PathBuf>,
        /// The signal whose rising edges are the periods of the WaveDrom
        /// description (one of `--signals`, by its last name).
        #[arg(long)]
        clock: Option<String>,
    },

    /// Draw a WaveDrom description (JSON or JSON5) as SVG.
    ///
    /// Only what a timing specification uses is drawn; anything else is
    /// reported, by where it was, on stderr.
    Wavedrom {
        /// The description.
        input: PathBuf,
        /// Where to write the SVG. Defaults to stdout.
        #[arg(short = 'o', long)]
        out: Option<PathBuf>,
    },

    /// List the clock domains and the signals that cross between them.
    ///
    /// The design is flattened first, so a crossing between two instances is
    /// found even when both call their clock `clk`. Only the two-flop
    /// synchroniser is recognised; everything else is listed as unrecognised
    /// rather than as wrong.
    Cdc {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Report inferred latches, dead signals and uninstantiated modules.
    ///
    /// A latch is combinational logic that does not assign a signal on every
    /// path through it, which makes synthesis build storage to hold the old
    /// value. Processes with a construct RTLScope could not model are left alone
    /// rather than guessed at.
    Lint {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Report how many clocks deep the logic is, and what sits at each depth.
    ///
    /// A stage is a position in the register adjacency graph, not something the
    /// source declares, so this finds pipelines whether or not they were meant
    /// as such — and finds them across module boundaries.
    Pipeline {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// How many clocks lie between two signals.
    ///
    /// The count is the clock edges the value crosses on the way. The walk
    /// starts at the first signal's value, so its own register does not count;
    /// arriving at a register costs one, so the second signal's does. On a
    /// three-deep pipeline that makes the input three clocks from the output,
    /// and the last register nothing at all from the output it drives.
    ///
    /// Names may be given in full (`u_dsp.u_fir.acc`) or by their last part
    /// (`acc`) when only one signal wears it.
    /// What reaches a signal, or what it reaches.
    ///
    /// Two questions one walk answers: what decides this value, and what this
    /// value disturbs. Clocks and resets are left out of both — they decide
    /// when a value arrives rather than what it is, and following one would
    /// reach every register in the domain and from there the whole design.
    Cone {
        /// The signal to ask about.
        signal: String,
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Walk downstream — what this signal decides — rather than upstream.
        #[arg(long)]
        loads: bool,
        /// How many hops to follow.
        #[arg(long, default_value_t = 3)]
        depth: usize,
        #[arg(long)]
        json: bool,
        #[arg(long, requires = "json")]
        pretty: bool,
    },
    Depth {
        /// The signal the value leaves from.
        from: String,
        /// The signal it arrives at.
        to: String,
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// A recording, to measure what the value actually took.
        ///
        /// The structure says how many clock edges lie between the two; a
        /// recording says how long they took, which is a different number
        /// wherever anything on the road waits. Both are reported, and so is
        /// what their disagreement means.
        #[arg(long)]
        dump: Option<PathBuf>,
        /// The scope the design sits under in the dump. Inferred by counting.
        #[arg(long)]
        prefix: Option<String>,
        /// Which clock's edges to count cycles in. The road's own, by default.
        #[arg(long)]
        clock: Option<String>,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Write a cocotb testbench that runs this module and dumps a waveform.
    ///
    /// The clocks and the reset come out of the design rather than out of the
    /// port names: every `always_ff` in the IR says what clocks it and what
    /// resets it. Everything else is tied off and named, so the places to write
    /// real stimulus are marked rather than guessed at.
    TbInit {
        /// The module to drive. Use the name `dump-ir` reports.
        module: String,
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module, for elaboration. Inferred when exactly one module is
        /// instantiated by nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Where to write. Defaults to `tb/<module>/`.
        #[arg(long, value_name = "DIR")]
        out_dir: Option<PathBuf>,
        /// How many cycles of the busiest clock to run for.
        #[arg(long, default_value_t = 2000)]
        cycles: u64,
        /// Override a parameter, as `NAME=VALUE`. The lever for making a long
        /// simulation short.
        #[arg(long = "override", value_name = "NAME=VALUE")]
        overrides: Vec<String>,
        /// Set a clock's period in nanoseconds, as `PORT=NS`.
        #[arg(long = "clock", value_name = "PORT=NS")]
        clocks: Vec<String>,
        /// Dump only this scope inside the design, rather than all of it.
        #[arg(long, value_name = "PATH")]
        dump_scope: Option<String>,
        /// Which harness to write. cocotb needs Python with cocotb in it; `sv`
        /// needs only a simulator.
        #[arg(long, value_enum, default_value_t = Flavor::Cocotb)]
        flavor: Flavor,
        /// A drawn pattern to play: what to drive column by column, and what
        /// to expect back. The harness reads it as data, so redrawing and
        /// running again builds nothing.
        #[arg(long, value_name = "FILE")]
        pattern: Option<PathBuf>,
        /// Overwrite files that are already there.
        #[arg(long)]
        force: bool,
    },

    /// List what a waveform dump holds, and how much of it the design accounts
    /// for.
    ///
    /// With sources, the dump's signals are matched against the design's — the
    /// scope the design sits under is worked out by counting — and the buses on
    /// a chosen module are proposed as `decode --map` arguments.
    WaveInfo {
        /// The VCD or FST to read.
        dump: PathBuf,
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module, for elaboration.
        #[arg(long)]
        top: Option<String>,
        /// The scope the design sits under in the dump. Inferred when left out.
        #[arg(long)]
        prefix: Option<String>,
        /// Propose bindings for the buses on this module.
        #[arg(long, value_name = "NAME")]
        module: Option<String>,
        /// Where that module sits, for naming its signals in the dump.
        #[arg(long, value_name = "PATH", default_value = "")]
        instance: String,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Hold two dumps against each other.
    ///
    /// Says what each has that the other does not, then which shared signals
    /// differ and the first moment each does — in the *first* dump's ticks, so
    /// a moment can be taken straight to a viewer looking at it. Exits non-zero
    /// when they differ, so a regression can gate a build.
    WaveDiff {
        /// The recording being checked.
        dump: PathBuf,
        /// What to check it against — the known-good one.
        against: PathBuf,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Read a protocol off a dump.
    ///
    /// Bind the decoder's channels with `--map role=signal`, or `--map
    /// role=!signal` for one recorded inverted, as an open-drain bus is. Run
    /// `wave-info --module` first to have them proposed.
    Decode {
        /// The VCD or FST to read. Not needed with `--list`.
        dump: Option<PathBuf>,
        /// Which protocol. `--list` names them all.
        #[arg(long, value_name = "NAME")]
        protocol: Option<String>,
        /// Bind one channel: `role=signal`, or `role=!signal` if it is recorded
        /// inverted.
        #[arg(long = "map", value_name = "ROLE=SIGNAL")]
        maps: Vec<String>,
        /// List the protocols and their channels, and stop.
        #[arg(long)]
        list: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Lay the pipeline's stages against the dump's cycles.
    ///
    /// `pipeline` says which registers sit at which depth and a dump says what
    /// they held; this puts one against the other. Whether a stage was
    /// *occupied* is not recorded anywhere, so each row looks for the valid bit
    /// that carries the claim and says which one it used — or says instead that
    /// it fell back to showing movement.
    Stages {
        /// The VCD or FST to read.
        dump: PathBuf,
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module, for elaboration.
        #[arg(long)]
        top: Option<String>,
        /// The scope the design sits under in the dump. Inferred when left out.
        #[arg(long)]
        prefix: Option<String>,
        /// Which clock domain. Without it, the deepest one the dump recorded.
        #[arg(long, value_name = "NAME")]
        clock: Option<String>,
        /// The first cycle to show.
        #[arg(long = "from", value_name = "CYCLE", default_value_t = 0)]
        first: usize,
        /// How many cycles to show.
        #[arg(long, value_name = "N", default_value_t = 80)]
        count: usize,
        /// Name a stage's valid bit rather than letting it be guessed at, as
        /// `--valid 2=g_conv.v3`. The report says which rows had to fall back
        /// to showing movement, and those are the ones worth naming.
        #[arg(long = "valid", value_name = "STAGE=SIGNAL")]
        valids: Vec<String>,
        /// Name the register whose value fills a stage's cells, as
        /// `--value 2=g_conv.center3`. Whether a cell reads as a stall is
        /// decided by whether this repeated, so a wrong one makes a stage look
        /// stuck when it is not.
        #[arg(long = "value", value_name = "STAGE=SIGNAL")]
        values: Vec<String>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Read a cocotb `results.xml`, and say where in a dump each test sits.
    ///
    /// The file records how long each test ran rather than when, so the moments
    /// reported are those durations added up in order — which the report says,
    /// rather than presenting an accumulated number as a recorded one.
    TbResults {
        /// The `results.xml` a run wrote.
        results: PathBuf,
        /// Convert each moment into ticks of this dump.
        #[arg(long, value_name = "DUMP")]
        dump: Option<PathBuf>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    /// Simulate a module and open the waveform, from sources alone.
    ///
    /// Writes a harness — clocks and reset read out of the design, every other
    /// input driven at random — runs a simulator on it, and reports the dump.
    /// This knows no protocol: it produces a *waveform*, not a verdict. Use
    /// `tb-init` when you want a harness to write real checks into.
    Sim {
        /// The module to simulate. Use the name `dump-ir` reports.
        module: String,
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module, for elaboration.
        #[arg(long)]
        top: Option<String>,
        /// Which simulator. Verilator compiles the design and is fast; Icarus
        /// interprets it and needs no C++ compiler.
        #[arg(long, value_enum, default_value_t = SimEngine::Verilator)]
        engine: SimEngine,
        /// How many cycles of the busiest clock to run for.
        #[arg(long, default_value_t = 2000)]
        cycles: u64,
        /// What to seed the random stimulus with. The same seed gives the same
        /// waveform, so two runs can be compared.
        #[arg(long, default_value_t = 1)]
        seed: u32,
        /// Play a drawn pattern instead of random stimulus, and report whether
        /// what it expected held. This turns a run into a verdict.
        ///
        /// The pattern is played by cocotb, which reads it as data — so
        /// redrawing and running again builds nothing.
        #[arg(long, value_name = "FILE")]
        pattern: Option<PathBuf>,
        /// The Python to play a pattern with.
        ///
        /// Left out, a `.venv-cocotb` is looked for in and above the design,
        /// then the working directory, then beside this program —
        /// `RTLSCOPE_PYTHON` names one outright. On Windows, Verilator needs a
        /// venv made from MSYS2's ucrt64 Python, and the harness says so if it
        /// is not; Icarus takes any Python with cocotb in it.
        #[arg(long, value_name = "PATH")]
        python: Option<PathBuf>,
        /// Override a parameter, as `NAME=VALUE`. The lever for making a long
        /// simulation short.
        #[arg(long = "override", value_name = "NAME=VALUE")]
        overrides: Vec<String>,
        /// Set a clock's period in nanoseconds, as `PORT=NS`.
        #[arg(long = "clock", value_name = "PORT=NS")]
        clocks: Vec<String>,
        /// Run a testbench you wrote, instead of one generated from the
        /// design.
        ///
        /// The files are read for two facts and otherwise left alone: which
        /// module to start at — the one with no ports — and whether they
        /// already record a waveform. Yours is not edited, and its checks are
        /// the ones that run. Everything about the stimulus, the cycles and
        /// the drawn pattern is ignored, because your testbench decides all
        /// of that.
        #[arg(long = "testbench", value_name = "FILE")]
        testbench: Vec<PathBuf>,
        /// Which module in the testbench to start at, when more than one could
        /// be it.
        #[arg(long, value_name = "MODULE", requires = "testbench")]
        bench_top: Option<String>,
        /// Where to build and run. Defaults to `rtlscope-sim/<module>/`.
        #[arg(long, value_name = "DIR")]
        out_dir: Option<PathBuf>,
        /// Print everything the simulator said, even when it worked.
        #[arg(long)]
        verbose: bool,
    },

    /// Check the IR against a Yosys netlist of the same sources.
    ///
    /// Every other view derives from the IR, so every one of them is wrong the
    /// same way if the IR is — and tests written against the same front end
    /// cannot see it. Yosys reading the same files can. Produce the netlist
    /// with:
    ///
    ///   yosys -p "read_verilog -sv <FILES>; hierarchy -top <TOP>; proc; write_json out.json"
    ///
    /// `proc` is not optional: `write_json` refuses a module that still has
    /// processes in it.
    YosysCheck {
        /// The JSON `write_json` produced.
        netlist: PathBuf,
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module, for elaboration.
        #[arg(long)]
        top: Option<String>,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },

    Diagram {
        #[command(flatten)]
        sources: SourceArgs,
        /// Top module. Inferred when exactly one module is instantiated by
        /// nothing else.
        #[arg(long)]
        top: Option<String>,
        /// Draw this module instead of the top — the elaborated name, as
        /// `dump-ir` reports it.
        #[arg(long)]
        module: Option<String>,
        /// Where to write the SVG. Defaults to stdout.
        #[arg(short = 'o', long)]
        out: Option<PathBuf>,
        /// Draw clock and reset wires, which are hidden by default because they
        /// reach every flop and bury the structure.
        #[arg(long)]
        show_clocks: bool,
    },
}

/// Which simulator to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum SimEngine {
    /// Compiles the design to C++. Fast, and needs a working C++ compiler.
    Verilator,
    /// Interprets the design. Slower, and needs nothing but itself.
    Icarus,
}

impl From<SimEngine> for rtlscope_tb::Engine {
    fn from(engine: SimEngine) -> Self {
        match engine {
            SimEngine::Verilator => rtlscope_tb::Engine::Verilator,
            SimEngine::Icarus => rtlscope_tb::Engine::Icarus,
        }
    }
}

/// Which testbench to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(super) enum Flavor {
    /// Python stimulus over the simulator's VPI. Needs cocotb installed.
    Cocotb,
    /// A self-contained SystemVerilog file. Needs only a simulator.
    Sv,
}

#[derive(Args)]
pub(super) struct SourceArgs {
    /// SystemVerilog source files — or Veryl: a `.veryl` file, a `Veryl.toml`,
    /// or a project directory holding one. A Veryl project is built with
    /// `veryl build` and read as the SystemVerilog it wrote; every location
    /// reported still points into the `.veryl`.
    #[arg(value_name = "FILE")]
    pub(super) files: Vec<PathBuf>,

    /// Read source paths from a file list, one per line (`//` comments allowed).
    #[arg(short = 'f', long = "file-list", value_name = "LIST")]
    pub(super) file_lists: Vec<PathBuf>,

    /// Define a macro, as `-D NAME` or `-D NAME=VALUE`.
    #[arg(short = 'D', long = "define", value_name = "NAME[=VALUE]")]
    pub(super) defines: Vec<String>,

    /// Add a directory to the `include` search path.
    #[arg(short = 'I', long = "include", value_name = "DIR")]
    pub(super) include_paths: Vec<PathBuf>,

    /// How to print diagnostics.
    #[arg(long, value_enum, default_value_t = DiagFormat::Text)]
    pub(super) diag_format: DiagFormat,

    /// Exit non-zero if anything was skipped, not just on hard errors.
    #[arg(long)]
    pub(super) deny_warnings: bool,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum)]
pub(super) enum DiagFormat {
    Text,
    Json,
}

impl SourceArgs {
    pub(super) fn resolve_paths(&self) -> anyhow::Result<Vec<PathBuf>> {
        let mut paths = self.files.clone();
        for list in &self.file_lists {
            paths.extend(filelist::read(list)?);
        }
        Ok(paths)
    }

    /// The paths named, with every Veryl project among them built and stood
    /// in for by the SystemVerilog it wrote.
    pub(super) fn expand(&self) -> anyhow::Result<rtlscope_veryl::Expanded> {
        let paths = self.resolve_paths()?;
        if paths.is_empty() {
            anyhow::bail!("no source files given; pass files, a Veryl project, or -f <list>");
        }
        Ok(rtlscope_veryl::expand(&paths))
    }

    /// The sources, read: what every command starts from.
    pub(super) fn lowered(&self) -> anyhow::Result<rtlscope_read::Lowered> {
        Ok(rtlscope_read::lower_expanded(self.expand()?, &self.parse_options()))
    }

    /// The same, resolved.
    ///
    /// `Keep`, because a `--top` on a command line was typed for this run:
    /// being told it is not there is the answer to what was asked, where a
    /// window's pinned top outlives the read it was chosen in.
    pub(super) fn read(&self, top: Option<&str>) -> anyhow::Result<rtlscope_read::Read> {
        Ok(self.lowered()?.elaborate(top, rtlscope_read::StaleTop::Keep))
    }

    pub(super) fn parse_options(&self) -> ParseOptions {
        ParseOptions {
            defines: rtlscope_read::parse_defines(&self.defines),
            include_paths: self.include_paths.clone(),
        }
    }
}
