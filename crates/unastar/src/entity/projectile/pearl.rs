//! Ender pearls (`on_hit.teleport_owner`): the player who threw one lands
//! where it hits.
//!
//! Measured on BDS 1.26.51 (a survival throw,
//! `item_use/testdata/bds-ender-pearl.jsonl`, and the creative throw of
//! `bds-throwables.jsonl`, both replayed by the item use tests): in the tick
//! of the hit the viewers get `LevelEvent` 2013 there, the thrower is moved
//! there (`MovePlayer`, the pearl as the source), `LevelEvent` 1032 plays at
//! its eyes before and after, and the landing hurts it for 5 as a fall, which
//! a creative player ignores.
//!
//! Those pearls landed on open floor. One that hits a wall or a ceiling
//! would put the player inside it: [`standing_room`] moves the landing just
//! out of the blocks, or refuses it.
//!
//! Who is pulled (`docs/research/dimensions-bds-1.26.51.md`, Q7b): the player
//! who threw it, whatever happened to it since, if it is online, alive and in
//! the pearl's dimension when it lands. One in another dimension stays there and
//! the pearl is gone; one who came back, respawned, joined again or turned
//! spectator meanwhile is pulled. So a pearl knows its thrower by its unique id
//! ([`Pearl`]). After a restart it flies on and pulls nobody.
//!
//! One that hits an End gateway pulls its thrower half into it, as on BDS, and
//! the gateway takes the thrower a tick later. The pearl itself goes nowhere.
//!
//! A pearl flies where nobody is near: it keeps the chunk it is in in memory
//! ([`keep_chunks`]) and is saved with it. Water does not slow it, bubbles carry
//! it ([`lift`]): over soul sand it bobs at the surface for good (a stasis
//! chamber).

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;

use crate::dimension::portal::gateway;
use crate::dimension::{OnlinePlayers, worlds};
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{Health, PlayerSession, Position};
use crate::entity::mob::combat::Hit;
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::constants::{PLAYER_BOX_HEIGHT, PLAYER_BOX_WIDTH};
use crate::entity::mob::net::sound::level_event;
use crate::entity::mob::persistence::chunk_at;
use crate::entity::player_life::Dead;
use crate::entity::player_life::environment::PlayerFall;
use crate::entity::player_life::hurt_player;
use crate::entity::systems::BlockSource;
use crate::entity::systems::physics::collides_with_blocks;
use crate::item::cooldown::Cooldown;
use crate::registry::collision::Aabb;
use crate::server::game::item_use::{TeleportCause, teleport};
use crate::world::ecs::ChunkManager;
use crate::world::scoreboard::PlayerUniqueId;
use unastar_rules::movement::BlockKind;

/// `LevelEvent` of the particles where a pearl landed its thrower (data 0).
const PEARL_LANDED: i32 = 2013;
/// `LevelEvent` of the teleport's sound, at the eyes before and after.
const PEARL_TELEPORT_SOUND: i32 = 1032;
/// What the landing hurts.
const PEARL_DAMAGE: f32 = 5.0;
/// Kept between the player's box and the block it is moved out of.
const CLEARANCE: f64 = 1.0e-3;
/// How deep a box may reach into a block by rounding alone.
const ROUNDING: f64 = 1.0e-6;

/// The ender pearl's use cooldown (BDS 1.26.51: `PlayerStartItemCooldown`
/// `minecraft:ender_pearl`, 20 ticks, in creative too). Its item has no
/// `minecraft:cooldown` component to read it from.
pub(super) fn cooldown() -> Cooldown {
    Cooldown {
        category: "minecraft:ender_pearl".into(),
        ticks: 20,
        attack: false,
    }
}

