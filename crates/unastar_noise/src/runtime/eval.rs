//! The hot path has one register per instruction and evaluates branches lazily.

use super::compile::{Graph, Id, Knot, Op};
use super::plan::{Instr, Program};
use crate::native_density::spline_segment;
use std::simd::{Select, prelude::*};

pub(super) type V = f64x4;

/// Per-evaluation register file and epoch table for shared conditional ops.
pub(super) struct Scratch {
    pub regs: Vec<V>,
    seen: Vec<u32>,
    epoch: u32,
}

impl Scratch {
    pub(super) fn new(len: usize) -> Self {
        Self {
            regs: vec![V::splat(0.); len],
            seen: Vec::new(),
            epoch: 0,
        }
    }

    #[inline]
    fn next_epoch(&mut self, len: usize) -> u32 {
        if self.seen.len() < len {
            self.seen.resize(len, 0);
        }
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.seen.fill(0);
            self.epoch = 1;
        }
        self.epoch
    }
}

/// Evaluate a cubic segment in the native float order, including endpoint tangents.
fn spline(x: f32, lane: usize, knots: &[Knot], r: &[V]) -> f32 {
    let upper = knots.partition_point(|p| p.at <= x);
    let value = |p: Knot| r[p.value][lane] as f32;
    if upper == 0 || upper == knots.len() {
        let p = knots[upper.saturating_sub(1)];
        return if p.slope == 0. {
            value(p)
        } else {
            value(p) + p.slope * (x - p.at)
        };
    }
    let (a, b) = (knots[upper - 1], knots[upper]);
    spline_segment(x, a.at, b.at, value(a), value(b), a.slope, b.slope)
}

/// The two spaghetti samplers have different thresholds.
fn rarity(v: f64, first: bool) -> f64 {
    if first {
        if v < -0.5 {
            0.75
        } else if v < 0. {
            1.
        } else if v < 0.5 {
            1.5
        } else {
            2.
        }
    } else if v < -0.75 {
        0.5
    } else if v < -0.5 {
        0.75
    } else if v < 0.5 {
        1.
    } else if v < 0.75 {
        2.
    } else {
        3.
    }
}

impl Graph {
    /// Evaluate a single op into a 4-lane vector using already-populated operand registers.
    #[inline(always)]
    fn eval_op(&self, id: Id, r: &[V], x: V, y: V, z: V) -> V {
        use Op::*;
        let s = V::splat;
        let sample = |n: Id, sx, sy, sz| self.noises[n].sample_java_4(sx, sy, sz);
        match self.ops[id] {
            Const(v) => s(v),
            Add(a, b) => r[a] + r[b],
            Mul(a, b) => r[a] * r[b],
            Min(a, b) => r[a].simd_min(r[b]),
            Max(a, b) => r[a].simd_max(r[b]),
            Clamp(a, lo, hi) => r[a].simd_clamp(s(lo), s(hi)),
            Abs(a) => r[a].abs(),
            Square(a) => r[a] * r[a],
            Cube(a) => r[a] * r[a] * r[a],
            Negative(a, f) => r[a].simd_gt(s(0.)).select(r[a], r[a] * s(f)),
            Squeeze(a) => {
                let c = r[a].simd_clamp(s(-1.), s(1.));
                c / s(2.) - c * c * c / s(24.)
            }
            Invert(a) => s(1.) / r[a],
            Range(a, lo, hi, yes, no) => {
                (r[a].simd_ge(s(lo)) & r[a].simd_lt(s(hi))).select(r[yes], r[no])
            }
            Gradient(lo, hi, a, b) => {
                #[cfg(test)]
                super::tests::GRADIENT_LANES.with(|n| n.set(n.get() + 4));
                let t = (y - s(lo)) / s(hi - lo);
                y.simd_le(s(lo))
                    .select(s(a), y.simd_ge(s(hi)).select(s(b), s(a) + t * s(b - a)))
            }
            Noise(n, xz, ys) => {
                #[cfg(test)]
                super::tests::NOISE_BATCHES.with(|n| n.set(n.get() + 1));
                sample(n, x * s(xz), y * s(ys), z * s(xz))
            }
            Shifted(n, xz, ys, [a, b, c]) => {
                sample(n, x * s(xz) + r[a], y * s(ys) + r[b], z * s(xz) + r[c])
            }
            ShiftA(n) => sample(n, x * s(0.25), s(0.), z * s(0.25)) * s(4.),
            ShiftB(n) => sample(n, z * s(0.25), x * s(0.25), s(0.)) * s(4.),
            Shift(n) => sample(n, x * s(0.25), y * s(0.25), z * s(0.25)) * s(4.),
            Weird(a, n, first) => {
                let f = V::from_array(r[a].to_array().map(|v| rarity(v, first)));
                f * sample(n, x / f, y / f, z / f).abs()
            }
            Blended(n) => self.blended[n].sample_java_4(x[0], y, z[0]),
            Spline(a, n) => V::from_array(std::array::from_fn(|i| {
                f64::from(spline(r[a][i] as f32, i, &self.splines[n], r))
            })),
            Interpolate(a) => r[a],
        }
    }

