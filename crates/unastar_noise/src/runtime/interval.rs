//! Conservative floating-point interval arithmetic for static pruning and cell proving.
//!
//! Every operation is sound with respect to IEEE-754 arithmetic, including `NaN`,
//! signed zeros, infinities, trilinear interpolation rounding, and `f32` cubic splines.

use super::compile::{Graph, Id, Knot, Op};

/// Closed floating-point interval `[lo, hi]` with explicit `NaN` tracking.
///
/// When `may_be_nan` is `false`, `lo <= hi` and neither endpoint is `NaN`, meaning
/// every runtime value produced by the expression is a non-`NaN` `f64` in `[lo, hi]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Interval {
    pub lo: f64,
    pub hi: f64,
    pub may_be_nan: bool,
}

impl Interval {
    /// Unbounded interval that may also produce `NaN`.
    pub const ANY: Self = Self {
        lo: f64::NEG_INFINITY,
        hi: f64::INFINITY,
        may_be_nan: true,
    };

    /// Construct a non-`NaN` interval `[lo, hi]`, falling back to [`Self::ANY`] if invalid.
    #[inline]
    pub fn new(lo: f64, hi: f64) -> Self {
        if lo.is_nan() || hi.is_nan() || lo > hi {
            Self::ANY
        } else {
            Self {
                lo,
                hi,
                may_be_nan: false,
            }
        }
    }

    /// Construct a degenerate interval `[v, v]`, or [`Self::ANY`] if `v` is `NaN`.
    #[inline]
    pub fn point(v: f64) -> Self {
        Self::new(v, v)
    }

    /// True if every represented value is finite and not `NaN`.
    #[inline]
    pub fn is_finite(self) -> bool {
        !self.may_be_nan && self.lo.is_finite() && self.hi.is_finite()
    }

    /// True if every represented value is guaranteed `> 0.0` (and not `NaN`).
    #[inline]
    pub fn is_strictly_positive(self) -> bool {
        !self.may_be_nan && self.lo > 0.0
    }

    /// True if every represented value is guaranteed `<= 0.0` (and not `NaN`).
    #[inline]
    pub fn is_non_positive(self) -> bool {
        !self.may_be_nan && self.hi <= 0.0
    }

    /// Smallest interval containing both `self` and `other`.
    #[inline]
    pub fn union(self, other: Self) -> Self {
        if self.may_be_nan || other.may_be_nan {
            Self::ANY
        } else {
            Self::new(self.lo.min(other.lo), self.hi.max(other.hi))
        }
    }

    /// Sound interval for trilinear interpolation (`interpolate_bulk_4`) over 8 cell corners.
    ///
    /// Accounts for the small rounding overshoot possible in nested `a + t * (b - a)` lerps.
    #[inline]
    pub fn from_corners(corners: &[f64; 8]) -> Self {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for &c in corners {
            if !c.is_finite() {
                return Self::ANY;
            }
            if c < lo {
                lo = c;
            }
            if c > hi {
                hi = c;
            }
        }
        widen_lerp(lo, hi)
    }

    #[inline]
    pub fn add(self, other: Self) -> Self {
        if self.may_be_nan || other.may_be_nan {
            return Self::ANY;
        }
        if (self.lo == f64::NEG_INFINITY && other.hi == f64::INFINITY)
            || (self.hi == f64::INFINITY && other.lo == f64::NEG_INFINITY)
        {
            return Self::ANY;
        }
        Self::new(self.lo + other.lo, self.hi + other.hi)
    }

    #[inline]
    pub fn sub(self, other: Self) -> Self {
        if other.may_be_nan {
            return Self::ANY;
        }
        self.add(Self::new(-other.hi, -other.lo))
    }

