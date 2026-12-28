//! Trial spawners, and spawn eggs on spawners of both kinds, with the times of BDS 1.26.71
//! (`mob/testdata/bds-1.26.71-trial-spawner.json`, `tools/bds-sweep/trials_fixture.py`).

use super::*;
use crate::entity::components::{ActiveEffect, EffectType, Effects, ItemEntityStack};
use crate::entity::effects;
use crate::entity::mob::interaction::interact::use_spawn_egg_on_spawner;
use crate::entity::mob::persistence::{encode_for_tests, unique_id, unload_mob};
use crate::entity::projectile::ominous;
use crate::item::test_support::stack;
use crate::registry::block::StateValue;
use crate::server::game::block_actors;
use crate::server::game::block_update::trial_spawner::{held, hold};
use crate::server::game::blocks::{block_at, set_block};
use crate::server::game::chunk_work::tick_chunks;
use crate::storage::StoredActor;
use crate::world::ecs::PendingActorRestore;
use crate::world::rules::GameRules;
use crate::world::scoreboard::PlayerUniqueId;
use zuri_nbt::{NBTTag, tag};

/// Nothing comes riding on one.
const BLAZE: &str = "minecraft:blaze";
/// Eight blocks from the player, on the ground.
const CAGE: IVec3 = IVec3::new(16, GROUND_Y as i32 + 1, 8);

/// A stone floor at midnight without natural spawns, a trial spawner of blazes, and
/// `players` players near it.
fn trial(players: i64, seed: u64) -> TestServer {
    let terrain = Terrain {
        ground: *blocks::STONE,
        // All a mob of it may be in: no fight waits for a chunk.
        ..Terrain::plains(5)
    };
    let (mut server, rx) = build_server(&terrain, seed);
    let world = server.ecs.world_mut();
    world.resource_mut::<GameRules>().do_mob_spawning = false;
    world.resource_mut::<WorldTime>().ticks = MIDNIGHT;
    let mut first = world.query_filtered::<(Entity, &Position), With<Player>>();
    let (player, at) = first.single(world).unwrap();
    let at = at.0;
    world.entity_mut(player).insert(PlayerUniqueId(1));
    for id in 2..=players {
        let (tx, _) = mpsc::channel(1 << 10);
        let session = PlayerSession::new(id as u64, format!("p{id}"), None, None, tx);
        world.spawn((
            Player,
            Position(at),
            Rotation::default(),
            GameMode::Survival,
            MainInventory::default(),
            HeldSlot(0),
            RuntimeEntityId(id),
            PlayerUniqueId(id),
            session,
        ));
    }
    let cage = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:trial_spawner")
        .unwrap();
    set_block(world, CAGE, cage, false);
    hold(world, CAGE, BLAZE);
    (server, rx)
}

fn state(server: &mut GameServer) -> i32 {
    let state = block_at(server.ecs.world(), CAGE.into()).unwrap();
    let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    match block.state_value(state, "trial_spawner_state") {
        Some(StateValue::Int(state)) => state,
        other => panic!("{other:?}"),
    }
}

/// How many mobs came until the fight was won, each gone the tick it came.
fn wave((server, rx): &mut TestServer) -> usize {
    let mut came = 0;
    for _ in 0..4000 {
        tick(server, rx, 1);
        for (mob, name, ..) in mobs(server) {
            // An ominous fight has items hanging in the air and what they throw.
            if name != BLAZE {
                assert!(is_ominous(server), "{name}");
                continue;
            }
            server.ecs.world_mut().despawn(mob);
            came += 1;
        }
        if state(server) > 2 {
            return came;
        }
    }
    panic!("never won: {came} came");
}

fn until((server, rx): &mut TestServer, wanted: i32) {
    for _ in 0..1000 {
        if state(server) == wanted {
            return;
        }
        tick(server, rx, 1);
    }
    panic!("state {} for {wanted}", state(server));
}

fn is_ominous(server: &mut GameServer) -> bool {
    let state = block_at(server.ecs.world(), CAGE.into()).unwrap();
    let block = BlockRegistry::vanilla().get_by_runtime_id(state).unwrap();
    block.state_value(state, "ominous") == Some(StateValue::Byte(1))
}

fn effect(name: &str) -> EffectType {
    EffectType::from_name(name).unwrap()
}

/// The level and the ticks left of `name` on the only player.
fn omen(server: &mut GameServer, name: &str) -> Option<(u8, u32)> {
    let world = server.ecs.world_mut();
    let mut players = world.query_filtered::<Option<&Effects>, With<Player>>();
    let effects = players.single(world).unwrap()?;
    let active = effects.get(effect(name))?;
    Some((active.level, active.duration_ticks))
}

