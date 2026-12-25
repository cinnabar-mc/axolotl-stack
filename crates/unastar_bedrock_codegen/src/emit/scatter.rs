//! Unrolled scatter loops for feature rules and `minecraft:scatter_feature`.
//!
//! Coordinate semantics (BDS marker controls, logged in
//! `docs/quirks/bds.md`):
//! - numeric constants, Molang strings, and distribution objects are offsets
//!   from the input position (rules use the chunk origin at y = 0);
//! - `project_input_to_floor` moves the base of the y offset to the heightmap
//!   of the column computed so far;
//! - `scatter_chance` is rolled once per scatter, before any iteration;
//! - grid distributions advance like an odometer: the first grid axis in
//!   evaluation order takes the iteration index, and each later one the
//!   number of times the one before it wrapped.

use super::Emitter;
use crate::error::Result;
use crate::ir::{Axis, Coord, DistKind, Scatter, ScatterChance};
use crate::molang::{self, Env, Var};
use proc_macro2::TokenStream;
use quote::quote;

/// Molang environment inside a scatter loop: `wx/wy/wz` hold the coordinates
/// computed so far, `origin` the input position.
pub struct ScatterEnv<'a, 'm> {
    pub em: &'a Emitter<'m>,
}

impl Env for ScatterEnv<'_, '_> {
    fn var(&self, var: Var) -> Result<TokenStream> {
        Ok(match var {
            Var::WorldX => quote!((wx as f32)),
            Var::WorldY => quote!((wy as f32)),
            Var::WorldZ => quote!((wz as f32)),
            Var::OriginX => quote!((origin.x as f32)),
            Var::OriginY => quote!((origin.y as f32)),
            Var::OriginZ => quote!((origin.z as f32)),
            Var::IsLegacy => quote!(0.0f32),
            // Overworld sea level.
            Var::SeaLevel => quote!(63.0f32),
        })
    }

    fn has_biome_tag(&self, tag: &str) -> Result<TokenStream> {
        Ok(biome_tag_test(self.em, tag, quote!(ctx.biome(origin))))
    }

    fn ctx(&self) -> TokenStream {
        quote!(ctx)
    }
}

