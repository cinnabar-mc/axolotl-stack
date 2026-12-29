//! The copper golem: its native AddActor, carrying items between chests,
//! waxing and scraping, giving up what it holds and taking a poppy from an
//! iron golem, driven through the real tick and interaction paths. Its
//! statue is tested with the block (`server::game::golem_statue`), building
//! one in `server::game::golems`.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::McpePacketData;
use jolyne::valentine::types::EnumsActorEvent;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE};
use super::hostile::{assert_add_actor_matches, native};
use super::pets::{held_count, wait};
use super::rabbit::field;
use crate::entity::components::{GameMode, Health, Position, RuntimeId};
use crate::entity::definition::properties::{ActorProperties, PropertyValue};
use crate::entity::mob::ai::transport::ChestVisit;
use crate::entity::mob::components::RandomStrollGoal;
use crate::entity::mob::components::copper_golem::{OfferFlowerGoal, TakeFlowerGoal};
use crate::entity::mob::gear::{GearSlot, mainhand, put_in_slot};
use crate::entity::mob::*;
use crate::item::ItemStack;
use crate::server::game::containers::{command_container_slots, command_set_container_slot};
use crate::server::game::world_stack;

const GOLEM: &str = "minecraft:copper_golem";
const STONE: &str = "minecraft:stone";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);
const FAR: DVec3 = DVec3::new(-14.5, SURFACE, -14.5);
const SOURCE: IVec3 = IVec3::new(4, 64, 0);
const TARGET: IVec3 = IVec3::new(-4, 64, 0);
const NOON: i64 = 6_000;

fn quiet(seed: u64, mode: GameMode) -> Arena {
    let mut a = field(seed, mode, 2, |_| None);
    a.move_player(FAR);
    a
}

/// A golem that does not stroll.
fn golem(a: &mut Arena, feet: DVec3) -> Entity {
    let golem = a.adult(GOLEM, feet);
    a.world().entity_mut(golem).remove::<RandomStrollGoal>();
    golem
}

/// The value of the property `minecraft:<name>`: an enum's name, or `true` or
/// `false`.
fn property(a: &mut Arena, golem: Entity, name: &str) -> String {
    let properties = a.world().get::<ActorProperties>(golem).unwrap();
    let layout = properties.layout();
    let slot = layout.slot(&format!("minecraft:{name}")).unwrap();
    match properties.value(&slot).unwrap() {
        PropertyValue::Bool(value) => value.to_string(),
        value => layout.enum_value(&slot, value).unwrap().to_owned(),
    }
}

/// A chest of `kind` at `pos` with `count` of `item` in its fourth slot.
fn chest(a: &mut Arena, pos: IVec3, kind: &str, item: &str, count: u8) {
    a.set_block(pos, kind);
    let stack = if count == 0 {
        ItemStack::empty()
    } else {
        world_stack(a.world(), item, count).expect(item)
    };
    assert!(command_set_container_slot(a.world(), pos, 3, stack));
}

/// How many of `item` are in the chest at `pos`.
fn stored(a: &mut Arena, pos: IVec3, item: &str) -> u32 {
    command_container_slots(a.world(), pos)
        .expect("a chest")
        .iter()
        .filter(|stack| stack.item_id() == item)
        .map(|stack| u32::from(stack.count))
        .sum()
}

fn carried(a: &mut Arena, golem: Entity) -> u32 {
    mainhand(a.world(), golem).map_or(0, |stack| u32::from(stack.count))
}

#[test]
fn spawned_copper_golem_add_actor_matches_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.71/operator/summons/copper_golem.bin"
    ));
    let mut a = field(1, GameMode::Creative, 1, |_| None);
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let golem = a.adult(GOLEM, feet);
    assert_add_actor_matches(a.world(), GOLEM, golem, &native);
}

