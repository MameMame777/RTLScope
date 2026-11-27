//! Finding state machines in the elaborated IR.
//!
//! A state machine has a recognisable shape once the parameters are folded and
//! the generate blocks are gone: a register whose value is tested by a `case`,
//! and whose next value is decided inside that `case`'s arms as constants. Both
//! of the usual writing styles produce it —
//!
//! ```systemverilog
//! always_ff @(posedge clk)          // one process
//!     case (state)
//!         IDLE: if (go) state <= RUN;
//!
//! always_ff @(posedge clk) state <= next;   // two processes
//! always_comb
//!     case (state)
//!         IDLE: if (go) next = RUN;
//! ```
//!
//! — and the difference between them is one indirection, so both are read here.
//!
//! What this does *not* do is decide whether something is "really" a state
//! machine. A counter written as a `case` is reported as one, because from the
//! logic it is one; the judgement belongs to whoever reads the report.

use std::collections::{BTreeSet, HashMap};

use rtlscope_ir::{
    BinOp, ConstBits, Design, Expr, ExprKind, Module, ModuleId, NetId, NetRef, ProcKind, Span,
    Stmt, StmtKind,
};
use serde::{Deserialize, Serialize};

/// Where a `case`'s `default:` arm leads from.
///
/// Not a state — a stand-in for every state the arms do not name, which may be
/// none of them.
pub const ANY_OTHER: &str = "(any other)";

/// One state machine, as the logic describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fsm {
    pub module: ModuleId,
    pub module_name: String,
    /// The register holding the state.
    pub state: NetId,
    pub state_name: String,
    /// The combinational net feeding the register, in the two-process style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_name: Option<String>,
    pub clock: String,
    /// The state the reset branch puts it in, when the process has a reset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_state: Option<String>,
    pub states: Vec<FsmState>,
    pub transitions: Vec<Transition>,
    /// States that no transition leads to, other than through reset.
    ///
    /// Either dead code or a state reached some way this analysis cannot see;
    /// worth naming either way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreachable: Vec<String>,
    /// States with no way out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terminal: Vec<String>,
    /// What each state does besides choose the next one: every assignment the
    /// logic makes while the register holds that state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    pub span: Span,
}

/// One assignment a state makes.
///
/// Read off the statements: an assignment inside a `case` arm on the state
/// register, or inside an `if (state == S)`, anywhere in the module — or an
/// assignment whose value *is* a test of the state, `ir_load = (state == FETCH)`,
/// which says the same thing as an arm assigning `1` and is how strobes are
/// usually written. The
/// transitions themselves — the assignments to the register, or to the net it
/// copies — are left out, since they are what the arrows already say. So is an
/// assignment made before the `case`, which every state makes alike: it is a
/// default, not something any one state does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub state: String,
    /// What is assigned, as written: `ir_load`, `mem[addr]`.
    pub target: String,
    pub value: String,
    /// The conditions inside the state on the way to it, outermost first.
    /// Empty means the state always makes it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guard: Vec<String>,
    /// Settled within the cycle, by logic with no clock, rather than taken at
    /// the clock edge by a register: drawn `=` rather than `<=`.
    pub blocking: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsmState {
    pub name: String,
    pub value: i64,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    pub from: String,
    pub to: String,
    /// The conditions between the `case` arm and the assignment, outermost
    /// first. Empty means the arm takes this transition unconditionally.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guard: Vec<String>,
    pub span: Span,
}

/// Every state machine in the design, in module order.
pub fn find(design: &Design) -> Vec<Fsm> {
    let mut out = Vec::new();
    for (module_id, module) in design.modules.iter_enumerated() {
        out.extend(find_in_module(module, module_id));
    }
    out
}

