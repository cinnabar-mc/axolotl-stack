//! The damage the world deals players: landing after a fall, the player
//! definition's `minecraft:hurt_on_condition` (lava), fire blocks, burning
//! and the void.
//!
//! The client moves the player, so its fall is tracked from
//! `PlayerAuthInput` ([`PlayerFall::after_move`], called by the movement
//! system with the reported position and vertical collision). A landing
//! then goes through the mobs' landing rule
//! (`mob::combat::fall::resolve_landing`: landing-block multipliers, jump
//! boost, the 3-block safe distance) and hurts the player with
//! [`super::hurt::apply_hit`].
//!
//! A glide that comes into a tick descending less than [`GLIDE_SAFE_DESCENT`] restarts
//! the fall from 1 block (BDS 1.26.51: a 30-block glide that slowed to
//! 0.28 a tick landed unhurt; the limit itself is provisional, Java
//! Edition's).
//!
//! Slow Falling counts no fall (the movement system; BDS 1.26.51: a cow slow
//! falling 20 blocks lands unhurt), and a teleport ends one ([`end_fall`]).
//!
//! Every tick each live player is checked against the blocks its collision
//! box overlaps. In any game mode a fall ends (a mace counts it too):
//! - in water;
//! - in a block that holds the body: powder snow (BDS 1.26.51: 10 blocks into
//!   2-deep powder snow, sinking through it onto dirt, did no damage), a
//!   cobweb, a sweet berry bush, a bubble column, a honey block's side;
//! - climbing: a ladder, vines or scaffolding in the block of its feet.
//!   Only water and powder snow are measured.
//!
//! In survival and adventure:
//! - water puts out [`Burning`]; rain on its head puts it out too;
//! - each hurt condition whose filter holds deals its damage per tick
//!   (under the hurt timer, so lava's 4 lands every 10 ticks);
//! - lava sets the player alight for [`LAVA_IGNITE_TICKS`];
//! - a fire block deals its damage with every input played in it, and sets the
//!   player alight for [`FIRE_BLOCK_IGNITE_TICKS`] or, if it burns, for a tick
//!   longer ([`touch_fire`]);
//! - a lit campfire deals its damage ([`CAMPFIRES`]) without setting it alight
//!   (magma, cactus and the like: `super::hazards`);
//! - a burning player takes [`BURN_DAMAGE`] on every tick its remaining
//!   fire time is a multiple of [`BURN_INTERVAL_TICKS`] (under the hurt
//!   timer). In a fire block an input a tick keeps the remaining time at 8 s, so
//!   the burn tries every tick, until a tick without an input or with two shifts
//!   it; out of it the burns come 20, 40, ... ticks
//!   before the fire goes out (BDS 1.26.51, `fire` phase of
//!   `testdata/bds-1.26.51-movement.json`: seven burns 20 ticks apart after
//!   the fire block went, the last 20 ticks before `ONFIRE` went off);
//! - more than [`VOID_DEPTH`] below the world's minimum height (measured at
//!   the eyes, the player's position) the void deals [`VOID_DAMAGE`] per
//!   tick (creative players included) and resets the fall.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use unastar_data::actor_components::body::ActorDamageCause;
use unastar_rules::filter::{BuiltinTest, Fact, FilterContext, FilterTest, Subject};
use unastar_rules::movement::BlockKind;

use super::constants::{
    BURN_DAMAGE, BURN_INTERVAL_TICKS, BURNING_BLOCKS, CAMPFIRES, FIRE_BLOCK_IGNITE_TICKS,
    GLIDE_SAFE_DESCENT, LAVA_IGNITE_TICKS, VOID_DAMAGE, VOID_DEPTH,
};
use super::hurt::{apply_hit, send_player_event};
use super::pvp::InputStart;
use super::rules::PlayerRules;
use super::{Dead, hurt_player};
use crate::dimension::portal::{contact, end, gateway};
use crate::ecs::resources::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{
    FallDistance, GameMode, Player, PlayerSession, Position, RuntimeEntityId,
};
use crate::entity::mob::combat::fall::{
    LandingTable, play_block_fall_sound, play_landing_sound, resolve_landing,
};
use crate::entity::mob::combat::{Hit, HurtTimer};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::systems::BlockSource;
use crate::registry::BlockRegistry;
use crate::registry::block::{BlockId, LiquidKind, StateValue};
use crate::server::game::InputPace;
use crate::server::game::utility::holds_lava;
use jolyne::valentine::types::{EnumsActorEvent, Vec3};
use jolyne::valentine::{LevelSoundEventPacket, McpePacket};

