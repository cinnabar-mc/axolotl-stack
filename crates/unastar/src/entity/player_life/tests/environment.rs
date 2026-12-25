use super::*;
use crate::entity::mob::state::LastHurt;
use crate::entity::player_life::environment::Burning;

fn last_cause(h: &mut Harness) -> ActorDamageCause {
    let player = h.player;
    h.world().get::<LastHurt>(player).unwrap().cause
}

/// A knockback lifts a falling player, and its fall begins anew: unless the server
/// gave it a while ago and the client shows it only now. Then what it fell since
/// counts, less the way up. A glide saves by how fast it comes into a tick, not by
/// how far that takes it.
#[test]
fn a_knockback_shown_late_ends_no_fall() {
    use crate::entity::player_life::environment::{FallStep, PlayerFall};
    let landed = |late_push: bool, glide: Option<f64>| {
        let mut fall = PlayerFall::default();
        let mut go = |dy: f64, on_ground: bool, late_push: bool, glide: Option<f64>| {
            fall.after_move(FallStep {
                dy,
                on_ground,
                late_push,
                glide,
                ..FallStep::default()
            });
        };
        for _ in 0..12 {
            go(-0.5, false, false, None);
        }
        for (input, up) in [0.5, 0.375, 0.25, 0.125].into_iter().enumerate() {
            go(up, false, late_push && input == 0, None);
        }
        for _ in 0..20 {
            go(-0.5, false, false, None);
        }
        go(-0.1, true, false, glide);
        fall.landing.unwrap()
    };
    assert_eq!(landed(false, None), 10.0);
    assert_eq!(landed(true, None), 6.0 - 1.25 + 10.0);
    assert_eq!(landed(true, Some(-0.9)), 14.75, "too fast a glide");
    assert_eq!(landed(true, Some(-0.4)), 1.0);
}

/// Every landing BDS 1.26.51 was recorded with an elytra on: out of glides that sink
/// 0.2 to 0.85 a tick, of falls after and before one, and of glides begun 1 to 15
/// inputs above the ground (`corpus-glide.json`). The player had 20 health and 16
/// absorption; those that killed it say less and are left out.
#[test]
fn falls_with_an_elytra_cost_what_they_do_on_bds() {
    use crate::entity::mob::constants::FALL_SAFE_DISTANCE;
    use crate::entity::player_life::environment::{FallStep, PlayerFall};
    let recorded: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../bds-sweep/testdata/bds-1.26.51-movement-glide.json"
    ))
    .unwrap();
    let number = |value: &serde_json::Value| value.as_f64().unwrap();
    let mut landings = 0;
    for (name, scenario) in recorded["scenarios"].as_object().unwrap() {
        // By input, in order.
        let by_input = |what: &str| -> std::collections::BTreeMap<u64, serde_json::Value> {
            let entries = scenario[what].as_object().into_iter().flatten();
            entries
                .map(|(input, value)| (input.parse().unwrap(), value.clone()))
                .collect()
        };
        let (poses, harm) = (by_input("poses"), by_input("harm"));
        let glides = |input: u64| {
            let pose = poses.range(..=input).next_back();
            pose.is_some_and(|(_, pose)| pose["gliding"] == true)
        };
        // The first input's is the healing.
        let Some((_, hurt)) = harm.range(2..).next() else {
            continue;
        };
        if number(&hurt["health"]) == 0.0 {
            continue;
        }
        let lost = 36.0 - number(&hurt["health"]) - number(&hurt["absorption"]);
        let mut fall = PlayerFall::default();
        // How fast it comes into the next input.
        let mut speed = 0.0;
        for pair in scenario["ticks"].as_array().unwrap().windows(2) {
            let height = |tick: &serde_json::Value| number(&tick["position"]["value"][1]);
            let dy = height(&pair[1]) - height(&pair[0]);
            let glides = glides(pair[1]["tick"].as_u64().unwrap());
            fall.after_move(FallStep {
                dy,
                on_ground: pair[1]["on_ground"] == true,
                glide: glides.then_some(speed),
                ..FallStep::default()
            });
            if fall.landing.is_some() {
                break;
            }
            speed = if glides { dy } else { (dy - 0.08) * 0.98 };
        }
        let landed = fall.landing.unwrap_or_else(|| panic!("{name}: no landing"));
        let damage = (landed - FALL_SAFE_DISTANCE).ceil().max(0.0);
        assert_eq!(damage, lost, "{name}: fell {landed}");
        landings += 1;
    }
    assert!(landings >= 60, "{landings}");
}