fn give_omen(server: &mut GameServer, name: &str, level: u8) {
    let world = server.ecs.world_mut();
    let mut players = world.query_filtered::<Entity, With<Player>>();
    let player = players.single(world).unwrap();
    effects::give(world, player, effect(name), ActiveEffect::new(level, 6000)).unwrap();
}

/// Bad Omen turns into Trial Omen, 15 minutes for each of its levels, and makes the
/// spawner ominous. Trial Omen does so too and stays as it is. In a fight the blazes
/// that were there vanish and all of them come anew.
#[test]
fn an_omen_makes_a_trial_ominous() {
    for (name, level, ticks) in [
        ("bad_omen", 0, 18_000),
        ("bad_omen", 2, 54_000),
        ("trial_omen", 0, 6000),
    ] {
        let mut server = trial(1, 96);
        until(&mut server, 2);
        while mobs(&mut server.0).len() < 2 {
            tick(&mut server.0, &mut server.1, 1);
        }
        assert!(!is_ominous(&mut server.0));
        give_omen(&mut server.0, name, level);
        for _ in 0..10 {
            if is_ominous(&mut server.0) {
                break;
            }
            tick(&mut server.0, &mut server.1, 1);
        }
        assert!(is_ominous(&mut server.0), "{name}");
        assert!(mobs(&mut server.0).is_empty(), "the old ones vanish");
        assert_eq!(omen(&mut server.0, "bad_omen"), None);
        let (left_level, left) = omen(&mut server.0, "trial_omen").unwrap();
        assert_eq!(left_level, 0);
        assert!(
            (ticks - 10..=ticks).contains(&left),
            "{name} {level}: {left}"
        );
        assert_eq!(wave(&mut server), 6, "all of them again");
        assert!(is_ominous(&mut server.0));
    }
}

/// An omen ends a rest, once: the ominous spawner rests its time whatever omens come,
/// and is an ordinary one after it.
#[test]
fn an_omen_ends_a_rest_once() {
    let mut server = trial(1, 97);
    wave(&mut server);
    until(&mut server, 5);
    give_omen(&mut server.0, "trial_omen", 0);
    until(&mut server, 2);
    assert!(is_ominous(&mut server.0));
    wave(&mut server);
    until(&mut server, 5);
    give_omen(&mut server.0, "bad_omen", 0);
    let (server, rx) = &mut server;
    tick(server, rx, 200);
    assert_eq!(state(server), 5, "it rests");
    assert!(omen(server, "bad_omen").is_some(), "nothing takes it");

    let world = server.ecs.world_mut();
    let mut players = world.query_filtered::<Entity, With<Player>>();
    let player = players.single(world).unwrap();
    for name in ["bad_omen", "trial_omen"] {
        effects::take(world, player, effect(name));
    }
    world.resource_mut::<TickCounter>().current += 36_000;
    tick(server, rx, 60);
    assert_eq!(state(server), 2);
    assert!(!is_ominous(server), "an ordinary one again");
}

/// Nobody's omen counts who does not fight, nor on peaceful.
#[test]
fn an_omen_counts_only_for_who_fights() {
    let quiet: [&dyn Fn(&mut World); 2] =
        [&|world| set_mode(world, GameMode::Creative), &|world| {
            world.insert_resource(Difficulty::Peaceful)
        }];
    for change in quiet {
        let (mut server, mut rx) = trial(1, 98);
        change(server.ecs.world_mut());
        give_omen(&mut server, "bad_omen", 0);
        tick(&mut server, &mut rx, 100);
        assert!(!is_ominous(&mut server));
        assert!(omen(&mut server, "bad_omen").is_some());
    }
}

/// Six blazes, and two more for a second player; then a reward, and rest until half
/// an hour later.
#[test]
fn a_trial_is_won_rewarded_and_rests() {
    for (players, blazes) in [(1, 6), (2, 8)] {
        let mut server = trial(players, 90);
        assert_eq!(wave(&mut server), blazes, "{players} players");
        until(&mut server, 5);
        let world = server.0.ecs.world_mut();
        let mut items = world.query::<&ItemEntityStack>();
        assert!(items.iter(world).count() > 0, "a reward");
        let (server, rx) = &mut server;
        tick(server, rx, 300);
        assert!(mobs(server).is_empty(), "it rests");
        assert_eq!(state(server), 5);
        server.ecs.world_mut().resource_mut::<TickCounter>().current += 36_000;
        tick(server, rx, 60);
        assert_eq!(state(server), 2, "and starts again");
    }
}