/// Every state machine in one module.
pub fn find_in_module(module: &Module, module_id: ModuleId) -> Vec<Fsm> {
    let flops = flops_of(module);
    let mut found: Vec<Fsm> = Vec::new();

    for process in &module.procs {
        let mut cases = Vec::new();
        collect_cases(&process.body, &mut cases);

        for case in cases {
            let Some(subject) = full_ref(case.subject) else { continue };
            let Some(flop) = flops.get(&subject) else { continue };

            // What the arms assign constants to. In the one-process style that
            // is the state register itself; in the two-process style it is the
            // combinational net a flop copies from.
            let mut targets = BTreeSet::new();
            for arm in &case.arms {
                constant_targets(arm, &mut targets);
            }

            let (target, next_name) = if targets.contains(&subject) {
                (subject, None)
            } else {
                let Some(next) = targets.iter().copied().find(|t| copies_from(module, subject, *t))
                else {
                    continue;
                };
                (next, Some(module.net(next).name.clone()))
            };

            // One `case` per state register: a second one testing the same
            // register is more of the same machine, not another machine.
            if found.iter().any(|f| f.state == subject) {
                continue;
            }

            let mut fsm = build(module, module_id, subject, target, next_name, flop, &case);
            fsm.actions = actions_of(module, &fsm, target);
            found.push(fsm);
        }
    }
    found
}

/// Every assignment each state makes, in state order and then source order.
fn actions_of(module: &Module, fsm: &Fsm, target: NetId) -> Vec<Action> {
    let width = module.net(fsm.state).width;
    let name_of = |value: i64| {
        fsm.states
            .iter()
            .find(|state| state.value == value)
            .map_or_else(|| format!("{width}'d{value}"), |state| state.name.clone())
    };
    let skip = [fsm.state, target];
    let every: Vec<String> = fsm.states.iter().map(|state| state.name.clone()).collect();
    let mut found = Vec::new();
    for process in &module.procs {
        let mut walk = ActionWalk {
            module,
            state: fsm.state,
            skip: &skip,
            name_of: &name_of,
            every: &every,
            settles: !matches!(process.kind, ProcKind::Ff { .. }),
        };
        walk.stmt(&process.body, None, &mut Vec::new(), &mut found);
    }

    let order =
        |name: &str| fsm.states.iter().position(|state| state.name == name).unwrap_or(usize::MAX);
    // Stable, so within a state the source order survives.
    found.sort_by_key(|action| order(&action.state));
    found.dedup_by(|a, b| {
        a.state == b.state && a.target == b.target && a.value == b.value && a.guard == b.guard
    });
    found
}

struct ActionWalk<'m, 'f> {
    module: &'m Module,
    state: NetId,
    skip: &'f [NetId],
    name_of: &'f dyn Fn(i64) -> String,
    /// Every state the machine has, for `state != S`.
    every: &'f [String],
    /// Whether the process has no clock, so what it assigns settles within
    /// the cycle — an `assign`, an `always_comb`.
    settles: bool,
}