    #[inline]
    pub fn mul(self, other: Self) -> Self {
        if self.may_be_nan || other.may_be_nan {
            return Self::ANY;
        }
        let a_zero = self.lo <= 0.0 && self.hi >= 0.0;
        let b_zero = other.lo <= 0.0 && other.hi >= 0.0;
        let a_inf = self.lo.is_infinite() || self.hi.is_infinite();
        let b_inf = other.lo.is_infinite() || other.hi.is_infinite();
        if (a_zero && b_inf) || (b_zero && a_inf) {
            return Self::ANY;
        }
        let p0 = self.lo * other.lo;
        let p1 = self.lo * other.hi;
        let p2 = self.hi * other.lo;
        let p3 = self.hi * other.hi;
        if p0.is_nan() || p1.is_nan() || p2.is_nan() || p3.is_nan() {
            return Self::ANY;
        }
        Self::new(p0.min(p1).min(p2).min(p3), p0.max(p1).max(p2).max(p3))
    }

    #[inline]
    pub fn min(self, other: Self) -> Self {
        if self.may_be_nan || other.may_be_nan {
            Self::ANY
        } else {
            Self::new(self.lo.min(other.lo), self.hi.min(other.hi))
        }
    }

    #[inline]
    pub fn max(self, other: Self) -> Self {
        if self.may_be_nan || other.may_be_nan {
            Self::ANY
        } else {
            Self::new(self.lo.max(other.lo), self.hi.max(other.hi))
        }
    }

    #[inline]
    pub fn clamp(self, min: f64, max: f64) -> Self {
        if self.may_be_nan || min.is_nan() || max.is_nan() || min > max {
            Self::ANY
        } else {
            Self::new(self.lo.clamp(min, max), self.hi.clamp(min, max))
        }
    }

    #[inline]
    pub fn abs(self) -> Self {
        if self.may_be_nan {
            Self::ANY
        } else if self.lo >= 0.0 {
            self
        } else if self.hi <= 0.0 {
            Self::new(-self.hi, -self.lo)
        } else {
            Self::new(0.0, (-self.lo).max(self.hi))
        }
    }

    #[inline]
    pub fn square(self) -> Self {
        if self.may_be_nan {
            Self::ANY
        } else {
            let a = self.abs();
            Self::new(a.lo * a.lo, a.hi * a.hi)
        }
    }

    #[inline]
    pub fn cube(self) -> Self {
        if self.may_be_nan {
            Self::ANY
        } else {
            Self::new(self.lo * self.lo * self.lo, self.hi * self.hi * self.hi)
        }
    }

    #[inline]
    pub fn squeeze(self) -> Self {
        if self.may_be_nan {
            return Self::ANY;
        }
        let c_lo = self.lo.clamp(-1.0, 1.0);
        let c_hi = self.hi.clamp(-1.0, 1.0);
        let eval = |c: f64| c / 2.0 - c * c * c / 24.0;
        if c_lo == c_hi {
            Self::point(eval(c_lo))
        } else {
            Self::new(eval(c_lo).next_down(), eval(c_hi).next_up())
        }
    }

    #[inline]
    pub fn negative(self, factor: f64) -> Self {
        if self.may_be_nan || !factor.is_finite() || factor < 0.0 {
            return Self::ANY;
        }
        let apply = |v: f64| if v > 0.0 { v } else { v * factor };
        Self::new(apply(self.lo), apply(self.hi))
    }

    #[inline]
    pub fn invert(self) -> Self {
        if self.may_be_nan {
            Self::ANY
        } else if self.lo > 0.0 || self.hi < 0.0 {
            Self::new(1.0 / self.hi, 1.0 / self.lo)
        } else {
            Self::new(f64::NEG_INFINITY, f64::INFINITY)
        }
    }

    #[inline]
    pub fn range_choice(input: Self, lo: f64, hi: f64, yes: Self, no: Self) -> Self {
        if lo.is_nan() || hi.is_nan() {
            return no;
        }
        if !input.may_be_nan {
            if input.lo >= lo && input.hi < hi {
                return yes;
            }
            if input.hi < lo || input.lo >= hi {
                return no;
            }
        }
        yes.union(no)
    }

