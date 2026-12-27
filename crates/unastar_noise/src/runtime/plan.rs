//! Lazy branch scheduling, static folding, and bound-guarded plan compilation.

use super::compile::{Graph, Id, Op};
use super::interval::Interval;

const MAX_PROGRAM_INSTRS: usize = 16_384;
const MIN_GUARD_COST: u32 = 8;

/// Structured instruction in a lazily scheduled density program.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Instr {
    /// Evaluate `ops[id]` into `regs[id]`.
    Op(Id),
    /// Evaluate `ops[id]` once per invocation, skipping if already computed in this epoch.
    MemoOp(Id),
    /// Copy `regs[src]` into `regs[id]` for a statically folded `Range`/`Min`/`Max`.
    Copy { id: Id, src: Id },
    /// Lazily evaluate `Range(input, lo, hi, yes, no)`.
    ///
    /// Immediately followed by `yes_len` instructions for the in-range branch,
    /// then `no_len` instructions for the out-of-range branch.
    Range {
        id: Id,
        input: Id,
        lo: f64,
        hi: f64,
        yes: Id,
        no: Id,
        yes_len: usize,
        no_len: usize,
        memo: bool,
    },
    /// Lazily evaluate `Min(a, b)` or `Max(a, b)` using a proven bound on the deferred operand.
    ///
    /// `first` is already computed; if every SIMD lane strictly beats `bound`, the
    /// following `body_len` instructions are skipped and `regs[id] = regs[first]`.
    BoundGuard {
        id: Id,
        a: Id,
        b: Id,
        first: Id,
        bound: f64,
        is_max: bool,
        body_len: usize,
        memo: bool,
    },
}

/// Flat bytecode stream with lazy branches and optional per-invocation memoization.
#[derive(Default, Clone)]
pub(super) struct Program {
    pub instrs: Vec<Instr>,
    pub uses_memo: bool,
}

/// Instructions for one set of roots. Column work runs once per X/Z pair.
#[derive(Default)]
pub(super) struct Plan {
    pub column: Program,
    pub batch: Program,
    pub sources: Vec<Id>,
    /// Ordered non-source live ops for per-cell interval propagation.
    pub material_ops: Vec<Id>,
    /// Statically folded `Range`/`Min`/`Max` replacements (`id -> winning operand`).
    pub folded: Vec<Option<Id>>,
    /// Per-op Y-variance flag.
    pub varies: Vec<bool>,
    #[cfg(test)]
    pub naive_column: Vec<Id>,
    #[cfg(test)]
    pub naive_batch: Vec<Id>,
    #[cfg(test)]
    pub naive_sources: Vec<Id>,
}

#[derive(Clone, Copy)]
struct GuardSpec {
    first: Id,
    second: Id,
    bound: f64,
    is_max: bool,
}

