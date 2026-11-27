use super::*;

impl Lowerer {
    pub(super) fn generate_items(
        &mut self,
        tree: &SyntaxTree,
        items: &[sv::GenerateItem],
    ) -> Vec<UItem> {
        let mut out = Vec::new();
        for item in items {
            match item {
                sv::GenerateItem::ModuleOrGenerateItem(inner) => out.extend(
                    self.module_or_generate_item(tree, RefNode::ModuleOrGenerateItem(inner)),
                ),
                other => out.push(self.unsupported_item(tree, RefNode::GenerateItem(other))),
            }
        }
        out
    }

    /// Lowers the body of a generate construct.
    ///
    /// A labelled `begin : g_tap` becomes one [`UItem::GenerateBlock`] rather
    /// than loose items, because that label is what names the unrolled copies:
    /// `g_tap[0].u_x`. An unlabelled block contributes only its contents.
    fn generate_block(&mut self, tree: &SyntaxTree, block: &sv::GenerateBlock) -> Vec<UItem> {
        match block {
            sv::GenerateBlock::GenerateItem(item) => {
                self.generate_items(tree, std::slice::from_ref(item))
            }
            sv::GenerateBlock::Multiple(multiple) => {
                let (leading, _begin, trailing, items, _end, _tail) = &multiple.nodes;
                // The label may be written before `begin` or after it.
                let label = leading
                    .as_ref()
                    .map(|(id, _colon)| RefNode::GenerateBlockIdentifier(id))
                    .or_else(|| {
                        trailing.as_ref().map(|(_colon, id)| RefNode::GenerateBlockIdentifier(id))
                    })
                    .and_then(|node| nav::identifier_str(tree, node));
                let span = self.span(tree, RefNode::GenerateBlockMultiple(multiple));
                let items = self.generate_items(tree, items);
                match label {
                    Some(label) => vec![UItem::GenerateBlock { label: Some(label), items, span }],
                    None => items,
                }
            }
        }
    }

    pub(super) fn loop_generate(
        &mut self,
        tree: &SyntaxTree,
        construct: &sv::LoopGenerateConstruct,
    ) -> UItem {
        let (_keyword, paren, block) = &construct.nodes;
        let (_open, (initialisation, _semi, condition, _semi2, iteration), _close) = &paren.nodes;
        let (_genvar_keyword, genvar_identifier, _eq, init_expression) = &initialisation.nodes;

        let genvar = nav::identifier_str(tree, RefNode::GenvarIdentifier(genvar_identifier))
            .unwrap_or_else(|| "<genvar>".to_string());
        let init = self.expr(tree).constant_expression(init_expression);
        let cond = self.expr(tree).constant_expression(&condition.nodes.0);
        let step = self.genvar_step(tree, iteration, &genvar);
        let span = self.span(tree, RefNode::LoopGenerateConstruct(construct));
        let body = self.generate_block(tree, block);

        UItem::GenerateFor { genvar, init, cond, step, body, span }
    }

    /// The value the genvar takes on the next iteration.
    ///
    /// `i = i + 1` hands over its right-hand side directly; `i++` and `++i` are
    /// desugared to `i + 1`, which is what they mean.
    fn genvar_step(
        &mut self,
        tree: &SyntaxTree,
        iteration: &sv::GenvarIteration,
        genvar: &str,
    ) -> UExpr {
        match iteration {
            sv::GenvarIteration::Assignment(assignment) => {
                let (_identifier, operator, expression) = &assignment.nodes;
                if self.keyword_of(tree, RefNode::AssignmentOperator(operator)) == "=" {
                    self.expr(tree).constant_expression(&expression.nodes.0)
                } else {
                    // `i += 1` would need the operator folded into the step.
                    self.expr(tree)
                        .unsupported_public(RefNode::GenvarIterationAssignment(assignment))
                }
            }
            sv::GenvarIteration::Prefix(prefix) => {
                let (operator, _identifier) = &prefix.nodes;
                self.inc_dec_step(
                    tree,
                    RefNode::IncOrDecOperator(operator),
                    genvar,
                    RefNode::GenvarIterationPrefix(prefix),
                )
            }
            sv::GenvarIteration::Suffix(suffix) => {
                let (_identifier, operator) = &suffix.nodes;
                self.inc_dec_step(
                    tree,
                    RefNode::IncOrDecOperator(operator),
                    genvar,
                    RefNode::GenvarIterationSuffix(suffix),
                )
            }
        }
    }

    fn inc_dec_step(
        &mut self,
        tree: &SyntaxTree,
        operator: RefNode<'_>,
        genvar: &str,
        whole: RefNode<'_>,
    ) -> UExpr {
        let text = self.keyword_of(tree, operator);
        let span = self.span(tree, whole.clone());
        let op = match text.as_str() {
            "++" => BinOp::Add,
            "--" => BinOp::Sub,
            _ => return self.expr(tree).unsupported_public(whole),
        };
        UExpr::new(
            UExprKind::Binary { op, lhs: UExpr::ident(genvar, span), rhs: UExpr::int(1, span) },
            span,
        )
    }

    pub(super) fn if_generate(
        &mut self,
        tree: &SyntaxTree,
        construct: &sv::IfGenerateConstruct,
    ) -> UItem {
        let (_keyword, paren, then_block, else_block) = &construct.nodes;
        let cond = self.expr(tree).constant_expression(&paren.nodes.1);
        let span = self.span(tree, RefNode::IfGenerateConstruct(construct));
        let then_items = self.generate_block(tree, then_block);
        let else_items = match else_block {
            Some((_keyword, block)) => self.generate_block(tree, block),
            None => Vec::new(),
        };
        UItem::GenerateIf { cond, then_items, else_items, span }
    }
}