    /// True if every value in `self` is guaranteed bit-for-bit identical to `self.min(other)`.
    ///
    /// Rejects equal zero bounds because `-0.0` and `+0.0` have distinct bit patterns.
    #[inline]
    pub fn strictly_dominates_min(self, other: Self) -> bool {
        !self.may_be_nan
            && !other.may_be_nan
            && (self.hi < other.lo || (self.hi == other.lo && self.hi != 0.0))
    }

    /// True if every value in `self` is guaranteed bit-for-bit identical to `self.max(other)`.
    ///
    /// Rejects equal zero bounds because `-0.0` and `+0.0` have distinct bit patterns.
    #[inline]
    pub fn strictly_dominates_max(self, other: Self) -> bool {
        !self.may_be_nan
            && !other.may_be_nan
            && (self.lo > other.hi || (self.lo == other.hi && self.lo != 0.0))
    }
}

/// Widen a finite `[lo, hi]` interval to absorb rounding in up to three nested
/// `a + t * (b - a)` linear interpolations.
#[inline]
pub(super) fn widen_lerp(lo: f64, hi: f64) -> Interval {
    if !lo.is_finite() || !hi.is_finite() || lo > hi {
        return Interval::ANY;
    }
    if lo == hi {
        return Interval::point(lo);
    }
    let mag = lo.abs().max(hi.abs());
    if mag > 1.0e300 {
        return Interval::ANY;
    }
    let pad = 16.0 * mag * f64::EPSILON;
    Interval::new((lo - pad).next_down(), (hi + pad).next_up())
}

#[inline]
fn widen_f32(iv: Interval) -> Interval {
    if !iv.is_finite() {
        return Interval::ANY;
    }
    let mag = iv.lo.abs().max(iv.hi.abs());
    if mag > 1.0e30 {
        return Interval::ANY;
    }
    let pad = 32.0 * mag * f64::from(f32::EPSILON) + f64::from(f32::MIN_POSITIVE);
    Interval::new((iv.lo - pad).next_down(), (iv.hi + pad).next_up())
}

/// Conservative upper bound on `|NativeDoublePerlinNoise::sample_java|`.
///
/// Each 3D Perlin octave uses gradients with `|gx| + |gy| + |gz| = 2`, so every
/// axis contributes at most `max_{d in [0,1]} ((1 - fade(d)) * d + fade(d) * (1 - d)) = 0.5`,
/// bounding any single octave by `1.5`. `DoublePerlinNoise` sums two octave samplers.
pub(super) fn double_perlin_max_value(amplitudes: &[f64]) -> f64 {
    if amplitudes.is_empty() || amplitudes.iter().any(|a| !a.is_finite()) {
        return f64::INFINITY;
    }
    let len = amplitudes.len() as i32;
    let mut persistence = 2.0_f64.powi(len - 1) / (2.0_f64.powi(len) - 1.0);
    let mut octave_sum = 0.0;
    for &amp in amplitudes {
        if amp != 0.0 {
            octave_sum += amp.abs() * persistence;
        }
        persistence *= 0.5;
    }
    if octave_sum == 0.0 {
        return 0.0;
    }
    let first = amplitudes
        .iter()
        .position(|&a| a != 0.0)
        .map_or(i32::MAX, |i| i as i32);
    let last = amplitudes
        .iter()
        .rposition(|&a| a != 0.0)
        .map_or(i32::MIN, |i| i as i32);
    let span = last.wrapping_sub(first);
    let amplitude = (1.0 / 6.0) / (0.1 * (1.0 + 1.0 / (f64::from(span) + 1.0)));
    let bound = 2.0 * octave_sum * 1.5 * amplitude.abs();
    if bound.is_finite() {
        bound * 1.0001 + f64::EPSILON
    } else {
        f64::INFINITY
    }
}