/// `behavior.transport_items`: two golems empty a copper chest into another
/// chest, at most 16 items at a time and one golem at a chest at a time.
/// After every tick each item is in one place, and every lid that opened
/// closed.
#[test]
fn golems_carry_everything_and_lose_and_double_nothing() {
    let mut a = quiet(2, GameMode::Creative);
    chest(&mut a, SOURCE, "minecraft:copper_chest", STONE, 40);
    chest(&mut a, TARGET, "minecraft:chest", STONE, 0);
    let golems = [
        golem(&mut a, GROUND),
        golem(&mut a, GROUND + DVec3::Z * 3.0),
    ];
    a.packets();
    let mut lids = 0;
    let mut shown = std::collections::BTreeSet::new();
    let mut ticks = 0;
    while stored(&mut a, TARGET, STONE) < 40 {
        a.ticks(1);
        ticks += 1;
        assert!(ticks < 6000, "{} carried", stored(&mut a, TARGET, STONE));
        let hands = golems.map(|golem| carried(&mut a, golem));
        assert!(hands.iter().all(|count| *count <= 16), "{hands:?}");
        let chests = stored(&mut a, SOURCE, STONE) + stored(&mut a, TARGET, STONE);
        assert_eq!(chests + hands.iter().sum::<u32>(), 40, "tick {ticks}");
        let visits = golems.map(|golem| a.world().get::<ChestVisit>(golem).copied());
        if let [Some(one), Some(other)] = visits {
            assert_ne!(one.chest(), other.chest(), "tick {ticks}");
        }
        shown.extend(golems.map(|golem| property(&mut a, golem, "chest_interaction")));
        for packet in a.packets() {
            if let McpePacketData::BlockEventPacket(event) = packet {
                lids += if event.event_value == 1 { 1 } else { -1 };
                assert!((0..=2).contains(&lids), "tick {ticks}");
            }
        }
    }
    for state in ["none", "take", "put"] {
        assert!(shown.contains(state), "{shown:?}");
    }
    a.ticks(100);
    assert!(golems.iter().all(|golem| carried(&mut a, *golem) == 0));
}

/// `place_strategy`: what it carries goes with its like or into an empty
/// chest; with neither it keeps it. An empty copper chest is looked into in
/// vain.
#[test]
fn a_golem_puts_items_with_their_like_only() {
    let mut a = quiet(3, GameMode::Creative);
    chest(&mut a, TARGET, "minecraft:chest", "minecraft:dirt", 1);
    let golem = golem(&mut a, GROUND);
    let stack = world_stack(a.world(), STONE, 5).unwrap();
    put_in_slot(a.world(), golem, GearSlot::Mainhand, stack);
    wait(&mut a, 1000, "a look into the wrong chest", |a| {
        property(a, golem, "chest_interaction") == "put_fail"
    });
    a.ticks(100);
    assert_eq!(carried(&mut a, golem), 5);
    let like = TARGET + IVec3::Z * 6;
    chest(&mut a, like, "minecraft:trapped_chest", STONE, 62);
    wait(&mut a, 2000, "stone in the right chest", |a| {
        stored(a, like, STONE) == 67
    });
    assert_eq!(stored(&mut a, TARGET, STONE), 0);

    chest(&mut a, SOURCE, "minecraft:waxed_copper_chest", STONE, 0);
    wait(&mut a, 2000, "a look into an empty chest", |a| {
        property(a, golem, "chest_interaction") == "take_fail"
    });
}

/// `search_distance`: a golem walks to a chest 16 blocks away, half of what is
/// authored, and leaves one alone that is 18 blocks away.
#[test]
fn a_golem_walks_to_a_chest_far_away() {
    for (x, goes) in [(16, true), (18, false)] {
        let mut a = quiet(7, GameMode::Creative);
        chest(
            &mut a,
            IVec3::new(x, 64, 0),
            "minecraft:copper_chest",
            STONE,
            3,
        );
        let golem = golem(&mut a, GROUND);
        let mut took = false;
        for _ in 0..1500 {
            a.ticks(1);
            took |= carried(&mut a, golem) == 3;
        }
        assert_eq!(took, goes, "{x} blocks");
    }
}

/// Golems loaded together search for a way in turns, not all in one tick.
#[test]
fn golems_loaded_together_search_in_turns() {
    let mut a = quiet(9, GameMode::Creative);
    chest(
        &mut a,
        IVec3::new(12, 64, 0),
        "minecraft:copper_chest",
        STONE,
        3,
    );
    let mut waiting: Vec<Entity> = (0..40)
        .map(|n| {
            golem(
                &mut a,
                GROUND - DVec3::new(f64::from(n / 8), 0.0, f64::from(n % 8)),
            )
        })
        .collect();
    for _ in 0..400 {
        a.ticks(1);
        let before = waiting.len();
        waiting.retain(|golem| {
            let brain = a.world().get::<ai::MobBrain>(*golem).unwrap();
            brain.searches() == 0
        });
        let searched = before - waiting.len();
        // Forty in five ticks are eight a tick. The bound was 4 while a rest ended up to a second
        // late to spread them; now it ends within the five ticks they take turns in.
        assert!(searched <= 8, "{searched} in one tick");
    }
    assert!(waiting.is_empty(), "{} never searched", waiting.len());
}

