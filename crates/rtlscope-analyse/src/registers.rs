//! What each register holds, and when it changes.
//!
//! A register is the state of a design: what it remembers from one clock to
//! the next. Reading a module means knowing, for each one, what clock moves
//! it, what reset puts in it, and under which conditions it takes which new
//! value — and that is scattered through `always_ff` blocks written in
//! whatever order the author thought in. This gathers it per register.
//!
//! Read off the statements alone. The conditions are the ones on the way to
//! each assignment, outermost first; the `else` of an `if` is written as the
//! negation of its condition, and a `case` arm as the subject equal to its
//! labels, so every update carries the whole of what has to hold for it.

use rtlscope_ir::{Expr, ExprKind, Module, NetId, NetRef, ProcKind, Span, Stmt, StmtKind};
use serde::{Deserialize, Serialize};

/// One register of a module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Register {
    pub name: String,
    pub width: u32,
    /// The clock that moves it, as written — `clk`, or `negedge clk`'s net.
    pub clock: String,
    /// What the reset branch puts in it, when the process has one and the
    /// branch assigns it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<String>,
    /// Every assignment outside the reset branch, in source order.
    pub updates: Vec<Update>,
    /// The process it is written in.
    pub span: Span,
}

impl Register {
    /// Whether some clock leaves it as it was: true whenever every update has
    /// a condition, since a register keeps its value when none of them hold.
    pub fn can_hold(&self) -> bool {
        self.updates.iter().all(|update| !update.guard.is_empty())
    }
}

/// One way a register takes a new value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    /// What is written, when it is not the whole register: `mem[addr]`, `q[3]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    pub value: String,
    /// What has to hold, outermost first. Empty means every clock.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guard: Vec<String>,
    pub span: Span,
}

/// Every register a module's clocked processes write, in source order.
pub fn of_module(module: &Module) -> Vec<Register> {
    let mut registers: Vec<(NetId, Register)> = Vec::new();
    for process in &module.procs {
        let ProcKind::Ff { clk, rst, .. } = &process.kind else { continue };
        let clock = module.render_ref(clk);

        // The reset is the leading `if` of the process — which is how the
        // front end classified the process as having one in the first place.
        let (reset_branch, body) = match rst {
            Some(_) => split_reset(&process.body),
            None => (None, Some(&process.body)),
        };

        let entry = |net: NetId, registers: &mut Vec<(NetId, Register)>| -> usize {
            if let Some(at) = registers.iter().position(|(id, _)| *id == net) {
                return at;
            }
            let shown = module.net(net);
            registers.push((
                net,
                Register {
                    name: shown.shown().to_string(),
                    width: shown.width,
                    clock: clock.clone(),
                    reset: None,
                    updates: Vec::new(),
                    span: process.span,
                },
            ));
            registers.len() - 1
        };

        let mut found = Vec::new();
        if let Some(body) = body {
            walk(module, body, &mut Vec::new(), &mut found);
        }
        for (net, update) in found {
            let at = entry(net, &mut registers);
            registers[at].1.updates.push(update);
        }

        if let Some(branch) = reset_branch {
            let mut reset = Vec::new();
            walk(module, branch, &mut Vec::new(), &mut reset);
            for (net, update) in reset {
                let at = entry(net, &mut registers);
                // The last one wins, as it does in simulation.
                registers[at].1.reset = Some(match update.part {
                    Some(part) => format!("{part} = {}", update.value),
                    None => update.value,
                });
            }
        }
    }
    registers.into_iter().map(|(_, register)| register).collect()
}

/// The reset branch and the rest, for a process whose body leads with one.
fn split_reset(body: &Stmt) -> (Option<&Stmt>, Option<&Stmt>) {
    let mut stmt = body;
    while let StmtKind::Block { stmts } = &stmt.kind {
        // Only a block holding the `if` and nothing else is a wrapper; with
        // statements beside it there is no single reset branch to split off.
        match stmts.as_slice() {
            [only] => stmt = only,
            _ => return (None, Some(body)),
        }
    }
    match &stmt.kind {
        StmtKind::If { then_branch, else_branch, .. } => {
            (Some(then_branch.as_ref()), else_branch.as_deref())
        }
        _ => (None, Some(body)),
    }
}

