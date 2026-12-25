//! What powder snow, thorns, cacti, magma, wither roses and walls do to a
//! player.

use jolyne::valentine::actor_data_i_ds as ids;
use jolyne::valentine::bedrock::codec::BedrockCodec;
use jolyne::valentine::types::{DataItemEntry, DataItemEntryPayload};
use unastar_rules::ids::Enchantment;

use super::*;
use crate::entity::components::{ArmourInventory, EffectType, Effects, PlayerState};
use crate::entity::mob::environment::exposure::Freezing;
use crate::entity::mob::state::LastHurt;
use crate::entity::player_life::actor_data::PlayerActorData;
use crate::item::enchant::with_enchantments;
use crate::item::test_support::stack;
use crate::registry::BlockRegistry;

fn block(name: &str) -> u32 {
    BlockRegistry::vanilla()
        .default_state_id_by_name(name)
        .expect(name)
}

/// A survival player on normal difficulty that does not heal, with `name` in
/// the blocks of its body.
fn inside(name: &str) -> Harness {
    let mut h = harness(Difficulty::Normal);
    h.rules().natural_regeneration = false;
    let feet = HOME.floor().as_ivec3();
    for y in 0..2 {
        h.set_block(feet + IVec3::Y * y, block(name));
    }
    h
}

fn cause(h: &mut Harness) -> Option<ActorDamageCause> {
    let player = h.player;
    h.world().get::<LastHurt>(player).map(|hurt| hurt.cause)
}

fn strength(row: &DataItemEntry) -> Option<f32> {
    match &row.payload {
        DataItemEntryPayload::DataItemFloatPayload(strength)
            if row.id == ids::FREEZING_EFFECT_STRENGTH =>
        {
            Some(strength.value)
        }
        _ => None,
    }
}

/// The freezing BDS 1.26.51 sent a player that sank into powder snow, tick by
/// tick to the last bit.
#[test]
fn powder_snow_freezes_a_player_like_bds() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement.json")).unwrap();
    let bds: Vec<f32> = fixture["phases"]["powder_snow_10"]["packets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hex| {
            let hex = hex.as_str().unwrap();
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect::<Vec<u8>>()
        })
        .filter(|bytes| bytes[0] == 0x27)
        .flat_map(|bytes| {
            let packet =
                jolyne::valentine::SetActorDataPacket::decode(&mut &bytes[1..], ()).unwrap();
            packet.actor_data.data
        })
        .filter_map(|row| strength(&row))
        .collect();
    assert!(bds.len() > 30, "{}", bds.len());

    let mut h = harness(Difficulty::Normal);
    h.ticks(2);
    h.drain();
    let feet = HOME.floor().as_ivec3();
    for y in 0..2 {
        h.set_block(feet + IVec3::Y * y, block("minecraft:powder_snow"));
    }
    h.ticks(bds.len());
    let ours: Vec<f32> = h
        .drain()
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::SetActorDataPacket(packet)
                if packet.target_runtime_id.actor_runtime_id == SESSION =>
            {
                Some(&packet.actor_data.data)
            }
            _ => None,
        })
        .flatten()
        .filter_map(strength)
        .collect();
    assert_eq!(ours, bds);
}

/// Frozen through after 140 ticks, a player is hurt every 40 more, not with
/// the rule off or in leather, and thaws outside.
#[test]
fn a_frozen_player_is_hurt_until_it_leaves_the_snow() {
    let mut h = inside("minecraft:powder_snow");
    h.ticks(140 + 38);
    assert_eq!(h.health(), 20.0);
    h.ticks(4);
    assert_eq!(h.health(), 19.0);
    assert_eq!(cause(&mut h), Some(ActorDamageCause::Freezing));
    h.rules().freeze_damage = false;
    h.ticks(80);
    assert_eq!(h.health(), 19.0, "without the freezeDamage rule");

    let feet = HOME.floor().as_ivec3();
    for y in 0..2 {
        h.set_block(feet + IVec3::Y * y, *blocks::AIR);
    }
    h.ticks(72);
    let sent = |h: &mut Harness| {
        let player = h.player;
        let data = h.world().get::<PlayerActorData>(player);
        data.unwrap().sent().freezing
    };
    assert_eq!(sent(&mut h), 0.0, "thawed");

    let mut h = inside("minecraft:powder_snow");
    let player = h.player;
    h.world()
        .get_mut::<ArmourInventory>(player)
        .unwrap()
        .set_slot(3, stack("minecraft:leather_boots", 1))
        .unwrap();
    h.ticks(200);
    assert_eq!((h.health(), sent(&mut h)), (20.0, 0.0), "in leather");
}

/// Blocks that hurt whoever touches them: a hit at once and another when the
/// hurt timer lets it, nothing in creative.
#[test]
fn a_cactus_and_a_wall_hurt() {
    let mut h = inside("minecraft:cactus");
    h.tick();
    assert_eq!(h.health(), 19.0);
    assert_eq!(cause(&mut h), Some(ActorDamageCause::Contact));
    h.ticks(10);
    assert_eq!(h.health(), 18.0);

    // Half a second inside a wall.
    let mut h = inside("minecraft:stone");
    h.ticks(8);
    assert_eq!(h.health(), 20.0);
    h.ticks(3);
    // Two, as BDS 1.26.51 took from a player between two stones
    // (docs/research/technical-bds-1.26.51.md) and takes from every mob.
    assert_eq!(h.health(), 18.0);
    assert_eq!(cause(&mut h), Some(ActorDamageCause::Suffocation));
    for name in ["minecraft:glass", "minecraft:oak_leaves"] {
        let mut h = inside(name);
        h.ticks(30);
        assert_eq!(h.health(), 20.0, "{name}");
    }

    for name in ["minecraft:cactus", "minecraft:stone"] {
        let mut h = inside(name);
        h.set_mode(GameMode::Creative);
        h.ticks(30);
        assert_eq!(h.health(), 20.0, "{name} in creative");
    }
}

