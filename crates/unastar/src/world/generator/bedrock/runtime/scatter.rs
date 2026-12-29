//! Evaluate the parsed rule IR using the same distributions as the emitted functions.

use super::super::rng::BedrockRandom;
use super::super::scatter;
use super::super::world::{BlockPos, BlockWorld, Ctx};
use super::tables::Tables;
use unastar_bedrock_codegen::ir::{Axis, Coord, DistKind, Scatter, ScatterChance};
use unastar_bedrock_codegen::molang::{Expr, Func, Var, apply};
use unastar_rules::molang::BinOp;

/// Keep arithmetic on data-provided extents inside the integer samplers' domain.
fn integer(n: f32) -> i32 {
    (n.floor() as i32).clamp(-1_000_000, 1_000_000)
}

impl Tables {
    /// Evaluate a folded expression at the current point of an ordered scatter.
    pub(super) fn eval<W: BlockWorld>(
        &self,
        e: &Expr,
        ctx: &mut Ctx<'_, W>,
        origin: BlockPos,
        p: BlockPos,
    ) -> f32 {
        let mut eval = |e: &Expr| self.eval(e, ctx, origin, p);
        match e {
            Expr::Num(n) => *n,
            Expr::Var(v) => match v {
                Var::WorldX => p.x as f32,
                Var::WorldY => p.y as f32,
                Var::WorldZ => p.z as f32,
                Var::OriginX => origin.x as f32,
                Var::OriginY => origin.y as f32,
                Var::OriginZ => origin.z as f32,
                Var::IsLegacy => 0.,
                Var::SeaLevel => 63.,
            },
            Expr::Neg(e) => -eval(e),
            Expr::Not(e) => u8::from(eval(e) == 0.) as f32,
            Expr::Bin(op, a, b) => {
                let left = eval(a);
                match op {
                    BinOp::And if left == 0. => 0.,
                    BinOp::Or if left != 0. => 1.,
                    _ => apply(*op, left, eval(b)),
                }
            }
            Expr::Ternary(c, a, b) => {
                if eval(c) != 0. {
                    eval(a)
                } else {
                    eval(b)
                }
            }
            Expr::Call(Func::HasBiomeTag, args) => {
                let Some(Expr::Str(tag)) = args.first() else {
                    return 0.;
                };
                u8::from(
                    self.biome(ctx.biome(origin))
                        .is_some_and(|b| b.tags.contains(tag)),
                ) as f32
            }
            Expr::Call(f, args) => {
                let a = args.first().map(&mut eval).unwrap_or_default();
                let b = args.get(1).map(eval).unwrap_or_default();
                match f {
                    Func::Heightmap => ctx.heightmap(a.floor() as i32, b.floor() as i32) as f32,
                    Func::AboveTopSolid => {
                        ctx.above_top_solid(a.floor() as i32, b.floor() as i32) as f32
                    }
                    Func::Noise => ctx.noise(a.clamp(-1e8, 1e8), b.clamp(-1e8, 1e8)),
                    Func::Random => ctx.rng.molang_random(a, b),
                    Func::RandomInteger => ctx
                        .rng
                        .next_int_inclusive(integer(a.round()), integer(b.round()))
                        as f32,
                    Func::Max => a.max(b),
                    Func::Min => a.min(b),
                    Func::Floor => a.floor(),
                    Func::Ceil => a.ceil(),
                    Func::Abs => a.abs(),
                    Func::HasBiomeTag => unreachable!(),
                }
            }
            Expr::Str(_) => 0.,
        }
    }

    /// Scatter rules use a separate feature stream. Nested scatters share their caller's.
    pub(super) fn scatter<W: BlockWorld>(
        &self,
        s: &Scatter,
        ctx: &mut Ctx<'_, W>,
        origin: BlockPos,
        nested: bool,
        remaining: &std::cell::Cell<u32>,
        mut place: impl FnMut(&mut Ctx<'_, W>, BlockPos) -> Option<BlockPos>,
    ) -> Option<BlockPos> {
        let passed = match &s.chance {
            None => true,
            Some(ScatterChance::Fraction {
                numerator,
                denominator,
            }) => numerator >= denominator || ctx.rng.chance(*numerator, *denominator),
            Some(ScatterChance::Percent(e)) => {
                e.as_const().is_some_and(|v| v >= 100.)
                    || ctx.rng.next_float() * 100. < self.eval(e, ctx, origin, origin)
            }
        };
        if nested {
            ctx.rng.next_u32();
        }
        if !passed {
            return None;
        }
        let count = if s.iterations.uses_random() {
            let mut other = BedrockRandom::new(!ctx.rng.clone().next_u32());
            let mut fork = Ctx {
                world: &mut *ctx.world,
                rng: &mut other,
                noise: ctx.noise,
                seed: ctx.seed,
            };
            self.eval(&s.iterations, &mut fork, origin, origin)
        } else {
            self.eval(&s.iterations, ctx, origin, origin)
        };
        let mut last = None;
        for i in 0..integer(count).min(remaining.get() as i32) {
            if remaining.get() == 0 {
                break;
            }
            let mut p = origin;
            let mut grid = i;
            for axis in s.order {
                let (base, index) = match axis {
                    Axis::X => (origin.x, 0),
                    Axis::Y if s.project_input_to_floor => (ctx.heightmap(p.x, p.z), 1),
                    Axis::Y => (origin.y, 1),
                    Axis::Z => (origin.z, 2),
                };
                let offset = match &s.coords[index] {
                    Coord::Offset(n) => *n,
                    Coord::Expr(e) => scatter::coord(self.eval(e, ctx, origin, p)),
                    Coord::Dist {
                        kind,
                        extent,
                        step_size,
                        grid_offset,
                    } => {
                        let lo = integer(self.eval(&extent[0], ctx, origin, p));
                        let hi = integer(self.eval(&extent[1], ctx, origin, p));
                        match kind {
                            DistKind::Uniform => scatter::uniform(ctx.rng, lo, hi),
                            DistKind::Triangle => scatter::triangle(ctx.rng, lo, hi),
                            DistKind::Gaussian => scatter::gaussian(ctx.rng, lo, hi),
                            DistKind::InverseGaussian => scatter::inverse_gaussian(ctx.rng, lo, hi),
                            DistKind::FixedGrid | DistKind::JitteredGrid => {
                                let step = (*step_size).max(1);
                                let along =
                                    i64::from(*grid_offset) + i64::from(step) * i64::from(grid);
                                let blocks = i64::from((hi - lo).abs() + 1);
                                grid = i32::try_from(along / blocks).ok()?;
                                let cell = ((i64::from(lo.min(hi)) + along) % blocks) as i32;
                                if *kind == DistKind::JitteredGrid {
                                    cell.checked_add(ctx.rng.next_int(step))?
                                } else {
                                    cell
                                }
                            }
                        }
                    }
                };
                let value = base.checked_add(offset)?;
                if !(-100_000_000..=100_000_000).contains(&value) {
                    return None;
                }
                match axis {
                    Axis::X => p.x = value,
                    Axis::Y => p.y = value,
                    Axis::Z => p.z = value,
                }
            }
            last = place(ctx, p).or(last);
        }
        last
    }
}