/// A tag as the fixture has it: its kind and its value, or a compound of such.
fn recorded_tag(recorded: &serde_json::Value) -> NBTTag {
    use serde_json::Value;
    if let Value::Object(fields) = recorded {
        let fields = fields.iter();
        let fields = fields.map(|(key, value)| (key.clone(), recorded_tag(value)));
        return NBTTag::Compound(tag::Compound(fields.collect()));
    }
    let (kind, value) = (recorded[0].as_str().unwrap(), &recorded[1]);
    match kind {
        "int" => block_actors::int(value.as_i64().unwrap() as i32),
        "long" => NBTTag::Long(tag::Long(value.as_i64().unwrap())),
        "float" => NBTTag::Float(tag::Float(value.as_f64().unwrap() as f32)),
        "string" => block_actors::string(value.as_str().unwrap()),
        "list" => {
            let items = value[1].as_array().unwrap();
            assert!(items.is_empty() || value[0] == "compound", "{value}");
            NBTTag::List(tag::List(items.iter().map(recorded_tag).collect()))
        }
        other => panic!("{other}"),
    }
}

/// The settings of a chamber's ominous spawner of zombies, as the structure of BDS 1.26.51
/// has them.
fn chamber_config() -> NBTTag {
    let mut mob = tag::Compound::default();
    let mut gear = tag::Compound::default();
    let table = block_actors::string("minecraft:equipment/trial_chamber_melee");
    gear.0.insert("loot_table".into(), table);
    let mut data = tag::Compound::default();
    data.0.insert("equipment".into(), NBTTag::Compound(gear));
    mob.0.insert("data".into(), NBTTag::Compound(data));
    let mut config = tag::Compound::default();
    let mobs = NBTTag::List(tag::List(vec![NBTTag::Compound(mob)]));
    config.0.insert("spawn_potentials".into(), mobs);
    NBTTag::Compound(config)
}

/// The zombies of a chamber's ominous trial wield the pack's gear, those of a placed
/// spawner, as BDS 1.26.71 saved it, do not; and the clients are shown what happens.
#[test]
fn only_an_ominous_trial_of_a_chamber_arms_its_mobs() {
    let named = "minecraft:trial_chamber/melee/zombie/ominous";
    for (config, armed) in [
        (None, 0),
        (Some(chamber_config()), 6),
        (Some(block_actors::string(named)), 6),
    ] {
        ominous_trial_of_zombies(config, armed);
    }
}

/// An ominous trial of zombies at a placed spawner, whose `ominous_config` is `config` if
/// there is one: so many of its six have a sword.
fn ominous_trial_of_zombies(config: Option<NBTTag>, swords: usize) {
    use crate::entity::mob::gear::{GearSlot, MobEquipment};
    use jolyne::valentine::McpePacketData;
    let (mut server, mut rx) = trial(1, 96);
    let world = server.ecs.world_mut();
    let text = include_str!("../../mob/testdata/bds-1.26.71-trial-spawner.json");
    let recorded: Recorded = serde_json::from_str(text).unwrap();
    let NBTTag::Compound(mut actor) = recorded_tag(&recorded.saved) else {
        panic!("{}", recorded.saved);
    };
    assert!(actor.0.contains_key("ominous_config"));
    actor.0.extend(block_actors::header("TrialSpawner", CAGE));
    if let Some(config) = config {
        actor.0.insert("ominous_config".into(), config);
    }
    block_actors::write(world, CAGE, actor).unwrap();
    hold(world, CAGE, "minecraft:zombie");
    for _ in 0..200 {
        tick(&mut server, &mut rx, 1);
        if !mobs(&mut server).is_empty() {
            break;
        }
    }
    let before: Vec<Entity> = mobs(&mut server).into_iter().map(|(mob, ..)| mob).collect();
    assert!(!before.is_empty() && !is_ominous(&mut server));

    let world = server.ecs.world_mut();
    let mut players = world.query_filtered::<Entity, With<Player>>();
    let player = players.single(world).unwrap();
    let [bad, trial_omen] =
        ["bad_omen", "trial_omen"].map(|name| EffectType::from_name(name).unwrap());
    if world.get::<Effects>(player).is_none() {
        world.entity_mut(player).insert(Effects::new());
    }
    crate::entity::effects::give(world, player, bad, ActiveEffect::new(1, 120_000));
    while rx.try_recv().is_ok() {}
    let mut events = Vec::new();
    let (mut came, mut armed) = (0, 0);
    for _ in 0..1_200 {
        server.tick();
        events.extend(
            std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|packet| match packet.data {
                McpePacketData::LevelEventPacket(event) => Some(event.event_id),
                _ => None,
            }),
        );
        let world = server.ecs.world_mut();
        // Whatever falls on the player does it no harm here.
        if let Some(mut health) = world.get_mut::<crate::entity::components::Health>(player) {
            health.current = health.max;
        }
        if !is_ominous(&mut server) {
            continue;
        }
        for (mob, name, ..) in mobs(&mut server) {
            assert!(!before.contains(&mob), "the old ones are gone");
            if name == "minecraft:zombie" {
                let world = server.ecs.world_mut();
                let gear = world.get::<MobEquipment>(mob);
                let sword = gear.map(|gear| gear.get(GearSlot::Mainhand).item_id().to_owned());
                came += 1;
                armed += usize::from(sword.is_some_and(|sword| sword.ends_with("_sword")));
                world.despawn(mob);
            }
        }
        if state(&mut server) == 5 {
            break;
        }
    }
    let world = server.ecs.world_mut();
    let effects = world.get::<Effects>(player).unwrap();
    assert!(effects.has(trial_omen) && !effects.has(bad));
    assert_eq!((came, armed), (6, swords));
    for event in [3616, 3612, 3613] {
        assert!(events.contains(&event), "{event} of {events:?}");
    }
    assert_eq!(state(&mut server), 5);
    assert!(is_ominous(&mut server));
    // The omen is over by then.
    let world = server.ecs.world_mut();
    crate::entity::effects::take(world, player, trial_omen);
    world.resource_mut::<TickCounter>().current += 36_000;
    tick(&mut server, &mut rx, 25);
    assert!(!is_ominous(&mut server));
}

