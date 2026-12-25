//! What a projectile's record has beyond a mob's ([`save`], [`restore`]).
//!
//! | Tag | Type | Actor | Meaning |
//! |---|---|---|---|
//! | `OwnerNew`, `OwnerID` | Long | all | the unique id of who threw or shot it, -1 for nobody |
//! | `HasLeftOwner` | Byte | all | 1 |
//! | `StuckToBlockPos` | List of 3 Int | all | the block it sticks in, else 0 0 0 |
//! | `CollisionPos` | List of 3 Float | all | where it hit that block, else 0 0 0 |
//! | `player`, `isCreative` | Byte | arrow, trident | a player's; a player's that nobody gets back |
//! | `auxValue` | Byte | arrow | a tipped arrow's potion, plus one |
//! | `enchantPower`, `enchantPunch`, `enchantFlame`, `enchantInfinity` | Byte | arrow | the bow's enchantments |
//! | `Trident`, `favoredSlot` | item Compound, Int | trident | the trident itself, enchantments included; the slot it returns to, -1: any |
//! | `Spent` | Byte | trident | it hurt somebody or is on its way back, and hurts nobody any more. Our name |
//! | `PotionId` | Short | potions | the potion |
//! | `Life`, `LifeTime` | Int | rocket | ticks it flew, and flies in all |
//! | `FlightTicks`, `StuckTicks` | Int | all | ticks since its launch, and since it stuck. Our names, as all below |
//! | `Critical` | Byte | all | a critical shot |
//! | `enchantPiercing` | Byte | arrow | the crossbow's Piercing |
//! | `Item` | item Compound | arrow, eye | what is picked up, when a plain or tipped arrow does not say it; what the eye drops |
//! | `EyeGoal` | Float | eye | the height it rises to |
//! | `Fireworks` | Compound | rocket | its stars, as its item has them |
//! | `ShotAtAngle` | Byte | rocket | a crossbow shot it: it flies straight on |
//! | `OwnerKind` | Byte | all | whose it is: a player's 1, a mob's 2 |
//! | `ThrownInRun` | Long | pearl | the server run it was thrown in |
//!
//! Arrows and pearls: records BDS 1.26.51 saved
//! (`../testdata/bds-1.26.51-loose-actors.json`). A stuck one is `OnGround`
//! without `Motion`. The other names are the Minecraft Wiki's ("Bedrock Edition
//! level format/Entity format"), no BDS record of those actors was read.
//!
//! A pearl still takes its thrower along after both were away, but not after
//! the server restarted: BDS 1.26.51 does the same, with the ids unchanged
//! (docs/quirks/bds.md). `ThrownInRun` tells the two apart: [`Pearl`] has the
//! thrower's id and pulls only when it is this run's.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{actor_data_i_ds as ids, actor_flags};
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::{NBTTag, tag};