/// Conservative upper bound on `|BlendedNoise::sample_java|`.
///
/// Each smeared Perlin octave is bounded by `2.0 + 1e-7 * smear_scale` (since Y smearing
/// decouples `d2_smeared` from `fade(d2)`), summed across 16 octaves (`sum 2^r = 65535`)
/// and divided by `512 * 128 = 65536`.
pub(super) fn blended_max_value(y_scale: f64, smear_scale_multiplier: f64) -> f64 {
    const BASE_SCALE: f64 = 684.412;
    if !y_scale.is_finite()
        || !smear_scale_multiplier.is_finite()
        || y_scale < 0.0
        || smear_scale_multiplier < 0.0
    {
        return f64::INFINITY;
    }
    let limit_smear = BASE_SCALE * y_scale * smear_scale_multiplier;
    if !limit_smear.is_finite() || limit_smear < 0.0 {
        return f64::INFINITY;
    }
    let bound = 2.0 + (16.0 * 1.0e-7 * limit_smear) / 65536.0 + 1.0e-4;
    if bound.is_finite() {
        bound
    } else {
        f64::INFINITY
    }
}

/// Evaluate a gradient op conservatively over `y_range`, or globally when `None`.
fn eval_gradient(from_y: f64, to_y: f64, a: f64, b: f64, y_range: Option<(f64, f64)>) -> Interval {
    if a.is_nan() || b.is_nan() || !from_y.is_finite() || !to_y.is_finite() || from_y >= to_y {
        return Interval::ANY;
    }
    let Some((y_lo, y_hi)) = y_range else {
        let lo = a.min(b);
        let hi = a.max(b);
        return if lo.is_finite() && hi.is_finite() {
            widen_lerp(lo, hi)
        } else {
            Interval::new(lo, hi)
        };
    };
    let sample = |y: f64| {
        if y <= from_y {
            a
        } else if y >= to_y {
            b
        } else {
            let t = (y - from_y) / (to_y - from_y);
            a + t * (b - a)
        }
    };
    if y_lo == y_hi {
        return Interval::point(sample(y_lo));
    }
    let v0 = sample(y_lo);
    let v1 = sample(y_hi);
    if v0.is_nan() || v1.is_nan() {
        return Interval::ANY;
    }
    let lo = v0.min(v1);
    let hi = v0.max(v1);
    if y_hi <= from_y || y_lo >= to_y {
        Interval::new(lo, hi)
    } else {
        widen_lerp(lo, hi)
    }
}

