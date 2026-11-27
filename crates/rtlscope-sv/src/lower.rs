//! Syntax tree to unresolved IR.
//!
//! Scope for this step is what `rtlscope dump-ports` needs: module headers,
//! parameters, ports, net declarations and instantiations. Process bodies and
//! `generate` unrolling arrive later; until then they become
//! [`UItem::Unsupported`] with the keyword the author wrote, so the gap shows up
//! in `--diag-format json` instead of as a module that quietly looks empty.
//!
//! Declarations are destructured through the typed AST so their order is
//! preserved. Leaves are found with `unwrap_node!`, which searches a subtree
//! rather than naming every intermediate production.

use std::path::{Path, PathBuf};

use rtlscope_ir::{
    BinOp, Diag, DiagCode, Diagnostics, PortDir, Span, UConn, UConns, UDesign, UExpr, UExprKind,
    UFunction, UFunctionArg, UIfacePort, UImport, UInstance, UInterface, UItem, UModport,
    UModportMember, UModule, UNet, UNetType, UPackage, UParam, UParamOverrides, UPort, UProcKind,
    URange, UStmt, UStmtKind,
};
use sv_parser::{self as sv, NodeEvent, RefNode, SyntaxTree, unwrap_node};

use crate::expr::ExprLower;
use crate::nav;
use crate::parse::{ParseError, ParseOptions, ParsedFile, parse_file};
use crate::source_map::SourceMap;

mod files;
mod generate;
mod instance;
mod interface_package;
mod names;
mod subroutine;

pub use files::lower_files;
use files::{decode_generic, differing, note_written_in};
use names::{identifiers_of, net_type_of, port_direction, user_type_name};

#[derive(Default)]
pub struct Lowerer {
    pub(crate) map: SourceMap,
    pub(crate) diags: Diagnostics,
    modules: Vec<UModule>,
    packages: Vec<UPackage>,
    interfaces: Vec<UInterface>,
    /// The `import` lines met while lowering the current module or package,
    /// wherever they were written in it. Taken when the declaration is done.
    pending_imports: Vec<UImport>,
    /// Where the editable constructs sit, for writing patches later.
    /// The function whose body is being lowered, if any.
    ///
    /// `return expr;` assigns to it: SystemVerilog gives a function's result
    /// the function's own name, and `return` is the other way to write that.
    pub(crate) fn_name: Option<String>,
    /// The flag standing in for "this function has already returned", when the
    /// body has a `return` that leaves before the end.
    ///
    /// `return` is control flow, and the hardware equivalent is a signal that
    /// says whether the result is settled: every statement after the return is
    /// guarded by it. `None` when the only `return` is the last statement, in
    /// which case there is nothing to guard and no flag to build.
    pub(crate) fn_flag: Option<String>,
}

