use super::names::tf_port_direction;
use super::*;

impl Lowerer {
    // ---------------------------------------------------------- functions ---

    /// `function automatic logic [7:0] sat(input logic [21:0] a); ... endfunction`
    ///
    /// Captured whole. A function is not hardware on its own — it becomes logic
    /// only where it is called — so elaboration copies the body into each call
    /// site rather than this pass turning it into anything.
    pub(super) fn function_declaration(
        &mut self,
        tree: &SyntaxTree,
        function: &sv::FunctionDeclaration,
    ) -> UItem {
        let whole = RefNode::FunctionDeclaration(function);
        let span = self.span(tree, whole.clone());
        let (_keyword, _lifetime, body) = &function.nodes;

        // The return type sits between the `function` keyword and the name, so
        // the first packed range under the declaration is the return width.
        let packed = match body {
            sv::FunctionBodyDeclaration::WithPort(with) => {
                self.packed_range(tree, RefNode::FunctionDataTypeOrImplicit(&with.nodes.0))
            }
            sv::FunctionBodyDeclaration::WithoutPort(without) => {
                self.packed_range(tree, RefNode::FunctionDataTypeOrImplicit(&without.nodes.0))
            }
        };

        let return_node = match body {
            sv::FunctionBodyDeclaration::WithPort(with) => {
                RefNode::FunctionDataTypeOrImplicit(&with.nodes.0)
            }
            sv::FunctionBodyDeclaration::WithoutPort(without) => {
                RefNode::FunctionDataTypeOrImplicit(&without.nodes.0)
            }
        };
        let net_type = net_type_of(tree, return_node.clone());
        let type_name = user_type_name(tree, return_node);

        let (name_node, statements) = match body {
            sv::FunctionBodyDeclaration::WithPort(with) => {
                (RefNode::FunctionIdentifier(&with.nodes.2), &with.nodes.6)
            }
            sv::FunctionBodyDeclaration::WithoutPort(without) => {
                (RefNode::FunctionIdentifier(&without.nodes.2), &without.nodes.5)
            }
        };
        let Some(name) = nav::identifier_str(tree, name_node) else {
            return self.unsupported_item(tree, whole);
        };

        // Arguments come either from the port list or, in the `without port`
        // form, from `input`-qualified declarations in the body.
        let mut args = Vec::new();
        if let sv::FunctionBodyDeclaration::WithPort(with) = body
            && let Some(list) = &with.nodes.3.nodes.1
        {
            self.tf_port_list(tree, list, &mut args);
        }
        for event in whole.clone().into_iter() {
            if let RefNode::TfPortDeclaration(declaration) = event {
                self.tf_port_declaration(tree, declaration, &mut args);
            }
        }

        // Locals are every other declaration in the body. Reusing the net path
        // means an array or a user-defined type inside a function is sized the
        // same way it would be at module level.
        let locals = self.tf_locals(tree, whole.clone());

        let outer = self.fn_name.replace(name.clone());
        let outer_flag = std::mem::replace(&mut self.fn_flag, early_return_flag(&name, statements));
        let flag = self.fn_flag.clone();
        let body = self.function_body(tree, statements, span);
        self.fn_name = outer;
        self.fn_flag = outer_flag;

        let mut locals = locals;
        if let Some(flag) = flag {
            // The flag is a net like any other local, so the inliner gives each
            // call site its own copy without knowing what it is for.
            locals.push(UNet {
                name: flag,
                written: None,
                net_type: UNetType::Logic,
                type_name: None,
                packed: None,
                unpacked: None,
                span,
            });
        }
        UItem::Function {
            func: UFunction {
                name,
                is_task: false,
                packed,
                net_type,
                type_name,
                args,
                locals,
                body,
                package: None,
                span,
            },
        }
    }

    /// `task automatic load_tx_byte(...); ... endtask`
    ///
    /// A task is a function with nothing coming back: it is called as a
    /// statement, and hands its results over through `output` arguments. The
    /// body is captured the same way, and inlined the same way.
    pub(super) fn task_declaration(
        &mut self,
        tree: &SyntaxTree,
        task: &sv::TaskDeclaration,
    ) -> UItem {
        let whole = RefNode::TaskDeclaration(task);
        let span = self.span(tree, whole.clone());
        let (_keyword, _lifetime, body) = &task.nodes;

        let (name_node, statements) = match body {
            sv::TaskBodyDeclaration::WithPort(with) => {
                (RefNode::TaskIdentifier(&with.nodes.1), &with.nodes.5)
            }
            sv::TaskBodyDeclaration::WithoutPort(without) => {
                (RefNode::TaskIdentifier(&without.nodes.1), &without.nodes.4)
            }
        };
        let Some(name) = nav::identifier_str(tree, name_node) else {
            return self.unsupported_item(tree, whole);
        };

        let mut args = Vec::new();
        if let sv::TaskBodyDeclaration::WithPort(with) = body
            && let Some(list) = &with.nodes.2.nodes.1
        {
            self.tf_port_list(tree, list, &mut args);
        }
        for event in whole.clone().into_iter() {
            if let RefNode::TfPortDeclaration(declaration) = event {
                self.tf_port_declaration(tree, declaration, &mut args);
            }
        }

        let locals = self.tf_locals(tree, whole);

        let outer = self.fn_name.replace(name.clone());
        let stmts =
            statements.iter().map(|statement| self.statement_or_null(tree, statement)).collect();
        self.fn_name = outer;

        UItem::Function {
            func: UFunction {
                name,
                is_task: true,
                packed: None,
                net_type: None,
                type_name: None,
                args,
                locals,
                body: UStmt::new(UStmtKind::Block { stmts, decls: Vec::new() }, span),
                package: None,
                span,
            },
        }
    }

