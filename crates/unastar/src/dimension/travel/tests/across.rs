//! Mobs, items and projectiles in portals, and pearls whose thrower is
//! elsewhere (`docs/research/dimensions-bds-1.26.51.md`, Q7 and Q7b).

use glam::IVec3;
use unastar_data::actor_identifiers::ActorType;

use super::*;
use crate::dimension::portal::is_portal;
use crate::dimension::portal::passers::{COOLDOWN, CameThrough};
use crate::dimension::portal::records::PortalRecords;
use crate::entity::components::{DroppedItem, EffectType, Effects, Tags, Velocity};
use crate::entity::mob::components::explode::Fuse;
use crate::entity::mob::interaction::naming::{CustomName, set_custom_name};
use crate::entity::mob::persistence::{
    self, MobUniqueId, encode_for_tests, restore_actors_of_chunk, unload_mob,
};
use crate::entity::mob::{ActorReference, MobKind, MobRegistry, spawn_mob_as};
use crate::entity::projectile::launch;
use crate::entity::projectile::pearl::Pearl;
use crate::entity::spawn_item_drop;
use crate::entity::xp_orb::{XpOrb, spawn_orb};
use crate::item::test_support::stack;
use crate::server::game::explosion::prime_tnt;
use crate::storage::StoredActor;
use crate::world::ecs::PendingActorRestore;

/// The lowest west cell of the portal of 2 by 3 along x that stands in each
/// dimension, and the middle of its lowest cells.
const CORNER: [IVec3; 2] = [IVec3::new(4, 16, 4), IVec3::new(2, 16, 2)];
const INSIDE: DVec3 = DVec3::new(5.0, 16.0, 4.5);
const INSIDE_THERE: DVec3 = DVec3::new(3.0, 16.0, 2.5);

impl Room {
    /// Steve in the Overworld and Alex in the Nether, so both are in memory.
    fn of_both(server: GameServer) -> Self {
        let mut room = Self::of(server);
        room.join(1, "Steve", HOME);
        room.join(2, "Alex", HOME);
        room.go(2, Nether);
        room.settle();
        room
    }

    /// Builds and lights the portal of `dimension`.
    fn portal(&mut self, dimension: Dimension) {
        let corner = CORNER[dimension.wire() as usize];
        for along in -1..=2 {
            for up in -1..=3 {
                if !(0..2).contains(&along) || !(0..3).contains(&up) {
                    let IVec3 { x, y, z } = corner + IVec3::new(along, up, 0);
                    self.run(&format!(
                        "execute in {dimension} run setblock {x} {y} {z} obsidian"
                    ));
                }
            }
        }
        let IVec3 { x, y, z } = corner;
        self.run(&format!(
            "execute in {dimension} run setblock {x} {y} {z} fire"
        ));
        self.turn();
        let lit = self.here(dimension, |world| {
            block_at(world, (x, y, z)).is_some_and(is_portal)
        });
        assert!(lit, "in {dimension}");
    }

    fn here<R>(&mut self, dimension: Dimension, f: impl FnOnce(&mut World) -> R) -> R {
        within(self.server.ecs.world_mut(), dimension, f).expect("the server runs it")
    }

    /// Puts an actor still, with its feet at `feet`.
    fn place(&mut self, actor: ActorRef, feet: DVec3) {
        let mut actor = actor.get_mut(self.server.ecs.world_mut()).unwrap();
        actor.insert((Position(feet), Velocity::default()));
    }

    fn spawn(&mut self, dimension: Dimension, name: &str, feet: DVec3) -> ActorRef {
        self.here(dimension, |world| {
            let mob = spawn_mob(world, name, feet, 0.0, SpawnCause::Spawned).unwrap();
            ActorRef::of(world, mob)
        })
    }

    /// Everything with a `T`, wherever it is.
    fn all<T: Component>(&self) -> Vec<ActorRef> {
        worlds(self.server.ecs.world())
            .flat_map(|world| {
                let found = world.try_query_filtered::<Entity, With<T>>();
                found.map_or_else(Vec::new, |mut found| {
                    let found = found.iter(world);
                    found.map(|actor| ActorRef::of(world, actor)).collect()
                })
            })
            .collect()
    }