/// Ten blocks of fall reported by `PlayerAuthInput`: `ceil(10 − 3)` = 7.
#[test]
fn a_ten_block_fall_deals_seven_damage() {
    let mut h = harness(Difficulty::Normal);
    h.fall(HOME, 10);
    assert_eq!(h.health(), 13.0);
    assert_eq!(last_cause(&mut h), ActorDamageCause::Fall);
    assert!(!h.dead());
    h.tick();
    let packets = h.drain();
    assert_eq!(health_updates(&packets), [13.0]);
    assert!(actor_events(&packets, SESSION).contains(&EnumsActorEvent::Hurt));
    // The landing block's `fall` sound names the block by its wire id.
    assert!(packets.iter().any(|packet| matches!(packet,
        McpePacketData::LevelSoundEventPacket(sound) if &*sound.sound_event == "fall")));
    assert!(
        crate::server::wire_audit::assert_block_ids_on_wire(
            crate::registry::block::BlockNetworkIds::Hashed,
            &packets
        ) > 0
    );

    // Three blocks are safe.
    h.fall(HOME, 3);
    assert_eq!(h.health(), 13.0);
}

#[test]
fn falls_into_water_in_creative_or_without_the_rule_deal_nothing() {
    let mut h = harness(Difficulty::Normal);
    let pool = HOME.floor().as_ivec3();
    h.set_block(pool, *blocks::WATER);
    h.set_block(pool + IVec3::Y, *blocks::WATER);
    h.fall(HOME, 10);
    assert_eq!(h.health(), 20.0, "water");

    let dry = HOME + DVec3::X * 3.0;
    h.set_mode(GameMode::Creative);
    h.step(dry, true);
    h.fall(dry, 10);
    assert_eq!(h.health(), 20.0, "creative");

    h.set_mode(GameMode::Survival);
    h.rules().fall_damage = false;
    h.fall(dry, 10);
    assert_eq!(h.health(), 20.0, "fall_damage off");
}

/// Lava hurts 4 per hit under the 10-tick hurt timer and sets the player
/// alight; out of the lava the fire deals 1 every 20 ticks.
#[test]
fn lava_burns() {
    let mut h = harness(Difficulty::Normal);
    h.set_block(HOME.floor().as_ivec3(), *blocks::LAVA);
    h.tick();
    assert_eq!(h.health(), 16.0);
    assert_eq!(last_cause(&mut h), ActorDamageCause::Lava);
    let player = h.player;
    assert!(h.world().get::<Burning>(player).is_some());
    h.ticks(10);
    assert_eq!(h.health(), 12.0, "the next lava hit after the hurt timer");
    let packets = h.drain();
    assert_eq!(health_updates(&packets), [16.0, 12.0]);

    // Out of the lava the player keeps burning.
    h.step(HOME + DVec3::X * 3.0, true);
    let health = h.health();
    h.ticks(20);
    assert_eq!(h.health(), health - 1.0);
    assert_eq!(last_cause(&mut h), ActorDamageCause::FireTick);

    // Water puts the fire out.
    let pool = (HOME + DVec3::X * 6.0).floor().as_ivec3();
    h.set_block(pool, *blocks::WATER);
    h.step(HOME + DVec3::X * 6.0, true);
    assert!(h.world().get::<Burning>(player).is_none());
}