    /// The variables declared inside a function or task body.
    fn tf_locals(&mut self, tree: &SyntaxTree, whole: RefNode<'_>) -> Vec<UNet> {
        let mut locals = Vec::new();
        for event in whole.into_iter() {
            let RefNode::BlockItemDeclaration(declaration) = event else { continue };
            for item in self.net_declaration(tree, RefNode::BlockItemDeclaration(declaration)) {
                if let UItem::Net { net } = item {
                    locals.push(net);
                }
            }
        }
        locals
    }

    /// A function or task's argument list, in order.
    ///
    /// An item with no type of its own inherits the previous one's, which is
    /// what `input logic [7:0] b0, b1` means. Getting that wrong does not just
    /// mis-size `b1` — the grammar hands its *name* over in the empty type
    /// slot, so the argument disappears entirely and every call to the function
    /// looks like it passed one argument too many.
    fn tf_port_list(
        &mut self,
        tree: &SyntaxTree,
        list: &sv::TfPortList,
        out: &mut Vec<UFunctionArg>,
    ) {
        let mut inherited: Option<(Option<URange>, Option<UNetType>, Option<String>)> = None;
        // A direction carries forward the same way a type does.
        let mut dir = PortDir::Input;
        for item in list.nodes.0.contents() {
            let (_attributes, direction, _var, data_type, identifier) = &item.nodes;
            if let Some(direction) = direction
                && let Some(explicit) = tf_port_direction(tree, direction)
            {
                dir = explicit;
            }
            let (name, span, declared) = match identifier {
                Some((port_identifier, _dimensions, _default)) => {
                    let Some(name) =
                        nav::identifier_str(tree, RefNode::PortIdentifier(port_identifier))
                    else {
                        continue;
                    };
                    let span = self.span(tree, RefNode::PortIdentifier(port_identifier));
                    let packed = self.packed_range(tree, RefNode::TfPortItem(item));
                    let net_type = net_type_of(tree, RefNode::TfPortItem(item));
                    let type_name = user_type_name(tree, RefNode::TfPortItem(item));
                    let declared = (packed.is_some() || net_type.is_some() || type_name.is_some())
                        .then_some((packed, net_type, type_name));
                    (name, span, declared)
                }
                // No name slot: the parser could not tell `b1` from a type, and
                // put it where a type would go.
                None => {
                    let node = RefNode::DataTypeOrImplicit(data_type);
                    let Some(name) = nav::identifier_str(tree, node.clone()) else { continue };
                    (name, self.span(tree, node), None)
                }
            };

            let (packed, net_type, type_name) = match declared {
                Some(declared) => {
                    inherited = Some(declared.clone());
                    declared
                }
                None => inherited.clone().unwrap_or_default(),
            };
            out.push(UFunctionArg { name, dir, packed, net_type, type_name, span });
        }
    }

    /// `input logic [7:0] a, b;` inside a body-style function declaration.
    fn tf_port_declaration(
        &mut self,
        tree: &SyntaxTree,
        declaration: &sv::TfPortDeclaration,
        out: &mut Vec<UFunctionArg>,
    ) {
        let packed = self.packed_range(tree, RefNode::TfPortDeclaration(declaration));
        let net_type = net_type_of(tree, RefNode::TfPortDeclaration(declaration));
        let type_name = user_type_name(tree, RefNode::TfPortDeclaration(declaration));
        let dir = tf_port_direction(tree, &declaration.nodes.1).unwrap_or(PortDir::Input);
        for (port_identifier, _dimensions, _default) in
            declaration.nodes.4.nodes.0.contents().iter()
        {
            let Some(name) = nav::identifier_str(tree, RefNode::PortIdentifier(port_identifier))
            else {
                continue;
            };
            let span = self.span(tree, RefNode::PortIdentifier(port_identifier));
            out.push(UFunctionArg {
                name,
                dir,
                packed: packed.clone(),
                net_type,
                type_name: type_name.clone(),
                span,
            });
        }
    }

    fn function_body(
        &mut self,
        tree: &SyntaxTree,
        statements: &[sv::FunctionStatementOrNull],
        span: Span,
    ) -> UStmt {
        let returns: Vec<bool> = statements
            .iter()
            .map(|s| unwrap_node!(RefNode::FunctionStatementOrNull(s), JumpStatement).is_some())
            .collect();
        let lowered =
            statements.iter().map(|statement| self.function_statement(tree, statement)).collect();
        let mut stmts = self.guard_after_return(lowered, &returns, span);

        // The flag starts clear, so the first statement runs unconditionally.
        if let Some(flag) = self.fn_flag.clone() {
            stmts.insert(
                0,
                UStmt::new(
                    UStmtKind::Assign {
                        lhs: UExpr::ident(&flag, span),
                        rhs: UExpr::int(0, span),
                        blocking: true,
                    },
                    span,
                ),
            );
        }
        UStmt::new(UStmtKind::Block { stmts, decls: Vec::new() }, span)
    }
}

/// The name of the "already returned" flag a function needs, or `None`.
///
/// Only a `return` with something after it needs one: the common tail `return`
/// is an assignment and nothing more.
pub(super) fn early_return_flag(
    name: &str,
    statements: &[sv::FunctionStatementOrNull],
) -> Option<String> {
    let leaves_early = statements.iter().enumerate().any(|(i, s)| {
        let has_return = unwrap_node!(RefNode::FunctionStatementOrNull(s), JumpStatement).is_some();
        has_return && i + 1 < statements.len()
    });
    // `$` is legal in an identifier after the first character and no one writes
    // it, so the flag cannot collide with a variable the function declared.
    let _ = name;
    leaves_early.then(|| "returned$".to_string())
}