    /// The mobs of a kind, wherever they are.
    fn mobs(&self, name: &str) -> Vec<ActorRef> {
        let mut mobs = self.all::<MobKind>();
        mobs.retain(|mob| {
            let mob = mob.get(self.server.ecs.world()).unwrap();
            mob.get::<MobKind>().unwrap().0.identifier.as_ref() == name
        });
        mobs
    }
}

/// An item of `name` lying in the current dimension at `feet`.
fn item(world: &mut World, name: &str, count: u8, feet: DVec3) -> ActorRef {
    let item = spawn_item_drop(world, feet, stack(name, count), None).unwrap();
    world.entity_mut(item).insert(Velocity::default());
    ActorRef::of(world, item)
}

/// Q7: nothing goes and nothing is built while the Nether has no portal; with
/// one, a mob, an item, an orb, TNT and a snowball are through within 3 ticks,
/// with what BDS lets them keep and without what it takes.
#[test]
fn what_touches_a_portal_goes_when_the_other_side_has_one() {
    let mut room = Room::of_both(server());
    // It comes with the level data, which this server has none of.
    let world = room.server.ecs.world_mut();
    world.insert_resource(Scoreboard::default());
    room.portal(Overworld);
    let cow = room.spawn(Overworld, "minecraft:cow", INSIDE);
    let id = cow
        .within(room.server.ecs.world_mut(), |world, cow| {
            let id = persistence::unique_id(world, cow);
            let mut entity = world.entity_mut(cow);
            set_custom_name(&mut entity, "Bess");
            entity.insert((Tags(vec!["mine".into()]), Rotation::new(90.0, 0.0)));
            entity.get_mut::<Health>().unwrap().current = 7.0;
            let mut effects = Effects::default();
            effects.add(EffectType::SPEED, 1, 6000);
            entity.insert(effects);
            let holder = ScoreHolder::Entity(ActorRef::of(world, cow));
            let mut board = world.resource_mut::<Scoreboard>();
            assert!(board.add_objective("o", "o", "dummy"));
            board.set_score(&holder, "o", 5);
            id
        })
        .unwrap();
    for _ in 0..5 {
        room.place(cow, INSIDE);
        room.turn();
    }
    assert!(cow.get(room.server.ecs.world()).is_some(), "it stays");
    let portals = |room: &Room| {
        let records = room.server.ecs.world().resource::<PortalRecords>();
        records.iter().count()
    };
    assert_eq!(portals(&room), 1, "only players have one built");

    room.portal(Nether);
    room.place(cow, INSIDE);
    room.here(Overworld, |world| {
        let drop = item(world, "minecraft:diamond", 5, INSIDE).entity();
        let orb = spawn_orb(world, INSIDE, 3);
        for tagged in [drop, orb] {
            world.entity_mut(tagged).insert(Tags(vec!["mine".into()]));
        }
        prime_tnt(world, CORNER[0], None).unwrap();
    });
    room.spawn(Overworld, "minecraft:snowball", INSIDE + DVec3::Y * 1.5);
    let mut came = BTreeSet::new();
    for _ in 0..3 {
        room.turn();
        let world = room.server.ecs.world();
        for actor in room.all::<CameThrough>() {
            assert_eq!(actor.dimension(), Nether);
            let actor = actor.get(world).unwrap();
            let kind = match actor.get::<MobKind>() {
                Some(kind) => kind.0.identifier.to_string(),
                None if actor.contains::<XpOrb>() => "orb".into(),
                None => "item".into(),
            };
            if came.insert(kind.clone()) {
                let feet = actor.get::<Position>().unwrap().0;
                // They hop or push each other a little on their way, the TNT was lit
                // half a block aside, and each keeps its share of the portal's width.
                let across = feet.with_x(INSIDE_THERE.x).distance(INSIDE_THERE);
                assert!(across < 1e-9, "{kind} at {feet}");
                assert!((feet.x - INSIDE_THERE.x).abs() < 0.9, "{kind} at {feet}");
            }
        }
    }
    let expected = [
        "item",
        "minecraft:cow",
        "minecraft:snowball",
        "minecraft:tnt",
        "orb",
    ];
    assert!(came.iter().eq(expected), "{came:?}");
    assert_eq!(room.count("minecraft:diamond"), 5);
    for left in [room.all::<DroppedItem>(), room.all::<XpOrb>()] {
        let [one] = left[..] else {
            panic!("{left:?}");
        };
        assert_eq!(one.dimension(), Nether);
        let one = one.get(room.server.ecs.world()).unwrap();
        assert_eq!(one.get::<Tags>().unwrap().0, ["mine"]);
    }

    let world = room.server.ecs.world();
    let [cow] = room.mobs("minecraft:cow")[..] else {
        panic!("one cow");
    };
    let holder = ScoreHolder::Entity(cow);
    let score = world.resource::<Scoreboard>().score(&holder, "o");
    assert_eq!(score, None, "BDS forgets it");
    let cow = cow.get(world).unwrap();
    assert_eq!(cow.get::<MobUniqueId>(), Some(&MobUniqueId(id)));
    assert_eq!(cow.get::<CustomName>().unwrap().0, "Bess");
    assert_eq!(cow.get::<Tags>().unwrap().0, ["mine"]);
    assert_eq!(cow.get::<Health>().unwrap().current, 7.0);
    let speed = &cow.get::<Effects>().unwrap().active[&EffectType::SPEED];
    assert!((5900..6000).contains(&speed.duration_ticks));
    let [tnt] = room.mobs("minecraft:tnt")[..] else {
        panic!("one TNT");
    };
    let fuse = tnt.get(world).unwrap().get::<Fuse>().unwrap().remaining;
    assert!((70..80).contains(&fuse), "it burns on: {fuse}");
}

