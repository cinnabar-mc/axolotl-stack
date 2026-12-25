//! Hits on vehicles. A vehicle has no health: a hit takes some of its
//! structural integrity a point ([`Sturdiness`]), it regains one a tick, and
//! at zero it breaks into its item and what it holds. A creative player breaks
//! it at once and gets no item.
//!
//! The integrity at rest (40), the hurt time (0) and the hurt direction (1)
//! are those of BDS 1.26.51's summons; how blows add up is measured blow by
//! blow (`unastar-data/data/measured/technical/vehicle_sums.json`), and so is
//! what sets a TNT minecart off (`tnt_carts.json`).

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body::ActorDamageCause as Cause;

use super::place::item_of;
use super::{Vehicle, VehicleClass};
use crate::entity::EntityRandom;
use crate::entity::components::{GameMode, Position};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::Hit;
use crate::entity::mob::components::common::SelfEvent;
use crate::entity::mob::components::explode::{Fuse, FuseLength};
use crate::entity::mob::events::fire_named;
use crate::entity::mob::gear::inventory::drop_inventory;
use crate::entity::mob::leash;
use crate::entity::riding;
use crate::entity::spawn_item_drop;
use crate::server::game::world_stack;
use crate::world::rules::GameRules;

/// The integrity of a whole vehicle.
pub const INTEGRITY: i32 = 40;
/// Ticks a hit rocks the vehicle: BDS counts from 9 down to 0 after it.
const HURT_TICKS: i32 = 10;
/// The events a TNT minecart's definition has for going off at once and after
/// its fuse. No vanilla component fires the first, nor the second for fire,
/// so the built-in class must.
const INSTANT_PRIME: &str = "minecraft:on_instant_prime";
const PRIME: &str = "minecraft:on_prime";
/// The fuse an explosion gives it, in seconds: that of a TNT block an
/// explosion lights. BDS's two went off 15 and 17 ticks after.
const BLAST_FUSE: FuseLength = FuseLength { min: 0.5, max: 2.0 };

/// What a class of vehicles bears (measured).
struct Sturdiness {
    /// Integrity one point of damage takes.
    per_damage: f32,
    /// It mends while it has less than this.
    mends_below: i32,
}

impl VehicleClass {
    fn sturdiness(self) -> Sturdiness {
        match self {
            Self::Boat => Sturdiness {
                per_damage: 10.0,
                mends_below: INTEGRITY,
            },
            Self::Minecart => Sturdiness {
                per_damage: 8.0,
                mends_below: 20,
            },
        }
    }
}

/// The wear a vehicle shows in its actor data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wear {
    integrity: i32,
    hurt: i32,
    direction: i32,
}

impl Default for Wear {
    fn default() -> Self {
        Self {
            integrity: INTEGRITY,
            hurt: 0,
            direction: 1,
        }
    }
}

impl Wear {
    /// After a tick.
    fn mended(self, class: VehicleClass) -> Self {
        let mends = self.integrity < class.sturdiness().mends_below;
        Self {
            integrity: self.integrity + i32::from(mends),
            hurt: (self.hurt - 1).max(0),
            ..self
        }
    }

    /// After a blow of `damage`. A cast from a float saturates, so a huge one
    /// cannot wrap around.
    fn struck(self, class: VehicleClass, damage: f32) -> Self {
        let lost = (damage * class.sturdiness().per_damage) as i32;
        Self {
            integrity: self.integrity.saturating_sub(lost),
            hurt: HURT_TICKS,
            direction: -self.direction,
        }
    }

    fn broken(self) -> bool {
        self.integrity <= 0
    }
}

fn show(world: &mut World, vehicle: Entity, wear: Wear) {
    if let Some(mut state) = world.get_mut::<Vehicle>(vehicle) {
        state.wear = wear;
    }
    if let Some(mut data) = world.get_mut::<EntityMetadata>(vehicle) {
        data.set_int(ids::STRUCTURAL_INTEGRITY, wear.integrity);
        data.set_int(ids::HURT, wear.hurt);
        data.set_int(ids::HURT_DIR, wear.direction);
    }
}

/// One tick of recovery.
pub(super) fn recover(world: &mut World, vehicle: Entity) {
    let Some((wear, class)) = world
        .get::<Vehicle>(vehicle)
        .map(|state| (state.wear, state.class))
    else {
        return;
    };
    let next = wear.mended(class);
    if next != wear {
        show(world, vehicle, next);
    }
}

/// What sets a TNT minecart off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spark {
    /// It goes off as it lands.
    Fall,
    /// It goes off after its fuse.
    Fire,
    /// It goes off after [`BLAST_FUSE`].
    Blast,
}

impl Spark {
    /// The spark of a hit: fires and explosions.
    fn of(cause: Cause) -> Option<Self> {
        match cause {
            Cause::Fire | Cause::FireTick | Cause::Lava | Cause::Lightning => Some(Self::Fire),
            Cause::BlockExplosion | Cause::EntityExplosion | Cause::Fireworks => Some(Self::Blast),
            _ => None,
        }
    }
}

