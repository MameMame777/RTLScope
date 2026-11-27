//! The elaboration pass.
//!
//! Turns the unresolved IR into a design where every width is a number, every
//! `generate` block has been unrolled, and every connection points at a net.
//!
//! The shape of the pass follows from one rule: **a module with different
//! parameters is a different module.** `params_sub #(.W(16))` and `params_sub`
//! cannot share a `Module`, because their ports are different widths. So
//! elaboration walks the instance tree from the top, and each `(name, bindings)`
//! pair it reaches becomes its own entry in the arena, memoised so a module
//! instantiated fifty times with the same parameters is built once.
//!
//! Process bodies are not lowered here yet — that is the next step. Everything
//! structural (hierarchy, ports, nets, connections) is complete, which is what
//! the block diagram is drawn from.

use std::collections::{HashMap, HashSet};

use rtlscope_ir::{
    Arena, Bundle, Conn, ConstBits, Design, Diag, DiagCode, Diagnostics, EnumMember, EnumType,
    IfaceInstance, Instance, Module, ModuleId, Net, NetId, NetKind, NetRef, Param, Port, PortDir,
    PortId, Process, Skipped, Span, UConn, UConns, UDesign, UExpr, UExprKind, UFunction,
    UIfacePort, UImport, UInstance, UInterface, UItem, UModule, UNetType, UParam, UParamOverrides,
    UPort, URange,
};

use crate::proc::{NameResolver, ProcBuilder};
use crate::value::{EvalError, Scope, eval};

mod body;
mod interface;
mod tops;

use body::{Body, ChildPort};
use interface::IfaceBinding;
pub use tops::candidate_tops;
use tops::{name_specialisations, specialised_name};

/// How deep the instance tree may go before we call it a cycle.
const MAX_DEPTH: usize = 64;

/// How many iterations one `generate for` may run.
const MAX_GENERATE_ITERATIONS: i64 = 10_000;

/// Identifies one specialisation of a module: its name plus the parameter
/// bindings it was elaborated with, sorted so the key is canonical.
type SpecKey = (String, Vec<(String, i64)>, Vec<IfaceBinding>);

/// What an instantiation gives a parameter.
///
/// `'0` / `'1` has no value of its own: it takes the width of the parameter it
/// is given to, which only the child's declaration knows.
#[derive(Debug, Clone, Copy)]
enum Override {
    Value(i64),
    Fill { ones: bool },
}

/// The width each user-defined type gives a declaration, within one module.
type TypeWidths = HashMap<String, u32>;

pub fn elaborate(uir: &UDesign, requested_top: Option<&str>) -> (Option<Design>, Diagnostics) {
    let mut elaborator = Elaborator::new(uir);
    elaborator.evaluate_packages();

    let Some(top_name) = elaborator.find_top(requested_top) else {
        return (None, elaborator.diags);
    };
    let top_span = uir.module_by_name(&top_name).map_or(Span::UNKNOWN, |m| m.span);
    let Some(top) = elaborator.elaborate_module(&top_name, &[], &[], top_span) else {
        return (None, elaborator.diags);
    };

    let mut modules = elaborator.modules;
    name_specialisations(&mut modules);
    let design =
        Design { modules, top, files: uir.files.clone(), generated: uir.generated.clone() };

    // The invariants are checked here rather than left to the caller: anything
    // this finds is an RTLScope bug, and a design that silently violates one
    // draws a wrong diagram instead of failing.
    let mut diags = elaborator.diags;
    diags.extend(crate::validate::validate(&design));
    (Some(design), diags)
}

struct Elaborator<'a> {
    uir: &'a UDesign,
    by_name: HashMap<&'a str, &'a UModule>,
    modules: Arena<Module>,
    cache: HashMap<SpecKey, ModuleId>,
    in_progress: HashSet<SpecKey>,
    diags: Diagnostics,
    depth: usize,
    /// Every package, evaluated once, in the order it was read.
    packages: Vec<(String, PackageInfo)>,
    interfaces: HashMap<&'a str, &'a UInterface>,
}

/// A package, evaluated: the names a module gets from it.
#[derive(Default, Clone)]
struct PackageInfo {
    /// Its constants — parameters and enum members — with their widths.
    scope: Scope,
    types: TypeWidths,
    enums: Vec<EnumType>,
    functions: HashMap<String, UFunction>,
}

impl<'a> Elaborator<'a> {
    fn new(uir: &'a UDesign) -> Self {
        let mut by_name = HashMap::new();
        for module in &uir.modules {
            by_name.entry(module.name.as_str()).or_insert(module);
        }
        Self {
            uir,
            by_name,
            modules: Arena::new(),
            cache: HashMap::new(),
            in_progress: HashSet::new(),
            diags: Diagnostics::new(),
            depth: 0,
            packages: Vec::new(),
            interfaces: {
                let mut interfaces = HashMap::new();
                for interface in &uir.interfaces {
                    interfaces.entry(interface.name.as_str()).or_insert(interface);
                }
                interfaces
            },
        }
    }

    // ------------------------------------------------------------ packages ---