/// A golem saved while it looks into a chest does not show it after a reload.
#[test]
fn a_reloaded_golem_shows_no_visit() {
    let mut a = quiet(10, GameMode::Creative);
    chest(&mut a, SOURCE, "minecraft:copper_chest", STONE, 30);
    let golem = golem(&mut a, GROUND);
    wait(&mut a, 1500, "a visit", |a| {
        property(a, golem, "chest_interaction") == "take"
    });
    let record = persistence::encode_for_tests(a.world(), golem);
    a.world().despawn(golem);
    let golem = persistence::restore_mob(a.world(), &record).unwrap();
    assert_eq!(property(&mut a, golem, "chest_interaction"), "none");
    assert_eq!(carried(&mut a, golem), 0);
}

/// A golem that dies while it looks into a chest has taken nothing, drops
/// what it carries once, and the lid closes.
#[test]
fn a_golem_that_dies_at_a_chest_leaves_every_item() {
    for holds in [0, 7] {
        let mut a = quiet(4, GameMode::Creative);
        chest(&mut a, SOURCE, "minecraft:copper_chest", STONE, 30);
        chest(&mut a, TARGET, "minecraft:chest", STONE, 0);
        let golem = golem(&mut a, GROUND);
        if holds > 0 {
            let stack = world_stack(a.world(), STONE, holds).unwrap();
            put_in_slot(a.world(), golem, GearSlot::Mainhand, stack);
        }
        wait(&mut a, 1500, "a visit", |a| {
            a.world().get::<ChestVisit>(golem).is_some()
        });
        a.packets();
        let hit = combat::Hit {
            damage: 100.0,
            cause: ActorDamageCause::Magic,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: components::KnockbackPower::DEFAULT,
        };
        combat::hurt_mob(a.world(), golem, hit);
        a.ticks(60);
        let closed = a.packets().into_iter().any(|packet| {
            matches!(packet, McpePacketData::BlockEventPacket(event) if event.event_value == 0)
        });
        assert!(closed, "with {holds}");
        assert_eq!(stored(&mut a, SOURCE, STONE), 30);
        assert_eq!(stored(&mut a, TARGET, STONE), 0);
        let dropped: u32 = a
            .take_drops()
            .iter()
            .filter(|(item, _)| item == STONE)
            .map(|(_, count)| count)
            .sum();
        assert_eq!(dropped, u32::from(holds));
    }
}

/// `interact`: honeycomb waxes, an axe takes the wax off and scrapes a stage
/// off, an empty hand makes it drop what it holds.
#[test]
fn a_golem_is_waxed_scraped_and_relieved_of_its_items() {
    let mut a = quiet(5, GameMode::Survival);
    let golem = golem(&mut a, GROUND);
    let act = |a: &mut Arena, item: &str| {
        let feet = a.feet(golem);
        a.move_player(feet - DVec3::X * 1.5);
        a.hold(item, if item.ends_with("_axe") { 1 } else { 2 });
        a.packets();
        a.interact(golem);
        a.ticks(2);
        a.packets()
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelEventPacket(event) => Some(event.event_id),
                _ => None,
            })
            .find(|event| (2030..=2032).contains(event))
    };
    let exposed = {
        let kind = a.world().get::<MobKind>(golem).unwrap().0.clone();
        kind.events.event("minecraft:oxidize_copper").unwrap()
    };
    events::fire_event(a.world(), golem, &exposed, None).unwrap();
    assert_eq!(property(&mut a, golem, "oxidation_level"), "exposed");
    assert_eq!(act(&mut a, "minecraft:honeycomb"), Some(2030));
    assert_eq!(property(&mut a, golem, "is_waxed"), "true");
    assert_eq!(held_count(&mut a), 1);
    assert_eq!(act(&mut a, "minecraft:iron_axe"), Some(2031));
    assert_eq!(property(&mut a, golem, "is_waxed"), "false");
    assert_eq!(property(&mut a, golem, "oxidation_level"), "exposed");
    assert_eq!(act(&mut a, "minecraft:iron_axe"), Some(2032));
    assert_eq!(property(&mut a, golem, "oxidation_level"), "unoxidized");
    assert_eq!(act(&mut a, "minecraft:iron_axe"), None);

    let stack = world_stack(a.world(), STONE, 5).unwrap();
    put_in_slot(a.world(), golem, GearSlot::Mainhand, stack);
    act(&mut a, "minecraft:iron_axe");
    assert_eq!(carried(&mut a, golem), 5, "not to a full hand");
    let player = a.player;
    let mut inventory = a
        .world()
        .get_mut::<crate::entity::components::MainInventory>(player)
        .unwrap();
    inventory.0.set_item(0, ItemStack::empty()).unwrap();
    a.interact(golem);
    assert_eq!(carried(&mut a, golem), 0);
    assert_eq!(a.take_drops(), [(STONE.to_owned(), 5)]);
}

