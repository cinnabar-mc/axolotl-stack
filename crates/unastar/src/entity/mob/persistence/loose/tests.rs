//! Loose actors across a save and a load, against records BDS 1.26.51 saved
//! (`../testdata/bds-1.26.51-loose-actors.json`: items in the air and on the
//! ground, experience orbs, two bobbing ender pearls, arrows that stuck and
//! arrows in flight).

use std::collections::HashMap;

use glam::IVec3;
use zuri_nbt::encoding::LittleEndian;

use super::super::bds_zombie::nbt;
use super::super::{
    ActorIds, encode_actor, restore_mob, restore_some_actors, snapshot_chunks, unique_id,
    unload_mob,
};
use super::kept::{Ages, KeptRecord};
use super::*;
use crate::dimension::{ActorRef, OnlinePlayers};
use crate::ecs::resources::TickCounter;
use crate::entity::components::{MainInventory, PlayerSession};
use crate::entity::definition::flags::ActorFlags;
use crate::entity::projectile::enchanted::ArrowEnchants;
use crate::entity::projectile::eye::{self, ThrownEye};
use crate::entity::projectile::firework::{self, Rocket};
use crate::entity::projectile::launch::set_potion;
use crate::entity::projectile::{
    ArrowPotion, LaunchSpec, ProjectileItem, ProjectilePotion, Stuck, launch, launch_with, pickup,
    trident,
};
use crate::entity::spawn_item_drop;
use crate::item::enchant::{with_block_lists, with_custom_name, with_enchantments, with_item_tag};
use crate::registry::BlockRegistry;
use crate::server::game::capture_replay::{FEET, Replay, SESSION};
use crate::server::game::{GameServer, PlayerSpawnData, ServerConfig, blocks, world_stack};
use crate::storage::StoredActor;
use crate::world::ecs::systems::restore_loaded_chunk_actors;
use crate::world::ecs::{ChunkActorStore, ChunkManagerWorldExt, PendingActorRestore};
use jolyne::valentine::actor_flags;
use unastar_data::actor_identifiers::ActorType;
use unastar_rules::ids::Enchantment;

/// What BDS writes for every actor whatever it is, and what it has for these
/// that this server does not track.
const NOT_KEPT: &[&str] = &[
    "Chested",
    "Color",
    "Color2",
    "FallDistance",
    "Invulnerable",
    "IsAngry",
    "IsAutonomous",
    "IsBaby",
    "IsEating",
    "IsGliding",
    "IsGlobal",
    "IsIllagerCaptain",
    "IsOrphaned",
    "IsOutOfControl",
    "IsRoaring",
    "IsScared",
    "IsStunned",
    "IsSwimming",
    "IsTamed",
    "IsTrusting",
    "LootDropped",
    "MarkVariant",
    "PortalCooldown",
    "Saddled",
    "Sheared",
    "ShowBottom",
    "Sitting",
    "SkinID",
    "Strength",
    "StrengthMax",
    "Tags",
    "TargetID",
    "Variant",
    "inGround",
    "mobEffects",
    "shake",
];

type Record = HashMap<String, NBTTag>;

fn void_server() -> GameServer {
    GameServer::with_config(ServerConfig {
        world: crate::world::WorldConfig::void_spawn_platform(1),
        ..ServerConfig::default()
    })
}

/// A server that has been running for a while, with a player at [`FEET`].
fn running() -> Replay {
    let mut h = Replay::new();
    h.world().resource_mut::<TickCounter>().current += 10_000;
    h
}

fn bytes(fields: &Record) -> Vec<u8> {
    let mut out = Vec::new();
    write_sorted(&mut out, &fields.clone().into()).unwrap();
    out
}

fn fields(record: &[u8]) -> Record {
    let mut input = record;
    let NBTTag::Compound(fields) = NBTTag::read(&mut input, LittleEndian).unwrap() else {
        panic!("a compound");
    };
    assert!(input.is_empty());
    fields.0
}

fn save(world: &mut World, actor: Entity) -> Vec<u8> {
    let id = unique_id(world, actor);
    encode_actor(world, actor, id, Ages::Fresh).expect("a saved actor")
}

/// `actor` after its chunk was unloaded and loaded again.
fn reload(world: &mut World, actor: Entity) -> Entity {
    let record = save(world, actor);
    unload_mob(world, actor);
    restore_mob(world, &record).expect("its record loads")
}