/// While nobody beats them two blazes are there at once, three for two players.
#[test]
fn a_trial_brings_so_many_at_once() {
    for (players, at_once) in [(1, 2), (2, 3)] {
        let (mut server, mut rx) = trial(players, 91);
        // They stay where they are.
        let mut most = 0;
        for _ in 0..600 {
            tick(&mut server, &mut rx, 1);
            let here = mobs(&mut server);
            most = most.max(here.len());
            for (mob, ..) in here {
                let world = server.ecs.world_mut();
                world
                    .entity_mut(mob)
                    .remove::<crate::entity::mob::ai::MobBrain>();
            }
        }
        assert_eq!(most, at_once, "{players} players");
        assert_eq!(state(&mut server), 2);
    }
}

/// Nobody fights who is in creative or watches, and on peaceful no monster comes.
#[test]
fn a_trial_waits_for_a_player_who_fights() {
    let quiet: [&dyn Fn(&mut World); 3] = [
        &|world| set_mode(world, GameMode::Creative),
        &|world| set_mode(world, GameMode::Spectator),
        &|world| world.insert_resource(Difficulty::Peaceful),
    ];
    for change in quiet {
        let (mut server, mut rx) = trial(1, 92);
        change(server.ecs.world_mut());
        tick(&mut server, &mut rx, 200);
        assert_eq!(state(&mut server), 1);
        assert!(mobs(&mut server).is_empty());
    }
}

fn set_mode(world: &mut World, to: GameMode) {
    let mut modes = world.query::<&mut GameMode>();
    for mut mode in modes.iter_mut(world) {
        *mode = to;
    }
}

/// A spawn egg gives a spawner of either kind its mob and is used up; any other block
/// leaves it to spawn beside it.
#[test]
fn a_spawn_egg_changes_a_spawners_mob() {
    let (mut server, _rx) = trial(1, 93);
    let world = server.ecs.world_mut();
    let mut players = world.query_filtered::<Entity, With<Player>>();
    let player = players.single(world).unwrap();
    let eggs = |world: &World| {
        let main = world.get::<MainInventory>(player).unwrap();
        main.0.item(0).map_or(0, |stack| stack.count)
    };
    // An egg of a pack's entity names none of the game's, and is not used up on one.
    let ours = BlockRegistry::vanilla();
    let ours = crate::item::test_support::VANILLA.saved_stack("ours:cow_spawn_egg", 2, ours);
    for (block, egg, changes) in [
        (
            "minecraft:mob_spawner",
            stack("minecraft:cow_spawn_egg", 2),
            true,
        ),
        ("minecraft:mob_spawner", ours.clone().unwrap(), false),
        (
            "minecraft:trial_spawner",
            stack("minecraft:cow_spawn_egg", 2),
            true,
        ),
        ("minecraft:trial_spawner", ours.unwrap(), false),
        (
            "minecraft:stone",
            stack("minecraft:cow_spawn_egg", 2),
            false,
        ),
    ] {
        let mut main = world.get_mut::<MainInventory>(player).unwrap();
        let of_a_pack = egg.item_id().starts_with("ours:");
        main.0.set_item(0, egg).unwrap();
        let state = BlockRegistry::vanilla().default_state_id_by_name(block);
        // It holds a cow already where a pack's egg is tried.
        if !of_a_pack {
            set_block(world, CAGE, state.unwrap(), false);
        }
        assert_eq!(use_spawn_egg_on_spawner(world, player, CAGE), changes);
        assert_eq!(eggs(world), if changes { 1 } else { 2 }, "{block}");
        let actor = block_actors::read(world, CAGE);
        let mob = actor.as_ref().and_then(|a| a.0.get("EntityIdentifier"));
        let holds = matches!(mob, Some(NBTTag::String(mob)) if mob.0 == "minecraft:cow")
            || held(world, CAGE).is_some_and(|mob| mob.name() == "minecraft:cow");
        assert_eq!(holds, changes || of_a_pack, "{block}");
    }
}