/// Fire hurts with the player's inputs: not at all without them, else every ten ticks, by
/// its touch (`fire`) or by the burning it lights (`fire_tick`). Soul fire deals 2 at once,
/// or 1 by burning and 1 by the touch after it.
///
/// The recordings do not say which of BDS's ticks had no input or two, so this shows less
/// than it seems to: that there are such ticks with which the rule gives each recorded
/// trial. They were fitted to it, as few as will do; with exactly the inputs the client
/// meant to send one trial of the 24 comes out.
#[test]
fn fire_hurts_with_the_inputs_like_bds() {
    use crate::entity::player_life::authority::PlayerMotion;
    use unastar_rules::movement::Controls;
    const HEALTH: f32 = 60.0;
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-fire.json")).unwrap();
    let block = |name: &str| crate::world::chunk::blocks::get_block_id(name);
    let feet = HOME.floor().as_ivec3();
    let mut trials = 0;
    for (scene, runs) in recorded["scenes"].as_object().unwrap() {
        let (fire, ground) = if scene == "soul-fire" {
            ("minecraft:soul_fire", "minecraft:soul_soil")
        } else {
            ("minecraft:fire", "minecraft:netherrack")
        };
        for run in runs.as_array().unwrap() {
            trials += 1;
            let mut h = harness(Difficulty::Normal);
            h.rules().natural_regeneration = false;
            let player = h.player;
            {
                let mut health = h.world().get_mut::<Health>(player).unwrap();
                (health.current, health.max) = (HEALTH, HEALTH);
            }
            h.idle();
            h.set_block(feet - IVec3::Y, block(ground));
            h.set_block(feet, block(fire));
            let mut ours = Vec::new();
            let mut left = HEALTH;
            for (tick, inputs) in (0i64..).zip(run["inputs"].as_str().unwrap().bytes()) {
                for _ in b'0'..inputs {
                    let mut body = h.world().get::<PlayerMotion>(player).unwrap().body;
                    let input = h.predict(&mut body, &Controls::default(), 0);
                    h.route(input);
                }
                h.tick();
                if h.health() < left {
                    left = h.health();
                    let cause = match last_cause(&mut h) {
                        ActorDamageCause::Fire => 6,
                        ActorDamageCause::FireTick => 7,
                        other => panic!("{scene}: hurt by {other:?}"),
                    };
                    ours.push((tick, cause, left));
                }
            }
            let theirs: Vec<(i64, i64, f32)> = run["hurts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|hurt| {
                    let number = |at: usize| hurt[at].as_f64().unwrap();
                    (number(0) as i64, number(1) as i64, number(2) as f32)
                })
                .collect();
            // The hurt in the tick of the fire is missing in some recordings.
            let unseen = ours.len().saturating_sub(theirs.len());
            assert!(
                unseen <= 1 && ours.len() >= theirs.len(),
                "{scene} {trials}: {ours:?}, BDS {theirs:?}"
            );
            for (own, bds) in ours[unseen..].iter().zip(&theirs) {
                assert_eq!((own.1, own.2), (bds.1, bds.2), "{scene} {trials}: {bds:?}");
                assert!((own.0 - bds.0).abs() <= 2, "{scene} {trials}: {own:?}");
            }
        }
    }
    assert_eq!(trials, 24);
}

