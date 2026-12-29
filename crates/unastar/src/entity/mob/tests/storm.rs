//! Rain and lightning on mobs and players in a running server: the summoned
//! bolt against the BDS 1.26.51 capture, what a strike does to the mobs the
//! packs give a reaction, and rain putting out fires.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_flags};
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, arena, block, floor};
use crate::command::context::name_tag;
use crate::command::exec::evidence::decode_current;
use crate::ecs::TickCounter;
use crate::entity::components::{GameMode, Health};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::fire::{ignite, is_burning};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::interaction::naming::set_custom_name;
use crate::entity::mob::state::{LastHurt, Persistent};
use crate::entity::player_life::environment::{Burning, ignite_player};
use crate::entity::systems::BlockSource;
use crate::server::game::blocks::set_block;
use crate::world::rules::Difficulty;
use crate::world::weather::{Weather, WeatherState, lightning, set_weather};

const GROUND: f64 = 64.0;
const AT: DVec3 = DVec3::new(0.5, GROUND, 0.5);

fn on_fire(a: &mut Arena, mob: Entity) -> bool {
    is_burning(a.world(), mob)
}

fn block_name(a: &mut Arena, pos: IVec3) -> String {
    let world = a.world();
    let state = world.block_at(pos).unwrap();
    let entry = world.registry().get_by_runtime_id(state).unwrap();
    entry.string_id.clone()
}

/// The bolt's `AddActor` is the captured summon's, but for its id and place;
/// it leaves by itself.
#[test]
fn a_summoned_bolt_looks_like_bds_on_the_wire_and_leaves() {
    let McpePacketData::AddActorPacket(bds) = decode_current(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.71/operator/summons/lightning_bolt.bin"
    )) else {
        panic!("the captured summon");
    };
    let mut a = floor(1, Difficulty::Easy, GameMode::Creative);
    a.packets();
    lightning::summon(a.world(), AT);
    let packets = a.packets();
    let added: Vec<_> = packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::AddActorPacket(add) => Some(add),
            _ => None,
        })
        .collect();
    let [ours] = added.as_slice() else {
        panic!("{} actors added", added.len());
    };
    let mut expected = bds.clone();
    expected.target_actor_id = ours.target_actor_id.clone();
    expected.target_runtime_id = ours.target_runtime_id.clone();
    expected.position = ours.position.clone();
    assert_eq!(*ours, &expected);
    assert_eq!(
        (ours.position.x, ours.position.y, ours.position.z),
        (0.5, 64.0, 0.5)
    );
    let id = ours.target_actor_id.clone();
    a.ticks(20);
    let removed = a.packets().into_iter().any(|packet| {
        matches!(packet, McpePacketData::RemoveActorPacket(remove) if remove.target_actor_id == id)
    });
    assert!(removed, "the bolt never left");
    let mut bolts = a.world().query::<&lightning::LightningBolt>();
    assert_eq!(bolts.iter(a.world()).count(), 0);
}

#[test]
fn lightning_hurts_and_lights_what_has_no_sensor_for_it() {
    let mut a = floor(2, Difficulty::Easy, GameMode::Survival);
    a.move_player(AT + DVec3::X);
    let cow = a.adult("minecraft:cow", AT + DVec3::Z);
    let far = a.adult("minecraft:cow", AT + DVec3::Z * 6.0);
    let player = a.player;
    let health = |a: &mut Arena, who| a.world().get::<Health>(who).unwrap().current;
    let (cow_health, player_health) = (health(&mut a, cow), health(&mut a, player));
    lightning::summon(a.world(), AT);
    assert_eq!(health(&mut a, cow), cow_health - 5.0);
    assert_eq!(health(&mut a, player), player_health - 5.0);
    let hurt = *a.world().get::<LastHurt>(cow).unwrap();
    assert_eq!(hurt.cause, ActorDamageCause::Lightning);
    assert!(on_fire(&mut a, cow));
    assert!(a.world().get::<Burning>(player).is_some());
    assert!(!on_fire(&mut a, far));
    assert!(a.world().get::<LastHurt>(far).is_none());
}

/// The packs' damage sensors: a creeper charges, a pig becomes a zombified
/// piglin (not on peaceful), a mooshroom changes colour; none is hurt.
#[test]
fn lightning_changes_the_mobs_the_packs_name() {
    let mut a = floor(3, Difficulty::Easy, GameMode::Creative);
    let creeper = a.adult("minecraft:creeper", AT);
    let powered = |a: &mut Arena| {
        let flags = a.world().get::<ActorFlags>(creeper).unwrap();
        flags.get(actor_flags::POWERED).unwrap()
    };
    assert!(!powered(&mut a));
    lightning::summon(a.world(), AT);
    crate::entity::definition::apply_pending_definitions(a.world());
    assert!(powered(&mut a), "the creeper never charged");
    assert!(a.world().get::<LastHurt>(creeper).is_none());

    for (difficulty, becomes) in [
        (Difficulty::Easy, "minecraft:zombie_pigman"),
        (Difficulty::Peaceful, "minecraft:pig"),
    ] {
        let mut a = floor(4, difficulty, GameMode::Creative);
        a.adult("minecraft:pig", AT);
        lightning::summon(a.world(), AT);
        a.ticks(15);
        let mut kinds = a.world().query::<&MobKind>();
        let kinds: Vec<String> = kinds
            .iter(a.world())
            .map(|kind| kind.0.identifier.to_string())
            .collect();
        assert_eq!(kinds, [becomes], "{difficulty:?}");
    }

    let mut a = floor(5, Difficulty::Easy, GameMode::Creative);
    let mooshroom = a.adult("minecraft:mooshroom", AT);
    let colour = |a: &mut Arena| {
        let data = a.world().get::<EntityMetadata>(mooshroom).unwrap();
        appearance_id(data, jolyne::valentine::actor_data_i_ds::VARIANT)
    };
    let before = colour(&mut a);
    lightning::summon(a.world(), AT);
    crate::entity::definition::apply_pending_definitions(a.world());
    assert_ne!(colour(&mut a), before);
    assert!(a.world().get::<LastHurt>(mooshroom).is_none());
}