/// How much faster bubbles over soul sand make a projectile rise each tick, gravity
/// included, and how fast it rises at most.
const BUBBLES_LIFT: f64 = 0.05;
const BUBBLES_RISE: f64 = 0.7;
/// How fast a whirlpool over magma pulls it down, from the first tick.
const WHIRLPOOL_PULL: f64 = 0.3;
/// Ticks a pearl waits for its chunk before it is gone.
const WAITS: u32 = 400;
/// The chunks pearls keep in memory at most, in each dimension. Those a pearl
/// is in already stay; one that comes to another then waits in vain.
const MAX_CHUNKS: usize = 1024;
/// The pearls of one player there may be at once, wherever they are: no hall of
/// stasis chambers comes near. Its next throw does nothing.
pub(crate) const MAX_PER_THROWER: usize = 256;

/// A thrown pearl.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Pearl {
    /// The unique id of the player who threw it.
    pub thrower: i64,
    /// It was thrown since the server started.
    pub pulls: bool,
    /// How long it has waited for the chunk it is in.
    waited: u32,
}

impl Pearl {
    pub fn thrown_by(player: PlayerUniqueId) -> Self {
        Self {
            thrower: player.0,
            pulls: true,
            waited: 0,
        }
    }

    /// One a chunk was stored with. BDS 1.26.51 keeps the thrower's id, and
    /// after a restart pulls nobody: only one thrown in `this_run` does.
    pub fn restored(thrower: i64, this_run: bool) -> Self {
        Self {
            thrower,
            pulls: this_run,
            waited: 0,
        }
    }
}

/// Whether `player` has as many pearls out as it may.
pub(super) fn has_enough(world: &World, player: Entity) -> bool {
    let Some(PlayerUniqueId(player)) = world.get::<PlayerUniqueId>(player).copied() else {
        return false;
    };
    let pearls = worlds(world).map(|world| {
        world.try_query::<&Pearl>().map_or(0, |mut pearls| {
            let pearls = pearls.iter(world);
            pearls.filter(|pearl| pearl.thrower == player).count()
        })
    });
    pearls.sum::<usize>() >= MAX_PER_THROWER
}

/// System, before the chunks are loaded and unloaded: the chunks with pearls
/// in them stay in memory, without ticking.
pub fn keep_chunks(pearls: Query<&Position, With<Pearl>>, mut manager: ResMut<ChunkManager>) {
    let wanted: BTreeSet<(i32, i32)> = pearls.iter().map(chunk_at).collect();
    let mut chunks: BTreeSet<_> = wanted
        .intersection(manager.pearl_chunks())
        .copied()
        .collect();
    let room = MAX_CHUNKS.saturating_sub(chunks.len());
    chunks.extend(wanted.difference(manager.pearl_chunks()).take(room));
    if *manager.pearl_chunks() != chunks {
        manager.set_pearl_chunks(chunks);
    }
}

/// Whether `projectile`, whose chunk is `loaded` or not, is a pearl that goes
/// on waiting for it.
pub(super) fn waits(world: &mut World, projectile: Entity, loaded: bool) -> bool {
    let Some(mut pearl) = world.get_mut::<Pearl>(projectile) else {
        return false;
    };
    let waited = if loaded { 0 } else { pearl.waited + 1 };
    if pearl.waited != waited {
        pearl.waited = waited;
    }
    waited <= WAITS
}

/// The vertical speed of a projectile at `at` that moved by `moved` and would go on
/// with `next`: bubbles change it, still water does not. Measured for pearls; that the
/// others are carried as fast is not.
pub(super) fn lift(blocks: &impl BlockSource, at: DVec3, moved: f64, next: f64) -> f64 {
    let kind = blocks
        .block_at(at.floor().as_ivec3())
        .map(|state| unastar_data::motion::block(state).kind);
    match kind {
        Some(BlockKind::BubbleColumn { down: true }) => next.max(-WHIRLPOOL_PULL),
        Some(BlockKind::BubbleColumn { down: false }) if moved < BUBBLES_RISE => {
            (moved + BUBBLES_LIFT).min(BUBBLES_RISE)
        }
        _ => next,
    }
}

