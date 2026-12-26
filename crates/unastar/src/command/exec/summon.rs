//! `/summon`, on the entity runtime's `spawn_mob`.
//!
//! Measured (BDS 1.26.51): `commands.summon.success` with no parameters; an
//! unknown type is a syntax error (the `EntityType` enum).

use crate::command::prelude::*;
use crate::command::selector::normalize_type;
use crate::entity::components::Health;
use crate::entity::geometry::yaw_towards;
use crate::entity::mob::interaction::naming::name_mob;
use crate::entity::mob::leash::knot;
use crate::entity::mob::state::Persistent;
use crate::entity::mob::{MobRegistry, MobSpawnError, SpawnCause, spawn_mob};
use crate::entity::vehicle;
use crate::entity::xp_orb::spawn_orb;
use crate::entity::{evocation_fang, guardian_ghost};
use crate::world::weather::lightning;
use unastar_data::actor_identifiers::ActorType;

overloads! {
    pub enum SummonArgs for "summon" {
        0 => Rotated {
            entity_type: EnumValue = "entityType",
            position: Option<CommandPosition> = "spawnPos",
            yaw: Option<RelativeFloat> = "yRot",
            pitch: Option<RelativeFloat> = "xRot",
            event: Option<SoftEnumValue> = "spawnEvent",
            name: Option<Text> = "nameTag",
        },
        1 => Named {
            entity_type: EnumValue = "entityType",
            name: Text = "nameTag",
            position: Option<CommandPosition> = "spawnPos",
        },
        2 => FacingPosition {
            entity_type: EnumValue = "entityType",
            position: Option<CommandPosition> = "spawnPos",
            facing: EnumValue,
            at: CommandPosition = "lookAtPosition",
            event: Option<SoftEnumValue> = "spawnEvent",
            name: Option<Text> = "nameTag",
        },
        3 => FacingEntity {
            entity_type: EnumValue = "entityType",
            position: Option<CommandPosition> = "spawnPos",
            facing: EnumValue,
            at: Target = "lookAtEntity",
            event: Option<SoftEnumValue> = "spawnEvent",
            name: Option<Text> = "nameTag",
        },
    }
}

/// Which way the mob faces.
enum Facing {
    Yaw(Option<RelativeFloat>),
    Position(CommandPosition),
    Entity(Target),
}

pub fn run(ctx: &mut CommandContext<'_>, args: SummonArgs) -> CommandResult {
    use SummonArgs as S;
    let (entity_type, position, facing, event, name) = match args {
        S::Rotated {
            entity_type,
            position,
            yaw,
            event,
            name,
            ..
        } => (entity_type, position, Facing::Yaw(yaw), event, name),
        S::Named {
            entity_type,
            name,
            position,
        } => (entity_type, position, Facing::Yaw(None), None, Some(name)),
        S::FacingPosition {
            entity_type,
            position,
            at,
            event,
            name,
            ..
        } => (entity_type, position, Facing::Position(at), event, name),
        S::FacingEntity {
            entity_type,
            position,
            at,
            event,
            name,
            ..
        } => (entity_type, position, Facing::Entity(at), event, name),
    };
    let identifier = normalize_type(&entity_type);
    let position = ctx.position(position);
    let yaw = match facing {
        Facing::Yaw(yaw) => yaw.map_or(0.0, |y| y.resolve(ctx.source.yaw)),
        Facing::Position(at) => yaw_towards(position, ctx.position(Some(at))),
        Facing::Entity(target) => {
            let entity = ctx.entities(Some(&target))?[0];
            ctx.feet(entity).map_or(0.0, |at| yaw_towards(position, at))
        }
    };

    // Lightning is no mob: it strikes and is gone (its events and name tag
    // have nothing to act on).
    if identifier == lightning::BOLT.name() {
        if !loaded(ctx, position) {
            return failure!("commands.summon.failed");
        }
        lightning::summon(ctx.world, position);
        return success!("commands.summon.success");
    }

    // A spawn event replaces the default `minecraft:entity_spawned`.
    let event = match &event {
        Some(name) => Some(
            ctx.world
                .get_resource::<MobRegistry>()
                .and_then(|registry| registry.get(&identifier))
                .and_then(|archetype| archetype.events.event(name))
                .ok_or_else(|| CommandOutput::failure("commands.summon.failed", vec![]))?,
        ),
        None => None,
    };
    let cause = if event.is_some() {
        SpawnCause::Event
    } else {
        SpawnCause::Spawned
    };
    // Measured (`/execute in nether`): nothing spawns where nothing is loaded.
    if !loaded(ctx, position) {
        return failure!("commands.summon.failed");
    }
    if identifier == knot::IDENTIFIER {
        knot::spawn(ctx.world, position);
        return success!("commands.summon.success");
    }
    // Three that are no mobs. BDS's summoned orb is worth 1 (its captured actor data).
    if identifier == ActorType::XpOrb.name() {
        spawn_orb(ctx.world, position, 1);
        return success!("commands.summon.success");
    }
    if identifier == guardian_ghost::IDENTIFIER {
        guardian_ghost::spawn(ctx.world, position, yaw);
        return success!("commands.summon.success");
    }
    if identifier == evocation_fang::IDENTIFIER {
        evocation_fang::summon(ctx.world, position, yaw);
        return success!("commands.summon.success");
    }
    // The fireballs and other actors their definition does not let be
    // summoned (what BDS answers for one is not measured).
    if ctx
        .world
        .get_resource::<MobRegistry>()
        .and_then(|registry| registry.get(&identifier))
        .is_some_and(|archetype| {
            archetype.projectile && !archetype.source.description.is_summonable
        })
    {
        return failure!("commands.summon.failed");
    }
    let position = vehicle::place::summoned_at(ctx.world, &identifier, position);
    let entity = spawn_mob(ctx.world, &identifier, position, yaw, cause).map_err(refused)?;
    // What the command makes never despawns, named or not: BDS 1.26.51 saves it
    // as `Persistent` (`measured/mobs/records.json`), a script's spawn not.
    if ctx.world.get::<Health>(entity).is_some() {
        ctx.world.entity_mut(entity).insert(Persistent);
    }
    if let Some(event) = event {
        crate::entity::mob::events::fire_event(ctx.world, entity, &event, None)
            .map_err(|_| CommandOutput::failure("commands.summon.failed", vec![]))?;
        crate::entity::definition::apply_pending_definitions(ctx.world);
    }
    if let Some(name) = name {
        name_mob(ctx.world, entity, &name, None);
        crate::entity::definition::apply_pending_definitions(ctx.world);
    }
    success!("commands.summon.success")
}