/// The yaw is 0 on arrival (Q7).
#[test]
fn a_mob_arrives_facing_south() {
    let mut room = Room::of_both(server());
    room.portal(Overworld);
    room.portal(Nether);
    let cow = room.spawn(Overworld, "minecraft:cow", INSIDE);
    let mut cow = cow.get_mut(room.server.ecs.world_mut()).unwrap();
    cow.insert(Rotation::new(90.0, 0.0));
    // The turn's journeys come last, so nothing has turned it yet.
    for _ in 0..3 {
        room.turn();
        if let [cow] = room.all::<CameThrough>()[..] {
            let cow = cow.get(room.server.ecs.world()).unwrap();
            assert_eq!(cow.get::<Rotation>().unwrap().yaw, 0.0);
            return;
        }
    }
    panic!("it never went");
}

/// Neither who rides nor its mount goes, nor what is bound to its dimension.
#[test]
fn riders_mounts_and_arrows_stay() {
    let mut room = Room::of_both(server());
    room.portal(Overworld);
    room.portal(Nether);
    // Grown ones, for what comes otherwise is drawn, and not every pair can ride.
    let mut grown = |name: &str, event: &str| {
        room.here(Overworld, |world| {
            let grown = ActorReference {
                identifier: Arc::from(name),
                event: Some(Arc::from(event)),
            };
            let mob = spawn_mob_as(world, &grown, HOME, 0.0, SpawnCause::Spawned).unwrap();
            ActorRef::of(world, mob)
        })
    };
    let horse = grown("minecraft:skeleton_horse", "minecraft:spring_trap");
    let zombie = grown("minecraft:zombie", "minecraft:as_adult");
    let arrow = room.spawn(Overworld, "minecraft:arrow", HOME);
    let sits = horse.within(room.server.ecs.world_mut(), |world, horse| {
        mount(world, zombie.entity(), horse, Boarding::Placed).is_ok()
    });
    assert_eq!(sits, Some(true));
    for _ in 0..5 {
        room.place(horse, INSIDE);
        room.place(arrow, INSIDE + DVec3::Y * 1.5);
        room.turn();
    }
    for stays in [horse, zombie, arrow] {
        assert!(stays.get(room.server.ecs.world()).is_some());
    }
    assert!(room.all::<CameThrough>().is_empty());
}