/// Mobs that went into the chunk (2, 0) and left the world with it, as they are stored.
fn put_away(world: &mut World, mobs: impl Iterator<Item = Entity>) -> Vec<StoredActor> {
    mobs.map(|mob| {
        let there = DVec3::new(34.5, f64::from(GROUND_Y + 1), 8.5);
        world.get_mut::<Position>(mob).unwrap().0 = there;
        let unique_id = unique_id(world, mob);
        let nbt = encode_for_tests(world, mob);
        unload_mob(world, mob);
        StoredActor { unique_id, nbt }
    })
    .collect()
}

/// An omen waits for the mobs of the old fight that are not loaded yet: they would come
/// back as nobody's. Once they are there they vanish with the rest.
#[test]
fn an_omen_waits_for_the_mobs_of_the_old_fight() {
    let (mut server, mut rx) = trial(1, 99);
    while mobs(&mut server).len() < 2 {
        tick(&mut server, &mut rx, 1);
    }
    let fighting: Vec<Entity> = mobs(&mut server).into_iter().map(|mob| mob.0).collect();
    let world = server.ecs.world_mut();
    let stored = put_away(world, fighting.into_iter());
    let chunk = world.resource::<ChunkManager>().get_by_coords(2, 0);
    world
        .entity_mut(chunk.unwrap())
        .insert(PendingActorRestore(stored));
    give_omen(&mut server, "bad_omen", 0);
    // The chunks' work alone: nothing is restored meanwhile.
    let world = server.ecs.world_mut();
    for _ in 0..100 {
        world.resource_mut::<TickCounter>().current += 1;
        tick_chunks(world);
    }
    assert!(!is_ominous(&mut server));
    assert!(omen(&mut server, "bad_omen").is_some(), "nothing took it");

    for _ in 0..20 {
        if is_ominous(&mut server) {
            break;
        }
        tick(&mut server, &mut rx, 1);
    }
    assert!(is_ominous(&mut server));
    assert!(mobs(&mut server).is_empty(), "all of the old ones vanish");
}

const ITEM_SPAWNER: &str = "minecraft:ominous_item_spawner";

/// In an ominous fight an item hangs up over a mob or the player every eight seconds,
/// one at a time, for three to six seconds; in an ordinary one never.
#[test]
fn items_hang_over_an_ominous_fight() {
    for ominous in [false, true] {
        let (mut server, mut rx) = trial(1, 100);
        if ominous {
            give_omen(&mut server, "trial_omen", 0);
        }
        let mut hung: Vec<usize> = Vec::new();
        let mut last = None;
        for _ in 0..700 {
            tick(&mut server, &mut rx, 1);
            let mut over = None;
            for (mob, name, at, _) in mobs(&mut server) {
                if name == BLAZE {
                    // They stay, and hurt nobody.
                    let world = server.ecs.world_mut();
                    world
                        .entity_mut(mob)
                        .remove::<crate::entity::mob::ai::MobBrain>();
                } else if name == ITEM_SPAWNER {
                    assert_eq!(over.replace(mob), None, "one at a time");
                    let above = at.y - f64::from(GROUND_Y + 1);
                    assert!(above > 2.0, "{at}");
                }
            }
            match over {
                Some(_) if over == last => *hung.last_mut().unwrap() += 1,
                Some(_) => hung.push(1),
                None => {}
            }
            last = over;
        }
        if ominous {
            assert!((3..=4).contains(&hung.len()), "{hung:?}");
            for ticks in &hung[..hung.len() - 1] {
                assert!((59..=121).contains(ticks), "{hung:?}");
            }
        } else {
            assert!(hung.is_empty());
        }
    }
}