    /// Evaluates every package once, in the order they were read.
    ///
    /// A package is a set of names, not hardware, so there is nothing to
    /// build: its parameters are folded, its typedefs sized, its enum members
    /// numbered and its functions kept for inlining, exactly as a module's own
    /// are — but once, here, rather than in every module that uses them. The
    /// items go in source order because each may use the ones above it, and a
    /// package may import another, which has to have been read before it.
    fn evaluate_packages(&mut self) {
        let uir = self.uir;
        for package in &uir.packages {
            let mut info = PackageInfo::default();
            self.seed(
                &package.imports,
                &mut info.scope,
                &mut info.types,
                &mut info.enums,
                &mut info.functions,
            );
            self.report_missing_imports(&package.imports);
            for item in &package.items {
                match item {
                    UItem::Param { param } => {
                        let value = param
                            .default
                            .as_ref()
                            .and_then(|default| {
                                self.try_eval_param(&param.name, default, &info.scope)
                            })
                            .unwrap_or(0);
                        let width = param
                            .packed
                            .as_ref()
                            .map(|range| self.width_of(Some(range), &info.scope, param.span));
                        match width {
                            Some(width) => info.scope.bind_sized(&param.name, value, width),
                            None => info.scope.bind(&param.name, value),
                        }
                    }
                    UItem::TypedefEnum { .. } | UItem::TypedefStruct { .. } => {
                        self.collect_types_into(
                            std::slice::from_ref(item),
                            &mut info.scope,
                            &mut info.types,
                            &mut info.enums,
                        );
                    }
                    UItem::Function { func } => {
                        info.functions.insert(func.name.clone(), func.clone());
                    }
                    // A variable in a package is a global shared between
                    // modules, which is not hardware this models. Anything
                    // else was already reported when it was read.
                    _ => {}
                }
            }
            self.packages.push((package.name.clone(), info));
        }
    }

    /// Puts the packages' names in reach of a module, or of another package.
    ///
    /// Every package's names are bound under their qualified spelling —
    /// `defs::WIDTH` needs no import — and the ones imported are bound bare as
    /// well. This runs before the module's own declarations are bound, so
    /// those land on top and win, as they do in the language.
    fn seed(
        &self,
        imports: &[UImport],
        scope: &mut Scope,
        types: &mut TypeWidths,
        enums: &mut Vec<EnumType>,
        functions: &mut HashMap<String, UFunction>,
    ) {
        for (package, info) in &self.packages {
            let imported = |name: &str| {
                imports.iter().any(|import| {
                    import.package == *package
                        && import.item.as_deref().is_none_or(|item| item == name)
                })
            };
            for (name, value, width) in info.scope.iter_sized() {
                bind(scope, &qualified(package, name), value, width);
                if imported(name) {
                    bind(scope, name, value, width);
                }
            }
            for (name, width) in &info.types {
                types.insert(qualified(package, name), *width);
                if imported(name) {
                    types.insert(name.clone(), *width);
                }
            }
            for enumeration in &info.enums {
                enums.push(EnumType {
                    name: qualified(package, &enumeration.name),
                    ..enumeration.clone()
                });
                if imported(&enumeration.name) {
                    enums.push(enumeration.clone());
                }
            }
            for (name, func) in &info.functions {
                functions.insert(qualified(package, name), func.clone());
                if imported(name) {
                    functions.insert(name.clone(), func.clone());
                }
            }
        }
    }

    /// An import of a package none of the files declared: its names are
    /// unknown, and every use of them will be reported as such, so this says
    /// why once.
    fn report_missing_imports(&mut self, imports: &[UImport]) {
        for import in imports {
            if !self.packages.iter().any(|(name, _)| *name == import.package) {
                self.diags.push(
                    Diag::warning(
                        DiagCode::PackageNotFound,
                        format!(
                            "package `{}` is not in any file that was read, so what it \
                             declares is unknown here",
                            import.package
                        ),
                    )
                    .at(import.span),
                );
            }
        }
    }

    // ------------------------------------------------------- top detection ---

    /// The module nothing instantiates.
    ///
    /// A design usually has exactly one. Several means the file set holds more
    /// than one design, and the user has to say which — guessing would silently
    /// analyse the wrong thing.
    fn find_top(&mut self, requested: Option<&str>) -> Option<String> {
        if let Some(name) = requested {
            if self.by_name.contains_key(name) {
                return Some(name.to_string());
            }
            // The name the author wrote, for a design a tool rewrote: `--top
            // Control` means `lights_Control` when that is what Veryl called it.
            if let Some(module) =
                self.uir.modules.iter().find(|m| m.written.as_deref() == Some(name))
            {
                return Some(module.name.clone());
            }
            self.diags.push(Diag::error(
                DiagCode::TopNotFound,
                format!("no module named `{name}` in the given sources"),
            ));
            return None;
        }

        let roots: Vec<&UModule> = {
            let names = candidate_tops(self.uir);
            self.uir.modules.iter().filter(|m| names.contains(&m.name)).collect()
        };

        match roots.as_slice() {
            [] => {
                self.diags.push(Diag::error(
                    DiagCode::TopNotFound,
                    "every module is instantiated by another, so there is no top; \
                     the sources may describe a cycle",
                ));
                None
            }
            [only] => Some(only.name.clone()),
            many => {
                let names: Vec<&str> = many.iter().map(|m| m.name.as_str()).collect();
                self.diags.push(Diag::error(
                    DiagCode::TopAmbiguous,
                    format!(
                        "{} modules are not instantiated by anything ({}); pass --top to choose",
                        names.len(),
                        names.join(", ")
                    ),
                ));
                None
            }
        }
    }

    // ------------------------------------------------------------- modules ---
    // (`candidate_tops` sits at the end of the file, since it is the one piece
    // of this pass a caller outside the crate needs.)

    fn elaborate_module(
        &mut self,
        name: &str,
        overrides: &[(String, Override)],
        bindings: &[IfaceBinding],
        instantiation_span: Span,
    ) -> Option<ModuleId> {
        let Some(umodule) = self.by_name.get(name).copied() else {
            // A module we have no source for: an IP stub, or a file the user
            // forgot to list. Drawn as an opaque box rather than dropped.
            self.diags.push(
                Diag::warning(
                    DiagCode::ModuleNotFound,
                    format!("no source for module `{name}`; treating it as a black box"),
                )
                .at(instantiation_span),
            );
            return Some(self.alloc_blackbox(name, instantiation_span));
        };

        let params = self.evaluate_params(umodule, overrides);
        let key: SpecKey = (
            name.to_string(),
            params.iter().map(|p| (p.name.clone(), p.value)).collect(),
            bindings.to_vec(),
        );

        if let Some(id) = self.cache.get(&key) {
            return Some(*id);
        }
        if self.in_progress.contains(&key) || self.depth >= MAX_DEPTH {
            self.diags.push(
                Diag::error(
                    DiagCode::RecursionLimitExceeded,
                    format!("module `{name}` instantiates itself, directly or indirectly"),
                )
                .at(instantiation_span),
            );
            return None;
        }

        self.in_progress.insert(key.clone());
        self.depth += 1;
        let module = self.build_module(umodule, params, &key);
        self.depth -= 1;
        self.in_progress.remove(&key);

        let id = self.modules.alloc(module);
        self.cache.insert(key, id);
        Some(id)
    }