/// A player's fall, tracked from its movement input.
#[derive(Component, Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayerFall {
    pub fall: FallDistance,
    /// The distance of a landing the server has not resolved yet (several
    /// inputs can arrive in one tick).
    pub landing: Option<f64>,
    /// The feet before the input of the unresolved landing.
    pub landed_from: Option<DVec3>,
    /// It goes up from a knockback given a while ago, further up: what it has fallen
    /// since then still counts, less the way up.
    pub rises: bool,
}

/// One input's move, as a fall is counted by it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FallStep {
    /// How far up or down it went, in blocks.
    pub dy: f64,
    pub on_ground: bool,
    pub flying: bool,
    /// How fast, up or down, it came into the input, if it glided through it. Not
    /// how far it went: the ground cuts the last move of any fall short.
    pub glide: Option<f64>,
    /// It took a knockback the server gave a while ago, which its client shows only
    /// now or never did: that ends no fall.
    pub late_push: bool,
}

/// The shortest fall (as [`FallDistance`] counts it) whose landing sounds.
/// The falls behind the BDS 1.26.51 race captures' `land` sounds are 0.84
/// and longer; a one-block step down counts 0.77 and is in no capture. Where
/// below 0.84 the sound stops is not measured.
const LAND_SOUND_FALL: f64 = 0.8;

impl PlayerFall {
    /// Track one move. A flying player does not fall; a gliding one that descends
    /// slowly restarts its fall from 1 block.
    pub fn after_move(&mut self, step: FallStep) {
        let FallStep { dy, on_ground, .. } = step;
        if step.flying {
            self.fall = FallDistance::default();
            self.rises = false;
            return;
        }
        if step.glide.is_some_and(|speed| speed > -GLIDE_SAFE_DESCENT) {
            self.fall.distance = 1.0;
        }
        let before = self.fall.distance;
        self.rises = (self.rises || step.late_push) && dy >= 0.0 && !on_ground;
        self.fall = self.fall.after_move(dy, on_ground, None);
        if self.rises {
            self.fall.distance = (before - dy).max(0.0);
        }
        if let Some(distance) = self.fall.landed {
            self.landing = Some(
                self.landing
                    .map_or(distance, |earlier| earlier.max(distance)),
            );
        }
    }
}

/// End `player`'s fall where it is: it was teleported, sat down on a mount,
/// or its mace turned the fall into damage. Its other actions of this tick (a
/// critical hit, a second smash) see no fall either.
pub fn end_fall(world: &mut World, player: Entity) {
    if let Some(mut fall) = world.get_mut::<PlayerFall>(player) {
        *fall = PlayerFall::default();
    }
    if let Some(mut start) = world.get_mut::<InputStart>(player) {
        start.swing.falling = false;
        start.swing.fall_distance = 0.0;
    }
}

/// `player`'s fall ends on something that is no block (a mount it sits down
/// on): it lands there, after what it fell.
pub fn land_fall(world: &mut World, player: Entity) {
    let Some(before) = world.get::<PlayerFall>(player).copied() else {
        return;
    };
    end_fall(world, player);
    let now = (before.fall.distance > 0.0).then_some(before.fall.distance);
    if let Some(mut fall) = world.get_mut::<PlayerFall>(player) {
        fall.landing = before.landing.into_iter().chain(now).reduce(f64::max);
        fall.landed_from = before.landed_from;
    }
}