/// One that waits looks every 20 ticks. When it turns ominous within the 20 before an item
/// is due, that hangs up all the same: over the player, for no mob has come yet, which one
/// draw in two picks.
#[test]
fn a_spawner_that_just_turned_ominous_misses_no_item() {
    let mut hung = 0;
    for seed in 0..10 {
        let (mut server, mut rx) = trial(1, 120 + seed);
        give_omen(&mut server, "trial_omen", 0);
        let world = server.ecs.world_mut();
        let now = world.resource::<TickCounter>().current;
        // It begins to wait with the next tick and looks again 20 later, on 150.
        world.resource_mut::<TickCounter>().current = now.next_multiple_of(160) + 129;
        let clock =
            |server: &GameServer| server.ecs.world().resource::<TickCounter>().current % 160;
        let mut turned = None;
        while clock(&server) != 5 {
            tick(&mut server, &mut rx, 1);
            if turned.is_none() && is_ominous(&mut server) {
                turned = Some(clock(&server));
            }
        }
        let turned = turned.expect("ominous");
        assert!((141..160).contains(&turned), "on {turned}");
        let there = mobs(&mut server).into_iter();
        hung += there.filter(|(_, name, ..)| name == ITEM_SPAWNER).count();
    }
    assert!((1..=10).contains(&hung), "{hung} of 10");
}

/// What a dispenser would throw is thrown down, anything else falls as an item; one of
/// it, once.
#[test]
fn a_hanging_item_comes_down() {
    for (item, thrown) in [
        ("minecraft:stone", None),
        (
            "minecraft:lingering_potion",
            Some("minecraft:lingering_potion"),
        ),
        (
            "minecraft:wind_charge",
            Some("minecraft:wind_charge_projectile"),
        ),
        ("minecraft:fire_charge", Some("minecraft:small_fireball")),
        ("minecraft:arrow", Some("minecraft:arrow")),
    ] {
        let (mut server, mut rx) = trial(1, 101);
        let world = server.ecs.world_mut();
        set_block(world, CAGE, *blocks::AIR, false);
        let at = CAGE.as_dvec3() + DVec3::new(0.5, 12.0, 0.5);
        assert!(ominous::hang(world, at, &stack(item, 3)));
        let hangs = |server: &mut GameServer| {
            let mut there = mobs(server).into_iter();
            there.any(|(_, name, ..)| name == ITEM_SPAWNER)
        };
        let mut waited = 0;
        while hangs(&mut server) {
            tick(&mut server, &mut rx, 1);
            waited += 1;
            assert!(waited <= 122, "{item} still hangs");
        }
        assert!(waited >= 59, "{item} hung {waited} ticks");
        let names: Vec<String> = mobs(&mut server).into_iter().map(|mob| mob.1).collect();
        let world = server.ecs.world_mut();
        let mut items = world.query::<&ItemEntityStack>();
        let fell: Vec<u8> = items.iter(world).map(|item| item.0.count).collect();
        match thrown {
            Some(actor) => {
                assert_eq!(names, [actor], "{item}");
                assert!(fell.is_empty(), "{item}");
            }
            None => {
                assert!(names.is_empty(), "{names:?}");
                assert_eq!(fell, [1], "{item}");
            }
        }
    }
}

/// A trial is not won, and nobody comes instead of them, while its mobs may be in a
/// chunk that is still loading or whose actors wait to be restored: after a restart or
/// a return. Once they are back it goes on with them.
#[test]
fn a_trial_waits_for_mobs_that_are_not_loaded_yet() {
    // In the middle of the wave, and once all have come.
    for beaten in [0, 4] {
        for missing in [false, true] {
            let (mut server, mut rx) = trial(1, 94);
            let mut left = beaten;
            let mut waves = 0;
            while waves < beaten + 2 {
                tick(&mut server, &mut rx, 1);
                let here = mobs(&mut server);
                for (mob, ..) in here {
                    let world = server.ecs.world_mut();
                    let brain = world
                        .entity_mut(mob)
                        .take::<crate::entity::mob::ai::MobBrain>();
                    if brain.is_none() {
                        continue;
                    }
                    waves += 1;
                    if left > 0 {
                        left -= 1;
                        world.despawn(mob);
                    }
                }
            }
            tick(&mut server, &mut rx, 10);
            assert_eq!(state(&mut server), 2);
            let fighting = mobs(&mut server);
            assert_eq!(fighting.len(), 2);

            // Both went into the next chunk and left the world with it.
            let world = server.ecs.world_mut();
            let mut stored = put_away(world, fighting.into_iter().map(|(mob, ..)| mob));
            let column = (2, 0);
            let chunk = world.resource::<ChunkManager>().get_by_coords(2, 0);
            let chunk = chunk.unwrap();
            if missing {
                world
                    .resource_mut::<ChunkManager>()
                    .remove_by_coords(column.0, column.1);
            } else {
                let waiting = PendingActorRestore(std::mem::take(&mut stored));
                world.entity_mut(chunk).insert(waiting);
            }
            // The chunks' work alone: nothing loads or is restored meanwhile.
            for _ in 0..200 {
                world.resource_mut::<TickCounter>().current += 1;
                tick_chunks(world);
            }
            assert_eq!(state(&mut server), 2, "{beaten} {missing}");
            assert!(mobs(&mut server).is_empty(), "nobody comes instead");
            if missing {
                continue;
            }

            tick(&mut server, &mut rx, 10);
            let back = mobs(&mut server);
            assert_eq!((back.len(), state(&mut server)), (2, 2));
            if beaten == 4 {
                for (mob, ..) in back {
                    server.ecs.world_mut().despawn(mob);
                }
                until(&mut (server, rx), 3);
            }
        }
    }
}

