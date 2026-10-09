//! Which signals decide and which signals carry.
//!
//! A wire into a block does one of two jobs. It can carry a value that ends up
//! in what the block computes — the data path — or it can only decide what the
//! block does: the condition of an `if`, the subject of a `case`, the select of
//! a `?:`, an enable. A block diagram that draws both alike leaves a reader to
//! work out from the source which wires are the work and which are the
//! steering, and that is most of what reading a design is.
//!
//! This is read off the statements, never off the names. A net is said to
//! *decide* in a process only when every place the process reads it is a
//! decision; a net that is both tested and used as a value — `count` in
//! `if (count == MAX) … else count <= count + 1` — carries. An address is a
//! value too: `mem[addr]` reads `addr` to say where, which is part of the
//! datapath rather than a choice between two things.
//!
//! Through the hierarchy, a child's input port decides when everything inside
//! the child that reads it decides, and that is worked out once for the whole
//! design, children first, the way the clock ports are.

use std::collections::{HashMap, HashSet};

use rtlscope_ir::{
    Design, Expr, ExprKind, ModuleId, NetId, PortDir, PortId, ProcId, Stmt, StmtKind,
};

/// The nets a process reads, split by what it reads them for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reads {
    /// Read in a condition: an `if`, a `case` subject or label, a `?:` select.
    pub decide: HashSet<NetId>,
    /// Read as a value: the right-hand side of an assignment, an address.
    pub carry: HashSet<NetId>,
}

impl Reads {
    /// Read only to decide, never as a value.
    pub fn only_decides(&self, net: NetId) -> bool {
        self.decide.contains(&net) && !self.carry.contains(&net)
    }
}

/// What every process and every input port of a design reads its nets for.
#[derive(Debug, Clone, Default)]
pub struct Roles {
    procs: HashMap<(ModuleId, ProcId), Reads>,
    /// The input ports whose every use inside their module is a decision.
    deciding_ports: HashSet<(ModuleId, PortId)>,
}

impl Roles {
    pub fn of(design: &Design) -> Self {
        let mut roles = Roles::default();
        for (module_id, module) in design.modules.iter_enumerated() {
            for (position, process) in module.procs.iter().enumerate() {
                roles.procs.insert((module_id, ProcId(position as u32)), reads_of(&process.body));
            }
        }
        let mut done = HashSet::new();
        for (module_id, _) in design.modules.iter_enumerated() {
            roles.ports_of(design, module_id, &mut done);
        }
        roles
    }

    /// Whether this process reads the net only to decide.
    pub fn proc_decides(&self, module: ModuleId, process: ProcId, net: NetId) -> bool {
        self.procs.get(&(module, process)).is_some_and(|reads| reads.only_decides(net))
    }

    /// Whether everything inside this module that reads the port only decides.
    pub fn port_decides(&self, module: ModuleId, port: PortId) -> bool {
        self.deciding_ports.contains(&(module, port))
    }

    /// What one process reads, for a caller that wants both sets.
    pub fn reads(&self, module: ModuleId, process: ProcId) -> Option<&Reads> {
        self.procs.get(&(module, process))
    }

    /// Depth-first and remembered: a module's ports depend on its children's,
    /// and the instance tree is acyclic, which elaboration guarantees.
    fn ports_of(&mut self, design: &Design, module_id: ModuleId, done: &mut HashSet<ModuleId>) {
        if !done.insert(module_id) {
            return;
        }
        let module = design.module(module_id);
        for inst in &module.insts {
            self.ports_of(design, inst.of, done);
        }

        for (position, port) in module.ports.iter().enumerate() {
            if port.dir != PortDir::Input {
                continue;
            }
            let (mut decides, mut carries) = (false, false);
            for (index, _) in module.procs.iter().enumerate() {
                let reads = &self.procs[&(module_id, ProcId(index as u32))];
                decides |= reads.decide.contains(&port.net);
                carries |= reads.carry.contains(&port.net);
            }
            for inst in &module.insts {
                let child = design.module(inst.of);
                for conn in inst.conns.iter().filter(|conn| conn.net.net_id() == Some(port.net)) {
                    if child.ports.get(conn.port.0 as usize).map(|p| p.dir) != Some(PortDir::Input)
                    {
                        continue;
                    }
                    match self.deciding_ports.contains(&(inst.of, conn.port)) {
                        true => decides = true,
                        false => carries = true,
                    }
                }
            }
            if decides && !carries {
                self.deciding_ports.insert((module_id, PortId(position as u32)));
            }
        }
    }
}

/// What one process body reads each net for.
pub fn reads_of(body: &Stmt) -> Reads {
    let mut reads = Reads::default();
    walk(body, &mut reads);
    reads
}

fn walk(stmt: &Stmt, reads: &mut Reads) {
    match &stmt.kind {
        StmtKind::Block { stmts } => stmts.iter().for_each(|stmt| walk(stmt, reads)),
        StmtKind::Assign { lhs_index, rhs, .. } => {
            value(rhs, reads);
            if let Some(index) = lhs_index {
                value(index, reads);
            }
        }
        StmtKind::If { cond, then_branch, else_branch } => {
            decision(cond, reads);
            walk(then_branch, reads);
            if let Some(else_branch) = else_branch {
                walk(else_branch, reads);
            }
        }
        StmtKind::Case { subject, arms, default, .. } => {
            decision(subject, reads);
            for arm in arms {
                arm.labels.iter().for_each(|label| decision(label, reads));
                walk(&arm.body, reads);
            }
            if let Some(default) = default {
                walk(default, reads);
            }
        }
        StmtKind::Unsupported { .. } => {}
    }
}

/// Everything in a condition decides, a nested `?:` included.
fn decision(expr: &Expr, reads: &mut Reads) {
    expr.for_each_ref(&mut |net| {
        if let Some(net) = net.net_id() {
            reads.decide.insert(net);
        }
    });
}

/// A value carries, except for the select of a `?:` inside it, which decides.
fn value(expr: &Expr, reads: &mut Reads) {
    match &expr.kind {
        ExprKind::Ref { net } => {
            if let Some(net) = net.net_id() {
                reads.carry.insert(net);
            }
        }
        ExprKind::Lit { .. } | ExprKind::Unsupported { .. } => {}
        ExprKind::Unary { operand, .. } => value(operand, reads),
        ExprKind::Binary { lhs, rhs, .. } => {
            value(lhs, reads);
            value(rhs, reads);
        }
        ExprKind::Ternary { cond, then_value, else_value } => {
            decision(cond, reads);
            value(then_value, reads);
            value(else_value, reads);
        }
        ExprKind::Concat { parts } => parts.iter().for_each(|part| value(part, reads)),
        ExprKind::Repl { value: inner, .. } => value(inner, reads),
        ExprKind::DynIndex { net, index } => {
            reads.carry.insert(*net);
            value(index, reads);
        }
    }
}