/// Portals take none of the actors the packs bind to their dimension; those of
/// them that can be spawned here.
#[test]
fn portals_leave_everything_that_is_bound_to_its_dimension() {
    let mut room = Room::of(server());
    let stay = room.here(Overworld, |world| {
        let bound = unastar_data::actor_definitions::vanilla()
            .iter()
            .filter(|definition| {
                let component = "minecraft:dimension_bound";
                definition.components.contains_key(component)
            })
            .map(|definition| definition.description.identifier.to_string());
        let mut stay = Vec::new();
        for name in bound.collect::<Vec<_>>() {
            if world.resource::<MobRegistry>().get(&name).is_none() {
                continue;
            }
            let actor = spawn_mob(world, &name, INSIDE, 0.0, SpawnCause::Spawned).unwrap();
            assert!(!may_go(world, actor), "{name}");
            stay.push(name);
        }
        // A creaking is bound by the group its heart calls it with.
        let called = ActorReference {
            identifier: Arc::from("minecraft:creaking"),
            event: Some(Arc::from("minecraft:entity_spawned_by_creaking_heart")),
        };
        let called = spawn_mob_as(world, &called, INSIDE, 0.0, SpawnCause::Spawned).unwrap();
        assert!(!may_go(world, called), "the creaking of a heart");
        stay.sort();
        stay
    });
    let expected = [
        "arrow",
        "dragon_fireball",
        "ender_dragon",
        "fireball",
        "fishing_hook",
        "small_fireball",
        "thrown_trident",
        "wither_skull",
        "wither_skull_dangerous",
    ];
    for name in expected {
        assert!(stay.contains(&format!("minecraft:{name}")), "{name}");
    }
}

/// What stays in the portal it came out of is not sent back; it goes back once
/// it was outside and came in again.
#[test]
fn nothing_goes_back_by_itself() {
    let mut room = Room::of_both(server());
    room.portal(Overworld);
    room.portal(Nether);
    room.here(Overworld, |world| {
        item(world, "minecraft:diamond", 1, INSIDE);
    });
    for _ in 0..COOLDOWN + 40 {
        room.turn();
    }
    let [there] = room.all::<DroppedItem>()[..] else {
        panic!("one item");
    };
    assert_eq!(there.dimension(), Nether);
    room.place(there, INSIDE_THERE + DVec3::Z * 3.0);
    room.turn();
    room.turn();
    room.place(there, INSIDE_THERE);
    for _ in 0..3 {
        room.turn();
    }
    let [back] = room.all::<DroppedItem>()[..] else {
        panic!("one item");
    };
    assert_eq!(back.dimension(), Overworld);
}

/// A farm: a thousand items at once go a bounded number a tick, and none is
/// lost or there twice on the way.
#[test]
fn a_thousand_items_cross_a_few_at_a_time() {
    const ITEMS: usize = 1000;
    let mut room = Room::of_both(server());
    room.portal(Overworld);
    room.portal(Nether);
    room.here(Overworld, |world| {
        for _ in 0..ITEMS {
            item(world, "minecraft:iron_sword", 1, INSIDE);
        }
    });
    let (mut gone, mut turns) = (0, 0);
    while gone < ITEMS {
        room.turn();
        turns += 1;
        assert!(turns < 40, "{gone} went");
        let items = room.all::<DroppedItem>();
        assert_eq!(items.len(), ITEMS, "after {turns} turns");
        let there = items.iter().filter(|item| item.dimension() == Nether);
        let there = there.count();
        assert!(there - gone <= MOVES_PER_TICK, "{there} after {gone}");
        gone = there;
    }
}

/// A traveller is stored where it went, once, whatever its old chunk's list
/// still says.
#[test]
fn a_traveller_is_saved_on_one_side() {
    let name = format!("unastar-across-{}", uuid::Uuid::new_v4());
    let dir = TempDir(std::env::temp_dir().join(name));
    std::fs::create_dir_all(&dir.0).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let stored = || {
        let provider = LevelDBWorldProvider::open(dir.0.join("db")).expect("open leveldb");
        let mut server = server();
        let world = server.ecs.world_mut();
        world
            .resource_mut::<ChunkManager>()
            .set_provider(Arc::new(provider));
        Room::of_both(server)
    };
    let mut room = stored();
    let cow = room.spawn(Overworld, "minecraft:cow", HOME);
    let id = cow.within(room.server.ecs.world_mut(), persistence::unique_id);
    let id = id.unwrap();
    let saved = runtime.block_on(room.server.save_and_close_storage());
    assert!(saved.closed && saved.chunks_failed == 0);
    drop(room);

    // It comes back from storage and goes.
    let mut room = stored();
    room.until("the stored cow", |room| {
        !room.mobs("minecraft:cow").is_empty()
    });
    room.portal(Overworld);
    room.portal(Nether);
    let cow = room.mobs("minecraft:cow")[0];
    assert_eq!(cow.dimension(), Overworld);
    room.place(cow, INSIDE);
    room.until("the crossing", |room| {
        room.mobs("minecraft:cow")[0].dimension() == Nether
    });
    let saved = runtime.block_on(room.server.save_and_close_storage());
    assert!(saved.closed && saved.chunks_failed == 0);
    drop(room);

    let mut room = stored();
    room.until("the stored cow", |room| {
        !room.mobs("minecraft:cow").is_empty()
    });
    let [cow] = room.mobs("minecraft:cow")[..] else {
        panic!("one cow");
    };
    assert_eq!(cow.dimension(), Nether);
    let kept = cow.get(room.server.ecs.world()).unwrap();
    assert_eq!(kept.get::<MobUniqueId>(), Some(&MobUniqueId(id)));

    // The chunk it left was not written before a crash: it still lists it.
    let nbt = cow.within(room.server.ecs.world_mut(), |world, cow| {
        let nbt = encode_for_tests(world, cow);
        unload_mob(world, cow);
        nbt
    });
    let nbt = nbt.unwrap();
    for (dimension, comes) in [(Overworld, 0), (Nether, 1)] {
        room.here(dimension, |world| {
            let chunk = world.resource::<ChunkManager>().get_by_coords(0, 0);
            let chunk = chunk.expect("in memory");
            let actor = StoredActor {
                unique_id: id,
                nbt: nbt.clone(),
            };
            let waiting = PendingActorRestore(vec![actor]);
            world.entity_mut(chunk).insert(waiting);
            restore_actors_of_chunk(world, chunk);
        });
        assert_eq!(room.mobs("minecraft:cow").len(), comes, "in {dimension}");
    }
    runtime.block_on(room.server.save_and_close_storage());
}