/// Every BDS record loads, and what this server writes for it again has the
/// same value for every tag it keeps.
#[test]
fn records_of_bds_load_and_are_written_back() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-loose-actors.json")).unwrap();
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let mut kinds = HashMap::new();
    for actor in fixture["actors"].as_array().unwrap() {
        let NBTTag::Compound(mut bds) = nbt(actor) else {
            panic!("a record");
        };
        let identifier = format!("{:?}", bds.0["identifier"]);
        let loaded = restore_mob(world, &bytes(&bds.0))
            .unwrap_or_else(|error| panic!("{identifier}: {error}"));
        // The blocks they lie on end at whole heights. The arrows stick in walls
        // as well, and are saved where they are.
        let lies = bds.0["OnGround"] == NBTTag::Byte(tag::Byte(1));
        if lies && world.get::<MobKind>(loaded).is_none() {
            let feet = world.get::<Position>(loaded).unwrap().0;
            assert_eq!(feet.y.fract(), 0.0, "{identifier} lies at {feet}");
        }
        let ours = fields(&save(world, loaded));
        // The block of a block item follows from its name here.
        if let Some(NBTTag::Compound(item)) = bds.0.get_mut("Item") {
            item.0.remove("Block");
        }
        for (name, value) in &bds.0 {
            match ours.get(name) {
                Some(saved) => assert_eq!(saved, value, "{identifier}: {name}"),
                None => assert!(NOT_KEPT.contains(&name.as_str()), "{identifier}: {name}"),
            }
        }
        unload_mob(world, loaded);
        *kinds.entry(identifier).or_insert(0) += 1;
    }
    let mut kinds: Vec<i32> = kinds.into_values().collect();
    kinds.sort_unstable();
    assert_eq!(kinds, [2, 2, 3, 10], "pearls, orbs, items, arrows");
}

/// What an actor is, besides where it is and how it moves.
fn state(world: &World, actor: Entity) -> String {
    let thrown = (
        world.get::<ProjectileItem>(actor),
        world.get::<ArrowPotion>(actor),
        world.get::<ArrowEnchants>(actor),
        world.get::<ProjectilePotion>(actor),
        // A record has the height as a Float.
        eye::saved(world, actor).map(|(goal, drops)| (goal as f32, drops)),
        world.get::<Rocket>(actor),
    );
    let loose = (
        world.get::<ItemEntityStack>(actor),
        world.get::<PickupDelay>(actor),
        world.get::<DespawnTimer>(actor),
        world.get::<ItemOwner>(actor).map(|owner| owner.0),
        world.get::<XpOrb>(actor),
        world.get::<FallingBlock>(actor),
        world.get::<Impact>(actor),
        world.get::<Tags>(actor).map(|tags| &tags.0),
    );
    format!("{thrown:?} {loose:?}")
}

fn the_only<C: Component>(world: &mut World) -> Entity {
    let mut actors = world.query_filtered::<Entity, With<C>>();
    actors.single(world).expect("one actor")
}