use super::super::load::{ActorDecodeError, Fields};
use super::super::save::{current_tick, list};
use super::{NOBODY, OWNER_ID, OWNER_NEW, SavedOwner, floats, int, is_player, long, read_item};
use crate::block_entity::item_to_nbt;
use crate::entity::components::{OnGround, Position, Rotation, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::ai::set_flag;
use crate::entity::mob::constants::PROJECTILE_VISIBLE_TICK;
use crate::entity::mob::net::sound::forget_synced_sounds;
use crate::entity::projectile::cloud::{self, SavedCloud, mark_lingering};
use crate::entity::projectile::enchanted::{ArrowEnchants, show_fire};
use crate::entity::projectile::launch::set_potion;
use crate::entity::projectile::pearl::Pearl;
use crate::entity::projectile::{
    ArrowPotion, OwnerKind, ProjectileConfig, ProjectileFlight, ProjectileItem, ProjectilePotion,
    Stuck, eye, firework, set_actor_invisible, trident,
};
use crate::item::ItemStack;
use crate::server::game::world_stack;

const ARROW: &str = "minecraft:arrow";

const PLAYER: &str = "player";
const CREATIVE: &str = "isCreative";
const AUX: &str = "auxValue";
const POWER: &str = "enchantPower";
const PUNCH: &str = "enchantPunch";
const FLAME: &str = "enchantFlame";
const INFINITY: &str = "enchantInfinity";
const PIERCING: &str = "enchantPiercing";
const TRIDENT: &str = "Trident";
const SPENT: &str = "Spent";
const ITEM: &str = "Item";
const POTION: &str = "PotionId";
const LIFE: &str = "Life";
const LIFE_TIME: &str = "LifeTime";
const FIREWORKS: &str = "Fireworks";
const SHOT_AT_ANGLE: &str = "ShotAtAngle";
const FLIGHT_TICKS: &str = "FlightTicks";
const STUCK_TICKS: &str = "StuckTicks";
const CRITICAL: &str = "Critical";
const EYE_GOAL: &str = "EyeGoal";
const RUN: &str = "ThrownInRun";
const OWNER_KIND: &str = "OwnerKind";

/// Tells this run of the server from every other.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ServerRun(i64);

impl Default for ServerRun {
    fn default() -> Self {
        Self(rand::random())
    }
}

fn byte(value: u8) -> NBTTag {
    NBTTag::Byte(tag::Byte(value))
}

/// The block an actor that stopped at `at` sticks in: the one just past it
/// where it was heading.
fn stuck_in(at: DVec3, rotation: &Rotation) -> [i32; 3] {
    let (yaw, pitch) = (
        f64::from(rotation.yaw).to_radians(),
        f64::from(rotation.pitch).to_radians(),
    );
    let ahead = DVec3::new(
        yaw.sin() * pitch.cos(),
        pitch.sin(),
        yaw.cos() * pitch.cos(),
    );
    // As exact as the record says where it is.
    let at = at.as_vec3().as_dvec3();
    (at + ahead * 1.0e-3).floor().as_ivec3().to_array()
}

/// The tags of `projectile` beyond a mob's; none for any other mob.
pub(in crate::entity::mob::persistence) fn save(
    world: &World,
    projectile: Entity,
) -> Vec<(&'static str, NBTTag)> {
    let (Some(flight), Some(kind)) = (
        world.get::<ProjectileFlight>(projectile),
        world.get::<MobKind>(projectile),
    ) else {
        return Vec::new();
    };
    let now = current_tick(world);
    let flown = now.saturating_sub(flight.launched_tick);
    let owner = world.get::<SavedOwner>(projectile);
    let owner_id = owner.map_or(NOBODY, |owner| owner.id);
    let mut out = vec![
        (OWNER_NEW, long(owner_id)),
        (OWNER_ID, long(owner_id)),
        ("HasLeftOwner", byte(1)),
        (FLIGHT_TICKS, int(flown)),
        (CRITICAL, byte(u8::from(flight.critical))),
    ];
    match world.get::<OwnerKind>(projectile) {
        Some(OwnerKind::Player) => out.push((OWNER_KIND, byte(1))),
        Some(OwnerKind::Mob) => out.push((OWNER_KIND, byte(2))),
        None => {}
    }
    let (mut block, mut hit) = ([0; 3], DVec3::ZERO);
    if let Some(stuck) = world.get::<Stuck>(projectile)
        && let (Some(at), Some(rotation)) = (
            world.get::<Position>(projectile),
            world.get::<Rotation>(projectile),
        )
    {
        (block, hit) = (stuck_in(at.0, rotation), at.0);
        out.push((STUCK_TICKS, int(now.saturating_sub(stuck.since))));
    }
    out.push(("StuckToBlockPos", list(block.map(tag::Int))));
    out.push(("CollisionPos", floats(hit)));

    let item = world
        .get::<ProjectileItem>(projectile)
        .map(|item| &item.0)
        .filter(|item| !item.is_empty());
    let actor = kind.0.actor_type;
    if matches!(actor, Some(ActorType::Arrow | ActorType::ThrownTrident)) {
        // Whoever shot it, a player gets it back.
        let player = item.is_some() || flight.owner.is_some_and(|owner| is_player(world, owner));
        out.push((PLAYER, byte(u8::from(player))));
        out.push((CREATIVE, byte(u8::from(player && item.is_none()))));
    }
    match actor {
        Some(ActorType::Arrow) => {
            let aux = world.get::<ArrowPotion>(projectile).map_or(0, |aux| aux.0);
            let enchants = world.get::<ArrowEnchants>(projectile);
            let level = |level: fn(&ArrowEnchants) -> u8| byte(enchants.map_or(0, level));
            out.extend([
                (AUX, byte(aux)),
                (POWER, level(|enchants| enchants.power)),
                (PUNCH, level(|enchants| enchants.punch)),
                (FLAME, level(|enchants| u8::from(enchants.flame))),
                (INFINITY, byte(0)),
                (PIERCING, level(|enchants| enchants.piercing)),
            ]);
            if let Some(item) = item
                && arrow_item(world, aux).as_ref() != Some(item)
            {
                out.push((ITEM, NBTTag::Compound(item_to_nbt(item))));
            }
        }
        Some(ActorType::ThrownTrident) => {
            out.push(("favoredSlot", NBTTag::Int(tag::Int(-1))));
            let thrown = trident::saved(world, projectile);
            if let Some(item) = item.or(thrown.map(|(item, _)| item)) {
                out.push((TRIDENT, NBTTag::Compound(item_to_nbt(item))));
            }
            out.push((
                SPENT,
                byte(u8::from(thrown.is_some_and(|(_, spent)| spent))),
            ));
        }
        Some(ActorType::SplashPotion | ActorType::LingeringPotion) => {
            let potion = world.get::<ProjectilePotion>(projectile);
            let potion = potion.map_or(0, |potion| potion.0);
            out.push((POTION, NBTTag::Short(tag::Short(potion))));
        }
        Some(ActorType::FireworksRocket) => {
            if let Some((life, fireworks)) = firework::saved(world, projectile) {
                out.push((LIFE, int(flown)));
                out.push((LIFE_TIME, int(life)));
                out.push((FIREWORKS, fireworks));
                let shot = world
                    .get::<firework::Rocket>(projectile)
                    .is_some_and(firework::Rocket::is_shot);
                out.push((SHOT_AT_ANGLE, byte(u8::from(shot))));
            }
        }
        Some(ActorType::EyeOfEnderSignal) => {
            if let Some((goal, drops)) = eye::saved(world, projectile) {
                out.push((EYE_GOAL, NBTTag::Float(tag::Float(goal as f32))));
                if let Some(drops) = drops {
                    out.push((ITEM, NBTTag::Compound(item_to_nbt(drops))));
                }
            }
        }
        Some(ActorType::EnderPearl) => {
            let pulls = world
                .get::<Pearl>(projectile)
                .is_some_and(|pearl| pearl.pulls);
            if pulls && let Some(run) = world.get_resource::<ServerRun>() {
                out.push((RUN, long(run.0)));
            }
        }
        Some(ActorType::AreaEffectCloud) => out.extend(cloud::saved(world, projectile)),
        _ => {}
    }
    out
}

/// The arrow a player gets back from one with this aux value.
fn arrow_item(world: &World, aux: u8) -> Option<ItemStack> {
    world_stack(world, ARROW, 1).map(|arrow| arrow.with_damage(i16::from(aux)))
}

/// Restore the flight of `projectile`, which was just made as its definition
/// says and has its saved position, rotation and motion.
pub(in crate::entity::mob::persistence) fn restore(
    world: &mut World,
    projectile: Entity,
    fields: &Fields<'_>,
) -> Result<(), ActorDecodeError> {
    let Some(actor) = world.get::<MobKind>(projectile).map(|k| k.0.actor_type) else {
        return Ok(());
    };
    let now = current_tick(world);
    let ticks = |name| -> Result<u64, ActorDecodeError> {
        Ok(u64::try_from(fields.int(name)?.unwrap_or(0)).unwrap_or(0))
    };
    let rules = world.get::<ProjectileConfig>(projectile);
    let sticks = rules.is_some_and(|rules| rules.0.stick_in_ground.is_some());
    let is_pearl = rules.is_some_and(|rules| rules.0.teleport_owner);
    let stuck = (sticks && fields.flag("OnGround")?).then_some(ticks(STUCK_TICKS)?);
    let flown = ticks(FLIGHT_TICKS)?.max(PROJECTILE_VISIBLE_TICK);
    let critical = fields.flag(CRITICAL)?;
    let owner = super::read_owner(fields)?;
    let kind = owner_kind(actor, owner.is_some(), fields)?;
    let run = fields.optional_long(RUN)?;
    let state = State::read(world, actor, fields)?;

    let this_run = world.get_resource_or_init::<ServerRun>().0;
    let mut entity = world.entity_mut(projectile);
    if let Some(mut flight) = entity.get_mut::<ProjectileFlight>() {
        flight.launched_tick = now.saturating_sub(flown);
        flight.critical = critical;
    }
    if let Some(kind) = kind {
        entity.insert(kind);
    }
    if let Some(id) = owner {
        entity.insert(SavedOwner {
            id,
            awaited: !is_pearl,
        });
        if is_pearl {
            entity.insert(Pearl::restored(id, run == Some(this_run)));
        }
    }
    // Players see every wind charge they throw as a critical shot.
    if critical || actor == Some(ActorType::WindChargeProjectile) {
        set_flag(&mut entity, actor_flags::CRITICAL, true);
    }
    if let Some(stuck_for) = stuck {
        entity.insert((
            Stuck {
                since: now.saturating_sub(stuck_for),
            },
            Velocity(DVec3::ZERO),
            OnGround(true),
        ));
    }
    state.apply(world, projectile);
    // It was seen before it was saved, so it neither vanishes nor appears.
    set_actor_invisible(world, projectile, false);
    forget_synced_sounds(world, projectile);
    Ok(())
}

/// What the owner of `projectile` was. BDS's records say it of arrows and tridents
/// alone, whose `player` is 0 for a mob's. Our own from before `OwnerKind` (they have
/// `FlightTicks`) wrote 0 also for a player who had left, so theirs stays unknown.
fn owner_kind(
    projectile: Option<ActorType>,
    owned: bool,
    fields: &Fields<'_>,
) -> Result<Option<OwnerKind>, ActorDecodeError> {
    Ok(match fields.byte(OWNER_KIND)? {
        Some(1) => Some(OwnerKind::Player),
        Some(2) => Some(OwnerKind::Mob),
        _ if !owned
            || !matches!(
                projectile,
                Some(ActorType::Arrow | ActorType::ThrownTrident)
            ) =>
        {
            None
        }
        _ if fields.flag(PLAYER)? => Some(OwnerKind::Player),
        _ if fields.int(FLIGHT_TICKS)?.is_some() => None,
        _ => Some(OwnerKind::Mob),
    })
}

/// What only some projectiles have.
enum State {
    Shot {
        aux: u8,
        enchants: Option<ArrowEnchants>,
        item: Option<ItemStack>,
    },
    Trident {
        item: Option<ItemStack>,
        given_back: bool,
        spent: bool,
    },
    Potion {
        potion: i16,
        lingering: bool,
    },
    Rocket {
        life: Option<u64>,
        fireworks: Option<tag::Compound>,
        shot: bool,
    },
    Eye(Option<(f64, Option<ItemStack>)>),
    Cloud(SavedCloud),
    Plain,
}

impl State {
    /// Reads all of it before anything is changed.
    fn read(
        world: &World,
        actor: Option<ActorType>,
        fields: &Fields<'_>,
    ) -> Result<Self, ActorDecodeError> {
        let level = |name| Ok::<u8, ActorDecodeError>(fields.byte(name)?.unwrap_or(0));
        // Given back only to players, and not for a shot that cost nothing.
        let given_back =
            fields.flag(PLAYER)? && !fields.flag(CREATIVE)? && !fields.flag(INFINITY)?;
        Ok(match actor {
            Some(ActorType::Arrow) => {
                let aux = level(AUX)?;
                let item = match read_item(world, fields, ITEM)? {
                    Some(item) => Some(item),
                    None => arrow_item(world, aux),
                };
                Self::Shot {
                    aux,
                    enchants: ArrowEnchants::with_levels(
                        level(POWER)?,
                        level(PUNCH)?,
                        fields.flag(FLAME)?,
                        level(PIERCING)?,
                    ),
                    item: item.filter(|_| given_back),
                }
            }
            Some(ActorType::ThrownTrident) => Self::Trident {
                item: read_item(world, fields, TRIDENT)?,
                given_back,
                spent: fields.flag(SPENT)?,
            },
            Some(ActorType::SplashPotion | ActorType::LingeringPotion) => Self::Potion {
                potion: fields.short(POTION)?.unwrap_or(0),
                lingering: actor == Some(ActorType::LingeringPotion),
            },
            Some(ActorType::FireworksRocket) => Self::Rocket {
                life: fields
                    .int(LIFE_TIME)?
                    .and_then(|life| u64::try_from(life).ok()),
                fireworks: fields.compound(FIREWORKS)?.cloned(),
                shot: fields.flag(SHOT_AT_ANGLE)?,
            },
            Some(ActorType::EyeOfEnderSignal) => {
                let drops = read_item(world, fields, ITEM)?;
                let goal = fields.float(EYE_GOAL)?;
                Self::Eye(goal.map(|goal| (f64::from(goal), drops)))
            }
            Some(ActorType::AreaEffectCloud) => Self::Cloud(SavedCloud::read(
                |name| fields.int(name),
                fields.short(POTION)?,
                |name| fields.float(name),
                fields.byte("AffectOwner")?.map(|affects| affects != 0),
            )?),
            _ => Self::Plain,
        })
    }

    fn apply(self, world: &mut World, projectile: Entity) {
        match self {
            Self::Shot {
                aux,
                enchants,
                item,
            } => {
                let mut entity = world.entity_mut(projectile);
                if aux != 0 {
                    entity.insert(ArrowPotion(aux));
                    if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                        metadata.set_byte(ids::CUSTOM_DISPLAY, aux as i8);
                    }
                }
                if let Some(item) = item {
                    entity.insert(ProjectileItem(item));
                }
                if let Some(enchants) = enchants {
                    let burns = enchants.flame;
                    entity.insert(enchants);
                    if burns {
                        show_fire(world, projectile, true);
                    }
                }
            }
            Self::Trident {
                item,
                given_back,
                spent,
            } => {
                if let Some(item) = item {
                    if given_back {
                        let item = ProjectileItem(item.clone());
                        world.entity_mut(projectile).insert(item);
                    }
                    trident::restore(world, projectile, item, spent);
                }
            }
            Self::Potion { potion, lingering } => {
                set_potion(world, projectile, potion);
                if lingering {
                    mark_lingering(world, projectile);
                }
            }
            Self::Rocket {
                life,
                fireworks,
                shot,
            } => {
                firework::restore(world, projectile, life, fireworks.as_ref(), shot);
            }
            Self::Eye(eye) => {
                if let Some((goal, drops)) = eye {
                    eye::restore(world, projectile, goal, drops);
                }
            }
            Self::Cloud(cloud) => cloud.apply(world, projectile),
            Self::Plain => {}
        }
    }
}