impl ActionWalk<'_, '_> {
    /// `within` is the states this statement runs in, once the walk is inside
    /// one; `None` above every `case` on the register.
    fn stmt(
        &mut self,
        stmt: &Stmt,
        within: Option<&[String]>,
        guard: &mut Vec<String>,
        out: &mut Vec<Action>,
    ) {
        match &stmt.kind {
            StmtKind::Block { stmts } => {
                for stmt in stmts {
                    self.stmt(stmt, within, guard, out);
                }
            }
            StmtKind::Assign { lhs, rhs, .. } => {
                if lhs.net_id().is_some_and(|net| self.skip.contains(&net)) {
                    return;
                }
                // Outside any state, an assignment can still be one: its value
                // a test of the register, true in exactly the states it names.
                let decoded;
                let (states, value, guard) = match within {
                    Some(states) => (states, self.module.render(rhs), guard.clone()),
                    None => {
                        let Some((states, rest)) = self.decoded(rhs) else { return };
                        decoded = states;
                        (decoded.as_slice(), "1".to_string(), rest)
                    }
                };
                for state in states {
                    out.push(Action {
                        state: state.clone(),
                        target: self.module.render_ref(lhs),
                        value: value.clone(),
                        guard: guard.clone(),
                        blocking: self.settles,
                        span: stmt.span,
                    });
                }
            }
            StmtKind::If { cond, then_branch, else_branch } => {
                // `if (state == S)` puts the branch in S, the same as an arm.
                if let Some(value) = self.tests_state(cond) {
                    let named = [(self.name_of)(value)];
                    self.stmt(then_branch, Some(&named), &mut Vec::new(), out);
                    if let Some(else_branch) = else_branch {
                        self.stmt(else_branch, within, guard, out);
                    }
                    return;
                }
                guard.push(self.module.render(cond));
                self.stmt(then_branch, within, guard, out);
                guard.pop();
                // The `else` is walked without its condition rather than with a
                // negation this would have to invent, as the transitions are.
                if let Some(else_branch) = else_branch {
                    self.stmt(else_branch, within, guard, out);
                }
            }
            StmtKind::Case { subject, arms, default, .. } => {
                if full_ref(subject) == Some(self.state) {
                    for arm in arms {
                        let named: Vec<String> = arm
                            .labels
                            .iter()
                            .filter_map(constant_of)
                            .map(|value| (self.name_of)(value))
                            .collect();
                        self.stmt(&arm.body, Some(&named), &mut Vec::new(), out);
                    }
                    if let Some(default) = default {
                        let named = [ANY_OTHER.to_string()];
                        self.stmt(default, Some(&named), &mut Vec::new(), out);
                    }
                    return;
                }
                // Another `case` inside a state: each arm is a condition.
                let subject_text = self.module.render(subject);
                for arm in arms {
                    let labels: Vec<String> =
                        arm.labels.iter().map(|label| self.module.render(label)).collect();
                    guard.push(format!("{subject_text} == {}", labels.join(" / ")));
                    self.stmt(&arm.body, within, guard, out);
                    guard.pop();
                }
                if let Some(default) = default {
                    self.stmt(default, within, guard, out);
                }
            }
            StmtKind::Unsupported { .. } => {}
        }
    }

    /// The states a value is true in, and what else it needs there, when the
    /// value is a test of the register: `state == S`, `state != S`, an `||` of
    /// those, and any of them `&&`-ed with other conditions, which become the
    /// guard. `None` for anything else, including two tests of the state in
    /// one conjunction, which is rarer than it is worth reading.
    fn decoded(&self, expr: &Expr) -> Option<(Vec<String>, Vec<String>)> {
        fn terms<'e>(expr: &'e Expr, out: &mut Vec<&'e Expr>) {
            match &expr.kind {
                ExprKind::Binary { op: BinOp::LogAnd, lhs, rhs } => {
                    terms(lhs, out);
                    terms(rhs, out);
                }
                _ => out.push(expr),
            }
        }
        let mut all = Vec::new();
        terms(expr, &mut all);

        let mut states = None;
        let mut rest = Vec::new();
        for term in all {
            match self.states_tested(term) {
                Some(_) if states.is_some() => return None,
                Some(found) => states = Some(found),
                None => rest.push(self.module.render(term)),
            }
        }
        states.map(|states| (states, rest))
    }

    /// The states a condition holds in, when it tests only the register.
    fn states_tested(&self, expr: &Expr) -> Option<Vec<String>> {
        match &expr.kind {
            ExprKind::Binary { op: BinOp::LogOr, lhs, rhs } => {
                let mut states = self.states_tested(lhs)?;
                for state in self.states_tested(rhs)? {
                    if !states.contains(&state) {
                        states.push(state);
                    }
                }
                Some(states)
            }
            ExprKind::Binary { op: BinOp::Ne, lhs, rhs } => {
                let value = self.compares_state(lhs, rhs)?;
                let excluded = (self.name_of)(value);
                Some(self.every.iter().filter(|name| **name != excluded).cloned().collect())
            }
            _ => self.tests_state(expr).map(|value| vec![(self.name_of)(value)]),
        }
    }

    /// The constant the register is compared with, either way round.
    fn compares_state(&self, lhs: &Expr, rhs: &Expr) -> Option<i64> {
        match (full_ref(lhs), full_ref(rhs)) {
            (Some(net), _) if net == self.state => constant_of(rhs),
            (_, Some(net)) if net == self.state => constant_of(lhs),
            _ => None,
        }
    }

    /// The state an `if` condition names, when it is exactly `state == S`.
    fn tests_state(&self, cond: &Expr) -> Option<i64> {
        let ExprKind::Binary { op: BinOp::Eq, lhs, rhs } = &cond.kind else { return None };
        self.compares_state(lhs, rhs)
    }
}