impl Graph {
    /// Mark only reachable slots, stopping at cached interpolation inputs for block fills.
    pub fn plan(&self, roots: &[Id], material: bool) -> Plan {
        let len = self.ops.len();
        let global_bounds = self.all_intervals(None);
        let folded = self.compute_static_folds(&global_bounds);

        // Naive reachability and schedule kept for bit-exact parity tests.
        #[cfg(test)]
        let (naive_column, naive_batch, naive_sources) = self.plan_naive(roots, material);

        let mut live = vec![false; len];
        let mut plan = Plan {
            folded: folded.clone(),
            ..Plan::default()
        };
        for &root in roots {
            live[root] = true;
        }
        for (id, &op) in self.ops.iter().enumerate().rev() {
            if !live[id] {
                continue;
            }
            if material && matches!(op, Op::Interpolate(_)) {
                plan.sources.push(id);
                live[id] = false;
            } else if let Some(src) = folded[id] {
                live[src] = true;
            } else {
                self.visit_inputs(op, |child| live[child] = true);
            }
        }
        plan.sources.reverse();

        let mut varies = vec![false; len];
        for &id in &plan.sources {
            varies[id] = true;
        }
        let mut in_column = vec![false; len];
        let mut in_batch = vec![false; len];
        for (id, &op) in self.ops.iter().enumerate() {
            if !live[id] {
                continue;
            }
            let variable = if let Some(src) = folded[id] {
                varies[src]
            } else {
                let mut v = match op {
                    Op::Noise(_, _, ys) | Op::Shifted(_, _, ys, _) => ys != 0.0,
                    Op::Gradient(..) | Op::Blended(_) | Op::Shift(_) | Op::Weird(..) => true,
                    _ => false,
                };
                self.visit_inputs(op, |child| v |= varies[child]);
                v
            };
            varies[id] = variable;
            if variable {
                in_batch[id] = true;
            } else {
                in_column[id] = true;
            }
            if material {
                plan.material_ops.push(id);
            }
        }

        // Column roots: non-varying public roots plus every column register read by a batch op.
        let mut is_col_root = vec![false; len];
        for &root in roots {
            if in_column[root] {
                is_col_root[root] = true;
            }
        }
        for (id, &op) in self.ops.iter().enumerate() {
            if !in_batch[id] {
                continue;
            }
            if let Some(src) = folded[id] {
                if in_column[src] {
                    is_col_root[src] = true;
                }
            } else {
                self.visit_inputs(op, |child| {
                    if in_column[child] {
                        is_col_root[child] = true;
                    }
                });
            }
        }
        let col_roots: Vec<Id> = (0..len).filter(|&id| is_col_root[id]).collect();
        let batch_roots: Vec<Id> = roots.iter().copied().filter(|&id| in_batch[id]).collect();

        let empty_avail = vec![false; len];
        plan.column = self.compile_program(
            &col_roots,
            &in_column,
            &empty_avail,
            &folded,
            &global_bounds,
        );

        // Before `batch` runs, all `column` registers and `sources` are populated.
        let mut batch_avail = vec![false; len];
        for id in 0..len {
            if in_column[id] {
                batch_avail[id] = true;
            }
        }
        for &src in &plan.sources {
            batch_avail[src] = true;
        }
        plan.batch = self.compile_program(
            &batch_roots,
            &in_batch,
            &batch_avail,
            &folded,
            &global_bounds,
        );
        plan.varies = varies;

        #[cfg(test)]
        {
            plan.naive_column = naive_column;
            plan.naive_batch = naive_batch;
            plan.naive_sources = naive_sources;
        }
        plan
    }

    #[cfg(test)]
    pub(super) fn plan_naive(&self, roots: &[Id], material: bool) -> (Vec<Id>, Vec<Id>, Vec<Id>) {
        let len = self.ops.len();
        let mut live = vec![false; len];
        let mut sources = Vec::new();
        for &root in roots {
            live[root] = true;
        }
        for (id, &op) in self.ops.iter().enumerate().rev() {
            if !live[id] {
                continue;
            }
            if material && matches!(op, Op::Interpolate(_)) {
                sources.push(id);
                live[id] = false;
            } else {
                self.visit_inputs(op, |child| live[child] = true);
            }
        }
        let mut varies = vec![false; len];
        for &id in &sources {
            varies[id] = true;
        }
        let mut column = Vec::new();
        let mut batch = Vec::new();
        for (id, &op) in self.ops.iter().enumerate() {
            if !live[id] {
                continue;
            }
            let mut variable = match op {
                Op::Noise(_, _, ys) | Op::Shifted(_, _, ys, _) => ys != 0.0,
                Op::Gradient(..) | Op::Blended(_) | Op::Shift(_) | Op::Weird(..) => true,
                _ => false,
            };
            self.visit_inputs(op, |child| variable |= varies[child]);
            varies[id] = variable;
            if variable {
                batch.push(id);
            } else {
                column.push(id);
            }
        }
        sources.reverse();
        (column, batch, sources)
    }