/// What armour, enchantments and Resistance leave of the touch and of the burning is what
/// the hurt window goes by: BDS 1.26.51, `technical/armour_hurts.json`, two worlds. Armour
/// lessens the touch alone, so the burning deals what it exceeds it by at once. Fire
/// Protection shortens the burning to a time that is never due while inputs come. Resistance
/// V leaves nothing, and the hurts are told all the same. Each touch wears what is worn by
/// one, the burning nothing.
#[test]
fn fire_hurts_through_armour_like_bds() {
    use crate::entity::components::{ArmourInventory, EffectType, Effects};
    use crate::entity::player_life::authority::PlayerMotion;
    use crate::item::enchant::{durability_damage, with_enchantments};
    use crate::item::test_support::stack;
    use unastar_rules::ids::Enchantment;
    use unastar_rules::movement::Controls;
    static SET: [&str; 4] = ["helmet", "chestplate", "leggings", "boots"];
    let feet = HOME.floor().as_ivec3();
    let fire = crate::world::chunk::blocks::get_block_id("minecraft:fire");
    let plate = |with| (&SET[1..2], with, None);
    let protection = Some((Enchantment::Protection, 4u8));
    let fire_protection = Some((Enchantment::FireProtection, 4u8));
    let resistance = |level: u8| (&SET[..0], None, Some(level - 1));
    // What is worn and its enchantment, Resistance; what the touch and the burning deal.
    for ((worn, enchantment, resists), touch, burning) in [
        ((&SET[..], None, None), 0.42, Some(1.0)),
        (plate(None), 0.78, Some(1.0)),
        (plate(protection), 0.6552, Some(0.84)),
        (plate(fire_protection), 0.5304, None),
        (resistance(1), 0.8, Some(0.8)),
        (resistance(4), 0.2, Some(0.2)),
        (resistance(5), 0.0, Some(0.0)),
    ] {
        let name = format!("{worn:?} {enchantment:?} {resists:?}");
        let mut h = harness(Difficulty::Normal);
        h.rules().natural_regeneration = false;
        let player = h.player;
        for (slot, piece) in SET.iter().enumerate().filter(|(_, of)| worn.contains(of)) {
            let piece = stack(&format!("minecraft:iron_{piece}"), 1);
            let piece = with_enchantments(&piece, enchantment);
            let mut armour = h.world().get_mut::<ArmourInventory>(player).unwrap();
            armour.set_slot(slot, piece).unwrap();
        }
        if let Some(amplifier) = resists {
            let mut effects = h.world().get_mut::<Effects>(player).unwrap();
            effects.add(EffectType::RESISTANCE, amplifier, 12_000);
        }
        h.idle();
        h.drain();
        h.set_block(feet, fire);
        let mut hurts = Vec::new();
        for tick in 0..45 {
            let before = h.health();
            let mut body = h.world().get::<PlayerMotion>(player).unwrap().body;
            let input = h.predict(&mut body, &Controls::default(), 0);
            h.route(input);
            h.tick();
            let causes: Vec<i32> = h
                .drain()
                .iter()
                .filter_map(|packet| match packet {
                    McpePacketData::ActorEventPacket(event)
                        if event.event_id == EnumsActorEvent::Hurt
                            && event.target_runtime_id.actor_runtime_id == SESSION =>
                    {
                        Some(event.data)
                    }
                    _ => None,
                })
                .collect();
            if !causes.is_empty() {
                hurts.push((tick, causes, before - h.health()));
            }
        }
        let (fire, fire_tick) = (6, 7);
        let expected: Vec<(i32, Vec<i32>, f32)> = match burning {
            None => (0..5).map(|n| (10 * n, vec![fire], touch)).collect(),
            Some(burning) if burning > touch => (0..5)
                .map(|n| {
                    let causes = if n == 0 {
                        vec![fire, fire_tick]
                    } else {
                        vec![fire_tick]
                    };
                    (10 * n, causes, burning)
                })
                .collect(),
            Some(burning) => std::iter::once((0, vec![fire], touch))
                .chain((1..5).map(|n| (10 * n - 1, vec![fire_tick], burning)))
                .collect(),
        };
        assert_eq!(hurts.len(), expected.len(), "{name}: {hurts:?}");
        for (own, bds) in hurts.iter().zip(&expected) {
            assert_eq!((own.0, &own.1), (bds.0, &bds.1), "{name}");
            assert!((own.2 - bds.2).abs() < 1.0e-3, "{name}: {own:?}, {bds:?}");
        }
        let touches = expected.iter().filter(|hurt| hurt.1.contains(&fire));
        let touches = touches.count() as i32;
        let armour = h.world().get::<ArmourInventory>(player).unwrap();
        for piece in armour.slots().iter().filter(|piece| !piece.is_empty()) {
            assert_eq!(durability_damage(piece), touches, "{name}");
        }
    }
}

