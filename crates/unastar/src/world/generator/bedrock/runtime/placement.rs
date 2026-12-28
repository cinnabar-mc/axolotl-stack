//! Runtime dispatch for the feature operations bound at startup.

use super::super::features::{ore, structure_template as template};
use super::super::molang_noise::MolangNoise;
use super::super::rng::{BedrockRandom, feature_rule_seed};
use super::super::world::{BlockPos, BlockWorld, Ctx, OUT_OF_BOUNDS};
use super::tables::{EarlyOut, Order, Placement, Tables};
use crate::world::ChunkPos;
use crate::world::block_entity::{BlockEntity, LootTable};
use std::cell::Cell;
use unastar_bedrock_codegen::model::Dimension;
use unastar_bedrock_codegen::structures::{KEEP_LAYER, Template};
use unastar_data::blocks::BlockId;

#[cfg(test)]
thread_local! {
    pub(super) static RULES_STARTED: Cell<usize> = const { Cell::new(0) };
}

impl template::Shape for Template {
    fn size(&self) -> [i32; 3] {
        self.size
    }

    fn blocks(&self, rotation: u8) -> impl Iterator<Item = ([i32; 3], u32)> {
        self.cells.iter().map(move |(cell, entry)| {
            (
                cell.map(i32::from),
                self.palette[*entry as usize].primary[rotation as usize],
            )
        })
    }

    fn stamp<W: BlockWorld>(&self, ctx: &mut Ctx<'_, W>, origin: BlockPos, rotation: u8) {
        let mut actors = self.block_entities.iter().peekable();
        for (i, (cell, entry)) in self.cells.iter().enumerate() {
            let actor = actors.next_if(|a| a.cell == i as u32);
            let p = template::at(origin, cell.map(i32::from), rotation);
            let state = &self.palette[*entry as usize];
            let layer = |id, layer| {
                if id == KEEP_LAYER {
                    ctx.get_layer(p, layer)
                } else {
                    id
                }
            };
            let primary = layer(state.primary[rotation as usize], 0);
            let secondary = layer(state.secondary[rotation as usize], 1);
            if primary == OUT_OF_BOUNDS
                || secondary == OUT_OF_BOUNDS
                || !ctx.set_layers(
                    p,
                    primary,
                    (secondary != BlockId::AIR.0).then_some(secondary),
                )
            {
                continue;
            }
            if let Some(actor) = actor {
                let data = &actor.data;
                let loot = data.loot.as_ref().map(|(path, seed)| {
                    if actor.java_loot {
                        LootTable::Java(path, *seed)
                    } else {
                        LootTable::Bedrock(path, *seed)
                    }
                });
                ctx.world.set_block_entity(BlockEntity::generated(
                    [p.x, p.y, p.z],
                    data.id,
                    &data.fields,
                    loot,
                    data.spawner_entity.as_deref(),
                ));
            }
        }
    }
}

impl Tables {
    /// Run rules in pass order and check the biome at each distributed position.
    pub(super) fn decorate<W: BlockWorld>(
        &self,
        world: &mut W,
        pos: ChunkPos,
        dimension: Dimension,
        seed: i64,
        population: u32,
        present: super::super::BiomeSet,
    ) {
        let origin = BlockPos::new(pos.x * 16, 0, pos.z * 16);
        for rule in &self.rules {
            if rule.dimension != dimension || !present.intersects(&rule.biomes.0) {
                continue;
            }
            #[cfg(test)]
            RULES_STARTED.set(RULES_STARTED.get() + 1);
            let random = feature_rule_seed(population, rule.hash);
            let mut scatter = BedrockRandom::new(random);
            let mut feature = None;
            let mut ctx = Ctx {
                world: &mut *world,
                rng: &mut scatter,
                noise: &MolangNoise,
                seed,
            };
            // Nested distributions share the work limit of the initiating rule.
            let remaining = Cell::new(65_536);
            self.scatter(
                &rule.scatter,
                &mut ctx,
                origin,
                false,
                &remaining,
                |ctx, p| {
                    if !rule.biomes.contains(ctx.biome(p)) {
                        return None;
                    }
                    let mut ctx = Ctx {
                        world: &mut *ctx.world,
                        rng: feature.get_or_insert_with(|| BedrockRandom::new(random)),
                        noise: ctx.noise,
                        seed,
                    };
                    self.place(rule.feature, &mut ctx, p, &remaining)
                },
            );
        }
    }