/// What a flop process tells us about the register it writes.
struct Flop<'a> {
    clock: &'a NetRef,
    /// The whole process body, for finding the reset branch.
    body: &'a Stmt,
    has_reset: bool,
    span: Span,
}

fn flops_of(module: &Module) -> HashMap<NetId, Flop<'_>> {
    let mut out = HashMap::new();
    for process in &module.procs {
        let ProcKind::Ff { clk, rst, .. } = &process.kind else { continue };
        for written in &process.writes {
            if let Some(net) = written.net_id() {
                out.insert(
                    net,
                    Flop {
                        clock: clk,
                        body: &process.body,
                        has_reset: rst.is_some(),
                        span: process.span,
                    },
                );
            }
        }
    }
    out
}

/// A `case` statement, lifted out of the tree it was found in.
struct Case<'a> {
    subject: &'a Expr,
    arms: Vec<&'a Stmt>,
    /// Each arm's label values, alongside the arm body index.
    labels: Vec<Vec<i64>>,
    spans: Vec<Span>,
    /// `default:`, which stands for every state no arm names.
    default: Option<&'a Stmt>,
}

fn collect_cases<'a>(stmt: &'a Stmt, out: &mut Vec<Case<'a>>) {
    if let StmtKind::Case { subject, arms, default, .. } = &stmt.kind {
        let mut bodies = Vec::new();
        let mut labels = Vec::new();
        let mut spans = Vec::new();
        for arm in arms {
            let values: Vec<i64> = arm.labels.iter().filter_map(constant_of).collect();
            // An arm labelled with something that did not fold is an arm this
            // analysis cannot place, so the machine is left alone rather than
            // reported with a hole in it.
            if values.len() != arm.labels.len() {
                return;
            }
            bodies.push(&arm.body);
            labels.push(values);
            spans.push(arm.body.span);
        }
        out.push(Case { subject, arms: bodies, labels, spans, default: default.as_deref() });
    }
    stmt.for_each_child(&mut |child| collect_cases(child, out));
}