/// Evaluate a cubic spline conservatively over `coord_iv` and knot value intervals.
fn eval_spline(coord_iv: Interval, knots: &[Knot], bounds: &[Interval]) -> Interval {
    if coord_iv.may_be_nan || knots.is_empty() {
        return Interval::ANY;
    }
    let x_lo = coord_iv.lo as f32;
    let x_hi = coord_iv.hi as f32;
    if x_lo.is_nan() || x_hi.is_nan() {
        return Interval::ANY;
    }
    let mut acc: Option<Interval> = None;
    let mut merge = |iv: Interval| -> bool {
        if iv.may_be_nan {
            return false;
        }
        acc = Some(match acc {
            Some(prev) => prev.union(iv),
            None => iv,
        });
        true
    };

    const MAX_SAFE_F32: f64 = 1.0e30;

    // Left extrapolation (`x < knots[0].at`).
    let first = knots[0];
    if x_lo < first.at {
        let v0 = widen_f32(bounds[first.value]);
        let tail = if first.slope == 0.0 {
            v0
        } else if x_lo.is_finite() {
            let dx_lo = x_lo - first.at;
            let dx_hi = x_hi.min(first.at) - first.at;
            let prod_lo = first.slope * dx_lo;
            let prod_hi = first.slope * dx_hi;
            if !dx_lo.is_finite()
                || !dx_hi.is_finite()
                || !prod_lo.is_finite()
                || !prod_hi.is_finite()
                || f64::from(prod_lo).abs() > MAX_SAFE_F32
                || f64::from(prod_hi).abs() > MAX_SAFE_F32
            {
                Interval::ANY
            } else {
                let dx = Interval::new(f64::from(dx_lo), f64::from(dx_hi));
                widen_f32(v0.add(Interval::point(f64::from(first.slope)).mul(dx)))
            }
        } else {
            Interval::ANY
        };
        if !merge(tail) {
            return Interval::ANY;
        }
    }

    // Interior cubic segments (`knots[i].at <= x < knots[i + 1].at`).
    for pair in knots.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if x_hi < a.at || x_lo >= b.at {
            continue;
        }
        let va = widen_f32(bounds[a.value]);
        let vb = widen_f32(bounds[b.value]);
        if !va.is_finite() || !vb.is_finite() {
            return Interval::ANY;
        }
        let w_f32 = b.at - a.at;
        let da_w = a.slope * w_f32;
        let db_w = -b.slope * w_f32;
        let dx_lo = x_lo.max(a.at) - a.at;
        let dx_hi = x_hi.min(b.at) - a.at;
        if !w_f32.is_finite()
            || w_f32 <= 0.0
            || f64::from(w_f32) > MAX_SAFE_F32
            || !da_w.is_finite()
            || !db_w.is_finite()
            || f64::from(da_w).abs() > MAX_SAFE_F32
            || f64::from(db_w).abs() > MAX_SAFE_F32
            || !dx_lo.is_finite()
            || !dx_hi.is_finite()
        {
            return Interval::ANY;
        }
        let w = f64::from(w_f32);
        let delta = vb.sub(va);
        let p = Interval::point(f64::from(a.slope) * w).sub(delta);
        let q = Interval::point(-f64::from(b.slope) * w).add(delta);
        let cubic = Interval::new(0.0, 0.25).mul(p.union(q));
        let seg = widen_f32(va.union(vb).add(cubic));
        if !merge(seg) {
            return Interval::ANY;
        }
    }

    // Right extrapolation (`x >= knots[last].at`).
    let last = knots[knots.len() - 1];
    if x_hi >= last.at {
        let vl = widen_f32(bounds[last.value]);
        let tail = if last.slope == 0.0 {
            vl
        } else if x_hi.is_finite() {
            let dx_lo = x_lo.max(last.at) - last.at;
            let dx_hi = x_hi - last.at;
            let prod_lo = last.slope * dx_lo;
            let prod_hi = last.slope * dx_hi;
            if !dx_lo.is_finite()
                || !dx_hi.is_finite()
                || !prod_lo.is_finite()
                || !prod_hi.is_finite()
                || f64::from(prod_lo).abs() > MAX_SAFE_F32
                || f64::from(prod_hi).abs() > MAX_SAFE_F32
            {
                Interval::ANY
            } else {
                let dx = Interval::new(f64::from(dx_lo), f64::from(dx_hi));
                widen_f32(vl.add(Interval::point(f64::from(last.slope)).mul(dx)))
            }
        } else {
            Interval::ANY
        };
        if !merge(tail) {
            return Interval::ANY;
        }
    }

    acc.unwrap_or(Interval::ANY)
}