    /// Composition shares the feature random and returns the last successful position.
    fn place<W: BlockWorld>(
        &self,
        index: usize,
        ctx: &mut Ctx<'_, W>,
        p: BlockPos,
        remaining: &Cell<u32>,
    ) -> Option<BlockPos> {
        remaining.set(remaining.get().checked_sub(1)?);
        let child = |i, ctx: &mut Ctx<'_, W>, at| self.place(i, ctx, at, remaining);
        match &self.features[index] {
            Placement::Unavailable => None,
            Placement::Block {
                candidates,
                replace,
                support,
            } => {
                if replace.as_ref().is_some_and(|s| !s.contains(ctx.get(p)))
                    || support
                        .as_ref()
                        .is_some_and(|s| !s.contains(ctx.get(p.below())))
                {
                    return None;
                }
                let draw = if candidates.len() > 1 {
                    ctx.rng.next_int(candidates.last()?.1)
                } else {
                    0
                };
                let id = candidates.iter().find(|(_, end)| draw < *end)?.0;
                ctx.set(p, id).then_some(p)
            }
            Placement::Ore {
                count,
                discard,
                replacements,
            } => ore::place(
                ctx,
                p,
                *count,
                *discard,
                |id| replacements.get(id),
                |id| id == BlockId::AIR.0,
            ),
            Placement::Template(t, intersection) => {
                let shape = &self.data.model.structures.templates[t.template as usize];
                let params = template::Params {
                    template: t.template,
                    adjustment_radius: t.radius,
                    ground_level: t.ground_level,
                    facing: t
                        .facing
                        .map_or(template::Facing::Random, template::Facing::Fixed),
                    rotate_around_center: t.around,
                    grounded: t.grounded,
                    unburied: t.unburied,
                    leveled: t.leveled,
                    intersection: intersection.as_ref().map(|(set, motion)| {
                        template::Intersection {
                            allowed: |id| set.contains(id),
                            motion_blocking_only: *motion,
                        }
                    }),
                };
                template::place_shape(ctx, p, &params, shape)
            }
            Placement::Scatter(s, i) => {
                self.scatter(s, ctx, p, true, remaining, |ctx, at| child(*i, ctx, at))
            }
            Placement::Weighted(choices, integral) => {
                let total = choices.last()?.1;
                let draw = if *integral {
                    ctx.rng.next_int(total as i32) as f32
                } else {
                    ctx.rng.next_float() * total
                };
                child(choices.iter().find(|(_, end)| draw < *end)?.0, ctx, p)
            }
            Placement::Group(children, order) => {
                let mut last = None;
                for &i in children.iter().take_while(|_| remaining.get() > 0) {
                    let at = if *order == Order::Sequence {
                        last.unwrap_or(p)
                    } else {
                        p
                    };
                    let result = child(i, ctx, at);
                    last = result.or(last);
                    if (*order == Order::FirstFailure && last.is_none())
                        || (*order == Order::FirstSuccess && last.is_some())
                    {
                        break;
                    }
                }
                last
            }
            Placement::Conditional(items, early_out) => {
                let mut last = None;
                for (condition, i) in items.iter().take_while(|_| remaining.get() > 0) {
                    if condition
                        .as_ref()
                        .is_none_or(|e| self.eval(e, ctx, p, p) != 0.)
                    {
                        let placed = child(*i, ctx, p);
                        if *early_out == EarlyOut::ConditionSuccess
                            || (*early_out == EarlyOut::PlacementSuccess && placed.is_some())
                        {
                            return placed;
                        }
                        last = placed.or(last);
                    }
                }
                last
            }
            Placement::Threshold(min, i) => {
                if ctx.above_top_solid(p.x, p.z) - 1 - p.y < *min {
                    None
                } else {
                    child(*i, ctx, p)
                }
            }
            Placement::Snap {
                range,
                dy,
                embed,
                allowed,
                child: i,
            } => {
                let mut at = p;
                for _ in 0..=*range {
                    if ctx.get(at) != BlockId::AIR.0 {
                        break;
                    }
                    let support = at.offset(0, *dy, 0);
                    let id = ctx.get(support);
                    if allowed
                        .as_ref()
                        .map_or_else(|| super::tables::solid(id), |s| s.contains(id))
                    {
                        return child(*i, ctx, if *embed { support } else { at });
                    }
                    at = support;
                }
                None
            }
        }
    }
}