    /// Identify ops statically equivalent to one of their operands for every valid input.
    fn compute_static_folds(&self, bounds: &[Interval]) -> Vec<Option<Id>> {
        let mut folded = vec![None; self.ops.len()];
        let resolve = |mut id: Id, folded: &[Option<Id>]| {
            while let Some(src) = folded[id] {
                id = src;
            }
            id
        };
        for (id, &op) in self.ops.iter().enumerate() {
            folded[id] = match op {
                Op::Range(input, lo, hi, yes, no) => {
                    if lo.is_nan() || hi.is_nan() {
                        Some(resolve(no, &folded))
                    } else {
                        let iv = bounds[input];
                        if !iv.may_be_nan && iv.lo >= lo && iv.hi < hi {
                            Some(resolve(yes, &folded))
                        } else if !iv.may_be_nan && (iv.hi < lo || iv.lo >= hi) {
                            Some(resolve(no, &folded))
                        } else {
                            None
                        }
                    }
                }
                Op::Min(a, b) => {
                    if bounds[a].strictly_dominates_min(bounds[b]) {
                        Some(resolve(a, &folded))
                    } else if bounds[b].strictly_dominates_min(bounds[a]) {
                        Some(resolve(b, &folded))
                    } else {
                        None
                    }
                }
                Op::Max(a, b) => {
                    if bounds[a].strictly_dominates_max(bounds[b]) {
                        Some(resolve(a, &folded))
                    } else if bounds[b].strictly_dominates_max(bounds[a]) {
                        Some(resolve(b, &folded))
                    } else {
                        None
                    }
                }
                _ => None,
            };
        }
        folded
    }