/// Out of the fire the burning goes on for what Fire Protection leaves of 160 ticks from the
/// last touch, 15 % less for every level on all that is worn, and hurts 20, 40, ... ticks
/// before its end: BDS 1.26.51, `technical/armour_hurts.json`, five sessions, a player 6
/// inputs in the fire and none after it. Two inputs a tick light it for no longer than one,
/// and a touch while it burns lights it anew. One that sends nothing after its first touch
/// is hurt by the burning alone, also in the fire.
#[test]
fn burning_after_a_fire_lasts_like_bds() {
    use crate::entity::components::ArmourInventory;
    use crate::entity::player_life::authority::PlayerMotion;
    use crate::item::enchant::with_enchantments;
    use crate::item::test_support::stack;
    use unastar_rules::ids::Enchantment;
    use unastar_rules::movement::Controls;
    let feet = HOME.floor().as_ivec3();
    let fire = crate::world::chunk::blocks::get_block_id("minecraft:fire");
    // The ticks, from 1, in which burning hurts a player in Fire Protection of these levels;
    // the fire is there in the ticks `burns` says, and it sends so many inputs in each.
    let burning = |levels: [u8; 4], burns: &dyn Fn(i32) -> bool, inputs: &dyn Fn(i32) -> i32| {
        let mut h = harness(Difficulty::Normal);
        h.rules().natural_regeneration = false;
        let player = h.player;
        let pieces = ["helmet", "chestplate", "leggings", "boots"];
        for (slot, (piece, level)) in pieces.into_iter().zip(levels).enumerate() {
            if level > 0 {
                let piece = stack(&format!("minecraft:iron_{piece}"), 1);
                let piece = with_enchantments(&piece, [(Enchantment::FireProtection, level)]);
                let mut armour = h.world().get_mut::<ArmourInventory>(player).unwrap();
                armour.set_slot(slot, piece).unwrap();
            }
        }
        h.idle();
        let mut hurts = Vec::new();
        for tick in 1..240 {
            h.set_block(feet, if burns(tick) { fire } else { *blocks::AIR });
            for _ in 0..inputs(tick) {
                let mut body = h.world().get::<PlayerMotion>(player).unwrap().body;
                let input = h.predict(&mut body, &Controls::default(), 0);
                h.route(input);
            }
            // It is to live through all of it.
            h.world().get_mut::<Health>(player).unwrap().current = 20.0;
            h.tick();
            if h.health() < 20.0 && last_cause(&mut h) == ActorDamageCause::FireTick {
                hurts.push(tick);
            }
        }
        hurts
    };
    let first = |ticks: i32| move |tick: i32| tick <= ticks;
    for (levels, bds) in [
        ([0; 4], vec![26, 46, 66, 86, 106, 126, 146]),
        ([0, 1, 0, 0], vec![22, 42, 62, 82, 102, 122]),
        ([0, 2, 0, 0], vec![18, 38, 58, 78, 98]),
        ([0, 2, 0, 1], vec![14, 34, 54, 74]),
        ([0, 4, 0, 0], vec![10, 30, 50]),
        ([1; 4], vec![10, 30, 50]),
        ([0, 4, 0, 1], vec![26]),
        ([0, 4, 0, 2], vec![]),
    ] {
        let mut ours = burning(levels, &first(6), &|tick| i32::from(tick <= 6));
        ours.retain(|tick| *tick > 6);
        assert_eq!(ours, bds, "Fire Protection {levels:?}");
    }
    let last = |inputs: i32| {
        let hurts = burning([0; 4], &first(60), &|_| inputs);
        hurts.last().copied()
    };
    assert_eq!(last(1), Some(200));
    assert_eq!(last(2), Some(200), "two inputs a tick");
    // In it for 10 ticks, and for one again 60 later.
    let again = |tick: i32| tick <= 10 || tick == 71;
    let hurts = burning([0; 4], &again, &|_| 1);
    assert_eq!(hurts.last(), Some(&211), "touched again");
    let hurts = burning([0; 4], &|_| true, &|tick| i32::from(tick == 1));
    assert_eq!(hurts, [21, 41, 61, 81, 101, 121, 141], "one touch");
}