    fn alloc_blackbox(&mut self, name: &str, span: Span) -> ModuleId {
        if let Some(id) = self.cache.get(&(name.to_string(), Vec::new(), Vec::new())) {
            return *id;
        }
        let module = Module {
            name: name.to_string(),
            base_name: name.to_string(),
            written: None,
            params: Vec::new(),
            enums: Vec::new(),
            bundles: Vec::new(),
            iface_insts: Vec::new(),
            ports: Vec::new(),
            nets: Arena::new(),
            insts: Vec::new(),
            procs: Vec::new(),
            skipped: Vec::new(),
            is_blackbox: true,
            span,
        };
        let id = self.modules.alloc(module);
        self.cache.insert((name.to_string(), Vec::new(), Vec::new()), id);
        id
    }

    /// Evaluates the header parameters in declaration order, so a later default
    /// may refer to an earlier parameter, with instantiation overrides applied.
    fn evaluate_params(
        &mut self,
        umodule: &UModule,
        overrides: &[(String, Override)],
    ) -> Vec<Param> {
        self.evaluate_param_list(
            &umodule.params,
            &umodule.imports,
            overrides,
            &umodule.name,
            umodule.span,
        )
    }

    /// The same for any parameter list: a module's, or an interface's.
    fn evaluate_param_list(
        &mut self,
        uparams: &[UParam],
        imports: &[UImport],
        overrides: &[(String, Override)],
        owner: &str,
        owner_span: Span,
    ) -> Vec<Param> {
        let mut scope = Scope::new();
        // `parameter int W = defs::WIDTH` — and, with an import, plain `WIDTH`.
        self.seed(
            imports,
            &mut scope,
            &mut TypeWidths::new(),
            &mut Vec::new(),
            &mut HashMap::new(),
        );
        let mut params = Vec::new();

        for uparam in uparams {
            let overridden =
                overrides.iter().find(|(name, _)| *name == uparam.name).map(|(_, value)| *value);
            let checked = uparam.packed.as_ref().map(|range| self.width_of_checked(range, &scope));
            let declared_width = checked.map(|width| width.unwrap_or(1));

            let value = match overridden {
                Some(Override::Value(value)) if !uparam.is_local => Some(value),
                Some(Override::Fill { ones }) if !uparam.is_local => {
                    // The width is the child's own declaration. When it cannot give a
                    // value, the default would be a plausible wrong number: say so.
                    let width = self.fill_width(checked, &uparam.packed_more, &scope);
                    let value = width.and_then(|width| fill_value(ones, width));
                    if value.is_none() {
                        self.diags.push(
                            Diag::error(
                                DiagCode::ParamNotConstant,
                                format!(
                                    "parameter `{}` of `{owner}` is given `'{}`, whose value depends on the declared width, \
                                     and that width is not a known size of 1 to 64 bits",
                                    uparam.name,
                                    u8::from(ones)
                                ),
                            )
                            .at(owner_span),
                        );
                    }
                    value
                }
                _ => match &uparam.default {
                    Some(default) => match &*default.kind {
                        UExprKind::Fill { ones } => {
                            let width = self.fill_width(checked, &uparam.packed_more, &scope);
                            match width.and_then(|width| fill_value(*ones, width)) {
                                Some(value) => Some(value),
                                None => self.try_eval_param(&uparam.name, default, &scope),
                            }
                        }
                        _ => self.try_eval_param(&uparam.name, default, &scope),
                    },
                    None => {
                        self.diags.push(
                            Diag::error(
                                DiagCode::ParamUnknown,
                                format!(
                                    "parameter `{}` has no default and was not given a value",
                                    uparam.name
                                ),
                            )
                            .at(uparam.span),
                        );
                        None
                    }
                },
            };

            let value = value.unwrap_or(0);
            // The declared width goes into scope too: a concatenation is where
            // `parameter logic [5:0] DT` differs from a plain integer.
            let width = declared_width;
            match width {
                Some(width) => scope.bind_sized(&uparam.name, value, width),
                None => scope.bind(&uparam.name, value),
            }
            params.push(Param {
                name: uparam.name.clone(),
                written: uparam.written.clone(),
                value,
                is_local: uparam.is_local,
                width,
                span: uparam.span,
            });
        }

        // An override naming a parameter the module does not have is a typo
        // that would otherwise do nothing at all.
        for (name, _) in overrides {
            if !uparams.iter().any(|p| p.name == *name) {
                self.diags.push(
                    Diag::warning(
                        DiagCode::ParamUnknown,
                        format!("`{owner}` has no parameter `{name}`"),
                    )
                    .at(owner_span),
                );
            }
        }

        params
    }