/// The random ticks of an Overworld portal bring a zombified piglin now and
/// then, who does not go back in at once.
#[test]
fn a_zombified_piglin_comes_out_of_a_portal() {
    let mut room = Room::of_both(server());
    room.portal(Overworld);
    room.portal(Nether);
    room.here(Overworld, |world| {
        world.insert_resource(crate::entity::EntityRandom::seeded(7));
        *world.resource_mut::<crate::world::rules::Difficulty>() =
            crate::world::rules::Difficulty::Hard;
    });
    room.run("gamemode creative Steve");
    room.run("gamerule domobspawning true");
    room.run("gamerule randomtickspeed 4096");
    let overworld = |room: &Room| {
        let mut pigmen = room.mobs("minecraft:zombie_pigman");
        pigmen.retain(|pigman| pigman.dimension() == Overworld);
        pigmen
    };
    let turns = (0..4000).find(|_| {
        room.turn();
        !overworld(&room).is_empty()
    });
    assert!(turns.is_some(), "none came");
    let pigman = overworld(&room)[0];
    room.run("gamerule randomtickspeed 0");
    for _ in 0..5 {
        room.place(pigman, INSIDE);
        room.turn();
    }
    assert!(pigman.get(room.server.ecs.world()).is_some(), "it stays");
}

// ── Pearls ──────────────────────────────────────────────────────────────

/// The floor of the pool of bubbles, and the height of its surface.
const POOL: IVec3 = IVec3::new(12, 15, 12);
const SURFACE: i32 = 26;

impl Room {
    /// Steve's pearl bobs in a pool of bubbles over soul sand (Q7b, `stasis`).
    fn with_a_floating_pearl() -> Self {
        let mut room = Self::of(server());
        room.join(1, "Steve", HOME);
        let IVec3 { x, y, z } = POOL;
        let (low, high) = (y + 1, SURFACE - 1);
        room.run(&format!(
            "fill {} {low} {} {} {high} {} glass",
            x - 1,
            z - 1,
            x + 1,
            z + 1
        ));
        room.run(&format!("fill {x} {low} {z} {x} {high} {z} water"));
        room.run(&format!("setblock {x} {y} {z} soul_sand"));
        room.turn();
        let pearl = room.with(1, |world, player| {
            let pearl = launch(world, player, ActorType::EnderPearl, None).unwrap();
            ActorRef::of(world, pearl)
        });
        let above = f64::from(SURFACE) + 1.0;
        room.place(
            pearl,
            DVec3::new(f64::from(x) + 0.5, above, f64::from(z) + 0.5),
        );
        room.bobs(120);
        room
    }