fn build(
    module: &Module,
    module_id: ModuleId,
    state: NetId,
    target: NetId,
    next_name: Option<String>,
    flop: &Flop<'_>,
    case: &Case<'_>,
) -> Fsm {
    let type_name = module.net(state).type_name.as_deref();
    let name_of = |value: i64| match module.enum_shown(type_name, value) {
        Some(name) => name.to_string(),
        None => match param_named(module, value) {
            Some(name) => name.to_string(),
            None => format!("{}'d{value}", module.net(state).width),
        },
    };

    let mut states: Vec<FsmState> = Vec::new();
    let mut transitions = Vec::new();
    let remember = |states: &mut Vec<FsmState>, value: i64, span: Span| {
        if !states.iter().any(|s| s.value == value) {
            states.push(FsmState { name: name_of(value), value, span });
        }
    };

    for (index, arm) in case.arms.iter().enumerate() {
        for value in &case.labels[index] {
            remember(&mut states, *value, case.spans[index]);
        }
        let mut reached = Vec::new();
        assignments_to(arm, target, &mut Vec::new(), &mut reached);
        for (to, guard, span) in reached {
            remember(&mut states, to, span);
            for from in &case.labels[index] {
                transitions.push(Transition {
                    from: name_of(*from),
                    to: name_of(to),
                    guard: guard.iter().map(|e| module.render(e)).collect(),
                    span,
                });
            }
        }
    }

    // `default:` stands for every state no arm names, which may be none of them
    // once the arms cover the encoding. Recording it under a name of its own
    // says what the RTL says without inventing states to hang it on.
    if let Some(default) = case.default {
        let mut reached = Vec::new();
        assignments_to(default, target, &mut Vec::new(), &mut reached);
        for (to, guard, span) in reached {
            remember(&mut states, to, span);
            transitions.push(Transition {
                from: ANY_OTHER.to_string(),
                to: name_of(to),
                guard: guard.iter().map(|e| module.render(e)).collect(),
                span,
            });
        }
    }

    let reset_state = flop.has_reset.then(|| reset_value(flop.body, state)).flatten().map(&name_of);

    // `default` reaches every unnamed state, so with one present nothing can be
    // called unreachable on the strength of the arms alone.
    let has_default = case.default.is_some();
    let reachable: BTreeSet<&str> = transitions.iter().map(|t| t.to.as_str()).collect();
    let leaves: BTreeSet<&str> = transitions.iter().map(|t| t.from.as_str()).collect();
    let unreachable = states
        .iter()
        .filter(|_| !has_default)
        .filter(|s| !reachable.contains(s.name.as_str()) && Some(&s.name) != reset_state.as_ref())
        .map(|s| s.name.clone())
        .collect();
    let terminal = states
        .iter()
        .filter(|s| !leaves.contains(s.name.as_str()))
        .map(|s| s.name.clone())
        .collect();

    Fsm {
        module: module_id,
        module_name: module.shown().into_owned(),
        state,
        state_name: module.net(state).shown().to_string(),
        next_name,
        clock: module.render_ref(flop.clock),
        reset_state,
        states,
        transitions,
        unreachable,
        terminal,
        actions: Vec::new(),
        span: flop.span,
    }
}

/// Every constant assigned to `target`, with the conditions on the way to it.
fn assignments_to<'a>(
    stmt: &'a Stmt,
    target: NetId,
    guard: &mut Vec<&'a Expr>,
    out: &mut Vec<(i64, Vec<&'a Expr>, Span)>,
) {
    match &stmt.kind {
        StmtKind::Assign { lhs, rhs, .. } => {
            if lhs.net_id() == Some(target)
                && let Some(value) = constant_of(rhs)
            {
                out.push((value, guard.clone(), stmt.span));
            }
        }
        StmtKind::Block { stmts } => {
            for stmt in stmts {
                assignments_to(stmt, target, guard, out);
            }
        }
        StmtKind::If { cond, then_branch, else_branch } => {
            guard.push(cond);
            assignments_to(then_branch, target, guard, out);
            guard.pop();
            // The `else` path is recorded without its condition rather than
            // with a negation this crate would have to invent an expression
            // for; the arm it belongs to is still right.
            if let Some(else_branch) = else_branch {
                assignments_to(else_branch, target, guard, out);
            }
        }
        StmtKind::Case { arms, default, .. } => {
            for arm in arms {
                assignments_to(&arm.body, target, guard, out);
            }
            if let Some(default) = default {
                assignments_to(default, target, guard, out);
            }
        }
        StmtKind::Unsupported { .. } => {}
    }
}

/// The nets an arm assigns constants to.
fn constant_targets(stmt: &Stmt, out: &mut BTreeSet<NetId>) {
    if let StmtKind::Assign { lhs, rhs, .. } = &stmt.kind
        && constant_of(rhs).is_some()
        && let Some(net) = lhs.net_id()
    {
        out.insert(net);
    }
    stmt.for_each_child(&mut |child| constant_targets(child, out));
}

/// Whether some flop in this module assigns `state` from exactly `next`.
fn copies_from(module: &Module, state: NetId, next: NetId) -> bool {
    module.procs.iter().any(|process| {
        matches!(process.kind, ProcKind::Ff { .. }) && copies(&process.body, state, next)
    })
}