/// A burning player: it burns until `until_tick`.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
#[component(storage = "SparseSet")]
pub struct Burning {
    pub until_tick: u64,
}

/// What a block does to a player whose box overlaps it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Contact {
    None,
    Water,
    Lava,
    /// A block that holds the body and ends its fall.
    Holds,
    /// A block that is climbed, when the feet are in it.
    Climbed,
    /// A fire block and its damage per tick.
    Fire(f32),
    /// A lit campfire and its damage per tick.
    Campfire(f32, ActorDamageCause),
    /// A nether portal ([`contact`]).
    Portal,
    /// An End portal ([`end`]).
    EndPortal,
    /// An End gateway ([`gateway`]).
    Gateway,
}

/// [`Contact`] per block runtime ID.
pub struct ContactTable {
    contacts: Vec<Contact>,
}

impl ContactTable {
    pub fn new(registry: &BlockRegistry) -> Self {
        let mut contacts = Vec::new();
        for entry in registry.iter() {
            let fire = BURNING_BLOCKS
                .iter()
                .find(|(name, _)| *name == entry.string_id)
                .map(|(_, damage)| *damage);
            let campfire = CAMPFIRES
                .iter()
                .find(|(block, ..)| *block == entry.block_id())
                .map(|(_, damage, cause)| Contact::Campfire(*damage, *cause));
            for id in entry.min_state_id..=entry.max_state_id {
                let index = id as usize;
                let put_out = entry.state_value(id, "extinguished") == Some(StateValue::Byte(1));
                if contacts.len() <= index {
                    contacts.resize(index + 1, Contact::None);
                }
                let way = match entry.block_id() {
                    BlockId::PORTAL => Some(Contact::Portal),
                    BlockId::END_PORTAL => Some(Contact::EndPortal),
                    BlockId::END_GATEWAY => Some(Contact::Gateway),
                    // As lava itself (Java Edition).
                    _ if holds_lava(entry, id) => Some(Contact::Lava),
                    _ => None,
                };
                if let Some(way) = way {
                    contacts[index] = way;
                    continue;
                }
                contacts[index] =
                    match (registry.liquid_state(id).map(|l| l.kind), fire) {
                        (Some(LiquidKind::Water), _) => Contact::Water,
                        (Some(LiquidKind::Lava), _) => Contact::Lava,
                        (None, Some(damage)) => Contact::Fire(damage),
                        // The families the movement simulation moves bodies by.
                        (None, None) => campfire.filter(|_| !put_out).unwrap_or(
                            match unastar_data::motion::block(id).kind {
                                BlockKind::PowderSnow
                                | BlockKind::Cobweb
                                | BlockKind::SweetBerryBush
                                | BlockKind::Honey
                                | BlockKind::BubbleColumn { .. } => Contact::Holds,
                                BlockKind::Climbable | BlockKind::Scaffolding => Contact::Climbed,
                                _ => Contact::None,
                            },
                        ),
                    };
            }
        }
        Self { contacts }
    }

    fn get(&self, runtime_id: u32) -> Contact {
        self.contacts
            .get(runtime_id as usize)
            .copied()
            .unwrap_or(Contact::None)
    }
}

/// The blocks a player's collision box overlaps.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Overlap {
    water: bool,
    lava: bool,
    /// Something ends a fall: water, a block that holds the body or one it
    /// climbs.
    ends_fall: bool,
    /// The strongest fire block's damage.
    fire: Option<f32>,
    /// The strongest lit campfire's damage and its cause.
    campfire: Option<(f32, ActorDamageCause)>,
    /// A nether portal block.
    portal: Option<IVec3>,
    /// An End portal.
    end_portal: bool,
    /// An End gateway.
    gateway: Option<IVec3>,
}