/// One of every kind, each with all the state it can have.
fn one_of_each(h: &mut Replay) -> Vec<(&'static str, Entity)> {
    let player = h.player;
    let world = h.world();
    let item = |world: &World, name: &str| world_stack(world, name, 1).unwrap();
    let mut actors = Vec::new();

    let arrow = with_custom_name(&item(world, "minecraft:arrow"), Some("Returned"));
    let spec = LaunchSpec {
        speed: Some(2.0),
        critical: true,
        item: Some(arrow.with_damage(6)),
        potion: Some(6),
        enchants: ArrowEnchants::with_levels(5, 2, true, 4),
        ..LaunchSpec::default()
    };
    let arrow = launch_with(world, player, ActorType::Arrow, None, spec).unwrap();
    actors.push(("arrow", arrow));
    let trident = with_custom_name(&item(world, "minecraft:trident"), Some("Fork"));
    let spec = LaunchSpec {
        item: Some(trident.with_damage(0)),
        ..LaunchSpec::default()
    };
    let trident = launch_with(world, player, ActorType::ThrownTrident, None, spec).unwrap();
    actors.push(("trident", trident));
    for (name, actor, climate) in [
        ("snowball", ActorType::Snowball, None),
        ("egg", ActorType::Egg, Some("cold")),
        ("pearl", ActorType::EnderPearl, None),
        ("splash potion", ActorType::SplashPotion, None),
        ("lingering potion", ActorType::LingeringPotion, None),
        ("experience bottle", ActorType::XpBottle, None),
        ("wind charge", ActorType::WindChargeProjectile, None),
    ] {
        let thrown = launch(world, player, actor, climate).unwrap();
        if name.ends_with("potion") {
            set_potion(world, thrown, 25);
        }
        actors.push((name, thrown));
    }

    let byte = |value: u8| NBTTag::Byte(tag::Byte(value));
    let star = tag::Compound::builder()
        .with(
            "FireworkColor",
            NBTTag::ByteArray(tag::ByteArray(vec![1, 4])),
        )
        .with("FireworkType", byte(1))
        .with("FireworkTrail", byte(1))
        .build();
    let fireworks = tag::Compound::builder()
        .with("Explosions", list([star]))
        .with("Flight", byte(2))
        .build();
    let fireworks = tag::Compound::builder()
        .with("Fireworks", NBTTag::Compound(fireworks))
        .build();
    let rocket = with_item_tag(&item(world, "minecraft:firework_rocket"), fireworks);
    let floor = FEET.floor().as_ivec3() - IVec3::Y;
    assert!(firework::launch_from_block(world, &rocket, floor, IVec3::Y));
    actors.push(("rocket", the_only::<Rocket>(world)));
    // One in five shatters and drops nothing.
    let named = with_custom_name(&item(world, "minecraft:ender_eye"), Some("Look"));
    for _ in 0..12 {
        assert!(eye::throw(world, player, &named));
    }
    let mut eyes = world.query_filtered::<Entity, With<ThrownEye>>();
    let eyes: Vec<Entity> = eyes.iter(world).collect();
    actors.extend(eyes.into_iter().map(|eye| ("eye", eye)));

    let sword = with_custom_name(&item(world, "minecraft:diamond_sword"), Some("Old"));
    let sword = with_block_lists(
        &sword.with_damage(3),
        &["minecraft:stone".to_owned()],
        &["minecraft:dirt".to_owned(), "minecraft:web".to_owned()],
    );
    let eyes = world.get::<Position>(player).unwrap().0;
    let sword = spawn_item_drop(world, eyes, sword, Some(player)).unwrap();
    world.entity_mut(sword).insert((
        Tags(vec!["mine".into()]),
        DespawnTimer {
            ticks_remaining: 1234,
        },
    ));
    assert_ne!(world.get::<ItemOwner>(sword).unwrap().0, NOBODY);
    actors.push(("item", sword));
    let orb = crate::entity::xp_orb::spawn_orb(world, FEET + DVec3::Y * 9.0, 307);
    world.get_mut::<Age>(orb).unwrap().0 = 77;
    actors.push(("orb", orb));
    let anvil = BlockRegistry::vanilla()
        .get_by_name("minecraft:chipped_anvil")
        .unwrap();
    let above = IVec3::new(3, -40, 3);
    let impact = Impact::of_anvil(anvil, above);
    assert!(impact.is_some());
    let state = anvil.max_state_id;
    actors.push(("anvil", spawn_falling(world, above, state, impact)));
    actors
}

/// Each kind comes back with all it had, and its record does not change.
#[test]
fn every_kind_keeps_its_state() {
    let mut h = running();
    let actors = one_of_each(&mut h);
    let world = h.world();
    // They have been in flight for a moment.
    world.resource_mut::<TickCounter>().current += 5;
    for (kind, actor) in actors {
        let (before, record) = (state(world, actor), save(world, actor));
        let motion = world.get::<Velocity>(actor).unwrap().0;
        let actor = reload(world, actor);
        assert_eq!(state(world, actor), before, "{kind}");
        assert_eq!(fields(&save(world, actor)), fields(&record), "{kind}");
        let now = world.get::<Velocity>(actor).unwrap().0;
        assert!(now.distance(motion) < 1.0e-6, "{kind}: {motion} {now}");
        if let Some(flags) = world.get::<ActorFlags>(actor) {
            let flag = |flag| flags.get(flag).unwrap();
            assert!(!flag(actor_flags::INVISIBLE), "{kind}");
            assert_eq!(flag(actor_flags::ONFIRE), kind == "arrow");
            let critical = matches!(kind, "arrow" | "wind charge");
            assert_eq!(flag(actor_flags::CRITICAL), critical, "{kind}");
            assert_eq!(flag(actor_flags::LINGERING), kind == "lingering potion");
        }
    }
}

