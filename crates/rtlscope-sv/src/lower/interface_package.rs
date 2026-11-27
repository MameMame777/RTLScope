use super::*;

impl Lowerer {
    // ---------------------------------------------------------- interfaces ---

    /// `interface bus_if #(parameter W = 8) (input clk); ... modport slave
    /// (...); endinterface`
    ///
    /// Read like a module: the same header, the same body dispatch. What is
    /// kept is what elaboration unfolds — the signals, the logic among them,
    /// and the modports that give a port of this interface its directions.
    pub(super) fn interface_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::InterfaceDeclaration,
        path: &Path,
        file_imports: &[UImport],
    ) {
        let sv::InterfaceDeclaration::Ansi(ansi) = declaration else {
            let span = self.span(tree, RefNode::InterfaceDeclaration(declaration));
            self.diags.push(
                Diag::warning(
                    DiagCode::UnsupportedConstruct,
                    format!(
                        "{}: only an interface with an ANSI header is read; this one is skipped",
                        path.display()
                    ),
                )
                .at(span),
            );
            return;
        };
        let (header, _timeunits, items, _end, _label) = &ansi.nodes;
        let (_attrs, _keyword, _lifetime, identifier, imports, parameters, ports, _semi) =
            &header.nodes;
        for import in imports {
            self.package_import(tree, import);
        }
        let name = nav::identifier_str(tree, RefNode::InterfaceIdentifier(identifier))
            .unwrap_or_else(|| "<anonymous>".to_string());
        let span = self.span(tree, RefNode::InterfaceAnsiHeader(header));
        let params = parameters
            .as_ref()
            .map(|list| self.parameter_port_list(tree, list))
            .unwrap_or_default();
        let ports = ports.as_ref().map(|list| self.ansi_ports(tree, list)).unwrap_or_default();

        let mut lowered = Vec::new();
        let mut modports = Vec::new();
        for item in items {
            match item {
                sv::NonPortInterfaceItem::GenerateRegion(region) => {
                    let (_keyword, inner, _end) = &region.nodes;
                    lowered.extend(self.generate_items(tree, inner));
                }
                sv::NonPortInterfaceItem::InterfaceOrGenerateItem(inner) => match &**inner {
                    sv::InterfaceOrGenerateItem::Module(common) => {
                        let node = RefNode::ModuleCommonItem(&common.nodes.1);
                        lowered.extend(self.module_or_generate_item(tree, node));
                    }
                    sv::InterfaceOrGenerateItem::Extern(x) => {
                        let node = RefNode::InterfaceOrGenerateItemExtern(x);
                        lowered.push(self.unsupported_item(tree, node));
                    }
                },
                sv::NonPortInterfaceItem::ModportDeclaration(declaration) => {
                    modports.extend(self.modport_declaration(tree, declaration));
                }
                sv::NonPortInterfaceItem::TimeunitsDeclaration(_) => {}
                other => {
                    lowered.push(self.unsupported_item(tree, RefNode::NonPortInterfaceItem(other)))
                }
            }
        }

        let mut imports = file_imports.to_vec();
        imports.append(&mut self.pending_imports);

        if self.interfaces.iter().any(|i| i.name == name) {
            self.diags.push(
                Diag::warning(
                    DiagCode::DuplicateModule,
                    format!("interface `{name}` is declared more than once"),
                )
                .at(span),
            );
        }
        self.interfaces.push(UInterface {
            name,
            written: None,
            params,
            ports,
            imports,
            items: lowered,
            modports,
            span,
        });
    }

    /// `modport slave (input data, output ready, import get);`
    ///
    /// The signals and their directions. A function a modport imports is not
    /// a signal and not hardware until it is called, so it is passed over
    /// without a word; a clocking block or a `.name(expr)` port is reported.
    fn modport_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::ModportDeclaration,
    ) -> Vec<UModport> {
        let (_keyword, items, _semi) = &declaration.nodes;
        let mut out = Vec::new();
        for item in items.contents() {
            let (identifier, paren) = &item.nodes;
            let Some(name) = nav::identifier_str(tree, RefNode::ModportIdentifier(identifier))
            else {
                continue;
            };
            let span = self.span(tree, RefNode::ModportItem(item));
            let mut members = Vec::new();
            for ports in paren.nodes.1.contents() {
                match ports {
                    sv::ModportPortsDeclaration::Simple(simple) => {
                        let (_attrs, declaration) = &simple.nodes;
                        let (direction, list) = &declaration.nodes;
                        let Some(dir) = port_direction(tree, RefNode::PortDirection(direction))
                        else {
                            continue;
                        };
                        for port in list.contents() {
                            match port {
                                sv::ModportSimplePort::Ordered(ordered) => {
                                    let node = RefNode::PortIdentifier(&ordered.nodes.0);
                                    if let Some(member) = nav::identifier_str(tree, node.clone()) {
                                        let span = self.span(tree, node);
                                        members.push(UModportMember { name: member, dir, span });
                                    }
                                }
                                sv::ModportSimplePort::Named(named) => {
                                    let node = RefNode::ModportSimplePortNamed(named);
                                    self.unsupported_item(tree, node);
                                }
                            }
                        }
                    }
                    sv::ModportPortsDeclaration::Tf(_) => {}
                    sv::ModportPortsDeclaration::Clocking(clocking) => {
                        let node = RefNode::ModportPortsDeclarationClocking(clocking);
                        self.unsupported_item(tree, node);
                    }
                }
            }
            out.push(UModport { name, members, span });
        }
        out
    }

    /// What an interface port is a port of, from its header.
    pub(super) fn interface_port_header(
        &self,
        tree: &SyntaxTree,
        header: &sv::InterfacePortHeader,
    ) -> UIfacePort {
        let modport_of = |modport: &Option<(sv::Symbol, sv::ModportIdentifier)>| {
            modport.as_ref().and_then(|(_dot, modport)| {
                nav::identifier_str(tree, RefNode::ModportIdentifier(modport))
            })
        };
        match header {
            sv::InterfacePortHeader::Identifier(x) => {
                let (interface, modport) = &x.nodes;
                UIfacePort {
                    interface: nav::identifier_str(tree, RefNode::InterfaceIdentifier(interface)),
                    modport: modport_of(modport),
                }
            }
            sv::InterfacePortHeader::Interface(x) => {
                let (_keyword, modport) = &x.nodes;
                UIfacePort { interface: None, modport: modport_of(modport) }
            }
        }
    }

    // ------------------------------------------------------------ packages ---

    /// `package defs; ... endpackage`
    ///
    /// The items are lowered by the same dispatch as a module body: a package
    /// holds parameters, typedefs and functions, which are the declarations a
    /// module holds too, and whatever else is in one is reported the same way.
    /// A function is marked with the package it came from, because its body
    /// names the package's constants bare and a caller may never have imported
    /// them.
    pub(super) fn package_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::PackageDeclaration,
        file_imports: &[UImport],
    ) {
        let (_attrs, _keyword, _lifetime, identifier, _semi, _timeunits, items, _end, _label) =
            &declaration.nodes;
        let name = nav::identifier_str(tree, RefNode::PackageIdentifier(identifier))
            .unwrap_or_else(|| "<anonymous>".to_string());
        let span = self.span(tree, RefNode::PackageDeclaration(declaration));

        let mut lowered = Vec::new();
        for (_attrs, item) in items {
            match item {
                sv::PackageItem::PackageOrGenerateItemDeclaration(inner) => {
                    let node = RefNode::PackageOrGenerateItemDeclaration(inner);
                    lowered.extend(self.module_or_generate_item(tree, node));
                }
                // An `export` re-publishes names this pass does not track, and
                // a timeunit says nothing about them; neither is a gap worth a
                // warning.
                sv::PackageItem::PackageExportDeclaration(_)
                | sv::PackageItem::TimeunitsDeclaration(_) => {}
                sv::PackageItem::AnonymousProgram(program) => {
                    lowered.push(self.unsupported_item(tree, RefNode::AnonymousProgram(program)));
                }
            }
        }
        for item in &mut lowered {
            if let UItem::Function { func } = item {
                func.package = Some(name.clone());
            }
        }

        let mut imports = file_imports.to_vec();
        imports.append(&mut self.pending_imports);

        if self.packages.iter().any(|p| p.name == name) {
            self.diags.push(
                Diag::warning(
                    DiagCode::DuplicateModule,
                    format!("package `{name}` is declared more than once"),
                )
                .at(span),
            );
        }
        self.packages.push(UPackage { name, written: None, imports, items: lowered, span });
    }

    /// `import defs::*;` or `import defs::WIDTH, defs::mode_t;`, wherever it
    /// sits: each item is kept for the module or package being lowered.
    pub(super) fn package_import(
        &mut self,
        tree: &SyntaxTree,
        import: &sv::PackageImportDeclaration,
    ) {
        let (_keyword, list, _semi) = &import.nodes;
        for item in list.contents() {
            let span = self.span(tree, RefNode::PackageImportItem(item));
            let (package, name) = match item {
                sv::PackageImportItem::Identifier(x) => {
                    let (package, _colons, identifier) = &x.nodes;
                    (
                        nav::identifier_str(tree, RefNode::PackageIdentifier(package)),
                        nav::identifier_str(tree, RefNode::Identifier(identifier)),
                    )
                }
                sv::PackageImportItem::Asterisk(x) => {
                    let (package, _colons, _star) = &x.nodes;
                    (nav::identifier_str(tree, RefNode::PackageIdentifier(package)), None)
                }
            };
            if let Some(package) = package {
                self.pending_imports.push(UImport { package, item: name, span });
            }
        }
    }
}
