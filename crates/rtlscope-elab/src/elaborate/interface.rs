use super::*;

/// What an interface port of a module was connected to: the interface, the
/// parameters its instance was built with, and the modport when the port
/// itself named none. Part of the key a module is elaborated under, because
/// `interface c` is a different set of ports for every interface it is given.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct IfaceBinding {
    pub(super) port: String,
    pub(super) interface: String,
    pub(super) params: Vec<(String, i64)>,
    pub(super) modport: Option<String>,
}

/// An interface as it stands inside a module — an instance of one, or one of
/// the module's own interface ports — with the nets its signals became.
#[derive(Clone, Debug)]
pub(super) struct IfaceInst {
    pub(super) interface: String,
    pub(super) params: Vec<(String, i64)>,
    pub(super) modport: Option<String>,
    /// Signal name, and the net it is here.
    pub(super) members: Vec<(String, NetId)>,
}

/// One signal of an interface, sized: what an instance declares and what a
/// port of it unfolds into.
pub(super) struct Signal {
    pub(super) name: String,
    pub(super) written: Option<String>,
    pub(super) width: u32,
    pub(super) kind: NetKind,
    pub(super) type_name: Option<String>,
    pub(super) span: Span,
}

impl<'a> Elaborator<'a> {
    /// Which interface each interface port of a child is being given.
    ///
    /// Read off the connections before the child is elaborated, because the
    /// child's ports depend on it: `interface c` is whatever `.c(bus)` says.
    pub(super) fn interface_bindings(&self, inst: &UInstance, body: &Body) -> Vec<IfaceBinding> {
        let Some(child) = self.by_name.get(inst.module_name.as_str()) else { return Vec::new() };
        let mut out = Vec::new();
        for uport in &child.ports {
            let Some(iface_port) = &uport.iface else { continue };
            let named = match &inst.conns {
                UConns::Named { conns } | UConns::Wildcard { conns } => conns
                    .iter()
                    .find(|conn| conn.port == uport.name)
                    .and_then(|conn| conn.expr.as_ref())
                    .and_then(ident_name),
                _ => None,
            };
            // `.*` gives the port the interface of the same name, if there is one.
            let actual = named.or_else(|| {
                matches!(inst.conns, UConns::Wildcard { .. }).then(|| uport.name.clone())
            });
            let Some(actual) = actual else { continue };
            let Some(found) = body.ifaces.get(&actual) else { continue };
            if found.interface.is_empty() {
                continue;
            }
            out.push(IfaceBinding {
                port: uport.name.clone(),
                interface: found.interface.clone(),
                params: found.params.clone(),
                modport: iface_port.modport.clone().or_else(|| found.modport.clone()),
            });
        }
        out.sort();
        out
    }