/// A cloud goes on where it was: what is left of its radius and its time, its colour and
/// whose it is.
#[test]
fn a_cloud_goes_on_after_a_reload() {
    use crate::entity::definition::metadata::EntityMetadata;
    use crate::entity::projectile::cloud::{self, AreaEffectCloud, Breath, breathe};
    use jolyne::valentine::actor_data_i_ds as ids;
    let mut h = running();
    let player = h.player;
    let breath = Breath {
        radius: 3.0,
        ticks: 60,
        colour: 0x7f12_3456,
    };
    // Far from everybody.
    breathe(h.world(), player, DVec3::new(3.5, -20.0, 3.5), &breath);
    for _ in 0..20 {
        h.tick();
    }
    let world = h.world();
    let there = the_only::<AreaEffectCloud>(world);
    let before = format!("{:?}", world.get::<AreaEffectCloud>(there).unwrap());
    let shown = |world: &World, cloud| {
        let data = world.get::<EntityMetadata>(cloud).unwrap();
        let of = |key| format!("{:?}", data.get(key));
        [
            of(ids::DATA_RADIUS),
            of(ids::DATA_PARTICLE),
            of(ids::DATA_DURATION),
            of(ids::EFFECT_COLOR),
            of(ids::DATA_CHANGE_ON_PICKUP),
        ]
    };
    let data = shown(world, there);
    let there = reload(world, there);
    let after = format!("{:?}", world.get::<AreaEffectCloud>(there).unwrap());
    assert_eq!(after, before);
    assert_eq!(shown(world, there), data);
    let owner = world.get::<PlayerUniqueId>(player).unwrap().0;
    assert_eq!(world.get::<SavedOwner>(there).unwrap().id, owner);
    let tags = cloud::saved(world, there);
    assert!(tags.iter().any(|(name, _)| *name == "Duration"));
    for _ in 0..30 {
        h.tick();
    }
    assert!(h.world().get_entity(there).is_ok(), "ten ticks are left");
    for _ in 0..15 {
        h.tick();
    }
    assert!(h.world().get_entity(there).is_err());
}

/// A trident comes back with its enchantments and does not hurt twice, a creative
/// player's too, which nobody picks up.
#[test]
fn a_thrown_trident_keeps_what_its_enchantments_do() {
    let mut h = running();
    let player = h.player;
    let world = h.world();
    let loyal = world_stack(world, "minecraft:trident", 1).unwrap();
    let loyal = with_enchantments(&loyal, [(Enchantment::Loyalty, 3)]);
    for (given_back, spent) in [(true, false), (true, true), (false, true)] {
        let spec = LaunchSpec {
            item: given_back.then(|| loyal.clone()),
            ..LaunchSpec::default()
        };
        let thrown = launch_with(world, player, ActorType::ThrownTrident, None, spec).unwrap();
        trident::restore(world, thrown, loyal.clone(), spent);
        let thrown = reload(world, thrown);
        let (item, now_spent) = trident::saved(world, thrown).unwrap();
        assert_eq!(item.enchantment_level(Enchantment::Loyalty), 3);
        assert_eq!(now_spent, spent);
        assert_eq!(world.get::<ProjectileItem>(thrown).is_some(), given_back);
    }
}

/// An arrow shot straight down, the moment it sticks at the player's feet.
fn stuck_arrow(h: &mut Replay, given_back: bool) -> Entity {
    let player = h.player;
    let world = h.world();
    *world.get_mut::<Rotation>(player).unwrap() = Rotation::new(0.0, 90.0);
    let arrow = world_stack(world, "minecraft:arrow", 1).unwrap();
    let spec = LaunchSpec {
        speed: Some(1.0),
        item: given_back.then_some(arrow),
        throw_sound: false,
        ..LaunchSpec::default()
    };
    let arrow = launch_with(world, player, ActorType::Arrow, None, spec).unwrap();
    for _ in 0..10 {
        if h.world().get::<Stuck>(arrow).is_some() {
            return arrow;
        }
        h.tick();
    }
    panic!("the arrow never stuck");
}

fn arrows_held(h: &mut Replay) -> u32 {
    let player = h.player;
    let inventory = h.world().get::<MainInventory>(player).unwrap();
    let slots = inventory.0.slots().iter();
    slots
        .filter(|stack| stack.item_id() == "minecraft:arrow")
        .map(|stack| u32::from(stack.count))
        .sum()
}