fn overlap(world: &World, table: &ContactTable, feet: DVec3, rules: &PlayerRules) -> Overlap {
    const INSET: f64 = 1.0e-3;
    let half = rules.width / 2.0 - INSET;
    let min = (feet + DVec3::new(-half, INSET, -half)).floor().as_ivec3();
    let max = (feet + DVec3::new(half, rules.height - INSET, half))
        .floor()
        .as_ivec3();
    let foot = (feet + DVec3::Y * INSET).floor().as_ivec3();
    let mut found = Overlap::default();
    for x in min.x..=max.x {
        for y in min.y..=max.y {
            for z in min.z..=max.z {
                match world
                    .block_at(IVec3::new(x, y, z))
                    .map_or(Contact::None, |id| table.get(id))
                {
                    Contact::None => {}
                    Contact::Water => {
                        found.water = true;
                        found.ends_fall = true;
                    }
                    Contact::Lava => found.lava = true,
                    Contact::Portal => found.portal = Some(IVec3::new(x, y, z)),
                    Contact::EndPortal => found.end_portal = true,
                    Contact::Gateway => found.gateway = Some(IVec3::new(x, y, z)),
                    Contact::Holds => found.ends_fall = true,
                    Contact::Climbed => found.ends_fall |= IVec3::new(x, y, z) == foot,
                    Contact::Fire(damage) => {
                        found.fire = Some(found.fire.map_or(damage, |other| other.max(damage)));
                    }
                    Contact::Campfire(damage, cause) => {
                        if found.campfire.is_none_or(|(other, _)| damage > other) {
                            found.campfire = Some((damage, cause));
                        }
                    }
                }
            }
        }
    }
    found
}

/// Filter facts about a player for its definition's filters (the tests
/// `PlayerRules` accepts).
struct PlayerFacts {
    overlap: Overlap,
}

impl FilterContext for PlayerFacts {
    fn fact(&self, subject: Subject, test: &FilterTest) -> Option<Fact> {
        if subject != Subject::Self_ {
            return None;
        }
        Some(match test.builtin()? {
            BuiltinTest::InLava => Fact::Bool(self.overlap.lava),
            BuiltinTest::InWater => Fact::Bool(self.overlap.water),
            _ => return None,
        })
    }
}

pub(super) fn environment_hit(damage: f32, cause: ActorDamageCause) -> Hit {
    Hit {
        damage,
        cause,
        attacker: None,
        by_player: false,
        knockback_from: None,
        knockback_power: KnockbackPower::DEFAULT,
    }
}

/// Whether `player` is alive in a game mode the world can hurt.
pub(super) fn hurtable(world: &World, player: Entity) -> bool {
    world.get::<Dead>(player).is_none()
        && world
            .get::<GameMode>(player)
            .is_some_and(GameMode::allows_damage)
}

/// System (exclusive, after movement): resolve the landings the players'
/// movement reported.
pub fn land_players(
    world: &mut World,
    players: &mut QueryState<(Entity, &Position, &mut PlayerFall), With<Player>>,
    mut table: Local<Option<LandingTable>>,
    mut due: Local<Vec<(Entity, DVec3, DVec3, f64)>>,
) {
    due.extend(
        players
            .iter_mut(world)
            .filter_map(|(player, position, mut fall)| {
                let distance = fall.landing.take()?;
                let feet = position.0 - DVec3::Y * PLAYER_EYE_HEIGHT;
                let from = fall.landed_from.take().unwrap_or(feet);
                Some((player, feet, from, distance))
            }),
    );
    if due.is_empty() {
        return;
    }
    let table = table.get_or_insert_with(|| LandingTable::new(world.registry()));
    super::actor_data::enter_player_tick(world);
    for (player, feet, from, fallen) in due.drain(..) {
        // A rider lands on what its mount stands on.
        let feet = crate::entity::riding::falls::landing_feet(world, player).unwrap_or(feet);
        if !hurtable(world, player) {
            crate::server::game::nature::farmland::land(world, player, feet, fallen);
            continue;
        }
        let distance =
            crate::entity::projectile::wind::fall_after_burst(world, player, feet, fallen);
        let outcome = resolve_landing(world, table, player, feet, distance);
        crate::server::game::eggs::land(world, player, feet);
        crate::server::game::nature::farmland::land(world, player, feet, distance);
        let Some(outcome) = outcome else {
            continue;
        };
        if outcome.dust {
            send_player_event(world, player, EnumsActorEvent::GroundDust);
        }
        if outcome.damage <= 0.0 {
            // Heard however much of the fall a burst spares.
            if fallen >= LAND_SOUND_FALL {
                play_harmless_landing(world, player, from, outcome.block);
            }
            continue;
        }
        play_landing_sound(world, player, feet, outcome.damage);
        apply_hit(
            world,
            player,
            &environment_hit(outcome.damage as f32, outcome.cause),
            Some(distance),
        );
        play_block_fall_sound(world, player, feet, outcome.block);
    }
    super::actor_data::leave_player_tick(world);
}