    fn build_module(&mut self, umodule: &UModule, params: Vec<Param>, key: &SpecKey) -> Module {
        let mut scope = Scope::new();
        let mut types = TypeWidths::new();
        let mut enums = Vec::new();
        let mut functions = HashMap::new();
        // What the packages give this module, before its own declarations, so
        // that those land on top.
        self.seed(&umodule.imports, &mut scope, &mut types, &mut enums, &mut functions);
        self.report_missing_imports(&umodule.imports);
        for param in &params {
            // With its width, where there was one. Rebuilding the scope from
            // values alone silently dropped every declared width, and a
            // concatenation of parameters then could not be folded at all.
            match param.width {
                Some(width) => scope.bind_sized(&param.name, param.value, width),
                None => scope.bind(&param.name, param.value),
            }
        }

        // Typedefs first. Their members are constants that widths, ports and
        // process bodies may all refer to, and their widths are what sizes a
        // declaration of that type — so nothing else can be resolved until they
        // are known.
        types.extend(self.collect_types(&umodule.items, &mut scope));
        // The same walk again, for the member names: a state machine read back
        // as numbers is a state machine nobody can check against the source.
        enums.extend(self.collect_enums(&umodule.items, &mut scope.clone()));

        // Functions are collected up front because a call may appear above the
        // declaration, and because a copy of the body is needed at each call
        // site rather than at the point it was written.
        collect_functions(&umodule.items, &mut functions);

        let mut body = Body {
            nets: Arena::new(),
            names: vec![HashMap::new()],
            insts: Vec::new(),
            procs: Vec::new(),
            skipped: Vec::new(),
            extra_params: Vec::new(),
            functions,
            call_sites: 0,
            types: types.clone(),
            package_scopes: self
                .packages
                .iter()
                .map(|(name, info)| (name.clone(), info.scope.clone()))
                .collect(),
            ifaces: HashMap::new(),
            bundles: Vec::new(),
            iface_insts: Vec::new(),
        };

        // Ports become nets first: everything else in the module may refer to
        // them, and a port with no net would break the Port -> NetId link.
        let ports = self.build_ports(umodule, &scope, &types, &key.2, &mut body);

        self.walk_items(&umodule.items, &scope, &types, "", None, &mut body);

        let mut params = params;
        params.extend(body.extra_params);

        Module {
            name: specialised_name(&umodule.name, key),
            base_name: umodule.name.clone(),
            written: umodule.written.clone(),
            params,
            enums,
            bundles: body.bundles,
            iface_insts: body.iface_insts,
            ports,
            nets: body.nets,
            insts: body.insts,
            procs: body.procs,
            skipped: body.skipped,
            is_blackbox: false,
            span: umodule.span,
        }
    }

    /// Evaluates every `typedef enum` in a module: binds its members as
    /// constants, and records the width a declaration of that type gets.
    ///
    /// Members auto-number from zero, each one after an explicit value carrying
    /// on from it. That is the SystemVerilog rule, and the reason `{ IDLE, RUN,
    /// DONE }` needs no values written at all.
    fn collect_types(&mut self, items: &[UItem], scope: &mut Scope) -> TypeWidths {
        let mut widths = TypeWidths::default();
        let mut enums = Vec::new();
        self.collect_types_into(items, scope, &mut widths, &mut enums);
        widths
    }

    /// The same walk, keeping the members as well as the widths.
    fn collect_enums(&mut self, items: &[UItem], scope: &mut Scope) -> Vec<EnumType> {
        let mut widths = TypeWidths::new();
        let mut enums = Vec::new();
        self.collect_types_into(items, scope, &mut widths, &mut enums);
        enums
    }

    fn collect_types_into(
        &mut self,
        items: &[UItem],
        scope: &mut Scope,
        widths: &mut TypeWidths,
        enums: &mut Vec<EnumType>,
    ) {
        for item in items {
            match item {
                UItem::TypedefEnum { name, packed, members, span } => {
                    // A bare `enum` is an `int`, so 32 bits, per IEEE 1800.
                    let width = match packed {
                        Some(range) => self.width_of(Some(range), scope, *span),
                        None => 32,
                    };
                    widths.insert(name.clone(), width);

                    let mut next = 0i64;
                    let mut collected = Vec::new();
                    for member in members {
                        let value = match &member.value {
                            Some(expr) => self.try_eval(expr, scope).unwrap_or(next),
                            None => next,
                        };
                        scope.bind(&member.name, value);
                        collected.push(EnumMember {
                            name: member.name.clone(),
                            written: member.written.clone(),
                            value,
                            span: member.span,
                        });
                        next = value + 1;
                    }
                    enums.push(EnumType { name: name.clone(), width, members: collected });
                }
                UItem::TypedefStruct { name, members, .. } => {
                    // A packed struct is a bit vector with names for its parts,
                    // so its width is its members' widths added up. A member
                    // of a type declared above it is sized through `widths`,
                    // which is why the order of the typedefs is kept.
                    let mut width = 0;
                    for member in members {
                        width += self.declared_width(
                            member.packed.as_ref(),
                            Some(member.net_type),
                            member.type_name.as_ref(),
                            widths,
                            scope,
                            member.span,
                        );
                    }
                    widths.insert(name.clone(), width);
                }
                // A typedef inside a generate block is visible outside it in
                // practice, and chasing the exceptions costs more than it saves.
                UItem::GenerateFor { body, .. } => {
                    self.collect_types_into(body, scope, widths, enums)
                }
                UItem::GenerateIf { then_items, else_items, .. } => {
                    self.collect_types_into(then_items, scope, widths, enums);
                    self.collect_types_into(else_items, scope, widths, enums);
                }
                UItem::GenerateBlock { items, .. } => {
                    self.collect_types_into(items, scope, widths, enums)
                }
                _ => {}
            }
        }
    }

    /// The width a declaration gets: from its own range, or from its type.
    fn declared_width(
        &mut self,
        packed: Option<&URange>,
        net_type: Option<UNetType>,
        type_name: Option<&String>,
        types: &TypeWidths,
        scope: &Scope,
        span: Span,
    ) -> u32 {
        if let Some(range) = packed {
            return self.width_of(Some(range), scope, span);
        }
        // `int x;` carries its width in the keyword, not in a range.
        if let Some(width) = net_type.and_then(UNetType::intrinsic_width) {
            return width;
        }
        let Some(name) = type_name else { return 1 };
        match types.get(name.as_str()) {
            Some(width) => *width,
            None => {
                // A type with no typedef in reach: imported from a package, or a
                // struct. One bit is a placeholder, and saying so is the whole
                // point — a silently mis-sized signal is worse than a warning.
                self.diags.push(
                    Diag::warning(
                        DiagCode::UnknownDataType,
                        format!(
                            "type `{name}` is not in the subset, so the width of this \
                             declaration is unknown; it is modelled as one bit for now"
                        ),
                    )
                    .at(span),
                );
                1
            }
        }
    }