/// A stuck arrow is picked up after a reload if it was to be picked up before,
/// and how long it has been stuck goes on counting.
#[test]
fn a_loaded_arrow_sticks_and_is_picked_up_as_before() {
    for given_back in [true, false] {
        let mut h = running();
        h.clear();
        let arrow = stuck_arrow(&mut h, given_back);
        let at = h.world().get::<Position>(arrow).unwrap().0;
        let arrow = reload(h.world(), arrow);
        assert!(h.world().get::<Stuck>(arrow).is_some());
        assert!(h.world().get::<Position>(arrow).unwrap().0.distance(at) < 1.0e-4);
        for _ in 0..12 {
            h.tick();
        }
        assert_eq!(arrows_held(&mut h), u32::from(given_back));
        assert_eq!(h.world().get_entity(arrow).is_err(), given_back);
    }

    let mut h = running();
    let arrow = stuck_arrow(&mut h, false);
    h.world().resource_mut::<TickCounter>().current += pickup::STUCK_LIFETIME - 10;
    let arrow = reload(h.world(), arrow);
    h.tick();
    assert!(h.world().get_entity(arrow).is_ok());
    for _ in 0..12 {
        h.tick();
    }
    assert!(h.world().get_entity(arrow).is_err(), "its minute is over");
}

/// A pearl the player at [`FEET`] threw, high over another corner of the floor.
fn thrown_pearl(h: &mut Replay) -> Entity {
    let player = h.player;
    let world = h.world();
    let pearl = launch(world, player, ActorType::EnderPearl, None).unwrap();
    let above = Position(DVec3::new(3.5, -40.0, 3.5));
    world
        .entity_mut(pearl)
        .insert((above, Velocity(DVec3::ZERO)));
    pearl
}

/// How far from [`FEET`] `player` is once every pearl has landed.
fn pulled(h: &mut Replay, player: Entity) -> f64 {
    // It falls for about 40.
    for _ in 0..80 {
        h.tick();
    }
    let mut pearls = h
        .world()
        .query_filtered::<(), With<crate::entity::components::Projectile>>();
    assert_eq!(pearls.iter(h.world()).count(), 0, "it landed");
    let feet = h.world().get::<Position>(player).unwrap().0;
    feet.with_y(FEET.y).distance(FEET)
}

/// BDS 1.26.51 (docs/quirks/bds.md): a pearl that was away with its chunk takes
/// its thrower along, one saved before a restart does not.
#[test]
fn a_loaded_pearl_pulls_its_thrower_until_the_server_restarts() {
    let mut h = running();
    let player = h.player;
    let pearl = thrown_pearl(&mut h);
    let record = save(h.world(), pearl);
    let thrower = *h.world().get::<PlayerUniqueId>(player).unwrap();
    reload(h.world(), pearl);
    assert!(pulled(&mut h, player) > 3.0);

    let mut restarted = running();
    let player = restarted.player;
    restarted.world().entity_mut(player).insert(thrower);
    let pearl = restore_mob(restarted.world(), &record).unwrap();
    assert_eq!(
        restarted.world().get::<SavedOwner>(pearl).unwrap().id,
        thrower.0,
        "it still says whose it is"
    );
    // Nor does the server after that one.
    let record = save(restarted.world(), pearl);
    assert!(!fields(&record).contains_key("ThrownInRun"));
    assert!(pulled(&mut restarted, player) < 0.1);
}

/// Its thrower may leave and join again while it flies.
#[test]
fn a_pearl_finds_a_thrower_who_joined_again() {
    let mut h = running();
    let player = h.player;
    thrown_pearl(&mut h);
    let thrower = *h.world().get::<PlayerUniqueId>(player).unwrap();
    h.server.despawn_player(SESSION);
    h.tick();
    let (outbound_tx, _outbound) = tokio::sync::mpsc::channel(4096);
    h.server
        .spawn_player(PlayerSpawnData {
            session_id: SESSION,
            display_name: "Steve".into(),
            xuid: None,
            uuid: Some("00000000-0000-0000-0000-000000000001".into()),
            runtime_id: 1,
            position: FEET + DVec3::Y * crate::entity::PLAYER_EYE_HEIGHT,
            outbound_tx,
            saved_data: None,
            chunk_radius: 2,
        })
        .unwrap();
    let player = the_only::<PlayerSession>(h.world());
    let world = h.world();
    world.entity_mut(player).insert(thrower);
    let actor = ActorRef::of(world, player);
    world
        .resource_mut::<OnlinePlayers>()
        .insert(SESSION, thrower, actor);
    assert!(pulled(&mut h, player) > 3.0);
}

