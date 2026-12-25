//! The effects that act when somebody is hurt or dies
//! (`entity::effects::parting`). Nothing of them is measured: these tests hold
//! the server to its own rules.

use super::*;
use crate::entity::components::{ActiveEffect, EffectType, Velocity};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::effects;
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::{HurtTimer, hurt_mob, kill_mob};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::player_life::kill_player;
use crate::registry::block::BlockId;

impl Harness {
    fn give(&mut self, actor: Entity, effect: EffectType) {
        effects::give(self.world(), actor, effect, ActiveEffect::new(0, 3600));
    }

    fn mobs(&mut self, identifier: &str) -> Vec<Entity> {
        let world = self.world();
        world
            .query::<(Entity, &MobKind)>()
            .iter(world)
            .filter(|(_, kind)| kind.0.identifier.as_ref() == identifier)
            .map(|(mob, _)| mob)
            .collect()
    }

    /// The cobwebs within two blocks of `feet`.
    fn cobwebs(&mut self, feet: DVec3) -> usize {
        let middle = feet.floor().as_ivec3();
        let world = self.world();
        (-2..=2)
            .flat_map(|x| (-2..=2).flat_map(move |y| (-2..=2).map(move |z| IVec3::new(x, y, z))))
            .filter(|offset| {
                world
                    .block_at(middle + *offset)
                    .is_some_and(|state| world.registry().is(state, BlockId::WEB))
            })
            .count()
    }
}

/// A player that dies oozing leaves two slimes of the middle size, a slime that
/// does none besides its own children.
#[test]
fn an_oozing_death_leaves_two_medium_slimes() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    h.give(player, EffectType::OOZING);
    assert!(kill_player(h.world(), player));
    let slimes = h.mobs("minecraft:slime");
    assert_eq!(slimes.len(), 2);
    for &slime in &slimes {
        let metadata = h.world().get::<EntityMetadata>(slime).unwrap();
        let size = appearance_id(metadata, jolyne::valentine::actor_data_i_ds::VARIANT);
        assert_eq!(size, Some(2));
    }
    h.give(slimes[0], EffectType::OOZING);
    assert!(kill_mob(h.world(), slimes[0]));
    assert_eq!(
        h.mobs("minecraft:slime").len(),
        2,
        "no more than there were"
    );
}

/// Two or three cobwebs where a mob died weaving, none with `mobGriefing` off.
#[test]
fn a_weaving_death_leaves_cobwebs() {
    for griefing in [true, false] {
        let mut h = harness(Difficulty::Normal);
        h.rules().mob_griefing = griefing;
        let cow = h.cow();
        let feet = h.world().get::<Position>(cow).unwrap().0;
        h.give(cow, EffectType::WEAVING);
        assert!(kill_mob(h.world(), cow));
        let webs = h.cobwebs(feet);
        if griefing {
            assert!((1..=3).contains(&webs), "{webs}");
        } else {
            assert_eq!(webs, 0);
        }
    }
}

/// The wind of a charged death throws the cow beside it away and hurts nobody.
#[test]
fn a_wind_charged_death_bursts() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    let cow = h.cow();
    let health = h.world().get::<Health>(cow).unwrap().current;
    let still = h.world().get::<Velocity>(cow).unwrap().0;
    h.give(player, EffectType::WIND_CHARGED);
    h.drain();
    assert!(kill_player(h.world(), player));
    let pushed = h.world().get::<Velocity>(cow).unwrap().0 - still;
    assert!(pushed.length() > 0.1, "{pushed}");
    assert_eq!(h.world().get::<Health>(cow).unwrap().current, health);
    let heard = h.drain().iter().any(|packet| {
        matches!(packet, McpePacketData::LevelSoundEventPacket(sound)
            if &*sound.sound_event == "breeze_wind_charge.burst")
    });
    assert!(heard);
}

/// About one hit in ten on an infested cow lets out one or two silverfish; one on
/// a silverfish none.
#[test]
fn hits_let_silverfish_out_of_the_infested() {
    let mut h = harness(Difficulty::Normal);
    let cow = h.cow();
    h.world().entity_mut(cow).insert(Health::new(10_000.0));
    let strike = |h: &mut Harness, mob: Entity| {
        let hit = Hit {
            damage: 1.0,
            cause: ActorDamageCause::Magic,
            attacker: None,
            by_player: false,
            knockback_from: None,
            knockback_power: KnockbackPower::DEFAULT,
        };
        h.world().entity_mut(mob).remove::<HurtTimer>();
        assert!(hurt_mob(h.world(), mob, hit) > 0.0);
    };
    for _ in 0..50 {
        strike(&mut h, cow);
    }
    assert!(h.mobs("minecraft:silverfish").is_empty(), "not infested");
    h.give(cow, EffectType::INFESTED);
    for _ in 0..200 {
        strike(&mut h, cow);
    }
    let out = h.mobs("minecraft:silverfish");
    assert!((10..=60).contains(&out.len()), "{}", out.len());

    let silverfish = out[0];
    h.world()
        .entity_mut(silverfish)
        .insert(Health::new(10_000.0));
    h.give(silverfish, EffectType::INFESTED);
    for _ in 0..100 {
        strike(&mut h, silverfish);
    }
    assert_eq!(h.mobs("minecraft:silverfish").len(), out.len());
}