/// Magma burns the feet that stand on it, unless they sneak or walk in Frost
/// Walker boots, and like all fire not with the rule off.
#[test]
fn magma_hurts_who_stands_on_it() {
    let on_magma = || {
        let mut h = harness(Difficulty::Normal);
        h.rules().natural_regeneration = false;
        let under = HOME.floor().as_ivec3() - IVec3::Y;
        h.set_block(under, block("minecraft:magma"));
        h
    };
    let mut h = on_magma();
    h.tick();
    assert_eq!(h.health(), 19.0);
    assert_eq!(cause(&mut h), Some(ActorDamageCause::Magma));
    h.rules().fire_damage = false;
    h.ticks(30);
    assert_eq!(h.health(), 19.0, "without the fireDamage rule");

    let mut h = on_magma();
    let player = h.player;
    let boots = with_enchantments(
        &stack("minecraft:iron_boots", 1),
        [(Enchantment::FrostWalker, 1)],
    );
    h.world()
        .get_mut::<ArmourInventory>(player)
        .unwrap()
        .set_slot(3, boots)
        .unwrap();
    h.ticks(20);
    assert_eq!(h.health(), 20.0, "in Frost Walker boots");

    let mut h = on_magma();
    let player = h.player;
    h.world().get_mut::<PlayerState>(player).unwrap().sneaking = true;
    h.tick();
    assert_eq!(h.health(), 20.0, "sneaking");
}

/// Thorns prick a player that moves in a grown bush, not one that stands
/// still; a wither rose withers, not on peaceful.
#[test]
fn bushes_prick_and_wither_roses_wither() {
    use crate::registry::block::StateValue;
    let bush = BlockRegistry::vanilla()
        .get_by_name("minecraft:sweet_berry_bush")
        .unwrap();
    for (growth, health) in [(0, 20.0), (3, 19.0)] {
        let mut h = harness(Difficulty::Normal);
        h.rules().natural_regeneration = false;
        let state = bush
            .with_state_value(bush.default_state_id, "growth", StateValue::Int(growth))
            .unwrap();
        let feet = HOME.floor().as_ivec3();
        h.set_block(feet, state);
        h.ticks(5);
        assert_eq!(h.health(), 20.0, "standing still");
        h.put(HOME + DVec3::X * 0.1);
        h.tick();
        assert_eq!(h.health(), health, "growth {growth}");
    }

    for (difficulty, withers) in [(Difficulty::Normal, true), (Difficulty::Peaceful, false)] {
        let mut h = harness(difficulty);
        h.set_block(HOME.floor().as_ivec3(), block("minecraft:wither_rose"));
        h.ticks(2);
        let player = h.player;
        let withered = h
            .world()
            .get::<Effects>(player)
            .is_some_and(|effects| effects.has(EffectType::WITHER));
        assert_eq!(withered, withers, "{difficulty:?}");
    }
}

/// The cold slows the player as on BDS: the same modifier with the same
/// amounts, once in the first update and twice in every later one. The movement
/// simulation has the speed the client was sent.
#[test]
fn the_cold_slows_a_player_like_bds() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-movement.json")).unwrap();
    // Each update's movement entries: the speed and the modifiers' amounts.
    let slowed = |update: &jolyne::valentine::UpdateAttributesPacket| -> Vec<(f32, Vec<f32>)> {
        update
            .attribute_list
            .iter()
            .filter(|attribute| &*attribute.name == "minecraft:movement")
            .map(|attribute| {
                let amounts = attribute.modifiers.iter().map(|modifier| {
                    assert_eq!(&*modifier.name, "Freeze effect");
                    modifier.amount
                });
                (attribute.current_value, amounts.collect())
            })
            .collect()
    };
    let bds: Vec<Vec<(f32, Vec<f32>)>> = fixture["phases"]["powder_snow_10"]["packets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hex| {
            let hex = hex.as_str().unwrap();
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect::<Vec<u8>>()
        })
        .filter(|bytes| bytes[0] == 0x1d)
        .map(|bytes| {
            jolyne::valentine::UpdateAttributesPacket::decode(&mut &bytes[1..], ()).unwrap()
        })
        .map(|update| slowed(&update))
        .filter(|entries| !entries.is_empty())
        .collect();
    assert!(bds.len() > 30 && bds[0].len() == 1 && bds[1].len() == 2);

    let mut h = harness(Difficulty::Normal);
    h.ticks(2);
    h.drain();
    let feet = HOME.floor().as_ivec3();
    for y in 0..2 {
        h.set_block(feet + IVec3::Y * y, block("minecraft:powder_snow"));
    }
    h.ticks(bds.len());
    let ours: Vec<Vec<(f32, Vec<f32>)>> = h
        .drain()
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::UpdateAttributesPacket(update)
                if update.target_runtime_id.actor_runtime_id == SESSION =>
            {
                Some(slowed(update))
            }
            _ => None,
        })
        .filter(|entries| !entries.is_empty())
        .collect();
    assert_eq!(ours, bds);

    use crate::entity::player_life::authority::movement_effects_of;
    let player = h.player;
    let cold = *h.world().get::<Freezing>(player).unwrap();
    assert_eq!(movement_effects_of(None, Some(&cold)).cold, cold.0);
}