    /// Compile a scope (`column` or `batch`) into a flat, lazily branched bytecode program.
    fn compile_program(
        &self,
        roots: &[Id],
        in_scope: &[bool],
        available: &[bool],
        folded: &[Option<Id>],
        bounds: &[Interval],
    ) -> Program {
        let mut instrs = Vec::new();
        let mut budget = MAX_PROGRAM_INSTRS;
        self.emit_block(
            roots,
            in_scope,
            available,
            folded,
            bounds,
            &mut budget,
            &mut instrs,
        );
        let mut counts = vec![0u32; self.ops.len()];
        for instr in &instrs {
            let id = match *instr {
                Instr::Op(id)
                | Instr::MemoOp(id)
                | Instr::Range { id, .. }
                | Instr::BoundGuard { id, .. } => id,
                Instr::Copy { .. } => continue,
            };
            counts[id] = counts[id].saturating_add(1);
        }
        let mut uses_memo = false;
        for instr in &mut instrs {
            match instr {
                Instr::Op(id) if counts[*id] >= 2 => {
                    *instr = Instr::MemoOp(*id);
                    uses_memo = true;
                }
                Instr::Range { id, memo, .. } if counts[*id] >= 2 => {
                    *memo = true;
                    uses_memo = true;
                }
                Instr::BoundGuard { id, memo, .. } if counts[*id] >= 2 => {
                    *memo = true;
                    uses_memo = true;
                }
                _ => {}
            }
        }
        Program { instrs, uses_memo }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_block(
        &self,
        targets: &[Id],
        in_scope: &[bool],
        available: &[bool],
        folded: &[Option<Id>],
        bounds: &[Interval],
        budget: &mut usize,
        out: &mut Vec<Instr>,
    ) {
        let len = self.ops.len();
        let lazy_allowed = *budget > 0;
        let mut req = vec![false; len];
        let mut guards: Vec<Option<GuardSpec>> = vec![None; len];
        let mut stack: Vec<Id> = Vec::new();
        for &t in targets {
            if in_scope[t] && !available[t] && !req[t] {
                req[t] = true;
                stack.push(t);
            }
        }
        while let Some(id) = stack.pop() {
            if let Some(src) = folded[id] {
                if in_scope[src] && !available[src] && !req[src] {
                    req[src] = true;
                    stack.push(src);
                }
                continue;
            }
            let op = self.ops[id];
            match op {
                Op::Range(input, ..) if lazy_allowed => {
                    if in_scope[input] && !available[input] && !req[input] {
                        req[input] = true;
                        stack.push(input);
                    }
                }
                Op::Min(a, b) if lazy_allowed => {
                    if let Some(spec) =
                        self.choose_guard(a, b, false, in_scope, available, folded, bounds)
                    {
                        guards[id] = Some(spec);
                        if in_scope[spec.first] && !available[spec.first] && !req[spec.first] {
                            req[spec.first] = true;
                            stack.push(spec.first);
                        }
                    } else {
                        for child in [a, b] {
                            if in_scope[child] && !available[child] && !req[child] {
                                req[child] = true;
                                stack.push(child);
                            }
                        }
                    }
                }
                Op::Max(a, b) if lazy_allowed => {
                    if let Some(spec) =
                        self.choose_guard(a, b, true, in_scope, available, folded, bounds)
                    {
                        guards[id] = Some(spec);
                        if in_scope[spec.first] && !available[spec.first] && !req[spec.first] {
                            req[spec.first] = true;
                            stack.push(spec.first);
                        }
                    } else {
                        for child in [a, b] {
                            if in_scope[child] && !available[child] && !req[child] {
                                req[child] = true;
                                stack.push(child);
                            }
                        }
                    }
                }
                _ => {
                    self.visit_inputs(op, |child| {
                        if in_scope[child] && !available[child] && !req[child] {
                            req[child] = true;
                            stack.push(child);
                        }
                    });
                }
            }
        }

        let mut avail = available.to_vec();
        for id in 0..len {
            if !req[id] || avail[id] {
                continue;
            }
            if let Some(src) = folded[id] {
                *budget = budget.saturating_sub(1);
                out.push(Instr::Copy { id, src });
                avail[id] = true;
                continue;
            }
            match self.ops[id] {
                Op::Range(input, lo, hi, yes, no) if lazy_allowed => {
                    *budget = budget.saturating_sub(1);
                    let mut yes_instrs = Vec::new();
                    self.emit_block(
                        &[yes],
                        in_scope,
                        &avail,
                        folded,
                        bounds,
                        budget,
                        &mut yes_instrs,
                    );
                    let mut no_instrs = Vec::new();
                    self.emit_block(
                        &[no],
                        in_scope,
                        &avail,
                        folded,
                        bounds,
                        budget,
                        &mut no_instrs,
                    );
                    out.push(Instr::Range {
                        id,
                        input,
                        lo,
                        hi,
                        yes,
                        no,
                        yes_len: yes_instrs.len(),
                        no_len: no_instrs.len(),
                        memo: false,
                    });
                    out.extend(yes_instrs);
                    out.extend(no_instrs);
                }
                Op::Min(a, b) | Op::Max(a, b) if guards[id].is_some() => {
                    let spec = guards[id].unwrap();
                    *budget = budget.saturating_sub(1);
                    if avail[spec.second] {
                        out.push(Instr::Op(id));
                    } else {
                        let mut body_instrs = Vec::new();
                        self.emit_block(
                            &[spec.second],
                            in_scope,
                            &avail,
                            folded,
                            bounds,
                            budget,
                            &mut body_instrs,
                        );
                        if body_instrs.is_empty() {
                            out.push(Instr::Op(id));
                        } else {
                            out.push(Instr::BoundGuard {
                                id,
                                a,
                                b,
                                first: spec.first,
                                bound: spec.bound,
                                is_max: spec.is_max,
                                body_len: body_instrs.len(),
                                memo: false,
                            });
                            out.extend(body_instrs);
                        }
                    }
                }
                _ => {
                    *budget = budget.saturating_sub(1);
                    out.push(Instr::Op(id));
                }
            }
            avail[id] = true;
        }
    }

    /// Pick a deferred operand for `Min`/`Max` when it has a sound finite bound and real cost.
    #[allow(clippy::too_many_arguments)]
    fn choose_guard(
        &self,
        a: Id,
        b: Id,
        is_max: bool,
        in_scope: &[bool],
        available: &[bool],
        folded: &[Option<Id>],
        bounds: &[Interval],
    ) -> Option<GuardSpec> {
        if a == b {
            return None;
        }
        let eval_candidate = |first: Id, second: Id| -> Option<(u32, GuardSpec)> {
            if !in_scope[second] || available[second] {
                return None;
            }
            let iv = bounds[second];
            if iv.may_be_nan {
                return None;
            }
            let bound = if is_max { iv.hi } else { iv.lo };
            if !bound.is_finite() {
                return None;
            }
            let cost = self.exclusive_cost(second, first, in_scope, available, folded);
            if cost < MIN_GUARD_COST {
                return None;
            }
            Some((
                cost,
                GuardSpec {
                    first,
                    second,
                    bound,
                    is_max,
                },
            ))
        };
        match (eval_candidate(a, b), eval_candidate(b, a)) {
            (Some((ca, sa)), Some((cb, sb))) => Some(if ca >= cb { sa } else { sb }),
            (Some((_, sa)), None) => Some(sa),
            (None, Some((_, sb))) => Some(sb),
            (None, None) => None,
        }
    }

    /// Estimate the cost of ops needed by `target` that are not already needed by `other`.
    fn exclusive_cost(
        &self,
        target: Id,
        other: Id,
        in_scope: &[bool],
        available: &[bool],
        folded: &[Option<Id>],
    ) -> u32 {
        let len = self.ops.len();
        let mut from_other = vec![false; len];
        let mut stack = Vec::new();
        if in_scope[other] && !available[other] {
            from_other[other] = true;
            stack.push(other);
        }
        while let Some(u) = stack.pop() {
            if let Some(src) = folded[u] {
                if in_scope[src] && !available[src] && !from_other[src] {
                    from_other[src] = true;
                    stack.push(src);
                }
            } else {
                self.visit_inputs(self.ops[u], |c| {
                    if in_scope[c] && !available[c] && !from_other[c] {
                        from_other[c] = true;
                        stack.push(c);
                    }
                });
            }
        }
        let mut seen = vec![false; len];
        let mut cost = 0u32;
        if in_scope[target] && !available[target] && !from_other[target] {
            seen[target] = true;
            stack.push(target);
        }
        while let Some(u) = stack.pop() {
            cost = cost.saturating_add(op_cost(self.ops[u]));
            if let Some(src) = folded[u] {
                if in_scope[src] && !available[src] && !from_other[src] && !seen[src] {
                    seen[src] = true;
                    stack.push(src);
                }
            } else {
                self.visit_inputs(self.ops[u], |c| {
                    if in_scope[c] && !available[c] && !from_other[c] && !seen[c] {
                        seen[c] = true;
                        stack.push(c);
                    }
                });
            }
        }
        cost
    }

    /// Visit register operands, excluding indices into the noise and spline pools.
    pub(super) fn visit_inputs(&self, op: Op, mut visit: impl FnMut(Id)) {
        use Op::*;
        match op {
            Add(a, b) | Mul(a, b) | Min(a, b) | Max(a, b) => {
                visit(a);
                visit(b);
            }
            Clamp(a, ..)
            | Abs(a)
            | Square(a)
            | Cube(a)
            | Squeeze(a)
            | Negative(a, _)
            | Invert(a)
            | Weird(a, ..)
            | Interpolate(a) => visit(a),
            Range(a, _, _, b, c) => {
                visit(a);
                visit(b);
                visit(c);
            }
            Shifted(_, _, _, args) => args.into_iter().for_each(visit),
            Spline(a, idx) => {
                visit(a);
                for p in &self.splines[idx] {
                    visit(p.value);
                }
            }
            Const(_) | Noise(..) | ShiftA(_) | ShiftB(_) | Shift(_) | Blended(_) | Gradient(..) => {
            }
        }
    }
}

fn op_cost(op: Op) -> u32 {
    match op {
        Op::Blended(_) => 20,
        Op::Noise(..) | Op::Shifted(..) | Op::Weird(..) => 10,
        Op::ShiftA(_) | Op::ShiftB(_) | Op::Shift(_) => 8,
        Op::Spline(..) | Op::Range(..) => 4,
        _ => 1,
    }
}