/// `hit` strikes `vehicle`.
pub(crate) fn hurt(world: &mut World, vehicle: Entity, hit: &Hit) {
    let Some((wear, class)) = world
        .get::<Vehicle>(vehicle)
        .map(|state| (state.wear, state.class))
    else {
        return;
    };
    // Nothing takes no damage; not a number compares with nothing.
    if hit.damage.is_nan() || hit.damage <= 0.0 {
        return;
    }
    if Spark::of(hit.cause).is_some_and(|spark| prime(world, vehicle, spark)) {
        return;
    }
    let creative = hit.by_player
        && hit
            .attacker
            .and_then(|player| world.get::<GameMode>(player))
            == Some(&GameMode::Creative);
    let struck = wear.struck(class, hit.damage);
    if creative || hit.cause == Cause::Override || struck.broken() {
        shatter(world, vehicle, !creative);
    } else {
        show(world, vehicle, struck);
    }
}

/// Set a TNT minecart off by `spark`. Returns whether `vehicle` is one and
/// TNT explodes in this world.
pub(super) fn prime(world: &mut World, vehicle: Entity, spark: Spark) -> bool {
    let explosive = world
        .get::<MobKind>(vehicle)
        .is_some_and(|kind| kind.0.events.event(INSTANT_PRIME).is_some())
        && crate::server::game::explosion::tnt_explodes(world);
    let lit = world.get::<Fuse>(vehicle).is_some();
    if explosive && !lit {
        let event = match spark {
            Spark::Fall => INSTANT_PRIME,
            Spark::Fire | Spark::Blast => PRIME,
        };
        let event = SelfEvent(event.into());
        fire_named(world, vehicle, &event, None, "tnt minecart");
        if spark == Spark::Blast {
            apply_pending_definitions(world);
            let remaining = BLAST_FUSE.draw(&mut world.get_resource_or_init::<EntityRandom>().0);
            if let Some(mut fuse) = world.get_mut::<Fuse>(vehicle) {
                fuse.remaining = remaining;
            }
        }
    }
    explosive
}

/// Break `vehicle`: its riders get off, its lead and what it holds fall and, with
/// `drops` and the `doEntityDrops` rule, its item is left. Provisional: that a
/// creative player's hit spills the contents too, as both editions do for a
/// chest block.
///
/// It is gone when this returns, so whatever acts on what it hit after the
/// hit must not count on it being there.
pub(crate) fn shatter(world: &mut World, vehicle: Entity, drops: bool) {
    riding::let_off(world, vehicle);
    // A boat can be on a lead, which stays behind.
    leash::release(world, vehicle, None);
    // The slots empty as their items fall, so nothing is there twice.
    drop_inventory(world, vehicle, false);
    let drops = drops
        && world
            .get_resource::<GameRules>()
            .is_none_or(GameRules::drops_entities);
    let left = drops
        .then(|| {
            let feet = world.get::<Position>(vehicle)?.0;
            let stack = world_stack(world, item_of(world, vehicle)?, 1)?;
            Some((feet, stack))
        })
        .flatten();
    world.despawn(vehicle);
    if let Some((feet, stack)) = left {
        spawn_item_drop(world, feet, stack, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The blows of a `vehicle_sums` series, as tick and damage.
    fn blows(series: &str) -> Vec<(u32, f32)> {
        let words: Vec<&str> = series.split(' ').collect();
        let number = |word: &str| word.trim_end_matches(',').parse::<u32>().unwrap();
        let damage = |word: &str| number(word) as f32;
        match words[..] {
            [strength, "once"] => vec![(10, damage(strength))],
            [strength, "every", gap] => (0..40)
                .map(|blow| (10 + blow * number(gap), damage(strength)))
                .collect(),
            [first, "then", second, "after", wait] => {
                vec![(10, damage(first)), (10 + number(wait), damage(second))]
            }
            [first, "and", second, "in", "one", "tick"] => {
                vec![(10, damage(first)), (10, damage(second))]
            }
            _ => panic!("{series}"),
        }
    }

    /// Blows of known strength at known ticks on every boat and minecart:
    /// after which one, and in which tick, it breaks on BDS 1.26.51.
    #[test]
    fn blows_add_up_as_on_bds() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../unastar-data/data/measured/technical/vehicle_sums.json"
        ))
        .unwrap();
        let cases = fixture["cases"].as_object().unwrap();
        for (name, case) in cases {
            let (kind, series) = name.split_once(", ").unwrap();
            let class = if kind.ends_with("boat") {
                VehicleClass::Boat
            } else {
                VehicleClass::Minecart
            };
            let row = &case["rows"][0];
            let gone = row[1] == "gone";
            let bds = if gone { &row[2][0] } else { &row[2] };
            let (last, bds) = (row[0].as_u64().unwrap() as u32, bds.as_u64().unwrap());
            let mut wear = Wear::default();
            let mut struck = 0;
            let blows = blows(series);
            'ticks: for tick in 0..=last {
                for (_, damage) in blows.iter().filter(|(at, _)| *at == tick) {
                    struck += 1;
                    wear = wear.struck(class, *damage);
                    if wear.broken() {
                        assert_eq!((tick, struck), (last, bds), "{name}");
                        break 'ticks;
                    }
                }
                wear = wear.mended(class);
            }
            assert_eq!((wear.broken(), struck), (gone, bds), "{name}");
        }
        assert_eq!(cases.len(), 112);
    }
}
