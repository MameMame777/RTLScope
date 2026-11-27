use super::interface::IfaceInst;
use super::*;

/// The nets and names of one module under construction.
pub(super) struct Body {
    pub(super) nets: Arena<Net>,
    /// Innermost scope last. A generate block pushes one so its declarations do
    /// not escape.
    pub(super) names: Vec<HashMap<String, NetId>>,
    pub(super) insts: Vec<Instance>,
    pub(super) procs: Vec<Process>,
    pub(super) skipped: Vec<Skipped>,
    pub(super) extra_params: Vec<Param>,
    /// Functions declared in this module, for inlining at their call sites.
    pub(super) functions: HashMap<String, UFunction>,
    /// Distinguishes one call site from the next when naming their nets.
    pub(super) call_sites: usize,
    /// Typedef widths, for sizing the locals of an inlined function.
    pub(super) types: TypeWidths,
    /// Each package's constants, for the body of a function taken from one.
    pub(super) package_scopes: HashMap<String, Scope>,
    /// The interfaces in reach by name: instances of them, and the module's
    /// own interface ports, each with the nets its signals became.
    pub(super) ifaces: HashMap<String, IfaceInst>,
    pub(super) bundles: Vec<Bundle>,
    pub(super) iface_insts: Vec<IfaceInstance>,
}

impl NameResolver for Body {
    fn resolve_net(&mut self, name: &str, span: Span, diags: &mut Diagnostics) -> NetId {
        self.lookup_or_create(name, span, diags)
    }

    fn declare_local(&mut self, name: &str, width: u32, span: Span) -> NetId {
        self.declare_net(Net {
            name: name.to_string(),
            written: None,
            width,
            kind: NetKind::Logic,
            type_name: None,
            synthesised: true,
            span,
        })
    }

    fn function(&self, name: &str) -> Option<UFunction> {
        self.functions.get(name).cloned()
    }

    fn next_call_site(&mut self) -> usize {
        self.call_sites += 1;
        self.call_sites - 1
    }

    fn type_width(&self, name: &str) -> Option<u32> {
        self.types.get(name).copied()
    }

    fn package_scope(&self, package: &str) -> Option<Scope> {
        self.package_scopes.get(package).cloned()
    }

    fn declared_width_of(&self, name: &str) -> Option<u32> {
        self.lookup(name).map(|net| self.nets[net].width)
    }

    fn push_scope(&mut self) {
        Body::push_scope(self);
    }

    fn pop_scope(&mut self) {
        Body::pop_scope(self);
    }
}

impl Body {
    /// Adds a process, and records any hole inside its body against the module.
    ///
    /// A statement RTLScope could not model lives in the body as
    /// `StmtKind::Unsupported`, where a GUI counting `Module::skipped` would
    /// never see it. Copying it out here is what keeps the "N constructs
    /// skipped" badge honest about process bodies too (D2).
    pub(super) fn push_process(&mut self, process: Process) {
        let mut holes = Vec::new();
        process.body.for_each_stmt(&mut |stmt| {
            if let rtlscope_ir::StmtKind::Unsupported { construct } = &stmt.kind {
                holes.push(Skipped { construct: construct.clone(), span: stmt.span });
            }
        });
        self.skipped.extend(holes);
        self.procs.push(process);
    }

    pub(super) fn declare_net(&mut self, net: Net) -> NetId {
        let name = net.name.clone();
        let id = self.nets.alloc(net);
        if let Some(scope) = self.names.last_mut() {
            scope.insert(name, id);
        }
        id
    }

    /// Also make a net reachable by an unprefixed name, for references from
    /// inside the generate block that declared it.
    pub(super) fn bind_name(&mut self, name: &str, id: NetId) {
        if let Some(scope) = self.names.last_mut() {
            scope.insert(name.to_string(), id);
        }
    }

    pub(super) fn push_scope(&mut self) {
        self.names.push(HashMap::new());
    }

    pub(super) fn pop_scope(&mut self) {
        self.names.pop();
    }

    pub(super) fn lookup(&self, name: &str) -> Option<NetId> {
        self.names.iter().rev().find_map(|scope| scope.get(name).copied())
    }

    /// SystemVerilog creates a one-bit net for an undeclared name used in a
    /// connection. Real tools do it, so RTLScope does too — but says so, because
    /// it is far more often a typo than an intention.
    /// A name like `name`, `name#1`, ... that no net in scope has yet.
    pub(super) fn unique_name(&self, name: &str) -> String {
        if self.lookup(name).is_none() {
            return name.to_string();
        }
        (1..).map(|n| format!("{name}#{n}")).find(|c| self.lookup(c).is_none()).unwrap_or_default()
    }

    pub(super) fn lookup_or_create(
        &mut self,
        name: &str,
        span: Span,
        diags: &mut Diagnostics,
    ) -> NetId {
        if let Some(id) = self.lookup(name) {
            return id;
        }
        // `u_sub.count`: a name that reaches into an instance is a hierarchical
        // reference, which is not a wire and not in the subset. The stand-in
        // net keeps the rest of the process readable; the message says why
        // it is there.
        let into_instance = name
            .split_once('.')
            .is_some_and(|(head, _)| self.insts.iter().any(|inst| inst.name == head));
        if into_instance {
            diags.push(
                Diag::warning(
                    DiagCode::UnsupportedConstruct,
                    format!(
                        "`{name}` reaches into an instance; a hierarchical reference is outside \
                         the subset, so a one-bit net stands in for it"
                    ),
                )
                .at(span),
            );
        } else {
            diags.push(
                Diag::warning(
                    DiagCode::ImplicitNet,
                    format!("`{name}` was never declared; inferring a one-bit net"),
                )
                .at(span),
            );
        }
        self.declare_net(Net {
            name: name.to_string(),
            written: None,
            width: 1,
            kind: NetKind::Logic,
            type_name: None,
            synthesised: false,
            span,
        })
    }
}

/// What elaboration needs to know about a port of the module being instantiated.
pub(super) struct ChildPort {
    pub(super) name: String,
    pub(super) dir: PortDir,
    /// The width the connection is coerced to, which is the width of the net a
    /// connection expression needs.
    pub(super) width: u32,
}