/// A block falls on from where it was and becomes a block again.
#[test]
fn a_loaded_block_falls_on_and_lands() {
    let mut h = running();
    let sand = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:red_sand")
        .unwrap();
    let from = IVec3::new(4, -50, 4);
    let block = spawn_falling(h.world(), from, sand, None);
    for _ in 0..5 {
        h.tick();
    }
    let height = h.world().get::<Position>(block).unwrap().0.y;
    assert!(height < f64::from(from.y));
    let block = reload(h.world(), block);
    assert!((h.world().get::<Position>(block).unwrap().0.y - height).abs() < 1.0e-4);
    for _ in 0..60 {
        h.tick();
    }
    assert!(h.world().get_entity(block).is_err());
    assert_eq!(blocks::block_at(h.world(), (4, -60, 4)), Some(sand));
}

/// Records that are cut off, not finite, out of range or of things this server
/// does not know stay as they are in storage, and the rest of the chunk loads.
#[test]
fn a_broken_record_is_kept_and_costs_no_other() {
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    let at = DVec3::new(8.5, 20.0, 8.5);
    let stone = world_stack(world, "minecraft:stone", 1).unwrap();
    let item = spawn_item_drop(world, at, stone, None).unwrap();
    let orb = crate::entity::xp_orb::spawn_orb(world, at, 3);
    let sand = BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:sand")
        .unwrap();
    let block = spawn_falling(world, at.floor().as_ivec3(), sand, None);
    let [item_record, orb_record, block_record] =
        [item, orb, block].map(|actor| save(world, actor));
    for actor in [item, orb, block] {
        unload_mob(world, actor);
    }

    let compound = |name: &str| {
        NBTTag::Compound(
            tag::Compound::builder()
                .with_string("Name", name)
                .with_string("name", name)
                .with_byte("Count", 1u8)
                .with("states", NBTTag::Compound(tag::Compound::default()))
                .build(),
        )
    };
    let float = |value| NBTTag::Float(tag::Float(value));
    let nowhere = |value| NBTTag::List(tag::List(vec![float(value), float(1.0), float(1.0)]));
    let change = |record: &[u8], name: &str, value: Option<NBTTag>| {
        let mut fields = fields(record);
        match value {
            Some(value) => fields.insert(name.to_owned(), value),
            None => fields.remove(name),
        };
        bytes(&fields)
    };
    let mut broken = vec![
        change(&item_record, "Pos", Some(nowhere(f32::NAN))),
        change(&item_record, "Motion", Some(nowhere(f32::INFINITY))),
        change(&item_record, "Item", None),
        change(&item_record, "Item", Some(compound(""))),
        change(&item_record, "Age", Some(float(1.0))),
        change(&orb_record, VALUE, Some(NBTTag::Int(tag::Int(-1)))),
        change(&orb_record, VALUE, None),
        change(
            &block_record,
            BLOCK,
            Some(compound("minecraft:no_such_block")),
        ),
        change(&block_record, BLOCK, None),
        item_record[..item_record.len() / 2].to_vec(),
    ];
    let mut stored: Vec<StoredActor> = (100..)
        .zip(broken.iter().cloned())
        .map(|(unique_id, nbt)| StoredActor { unique_id, nbt })
        .collect();
    let id = |record: &[u8]| match &fields(record)["UniqueID"] {
        NBTTag::Long(id) => id.0,
        other => panic!("{other:?}"),
    };
    // The good ones are the last ones.
    for nbt in [item_record, orb_record, block_record] {
        let unique_id = id(&nbt);
        stored.push(StoredActor { unique_id, nbt });
    }
    let all = stored.len();
    world.entity_mut(chunk).insert(PendingActorRestore(stored));
    restore_some_actors(world, chunk, usize::MAX);

    let mut loaded = world.query_filtered::<Entity, With<MobUniqueId>>();
    assert_eq!(loaded.iter(world).count(), 3, "the whole ones load");
    let snapshot = snapshot_chunks(world, &[chunk], false).remove(0);
    let written = snapshot.column.expect("something to write").actors;
    assert_eq!(written.len(), all);
    let mut kept: Vec<Vec<u8>> = written
        .into_iter()
        .filter(|actor| (100..200).contains(&actor.unique_id))
        .map(|actor| actor.nbt)
        .collect();
    kept.sort();
    broken.sort();
    assert_eq!(kept, broken, "byte for byte");
}