    // --------------------------------------------------------------- ports ---

    fn build_ports(
        &mut self,
        umodule: &UModule,
        scope: &Scope,
        types: &TypeWidths,
        bindings: &[IfaceBinding],
        body: &mut Body,
    ) -> Vec<Port> {
        // A non-ANSI header gives only names; the directions and widths arrive
        // as body declarations, so gather those first.
        let mut declared: HashMap<&str, (&PortDir, Option<&URange>)> = HashMap::new();
        for item in &umodule.items {
            if let UItem::PortDecl { name, dir, packed, .. } = item {
                declared.insert(name.as_str(), (dir, packed.as_ref()));
            }
        }

        let mut ports = Vec::new();
        for uport in &umodule.ports {
            if let Some(iface_port) = &uport.iface {
                self.unfold_bundle(uport, iface_port, bindings, &mut ports, body);
                continue;
            }
            let body_decl = declared.get(uport.name.as_str());
            let dir = uport.dir.or(body_decl.map(|(dir, _)| **dir)).unwrap_or_else(|| {
                self.diags.push(
                    Diag::warning(
                        DiagCode::PortNotFound,
                        format!("port `{}` has no direction; assuming input", uport.name),
                    )
                    .at(uport.span),
                );
                PortDir::Input
            });
            let packed = uport.packed.as_ref().or(body_decl.and_then(|(_, p)| *p));
            let width = self.declared_width(
                packed,
                uport.net_type,
                uport.type_name.as_ref(),
                types,
                scope,
                uport.span,
            );
            let kind = self.net_kind_of(uport.unpacked.as_ref(), scope, uport.span);

            let net = body.declare_net(Net {
                name: uport.name.clone(),
                written: uport.written.clone(),
                width,
                kind,
                type_name: uport.type_name.clone(),
                synthesised: false,
                span: uport.span,
            });
            ports.push(Port {
                name: uport.name.clone(),
                written: uport.written.clone(),
                dir,
                net,
                span: uport.span,
            });
        }
        ports
    }

    fn width_of(&mut self, packed: Option<&URange>, scope: &Scope, span: Span) -> u32 {
        let Some(range) = packed else { return 1 };
        // The range failed to evaluate and was already reported; one bit is
        // the least misleading placeholder.
        let _ = span;
        self.width_of_checked(range, scope).unwrap_or(1)
    }

    /// The width of one range, or `None` (reported) when it does not evaluate.
    fn width_of_checked(&mut self, range: &URange, scope: &Scope) -> Option<u32> {
        let msb = self.try_eval(&range.msb, scope);
        let lsb = self.try_eval(&range.lsb, scope);
        match (msb, lsb) {
            (Some(msb), Some(lsb)) => Some((msb - lsb).unsigned_abs() as u32 + 1),
            _ => None,
        }
    }

    /// The width a `'0` / `'1` takes from a declaration: the product of every packed
    /// dimension. `None` when there is no declared range, or any dimension does not
    /// evaluate, so that the caller does not invent a value.
    fn fill_width(
        &mut self,
        first: Option<Option<u32>>,
        more: &[URange],
        scope: &Scope,
    ) -> Option<u32> {
        let mut total = u64::from(first??);
        for range in more {
            total = total.checked_mul(u64::from(self.width_of_checked(range, scope)?))?;
        }
        u32::try_from(total).ok()
    }

    fn net_kind_of(&mut self, unpacked: Option<&URange>, scope: &Scope, span: Span) -> NetKind {
        let Some(range) = unpacked else { return NetKind::Logic };
        let msb = self.try_eval(&range.msb, scope);
        let lsb = self.try_eval(&range.lsb, scope);
        match (msb, lsb) {
            (Some(msb), Some(lsb)) => {
                NetKind::Memory { depth: (msb - lsb).unsigned_abs() as u32 + 1 }
            }
            _ => {
                let _ = span;
                NetKind::Logic
            }
        }
    }

    // --------------------------------------------------------------- items ---