    /// `.bus(b)` where `bus` is an interface port of the child: each of the
    /// ports it unfolded into is wired to the like-named signal of `b`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn connect_bundle(
        &mut self,
        inst: &UInstance,
        conn: &UConn,
        indices: &[usize],
        child_ports: &[ChildPort],
        body: &mut Body,
        resolved: &mut Vec<Conn>,
        bound: &mut HashSet<usize>,
    ) {
        // `.bus()` is an explicit "leave this open", as for a wire.
        let Some(expr) = &conn.expr else {
            bound.extend(indices.iter().copied());
            return;
        };
        let Some(actual) = ident_name(expr) else {
            self.diags.push(
                Diag::warning(
                    DiagCode::UnsupportedExpr,
                    format!(
                        "`{expr}` is not an interface; port `{}` of `{}` takes one, and is left \
                         unconnected",
                        conn.port, inst.name
                    ),
                )
                .at(conn.span),
            );
            return;
        };
        let Some(found) = body.ifaces.get(&actual).cloned() else {
            self.diags.push(
                Diag::warning(
                    DiagCode::PortNotFound,
                    format!(
                        "`{actual}` is not an interface instance or interface port here, so \
                         port `{}` of `{}` is left unconnected",
                        conn.port, inst.name
                    ),
                )
                .at(conn.span),
            );
            return;
        };
        // An interface nobody named: the parent's generic port that had nothing
        // connected, already reported there.
        if found.interface.is_empty() {
            bound.extend(indices.iter().copied());
            return;
        }
        for &index in indices {
            let port = &child_ports[index];
            // The child's port is `bus.valid`; the signal is `valid`.
            let member = port.name.split_once('.').map_or(port.name.as_str(), |(_, m)| m);
            match found.members.iter().find(|(name, _)| name == member) {
                Some((_, net)) => {
                    resolved.push(Conn::new(
                        PortId(index as u32),
                        NetRef::Full { net: *net },
                        conn.span,
                    ));
                    bound.insert(index);
                }
                None => self.diags.push(
                    Diag::warning(
                        DiagCode::PortNotFound,
                        format!(
                            "`{actual}` (`{}`) has no signal `{member}` for port `{}` of `{}`",
                            found.interface, port.name, inst.name
                        ),
                    )
                    .at(conn.span),
                ),
            }
        }
    }

    /// `.*` binds every remaining port to a net of the same name.
    pub(super) fn bind_wildcard(
        &mut self,
        inst: &UInstance,
        child_ports: &[ChildPort],
        bound: &mut HashSet<usize>,
        resolved: &mut Vec<Conn>,
        body: &mut Body,
    ) {
        for (index, port) in child_ports.iter().enumerate() {
            if bound.contains(&index) {
                continue;
            }
            let name = &port.name;
            match body.lookup(name) {
                Some(net) => {
                    // Nothing was written for this port: `.*` bound it. There
                    // is no text to replace, and `Span::UNKNOWN` is how the
                    // editor is told that changing it means inserting an
                    // explicit connection instead.
                    let id = PortId(index as u32);
                    let net = NetRef::Full { net };
                    let conn = Conn::new(id, net, Span::UNKNOWN);
                    resolved.push(conn);
                    bound.insert(index);
                }
                None => {
                    self.diags.push(
                        Diag::warning(
                            DiagCode::WildcardNoMatch,
                            format!(
                                "`.*` on `{}` found no net named `{name}` to bind port `{name}`",
                                inst.name
                            ),
                        )
                        .at(inst.span),
                    );
                }
            }
        }
    }

    /// Resolves a connection expression to something a port can be wired to.
    pub(super) fn net_ref_of(
        &mut self,
        expr: &UExpr,
        scope: &Scope,
        body: &mut Body,
        inst_name: &str,
        port: &ChildPort,
    ) -> Option<NetRef> {
        match &*expr.kind {
            UExprKind::Ident { name } => {
                Some(NetRef::Full { net: body.lookup_or_create(name, expr.span, &mut self.diags) })
            }
            UExprKind::Int { .. } | UExprKind::Sized { .. } => {
                let value = self.try_eval(expr, scope)?;
                // An unsized constant in a connection takes 32 bits, per IEEE.
                let width = match &*expr.kind {
                    UExprKind::Sized { value } => value.width,
                    _ => 32,
                };
                Some(NetRef::Const { value: ConstBits::from_i64(width, value) })
            }
            UExprKind::Range { base, msb, lsb } => {
                let name = ident_name(base)?;
                let net = body.lookup_or_create(&name, expr.span, &mut self.diags);
                let msb = self.try_eval(msb, scope)?;
                let lsb = self.try_eval(lsb, scope)?;
                Some(NetRef::Slice { net, msb: msb.max(lsb) as u32, lsb: msb.min(lsb) as u32 })
            }
            UExprKind::Index { base, index } => {
                let name = ident_name(base)?;
                let net = body.lookup_or_create(&name, expr.span, &mut self.diags);
                let bit = self.try_eval(index, scope)? as u32;
                Some(NetRef::Slice { net, msb: bit, lsb: bit })
            }
            // Anything else is logic written in the connection itself:
            // `.rst(!rst_n)`, `.lp({p, n})`, `.sel(a ? b : c)`. It becomes the
            // net it would have been if someone had declared one, driven by a
            // continuous assignment — which is what synthesis does, and what
            // keeps the edge in the block diagram instead of an open pin.
            //
            // An expression that could not be assigned to can only be feeding
            // the instance, whatever the port's declared direction says — which
            // matters for a black box, whose adopted pins have no direction to
            // go on.
            _ if port.dir == PortDir::Input || !is_lvalue(expr) => {
                let name = body.unique_name(&format!("{inst_name}.{}", port.name));
                let net = body.declare_net(Net {
                    name: name.clone(),
                    written: None,
                    width: port.width,
                    kind: NetKind::Logic,
                    type_name: None,
                    synthesised: true,
                    span: expr.span,
                });
                let lhs = UExpr::new(UExprKind::Ident { name }, expr.span);
                let process = ProcBuilder {
                    scope,
                    names: body,
                    diags: &mut self.diags,
                    prelude: Vec::new(),
                    depth: 0,
                }
                .continuous_assign(&lhs, expr, expr.span);
                body.push_process(process);
                Some(NetRef::Full { net })
            }
            _ => {
                self.diags.push(
                    Diag::warning(
                        DiagCode::UnsupportedExpr,
                        format!(
                            "`{expr}` is not a form a port can be connected to yet; \
                             the port is left unconnected"
                        ),
                    )
                    .at(expr.span),
                );
                None
            }
        }
    }

    // ---------------------------------------------------------- interfaces ---

    /// `bus_if #(.W(8)) b ();` inside a module.
    ///
    /// An interface is a bundle of nets with logic of its own, so it is walked
    /// as a generate block named after the instance would be: its declarations
    /// become the nets `b.data`, `b.valid`, ..., its processes the module's
    /// own. The names are then bound with the prefix, which is how `b.valid`
    /// in the module's logic — and in a connection, `.bus(b)` — finds them.
    pub(super) fn instantiate_interface(
        &mut self,
        inst: &UInstance,
        scope: &Scope,
        prefix: &str,
        body: &mut Body,
    ) {
        let Some(iface) = self.interfaces.get(inst.module_name.as_str()).copied() else { return };
        let overrides = self.parameter_overrides(inst, scope);
        let params = self.evaluate_param_list(
            &iface.params,
            &iface.imports,
            &overrides,
            &iface.name,
            inst.span,
        );
        let (iscope, types, functions) = self.interface_scope(iface, &params);

        let name = format!("{prefix}{}", inst.name);
        let bundle = format!("{name}.");
        let first = body.nets.len();

        // The interface's own ports — the `clk` of `interface bus_if (input
        // clk)` — are signals of the bundle too, wired up by the connections
        // written at the instantiation.
        let mut own_ports: Vec<(&UPort, NetId)> = Vec::new();
        for uport in &iface.ports {
            let width = self.declared_width(
                uport.packed.as_ref(),
                uport.net_type,
                uport.type_name.as_ref(),
                &types,
                &iscope,
                uport.span,
            );
            let kind = self.net_kind_of(uport.unpacked.as_ref(), &iscope, uport.span);
            let id = body.declare_net(Net {
                name: format!("{bundle}{}", uport.name),
                written: None,
                width,
                kind,
                type_name: uport.type_name.clone(),
                synthesised: false,
                span: uport.span,
            });
            own_ports.push((uport, id));
        }

        // Its functions and typedefs are in reach of its own logic, and of
        // nothing else.
        let saved_functions = std::mem::replace(&mut body.functions, functions);
        let saved_types = std::mem::replace(&mut body.types, types.clone());
        body.push_scope();
        for (uport, id) in &own_ports {
            body.bind_name(&uport.name, *id);
        }
        self.walk_items(&iface.items, &iscope, &types, &bundle, None, body);
        body.pop_scope();
        body.functions = saved_functions;
        body.types = saved_types;

        // Everything the walk declared is a signal of the bundle, and is
        // reachable from the module by its full name.
        let mut members = Vec::new();
        let mut nets = Vec::new();
        let declared: Vec<NetId> = body.nets.indices().skip(first).collect();
        for id in declared {
            let net = &body.nets[id];
            if net.synthesised {
                continue;
            }
            let Some(member) = net.name.strip_prefix(&bundle) else { continue };
            let (member, full) = (member.to_string(), net.name.clone());
            members.push((member, id));
            nets.push(id);
            body.bind_name(&full, id);
        }

        self.connect_interface_ports(inst, &own_ports, scope, body);

        let bindings =
            params.iter().filter(|p| !p.is_local).map(|p| (p.name.clone(), p.value)).collect();
        body.ifaces.insert(
            name.clone(),
            IfaceInst { interface: iface.name.clone(), params: bindings, modport: None, members },
        );
        body.iface_insts.push(IfaceInstance {
            name,
            written: inst.written.as_ref().map(|written| format!("{prefix}{written}")),
            interface: iface.name.clone(),
            nets,
            span: inst.span,
        });
    }

    /// The scope an interface's own declarations are read in: its imports,
    /// its parameters, its typedefs and its functions.
    fn interface_scope(
        &mut self,
        iface: &UInterface,
        params: &[Param],
    ) -> (Scope, TypeWidths, HashMap<String, UFunction>) {
        let mut scope = Scope::new();
        let mut types = TypeWidths::new();
        let mut enums = Vec::new();
        let mut functions = HashMap::new();
        self.seed(&iface.imports, &mut scope, &mut types, &mut enums, &mut functions);
        for param in params {
            bind(&mut scope, &param.name, param.value, param.width);
        }
        types.extend(self.collect_types(&iface.items, &mut scope));
        collect_functions(&iface.items, &mut functions);
        (scope, types, functions)
    }

    /// The connections written at an interface instantiation: `bus_if b
    /// (.clk(clk))` drives the bundle's own `clk` port, as an assignment.
    fn connect_interface_ports(
        &mut self,
        inst: &UInstance,
        own_ports: &[(&UPort, NetId)],
        scope: &Scope,
        body: &mut Body,
    ) {
        let mut pairs: Vec<(usize, &UExpr, Span)> = Vec::new();
        match &inst.conns {
            UConns::Empty => {}
            UConns::Positional { values } => {
                for (index, value) in values.iter().enumerate() {
                    if let Some(expr) = value {
                        pairs.push((index, expr, expr.span));
                    }
                }
            }
            UConns::Named { conns } | UConns::Wildcard { conns } => {
                for conn in conns {
                    let Some(expr) = &conn.expr else { continue };
                    match own_ports.iter().position(|(port, _)| port.name == conn.port) {
                        Some(index) => pairs.push((index, expr, conn.span)),
                        None => self.diags.push(
                            Diag::warning(
                                DiagCode::PortNotFound,
                                format!("`{}` has no port `{}`", inst.module_name, conn.port),
                            )
                            .at(conn.span),
                        ),
                    }
                }
            }
        }
        for (index, expr, span) in pairs {
            let Some((uport, net)) = own_ports.get(index) else {
                self.diags.push(
                    Diag::warning(
                        DiagCode::TooManyConnections,
                        format!(
                            "`{}` has {} port(s), and `{}` connects more",
                            inst.module_name,
                            own_ports.len(),
                            inst.name
                        ),
                    )
                    .at(span),
                );
                continue;
            };
            let here = UExpr::new(UExprKind::Ident { name: body.nets[*net].name.clone() }, span);
            let (lhs, rhs) = match uport.dir.unwrap_or(PortDir::Input) {
                PortDir::Input => (&here, expr),
                PortDir::Output => (expr, &here),
                PortDir::Inout => {
                    self.diags.push(
                        Diag::warning(
                            DiagCode::UnsupportedConstruct,
                            format!(
                                "`{}` is an inout port of `{}`, which a bundle cannot carry yet",
                                uport.name, inst.module_name
                            ),
                        )
                        .at(span),
                    );
                    continue;
                }
            };
            let process = ProcBuilder {
                scope,
                names: body,
                diags: &mut self.diags,
                prelude: Vec::new(),
                depth: 0,
            }
            .continuous_assign(lhs, rhs, span);
            body.push_process(process);
        }
    }

    /// `bus_if.slave s` on a module: one port per signal the modport lists,
    /// with the modport's direction — `s.data`, `s.valid`, ... — and the
    /// bundle that remembers they were one port.
    ///
    /// Which interface, and with which parameters, comes from what the
    /// instantiation connected when there was one, and from the declaration
    /// otherwise: a top module's `bus_if.slave s` is the interface with its
    /// defaults.
    pub(super) fn unfold_bundle(
        &mut self,
        uport: &UPort,
        iface_port: &UIfacePort,
        bindings: &[IfaceBinding],
        ports: &mut Vec<Port>,
        body: &mut Body,
    ) {
        let bound = bindings.iter().find(|binding| binding.port == uport.name);
        let (iface_name, params, modport) = match (bound, &iface_port.interface) {
            (Some(binding), _) => (
                binding.interface.clone(),
                binding.params.clone(),
                iface_port.modport.clone().or_else(|| binding.modport.clone()),
            ),
            (None, Some(declared)) => (declared.clone(), Vec::new(), iface_port.modport.clone()),
            (None, None) => {
                self.diags.push(
                    Diag::warning(
                        DiagCode::PortUnconnected,
                        format!(
                            "`{}` is a generic `interface` port, and nothing here says which \
                             interface it is, so it has no signals",
                            uport.name
                        ),
                    )
                    .at(uport.span),
                );
                // Still a name: passing it on to a child, `.b(b)`, is not a
                // second mistake, and is not reported as one — here, or in
                // the parent, which finds an empty bundle to connect to.
                body.ifaces.insert(
                    uport.name.clone(),
                    IfaceInst {
                        interface: String::new(),
                        params: Vec::new(),
                        modport: iface_port.modport.clone(),
                        members: Vec::new(),
                    },
                );
                body.bundles.push(Bundle {
                    name: uport.name.clone(),
                    written: uport.written.clone(),
                    interface: String::new(),
                    modport: iface_port.modport.clone(),
                    ports: Vec::new(),
                    span: uport.span,
                });
                return;
            }
        };
        let Some(iface) = self.interfaces.get(iface_name.as_str()).copied() else {
            self.diags.push(
                Diag::warning(
                    DiagCode::ModuleNotFound,
                    format!(
                        "no source for interface `{iface_name}`; port `{}` is left without signals",
                        uport.name
                    ),
                )
                .at(uport.span),
            );
            return;
        };
        let signals = self.interface_signals(iface, &params);
        let directions: Option<Vec<(String, PortDir)>> =
            modport.as_ref().map(|modport| {
                match iface.modports.iter().find(|m| m.name == *modport) {
                    Some(found) => found.members.iter().map(|m| (m.name.clone(), m.dir)).collect(),
                    None => {
                        self.diags.push(
                            Diag::warning(
                                DiagCode::PortNotFound,
                                format!("`{iface_name}` has no modport `{modport}`"),
                            )
                            .at(uport.span),
                        );
                        Vec::new()
                    }
                }
            });

        let mut port_ids = Vec::new();
        let mut members = Vec::new();
        for signal in signals {
            // A modport lists the signals it exposes; a port with no modport
            // sees them all, and can drive or read any of them.
            let dir = match &directions {
                Some(list) => match list.iter().find(|(name, _)| *name == signal.name) {
                    Some((_, dir)) => *dir,
                    None => continue,
                },
                None => PortDir::Inout,
            };
            let name = format!("{}.{}", uport.name, signal.name);
            let written = (uport.written.is_some() || signal.written.is_some()).then(|| {
                format!(
                    "{}.{}",
                    uport.written.as_deref().unwrap_or(&uport.name),
                    signal.written.as_deref().unwrap_or(&signal.name)
                )
            });
            let net = body.declare_net(Net {
                name: name.clone(),
                written: written.clone(),
                width: signal.width,
                kind: signal.kind,
                type_name: signal.type_name.clone(),
                synthesised: false,
                // The net is the interface's signal, declared there; the port
                // is the module's, declared here.
                span: signal.span,
            });
            body.bind_name(&name, net);
            ports.push(Port { name, written, dir, net, span: uport.span });
            port_ids.push(PortId((ports.len() - 1) as u32));
            members.push((signal.name, net));
        }
        body.ifaces.insert(
            uport.name.clone(),
            IfaceInst {
                interface: iface_name.clone(),
                params: params.clone(),
                modport: modport.clone(),
                members,
            },
        );
        body.bundles.push(Bundle {
            name: uport.name.clone(),
            written: uport.written.clone(),
            interface: iface_name,
            modport,
            ports: port_ids,
            span: uport.span,
        });
    }

    /// The signals of an interface, sized with the given parameters: its own
    /// ports first, then what its body declares.
    fn interface_signals(&mut self, iface: &UInterface, params: &[(String, i64)]) -> Vec<Signal> {
        let given: Vec<(String, super::Override)> = params
            .iter()
            .map(|(name, value)| (name.clone(), super::Override::Value(*value)))
            .collect();
        let evaluated = self.evaluate_param_list(
            &iface.params,
            &iface.imports,
            &given,
            &iface.name,
            iface.span,
        );
        let (scope, types, _functions) = self.interface_scope(iface, &evaluated);
        let mut out = Vec::new();
        for uport in &iface.ports {
            let width = self.declared_width(
                uport.packed.as_ref(),
                uport.net_type,
                uport.type_name.as_ref(),
                &types,
                &scope,
                uport.span,
            );
            let kind = self.net_kind_of(uport.unpacked.as_ref(), &scope, uport.span);
            out.push(Signal {
                name: uport.name.clone(),
                written: uport.written.clone(),
                width,
                kind,
                type_name: uport.type_name.clone(),
                span: uport.span,
            });
        }
        self.collect_signals(&iface.items, &scope, &types, "", &mut out);
        out
    }

    /// The nets an item list declares, by name with any generate prefix, and
    /// nothing else: the declaration pass of `walk_items`, for reading an
    /// interface's shape without building its logic.
    ///
    /// A `generate for` is not unrolled here — its iterations are named by
    /// index, which is `walk_items`' job — so an interface that declares its
    /// signals in a loop unfolds into fewer ports than an instance of it has
    /// nets. Rare enough to leave, and the connection then says which signal
    /// is missing.
    fn collect_signals(
        &mut self,
        items: &[UItem],
        scope: &Scope,
        types: &TypeWidths,
        prefix: &str,
        out: &mut Vec<Signal>,
    ) {
        let mut scope = scope.clone();
        for item in items {
            match item {
                UItem::Param { param } => {
                    let value = param
                        .default
                        .as_ref()
                        .and_then(|default| self.try_eval(default, &scope))
                        .unwrap_or(0);
                    let width = param
                        .packed
                        .as_ref()
                        .map(|range| self.width_of(Some(range), &scope, param.span));
                    bind(&mut scope, &param.name, value, width);
                }
                UItem::Net { net } => {
                    let width = self.declared_width(
                        net.packed.as_ref(),
                        Some(net.net_type),
                        net.type_name.as_ref(),
                        types,
                        &scope,
                        net.span,
                    );
                    let kind = self.net_kind_of(net.unpacked.as_ref(), &scope, net.span);
                    out.push(Signal {
                        name: format!("{prefix}{}", net.name),
                        written: net.written.as_ref().map(|written| format!("{prefix}{written}")),
                        width,
                        kind,
                        type_name: net.type_name.clone(),
                        span: net.span,
                    });
                }
                UItem::GenerateBlock { label, items, .. } => {
                    let nested = match label {
                        Some(label) => format!("{prefix}{label}."),
                        None => prefix.to_string(),
                    };
                    self.collect_signals(items, &scope, types, &nested, out);
                }
                UItem::GenerateIf { cond, then_items, else_items, .. } => {
                    match self.try_eval(cond, &scope) {
                        Some(0) => self.collect_signals(else_items, &scope, types, prefix, out),
                        Some(_) => self.collect_signals(then_items, &scope, types, prefix, out),
                        None => {}
                    }
                }
                _ => {}
            }
        }
    }
}