/// Whether a pearl still moves `player`.
fn can_follow(world: &World, player: Entity) -> bool {
    world.get::<PlayerSession>(player).is_some()
        && world.get::<Dead>(player).is_none()
        && world
            .get::<Health>(player)
            .is_some_and(|health| !health.is_dead())
}

/// The player who threw `pearl`, if it is in this dimension now.
fn thrower(world: &World, pearl: Entity) -> Option<Entity> {
    let pearl = world.get::<Pearl>(pearl).filter(|pearl| pearl.pulls)?;
    let online = world.get_resource::<OnlinePlayers>()?;
    online.find(PlayerUniqueId(pearl.thrower))?.entity_in(world)
}

/// `teleport_owner`: land the player who threw `pearl` where it hit.
pub(super) fn teleport_owner(world: &mut World, pearl: Entity, at: DVec3) {
    let Some(player) = thrower(world, pearl).filter(|player| can_follow(world, *player)) else {
        return;
    };
    let (Some(from), Some(feet)) = (
        world.get::<Position>(player).map(|eyes| eyes.0),
        if gateway::beside(world, at) {
            Some(at)
        } else {
            standing_room(world, at)
        },
    ) else {
        return;
    };
    level_event(world, at, PEARL_LANDED, 0);
    teleport(world, player, feet, TeleportCause::Projectile);
    level_event(world, from, PEARL_TELEPORT_SOUND, 0);
    level_event(
        world,
        feet + DVec3::Y * PLAYER_EYE_HEIGHT,
        PEARL_TELEPORT_SOUND,
        0,
    );
    // The fall it was in ends here: only the pearl's own damage counts.
    if let Some(mut fall) = world.get_mut::<PlayerFall>(player) {
        *fall = PlayerFall::default();
    }
    hurt_player(
        world,
        player,
        &Hit {
            damage: PEARL_DAMAGE,
            cause: ActorDamageCause::Fall,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        },
    );
}

/// Where the feet of a player landing at `at` go: there, or the shortest way
/// (half its width sideways, its height down) out of the blocks its box would
/// reach into. A block that was set where the pearl was, the lid of a stasis
/// chamber, has it on top. `None` without room for it, below the world, or where
/// the column is not loaded.
fn standing_room(world: &World, at: DVec3) -> Option<DVec3> {
    let floor = f64::from(world.build_range().start);
    if !at.is_finite() || at.y < floor || world.block_at(at.floor().as_ivec3()).is_none() {
        return None;
    }
    let half = PLAYER_BOX_WIDTH / 2.0 + CLEARANCE;
    // Inside a block, not at its face: nobody gets through a ceiling by hitting it.
    let shut_in = [-CLEARANCE, CLEARANCE].into_iter().all(|by| {
        let point = at + DVec3::splat(by);
        collides_with_blocks(world, Aabb::new(point, point))
    });
    let out = if shut_in {
        at.y.floor() + 1.0 - at.y + CLEARANCE
    } else {
        0.0
    };
    let mut nearest: Option<(f64, DVec3)> = None;
    for up in [0.0, -PLAYER_BOX_HEIGHT - CLEARANCE, out] {
        for x in [0.0, -half, half] {
            for z in [0.0, -half, half] {
                let offset = DVec3::new(x, up, z);
                let distance = offset.length_squared();
                let feet = at + offset;
                if feet.y < floor || nearest.is_some_and(|(best, _)| best <= distance) {
                    continue;
                }
                let body = Aabb::from_feet(feet, PLAYER_BOX_WIDTH, PLAYER_BOX_HEIGHT)
                    .inflate(DVec3::splat(-ROUNDING));
                if !collides_with_blocks(world, body) {
                    nearest = Some((distance, feet));
                }
            }
        }
    }
    nearest.map(|(_, feet)| feet)
}