/// The `land` sound of a landing that hurts nobody, to the players that see
/// the player but not to itself: at its feet before the input that landed,
/// its data the block it landed on (BDS 1.26.51: other players hear it in
/// `server/game/testdata/pvp-race-*.jsonl`, the player that lands nine times
/// in `item_use/testdata/bds-shield.jsonl` never does).
fn play_harmless_landing(world: &World, player: Entity, from: DVec3, block: Option<u32>) {
    let (Some(block), Some(runtime_id)) = (block, world.get::<RuntimeEntityId>(player)) else {
        return;
    };
    let wire = crate::server::game::types::block_network_ids(world).to_wire(block);
    let packet = McpePacket::from(LevelSoundEventPacket {
        sound_event: "land".into(),
        position: Vec3 {
            x: from.x as f32,
            y: from.y as f32,
            z: from.z as f32,
        },
        data: wire as i32,
        actor_identifier: "minecraft:player".into(),
        is_baby: false,
        is_global: false,
        actor_unique_id: runtime_id.0,
        fire_at_position: None,
    });
    for viewer in super::player_viewers(world, player) {
        if let Some(session) = world.get::<PlayerSession>(*viewer) {
            let _ = session.send(packet.clone());
        }
    }
}

/// The players the environment can hurt: alive, with a position.
pub(super) type LivingPlayers =
    QueryState<(Entity, &'static Position), (With<Player>, Without<Dead>)>;

/// System (exclusive): lava, fire, burning and the void.
pub fn hurt_players_by_environment(
    world: &mut World,
    players: &mut LivingPlayers,
    mut table: Local<Option<ContactTable>>,
    mut due: Local<Vec<(Entity, DVec3)>>,
) {
    due.extend(
        players
            .iter(world)
            .map(|(player, position)| (player, position.0)),
    );
    if due.is_empty() {
        return;
    }
    let table = table.get_or_insert_with(|| ContactTable::new(world.registry()));
    let rules = world.resource::<PlayerRules>().clone();
    let void = f64::from(crate::dimension::build_range(world).start) - VOID_DEPTH;
    super::actor_data::enter_player_tick(world);
    for (player, eyes) in due.drain(..) {
        let feet = eyes - DVec3::Y * PLAYER_EYE_HEIGHT;
        if eyes.y < void {
            if let Some(mut fall) = world.get_mut::<PlayerFall>(player) {
                fall.fall = FallDistance::default();
            }
            hurt_player(
                world,
                player,
                &environment_hit(VOID_DAMAGE, ActorDamageCause::Void),
            );
        }
        let overlap = overlap(world, table, feet, &rules);
        if overlap.ends_fall
            && let Some(mut fall) = world.get_mut::<PlayerFall>(player)
        {
            fall.fall = FallDistance::default();
        }
        contact::tick(world, player, feet, overlap.portal);
        if overlap.end_portal {
            end::touched(world, player);
        }
        if let Some(gate) = overlap.gateway {
            gateway::touched(world, player, gate);
        }
        if !hurtable(world, player) {
            continue;
        }
        let now = world.resource::<TickCounter>().current;
        // Rain on its head puts a burning player out as water does.
        let head = (feet + DVec3::Y * rules.height).floor().as_ivec3();
        if overlap.water
            || (world.get::<Burning>(player).is_some()
                && crate::world::weather::sky::rains_on(world, head))
        {
            world.entity_mut(player).remove::<Burning>();
        }
        let facts = PlayerFacts { overlap };
        for condition in rules.hurt_conditions.iter() {
            if !hurtable(world, player) {
                break;
            }
            if condition.filter.evaluate(&facts) {
                hurt_player(
                    world,
                    player,
                    &environment_hit(
                        condition.damage_per_tick as f32,
                        condition.cause.unwrap_or(ActorDamageCause::None),
                    ),
                );
            }
        }
        if let Some(damage) = overlap.fire {
            let inputs = world
                .get::<InputPace>(player)
                .map_or(1, InputPace::played_this_tick);
            for _ in 0..inputs {
                touch_fire(world, player, now, damage, !overlap.water);
            }
        }
        if let Some((damage, cause)) = overlap.campfire
            && hurtable(world, player)
        {
            hurt_player(world, player, &environment_hit(damage, cause));
        }
        if overlap.lava && !overlap.water && hurtable(world, player) {
            ignite_player(world, player, now, LAVA_IGNITE_TICKS);
        }
        burn(world, player, now);
    }
    super::actor_data::leave_player_tick(world);
}

/// One input of `player` in a fire block that deals `damage`, and sets it alight unless it
/// stands in water too.
///
/// BDS 1.26.51 (`testdata/bds-1.26.51-fire.json`): a player that sends nothing is not hurt,
/// 100 ticks long. With an input a tick the first hurt is the fire's (`fire`) and most of the
/// next are the burning's (`fire_tick`), with runs of the fire's between them. That fits a
/// touch that adds one tick to the burning best: it stays at a multiple of
/// [`BURN_INTERVAL_TICKS`], or beside one, until a tick has no input or two. Soul fire deals its
/// 2 at once, or 1 by burning and the other with the next input.
fn touch_fire(world: &mut World, player: Entity, now: u64, damage: f32, lights: bool) {
    if !hurtable(world, player) {
        return;
    }
    // Inputs come before the tick in which the hurt window runs down: one that ends in this
    // tick still holds, and one a touch begins is a tick shorter to the burning.
    let window = world.get::<HurtTimer>(player).copied();
    let holds = window.is_some_and(|w| w.until_tick == now && damage <= w.last_damage);
    if !holds {
        hurt_player(
            world,
            player,
            &environment_hit(damage, ActorDamageCause::Fire),
        );
        if let Some(mut begun) = world.get_mut::<HurtTimer>(player)
            && window != Some(*begun)
        {
            begun.until_tick -= 1;
        }
    }
    if !lights || !hurtable(world, player) {
        return;
    }
    if let Some(mut burning) = world.get_mut::<Burning>(player)
        && burning.until_tick > now
    {
        burning.until_tick += 1;
    } else {
        ignite_player(world, player, now, FIRE_BLOCK_IGNITE_TICKS);
    }
}

/// Set `player` alight for at least `ticks` from `now`.
pub fn ignite_player(world: &mut World, player: Entity, now: u64, ticks: u64) {
    let ticks = crate::entity::mob::combat::enchant_armour::burn_time(world, player, ticks);
    let until_tick = world
        .get::<Burning>(player)
        .map_or(now + ticks, |burning| burning.until_tick.max(now + ticks));
    world.entity_mut(player).insert(Burning { until_tick });
}

/// One tick of burning: the burn damage when the remaining time is a
/// multiple of [`BURN_INTERVAL_TICKS`]; the fire goes out at its deadline.
fn burn(world: &mut World, player: Entity, now: u64) {
    let Some(burning) = world.get::<Burning>(player).copied() else {
        return;
    };
    if now >= burning.until_tick {
        world.entity_mut(player).remove::<Burning>();
        return;
    }
    if !(burning.until_tick - now).is_multiple_of(BURN_INTERVAL_TICKS) || !hurtable(world, player) {
        return;
    }
    hurt_player(
        world,
        player,
        &environment_hit(BURN_DAMAGE, ActorDamageCause::FireTick),
    );
}