/// A chunk full of items loads over several ticks. A save in between writes all
/// of them.
#[test]
fn a_chunk_full_of_items_loads_bit_by_bit() {
    const ITEMS: usize = 300;
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    let stone = world_stack(world, "minecraft:stone", 1).unwrap();
    let at = DVec3::new(8.5, 20.0, 8.5);
    let stored: Vec<StoredActor> = (0..ITEMS)
        .map(|_| {
            let item = spawn_item_drop(world, at, stone.clone(), None).unwrap();
            let (nbt, unique_id) = (save(world, item), unique_id(world, item));
            unload_mob(world, item);
            StoredActor { unique_id, nbt }
        })
        .collect();
    world.entity_mut(chunk).insert(PendingActorRestore(stored));
    let mut items = world.query_filtered::<(), With<DroppedItem>>();
    let (mut before, mut ticks) = (0, 0);
    while world.get::<PendingActorRestore>(chunk).is_some() {
        restore_loaded_chunk_actors(world);
        let now = items.iter(world).count();
        assert!((1..=128).contains(&(now - before)), "{before} to {now}");
        let snapshot = snapshot_chunks(world, &[chunk], false).remove(0);
        assert_eq!(snapshot.column.unwrap().actors.len(), ITEMS);
        (before, ticks) = (now, ticks + 1);
    }
    assert_eq!(before, ITEMS);
    assert!(ticks >= 3);
}

/// Only the numbers are written into a kept record. It is the one the actor would
/// get if it was encoded again, whatever changed, and whatever its name says.
#[test]
fn a_kept_record_is_the_one_encoded_now() {
    type Change = fn(&mut World, Entity);
    const NEW_GATE: &str = "a gate it did not have";
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let at = DVec3::new(8.5, 20.0, 8.5);
    let stone = world_stack(world, "minecraft:stone", 7).unwrap();
    // What precedes the position in a record, in a tag that comes before it.
    let stone = with_custom_name(&stone, Some("\t\u{3}\u{0}Pos\u{5}\u{3}\u{0}\u{0}\u{0}"));
    let item = spawn_item_drop(world, at, stone, None).unwrap();
    let orb = crate::entity::xp_orb::spawn_orb(world, at, 3);
    let moves: Change = |world, actor| {
        let mut actor = world.entity_mut(actor);
        actor.insert((
            Position(DVec3::new(9.25, 21.5, 7.0)),
            Velocity(DVec3::new(0.5, -0.25, 0.125)),
            OnGround(true),
        ));
        if let Some(mut timer) = actor.get_mut::<DespawnTimer>() {
            timer.ticks_remaining -= 1000;
        }
        if let Some(mut age) = actor.get_mut::<Age>() {
            age.0 += 1000;
        }
    };
    let changes: [(&str, bool, Change); 6] = [
        ("nothing", true, |_, _| {}),
        ("moves", true, moves),
        ("a gate it has", true, |world, actor| {
            if let Some(mut delay) = world.get_mut::<PickupDelay>(actor) {
                *delay = PickupDelay::restored(3, 0);
            }
        }),
        // Nobody threw it, so its record had no place for this one.
        (NEW_GATE, false, |world, actor| {
            if let Some(mut delay) = world.get_mut::<PickupDelay>(actor) {
                *delay = PickupDelay::restored(3, 7);
            }
        }),
        ("tags", false, |world, actor| {
            world.entity_mut(actor).insert(Tags(vec!["mine".into()]));
        }),
        ("what it is", false, |world, actor| {
            if let Some(mut stack) = world.get_mut::<ItemEntityStack>(actor) {
                stack.0.count = 3;
            }
            if let Some(mut orb) = world.get_mut::<XpOrb>(actor) {
                orb.value = 17;
            }
        }),
    ];
    for actor in [item, orb] {
        save(world, actor);
        for (what, keeps, change) in changes {
            change(world, actor);
            let id = Some(unique_id(world, actor));
            // An orb has no gates.
            let keeps = keeps || what == NEW_GATE && actor == orb;
            assert_eq!(!kept::is_missing(world, actor, id), keeps, "{what}");
            let kept = save(world, actor);
            world.entity_mut(actor).remove::<KeptRecord>();
            let new = save(world, actor);
            assert_eq!(fields(&kept), fields(&new), "{what}");
            assert!(kept == new, "{what}");
        }
        // Only the age may be older.
        moves(world, actor);
        let id = unique_id(world, actor);
        let older = encode_actor(world, actor, id, Ages::Kept).unwrap();
        let (mut older, mut now) = (fields(&older), fields(&save(world, actor)));
        assert_ne!(older.remove(AGE), now.remove(AGE));
        assert_eq!(older, now);
    }
}