impl Graph {
    /// Evaluate a single op conservatively given already-computed operand intervals.
    ///
    /// When `preserve_interpolated` is `true`, `Op::Interpolate` keeps its pre-seeded
    /// interval (for 8-corner cell proving); otherwise it widens its child interval
    /// for trilinear interpolation (for global or Y-layer proving).
    pub(super) fn eval_op_interval(
        &self,
        id: Id,
        bounds: &[Interval],
        y_range: Option<(f64, f64)>,
        preserve_interpolated: bool,
    ) -> Interval {
        use Op::*;
        match self.ops[id] {
            Const(v) => Interval::point(v),
            Add(a, b) => bounds[a].add(bounds[b]),
            Mul(a, b) => bounds[a].mul(bounds[b]),
            Min(a, b) => bounds[a].min(bounds[b]),
            Max(a, b) => bounds[a].max(bounds[b]),
            Clamp(a, lo, hi) => bounds[a].clamp(lo, hi),
            Abs(a) => bounds[a].abs(),
            Square(a) => bounds[a].square(),
            Cube(a) => bounds[a].cube(),
            Squeeze(a) => bounds[a].squeeze(),
            Negative(a, f) => bounds[a].negative(f),
            Invert(a) => bounds[a].invert(),
            Range(a, lo, hi, yes, no) => {
                Interval::range_choice(bounds[a], lo, hi, bounds[yes], bounds[no])
            }
            Gradient(from_y, to_y, a, b) => eval_gradient(from_y, to_y, a, b, y_range),
            Noise(n, xz, ys) => {
                const MAX_SAFE_SCALE: f64 = 1.0e250;
                let m = self.noise_bounds[n];
                if m.is_finite()
                    && xz.is_finite()
                    && ys.is_finite()
                    && xz.abs() <= MAX_SAFE_SCALE
                    && ys.abs() <= MAX_SAFE_SCALE
                {
                    Interval::new(-m, m)
                } else {
                    Interval::ANY
                }
            }
            Shifted(n, xz, ys, [sx, sy, sz]) => {
                const MAX_SAFE_SCALE: f64 = 1.0e250;
                let safe_shift =
                    |iv: Interval| iv.is_finite() && iv.lo.abs().max(iv.hi.abs()) <= MAX_SAFE_SCALE;
                let m = self.noise_bounds[n];
                if m.is_finite()
                    && xz.is_finite()
                    && ys.is_finite()
                    && xz.abs() <= MAX_SAFE_SCALE
                    && ys.abs() <= MAX_SAFE_SCALE
                    && safe_shift(bounds[sx])
                    && safe_shift(bounds[sy])
                    && safe_shift(bounds[sz])
                {
                    Interval::new(-m, m)
                } else {
                    Interval::ANY
                }
            }
            ShiftA(n) | ShiftB(n) | Shift(n) => {
                let m = self.noise_bounds[n] * 4.0;
                if m.is_finite() {
                    Interval::new(-m, m)
                } else {
                    Interval::ANY
                }
            }
            Weird(a, n, first) => {
                let ia = bounds[a];
                let max_f = if ia.may_be_nan {
                    if first { 2.0 } else { 3.0 }
                } else if first {
                    if ia.hi < -0.5 {
                        0.75
                    } else if ia.hi < 0.0 {
                        1.0
                    } else if ia.hi < 0.5 {
                        1.5
                    } else {
                        2.0
                    }
                } else if ia.hi < -0.75 {
                    0.5
                } else if ia.hi < -0.5 {
                    0.75
                } else if ia.hi < 0.5 {
                    1.0
                } else if ia.hi < 0.75 {
                    2.0
                } else {
                    3.0
                };
                let m = self.noise_bounds[n] * max_f;
                if m.is_finite() {
                    Interval::new(0.0, m)
                } else {
                    Interval::ANY
                }
            }
            Blended(n) => {
                let m = self.blended_bounds[n];
                if m.is_finite() {
                    Interval::new(-m, m)
                } else {
                    Interval::ANY
                }
            }
            Spline(a, idx) => eval_spline(bounds[a], &self.splines[idx], bounds),
            Interpolate(a) => {
                if preserve_interpolated {
                    bounds[id]
                } else {
                    let child = bounds[a];
                    if child.is_finite() {
                        widen_lerp(child.lo, child.hi)
                    } else {
                        Interval::ANY
                    }
                }
            }
        }
    }

    /// Compute conservative intervals for every op in the graph over an optional Y range.
    pub(super) fn all_intervals(&self, y_range: Option<(f64, f64)>) -> Vec<Interval> {
        let mut bounds = vec![Interval::ANY; self.ops.len()];
        for id in 0..self.ops.len() {
            bounds[id] = self.eval_op_interval(id, &bounds, y_range, false);
        }
        bounds
    }

