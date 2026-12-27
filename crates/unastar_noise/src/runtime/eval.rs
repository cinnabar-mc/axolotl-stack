//! The hot path has one register per instruction and no graph traversal.

use super::compile::{Graph, Id, Knot, Op};
use crate::native_density::spline_segment;
use std::simd::{Select, prelude::*};

pub(super) type V = f64x4;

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
    /// Execute an already ordered slice of the tape over four independent heights.
    pub(super) fn run(&self, ids: &[Id], r: &mut [V], x: i32, ys: [i32; 4], z: i32) {
        use Op::*;
        let s = V::splat;
        let (x, y, z) = (
            s(f64::from(x)),
            V::from_array(ys.map(f64::from)),
            s(f64::from(z)),
        );
        let sample = |n: Id, x, y, z| self.noises[n].sample_java_4(x, y, z);
        for &id in ids {
            r[id] = match self.ops[id] {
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
                    let t = (y - s(lo)) / s(hi - lo);
                    y.simd_le(s(lo))
                        .select(s(a), y.simd_ge(s(hi)).select(s(b), s(a) + t * s(b - a)))
                }
                Noise(n, xz, ys) => sample(n, x * s(xz), y * s(ys), z * s(xz)),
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
            };
        }
    }
}