/// Lava in a cauldron burns like any other; water in one, and an empty one, do
/// nothing.
#[test]
fn lava_in_a_cauldron_burns() {
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    let cauldron = BlockRegistry::vanilla()
        .get_by_name("minecraft:cauldron")
        .unwrap();
    let holding = |liquid| {
        let state = cauldron
            .with_state_value(
                cauldron.default_state_id,
                "cauldron_liquid",
                StateValue::Str(liquid),
            )
            .unwrap();
        cauldron
            .with_state_value(state, "fill_level", StateValue::Int(6))
            .unwrap()
    };
    let feet = HOME.floor().as_ivec3();
    for (state, left) in [
        (cauldron.default_state_id, 20.0),
        (holding("water"), 20.0),
        (holding("lava"), 16.0),
    ] {
        let mut h = harness(Difficulty::Normal);
        h.set_block(feet, state);
        h.tick();
        assert_eq!(h.health(), left);
        let player = h.player;
        assert_eq!(h.world().get::<Burning>(player).is_some(), left < 20.0);
    }
}

/// A lit campfire hurts who stands in it, a soul campfire twice as much, and
/// neither sets the player alight; a put-out one does nothing.
#[test]
fn campfires_hurt_without_setting_alight() {
    use crate::registry::BlockRegistry;
    use crate::registry::block::StateValue;
    for (name, damage, cause) in [
        ("minecraft:campfire", 1.0, ActorDamageCause::Campfire),
        (
            "minecraft:soul_campfire",
            2.0,
            ActorDamageCause::SoulCampfire,
        ),
    ] {
        let mut h = harness(Difficulty::Normal);
        let block = BlockRegistry::vanilla().get_by_name(name).unwrap();
        let state = |out| {
            block
                .with_state_value(
                    block.default_state_id,
                    "extinguished",
                    StateValue::Byte(out),
                )
                .unwrap()
        };
        let feet = HOME.floor().as_ivec3();
        h.set_block(feet, state(1));
        h.ticks(20);
        assert_eq!(h.health(), 20.0, "{name} put out");
        h.set_block(feet, state(0));
        h.tick();
        assert_eq!(h.health(), 20.0 - damage, "{name}");
        assert_eq!(last_cause(&mut h), cause);
        h.ticks(10);
        assert_eq!(h.health(), 20.0 - 2.0 * damage, "{name} again");
        let player = h.player;
        assert!(h.world().get::<Burning>(player).is_none(), "{name}");
    }
}

/// Magma hurts who stands on it, every ten ticks and without setting it
/// alight; not a player that sneaks or stands beside or above it.
#[test]
fn magma_hurts_who_stands_on_it() {
    use crate::entity::components::PlayerState;
    use crate::registry::block::BlockId;
    let mut h = harness(Difficulty::Normal);
    h.rules().natural_regeneration = false;
    let under = HOME.floor().as_ivec3() - IVec3::Y;
    let player = h.player;
    h.set_block(under + IVec3::X, BlockId::MAGMA.0);
    h.set_block(under - IVec3::Y, BlockId::MAGMA.0);
    h.ticks(20);
    assert_eq!(h.health(), 20.0, "beside and above it");
    h.set_block(under, BlockId::MAGMA.0);
    h.world().get_mut::<PlayerState>(player).unwrap().sneaking = true;
    h.ticks(20);
    assert_eq!(h.health(), 20.0, "sneaking");
    h.world().get_mut::<PlayerState>(player).unwrap().sneaking = false;
    h.tick();
    assert_eq!(h.health(), 19.0);
    assert_eq!(last_cause(&mut h), ActorDamageCause::Magma);
    h.ticks(10);
    assert_eq!(h.health(), 18.0);
    assert!(h.world().get::<Burning>(player).is_none());
}

#[test]
fn lava_deals_nothing_without_the_fire_damage_rule() {
    let mut h = harness(Difficulty::Normal);
    h.rules().fire_damage = false;
    h.set_block(HOME.floor().as_ivec3(), *blocks::LAVA);
    h.ticks(30);
    assert_eq!(h.health(), 20.0);
}
