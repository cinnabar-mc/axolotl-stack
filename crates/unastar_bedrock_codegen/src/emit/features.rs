//! JSON features: one `f_*` function per shipped feature.
//!
//! Composition types are compiled inline (their children become direct calls):
//! - `scatter_feature`: an unrolled scatter loop (see [`super::scatter`]);
//! - `aggregate_feature`: every child at the same input; it succeeds when any
//!   child placed, with the last success's position; `early_out`
//!   `first_failure` stops only when the first child places nothing,
//!   `first_success` at the first that places something;
//! - `sequence_feature`: each child receives the last successful child's
//!   position;
//! - `weighted_random_feature`: one child picked by weight;
//! - `search_feature`: sweeps `search_volume` along `search_axis` (outer loop;
//!   the earliest of the two other axes is the innermost) and stops at the
//!   first placement;
//! - `snap_to_surface_feature`: walks from the input through open blocks
//!   towards the floor/ceiling for up to `vertical_search_range` blocks;
//! - `surface_relative_threshold_feature`: places only at least
//!   `minimum_distance_below_surface` blocks below the column's top solid
//!   block. Water does not count as surface: in the natural seed-12345 world
//!   none of 124 underwater magma blocks lies on the ocean floor (they fill
//!   underground water at y 0..47), while a water-inclusive surface put 155
//!   of ours at the sea-floor top.
//!
//! Block-placing types call `features::<type>::place(ctx, pos, &PARAMS)`
//! with a `static` parameter literal; `single_block_feature` is compiled
//! inline (its checks are a handful of compiled block tests).
//!
//! # Attachment (`may_attach_to`)
//! As the Bedrock Wiki documents it
//! (<https://wiki.bedrock.dev/world-generation/feature-types>): `top` and
//! `bottom` must always match, and `min_sides_must_attach` counts the four
//! sides only. Without it every listed side must match: `creaking_heart_feature`
//! lists six pale oak logs and no minimum, and natural hearts are always
//! enclosed by logs. `auto_rotate` turns the block towards the side it
//! attached to and is on unless the feature says `false`, as every shipped
//! feature that must not turn does.

use super::survival::{Survival, classify};
use super::{Emitter, feature_fn, scatter};
use crate::blocks::IdSet;
use crate::error::{Error, Result};
use crate::ir::{self, Feature, Obj, Scatter, block, block_set, int, num};
use proc_macro2::TokenStream;
use quote::quote;
use serde_json::Value;

pub mod complex;

