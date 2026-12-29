//! `minecraft:structure_template_feature`: places a structure template
//! (compiled into `STRUCTURE_TEMPLATES` by [`crate::structures`]) after
//! checking its constraints. Keys: `structure_name`, `adjustment_radius`
//! (0..=16), `facing_direction` (`random` by default), `ground_level`
//! (clamped to the template height), `rotate_around_center`, `constraints`
//! (`grounded`, `unburied`, `leveled.max_steepness` (default 2),
//! `block_intersection` with `block_allowlist`/`block_whitelist` and
//! `only_check_intersection_for_motion_blocking_blocks`).

use crate::emit::Emitter;
use crate::error::{Error, Result};
use crate::ir::{self, Obj};
use proc_macro2::TokenStream;
use quote::quote;
use serde_json::Value;

/// An empty constraint object (`"unburied": {}`).
fn empty_object(origin: &str, v: &Value, schema: ir::Schema) -> Result<()> {
    Obj::new(origin, v)?.finish_for(schema)
}

/// Resolved constraints shared by emitted and runtime template placements.
pub struct TemplateFeature {
    pub template: u16,
    pub radius: i32,
    pub ground_level: i32,
    pub facing: Option<u8>,
    pub around: bool,
    pub grounded: bool,
    pub unburied: bool,
    pub leveled: Option<i32>,
    pub intersection: Option<(crate::blocks::IdSet, bool)>,
}

/// Bind template references and block tests once, before any placement.
pub fn from_pack(model: &crate::model::Model, o: &Obj<'_>) -> Result<TemplateFeature> {
    parse(model, o, ir::Schema::Runtime)
}

fn parse(model: &crate::model::Model, o: &Obj<'_>, schema: ir::Schema) -> Result<TemplateFeature> {
    let origin = o.origin;

    let name = o.str("structure_name")?;
    let template_index = model.structures.named_template(name).ok_or_else(|| {
        Error::data(
            origin,
            format!("structure template {name:?} was not loaded"),
        )
    })?;
    let height = model.structures.templates[template_index].size[1];
    let template = u16::try_from(template_index)
        .map_err(|_| Error::data(origin, "template index overflow"))?;
    let radius = o.i32_or("adjustment_radius", 0)?;
    if !(0..=16).contains(&radius) {
        return Err(Error::data(
            origin,
            format!("adjustment_radius {radius} outside 0..=16"),
        ));
    }
    // Quarter turns clockwise from the template's own orientation (north).
    let facing = match o.opt("facing_direction") {
        None => None,
        Some(v) => match v.as_str() {
            Some("random") => None,
            Some("north") => Some(0),
            Some("east") => Some(1),
            Some("south") => Some(2),
            Some("west") => Some(3),
            _ => return Err(Error::data(origin, format!("facing_direction {v}"))),
        },
    };
    let ground_level = o.i32_or("ground_level", 0)?;
    if ground_level < 0 {
        return Err(Error::data(
            origin,
            format!("ground_level {ground_level} is negative"),
        ));
    }
    // Values above the template height are clamped (Mojang docs).
    let ground_level = ground_level.min(height - 1);
    let around = o.bool_or("rotate_around_center", false)?;

    let mut grounded = false;
    let mut unburied = false;
    let mut leveled = None;
    let mut intersection = None;
    if let Some(c) = o.opt("constraints") {
        let c = Obj::new(origin, c)?;
        if let Some(v) = c.opt("grounded") {
            empty_object(origin, v, schema)?;
            grounded = true;
        }
        if let Some(v) = c.opt("unburied") {
            empty_object(origin, v, schema)?;
            unburied = true;
        }
        if let Some(v) = c.opt("leveled") {
            let l = Obj::new(origin, v)?;
            let steepness = l.i32_or("max_steepness", 2)?;
            l.finish_for(schema)?;
            if steepness < 0 {
                return Err(Error::data(
                    origin,
                    format!("max_steepness {steepness} is negative"),
                ));
            }
            leveled = Some(steepness);
        }
        if let Some(v) = c.opt("block_intersection") {
            let b = Obj::new(origin, v)?;
            let list = match (b.opt("block_allowlist"), b.opt("block_whitelist")) {
                (Some(list), None) | (None, Some(list)) => list,
                _ => {
                    return Err(Error::data(
                        origin,
                        "block_intersection needs exactly one of block_allowlist/block_whitelist",
                    ));
                }
            };
            let set = ir::block_set(&model.palette, origin, list)?;
            let motion = b.bool_or("only_check_intersection_for_motion_blocking_blocks", false)?;
            b.finish_for(schema)?;
            intersection = Some((set, motion));
        }
        c.finish_for(schema)?;
    }
    Ok(TemplateFeature {
        template,
        radius,
        ground_level,
        facing,
        around,
        grounded,
        unburied,
        leveled,
        intersection,
    })
}

pub fn emit(em: &mut Emitter<'_>, o: &Obj<'_>) -> Result<TokenStream> {
    let TemplateFeature {
        template,
        radius,
        ground_level,
        facing,
        around,
        grounded,
        unburied,
        leveled,
        intersection,
    } = parse(em.model, o, ir::Schema::Strict)?;
    let facing = match facing {
        Some(r) => quote!(features::structure_template::Facing::Fixed(#r)),
        None => quote!(features::structure_template::Facing::Random),
    };
    let leveled = leveled.map_or(quote!(None), |v| quote!(Some(#v)));
    let mut allowed_fn = quote!();
    let intersection = match intersection {
        Some((set, motion)) => {
            let test = em.matches(quote!(b), &set);
            allowed_fn = quote!(fn allowed(b: u32) -> bool { #test });
            quote!(Some(features::structure_template::Intersection {
                allowed,
                motion_blocking_only: #motion,
            }))
        }
        None => quote!(None),
    };
    Ok(quote!({
        #allowed_fn
        static PARAMS: features::structure_template::Params = features::structure_template::Params {
            template: #template,
            adjustment_radius: #radius,
            ground_level: #ground_level,
            facing: #facing,
            rotate_around_center: #around,
            grounded: #grounded,
            unburied: #unburied,
            leveled: #leveled,
            intersection: #intersection,
        };
        features::structure_template::place(ctx, pos, &PARAMS)
    }))
}