    /// The pearl goes on bobbing for `turns`: up out of the water and down
    /// into it, and never to the floor.
    fn bobs(&mut self, turns: u32) {
        let (mut lowest, mut highest) = (f64::MAX, f64::MIN);
        for _ in 0..turns {
            self.turn();
            let [pearl] = self.all::<Pearl>()[..] else {
                panic!("the pearl is gone");
            };
            let pearl = pearl.get(self.server.ecs.world()).unwrap();
            let y = pearl.get::<Position>().unwrap().0.y;
            (lowest, highest) = (lowest.min(y), highest.max(y));
        }
        let surface = f64::from(SURFACE);
        assert!(lowest < surface && lowest > surface - 9.0, "{lowest}");
        assert!(highest > surface && highest < surface + 11.0, "{highest}");
    }

    /// Shuts the pool, and waits until the pearl hit the lid.
    fn shut(&mut self) {
        let IVec3 { x, z, .. } = POOL;
        self.run(&format!("setblock {x} {SURFACE} {z} stone"));
        for _ in 0..200 {
            self.turn();
            if self.all::<Pearl>().is_empty() {
                self.settle();
                return;
            }
        }
        panic!("the pearl never landed");
    }

    /// Whether Steve stands at the pool.
    fn pulled(&self) -> bool {
        let at = self.feet(1) - POOL.as_dvec3();
        self.actor(1).dimension() == Overworld && at.x.hypot(at.z) < 2.5
    }
}

/// The stasis chamber's cases (Q7b): what happened to the thrower while the
/// pearl floated, and whether it is pulled when the lid shuts.
#[test]
fn a_stasis_chamber_pulls_whom_it_pulls_on_bds() {
    type Meanwhile = fn(&mut Room);
    let cases: [(&str, Meanwhile, bool); 6] = [
        ("near", |_| {}, true),
        ("in the Nether", |room| room.go(1, Nether), false),
        (
            "in the Nether and back",
            |room| {
                room.go(1, Nether);
                room.settle();
                room.go(1, Overworld);
            },
            true,
        ),
        (
            "left and joined again",
            |room| {
                let record = room.with(1, |world, player| player_record(world, player));
                let (_, record) = record.expect("a player with a record");
                room.server.despawn_player(1);
                room.clients.clear();
                room.bobs(60);
                let eyes = HOME + DVec3::Y * PLAYER_EYE_HEIGHT;
                room.join_in(1, "Steve", Overworld, eyes, Some(record));
            },
            true,
        ),
        ("creative", |room| room.run("gamemode creative Steve"), true),
        (
            "spectator",
            |room| room.run("gamemode spectator Steve"),
            true,
        ),
    ];
    for (case, meanwhile, pulled) in cases {
        let mut room = Room::with_a_floating_pearl();
        meanwhile(&mut room);
        room.settle();
        assert!(!room.pulled(), "{case}: not yet");
        let before = (room.actor(1).dimension(), room.feet(1));
        room.shut();
        assert_eq!(room.pulled(), pulled, "{case}");
        if !pulled {
            let after = (room.actor(1).dimension(), room.feet(1));
            assert_eq!(before, after, "{case}");
        }
    }
}

/// A thrower who died is pulled once it lives again; one who is gone is not
/// missed by the pearl.
#[test]
fn a_pearl_pulls_a_thrower_who_died_and_none_who_left() {
    let mut room = Room::with_a_floating_pearl();
    room.run("kill Steve");
    room.turn();
    assert!(room.get::<Dead>(1).is_some());
    room.with(1, |world, player| {
        world.entity_mut(player).remove::<Dead>();
        world.get_mut::<Health>(player).unwrap().current = 20.0;
    });
    room.shut();
    assert!(room.pulled());

    let mut room = Room::with_a_floating_pearl();
    room.server.despawn_player(1);
    room.clients.clear();
    room.shut();
    assert!(room.all::<Pearl>().is_empty());
}

/// The pearl floats and pulls where nobody is near, long after its chunk
/// would have left memory (Q7b, `pearl-chunk`).
#[test]
fn a_pearl_keeps_its_chunk() {
    let mut room = Room::with_a_floating_pearl();
    room.run("gamemode creative Steve");
    room.run("tp Steve 700 100 700");
    let grace = room
        .server
        .ecs
        .world()
        .resource::<crate::world::ecs::ChunkLoadConfig>()
        .unload_grace_ticks;
    room.bobs(grace + 100);
    room.here(Overworld, |world| {
        let chunks = world.resource::<ChunkManager>();
        assert!(chunks.contains_coords(POOL.x >> 4, POOL.z >> 4));
        assert!(!chunks.contains_coords(-1, -1), "the others are gone");
    });
    room.shut();
    assert!(room.pulled());
}