/// A trial spawner that holds no mob of ours, as one of a world BDS saved, keeps its
/// state and every tag of its record, whatever they are; an egg makes it ours and
/// leaves them there.
#[test]
fn a_trial_spawner_of_another_server_is_left_alone() {
    let block = BlockRegistry::vanilla()
        .get_by_name("minecraft:trial_spawner")
        .unwrap();
    for at in 0..=5 {
        let (mut server, mut rx) = trial(1, 95);
        let world = server.ecs.world_mut();
        set_block(world, CAGE, *blocks::AIR, false);
        let theirs = block
            .with_state_value(
                block.default_state_id,
                "trial_spawner_state",
                StateValue::Int(at),
            )
            .unwrap();
        set_block(world, CAGE, theirs, false);
        let mut actor = tag::Compound(block_actors::header("TrialSpawner", CAGE));
        let players = NBTTag::List(tag::List(vec![NBTTag::Long(tag::Long(77))]));
        for (key, value) in [
            ("registered_players", players.clone()),
            ("current_mobs", players),
            ("EntityIdentifier", block_actors::string(BLAZE)),
        ] {
            actor.0.insert(key.into(), value);
        }
        block_actors::write(world, CAGE, actor).unwrap();
        let before = block_actors::read(world, CAGE);
        tick(&mut server, &mut rx, 100);
        assert_eq!(state(&mut server), at);
        assert!(mobs(&mut server).is_empty());
        let world = server.ecs.world_mut();
        assert_eq!(block_actors::read(world, CAGE), before, "state {at}");

        hold(world, CAGE, BLAZE);
        let ours = block_actors::read(world, CAGE).unwrap();
        for (key, value) in before.unwrap().0 {
            assert_eq!(ours.0.get(&key), Some(&value), "{key}");
        }
        assert!(held(world, CAGE).is_some());
    }
}

#[derive(serde::Deserialize)]
struct Recorded {
    /// Players, `ordinary` or `ominous`, and what happened on which tick.
    fights: Vec<(usize, String, Vec<Vec<serde_json::Value>>)>,
    /// Ticks an item hung.
    waits: Vec<u64>,
    /// The record of a placed one, each tag with its kind.
    saved: serde_json::Value,
}

/// What happened, with its tick: `state N`, `mob`, `reward`.
type Told = Vec<(u64, String)>;

/// How many mobs and rewards came, and the times of a fight: from waking to the first
/// mob, the least between two mobs, from the win to the open shutter, to the first
/// reward, between two and from the last to the rest.
#[derive(Debug, PartialEq)]
struct Times {
    mobs: usize,
    rewards: usize,
    first: u64,
    between: u64,
    opens: u64,
    pays: u64,
    next: Option<u64>,
    shuts: u64,
}

fn times(told: &Told) -> Times {
    let at = |what: &str| -> Vec<u64> {
        let of = told.iter().filter(|(_, told)| told == what);
        of.map(|(tick, _)| *tick).collect()
    };
    let state = |n: i32| at(&format!("state {n}"))[0];
    let (mobs, rewards) = (at("mob"), at("reward"));
    let gaps = |ticks: &[u64]| ticks.windows(2).map(|two| two[1] - two[0]).min();
    Times {
        mobs: mobs.len(),
        rewards: rewards.len(),
        first: mobs[0] - state(2),
        between: gaps(&mobs).unwrap(),
        opens: state(4) - state(3),
        pays: rewards[0] - state(4),
        next: gaps(&rewards),
        shuts: state(5) - rewards[rewards.len() - 1],
    }
}