/// Whether an actor may be put at `position`. In the Overworld it may also
/// where nothing is loaded, and waits there for its chunk; what BDS does with
/// one is not measured.
fn loaded(ctx: &CommandContext<'_>, position: DVec3) -> bool {
    let block = position.floor().as_ivec3();
    ctx.source.dimension == crate::command::Dimension::Overworld
        || crate::server::game::blocks::chunk_loaded(ctx.world, block)
}

/// The answer for an actor that could not be spawned.
pub(super) fn refused(error: MobSpawnError) -> CommandOutput {
    match error {
        MobSpawnError::Unsupported { identifier, reason } => {
            CommandOutput::failure(format!("Unable to summon {identifier}: {reason}"), vec![])
        }
        _ => CommandOutput::failure("commands.summon.failed", vec![]),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::entity::EntityMetadata;
    use crate::entity::mob::ArchetypeError;
    use jolyne::valentine::actor_data_i_ds as ids;

    /// BDS lets both be summoned; an orb is worth 1.
    #[test]
    fn orbs_and_fangs_are_summoned() {
        use crate::command::exec::test_support::Harness;
        use crate::entity::evocation_fang::EvocationFang;
        use crate::entity::xp_orb::XpOrb;
        let mut h = Harness::new();
        let op = h.player("Op", true);
        assert!(h.run(op, "/summon xp_orb 1 70 2").is_success());
        assert!(h.run(op, "/summon evocation_fang 3 70 4").is_success());
        let world = h.world();
        let mut orbs = world.query::<&XpOrb>();
        assert!(orbs.iter(world).map(|orb| orb.value).eq([1]));
        let mut fangs = world.query::<(&EvocationFang, &EntityMetadata)>();
        let (fang, data) = fangs.single(world).unwrap();
        assert_eq!(fang.owner, None);
        let life = data.get(ids::DATA_LIFETIME_TICKS);
        assert!(format!("{life:?}").contains("-1"), "{life:?}");
    }

    #[test]
    fn an_actor_the_server_does_not_run_says_why() {
        let identifier = "minecraft:balloon".to_owned();
        let reason = Arc::new(ArchetypeError::NotLiving(identifier.clone()));
        let why = reason.to_string();
        let answer = refused(MobSpawnError::Unsupported { identifier, reason });
        assert!(format!("{answer:?}").contains(&why), "{answer:?}");
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::Replay;

    #[test]
    fn summon_and_kill_match_the_bds_capture() {
        Replay::new().assert_segment("summon", &[]);
    }
}