#[cfg(test)]
mod tests {
    use bevy_ecs::system::RunSystemOnce;
    use glam::IVec3;

    use super::*;
    use crate::server::game::capture_replay::Replay;
    use crate::world::WorldConfig;

    /// The lid of a stasis chamber may close around the pearl: its thrower stands on
    /// it all the same, wherever in the block the pearl was.
    #[test]
    fn a_block_set_around_a_pearl_has_its_thrower_on_top() {
        let mut h = Replay::new();
        let lid = IVec3::new(3, -50, 0);
        h.set(lid, "minecraft:stone");
        let mut land = |height: f64| {
            let at = lid.as_dvec3() + DVec3::new(0.5, height, 0.5);
            standing_room(h.world(), at).expect("room beside the lid").y - f64::from(lid.y)
        };
        for height in [0.01, 0.3, 0.99] {
            let feet = land(height);
            assert!((1.0..1.01).contains(&feet), "{height}: {feet}");
        }
        // One that hits it from below stays below.
        for height in [-1.0e-9, 0.0, 1.0e-9] {
            assert!(land(height) < -1.7, "{height}");
        }
    }

    /// Bubbles over soul sand carry a snowball up, still water lets it sink.
    #[test]
    fn bubbles_carry_other_projectiles_too() {
        use crate::entity::components::Velocity;
        use unastar_data::actor_identifiers::ActorType;
        let rise = |floor: &str| {
            let mut h = Replay::new();
            let bottom = IVec3::new(5, -60, 0);
            for up in 0..5 {
                let at = bottom + IVec3::Y * up;
                for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                    h.set(at + side, "minecraft:glass");
                }
            }
            for up in 0..5 {
                h.set(bottom + IVec3::Y * up, "minecraft:water");
            }
            h.set(bottom - IVec3::Y, floor);
            let player = h.player;
            let ball = super::super::launch(h.world(), player, ActorType::Snowball, None).unwrap();
            let start = bottom.as_dvec3() + DVec3::new(0.5, 2.0, 0.5);
            h.world()
                .entity_mut(ball)
                .insert((Position(start), Velocity(DVec3::ZERO)));
            for _ in 0..12 {
                h.tick();
            }
            h.world().get::<Position>(ball).map(|at| at.0.y - start.y)
        };
        assert!(rise("minecraft:soul_sand").unwrap() > 0.5);
        assert!(rise("minecraft:stone").is_none_or(|rise| rise < 0.0));
    }

    /// A thousand pearls in one pool keep one chunk, and somebody else's pearl
    /// keeps its own, also when more chunks are asked for than there may be.
    #[test]
    fn one_players_pearls_do_not_use_up_the_chunks_of_another() {
        let mut world = World::new();
        world.insert_resource(ChunkManager::new(WorldConfig::void_spawn_platform(1)));
        let pearl = |thrower, x: usize, z: usize| {
            let middle = |chunk: usize| (chunk * 16) as f64 + 8.0;
            let position = Position(DVec3::new(middle(x), 70.0, middle(z)));
            (Pearl::thrown_by(PlayerUniqueId(thrower)), position)
        };
        for _ in 0..MAX_CHUNKS + 100 {
            world.spawn(pearl(1, 0, 0));
        }
        world.spawn(pearl(2, 50, 50));
        world.run_system_once(keep_chunks).unwrap();
        let kept = world.resource::<ChunkManager>().pearl_chunks();
        assert_eq!(*kept, BTreeSet::from([(0, 0), (50, 50)]));

        for x in 1..=MAX_CHUNKS {
            world.spawn(pearl(1, x, 0));
        }
        world.run_system_once(keep_chunks).unwrap();
        let kept = world.resource::<ChunkManager>().pearl_chunks();
        assert_eq!(kept.len(), MAX_CHUNKS);
        assert!(kept.contains(&(0, 0)) && kept.contains(&(50, 50)));
    }
}