pub fn emit_all(em: &mut Emitter<'_>) -> Result<TokenStream> {
    let ids: Vec<String> = em
        .compiled
        .iter()
        .filter(|id| em.model.features.contains_key(*id))
        .cloned()
        .collect();
    let mut fns = Vec::new();
    for id in ids {
        let feature = em.model.features[&id].clone();
        let body = emit_feature(em, &feature)?;
        let name = feature_fn(&id);
        let doc = format!(
            " `{}` (`{}`) from `{}`.",
            feature.identifier, feature.kind, feature.source
        );
        fns.push(quote! {
            #[doc = #doc]
            #[inline(never)]
            pub fn #name<W: BlockWorld>(ctx: &mut Ctx<'_, W>, pos: BlockPos) -> Option<BlockPos> {
                #[inline(always)]
                #[allow(unused_variables)]
                fn place<W: BlockWorld>(ctx: &mut Ctx<'_, W>, pos: BlockPos) -> Option<BlockPos> {
                    #body
                }
                let output = place(ctx, pos);
                ctx.report(#id, output)
            }
        });
    }
    let index = index(em);
    Ok(quote!(#(#fns)* #index))
}

/// `FEATURES` and `place_feature`: the compiled features by identifier.
fn index(em: &Emitter<'_>) -> TokenStream {
    let ids: Vec<&String> = em.compiled.iter().collect();
    let count = ids.len();
    let arms = ids.iter().map(|id| {
        let call = em.call(id, quote!(pos));
        quote!(#id => #call,)
    });
    quote! {
        /// Identifiers of every compiled feature, sorted.
        pub static FEATURES: [&str; #count] = [#(#ids),*];
        /// Place the feature `identifier` at `pos`; `None` when it placed nothing.
        pub fn place_feature<W: BlockWorld>(
            identifier: &str,
            ctx: &mut Ctx<'_, W>,
            pos: BlockPos,
        ) -> Result<Option<BlockPos>, UnknownIdentifier> {
            Ok(match identifier {
                #(#arms)*
                _ => return Err(UnknownIdentifier),
            })
        }
    }
}

fn emit_feature(em: &mut Emitter<'_>, f: &Feature) -> Result<TokenStream> {
    let origin = f.source.as_str();
    let o = Obj::new(origin, &f.body)?;
    o.ignore(&["description"]);
    let body = match f.kind.as_str() {
        "minecraft:scatter_feature" => scatter_feature(em, &o)?,
        "minecraft:aggregate_feature" => aggregate(em, &o)?,
        "minecraft:sequence_feature" => sequence(em, &o)?,
        "minecraft:weighted_random_feature" => weighted_random(em, &o)?,
        "minecraft:search_feature" => search(em, &o)?,
        "minecraft:snap_to_surface_feature" => snap_to_surface(em, &o)?,
        "minecraft:surface_relative_threshold_feature" => surface_relative_threshold(em, &o)?,
        "minecraft:single_block_feature" => single_block(em, &o)?,
        "minecraft:ore_feature" => ore(em, &o)?,
        other => complex::emit(em, other, &o)?,
    };
    o.finish()?;
    Ok(body)
}

fn scatter_feature(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let target = o.str("places_feature")?.to_owned();
    // Newer documents nest the scatter keys under `distribution`.
    let s: Scatter = match o.opt("distribution") {
        Some(d) => {
            let d = Obj::new(o.origin, d)?;
            let s = Scatter::parse_keys(&d)?;
            d.finish()?;
            s
        }
        None => Scatter::parse_keys(o)?,
    };
    let call = |p: TokenStream| em.call(&target, p);
    // A placed `scatter_feature` consumes one draw of the feature random right
    // after its chance roll, whether or not it passed, and before any
    // position (feature rules do not). Measured: the first dark oaks of
    // natural seed-12345 BDS roofed forests reproduce their height and branch
    // ring only with this draw, and their failed 1-in-6 vine roll rules out
    // a draw before the roll (see "Roofed forest draw order" in the codegen
    // README).
    let body = scatter::emit(em, o.origin, &s, quote!(ctx.rng.next_u32();), call)?;
    let origin = if s.project_input_to_floor {
        quote!(ctx.floor_under(pos))
    } else {
        quote!(pos)
    };
    Ok(quote!(let origin = #origin; #body))
}

fn children(o: &Obj<'_>) -> Result<Vec<String>> {
    o.array("features")?
        .iter()
        .map(|v| {
            v.as_str().map(str::to_owned).ok_or_else(|| {
                Error::data(o.origin, format!("feature list entry is not a string: {v}"))
            })
        })
        .collect()
}

/// Aggregate results: the aggregate succeeds when any child placed, with the
/// last successful child's position. `first_failure` stops at a failing
/// child only while nothing has placed yet, i.e. when the first child fails,
/// so a tree whose optional beehive roll fails still succeeds and still gets
/// its leaf litter (see "Roofed forest draw order" in the codegen README).
fn aggregate(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let kids = children(o)?;
    let calls: Vec<TokenStream> = kids.iter().map(|k| em.call(k, quote!(pos))).collect();
    let Some((first, rest)) = calls.split_first() else {
        return Err(Error::data(o.origin, "aggregate_feature without features"));
    };
    Ok(match o.str_or("early_out", "none")? {
        "first_failure" if rest.is_empty() => quote!(#first),
        "first_failure" => quote! {
            let mut last = #first?;
            #( if let Some(p) = #rest { last = p; } )*
            Some(last)
        },
        "first_success" => quote! {
            #( if let Some(p) = #calls { return Some(p); } )*
            None
        },
        // Every child runs; the result is the last successful output.
        "none" => quote! {
            let mut last = None;
            #( if let Some(p) = #calls { last = Some(p); } )*
            last
        },
        other => {
            return Err(Error::data(
                o.origin,
                format!("unknown early_out {other:?}"),
            ));
        }
    })
}

/// Like an aggregate without `early_out`, but each child receives the last
/// successful child's position (the input until one places).
fn sequence(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let kids = children(o)?;
    let calls: Vec<TokenStream> = kids.iter().map(|k| em.call(k, quote!(at))).collect();
    let Some((last, init)) = calls.split_last() else {
        return Err(Error::data(o.origin, "sequence_feature without features"));
    };
    if init.is_empty() {
        return Ok(quote!(let at = pos; #last));
    }
    Ok(quote! {
        let mut at = pos;
        let mut placed = None;
        #( if let Some(p) = #init { at = p; placed = Some(p); } )*
        #last.or(placed)
    })
}

fn weighted_random(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let mut entries = Vec::new();
    for item in o.array("features")? {
        let pair = item.as_array().filter(|p| p.len() == 2);
        let (Some(id), Some(weight)) = (
            pair.and_then(|p| p[0].as_str()),
            pair.map(|p| num(o.origin, "weight", &p[1])).transpose()?,
        ) else {
            return Err(Error::data(
                o.origin,
                format!("weighted entry must be [feature, weight]: {item}"),
            ));
        };
        entries.push((id.to_owned(), weight));
    }
    let total: f32 = entries.iter().map(|(_, w)| w).sum();
    if entries.is_empty() || total <= 0.0 {
        return Err(Error::data(
            o.origin,
            "weighted_random_feature with no positive weight",
        ));
    }
    let integral = entries.iter().all(|(_, w)| w.fract() == 0.0);
    let mut arms = Vec::new();
    let mut acc = 0.0f32;
    for (id, w) in &entries {
        acc += w;
        let call = em.call(id, quote!(pos));
        if integral {
            let bound = acc as i32;
            arms.push(quote!(if r < #bound { return #call; }));
        } else {
            arms.push(quote!(if r < #acc { return #call; }));
        }
    }
    let draw = if integral {
        let t = total as i32;
        quote!(let r = ctx.rng.next_int(#t);)
    } else {
        quote!(let r = ctx.rng.next_float() * #total;)
    };
    Ok(quote!( #draw #(#arms)* None ))
}

fn vec3(o: &Obj<'_>, v: &Value) -> Result<[i32; 3]> {
    match v.as_array().map(Vec::as_slice) {
        Some([x, y, z]) => Ok([
            int(o.origin, "x", x)?,
            int(o.origin, "y", y)?,
            int(o.origin, "z", z)?,
        ]),
        _ => Err(Error::data(o.origin, format!("expected [x, y, z]: {v}"))),
    }
}

fn search(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let target = o.str("places_feature")?.to_owned();
    let volume = Obj::new(o.origin, o.req("search_volume")?)?;
    let min = vec3(o, volume.req("min")?)?;
    let max = vec3(o, volume.req("max")?)?;
    volume.finish()?;
    let required = o.i32_or("required_successes", 1)?;
    if required != 1 {
        // More successes need a dry run of the whole volume before anything is
        // placed; every shipped search asks for one.
        return Err(Error::data(
            o.origin,
            format!("required_successes {required} is not supported"),
        ));
    }
    let axis = o.str("search_axis")?;
    let (axis_index, positive) = match axis {
        "+x" => (0, true),
        "-x" => (0, false),
        "+y" => (1, true),
        "-y" => (1, false),
        "+z" => (2, true),
        "-z" => (2, false),
        other => {
            return Err(Error::data(
                o.origin,
                format!("unknown search_axis {other:?}"),
            ));
        }
    };
    // Loop order: the search axis outermost, the earliest other axis innermost.
    let mut order = vec![axis_index];
    order.extend((0..3).rev().filter(|a| *a != axis_index));
    let vars = [quote!(dx), quote!(dy), quote!(dz)];
    let call = em.call(&target, quote!(pos.offset(dx, dy, dz)));
    let mut body = quote!(if let Some(p) = #call { return Some(p); });
    for &a in order.iter().rev() {
        let (lo, hi) = (min[a], max[a]);
        let var = &vars[a];
        let range = if a == axis_index && !positive {
            quote!((#lo..=#hi).rev())
        } else {
            quote!(#lo..=#hi)
        };
        body = quote!(for #var in #range { #body });
    }
    Ok(quote!(#body None))
}

fn snap_to_surface(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let target = o.str("feature_to_snap")?.to_owned();
    let range = o.i32("vertical_search_range")?;
    let surface = o.str("surface")?;
    let allow_air = o.bool_or("allow_air_placement", true)?;
    let allow_water = o.bool_or("allow_underwater_placement", false)?;
    let embed = o.bool_or("embed_in_surface", false)?;
    let allowed = o
        .opt("allowed_surface_blocks")
        .map(|v| block_set(&em.model.palette, o.origin, v))
        .transpose()?;
    let palette = &em.model.palette;
    let solid = palette.ids_where(|f| f.solid);
    let water = palette.all_states(o.origin, &["minecraft:water", "minecraft:flowing_water"])?;
    let air = palette.all_states(o.origin, &["minecraft:air"])?;
    let mut open = IdSet::default();
    if allow_air {
        open = open.union(&air);
    }
    if allow_water {
        open = open.union(&water);
    }
    let is_open = em.matches(quote!(at), &open);
    let surface_set = allowed.unwrap_or(solid);
    let is_surface = em.matches(quote!(support), &surface_set);
    let call = em.call(&target, quote!(snapped));
    // `step`: walking direction; `support`: -1 floor (support below), +1 ceiling.
    // The walk starts at the input and stays inside open blocks: an input
    // embedded in rock places nothing instead of snapping through the rock
    // onto a nearby cave or ocean floor. Searching through solid blocks (and
    // also away from the surface) doubled lush-cave decoration and put
    // underground magma on open ocean floors; see the codegen README.
    let scan = |step: i32, support: i32| -> TokenStream {
        let embed_offset = if embed { support } else { 0 };
        quote! {{
            let mut found = None;
            for k in 0..#range {
                let y = pos.y + #step * k;
                let at = ctx.get(BlockPos::new(pos.x, y, pos.z));
                if !(#is_open) {
                    break;
                }
                let support = ctx.get(BlockPos::new(pos.x, y + #support, pos.z));
                if #is_surface {
                    found = Some(BlockPos::new(pos.x, y + #embed_offset, pos.z));
                    break;
                }
            }
            found
        }}
    };
    let found = match surface {
        "floor" => scan(-1, -1),
        "ceiling" => scan(1, 1),
        // A random one of the two horizontal surfaces: of 400 small dripstones BDS put
        // 192 on the floor and 208 under the ceiling.
        "random_horizontal" => {
            let (floor, ceiling) = (scan(-1, -1), scan(1, 1));
            quote!(if ctx.rng.next_bool() { #floor } else { #ceiling })
        }
        other => {
            return Err(Error::data(
                o.origin,
                format!("unknown snap surface {other:?}"),
            ));
        }
    };
    Ok(quote! {
        let found: Option<BlockPos> = #found;
        let snapped = found?;
        #call
    })
}

fn surface_relative_threshold(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let target = o.str("feature_to_place")?.to_owned();
    let min = o.i32("minimum_distance_below_surface")?;
    let call = em.call(&target, quote!(pos));
    Ok(quote! {
        let surface = ctx.above_top_solid(pos.x, pos.z) - 1;
        if surface - pos.y < #min { return None; }
        #call
    })
}

/// Placement candidates of `places_block`: one block or a weighted list.
fn placed_blocks(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<Vec<(u32, i32)>> {
    let palette = &em.model.palette;
    let v = o.req("places_block")?;
    match v {
        Value::Array(items) => items
            .iter()
            .map(|item| {
                let e = Obj::new(o.origin, item)?;
                let id = block(palette, o.origin, e.req("block")?)?;
                let w = e.i32("weight")?;
                e.finish()?;
                Ok((id, w))
            })
            .collect(),
        single => Ok(vec![(block(palette, o.origin, single)?, 1)]),
    }
}

fn single_block(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let origin = o.origin;
    let candidates = placed_blocks(em, o)?;
    let enforce = o.bool_or("enforce_survivability_rules", false)?
        | o.bool_or("enforce_placement_rules", false)?;
    let randomize = o.bool_or("randomize_rotation", false)?;
    let may_replace = o
        .opt("may_replace")
        .map(|v| block_set(&em.model.palette, origin, v))
        .transpose()?;

    let mut checks = Vec::new();
    // Without a list a block that keeps to its placement rules wants a free place.
    if may_replace.is_none() && o.bool_or("enforce_placement_rules", false)? {
        checks.push(quote!(if !bb::air(ctx.get(pos)) {
            return None;
        }));
    }
    if let Some(set) = &may_replace {
        let test = em.matches(quote!(ctx.get(pos)), set);
        checks.push(quote!(if !#test { return None; }));
    }
    let mut turns = false;
    if let Some(att) = o.opt("may_attach_to") {
        let att = Attachment::parse(em, origin, att)?;
        turns = att.auto_rotate;
        checks.push(att.checks(em));
    }
    if let Some(att) = o.opt("may_not_attach_to") {
        for ((dx, dy, dz), set) in &unwanted_neighbours(em, origin, att)? {
            let t = em.matches(quote!(ctx.get(pos.offset(#dx, #dy, #dz))), set);
            checks.push(quote!(if #t { return None; }));
        }
    }
    if turns && randomize {
        return Err(Error::data(
            origin,
            "auto_rotate together with randomize_rotation is not supported",
        ));
    }

    // Choose the block (weighted) and, if requested, a random rotation.
    let mut pick = Vec::new();
    let total: i32 = candidates.iter().map(|(_, w)| *w).sum();
    let mut acc = 0;
    let palette = &em.model.palette;
    let mut survival_checks = Vec::new();
    for (i, (id, w)) in candidates.iter().enumerate() {
        acc += w;
        let variants = if randomize {
            rotations(palette, *id)
        } else if turns {
            facings(palette, origin, *id)?
        } else {
            vec![*id]
        };
        let consts: Vec<TokenStream> = variants.iter().map(|v| em.block(*v)).collect();
        let n = consts.len() as i32;
        let value = if n == 1 {
            let c = &consts[0];
            quote!(#c)
        } else {
            let arms = consts.iter().enumerate().map(|(k, c)| {
                let k = k as i32;
                quote!(#k => #c,)
            });
            let variant = if turns {
                quote!(facing)
            } else {
                quote!(ctx.rng.next_int(#n))
            };
            quote!(match #variant { #(#arms)* _ => unreachable!() })
        };
        let last = i + 1 == candidates.len();
        pick.push(if last {
            quote!({ #value })
        } else {
            quote!(if r < #acc { #value } else)
        });
        if enforce {
            let survival = classify(palette, origin, *id)?;
            survival_checks.push(survival);
        }
    }
    // All candidates of one feature share a survival class in vanilla data;
    // a feature mixing classes would need per-candidate checks.
    if let Some(first) = survival_checks.first()
        && survival_checks.iter().any(|s| s != first)
    {
        return Err(Error::data(
            origin,
            "places_block candidates with different survival rules",
        ));
    }
    match survival_checks.first() {
        Some(Survival::Below(set)) => {
            let t = em.matches(quote!(ctx.get(pos.below())), set);
            checks.push(quote!(if !#t { return None; }));
        }
        Some(Survival::Above(set)) => {
            let t = em.matches(quote!(ctx.get(pos.above())), set);
            checks.push(quote!(if !#t { return None; }));
        }
        Some(Survival::Any) | None => {}
    }
    let draw = if candidates.len() > 1 {
        quote!(let r = ctx.rng.next_int(#total);)
    } else {
        quote!()
    };
    // A single block feature fails when the block is already there.
    let replaces_itself = match &may_replace {
        Some(set) => candidates.iter().any(|(id, _)| set.contains(*id)),
        None => true,
    };
    let changes = if replaces_itself {
        quote!(ctx.get(pos) != block &&)
    } else {
        quote!()
    };
    // BDS completes a plant of two blocks whose lower one is placed.
    let upper = candidates
        .iter()
        .map(|(id, _)| upper_half(palette, origin, *id))
        .collect::<Result<Vec<_>>>()?;
    let upper = match upper.as_slice() {
        [Some(upper)] => {
            let upper = em.block(*upper);
            quote!(if bb::air(ctx.get(pos.above())) { ctx.set(pos.above(), #upper); })
        }
        halves if halves.iter().all(Option::is_none) => quote!(),
        _ => {
            return Err(Error::data(
                origin,
                "places_block with several blocks, one of them the lower half of a plant",
            ));
        }
    };
    Ok(quote! {
        #(#checks)*
        #draw
        let block = #(#pick)*;
        if #changes ctx.set(pos, block) { #upper Some(pos) } else { None }
    })
}

/// The upper half of a two block plant whose lower half `id` is.
fn upper_half(palette: &crate::blocks::BlockPalette, origin: &str, id: u32) -> Result<Option<u32>> {
    const HALF: &str = "upper_block_bit";
    let upper = match palette
        .describe(id)
        .and_then(|(_, _, state)| state.get(HALF))
    {
        Some(crate::blocks::StateValue::Int(0)) => crate::blocks::StateValue::Int(1),
        _ => return Ok(None),
    };
    complex::with_state(palette, origin, id, HALF, &upper).map(Some)
}

/// Offsets of the horizontal neighbours in the order of the `direction` state
/// (0 south, 1 west, 2 north, 3 east).
const HORIZONTAL: [(&str, (i32, i32, i32)); 4] = [
    ("south", (0, 0, 1)),
    ("west", (-1, 0, 0)),
    ("north", (0, 0, -1)),
    ("east", (1, 0, 0)),
];

/// A parsed `may_attach_to`.
struct Attachment {
    top: Option<IdSet>,
    bottom: Option<IdSet>,
    /// `(index into HORIZONTAL, neighbours that count)`.
    sides: Vec<(usize, IdSet)>,
    /// How many of `sides` must match.
    required: i32,
    auto_rotate: bool,
}

impl Attachment {
    fn parse(em: &Emitter<'_>, origin: &str, v: &Value) -> Result<Self> {
        let o = Obj::new(origin, v)?;
        let set = |key| {
            o.opt(key)
                .map(|v| block_set(&em.model.palette, origin, v))
                .transpose()
        };
        // The most specific key of a face decides.
        let all = set("all")?;
        let any_side = set("sides")?.or_else(|| all.clone());
        let mut sides = Vec::new();
        for (i, (key, _)) in HORIZONTAL.iter().enumerate() {
            if let Some(blocks) = set(*key)?.or_else(|| any_side.clone()) {
                sides.push((i, blocks));
            }
        }
        let top = set("top")?.or_else(|| all.clone());
        let bottom = set("bottom")?.or(all);
        let listed = sides.len() as i32;
        let required = o.i32_or("min_sides_must_attach", listed)?.min(listed);
        // Turning is only known for a block that may lean on any side alike.
        let alike = listed == 4 && sides.windows(2).all(|w| w[0].1 == w[1].1);
        let auto_rotate = o.bool_or("auto_rotate", true)? && listed != 0;
        if auto_rotate && !alike {
            return Err(Error::data(
                origin,
                "auto_rotate with different sides is not supported",
            ));
        }
        o.finish()?;
        Ok(Self {
            top,
            bottom,
            sides,
            required,
            auto_rotate,
        })
    }

    /// Statements returning `None` unless the block may attach at `pos`; with
    /// `auto_rotate` they leave `facing`, the first matching side.
    fn checks(&self, em: &Emitter<'_>) -> TokenStream {
        let mut out = TokenStream::new();
        for (dy, set) in [(1i32, &self.top), (-1, &self.bottom)] {
            if let Some(set) = set {
                let t = em.matches(quote!(ctx.get(pos.offset(0, #dy, 0))), set);
                out.extend(quote!(if !#t { return None; }));
            }
        }
        if self.required <= 0 && !self.auto_rotate {
            return out;
        }
        let tests = self.sides.iter().map(|(i, set)| {
            let (dx, dy, dz) = HORIZONTAL[*i].1;
            let t = em.matches(quote!(ctx.get(pos.offset(#dx, #dy, #dz))), set);
            let face = if self.auto_rotate {
                let i = *i as i32;
                quote!(if attached == 0 { facing = #i; })
            } else {
                quote!()
            };
            quote!(if #t { #face attached += 1; })
        });
        let facing = if self.auto_rotate {
            quote!(let mut facing = 0i32;)
        } else {
            quote!()
        };
        let required = self.required;
        out.extend(quote! {
            let mut attached = 0i32;
            #facing
            #(#tests)*
            if attached < #required { return None; }
        });
        out
    }
}

/// `may_not_attach_to`: every neighbour that forbids the block, with its offset.
#[allow(clippy::type_complexity)]
fn unwanted_neighbours(
    em: &Emitter<'_>,
    origin: &str,
    v: &Value,
) -> Result<Vec<((i32, i32, i32), IdSet)>> {
    let o = Obj::new(origin, v)?;
    let sides = HORIZONTAL.map(|(_, offset)| offset);
    let mut faces: Vec<(&'static str, Vec<(i32, i32, i32)>)> = HORIZONTAL
        .iter()
        .map(|(key, offset)| (*key, vec![*offset]))
        .collect();
    faces.push(("top", vec![(0, 1, 0)]));
    faces.push(("bottom", vec![(0, -1, 0)]));
    faces.push(("sides", sides.to_vec()));
    let mut all = sides.to_vec();
    all.extend([(0, 1, 0), (0, -1, 0)]);
    faces.push(("all", all));
    faces.push((
        "diagonal",
        vec![(1, 0, 1), (1, 0, -1), (-1, 0, 1), (-1, 0, -1)],
    ));
    let mut out = Vec::new();
    for (key, offsets) in faces {
        if let Some(v) = o.opt(key) {
            let set = block_set(&em.model.palette, origin, v)?;
            out.extend(offsets.into_iter().map(|offset| (offset, set.clone())));
        }
    }
    o.finish()?;
    Ok(out)
}

/// The states of `id` that face each side in [`HORIZONTAL`] order, or `id`
/// alone when the block has no rotation.
///
/// BDS names the side the block hangs on: a cocoa pod placed on the north side
/// of a log has `direction` 0, the log being south of it
/// (`crates/unastar/src/server/game/testdata/bds-placements-crops.json`). No
/// other shipped feature turns a block, so any other rotation state is an error
/// until it is measured.
fn facings(palette: &crate::blocks::BlockPalette, origin: &str, id: u32) -> Result<Vec<u32>> {
    let Some((name, _, state)) = palette.describe(id) else {
        return Ok(vec![id]);
    };
    if !state.contains_key("direction") {
        return if rotations(palette, id).len() == 1 {
            Ok(vec![id])
        } else {
            Err(Error::data(
                origin,
                format!("auto_rotate is not measured for {name}"),
            ))
        };
    }
    (0..HORIZONTAL.len() as i32)
        .map(|side| {
            let side = crate::blocks::StateValue::Int(side);
            complex::with_state(palette, origin, id, "direction", &side)
        })
        .collect()
}

/// Every horizontal rotation of a state (`direction`, `minecraft:cardinal_direction`,
/// `facing_direction` 2..=5), other properties unchanged.
fn rotations(palette: &crate::blocks::BlockPalette, id: u32) -> Vec<u32> {
    let Some((name, _, state)) = palette.describe(id) else {
        return vec![id];
    };
    let key = [
        "direction",
        "minecraft:cardinal_direction",
        "facing_direction",
    ]
    .into_iter()
    .find(|k| state.contains_key(*k));
    let Some(key) = key else {
        return vec![id];
    };
    let mut out: Vec<u32> = palette
        .states_of(name)
        .into_iter()
        .flatten()
        .filter(|(_, s)| {
            s.iter().all(|(k, v)| k == key || state.get(k) == Some(v))
                && !(key == "facing_direction"
                    && matches!(s.get(key), Some(crate::blocks::StateValue::Int(0 | 1))))
        })
        .map(|(i, _)| i)
        .collect();
    out.sort_unstable();
    out
}

fn ore(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let origin = o.origin;
    let count = o.i32("count")?;
    let discard = o.f32_or("discard_chance_on_air_exposure", 0.0)?;
    let mut rules = Vec::new();
    for r in o.array("replace_rules")? {
        let r = Obj::new(origin, r)?;
        let places = block(&em.model.palette, origin, r.req("places_block")?)?;
        let may = r
            .opt("may_replace")
            .map(|v| block_set(&em.model.palette, origin, v))
            .transpose()?;
        r.finish()?;
        let places = em.block(places);
        let test = match &may {
            Some(set) => em.matches(quote!(b), set),
            // Without may_replace every block may be replaced.
            None => quote!(true),
        };
        rules.push(quote!(if #test { return Some(#places); }));
    }
    let air = em.model.palette.all_states(origin, &["minecraft:air"])?;
    let is_air = em.matches(quote!(b), &air);
    Ok(quote! {
        fn replace(b: u32) -> Option<u32> {
            #(#rules)*
            None
        }
        fn is_air(b: u32) -> bool { #is_air }
        features::ore::place(ctx, pos, #count, #discard, replace, is_air)
    })
}

/// Parse helper shared by complex emitters: an `IntRange` literal.
pub fn range_tokens(origin: &str, v: &Value) -> Result<TokenStream> {
    let r = ir::int_range(origin, v)?;
    let (a, b) = (r.min, r.max);
    Ok(quote!(features::IntRange { min: #a, max: #b }))
}

#[cfg(test)]
#[path = "features_tests.rs"]
mod tests;