/// `offer_flower` and `take_flower`: by day an iron golem holds a poppy out to
/// a copper golem, which walks up and has it; shears give the player the
/// poppy, once.
#[test]
fn a_copper_golem_has_a_poppy_from_an_iron_golem() {
    let mut a = quiet(6, GameMode::Survival);
    crate::world::clock::set_time(a.world(), NOON);
    let golem = golem(&mut a, GROUND);
    let giver = a.adult("minecraft:iron_golem", GROUND + DVec3::X * 5.0);
    a.world().entity_mut(giver).remove::<RandomStrollGoal>();
    a.ticks(1);
    a.world().get_mut::<OfferFlowerGoal>(giver).unwrap().chance = 1.0;
    a.world().get_mut::<TakeFlowerGoal>(golem).unwrap().wait = (5, 10);
    wait(&mut a, 600, "a golem with a flower", |a| {
        property(a, golem, "has_flower") == "true"
    });
    a.ticks(3);
    // Its viewers saw the poppy in its hand, and saw it go.
    let id = a.world().get::<RuntimeId>(giver).unwrap().0 as u64;
    let shown: Vec<_> = a
        .packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::ActorEventPacket(event)
                if event.target_runtime_id.actor_runtime_id == id =>
            {
                Some(event.event_id)
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        shown,
        [
            EnumsActorEvent::StartOfferFlower,
            EnumsActorEvent::StopOfferFlower
        ]
    );
    assert!(
        a.world().get::<ai::flower::Offers>(giver).is_none(),
        "one is enough"
    );
    a.world().get_mut::<OfferFlowerGoal>(giver).unwrap().chance = 0.0;
    for poppies in [1, 0] {
        let feet = a.feet(golem);
        a.move_player(feet - DVec3::X * 1.5);
        a.hold("minecraft:shears", 1);
        a.interact(golem);
        // Out of reach of the poppy on the ground.
        a.move_player(FAR);
        a.ticks(60);
        assert_eq!(a.take_drops().len(), poppies);
    }
}

/// `type_family`, `damage_sensor`, `behavior.random_stroll`, `behavior.panic`,
/// `hurt_on_condition` and `loot`.
#[test]
fn a_golem_lives_as_its_definition_says() {
    let mut a = quiet(8, GameMode::Creative);
    let golem = a.adult(GOLEM, GROUND + DVec3::Y * 12.0);
    assert!(events::is_family(a.world(), golem, "copper_golem"));
    a.ticks(60);
    let health = |a: &mut Arena, golem: Entity| a.world().get::<Health>(golem).unwrap().current;
    assert_eq!(health(&mut a, golem), 12.0, "a fall does not hurt it");
    let start = a.feet(golem);
    wait(&mut a, 2000, "a stroll", |a| {
        a.feet(golem).distance(start) > 1.0
    });

    let cow = a.adult("minecraft:cow", GROUND + DVec3::X * 8.0);
    let hit = combat::Hit {
        damage: 1.0,
        cause: ActorDamageCause::EntityAttack,
        attacker: Some(cow),
        by_player: false,
        knockback_from: None,
        knockback_power: components::KnockbackPower::DEFAULT,
    };
    combat::hurt_mob(a.world(), golem, hit);
    wait(&mut a, 5, "a golem in panic", |a| {
        a.world().get::<ai::MobBrain>(golem).unwrap().is_panicking()
    });

    let kind = a.world().get::<MobKind>(golem).unwrap().0.clone();
    let flower = kind.events.event("minecraft:on_take_flower").unwrap();
    events::fire_event(a.world(), golem, &flower, None).unwrap();
    // Within the hurt timer the lava would only add what it deals over the cow.
    a.ticks(u64::from(constants::HURT_TICKS));
    let before = health(&mut a, golem);
    a.set_block(IVec3::new(8, 64, 8), "minecraft:lava");
    a.world().get_mut::<Position>(golem).unwrap().0 = DVec3::new(8.5, SURFACE, 8.5);
    a.ticks(1);
    assert!(health(&mut a, golem) <= before - 4.0);
    // Items burn in lava: it dies beside it.
    a.world().get_mut::<Position>(golem).unwrap().0 = GROUND;
    combat::hurt_mob(
        a.world(),
        golem,
        combat::Hit {
            damage: 100.0,
            cause: ActorDamageCause::Magic,
            ..hit
        },
    );
    a.ticks(5);
    let drops = a.take_drops();
    let count = |name: &str| -> u32 {
        let of = drops.iter().filter(|(item, _)| item == name);
        of.map(|(_, count)| count).sum()
    };
    assert!(
        (1..=3).contains(&count("minecraft:copper_ingot")),
        "{drops:?}"
    );
    assert_eq!(count("minecraft:poppy"), 1);
}