fn copies(stmt: &Stmt, state: NetId, next: NetId) -> bool {
    if let StmtKind::Assign { lhs, rhs, .. } = &stmt.kind
        && lhs.net_id() == Some(state)
        && let ExprKind::Ref { net } = &rhs.kind
        && net.net_id() == Some(next)
    {
        return true;
    }
    let mut found = false;
    stmt.for_each_child(&mut |child| found |= copies(child, state, next));
    found
}

/// The constant a reset branch puts the register into.
///
/// The reset is the leading `if` of the process, which is how the front end
/// classified it in the first place, so the value is whatever that branch
/// assigns.
fn reset_value(body: &Stmt, state: NetId) -> Option<i64> {
    let mut stmt = body;
    // Step through any wrapper blocks to the first real statement.
    while let StmtKind::Block { stmts } = &stmt.kind {
        stmt = stmts.first()?;
    }
    let StmtKind::If { then_branch, .. } = &stmt.kind else { return None };
    let mut found = Vec::new();
    assignments_to(then_branch, state, &mut Vec::new(), &mut found);
    found.first().map(|(value, _, _)| *value)
}

fn constant_of(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::Lit { value } => signed(value),
        ExprKind::Ref { net: NetRef::Const { value } } => signed(value),
        _ => None,
    }
}

fn signed(value: &ConstBits) -> Option<i64> {
    value.to_u64().and_then(|v| i64::try_from(v).ok())
}

fn full_ref(expr: &Expr) -> Option<NetId> {
    match &expr.kind {
        ExprKind::Ref { net: NetRef::Full { net } } => Some(*net),
        _ => None,
    }
}

/// A localparam in this module with exactly this value.
///
/// The other way state names survive elaboration: `localparam ST_IDLE = 0;` is
/// as common as an enum, and folds to a number just as thoroughly.
fn param_named(module: &Module, value: i64) -> Option<&str> {
    let mut found = None;
    for param in module.params.iter().filter(|p| p.is_local && p.value == value) {
        if found.is_some() {
            return None;
        }
        found = Some(param.name.as_str());
    }
    found
}

/// What a recording says a machine actually did.
///
/// Counted from the register's own changes, so a transition from a state to
/// itself never shows: the register does not change when the machine stays.
/// Those are left uncounted rather than reported as never taken.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recorded {
    /// Each move between two different states, and how many times it was made.
    pub taken: Vec<(String, String, u32)>,
    /// Every state the register held at some point.
    pub entered: Vec<String>,
    /// Values the register held that no state is named for.
    pub unnamed: usize,
}

impl Recorded {
    /// How many times the recording made this move. `None` for a state to
    /// itself, which a recording of the register cannot see, and for the
    /// `default:` arm, which starts from no state in particular.
    pub fn count(&self, from: &str, to: &str) -> Option<u32> {
        if from == to || from == ANY_OTHER {
            return None;
        }
        Some(
            self.taken
                .iter()
                .find(|(f, t, _)| f == from && t == to)
                .map_or(0, |(_, _, count)| *count),
        )
    }

    pub fn was_entered(&self, state: &str) -> bool {
        self.entered.iter().any(|name| name == state)
    }
}

/// Reads a machine's register as a recording held it, value after value.
///
/// `None` is a value that is not a number — `x` before reset — which breaks the
/// chain: the move out of an unknown value is not a transition of the machine.
pub fn recorded(fsm: &Fsm, values: impl IntoIterator<Item = Option<u64>>) -> Recorded {
    let name_of = |value: u64| {
        let value = i64::try_from(value).ok()?;
        fsm.states.iter().find(|state| state.value == value).map(|state| state.name.clone())
    };
    let mut out = Recorded::default();
    let mut previous: Option<String> = None;
    for value in values {
        let state = match value {
            Some(value) => {
                let named = name_of(value);
                if named.is_none() {
                    out.unnamed += 1;
                }
                named
            }
            None => None,
        };
        if let Some(state) = &state {
            if !out.entered.contains(state) {
                out.entered.push(state.clone());
            }
            if let Some(from) = &previous
                && from != state
            {
                match out.taken.iter_mut().find(|(f, t, _)| f == from && t == state) {
                    Some((_, _, count)) => *count += 1,
                    None => out.taken.push((from.clone(), state.clone(), 1)),
                }
            }
        }
        previous = state;
    }
    out
}