/// `bool` expression: does the biome id `biome` carry `tag`?
pub fn biome_tag_test(em: &Emitter<'_>, tag: &str, biome: TokenStream) -> TokenStream {
    let ids: Vec<u16> = em
        .model
        .biomes
        .iter()
        .filter(|b| b.tags.contains(tag))
        .map(|b| b.id)
        .collect();
    if ids.is_empty() {
        quote!(false)
    } else {
        quote!(matches!(#biome, #(#ids)|*))
    }
}

fn int_expr(origin: &str, env: &ScatterEnv<'_, '_>, e: &molang::Expr) -> Result<TokenStream> {
    if let Some(v) = e.as_const() {
        let v = v.floor() as i32;
        return Ok(quote!(#v));
    }
    let t = molang::emit(origin, e, env)?;
    Ok(quote!((#t).floor() as i32))
}

/// Emit a block evaluating to `Option<BlockPos>`: the last successful
/// placement of `place(pos)` over every scattered position, or `None`.
/// `after_chance` runs right after the scatter chance roll, whatever its
/// outcome, and before any position.
///
/// Expects `ctx` and `origin: BlockPos` in scope.
pub fn emit(
    em: &Emitter<'_>,
    origin_doc: &str,
    s: &Scatter,
    after_chance: TokenStream,
    place: impl Fn(TokenStream) -> TokenStream,
) -> Result<TokenStream> {
    let env = ScatterEnv { em };
    // `passed`: the chance roll (`true` without a roll); `after_chance` runs
    // between the roll and its early return.
    let passed = match &s.chance {
        None => quote!(true),
        Some(ScatterChance::Fraction {
            numerator,
            denominator,
        }) => {
            if numerator >= denominator {
                quote!(true)
            } else {
                quote!(ctx.rng.chance(#numerator, #denominator))
            }
        }
        Some(ScatterChance::Percent(e)) => match e.as_const() {
            Some(p) if p >= 100.0 => quote!(true),
            _ => {
                let p = molang::emit(origin_doc, e, &env)?;
                quote!(ctx.rng.next_float() * 100.0f32 < #p)
            }
        },
    };
    let chance = quote! {
        let passed = #passed;
        #after_chance
        if !passed { return None; }
    };

    let is_grid = |c: &&Coord| {
        matches!(
            c,
            Coord::Dist {
                kind: DistKind::FixedGrid | DistKind::JitteredGrid,
                ..
            }
        )
    };
    // Grid axes still to come; only a later one needs the wraps of this one.
    let grids = s.coords.iter().filter(is_grid).count();
    let mut grids_left = grids;

    // Each computed axis becomes `let wN = value;` in evaluation order. An axis
    // that is never computed, or that an earlier value reads (`variable.worldx`,
    // the projected floor), is first bound to the input coordinate.
    let mut steps = Vec::new();
    let mut prelude = Vec::new();
    let mut defined = [false; 3];
    let bind = |i: usize, defined: &mut [bool; 3], prelude: &mut Vec<TokenStream>| {
        if !defined[i] {
            defined[i] = true;
            prelude.push(match i {
                0 => quote!(let wx = origin.x;),
                1 => quote!(let wy = origin.y;),
                _ => quote!(let wz = origin.z;),
            });
        }
    };
    for axis in s.order {
        let (var, base, index) = match axis {
            Axis::X => (quote!(wx), quote!(origin.x), 0),
            Axis::Y => (
                quote!(wy),
                if s.project_input_to_floor {
                    quote!(ctx.heightmap(wx, wz))
                } else {
                    quote!(origin.y)
                },
                1,
            ),
            Axis::Z => (quote!(wz), quote!(origin.z), 2),
        };
        let coord = coord_of(s, axis);
        if matches!(coord, Coord::Offset(0)) && !(axis == Axis::Y && s.project_input_to_floor) {
            continue;
        }
        let mut reads = coord_reads(coord);
        if axis == Axis::Y && s.project_input_to_floor {
            reads[0] = true;
            reads[2] = true;
        }
        for (i, read) in reads.into_iter().enumerate() {
            if read {
                bind(i, &mut defined, &mut prelude);
            }
        }
        defined[index] = true;
        let value = match coord {
            Coord::Offset(n) => quote!(#base + #n),
            Coord::Expr(e) => {
                let value = if let Some(v) = e.as_const() {
                    let v = v.round() as i32;
                    quote!(#v)
                } else {
                    let value = molang::emit(origin_doc, e, &env)?;
                    quote!(scatter::coord(#value))
                };
                quote!(#base + #value)
            }
            Coord::Dist {
                kind,
                extent,
                step_size,
                grid_offset,
            } => {
                let a = int_expr(origin_doc, &env, &extent[0])?;
                let b = int_expr(origin_doc, &env, &extent[1])?;
                // Bind the extent first: it may query `ctx` while the sample borrows `ctx.rng`.
                let mut grid = |sampler: TokenStream| {
                    grids_left -= 1;
                    if grids_left == 0 {
                        quote!(#sampler.0)
                    } else {
                        quote!({
                            let (offset, wraps) = #sampler;
                            grid = wraps;
                            offset
                        })
                    }
                };
                let sample = match kind {
                    DistKind::Uniform => quote!(scatter::uniform(ctx.rng, lo, hi)),
                    DistKind::Triangle => quote!(scatter::triangle(ctx.rng, lo, hi)),
                    DistKind::Gaussian => quote!(scatter::gaussian(ctx.rng, lo, hi)),
                    DistKind::InverseGaussian => quote!(scatter::inverse_gaussian(ctx.rng, lo, hi)),
                    DistKind::FixedGrid => {
                        grid(quote!(scatter::fixed_grid(lo, hi, #step_size, #grid_offset, grid)))
                    }
                    DistKind::JitteredGrid => grid(
                        quote!(scatter::jittered_grid(ctx.rng, lo, hi, #step_size, #grid_offset, grid)),
                    ),
                };
                quote!({ let lo = #a; let hi = #b; #base + #sample })
            }
        };
        steps.push(quote!(let #var = #value;));
    }
    for i in 0..3 {
        bind(i, &mut defined, &mut prelude);
    }

    let iterations = match s.iterations.as_const() {
        Some(n) => {
            let n = n.floor() as i32;
            quote!(#n)
        }
        None => {
            let e = molang::emit(origin_doc, &s.iterations, &env)?;
            if s.iterations.uses_random() {
                // A drawn count does not shift the positions: every basalt
                // pillar of 92 BDS chunks hangs where they start at the first
                // draw. **unmeasured**: the random the count comes from.
                // In parentheses: `0..{ }` would take the block for the loop's body.
                quote!(({
                    let mut other = BedrockRandom::new(!ctx.rng.clone().next_u32());
                    let ctx = &mut Ctx {
                        world: &mut *ctx.world,
                        rng: &mut other,
                        noise: ctx.noise,
                        seed: ctx.seed,
                    };
                    (#e).floor() as i32
                }))
            } else {
                quote!((#e).floor() as i32)
            }
        }
    };
    let (loop_var, grid_start) = match grids {
        0 => (quote!(_), quote!()),
        1 => (quote!(grid), quote!()),
        _ => (quote!(i), quote!(let mut grid: i32 = i;)),
    };
    let place = place(quote!(BlockPos::new(wx, wy, wz)));
    Ok(quote! {{
        #chance
        let mut last = None;
        for #loop_var in 0..#iterations {
            #grid_start
            #(#prelude)*
            #(#steps)*
            if let Some(p) = #place {
                last = Some(p);
            }
        }
        last
    }})
}

fn coord_of(s: &Scatter, axis: Axis) -> &Coord {
    match axis {
        Axis::X => &s.coords[0],
        Axis::Y => &s.coords[1],
        Axis::Z => &s.coords[2],
    }
}

/// Which of `variable.worldx/worldy/worldz` a coordinate's value reads.
fn coord_reads(coord: &Coord) -> [bool; 3] {
    let exprs: Vec<&molang::Expr> = match coord {
        Coord::Offset(_) => Vec::new(),
        Coord::Expr(e) => vec![e],
        Coord::Dist { extent, .. } => extent.iter().collect(),
    };
    [Var::WorldX, Var::WorldY, Var::WorldZ].map(|v| exprs.iter().any(|e| e.reads(v)))
}

#[cfg(test)]
#[path = "scatter_tests.rs"]
mod tests;