/// A struck pig stays a baby and keeps its name, and a named one still never
/// despawns; an unnamed one becomes a mob like any other.
#[test]
fn a_struck_pig_keeps_its_age_and_its_name() {
    for (baby, name) in [(false, Some("Percy")), (true, Some("Hamlet")), (true, None)] {
        let mut a = floor(10, Difficulty::Easy, GameMode::Creative);
        let pig = a.spawn("minecraft:pig", AT, baby);
        if let Some(name) = name {
            set_custom_name(&mut a.world().entity_mut(pig), name);
        }
        lightning::summon(a.world(), AT);
        a.ticks(15);
        let mut kinds = a.world().query_filtered::<Entity, With<MobKind>>();
        let mobs: Vec<Entity> = kinds.iter(a.world()).collect();
        let [piglin] = mobs[..] else {
            panic!("{mobs:?}");
        };
        let world = a.world();
        let kind = &world.get::<MobKind>(piglin).unwrap().0;
        assert_eq!(&*kind.identifier, "minecraft:zombie_pigman");
        assert_eq!(name_tag(world, piglin).as_deref(), name);
        let flags = world.get::<ActorFlags>(piglin).unwrap();
        assert_eq!(flags.get(actor_flags::BABY).unwrap(), baby, "{name:?}");
        assert_eq!(world.get::<Persistent>(piglin).is_some(), name.is_some());
    }
}

#[test]
fn lightning_starts_fires_on_normal_difficulty_only() {
    for (difficulty, burns) in [(Difficulty::Easy, false), (Difficulty::Normal, true)] {
        let mut a = floor(6, difficulty, GameMode::Creative);
        lightning::summon(a.world(), AT);
        let lit = block_name(&mut a, AT.floor().as_ivec3()) == "minecraft:fire";
        assert_eq!(lit, burns, "{difficulty:?}");
    }
    let mut a = floor(7, Difficulty::Normal, GameMode::Creative);
    let off = unastar_data::game_rules::GameRuleValue::Bool(false);
    a.world()
        .resource_mut::<crate::world::rules::GameRules>()
        .set_value("doFireTick", off)
        .unwrap();
    lightning::summon(a.world(), AT);
    assert_eq!(block_name(&mut a, AT.floor().as_ivec3()), "minecraft:air");
}

/// A struck rod powers a lamp beside it for a moment.
#[test]
fn a_struck_rod_gives_a_redstone_pulse() {
    let rod = IVec3::new(0, 64, 0);
    let lamp = rod + IVec3::X;
    let mut a = floor(8, Difficulty::Easy, GameMode::Creative);
    let up = crate::registry::BlockRegistry::vanilla()
        .get_by_name("minecraft:lightning_rod")
        .and_then(|entry| {
            let value = crate::registry::block::StateValue::Int(1);
            entry.with_state_value(entry.default_state_id, "facing_direction", value)
        })
        .unwrap();
    set_block(a.world(), rod, up, false);
    set_block(a.world(), lamp, block("minecraft:redstone_lamp"), false);
    a.ticks(4);
    assert_eq!(block_name(&mut a, lamp), "minecraft:redstone_lamp");
    lightning::summon(a.world(), AT + DVec3::Y);
    assert_ne!(a.world().block_at(rod), Some(up), "the rod is not powered");
    a.ticks(5);
    assert_eq!(block_name(&mut a, lamp), "minecraft:lit_redstone_lamp");
    a.ticks(15);
    assert_eq!(a.world().block_at(rod), Some(up), "the pulse never ended");
    assert_eq!(block_name(&mut a, lamp), "minecraft:redstone_lamp");
}

/// Rain puts out a burning cow and a burning player in the open, not under a
/// roof; the daylight lights no zombie the rain falls on.
#[test]
fn rain_puts_out_who_it_falls_on() {
    let stone = block("minecraft:stone");
    let roof = move |pos: IVec3| (pos.y == 79 && pos.x < 8).then_some(stone);
    let mut a = arena(9, Difficulty::Easy, GameMode::Survival, roof);
    crate::world::clock::set_time(a.world(), 6_000);
    set_weather(a.world(), Weather::lasting(WeatherState::Rain, 10_000));
    a.world().resource_mut::<TickCounter>().current += 100;
    let open = a.adult("minecraft:cow", DVec3::new(20.5, GROUND, 0.5));
    let covered = a.adult("minecraft:cow", DVec3::new(-8.5, GROUND, 0.5));
    let zombie = a.adult("minecraft:zombie", DVec3::new(24.5, GROUND, 24.5));
    let player = a.player;
    for cow in [open, covered] {
        ignite(a.world(), cow, 200);
    }
    let now = a.world().resource::<TickCounter>().current;
    ignite_player(a.world(), player, now, 200);
    a.ticks(10);
    assert!(!on_fire(&mut a, open));
    assert!(on_fire(&mut a, covered));
    assert!(!on_fire(&mut a, zombie));
    assert!(a.world().get::<Burning>(player).is_none());
}