/// An arrow that flew out of the loaded chunks waits there in memory. It is
/// saved with the chunk beside it, until its own chunk loads.
#[test]
fn an_arrow_beyond_the_loaded_chunks_is_saved_with_the_one_beside_it() {
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    let feet = DVec3::new(17.0, 30.0, 8.0);
    let cause = crate::entity::mob::SpawnCause::Spawned;
    crate::entity::mob::spawn_mob(world, "minecraft:arrow", feet, 0.0, cause).unwrap();
    let saved_with = |world: &mut World, chunks: &[Entity]| -> Vec<usize> {
        let snapshots = snapshot_chunks(world, chunks, false);
        let columns = snapshots.into_iter().map(|snapshot| snapshot.column);
        columns
            .map(|column| column.map_or(0, |column| column.actors.len()))
            .collect()
    };
    assert_eq!(saved_with(world, &[chunk]), [1]);
    let its_own = world.get_or_create_chunk(1, 0).unwrap();
    assert_eq!(saved_with(world, &[chunk, its_own]), [0, 1]);
}

/// Thousands of items and orbs are gone soon after they were copied. The ones
/// whose first copy is still being written must not be forgotten: once it is,
/// storage lists them.
#[test]
fn an_actor_gone_while_it_is_written_is_remembered() {
    let mut server = void_server();
    let world = server.ecs.world_mut();
    let chunk = world.get_or_create_chunk(0, 0).unwrap();
    let at = DVec3::new(8.5, 20.0, 8.5);
    let orb = crate::entity::xp_orb::spawn_orb(world, at, 3);
    let id = unique_id(world, orb);
    world.get_mut::<ChunkActorStore>(chunk).unwrap().writing = vec![id];
    world.despawn(orb);
    for _ in 0..2 * super::super::MIN_PRUNE {
        let orb = crate::entity::xp_orb::spawn_orb(world, at, 3);
        unique_id(world, orb);
        world.despawn(orb);
    }
    snapshot_chunks(world, &[chunk], false);
    let ids = world.resource::<ActorIds>();
    assert_eq!(ids.gone.iter().collect::<Vec<_>>(), [&id]);
}

/// Whose an arrow was: `OwnerKind` says it; `player` 0 is a mob's in BDS's records, but
/// in our older ones, which have `FlightTicks`, also a player's who had left.
#[test]
fn an_arrows_record_says_whose_it_was() {
    use crate::entity::projectile::OwnerKind;
    let mut h = running();
    let player = h.player;
    let world = h.world();
    let spec = LaunchSpec::default();
    let arrow = launch_with(world, player, ActorType::Arrow, None, spec).unwrap();
    let record = save(world, arrow);
    world.despawn(arrow);
    let kind = |world: &mut World, dropped: &[&str], by_player: u8| {
        let mut fields = fields(&record);
        for name in dropped {
            fields.remove(*name).expect("it is in the record");
        }
        fields.insert("player".into(), NBTTag::Byte(tag::Byte(by_player)));
        let arrow = restore_mob(world, &bytes(&fields)).unwrap();
        let kind = world.get::<OwnerKind>(arrow).copied();
        world.despawn(arrow);
        kind
    };
    assert_eq!(kind(world, &[], 0), Some(OwnerKind::Player));
    assert_eq!(kind(world, &["OwnerKind"], 1), Some(OwnerKind::Player));
    assert_eq!(kind(world, &["OwnerKind"], 0), None);
    let bds = ["OwnerKind", "FlightTicks"];
    assert_eq!(kind(world, &bds, 0), Some(OwnerKind::Mob));
}