impl Lowerer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn finish(mut self) -> (UDesign, Diagnostics) {
        self.note_written_names();
        let (files, generated) = self.map.into_parts();
        let design = UDesign {
            modules: self.modules,
            packages: self.packages,
            interfaces: self.interfaces,
            files,
            generated,
        };
        (design, self.diags)
    }

    /// Writes down, beside every name read from a generated file, the name the
    /// author gave it.
    ///
    /// One pass at the end rather than at each construction, because every
    /// named thing already carries a span, and the span already points at the
    /// author's own spelling — the map put it there. A name that comes back
    /// the same is not written down: the common case is no rename at all.
    fn note_written_names(&mut self) {
        let map = &self.map;
        for module in &mut self.modules {
            module.written = map
                .written_after_keyword(module.span)
                .filter(|written| *written != module.name)
                .map(|written| decode_generic(&module.name, written));
            for param in &mut module.params {
                param.written = differing(map.written_at(param.span), &param.name);
            }
            for port in &mut module.ports {
                port.written = differing(map.written_at(port.span), &port.name);
            }
            note_written_in(map, &mut module.items);
        }
        for package in &mut self.packages {
            package.written = map
                .written_after_keyword(package.span)
                .filter(|written| *written != package.name)
                .map(|written| decode_generic(&package.name, written));
            note_written_in(map, &mut package.items);
        }
        for interface in &mut self.interfaces {
            interface.written = map
                .written_after_keyword(interface.span)
                .filter(|written| *written != interface.name)
                .map(|written| decode_generic(&interface.name, written));
            for param in &mut interface.params {
                param.written = differing(map.written_at(param.span), &param.name);
            }
            for port in &mut interface.ports {
                port.written = differing(map.written_at(port.span), &port.name);
            }
            note_written_in(map, &mut interface.items);
        }
    }

    /// Records a file that could not be parsed, pointing at the offending line
    /// when `sv-parser` knew where it was.
    pub fn add_parse_error(&mut self, error: &ParseError) {
        let mut diag = Diag::error(DiagCode::ParseFailed, error.to_string());
        if let Some((path, offset)) = error.location() {
            let span = self.map.resolve_offset(path, offset, 1);
            if !span.is_unknown() {
                diag = diag.at(span);
            }
        }
        self.diags.push(diag);
    }

    pub fn add_file(&mut self, parsed: &ParsedFile) {
        let tree = &parsed.tree;
        // An `import` outside any declaration is for every module in the file
        // after it. Depth is counted so the ones inside a module are left to
        // the module, which meets them itself.
        let mut file_imports: Vec<UImport> = Vec::new();
        let mut depth = 0usize;
        for event in tree.into_iter().event() {
            match event {
                NodeEvent::Enter(RefNode::ModuleDeclaration(declaration)) => {
                    if depth == 0 {
                        self.module_declaration(tree, declaration, &parsed.path, &file_imports);
                    }
                    depth += 1;
                }
                NodeEvent::Enter(RefNode::PackageDeclaration(declaration)) => {
                    if depth == 0 {
                        self.package_declaration(tree, declaration, &file_imports);
                    }
                    depth += 1;
                }
                NodeEvent::Enter(RefNode::InterfaceDeclaration(declaration)) => {
                    if depth == 0 {
                        self.interface_declaration(tree, declaration, &parsed.path, &file_imports);
                    }
                    depth += 1;
                }
                NodeEvent::Leave(RefNode::ModuleDeclaration(_))
                | NodeEvent::Leave(RefNode::PackageDeclaration(_))
                | NodeEvent::Leave(RefNode::InterfaceDeclaration(_)) => {
                    depth = depth.saturating_sub(1);
                }
                NodeEvent::Enter(RefNode::PackageImportDeclaration(import)) if depth == 0 => {
                    self.package_import(tree, import);
                    file_imports.append(&mut self.pending_imports);
                }
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------ helpers ---

    pub(crate) fn span(&mut self, tree: &SyntaxTree, node: RefNode<'_>) -> Span {
        match nav::first_token(node) {
            Some(locate) => self.map.resolve(tree, &locate),
            None => Span::UNKNOWN,
        }
    }

    pub(crate) fn expr<'t>(&mut self, tree: &'t SyntaxTree) -> ExprLower<'t, '_> {
        ExprLower { tree, map: &mut self.map }
    }

    pub(crate) fn keyword_of(&self, tree: &SyntaxTree, node: RefNode<'_>) -> String {
        nav::first_token(node)
            .and_then(|locate| tree.get_str(&locate).map(str::to_owned))
            .unwrap_or_else(|| "<construct>".to_string())
    }

    pub(crate) fn unsupported_item(&mut self, tree: &SyntaxTree, node: RefNode<'_>) -> UItem {
        let construct = self.keyword_of(tree, node.clone());
        let span = self.span(tree, node);
        self.diags.push(
            Diag::warning(
                DiagCode::UnsupportedConstruct,
                format!("`{construct}` is outside the synthesisable subset and was skipped"),
            )
            .at(span),
        );
        UItem::Unsupported { construct, span }
    }

    // ------------------------------------------------------------ modules ---

    fn module_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::ModuleDeclaration,
        path: &Path,
        file_imports: &[UImport],
    ) {
        let mut module = match declaration {
            sv::ModuleDeclaration::Ansi(ansi) => {
                let (header, _timeunits, items, _end, _label) = &ansi.nodes;
                let mut module = self.ansi_header(tree, header);
                for item in items {
                    let lowered = self.non_port_module_item(tree, item);
                    module.items.extend(lowered);
                }
                module
            }
            sv::ModuleDeclaration::Nonansi(nonansi) => {
                let (header, _timeunits, items, _end, _label) = &nonansi.nodes;
                let mut module = self.nonansi_header(tree, header);
                for item in items {
                    let lowered = self.module_item(tree, item);
                    module.items.extend(lowered);
                }
                module
            }
            other => {
                let span = self.span(tree, RefNode::ModuleDeclaration(other));
                self.diags.push(
                    Diag::warning(
                        DiagCode::UnsupportedConstruct,
                        format!(
                            "{}: module declaration form is outside the subset",
                            path.display()
                        ),
                    )
                    .at(span),
                );
                return;
            }
        };

        // The whole declaration, down to `endmodule`, because that is what an
        // edit has to reach: adding a port or an instance is an insertion
        // inside this range and nowhere else.

        module.imports.extend(file_imports.iter().cloned());
        module.imports.append(&mut self.pending_imports);

        if self.modules.iter().any(|m| m.name == module.name) {
            self.diags.push(
                Diag::warning(
                    DiagCode::DuplicateModule,
                    format!("module `{}` is declared more than once", module.name),
                )
                .at(module.span),
            );
        }
        self.modules.push(module);
    }

    fn ansi_header(&mut self, tree: &SyntaxTree, header: &sv::ModuleAnsiHeader) -> UModule {
        let (_attrs, _keyword, _lifetime, identifier, imports, parameters, ports, _semi) =
            &header.nodes;
        // `module m import defs::*; (...)`: the imports come before the
        // parameters and ports, which may use what they bring in.
        for import in imports {
            self.package_import(tree, import);
        }

        let name = nav::identifier_str(tree, RefNode::ModuleIdentifier(identifier))
            .unwrap_or_else(|| "<anonymous>".to_string());
        let span = self.span(tree, RefNode::ModuleAnsiHeader(header));
        let params = parameters
            .as_ref()
            .map(|list| self.parameter_port_list(tree, list))
            .unwrap_or_default();
        let ports = ports.as_ref().map(|list| self.ansi_ports(tree, list)).unwrap_or_default();

        UModule {
            name,
            written: None,
            params,
            ports,
            items: Vec::new(),
            ansi_header: true,
            imports: Vec::new(),
            span,
        }
    }

    fn nonansi_header(&mut self, tree: &SyntaxTree, header: &sv::ModuleNonansiHeader) -> UModule {
        let (_attrs, _keyword, _lifetime, identifier, imports, parameters, ports, _semi) =
            &header.nodes;
        for import in imports {
            self.package_import(tree, import);
        }

        let name = nav::identifier_str(tree, RefNode::ModuleIdentifier(identifier))
            .unwrap_or_else(|| "<anonymous>".to_string());
        let span = self.span(tree, RefNode::ModuleNonansiHeader(header));
        let params = parameters
            .as_ref()
            .map(|list| self.parameter_port_list(tree, list))
            .unwrap_or_default();

        // A non-ANSI header lists bare names; direction and type arrive later as
        // body declarations, which elaboration merges in.
        let (_open, list, _close) = &ports.nodes.0.nodes;
        let mut lowered = Vec::new();
        for port in list.contents() {
            let Some(name) = nav::identifier_str(tree, RefNode::Port(port)) else { continue };
            let span = self.span(tree, RefNode::Port(port));
            lowered.push(UPort {
                name,
                written: None,
                dir: None,
                net_type: None,
                type_name: None,
                packed: None,
                unpacked: None,
                iface: None,
                span,
            });
        }

        UModule {
            name,
            written: None,
            params,
            ports: lowered,
            items: Vec::new(),
            ansi_header: false,
            imports: Vec::new(),
            span,
        }
    }

    // --------------------------------------------------------- parameters ---

    fn parameter_port_list(
        &mut self,
        tree: &SyntaxTree,
        list: &sv::ParameterPortList,
    ) -> Vec<UParam> {
        let mut out = Vec::new();
        match list {
            sv::ParameterPortList::Declaration(declaration) => {
                let (_hash, paren) = &declaration.nodes;
                for entry in paren.nodes.1.contents() {
                    self.parameter_port_declaration(tree, entry, &mut out);
                }
            }
            sv::ParameterPortList::Assignment(assignment) => {
                let (_hash, paren) = &assignment.nodes;
                let (first, rest) = &paren.nodes.1;
                self.param_assignments(tree, first, false, (None, Vec::new()), &mut out);
                for (_comma, entry) in rest {
                    self.parameter_port_declaration(tree, entry, &mut out);
                }
            }
            sv::ParameterPortList::Empty(_) => {}
        }
        out
    }

    fn parameter_port_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::ParameterPortDeclaration,
        out: &mut Vec<UParam>,
    ) {
        match declaration {
            sv::ParameterPortDeclaration::ParameterDeclaration(p) => {
                self.parameter_declaration(tree, p, false, out)
            }
            sv::ParameterPortDeclaration::LocalParameterDeclaration(p) => {
                self.local_parameter_declaration(tree, p, out)
            }
            sv::ParameterPortDeclaration::ParamList(p) => {
                let (data_type, assignments) = &p.nodes;
                let packed = self.packed_ranges(tree, RefNode::DataType(data_type));
                self.param_assignments(tree, assignments, false, packed, out);
            }
            sv::ParameterPortDeclaration::TypeList(t) => {
                let item =
                    self.unsupported_item(tree, RefNode::ParameterPortDeclarationTypeList(t));
                let _ = item;
            }
        }
    }

    fn parameter_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::ParameterDeclaration,
        is_local: bool,
        out: &mut Vec<UParam>,
    ) {
        match declaration {
            sv::ParameterDeclaration::Param(p) => {
                let (_keyword, data_type, assignments) = &p.nodes;
                let packed = self.packed_ranges(tree, RefNode::DataTypeOrImplicit(data_type));
                self.param_assignments(tree, assignments, is_local, packed, out);
            }
            sv::ParameterDeclaration::Type(t) => {
                self.unsupported_item(tree, RefNode::ParameterDeclarationType(t));
            }
        }
    }

    fn local_parameter_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::LocalParameterDeclaration,
        out: &mut Vec<UParam>,
    ) {
        match declaration {
            sv::LocalParameterDeclaration::Param(p) => {
                let (_keyword, data_type, assignments) = &p.nodes;
                let packed = self.packed_ranges(tree, RefNode::DataTypeOrImplicit(data_type));
                self.param_assignments(tree, assignments, true, packed, out);
            }
            sv::LocalParameterDeclaration::Type(t) => {
                self.unsupported_item(tree, RefNode::LocalParameterDeclarationType(t));
            }
        }
    }

    fn param_assignments(
        &mut self,
        tree: &SyntaxTree,
        assignments: &sv::ListOfParamAssignments,
        is_local: bool,
        (packed, packed_more): (Option<URange>, Vec<URange>),
        out: &mut Vec<UParam>,
    ) {
        for assignment in assignments.nodes.0.contents() {
            let (identifier, _dimensions, value) = &assignment.nodes;
            let Some(name) = nav::identifier_str(tree, RefNode::ParameterIdentifier(identifier))
            else {
                continue;
            };
            let span = self.span(tree, RefNode::ParamAssignment(assignment));
            let default = value
                .as_ref()
                .and_then(|(_eq, expression)| self.constant_param_expression(tree, expression));
            out.push(UParam {
                name,
                written: None,
                is_local,
                packed: packed.clone(),
                packed_more: packed_more.clone(),
                default,
                span,
            });
        }
    }

    fn constant_param_expression(
        &mut self,
        tree: &SyntaxTree,
        expression: &sv::ConstantParamExpression,
    ) -> Option<UExpr> {
        match expression {
            sv::ConstantParamExpression::ConstantMintypmaxExpression(m) => match &**m {
                sv::ConstantMintypmaxExpression::Unary(e) => {
                    Some(self.expr(tree).constant_expression(e))
                }
                sv::ConstantMintypmaxExpression::Ternary(_) => None,
            },
            // `parameter type T = int` and `parameter p = $` are both outside
            // the integer-only subset.
            _ => None,
        }
    }

    // -------------------------------------------------------------- ports ---

    fn ansi_ports(&mut self, tree: &SyntaxTree, list: &sv::ListOfPortDeclarations) -> Vec<UPort> {
        let (_open, entries, _close) = &list.nodes.0.nodes;
        let Some(entries) = entries else { return Vec::new() };

        let mut out: Vec<UPort> = Vec::new();
        for (_attrs, declaration) in entries.contents() {
            // A port that omits its header inherits the previous port's
            // direction *and* its type, per IEEE 1800 §23.2.2.2-3: in
            // `input logic [7:0] a, b`, `b` is also eight bits. Inheriting the
            // direction alone would leave it silently one bit wide.
            let inherited = out.last().cloned();
            if let Some(port) = self.ansi_port(tree, declaration, inherited.as_ref()) {
                out.push(port);
            }
        }
        out
    }

    fn ansi_port(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::AnsiPortDeclaration,
        inherited: Option<&UPort>,
    ) -> Option<UPort> {
        let (header_node, identifier, dimensions) = match declaration {
            sv::AnsiPortDeclaration::Net(net) => {
                let (header, identifier, dimensions, _default) = &net.nodes;
                let header = header.as_ref().map(RefNode::NetPortHeaderOrInterfacePortHeader);
                (header, identifier, dimensions.iter().collect::<Vec<_>>())
            }
            sv::AnsiPortDeclaration::Variable(variable) => {
                let (header, identifier, dimensions, _default) = &variable.nodes;
                let header = header.as_ref().map(RefNode::VariablePortHeader);
                let dimensions = dimensions
                    .iter()
                    .filter_map(|d| match d {
                        sv::VariableDimension::UnpackedDimension(u) => Some(&**u),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                (header, identifier, dimensions)
            }
            sv::AnsiPortDeclaration::Paren(paren) => {
                self.unsupported_item(tree, RefNode::AnsiPortDeclarationParen(paren));
                return None;
            }
        };

        let name = nav::identifier_str(tree, RefNode::PortIdentifier(identifier))?;
        let span = self.span(tree, RefNode::PortIdentifier(identifier));
        // The span names the port; the extent is its whole declaration, since
        // changing a port's width or direction rewrites the type in front of
        // the name rather than the name.

        // `bus_if.slave s`, `interface g`, `interface.master h`: a port that
        // is a whole interface rather than a wire. It has no direction, type
        // or width of its own; elaboration unfolds it into the interface's
        // signals, one port each.
        if let Some(RefNode::InterfacePortHeader(header)) =
            header_node.clone().and_then(|h| unwrap_node!(h, InterfacePortHeader))
        {
            let iface = self.interface_port_header(tree, header);
            return Some(UPort {
                name,
                written: None,
                dir: None,
                net_type: None,
                type_name: None,
                packed: None,
                unpacked: None,
                iface: Some(iface),
                span,
            });
        }

        let dir = header_node
            .clone()
            .and_then(|h| port_direction(tree, h))
            .or_else(|| inherited.and_then(|p| p.dir))
            .or(Some(PortDir::Inout));
        // The type comes from this port's own header, or — when it has none at
        // all — from the port it was declared alongside.
        let (net_type, packed) = match &header_node {
            Some(header) => {
                (net_type_of(tree, header.clone()), self.packed_range(tree, header.clone()))
            }
            None => match inherited {
                Some(previous) => (previous.net_type, previous.packed.clone()),
                None => (None, None),
            },
        };
        let unpacked = dimensions
            .first()
            .and_then(|d| self.unpacked_range(tree, RefNode::UnpackedDimension(d)));

        let type_name = match &header_node {
            Some(header) => user_type_name(tree, header.clone()),
            None => inherited.and_then(|previous| previous.type_name.clone()),
        };
        Some(UPort {
            name,
            written: None,
            dir,
            net_type,
            type_name,
            packed,
            unpacked,
            iface: None,
            span,
        })
    }

    /// The `= expr` of a declaration that drives what it declares.
    ///
    /// Only for a variable or net name: the dynamic-array and class forms carry
    /// something that is not an expression at all.
    fn decl_initialiser(&mut self, tree: &SyntaxTree, event: &RefNode<'_>) -> Option<UExpr> {
        let expression = match event {
            RefNode::NetDeclAssignment(assignment) => {
                assignment.nodes.2.as_ref().map(|(_eq, expression)| expression)
            }
            // Only the plain variable form: the dynamic-array and class forms
            // carry a `new`, which is not an expression at all.
            RefNode::VariableDeclAssignment(sv::VariableDeclAssignment::Variable(variable)) => {
                variable.nodes.2.as_ref().map(|(_eq, expression)| expression)
            }
            _ => None,
        }?;
        Some(self.expr(tree).expression(expression))
    }

    /// The `[msb:lsb]` of a vector declaration, if it has one.
    fn packed_range(&mut self, tree: &SyntaxTree, node: RefNode<'_>) -> Option<URange> {
        let range = unwrap_node!(node, PackedDimensionRange)?;
        let RefNode::PackedDimensionRange(range) = range else { return None };
        self.constant_range(tree, &range.nodes.0.nodes.1)
    }

    /// Every `[msb:lsb]` of a declaration: the first, and the second and later ones.
    ///
    /// A struct or union has no dimensions of this kind that are the declaration's own:
    /// the walk would also collect the members' (`struct packed {logic [3:0] a; ...}`),
    /// so it returns none, and a `'1` for such a parameter stays an error.
    fn packed_ranges(
        &mut self,
        tree: &SyntaxTree,
        node: RefNode<'_>,
    ) -> (Option<URange>, Vec<URange>) {
        if node.clone().into_iter().any(|n| matches!(n, RefNode::DataTypeStructUnion(_))) {
            return (None, Vec::new());
        }
        let mut all: Vec<URange> = Vec::new();
        for n in node {
            if let RefNode::PackedDimensionRange(range) = n {
                all.extend(self.constant_range(tree, &range.nodes.0.nodes.1));
            }
        }
        let mut all = all.into_iter();
        (all.next(), all.collect())
    }

    /// The array dimension that makes a declaration a memory.
    ///
    /// `[0:N-1]` is taken as written; the `[N]` shorthand is desugared to
    /// `[N-1:0]`, which is what it means, not a guess.
    fn unpacked_range(&mut self, tree: &SyntaxTree, node: RefNode<'_>) -> Option<URange> {
        let dimension = unwrap_node!(node, UnpackedDimension)?;
        let RefNode::UnpackedDimension(dimension) = dimension else { return None };
        match dimension {
            sv::UnpackedDimension::Range(range) => {
                self.constant_range(tree, &range.nodes.0.nodes.1)
            }
            sv::UnpackedDimension::Expression(expression) => {
                let (_open, inner, _close) = &expression.nodes.0.nodes;
                let size = self.expr(tree).constant_expression(inner);
                let span = size.span;
                let one = UExpr::int(1, span);
                let msb =
                    UExpr::new(UExprKind::Binary { op: BinOp::Sub, lhs: size, rhs: one }, span);
                Some(URange { msb, lsb: UExpr::int(0, span) })
            }
        }
    }

    fn constant_range(&mut self, tree: &SyntaxTree, range: &sv::ConstantRange) -> Option<URange> {
        let (msb, _colon, lsb) = &range.nodes;
        let msb = self.expr(tree).constant_expression(msb);
        let lsb = self.expr(tree).constant_expression(lsb);
        Some(URange { msb, lsb })
    }

    // -------------------------------------------------------------- items ---

    fn non_port_module_item(
        &mut self,
        tree: &SyntaxTree,
        item: &sv::NonPortModuleItem,
    ) -> Vec<UItem> {
        match item {
            // `generate ... endgenerate` is only a wrapper — IEEE 1800 makes the
            // keywords optional — so it contributes no structure of its own.
            sv::NonPortModuleItem::GenerateRegion(region) => {
                let (_keyword, items, _end) = &region.nodes;
                self.generate_items(tree, items)
            }
            sv::NonPortModuleItem::ModuleOrGenerateItem(inner) => {
                self.module_or_generate_item(tree, RefNode::ModuleOrGenerateItem(inner))
            }
            other => vec![self.unsupported_item(tree, RefNode::NonPortModuleItem(other))],
        }
    }

    fn module_item(&mut self, tree: &SyntaxTree, item: &sv::ModuleItem) -> Vec<UItem> {
        match item {
            sv::ModuleItem::PortDeclaration(declaration) => {
                self.port_declaration(tree, RefNode::PortDeclaration(&declaration.0))
            }
            sv::ModuleItem::NonPortModuleItem(inner) => self.non_port_module_item(tree, inner),
        }
    }

    /// Classifies a body item by looking for the construct it contains.
    ///
    /// Generate constructs are checked first: they nest instantiations and
    /// declarations, and a search that found those would report an unrolled
    /// design that was never elaborated.
    fn module_or_generate_item(&mut self, tree: &SyntaxTree, node: RefNode<'_>) -> Vec<UItem> {
        if let Some(found) = unwrap_node!(
            node.clone(),
            GenerateRegion,
            LoopGenerateConstruct,
            IfGenerateConstruct,
            CaseGenerateConstruct
        ) {
            return match found {
                RefNode::GenerateRegion(region) => self.generate_items(tree, &region.nodes.1),
                RefNode::LoopGenerateConstruct(construct) => {
                    vec![self.loop_generate(tree, construct)]
                }
                RefNode::IfGenerateConstruct(construct) => vec![self.if_generate(tree, construct)],
                // `case` generate is outside the subset (D2).
                other => vec![self.unsupported_item(tree, other)],
            };
        }

        // `defparam` is rejected by name rather than lumped in with the generic
        // skips: it is the one construct the subset refuses on purpose (D2),
        // because it makes a parameter's value depend on where you look rather
        // than on the instantiation.
        if let Some(override_node) = unwrap_node!(node.clone(), ParameterOverride) {
            let text = nav::subtree_text(tree, override_node.clone());
            let span = self.span(tree, override_node);
            self.diags.push(
                Diag::error(
                    DiagCode::DefparamUnsupported,
                    "`defparam` is not supported; move the value into the instantiation",
                )
                .at(span),
            );
            return vec![UItem::Defparam { text, span }];
        }

        if let Some(RefNode::ModuleInstantiation(instantiation)) =
            unwrap_node!(node.clone(), ModuleInstantiation)
        {
            return self.module_instantiation(tree, instantiation);
        }

        if let Some(RefNode::FunctionDeclaration(function)) =
            unwrap_node!(node.clone(), FunctionDeclaration)
        {
            return vec![self.function_declaration(tree, function)];
        }

        if let Some(RefNode::TaskDeclaration(task)) = unwrap_node!(node.clone(), TaskDeclaration) {
            return vec![self.task_declaration(tree, task)];
        }

        // Before declarations, and this order is load-bearing. An `always`
        // block may declare a variable inside it:
        //
        //     always_ff @(posedge clk) begin
        //         automatic logic tmp;
        //         ...
        //
        // and a search for a declaration finds that inner one, classifies the
        // whole block as a net declaration, and the process disappears — with
        // no diagnostic, because as far as the lowering knew it had understood
        // the item. Measured on real RTL: whole `always_ff` blocks vanished
        // this way, and the module came back with zero processes and nothing
        // reported.
        if let Some(RefNode::ContinuousAssign(assign)) =
            unwrap_node!(node.clone(), ContinuousAssign)
        {
            return self.continuous_assign(tree, RefNode::ContinuousAssign(assign));
        }

        if let Some(RefNode::AlwaysConstruct(construct)) =
            unwrap_node!(node.clone(), AlwaysConstruct)
        {
            return vec![self.always_construct(tree, construct)];
        }

        if let Some(RefNode::InitialConstruct(construct)) =
            unwrap_node!(node.clone(), InitialConstruct)
        {
            return vec![self.initial_construct(tree, construct)];
        }

        // An `import` is a data declaration as far as the grammar is concerned,
        // so it has to be met before the declaration search below, which
        // would find no name in it and quietly lower it to nothing.
        if let Some(RefNode::PackageImportDeclaration(import)) =
            unwrap_node!(node.clone(), PackageImportDeclaration)
        {
            self.package_import(tree, import);
            return Vec::new();
        }

        if let Some(RefNode::TypeDeclarationDataType(declaration)) =
            unwrap_node!(node.clone(), TypeDeclarationDataType)
            && let Some(item) = self.typedef(tree, declaration)
        {
            return vec![item];
        }

        if unwrap_node!(node.clone(), NetDeclaration, DataDeclaration).is_some() {
            return self.net_declaration(tree, node);
        }

        if let Some(RefNode::LocalParameterDeclaration(declaration)) =
            unwrap_node!(node.clone(), LocalParameterDeclaration)
        {
            let mut params = Vec::new();
            self.local_parameter_declaration(tree, declaration, &mut params);
            return params.into_iter().map(|param| UItem::Param { param }).collect();
        }

        if let Some(RefNode::ParameterDeclaration(declaration)) =
            unwrap_node!(node.clone(), ParameterDeclaration)
        {
            let mut params = Vec::new();
            self.parameter_declaration(tree, declaration, false, &mut params);
            return params.into_iter().map(|param| UItem::Param { param }).collect();
        }

        if unwrap_node!(node.clone(), PortDeclaration).is_some() {
            return self.port_declaration(tree, node);
        }

        // A `genvar` declaration says nothing the loop header does not repeat,
        // so it is handled by being dropped — not skipped, and so not reported.
        if unwrap_node!(node.clone(), GenvarDeclaration).is_some() {
            return Vec::new();
        }

        vec![self.unsupported_item(tree, node)]
    }

    fn port_declaration(&mut self, tree: &SyntaxTree, node: RefNode<'_>) -> Vec<UItem> {
        let Some(RefNode::PortDeclaration(declaration)) =
            unwrap_node!(node.clone(), PortDeclaration)
        else {
            return vec![self.unsupported_item(tree, node)];
        };

        let (dir, inner) = match declaration {
            sv::PortDeclaration::Input(d) => (PortDir::Input, RefNode::PortDeclarationInput(d)),
            sv::PortDeclaration::Output(d) => (PortDir::Output, RefNode::PortDeclarationOutput(d)),
            sv::PortDeclaration::Inout(d) => (PortDir::Inout, RefNode::PortDeclarationInout(d)),
            other => return vec![self.unsupported_item(tree, RefNode::PortDeclaration(other))],
        };

        let packed = self.packed_range(tree, inner.clone());
        let net_type = net_type_of(tree, inner.clone());
        let mut out = Vec::new();
        for name_node in identifiers_of(inner.clone()) {
            let Some(name) = tree.get_str(&name_node).map(str::to_owned) else { continue };
            let span = self.map.resolve(tree, &name_node);
            out.push(UItem::PortDecl {
                name,
                dir,
                net_type,
                packed: packed.clone(),
                unpacked: None,
                span,
            });
        }
        if out.is_empty() {
            return vec![self.unsupported_item(tree, inner)];
        }
        out
    }

    /// `typedef enum logic [1:0] { IDLE, RUN } state_e;`
    ///
    /// Returns `None` for a typedef of anything else — a struct, a union, an
    /// alias — so the caller can report it as the gap it is.
    fn typedef(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::TypeDeclarationDataType,
    ) -> Option<UItem> {
        let (_keyword, data_type, identifier, _dimensions, _semi) = &declaration.nodes;
        let name = nav::identifier_str(tree, RefNode::TypeIdentifier(identifier))?;
        let span = self.span(tree, RefNode::TypeDeclarationDataType(declaration));

        let enumeration = match data_type {
            sv::DataType::Enum(enumeration) => enumeration,
            sv::DataType::StructUnion(structure) => {
                return Some(self.typedef_struct(tree, declaration, structure, name, span));
            }
            _ => return None,
        };
        let (_enum_keyword, base, members, _packed) = &enumeration.nodes;

        // `enum logic [1:0]` gives the width; a bare `enum` is `int`, which the
        // range being absent stands for.
        let packed =
            base.as_ref().and_then(|base| self.packed_range(tree, RefNode::EnumBaseType(base)));

        let members = members
            .nodes
            .1
            .contents()
            .into_iter()
            .filter_map(|member| {
                let (identifier, range, value) = &member.nodes;
                if range.is_some() {
                    // `IDLE[3]` declares four members at once. Rare, and
                    // guessing at it would invent names that are not there.
                    self.unsupported_item(tree, RefNode::EnumNameDeclaration(member));
                    return None;
                }
                let name = nav::identifier_str(tree, RefNode::EnumIdentifier(identifier))?;
                let span = self.span(tree, RefNode::EnumNameDeclaration(member));
                let value = value
                    .as_ref()
                    .map(|(_eq, expression)| self.expr(tree).constant_expression(expression));
                Some(rtlscope_ir::UEnumMember { name, written: None, value, span })
            })
            .collect();

        Some(UItem::TypedefEnum { name, packed, members, span })
    }

    /// `typedef struct packed { logic [7:0] value; logic valid; } beat_t;`
    ///
    /// Each member is lowered as the net declaration it is shaped like, so a
    /// member of a typedef'd type or with a range of its own is carried the
    /// same way a net is. A union, or a struct that is not packed, has no
    /// single width to give a variable, and is reported rather than guessed.
    fn typedef_struct(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::TypeDeclarationDataType,
        structure: &sv::DataTypeStructUnion,
        name: String,
        span: Span,
    ) -> UItem {
        let (kind, packed, members, _dimensions) = &structure.nodes;
        let is_packed_struct = matches!(kind, sv::StructUnion::Struct(_)) && packed.is_some();
        if !is_packed_struct {
            return self.unsupported_item(tree, RefNode::TypeDeclarationDataType(declaration));
        }
        let (first, rest) = &members.nodes.1;
        let members = std::iter::once(first)
            .chain(rest)
            .flat_map(|member| self.net_declaration(tree, RefNode::StructUnionMember(member)))
            .filter_map(|item| match item {
                UItem::Net { net } => Some(net),
                _ => None,
            })
            .collect();
        UItem::TypedefStruct { name, members, span }
    }

    pub(crate) fn net_declaration(&mut self, tree: &SyntaxTree, node: RefNode<'_>) -> Vec<UItem> {
        // A user-defined type is carried by name rather than reported here.
        // Elaboration holds the typedefs and can size `state_e state;` properly;
        // only a name it still cannot resolve becomes a diagnostic, and that is
        // its call to make, not this one's.
        let type_name = user_type_name(tree, node.clone());
        let net_type = net_type_of(tree, node.clone()).unwrap_or(UNetType::Logic);
        let packed = self.packed_range(tree, node.clone());

        let mut out = Vec::new();
        for event in node.clone().into_iter() {
            let (identifier_node, dimension_search) = match &event {
                RefNode::VariableDeclAssignment(x) => {
                    (RefNode::VariableDeclAssignment(x), RefNode::VariableDeclAssignment(x))
                }
                RefNode::NetDeclAssignment(x) => {
                    (RefNode::NetDeclAssignment(x), RefNode::NetDeclAssignment(x))
                }
                _ => continue,
            };
            let Some(name) = nav::identifier_str(tree, identifier_node.clone()) else { continue };
            let span = self.span(tree, identifier_node);
            let unpacked = self.unpacked_range(tree, dimension_search);
            out.push(UItem::Net {
                net: UNet {
                    name: name.clone(),
                    written: None,
                    net_type,
                    type_name: type_name.clone(),
                    packed: packed.clone(),
                    unpacked,
                    span,
                },
            });

            // `wire [40:0] entry = rom[index];` declares a net *and* drives
            // it. Dropping the initialiser loses the whole assignment, so the
            // net looks undriven and everything it reads looks unread.
            //
            // A *variable* with an initialiser means something else:
            // `logic [7:0] count = 8'h00;` is the value it powers up holding,
            // not logic that drives it forever. Modelling it as a continuous
            // assignment would give it a second driver fighting the `always_ff`
            // that owns it.
            if let Some(value) = self.decl_initialiser(tree, &event) {
                let lhs = UExpr::ident(&name, span);
                out.push(match event {
                    RefNode::NetDeclAssignment(_) => UItem::Assign { lhs, rhs: value, span },
                    _ => UItem::Proc {
                        kind: UProcKind::Initial,
                        body: UStmt::new(
                            UStmtKind::Assign { lhs, rhs: value, blocking: true },
                            span,
                        ),
                        span,
                    },
                });
            }
        }

        if out.is_empty() {
            return vec![self.unsupported_item(tree, node)];
        }
        out
    }
}