/// Whom a chamber pulls that was left alone (`unastar-data/data/measured/stasis.json`):
/// its thrower only where somebody stayed or somebody's spawn point keeps its land. The
/// rows known to differ are in `docs/research/differences-found.md`; one that agrees
/// again has to leave the list.
#[test]
fn a_chamber_left_alone_pulls_whom_it_pulls_on_bds() {
    const TABLE: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-data/data/measured/stasis.json"
    ));
    const DIFFERS: [&str; 2] = [
        "alone 1,400 ticks, thrower 5,000 away",
        "the thrower's own spawn point 9 chunks away",
    ];
    // Who has a spawn point so many chunks east of the chamber; whether Alex stays there.
    let cases: [(&str, Option<(&str, i32)>, bool); 6] = [
        (
            "somebody stays, thrower 5,000 away, 1,620 ticks",
            None,
            true,
        ),
        ("alone 1,400 ticks, thrower 5,000 away", None, false),
        (
            "the thrower's own spawn point at the chamber",
            Some(("Steve", 0)),
            false,
        ),
        (
            "another player's spawn point at the chamber",
            Some(("Alex", 0)),
            false,
        ),
        (
            "the thrower's own spawn point 7 chunks away",
            Some(("Steve", 7)),
            false,
        ),
        (
            "the thrower's own spawn point 9 chunks away",
            Some(("Steve", 9)),
            false,
        ),
    ];
    let table: serde_json::Value = serde_json::from_str(TABLE).expect("stasis.json");
    let mut wrong = Vec::new();
    for (case, point, stays) in cases {
        let pulled = table[case]["pulled"].as_bool().expect(case);
        let mut room = Room::with_a_floating_pearl();
        room.join(2, "Alex", HOME);
        for name in ["Steve", "Alex"] {
            room.run(&format!("gamemode creative {name}"));
            // Nobody's point is the world's spawn, which keeps its land as well.
            room.run(&format!("spawnpoint {name} -5000 100 -5000"));
        }
        if let Some((name, chunks)) = point {
            let x = POOL.x + 16 * chunks;
            room.run(&format!("spawnpoint {name} {x} {SURFACE} {}", POOL.z));
        }
        room.run("tp Steve 5000 100 5000");
        if !stays {
            room.run("tp Alex -5000 100 5000");
        }
        room.settle();
        for _ in 0..1_400 {
            room.turn();
        }
        // The visitor who shuts it.
        room.run(&format!("tp Alex {} {} {}", HOME.x, HOME.y, HOME.z));
        room.settle();
        room.shut();
        if room.pulled() != pulled {
            wrong.push(case);
        }
    }
    assert_eq!(wrong, DIFFERS, "the rows that differ from BDS");
}

/// A stored pearl flies on after a restart, names its thrower and pulls
/// nobody (Q7b, case (e)).
#[test]
fn a_stored_pearl_pulls_nobody() {
    let mut room = Room::with_a_floating_pearl();
    let [pearl] = room.all::<Pearl>()[..] else {
        panic!("one pearl");
    };
    let thrower = pearl.get(room.server.ecs.world()).unwrap();
    let thrower = thrower.get::<Pearl>().unwrap().thrower;
    pearl.within(room.server.ecs.world_mut(), |world, pearl| {
        let id = persistence::unique_id(world, pearl);
        let chunks = world.resource::<ChunkManager>();
        let chunk = chunks.get_by_coords(POOL.x >> 4, POOL.z >> 4).unwrap();
        // As a save of its chunk and a load of it do.
        let saved = persistence::snapshot_chunks(world, &[chunk], false).remove(0);
        let actors = saved.column.expect("something to save").actors;
        let stored = actors.iter().find(|actor| actor.unique_id == id);
        let stored = stored.expect("the pearl is saved");
        unload_mob(world, pearl);
        // The server starts again.
        world.insert_resource(persistence::loose::projectile::ServerRun::default());
        let pearl = persistence::restore_mob(world, &stored.nbt).expect("a stored pearl");
        assert_eq!(
            world.get::<Pearl>(pearl),
            Some(&Pearl::restored(thrower, false))
        );
    });
    room.bobs(60);
    let before = room.feet(1);
    room.shut();
    assert_eq!(room.feet(1), before);
}