    /// Propagate intervals across an ordered slice of post-interpolation material ops.
    ///
    /// Callers must pre-seed `bounds[source_id]` with [`Interval::from_corners`] for each
    /// interpolation source before calling this method.
    #[inline]
    pub(super) fn propagate_material_intervals(
        &self,
        ids: &[Id],
        folded: &[Option<Id>],
        bounds: &mut [Interval],
        y_range: (f64, f64),
    ) {
        for &id in ids {
            bounds[id] = if let Some(src) = folded[id] {
                bounds[src]
            } else {
                self.eval_op_interval(id, bounds, Some(y_range), true)
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_density::interpolate_bulk;

    fn contains(iv: Interval, v: f64) -> bool {
        if v.is_nan() {
            iv.may_be_nan
        } else {
            v >= iv.lo && v <= iv.hi
        }
    }

    #[test]
    fn nan_and_infinity_edge_cases_are_sound() {
        assert!(Interval::point(f64::NAN).may_be_nan);
        assert!(Interval::new(2.0, 1.0).may_be_nan);

        // [-inf, 0] + [0, +inf] can produce NaN (-inf + +inf).
        let neg_inf = Interval::new(f64::NEG_INFINITY, 0.0);
        let pos_inf = Interval::new(0.0, f64::INFINITY);
        assert!(neg_inf.add(pos_inf).may_be_nan);
        assert!(pos_inf.add(neg_inf).may_be_nan);

        // 0 * inf produces NaN.
        let straddles_zero = Interval::new(-1.0, 1.0);
        let zero = Interval::point(0.0);
        assert!(straddles_zero.mul(pos_inf).may_be_nan);
        assert!(zero.mul(neg_inf).may_be_nan);

        // Strictly positive * [1, +inf] has no NaN.
        let pos = Interval::new(2.0, 3.0);
        let prod = pos.mul(Interval::new(1.0, f64::INFINITY));
        assert!(!prod.may_be_nan);
        assert_eq!(prod.lo, 2.0);
        assert_eq!(prod.hi, f64::INFINITY);

        // NaN propagates through every unary/binary op.
        let any = Interval::ANY;
        assert!(any.add(pos).may_be_nan);
        assert!(any.mul(pos).may_be_nan);
        assert!(any.min(pos).may_be_nan);
        assert!(any.max(pos).may_be_nan);
        assert!(any.clamp(-1.0, 1.0).may_be_nan);
        assert!(any.abs().may_be_nan);
        assert!(any.square().may_be_nan);
        assert!(any.cube().may_be_nan);
        assert!(any.squeeze().may_be_nan);
        assert!(any.negative(0.5).may_be_nan);
        assert!(any.invert().may_be_nan);
    }

    #[test]
    fn zero_and_signed_zero_dominance_rules_are_exact() {
        // Equal zero bounds must NOT fold because -0.0 and +0.0 differ in bits.
        let neg_to_zero = Interval::new(-1.0, 0.0);
        let zero_to_pos = Interval::new(0.0, 1.0);
        assert!(!neg_to_zero.strictly_dominates_min(zero_to_pos));
        assert!(!zero_to_pos.strictly_dominates_max(neg_to_zero));

        // Non-zero touching bounds DO dominate bit-for-bit.
        let up_to_one = Interval::new(-1.0, 1.0);
        let one_to_two = Interval::new(1.0, 2.0);
        assert!(up_to_one.strictly_dominates_min(one_to_two));
        assert!(one_to_two.strictly_dominates_max(up_to_one));

        // Point 0.0 is non-positive (not strictly positive).
        let z = Interval::point(0.0);
        assert!(!z.is_strictly_positive());
        assert!(z.is_non_positive());

        // Invert across zero widens to [-inf, +inf] without NaN.
        let inv = Interval::new(-1.0, 1.0).invert();
        assert!(!inv.may_be_nan);
        assert_eq!(inv.lo, f64::NEG_INFINITY);
        assert_eq!(inv.hi, f64::INFINITY);

        // Invert strictly negative stays strictly negative.
        let inv_neg = Interval::new(-4.0, -0.5).invert();
        assert!(!inv_neg.may_be_nan);
        assert_eq!(inv_neg.lo, -2.0);
        assert_eq!(inv_neg.hi, -0.25);
    }

    #[test]
    fn negative_products_min_max_and_straddling_range_are_sound() {
        let a = Interval::new(-3.0, 2.0);
        let b = Interval::new(-5.0, 4.0);
        let prod = a.mul(b);
        assert_eq!(prod.lo, -12.0);
        assert_eq!(prod.hi, 15.0);
        for x in [-3.0, -1.5, 0.0, 1.0, 2.0] {
            for y in [-5.0, -0.5, 0.0, 2.5, 4.0] {
                assert!(contains(prod, x * y));
                assert!(contains(a.add(b), x + y));
                assert!(contains(a.min(b), x.min(y)));
                assert!(contains(a.max(b), x.max(y)));
            }
        }

        // RangeChoice: strictly inside, strictly outside, touching upper boundary, straddling.
        let yes = Interval::new(10.0, 20.0);
        let no = Interval::new(-5.0, -1.0);
        assert_eq!(
            Interval::range_choice(Interval::new(0.0, 0.999), 0.0, 1.0, yes, no),
            yes
        );
        // Upper bound is exclusive: [0.0, 1.0] includes 1.0 which takes `no`!
        assert_eq!(
            Interval::range_choice(Interval::new(0.0, 1.0), 0.0, 1.0, yes, no),
            yes.union(no)
        );
        assert_eq!(
            Interval::range_choice(Interval::new(1.0, 5.0), 0.0, 1.0, yes, no),
            no
        );
        assert_eq!(
            Interval::range_choice(Interval::new(-2.0, -0.001), 0.0, 1.0, yes, no),
            no
        );
        assert_eq!(
            Interval::range_choice(Interval::new(-1.0, 0.5), 0.0, 1.0, yes, no),
            yes.union(no)
        );
        // NaN input falls into `no`, so ANY straddles both unless proven.
        assert_eq!(
            Interval::range_choice(Interval::ANY, 0.0, 1.0, yes, no),
            yes.union(no)
        );
    }

    #[test]
    fn from_corners_absorbs_trilinear_rounding() {
        // Mix extreme magnitudes so `a + t * (b - a)` experiences rounding.
        let corners = [
            1.0e-12,
            -1.0e-12,
            1.0,
            -1.0,
            0.9999999999999999,
            -0.5,
            1.0,
            1.0,
        ];
        let iv = Interval::from_corners(&corners);
        for ix in 0..=4 {
            for iy in 0..=8 {
                for iz in 0..=4 {
                    let v = interpolate_bulk(
                        &corners,
                        ix as f64 / 4.0,
                        iy as f64 / 8.0,
                        iz as f64 / 4.0,
                    );
                    assert!(contains(iv, v), "v={v:?} outside {iv:?}");
                }
            }
        }

        // Any NaN or Inf corner must widen to ANY.
        let mut with_inf = corners;
        with_inf[3] = f64::INFINITY;
        assert!(Interval::from_corners(&with_inf).may_be_nan);
        with_inf[3] = f64::NAN;
        assert!(Interval::from_corners(&with_inf).may_be_nan);
    }

    #[test]
    fn squeeze_and_unary_ops_bound_sampled_points() {
        let iv = Interval::new(-1.5, 1.5);
        let sq = iv.squeeze();
        let ab = iv.abs();
        let s2 = iv.square();
        let c3 = iv.cube();
        let hn = iv.negative(0.5);
        for step in -150..=150 {
            let x = step as f64 / 100.0;
            let c = x.clamp(-1.0, 1.0);
            assert!(contains(sq, c / 2.0 - c * c * c / 24.0));
            assert!(contains(ab, x.abs()));
            assert!(contains(s2, x * x));
            assert!(contains(c3, x * x * x));
            assert!(contains(hn, if x > 0.0 { x } else { x * 0.5 }));
        }
    }
}
