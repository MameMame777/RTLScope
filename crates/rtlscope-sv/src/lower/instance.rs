use super::*;

impl Lowerer {
    pub(super) fn module_instantiation(
        &mut self,
        tree: &SyntaxTree,
        instantiation: &sv::ModuleInstantiation,
    ) -> Vec<UItem> {
        let (module_identifier, parameters, instances, _semi) = &instantiation.nodes;
        let Some(module_name) =
            nav::identifier_str(tree, RefNode::ModuleIdentifier(module_identifier))
        else {
            return vec![self.unsupported_item(tree, RefNode::ModuleInstantiation(instantiation))];
        };

        let param_overrides = parameters
            .as_ref()
            .map(|p| self.parameter_value_assignment(tree, p))
            .unwrap_or(UParamOverrides::Empty);

        let mut out = Vec::new();
        for instance in instances.contents() {
            let (name_of_instance, connections) = &instance.nodes;
            let Some(name) = nav::identifier_str(tree, RefNode::NameOfInstance(name_of_instance))
            else {
                continue;
            };
            let span = self.span(tree, RefNode::HierarchicalInstance(instance));
            let conns = match &connections.nodes.1 {
                Some(list) => self.port_connections(tree, list),
                None => UConns::Empty,
            };
            out.push(UItem::Inst {
                inst: UInstance {
                    module_name: module_name.clone(),
                    name,
                    written: None,
                    param_overrides: param_overrides.clone(),
                    conns,
                    span,
                },
            });
        }
        out
    }

    fn parameter_value_assignment(
        &mut self,
        tree: &SyntaxTree,
        assignment: &sv::ParameterValueAssignment,
    ) -> UParamOverrides {
        let (_hash, paren) = &assignment.nodes;
        let Some(list) = &paren.nodes.1 else { return UParamOverrides::Empty };
        match list {
            sv::ListOfParameterAssignments::Ordered(ordered) => {
                let values = ordered
                    .nodes
                    .0
                    .contents()
                    .into_iter()
                    .map(|entry| self.param_expression(tree, &entry.nodes.0))
                    .collect();
                UParamOverrides::Positional { values }
            }
            sv::ListOfParameterAssignments::Named(named) => {
                let mut values = Vec::new();
                for entry in named.nodes.0.contents() {
                    let (_dot, identifier, paren) = &entry.nodes;
                    let Some(name) =
                        nav::identifier_str(tree, RefNode::ParameterIdentifier(identifier))
                    else {
                        continue;
                    };
                    let Some(expression) = &paren.nodes.1 else { continue };
                    values.push((name, self.param_expression(tree, expression)));
                }
                UParamOverrides::Named { values }
            }
        }
    }

    fn param_expression(&mut self, tree: &SyntaxTree, expression: &sv::ParamExpression) -> UExpr {
        match expression {
            sv::ParamExpression::MintypmaxExpression(m) => match &**m {
                sv::MintypmaxExpression::Expression(e) => self.expr(tree).expression(e),
                sv::MintypmaxExpression::Ternary(_) => {
                    self.expr(tree).unsupported_public(RefNode::MintypmaxExpression(m))
                }
            },
            other => self.expr(tree).unsupported_public(RefNode::ParamExpression(other)),
        }
    }

    fn port_connections(&mut self, tree: &SyntaxTree, list: &sv::ListOfPortConnections) -> UConns {
        match list {
            sv::ListOfPortConnections::Ordered(ordered) => {
                let mut values = Vec::new();
                for entry in ordered.nodes.0.contents() {
                    let Some(node) = entry.nodes.1.as_ref() else {
                        values.push(None);
                        continue;
                    };
                    let expr = self.expr(tree).expression(node);
                    // A positional connection is written as a bare expression,
                    // so the expression is the text an edit replaces. Recorded
                    // here for the same reason `.port(net)` is: without it a
                    // wire connected this way could be read but not rewired.
                    values.push(Some(expr));
                }
                UConns::Positional { values }
            }
            sv::ListOfPortConnections::Named(named) => {
                let mut conns = Vec::new();
                let mut wildcard = false;
                for entry in named.nodes.0.contents() {
                    match entry {
                        sv::NamedPortConnection::Asterisk(_) => wildcard = true,
                        sv::NamedPortConnection::Identifier(identifier) => {
                            let (_attrs, _dot, port_identifier, paren) = &identifier.nodes;
                            let Some(port) =
                                nav::identifier_str(tree, RefNode::PortIdentifier(port_identifier))
                            else {
                                continue;
                            };
                            let span =
                                self.span(tree, RefNode::NamedPortConnectionIdentifier(identifier));
                            // `.port` with no parentheses is shorthand for
                            // `.port(port)`; normalise it here so elaboration
                            // only ever sees one form.
                            let expr = match paren {
                                // `.port` shorthand writes no expression, so
                                // there is no text of its own for one; the
                                // span it borrows is the connection's.
                                None => Some(UExpr::ident(port.clone(), span)),
                                Some(paren) => match paren.nodes.1.as_ref() {
                                    None => None,
                                    Some(node) => {
                                        let expr = self.expr(tree).expression(node);
                                        // The value inside the parentheses,
                                        // recorded separately from the whole
                                        // connection: rewiring replaces this
                                        // and must leave the author's spacing
                                        // around it alone.
                                        Some(expr)
                                    }
                                },
                            };
                            conns.push(UConn { port, expr, span });
                        }
                    }
                }
                if wildcard { UConns::Wildcard { conns } } else { UConns::Named { conns } }
            }
        }
    }
}
