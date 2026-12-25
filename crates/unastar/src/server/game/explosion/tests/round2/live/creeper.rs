//! What a creeper's explosion deals, from the creeper on: pigs around it and
//! a player at every difficulty, normal and charged, against BDS 1.26.51
//! (`creeper_hits.json`, `creeper_player.json`).

use std::collections::BTreeMap;

use super::*;
use crate::command::CommandSource;
use crate::entity::components::PhysicsBody;
use crate::entity::mob::{SpawnCause, spawn_mob};

const CREEPER: &str = "minecraft:creeper";

fn event(h: &mut Replay, name: &str) {
    let line = format!("event entity @e[type={CREEPER}] {name}");
    let output = crate::command::execute(h.world(), CommandSource::server(), &line);
    assert!(output.is_success(), "{name}");
}

/// Blow a creeper up at `feet`, as its fuse does. Without mobGriefing: the
/// floor stays for the next one.
fn blow_up(h: &mut Replay, feet: DVec3, charged: bool) -> Entity {
    set_rule(h, GameRule::MobGriefing, false);
    let creeper = spawn_mob(h.world(), CREEPER, feet, 0.0, SpawnCause::Spawned).unwrap();
    crate::entity::definition::apply_pending_definitions(h.world());
    if charged {
        event(h, "minecraft:become_charged");
    }
    event(h, "minecraft:start_exploding");
    explode_actor(h.world(), creeper);
    assert!(
        h.world().get_entity(creeper).is_err(),
        "the creeper is gone"
    );
    creeper
}

/// A pig that is no baby, 0.9 wide.
fn grown_pig(world: &mut World, at: DVec3) -> Entity {
    loop {
        let pig = spawn_mob(world, "minecraft:pig", at, 0.0, SpawnCause::Spawned).unwrap();
        crate::entity::definition::apply_pending_definitions(world);
        if world.get::<PhysicsBody>(pig).unwrap().width > 0.8 {
            return pig;
        }
        world.despawn(pig);
    }
}

/// Pigs take BDS's damage at every distance: the falloff starts 1.62 above the
/// creeper's feet. A case is three blasts; one pig of the 48 was not hit by
/// every ray, so the most a case took counts.
#[test]
fn creepers_hurt_pigs_like_bds() {
    let mut cases: BTreeMap<(String, [i64; 3]), f64> = BTreeMap::new();
    for row in table::<HitRow>("creeper_hits") {
        let (kind, offset, _): (String, [i64; 3], u32) =
            serde_json::from_value(row.name[0].clone()).unwrap();
        // The table's TNT is the control `tnt_knock.json` replays.
        if kind == "tnt" {
            continue;
        }
        let event = row.damage_events.iter().find(|event| event.kind == "pig");
        let dealt = event.map_or(0.0, |event| event.damage);
        let most = cases.entry((kind, offset)).or_default();
        *most = most.max(dealt);
    }
    assert_eq!(cases.len(), 16);
    let mut h = server(Difficulty::Normal);
    let player = h.player;
    *h.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    let mut wrong = Vec::new();
    for ((kind, [x, y, z]), bds) in cases {
        let at = FEET + DVec3::new(x as f64, y as f64, z as f64);
        let world = h.world();
        let pig = grown_pig(world, at);
        world.entity_mut(pig).insert(Health::new(HEALTH));
        blow_up(&mut h, FEET, kind == "charged");
        let world = h.world();
        let left = world.get::<Health>(pig).unwrap().current;
        let ours = f64::from(HEALTH - left);
        world.despawn(pig);
        if (ours - bds).abs() > 0.01 {
            wrong.push(format!("{kind} {x} {y} {z}: BDS {bds}, unastar {ours:.4}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A creeper in water hurts a player for nothing, still knocking it back and
/// pushing it, as BDS's TNT does (`tnt_water.json`), at every difficulty but
/// peaceful. That no damage is to scale is no reason to drop the hit.
#[test]
fn a_creeper_in_water_knocks_a_player_back() {
    for difficulty in [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard] {
        let mut h = server(difficulty);
        let player = h.player;
        let feet = FEET - DVec3::X * 3.0;
        h.set(feet.floor().as_ivec3(), "minecraft:water");
        h.drain();
        assert!(in_water(h.world(), feet));
        let creeper = blow_up(&mut h, feet, false);
        assert_eq!(lost(&mut h), 0.0, "{difficulty:?}");
        let hurt = h.world().get::<LastHurt>(player).expect("hurt");
        assert_eq!(hurt.cause, ActorDamageCause::EntityExplosion);
        assert_eq!(hurt.attacker, Some(creeper));
        let motions = motions(&mut h);
        assert_eq!(motions.len(), 2, "{difficulty:?}: {motions:?}");
        assert!(motions[0].x > 0.39, "knocked back: {motions:?}");
        assert!(motions[1].x > motions[0].x + 0.1, "pushed: {motions:?}");
    }
}

/// A player beside a creeper takes BDS's damage, scaled by the difficulty as a
/// mob's hit is, is sent BDS's motions, and the creeper is its attacker.
#[test]
fn creepers_hurt_players_like_bds_at_every_difficulty() {
    let mut h = server(Difficulty::Easy);
    let player = h.player;
    let rows = table::<HitRow>("creeper_player");
    assert_eq!(rows.len(), 40);
    let mut failures = Vec::new();
    for row in &rows {
        let (kind, distance, difficulty, _): (String, f64, String, u32) =
            serde_json::from_value(row.name[0].clone()).unwrap();
        h.world()
            .insert_resource(Difficulty::from_name(&difficulty).unwrap());
        unhurt(&mut h);
        let creeper = blow_up(&mut h, FEET - DVec3::X * distance, kind == "charged");
        let damage = lost(&mut h);
        let attacker = h.world().get::<LastHurt>(player).map(|hurt| hurt.attacker);
        assert_eq!(attacker, (damage > 0.0).then_some(Some(creeper)));
        let motions = motions(&mut h);
        failures.extend(differs(row, damage, &motions));
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