/// A trial of one player and of two, whose mobs fall fifty ticks after they came, runs in
/// the times of BDS. A place without room costs a tick or a few there and here.
#[test]
fn a_trial_keeps_the_time_of_bds() {
    let text = include_str!("../../mob/testdata/bds-1.26.71-trial-spawner.json");
    let recorded: Recorded = serde_json::from_str(text).unwrap();
    let mut asked = 0;
    for (players, _, told) in recorded.fights.iter().filter(|fight| fight.1 == "ordinary") {
        let bds: Told = told
            .iter()
            .map(|row| {
                let what = row[1].as_str().unwrap();
                let state = row
                    .get(2)
                    .map_or(String::new(), |state| format!(" {state}"));
                (row[0].as_u64().unwrap(), format!("{what}{state}"))
            })
            .collect();
        let bds = times(&bds);

        let (mut server, mut rx) = trial(*players as i64, 110);
        let mut ours: Told = Vec::new();
        let mut alive: Vec<(Entity, u64)> = Vec::new();
        let (mut at, mut paid) = (-1, 0);
        for now in 0..1500 {
            tick(&mut server, &mut rx, 1);
            for (mob, name, ..) in mobs(&mut server) {
                if name == BLAZE && !alive.iter().any(|(known, _)| *known == mob) {
                    alive.push((mob, now));
                    ours.push((now, "mob".into()));
                    // It stays where it is, and hurts nobody.
                    let world = server.ecs.world_mut();
                    world
                        .entity_mut(mob)
                        .remove::<crate::entity::mob::ai::MobBrain>();
                }
            }
            for (mob, came) in &alive {
                if now == came + 50 {
                    server.ecs.world_mut().despawn(*mob);
                }
            }
            let world = server.ecs.world_mut();
            let mut items = world.query::<&ItemEntityStack>();
            let lie = items.iter(world).count();
            if lie > paid {
                ours.push((now, "reward".into()));
            }
            paid = lie;
            let state = state(&mut server);
            if state != at {
                ours.push((now, format!("state {state}")));
                at = state;
            }
            if state == 5 {
                break;
            }
        }
        let ours = times(&ours);
        let near = |ours: u64, bds: u64, by: u64| ours.abs_diff(bds) <= by;
        assert_eq!((ours.mobs, ours.rewards), (bds.mobs, bds.rewards));
        assert!(
            (40..=46).contains(&bds.first)
                && (40..=46).contains(&ours.first)
                && near(ours.between, bds.between, 2)
                && near(ours.opens, bds.opens, 1)
                && near(ours.pays, bds.pays, 2)
                && near(ours.shuts, bds.shuts, 2)
                && ours.next.unwrap_or(30) == bds.next.unwrap_or(30),
            "{players} players: BDS {bds:?}, ours {ours:?}"
        );
        asked += 1;
    }
    assert!(asked >= 3);
}

/// In an ominous fight an item hangs up whenever the world's clock comes to a multiple of
/// 160 ticks, as over every spawner of BDS at once, and for as long as there; the clients
/// are told what hangs and how long.
#[test]
fn items_hang_by_the_clock_as_on_bds() {
    use jolyne::valentine::types::DataItemEntryPayload;
    use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids};
    let text = include_str!("../../mob/testdata/bds-1.26.71-trial-spawner.json");
    let recorded: Recorded = serde_json::from_str(text).unwrap();
    assert!(recorded.waits.iter().all(|wait| (60..=121).contains(wait)));
    for (_, _, told) in recorded.fights.iter().filter(|fight| fight.1 == "ominous") {
        let hung: Vec<u64> = told
            .iter()
            .filter(|row| row[1] == "hangs")
            .map(|row| row[0].as_u64().unwrap())
            .collect();
        // The sessions were not started on the same tick of the clock.
        assert!(
            hung.len() > 5 && hung.iter().all(|at| (at - hung[0]).is_multiple_of(160)),
            "{hung:?}"
        );
    }

    let (mut server, mut rx) = trial(1, 111);
    give_omen(&mut server, "trial_omen", 0);
    while rx.try_recv().is_ok() {}
    let mut hung = 0;
    for _ in 0..700 {
        server.tick();
        let now = server.ecs.world().resource::<TickCounter>().current;
        for (mob, name, ..) in mobs(&mut server) {
            if name == BLAZE {
                let world = server.ecs.world_mut();
                world
                    .entity_mut(mob)
                    .remove::<crate::entity::mob::ai::MobBrain>();
            }
        }
        while let Ok(packet) = rx.try_recv() {
            let McpePacketData::AddActorPacket(added) = packet.data else {
                continue;
            };
            if added.actor_type != ITEM_SPAWNER {
                continue;
            }
            hung += 1;
            assert!(now % 160 <= 2, "hung up on tick {now}");
            let told = |id| {
                let mut data = added.actor_data.data.iter();
                data.find(|entry| entry.id == id)
                    .map(|entry| &entry.payload)
            };
            assert!(matches!(
                told(ids::DISPLAY_TILE_RUNTIME_ID),
                Some(DataItemEntryPayload::DataItemCompoundTagPayload(item))
                    if item.value.0.windows(10).any(|text| text == b"minecraft:")
            ));
            assert!(matches!(
                told(ids::DISPLAY_OFFSET),
                Some(DataItemEntryPayload::DataItemIntPayload(wait))
                    if (60..=120).contains(&wait.value)
            ));
        }
    }
    assert!((3..=5).contains(&hung), "{hung}");
}