/// Something about a machine worth a second look, found without running it
/// (the first three) or from a recording of it (the rest).
///
/// Data only: what to call each one is the reader's business — the screen and
/// the command line each say it their own way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Concern {
    /// Nothing leads to it but reset.
    Unreachable { state: String },
    /// Nothing leads out of it.
    Terminal { state: String },
    /// No path of transitions leads from it back to the reset state, so only
    /// a reset brings the machine back. A terminal state is reported as that
    /// instead.
    NoReturn { state: String, reset: String },
    /// The recording never made this move. A move from a state to itself is
    /// never reported: the register does not change, so a recording cannot see it.
    NeverTaken { from: String, to: String, guard: Vec<String>, span: Span },
    /// The recording never held this state.
    NeverEntered { state: String },
    /// The recording held values no state is named for this many times.
    Unnamed { count: usize },
}

/// What is worth a second look about a machine, and — given a recording — about what it did.
pub fn concerns(fsm: &Fsm, recorded: Option<&Recorded>) -> Vec<Concern> {
    let mut out: Vec<Concern> = Vec::new();
    out.extend(fsm.unreachable.iter().map(|s| Concern::Unreachable { state: s.clone() }));
    out.extend(fsm.terminal.iter().map(|s| Concern::Terminal { state: s.clone() }));
    if let Some(reset) = &fsm.reset_state {
        for state in no_return(fsm, reset) {
            if !fsm.terminal.contains(&state) {
                out.push(Concern::NoReturn { state, reset: reset.clone() });
            }
        }
    }
    let Some(recorded) = recorded else { return out };
    let names: Vec<&str> = fsm.states.iter().map(|s| s.name.as_str()).collect();
    for t in &fsm.transitions {
        if t.from == t.to {
            continue;
        }
        // The `default:` arm leads from every other state: made if any of them made it.
        let froms: Vec<&str> = if t.from == ANY_OTHER {
            names.iter().copied().filter(|n| *n != t.to).collect()
        } else {
            vec![t.from.as_str()]
        };
        if !froms.iter().any(|from| recorded.count(from, &t.to).is_some_and(|n| n > 0)) {
            out.push(Concern::NeverTaken {
                from: t.from.clone(),
                to: t.to.clone(),
                guard: t.guard.clone(),
                span: t.span,
            });
        }
    }
    for s in &fsm.states {
        if !recorded.was_entered(&s.name) {
            out.push(Concern::NeverEntered { state: s.name.clone() });
        }
    }
    if recorded.unnamed > 0 {
        out.push(Concern::Unnamed { count: recorded.unnamed });
    }
    out
}

/// States from which no path of transitions leads back to `reset`. The
/// `default:` arm counts as leading out of every state.
fn no_return(fsm: &Fsm, reset: &str) -> Vec<String> {
    use std::collections::{HashMap, HashSet, VecDeque};
    let names: Vec<&str> = fsm.states.iter().map(|s| s.name.as_str()).collect();
    let mut back: HashMap<&str, Vec<&str>> = HashMap::new();
    for t in &fsm.transitions {
        if t.from == ANY_OTHER {
            for n in &names {
                back.entry(t.to.as_str()).or_default().push(n);
            }
        } else {
            back.entry(t.to.as_str()).or_default().push(t.from.as_str());
        }
    }
    let mut seen: HashSet<&str> = HashSet::from([reset]);
    let mut queue = VecDeque::from([reset]);
    while let Some(n) = queue.pop_front() {
        for p in back.get(n).into_iter().flatten() {
            if seen.insert(p) {
                queue.push_back(p);
            }
        }
    }
    names.into_iter().filter(|n| !seen.contains(n)).map(str::to_string).collect()
}