    /// Walks a scope's items, unrolling generate constructs as it goes.
    ///
    /// Declarations are processed before instances so that an instance may
    /// connect to a net declared below it, which SystemVerilog allows.
    #[allow(clippy::too_many_arguments)]
    fn walk_items(
        &mut self,
        items: &[UItem],
        scope: &Scope,
        types: &TypeWidths,
        prefix: &str,
        index: Option<i64>,
        body: &mut Body,
    ) {
        let mut scope = scope.clone();

        for item in items {
            match item {
                UItem::Param { param } => {
                    // The width comes first: `localparam logic [W-1:0] Z = '0`
                    // takes its width from the declaration, which is the one
                    // context a constant expression otherwise lacks.
                    let checked =
                        param.packed.as_ref().map(|range| self.width_of_checked(range, &scope));
                    let width = checked.map(|width| width.unwrap_or(1));
                    let value = param
                        .default
                        .as_ref()
                        .and_then(|default| match &*default.kind {
                            UExprKind::Fill { ones } => self
                                .fill_width(checked, &param.packed_more, &scope)
                                .and_then(|width| fill_value(*ones, width))
                                .or_else(|| self.try_eval(default, &scope)),
                            _ => self.try_eval(default, &scope),
                        })
                        .unwrap_or(0);
                    match width {
                        Some(width) => scope.bind_sized(&param.name, value, width),
                        None => scope.bind(&param.name, value),
                    }
                    body.extra_params.push(Param {
                        name: param.name.clone(),
                        written: param.written.clone(),
                        value,
                        is_local: true,
                        width,
                        span: param.span,
                    });
                }
                // An interface instance is a set of nets, so it is declared
                // here with the rest, ahead of the logic that names them.
                UItem::Inst { inst } if self.interfaces.contains_key(inst.module_name.as_str()) => {
                    self.instantiate_interface(inst, &scope, prefix, body);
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
                    let name = format!("{prefix}{}", net.name);
                    let written = net.written.as_ref().map(|written| format!("{prefix}{written}"));
                    let id = body.declare_net(Net {
                        name,
                        written,
                        width,
                        kind,
                        type_name: net.type_name.clone(),
                        synthesised: false,
                        span: net.span,
                    });
                    body.bind_name(&net.name, id);
                }
                _ => {}
            }
        }

        for item in items {
            match item {
                // Already handled: typedefs by `collect_types`, the rest by the
                // declaration pass above.
                UItem::Param { .. }
                | UItem::Net { .. }
                | UItem::PortDecl { .. }
                | UItem::TypedefEnum { .. }
                | UItem::TypedefStruct { .. } => {}
                UItem::Inst { inst } => {
                    if !self.interfaces.contains_key(inst.module_name.as_str()) {
                        self.instantiate(inst, &scope, prefix, body);
                    }
                }
                UItem::GenerateFor { genvar, init, cond, step, body: loop_body, span } => self
                    .unroll_for(
                        genvar, init, cond, step, loop_body, *span, &scope, types, prefix, body,
                    ),
                UItem::GenerateIf { cond, then_items, else_items, span } => {
                    match self.try_eval(cond, &scope) {
                        Some(0) => self.walk_items(else_items, &scope, types, prefix, index, body),
                        Some(_) => self.walk_items(then_items, &scope, types, prefix, index, body),
                        // The condition was already reported; taking neither
                        // branch is better than guessing which one.
                        None => {
                            let _ = span;
                        }
                    }
                }
                UItem::GenerateBlock { label, items, span } => {
                    let nested = match (label, index) {
                        (Some(label), Some(i)) => format!("{prefix}{label}[{i}]."),
                        (Some(label), None) => format!("{prefix}{label}."),
                        (None, _) => prefix.to_string(),
                    };
                    body.push_scope();
                    self.walk_items(items, &scope, types, &nested, None, body);
                    body.pop_scope();
                    let _ = span;
                }
                // Already collected, and a declaration on its own is not
                // hardware: the logic appears where the function is called.
                UItem::Function { .. } => {}
                UItem::Defparam { span, .. } => {
                    body.skipped.push(Skipped { construct: "defparam".into(), span: *span });
                }
                UItem::Unsupported { construct, span } => {
                    body.skipped.push(Skipped { construct: construct.clone(), span: *span });
                }
                UItem::Assign { lhs, rhs, span } => {
                    let process = ProcBuilder {
                        scope: &scope,
                        names: body,
                        diags: &mut self.diags,
                        prelude: Vec::new(),
                        depth: 0,
                    }
                    .continuous_assign(lhs, rhs, *span);
                    body.push_process(process);
                }
                UItem::Proc { kind, body: proc_body, span } => {
                    let process = ProcBuilder {
                        scope: &scope,
                        names: body,
                        diags: &mut self.diags,
                        prelude: Vec::new(),
                        depth: 0,
                    }
                    .process(kind, proc_body, *span);
                    body.push_process(process);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn unroll_for(
        &mut self,
        genvar: &str,
        init: &UExpr,
        cond: &UExpr,
        step: &UExpr,
        loop_body: &[UItem],
        span: Span,
        scope: &Scope,
        types: &TypeWidths,
        prefix: &str,
        body: &mut Body,
    ) {
        let Some(mut value) = self.try_eval(init, scope) else { return };
        let mut iterations = 0i64;

        loop {
            let mut iteration_scope = scope.child();
            iteration_scope.bind(genvar, value);

            match self.try_eval(cond, &iteration_scope) {
                Some(0) => break,
                Some(_) => {}
                None => return,
            }

            iterations += 1;
            if iterations > MAX_GENERATE_ITERATIONS {
                self.diags.push(
                    Diag::error(
                        DiagCode::GenerateLimitExceeded,
                        format!(
                            "`for` generate exceeded {MAX_GENERATE_ITERATIONS} iterations; \
                             the condition is probably never false"
                        ),
                    )
                    .at(span),
                );
                return;
            }

            body.push_scope();
            self.walk_items(loop_body, &iteration_scope, types, prefix, Some(value), body);
            body.pop_scope();

            let Some(next) = self.try_eval(step, &iteration_scope) else { return };
            if next == value {
                self.diags.push(
                    Diag::error(
                        DiagCode::GenerateLimitExceeded,
                        format!("`for` generate never advances `{genvar}`"),
                    )
                    .at(span),
                );
                return;
            }
            value = next;
        }
    }

    // ----------------------------------------------------------- instances ---

    fn instantiate(&mut self, inst: &UInstance, scope: &Scope, prefix: &str, body: &mut Body) {
        let overrides = self.parameter_overrides(inst, scope);
        let bindings = self.interface_bindings(inst, body);
        let Some(of) = self.elaborate_module(&inst.module_name, &overrides, &bindings, inst.span)
        else {
            return;
        };

        // A black box has no source, so the only thing that knows its pins is
        // the instantiation in front of us. Take them from there, otherwise
        // every connection would be reported as naming a port that does not
        // exist and the box would be drawn with no edges at all.
        if self.modules[of].is_blackbox {
            self.adopt_blackbox_ports(of, inst);
        }

        // The child's ports are needed to resolve connections; copy the shape
        // out so the arena is free to grow while we work.
        let child_ports: Vec<ChildPort> = self.modules[of]
            .ports
            .iter()
            .map(|p| ChildPort {
                name: p.name.clone(),
                dir: p.dir,
                width: self.modules[of].nets[p.net].width,
            })
            .collect();

        // An interface port of the child is several ports here, connected as
        // one: the bundle says which of the child's ports it stands for.
        let child_bundles: Vec<(String, Vec<usize>)> = self.modules[of]
            .bundles
            .iter()
            .map(|bundle| {
                (bundle.name.clone(), bundle.ports.iter().map(|p| p.0 as usize).collect())
            })
            .collect();
        let conns = self.resolve_connections(inst, &child_ports, &child_bundles, scope, body);
        body.insts.push(Instance {
            name: format!("{prefix}{}", inst.name),
            written: inst.written.as_ref().map(|written| format!("{prefix}{written}")),
            of,
            conns,
            span: inst.span,
        });
    }

    /// Gives a black box the pins the instantiation names.
    ///
    /// Direction and width are genuinely unknown — the module is flagged
    /// `is_blackbox` precisely so a consumer knows not to trust anything inside
    /// it — so they are recorded as one-bit `inout` rather than guessed at.
    /// Instantiating the same black box twice with different connections adds
    /// the union of their pins.
    fn adopt_blackbox_ports(&mut self, id: ModuleId, inst: &UInstance) {
        let names: Vec<String> = match &inst.conns {
            UConns::Named { conns } | UConns::Wildcard { conns } => {
                conns.iter().map(|conn| conn.port.clone()).collect()
            }
            // Positional connections carry no names at all.
            UConns::Positional { values } => {
                (0..values.len()).map(|index| format!("p{index}")).collect()
            }
            UConns::Empty => Vec::new(),
        };

        let module = &mut self.modules[id];
        let span = module.span;
        for name in names {
            if module.ports.iter().any(|port| port.name == name) {
                continue;
            }
            let net = module.nets.alloc(Net {
                name: name.clone(),
                written: None,
                width: 1,
                kind: NetKind::Logic,
                type_name: None,
                synthesised: false,
                span,
            });
            module.ports.push(Port { name, written: None, dir: PortDir::Inout, net, span });
        }
    }

    /// One parameter value of an instantiation. `'0` / `'1` is kept as itself: it takes the
    /// child's declared width, which is not known here.
    fn override_of(&mut self, name: &str, expr: &UExpr, scope: &Scope) -> Option<Override> {
        match &*expr.kind {
            UExprKind::Fill { ones } => Some(Override::Fill { ones: *ones }),
            _ => self.try_eval_param(name, expr, scope).map(Override::Value),
        }
    }

    fn parameter_overrides(&mut self, inst: &UInstance, scope: &Scope) -> Vec<(String, Override)> {
        match &inst.param_overrides {
            UParamOverrides::Empty => Vec::new(),
            UParamOverrides::Named { values } => values
                .iter()
                .filter_map(|(name, expr)| {
                    self.override_of(name, expr, scope).map(|value| (name.clone(), value))
                })
                .collect(),
            UParamOverrides::Positional { values } => {
                // Positional overrides bind to the child's parameters in
                // declaration order, so the child has to be looked up by name.
                let overridable = |params: &[UParam]| -> Vec<String> {
                    params.iter().filter(|p| !p.is_local).map(|p| p.name.clone()).collect()
                };
                let names: Vec<String> = self
                    .by_name
                    .get(inst.module_name.as_str())
                    .map(|m| overridable(&m.params))
                    .or_else(|| {
                        self.interfaces
                            .get(inst.module_name.as_str())
                            .map(|i| overridable(&i.params))
                    })
                    .unwrap_or_default();
                if values.len() > names.len() {
                    self.diags.push(
                        Diag::warning(
                            DiagCode::TooManyConnections,
                            format!(
                                "{} parameter values given but `{}` declares {}",
                                values.len(),
                                inst.module_name,
                                names.len()
                            ),
                        )
                        .at(inst.span),
                    );
                }
                names
                    .into_iter()
                    .zip(values)
                    .filter_map(|(name, expr)| {
                        self.override_of(&name, expr, scope).map(|value| (name, value))
                    })
                    .collect()
            }
        }
    }

    fn resolve_connections(
        &mut self,
        inst: &UInstance,
        child_ports: &[ChildPort],
        child_bundles: &[(String, Vec<usize>)],
        scope: &Scope,
        body: &mut Body,
    ) -> Vec<Conn> {
        let mut resolved: Vec<Conn> = Vec::new();
        let mut bound: HashSet<usize> = HashSet::new();

        let port_index = |name: &str| child_ports.iter().position(|p| p.name == name);

        match &inst.conns {
            UConns::Empty => {}
            UConns::Positional { values } => {
                // A bundle is several of the child's ports, and a position
                // names one: the two cannot be matched up without guessing.
                if !child_bundles.is_empty() {
                    self.diags.push(
                        Diag::warning(
                            DiagCode::UnsupportedConstruct,
                            format!(
                                "`{}` has interface ports, which positional connections cannot \
                                 be matched to; connect `{}` by name",
                                inst.module_name, inst.name
                            ),
                        )
                        .at(inst.span),
                    );
                    return resolved;
                }
                if values.len() > child_ports.len() {
                    self.diags.push(
                        Diag::warning(
                            DiagCode::TooManyConnections,
                            format!(
                                "{} connections given but `{}` has {} ports",
                                values.len(),
                                inst.module_name,
                                child_ports.len()
                            ),
                        )
                        .at(inst.span),
                    );
                }
                for (index, value) in values.iter().enumerate() {
                    if index >= child_ports.len() {
                        break;
                    }
                    let Some(expr) = value else { continue };
                    let port = &child_ports[index];
                    if let Some(net_ref) = self.net_ref_of(expr, scope, body, &inst.name, port) {
                        // A positional connection is written as bare
                        // expression, so that is what an edit replaces.
                        let id = PortId(index as u32);
                        resolved.push(Conn::new(id, net_ref, expr.span));
                        bound.insert(index);
                    }
                }
            }
            UConns::Named { conns } | UConns::Wildcard { conns } => {
                for conn in conns {
                    if let Some((_, indices)) = child_bundles.iter().find(|(b, _)| *b == conn.port)
                    {
                        self.connect_bundle(
                            inst,
                            conn,
                            indices,
                            child_ports,
                            body,
                            &mut resolved,
                            &mut bound,
                        );
                        continue;
                    }
                    let Some(index) = port_index(&conn.port) else {
                        self.diags.push(
                            Diag::warning(
                                DiagCode::PortNotFound,
                                format!("`{}` has no port `{}`", inst.module_name, conn.port),
                            )
                            .at(conn.span),
                        );
                        continue;
                    };
                    // `.port()` is an explicit "leave this open" and is not a
                    // mistake, so it binds nothing and warns about nothing.
                    // Marked bound all the same: a port written open is not a
                    // port nobody mentioned, and warning about it would be
                    // reporting the author's own decision back to them.
                    let Some(expr) = &conn.expr else {
                        bound.insert(index);
                        continue;
                    };
                    let port = &child_ports[index];
                    if let Some(net_ref) = self.net_ref_of(expr, scope, body, &inst.name, port) {
                        let id = PortId(index as u32);
                        resolved.push(Conn::new(id, net_ref, conn.span));
                        bound.insert(index);
                    }
                }

                if let UConns::Wildcard { .. } = &inst.conns {
                    self.bind_wildcard(inst, child_ports, &mut bound, &mut resolved, body);
                }
            }
        }

        for (index, port) in child_ports.iter().enumerate() {
            let name = &port.name;
            if !bound.contains(&index) {
                self.diags.push(
                    Diag::warning(
                        DiagCode::PortUnconnected,
                        format!("port `{}` of `{}` is not connected", name, inst.name),
                    )
                    .at(inst.span),
                );
            }
        }

        resolved.sort_by_key(|conn| conn.port);
        resolved
    }

    // -------------------------------------------------------------- shared ---

    /// Evaluates an expression, turning a failure into a diagnostic.
    ///
    /// A width or an array bound that will not evaluate is an error: the design
    /// that comes out is wrong, not merely incomplete.
    fn try_eval(&mut self, expr: &UExpr, scope: &Scope) -> Option<i64> {
        match eval(expr, scope) {
            Ok(value) => Some(value),
            Err(error) => {
                self.diags.push(Diag::error(code_for(&error), error.message()).at(error.span()));
                None
            }
        }
    }

    /// Evaluates a parameter value, where failing is a limitation rather than a
    /// fault.
    ///
    /// `PLLE2_BASE #(.BANDWIDTH("OPTIMIZED"))` is ordinary, correct RTL. The
    /// subset models integers only, so the string cannot be carried — but the
    /// design is not wrong, and calling it an error buries the real problems.
    /// Real evidence: 77 of 77 errors on a working design were string
    /// parameters passed to vendor primitives.
    fn try_eval_param(&mut self, name: &str, expr: &UExpr, scope: &Scope) -> Option<i64> {
        match eval(expr, scope) {
            Ok(value) => Some(value),
            Err(error) => {
                self.diags.push(
                    Diag::warning(
                        DiagCode::ParamNotConstant,
                        format!(
                            "parameter `{name}` is `{expr}`, which is not an integer;                              RTLScope models integer parameters only, so this one is ignored"
                        ),
                    )
                    .at(error.span()),
                );
                None
            }
        }
    }
}

/// Whether an expression names storage that could be driven from the far side.
///
/// A concatenation of signals can receive a value; `!rst_n` cannot.
fn is_lvalue(expr: &UExpr) -> bool {
    match &*expr.kind {
        UExprKind::Ident { .. } => true,
        UExprKind::Index { base, .. } | UExprKind::Range { base, .. } => is_lvalue(base),
        UExprKind::Concat { parts } => parts.iter().all(is_lvalue),
        _ => false,
    }
}

fn ident_name(expr: &UExpr) -> Option<String> {
    match &*expr.kind {
        UExprKind::Ident { name } => Some(name.clone()),
        _ => None,
    }
}

/// Collects every function declared anywhere in an item tree, generate blocks
/// included: a call inside a generate block still refers to the module's
/// functions, and a function declared inside one is visible to it.
/// `defs::WIDTH`: the spelling a qualified name is bound and looked up under.
fn qualified(package: &str, name: &str) -> String {
    format!("{package}::{name}")
}

/// The value of `'0` / `'1` once a declared width gives it one.
///
/// `None` when the width is 0 or past the 64 bits the evaluator carries, so
/// the caller falls back to the ordinary error rather than a wrong number.
fn fill_value(ones: bool, width: u32) -> Option<i64> {
    match (ones, width) {
        (_, 0) | (_, 65..) => None,
        (false, _) => Some(0),
        (true, 64) => Some(-1),
        (true, width) => Some((1i64 << width) - 1),
    }
}

fn bind(scope: &mut Scope, name: &str, value: i64, width: Option<u32>) {
    match width {
        Some(width) => scope.bind_sized(name, value, width),
        None => scope.bind(name, value),
    }
}

fn collect_functions(items: &[UItem], out: &mut HashMap<String, UFunction>) {
    for item in items {
        match item {
            UItem::Function { func } => {
                out.insert(func.name.clone(), func.clone());
            }
            UItem::GenerateFor { body, .. } => collect_functions(body, out),
            UItem::GenerateIf { then_items, else_items, .. } => {
                collect_functions(then_items, out);
                collect_functions(else_items, out);
            }
            UItem::GenerateBlock { items, .. } => collect_functions(items, out),
            _ => {}
        }
    }
}

fn code_for(error: &EvalError) -> DiagCode {
    match error {
        EvalError::UnknownName { .. } => DiagCode::ParamUnknown,
        EvalError::DivideByZero { .. } => DiagCode::DivisionByZero,
        _ => DiagCode::ParamNotConstant,
    }
}

/// Re-exported for the CLI, which reports connections by port name.
pub fn port_name(design: &Design, module: ModuleId, port: PortId) -> &str {
    &design.modules[module].ports[port.0 as usize].name
}