    /// Execute a lazily branched bytecode program over four independent heights.
    pub(super) fn run(
        &self,
        program: &Program,
        scratch: &mut Scratch,
        x: i32,
        ys: [i32; 4],
        z: i32,
    ) {
        if program.instrs.is_empty() {
            return;
        }
        let epoch = if program.uses_memo {
            scratch.next_epoch(self.ops.len())
        } else {
            0
        };
        let (x, y, z) = (
            V::splat(f64::from(x)),
            V::from_array(ys.map(f64::from)),
            V::splat(f64::from(z)),
        );
        self.run_slice(
            &program.instrs,
            &mut scratch.regs,
            &mut scratch.seen,
            epoch,
            x,
            y,
            z,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_slice(
        &self,
        instrs: &[Instr],
        r: &mut [V],
        seen: &mut [u32],
        epoch: u32,
        x: V,
        y: V,
        z: V,
    ) {
        let s = V::splat;
        let mut pc = 0;
        while pc < instrs.len() {
            match instrs[pc] {
                Instr::Op(id) => {
                    r[id] = self.eval_op(id, r, x, y, z);
                    pc += 1;
                }
                Instr::MemoOp(id) => {
                    if seen[id] != epoch {
                        seen[id] = epoch;
                        r[id] = self.eval_op(id, r, x, y, z);
                    }
                    pc += 1;
                }
                Instr::Copy { id, src } => {
                    r[id] = r[src];
                    pc += 1;
                }
                Instr::Range {
                    id,
                    input,
                    lo,
                    hi,
                    yes,
                    no,
                    yes_len,
                    no_len,
                    memo,
                } => {
                    let yes_start = pc + 1;
                    let no_start = yes_start + yes_len;
                    let next_pc = no_start + no_len;
                    if !memo || seen[id] != epoch {
                        if memo {
                            seen[id] = epoch;
                        }
                        let mask = r[input].simd_ge(s(lo)) & r[input].simd_lt(s(hi));
                        let any_yes = mask.any();
                        let any_no = (!mask).any();
                        if any_yes && yes_len > 0 {
                            self.run_slice(&instrs[yes_start..no_start], r, seen, epoch, x, y, z);
                        }
                        if any_no && no_len > 0 {
                            self.run_slice(&instrs[no_start..next_pc], r, seen, epoch, x, y, z);
                        }
                        r[id] = if !any_no {
                            r[yes]
                        } else if !any_yes {
                            r[no]
                        } else {
                            mask.select(r[yes], r[no])
                        };
                    }
                    pc = next_pc;
                }
                Instr::BoundGuard {
                    id,
                    a,
                    b,
                    first,
                    bound,
                    is_max,
                    body_len,
                    memo,
                } => {
                    let body_start = pc + 1;
                    let next_pc = body_start + body_len;
                    if !memo || seen[id] != epoch {
                        if memo {
                            seen[id] = epoch;
                        }
                        let short = if is_max {
                            r[first].simd_gt(s(bound)).all()
                        } else {
                            r[first].simd_lt(s(bound)).all()
                        };
                        if short {
                            r[id] = r[first];
                        } else {
                            if body_len > 0 {
                                self.run_slice(
                                    &instrs[body_start..next_pc],
                                    r,
                                    seen,
                                    epoch,
                                    x,
                                    y,
                                    z,
                                );
                            }
                            r[id] = if is_max {
                                r[a].simd_max(r[b])
                            } else {
                                r[a].simd_min(r[b])
                            };
                        }
                    }
                    pc = next_pc;
                }
            }
        }
    }

    /// Reference flat-tape evaluator for bit-exact parity tests.
    #[cfg(test)]
    pub(super) fn run_naive(&self, ids: &[Id], r: &mut [V], x: i32, ys: [i32; 4], z: i32) {
        let (x, y, z) = (
            V::splat(f64::from(x)),
            V::from_array(ys.map(f64::from)),
            V::splat(f64::from(z)),
        );
        for &id in ids {
            r[id] = self.eval_op(id, r, x, y, z);
        }
    }
}
