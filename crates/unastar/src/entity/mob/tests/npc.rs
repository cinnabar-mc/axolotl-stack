//! The NPC as an actor: its native `AddActor`, that nothing hurts it, where it
//! looks, and its saved record. Who may edit it and what its buttons run is in
//! `server::game::privilege_tests::npc`.

use glam::DVec3;
use unastar_data::actor_components::body::ActorDamageCause;

use super::facets::{Arena, SURFACE, floor};
use super::hostile::{assert_add_actor_matches, native};
use crate::entity::components::{GameMode, Health, OnGround, Rotation};
use crate::entity::mob::combat::{self, fire};
use crate::entity::mob::components::KnockbackPower;
use crate::entity::mob::events::is_family;
use crate::entity::mob::npc::Npc;
use crate::entity::mob::*;
use crate::world::rules::Difficulty;

const NPC: &str = "minecraft:npc";
const GROUND: DVec3 = DVec3::new(0.5, SURFACE, 0.5);

fn arena() -> Arena {
    floor(150, Difficulty::Normal, GameMode::Creative)
}

/// Its box, speed, attributes and what clients draw its screen from.
#[test]
fn a_new_npc_matches_the_native_summon() {
    let native = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/npc.bin"
    ));
    let mut a = arena();
    let feet = DVec3::new(
        f64::from(native.position.x),
        f64::from(native.position.y),
        f64::from(native.position.z),
    );
    let npc = a.adult(NPC, feet);
    assert_add_actor_matches(a.world(), NPC, npc, &native);
}

/// `damage_sensor` (every cause deals none), `fire_immune`, `persistent`,
/// `physics`, `type_family`, and `loot`, whose table is empty.
#[test]
fn an_npc_falls_to_the_ground_and_nothing_hurts_or_removes_it() {
    let mut a = arena();
    let npc = a.adult(NPC, GROUND + DVec3::Y * 6.0);
    a.ticks(60);
    assert!((a.feet(npc).y - SURFACE).abs() < 1e-9);
    let world = a.world();
    assert!(world.get::<OnGround>(npc).unwrap().0);
    for cause in [
        ActorDamageCause::EntityAttack,
        ActorDamageCause::Fall,
        ActorDamageCause::Lava,
        ActorDamageCause::Magic,
    ] {
        let hit = combat::Hit {
            damage: 1000.0,
            cause,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        assert_eq!(combat::hurt_mob(world, npc, hit), 0.0, "{cause:?}");
    }
    assert_eq!(world.get::<Health>(npc).unwrap().current, 20.0);
    fire::ignite(world, npc, 100);
    assert!(!fire::is_burning(world, npc));
    assert!(is_family(world, npc, "npc") && is_family(world, npc, "mob"));
    assert!(!is_family(world, npc, "villager"));
    a.move_player(DVec3::new(200.5, SURFACE, 0.5));
    a.ticks(200);
    assert!(a.world().get_entity(npc).is_ok(), "far from every player");
    a.packets();
    let player = a.player;
    let killed = crate::command::execute(
        a.world(),
        crate::command::CommandSource::server(),
        "kill @e[type=npc]",
    );
    assert!(killed.is_success(), "{killed:?}");
    a.ticks(40);
    assert!(a.world().get_entity(npc).is_err(), "a command removes it");
    assert!(a.take_drops().is_empty());
    assert!(a.world().get_entity(player).is_ok());
}

/// `behavior.look_at_player`, six blocks far: it turns its head, not its body.
#[test]
fn an_npc_looks_at_a_player_near_it() {
    let mut a = arena();
    let npc = a.adult(NPC, GROUND);
    a.move_player(GROUND + DVec3::X * 4.0);
    let looked = (0..2400).any(|_| {
        a.ticks(1);
        let rotation = *a.world().get::<Rotation>(npc).unwrap();
        // East is yaw -90.
        (rotation.head_yaw + 90.0).abs() < 1.0 && rotation.yaw.abs() < 1e-6
    });
    assert!(looked);
}

#[test]
fn an_npc_keeps_what_it_says_over_a_reload() {
    let mut a = arena();
    let npc = a.adult(NPC, GROUND);
    let mut state = a.world().get::<Npc>(npc).unwrap().clone();
    assert_eq!((&*state.name, &*state.text), ("NPC", ""));
    state.name = "Guide".to_owned();
    state.text = "Where to?".to_owned();
    state.actions = r#"[{"button_name":"Spawn","data":[{"cmd_line":"tp @initiator 0 64 0","cmd_ver":1}],"mode":0,"text":"","type":1}]"#
        .parse()
        .unwrap();
    let world = a.world();
    world.entity_mut(npc).insert(state.clone());
    let record = persistence::encode_for_tests(world, npc);
    world.despawn(npc);
    let restored = persistence::restore_mob(world, &record).unwrap();
    assert_eq!(world.get::<Npc>(restored), Some(&state));
}
