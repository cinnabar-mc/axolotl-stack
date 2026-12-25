//! The sound of every item `/replaceitem` puts on a player, a cow and a zombie,
//! and where it comes from, against BDS 1.26.51
//! (`testdata/bds-equip-sounds.json`).

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::McpePacketData;
use serde::Deserialize;

use crate::command::exec::test_support::Harness;
use crate::ecs::TickCounter;
use crate::entity::geometry::feet_position;
use crate::entity::mob::MobKind;
use crate::entity::mob::net::sound::flush_synced_sounds;

#[derive(Deserialize)]
struct Fixture {
    /// The item and its sound, the same on all three.
    sounds: Vec<(String, Option<String>)>,
    places: Vec<Place>,
}

#[derive(Deserialize)]
struct Place {
    who: String,
    slot: String,
    above: f64,
    ahead: f64,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../testdata/bds-equip-sounds.json")).unwrap()
}

/// A player, a cow and a zombie, all facing +z.
struct Stage {
    h: Harness,
    player: Entity,
}

impl Stage {
    fn new() -> Self {
        let mut h = Harness::new();
        let player = h.player("Holder", true);
        h.view_chunk(player);
        for summon in [
            "summon cow 8 64 8 0 0 minecraft:spawn_adult",
            "summon zombie 8 64 4 0 0 minecraft:as_adult",
        ] {
            assert!(h.run(player, summon).is_success(), "{summon}");
        }
        Self { h, player }
    }

    fn actor(&mut self, who: &str) -> Entity {
        if who == "player" {
            return self.player;
        }
        let world = self.h.world();
        let identifier = format!("minecraft:{who}");
        world
            .query::<(Entity, &MobKind)>()
            .iter(world)
            .find(|(_, kind)| *kind.0.identifier == *identifier)
            .map(|(entity, _)| entity)
            .expect("summoned")
    }

    /// Put `item` on `who`: the sounds its viewers hear, and where.
    fn put(&mut self, who: &str, slot: &str, item: &str) -> Vec<(String, DVec3)> {
        self.h.sent(self.player);
        let target = match who {
            "player" => "@s".to_owned(),
            mob => format!("@e[type={mob}]"),
        };
        let line = format!("replaceitem entity {target} slot.{slot} 0 {item}");
        assert!(self.h.run(self.player, &line).is_success(), "{line}");
        let world = self.h.world();
        world.resource_mut::<TickCounter>().current += 1;
        flush_synced_sounds(world);
        self.h
            .sent(self.player)
            .into_iter()
            .filter_map(|packet| match packet {
                McpePacketData::LevelSoundEventPacket(sound) => {
                    let at = &sound.position;
                    let at = DVec3::new(f64::from(at.x), f64::from(at.y), f64::from(at.z));
                    Some(((*sound.sound_event).to_owned(), at))
                }
                _ => None,
            })
            .collect()
    }
}

/// The slot `item` is put on in, by its name.
fn slot_of(item: &str) -> &'static str {
    match item {
        "shield" | "totem_of_undying" => "weapon.offhand",
        "iron_sword" => "weapon.mainhand",
        "elytra" => "armor.chest",
        item if item.ends_with("_chestplate") => "armor.chest",
        item if item.ends_with("_leggings") => "armor.legs",
        item if item.ends_with("_boots") => "armor.feet",
        _ => "armor.head",
    }
}

#[test]
fn every_item_sounds_as_on_bds() {
    let fixture = fixture();
    assert_eq!(fixture.sounds.len(), 35);
    let mut stage = Stage::new();
    for who in ["player", "cow", "zombie"] {
        for (item, bds) in &fixture.sounds {
            let heard = stage.put(who, slot_of(item), item);
            let heard: Vec<&str> = heard.iter().map(|(sound, _)| sound.as_str()).collect();
            let bds: Vec<&str> = bds.as_deref().into_iter().collect();
            assert_eq!(heard, bds, "{item} on the {who}");
        }
    }
}

#[test]
fn equip_sounds_come_from_where_they_do_on_bds() {
    let mut stage = Stage::new();
    for place in fixture().places {
        let item = match place.slot.as_str() {
            "armor.head" => "diamond_helmet",
            "armor.chest" => "diamond_chestplate",
            "armor.legs" => "diamond_leggings",
            "armor.feet" => "diamond_boots",
            "weapon.offhand" => "shield",
            other => panic!("{other}"),
        };
        let heard = stage.put(&place.who, &place.slot, item);
        let [(_, at)] = heard.as_slice() else {
            panic!("{} {}: {heard:?}", place.who, place.slot);
        };
        let actor = stage.actor(&place.who);
        let feet = feet_position(stage.h.world(), actor).unwrap();
        let bds = feet + DVec3::new(0.0, place.above, place.ahead);
        assert!(
            at.abs_diff_eq(bds, 1e-3),
            "{} {}: BDS {bds}, ours {at}",
            place.who,
            place.slot
        );
    }
}