fn walk(module: &Module, stmt: &Stmt, guard: &mut Vec<String>, out: &mut Vec<(NetId, Update)>) {
    match &stmt.kind {
        StmtKind::Block { stmts } => {
            for stmt in stmts {
                walk(module, stmt, guard, out);
            }
        }
        StmtKind::Assign { lhs, lhs_index, rhs, .. } => {
            let Some(net) = lhs.net_id() else { return };
            let whole = module.net(net).shown().to_string();
            let written = match lhs_index {
                Some(index) => format!("{whole}[{}]", module.render(index)),
                None => module.render_ref(lhs),
            };
            out.push((
                net,
                Update {
                    part: (written != whole).then_some(written),
                    value: value_text(module, net, rhs),
                    guard: guard.clone(),
                    span: stmt.span,
                },
            ));
        }
        StmtKind::If { cond, then_branch, else_branch } => {
            let text = module.render(cond);
            guard.push(text.clone());
            walk(module, then_branch, guard, out);
            guard.pop();
            if let Some(else_branch) = else_branch {
                guard.push(format!("!{}", parenthesised(&text)));
                walk(module, else_branch, guard, out);
                guard.pop();
            }
        }
        StmtKind::Case { subject, arms, default, .. } => {
            let subject = module.render(subject);
            for arm in arms {
                let labels: Vec<String> =
                    arm.labels.iter().map(|label| module.render(label)).collect();
                guard.push(format!("{subject} == {}", labels.join(" / ")));
                walk(module, &arm.body, guard, out);
                guard.pop();
            }
            if let Some(default) = default {
                guard.push(format!("{subject} is none of the above"));
                walk(module, default, guard, out);
                guard.pop();
            }
        }
        StmtKind::Unsupported { .. } => {}
    }
}

/// A value as the register would be read: a constant by its enum name when
/// the register has an enum type, and otherwise at the register's own width —
/// `2'd0` rather than the `32'd0` a folded `localparam` leaves behind.
///
/// Not by `localparam` name. Several parameters often share a value, and an
/// unrelated `IDLE = 0` would end up naming every register reset to zero.
fn value_text(module: &Module, net: NetId, rhs: &Expr) -> String {
    let constant = match &rhs.kind {
        ExprKind::Lit { value } => value.to_u64(),
        ExprKind::Ref { net: NetRef::Const { value } } => value.to_u64(),
        _ => None,
    };
    let Some(value) = constant else { return module.render(rhs) };
    let register = module.net(net);
    // Only with a type: asked without one, the lookup takes any enum in the
    // module that has a member of this value, and `count` would be reset to
    // `S_IDLE` because some machine nearby starts at zero.
    if let Some(type_name) = register.type_name.as_deref()
        && let Ok(signed) = i64::try_from(value)
        && let Some(name) = module.enum_shown(Some(type_name), signed)
    {
        return name.to_string();
    }
    let fits = register.width >= 64 || value < (1u64 << register.width);
    match fits {
        true => format!("{}'d{value}", register.width),
        false => module.render(rhs),
    }
}

/// `a` stays `a`, and `a && b` becomes `(a && b)`, so a `!` in front of it
/// negates the whole thing.
fn parenthesised(text: &str) -> String {
    let simple = text.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '.');
    // Wrapped only when the first `(` closes at the very end: `(a) && (b)`
    // starts and ends with brackets and is not wrapped.
    let wrapped = text.starts_with('(') && {
        let mut depth = 0i32;
        let mut closes_at = None;
        for (at, ch) in text.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 && closes_at.is_none() {
                        closes_at = Some(at);
                    }
                }
                _ => {}
            }
        }
        closes_at == Some(text.len() - 1)
    };
    match simple || wrapped {
        true => text.to_string(),
        false => format!("({text})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_negation_covers_the_whole_condition() {
        assert_eq!(parenthesised("en"), "en");
        assert_eq!(parenthesised("(a && b)"), "(a && b)");
        assert_eq!(parenthesised("(a) && (b)"), "((a) && (b))");
        assert_eq!(parenthesised("a == 1"), "(a == 1)");
    }
}
