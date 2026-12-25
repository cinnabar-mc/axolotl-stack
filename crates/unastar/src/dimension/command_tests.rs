//! Commands across dimensions, as `docs/research/dimensions-bds-1.26.51.md`
//! (Q16) has them.

use bevy_ecs::prelude::*;
use glam::DVec3;

use super::tests::{HOME, Joined, command, join, server, succeed, tick_until};
use super::*;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{ItemEntityStack, Position, Tags};
use crate::entity::mob::MobKind;
use crate::entity::mob::components::StaysInDimension;
use crate::entity::spawn_item_drop;
use crate::item::test_support::stack;
use crate::server::GameServer;
use crate::server::game::blocks::block_at;
use crate::world::chunk::blocks;

use super::Dimension::{Nether, Overworld};

/// A server with a player in the Overworld and one in the Nether, and nothing
/// that spawns by itself.
fn two_worlds() -> (GameServer, [Joined; 2]) {
    let mut server = server();
    succeed(&mut server, Overworld, "gamerule domobspawning false");
    let players = [
        join(&mut server, 1, Overworld),
        join(&mut server, 2, Nether),
    ];
    (server, players)
}

/// How many mobs of `dimension` have `tag`.
fn tagged(server: &mut GameServer, dimension: Dimension, tag: &str) -> usize {
    let count = within(server.ecs.world_mut(), dimension, |world| {
        let mut mobs = world.query_filtered::<&Tags, With<MobKind>>();
        let has = |tags: &&Tags| tags.0.iter().any(|have| have == tag);
        mobs.iter(world).filter(has).count()
    });
    count.expect("the server runs it")
}

/// Where a player is: its dimension and its feet.
fn place(server: &GameServer, session: u64) -> (Dimension, DVec3) {
    let world = server.ecs.world();
    let actor = world.resource::<OnlinePlayers>().get(session).unwrap();
    let position = actor.get(world).unwrap().get::<Position>().unwrap();
    (actor.dimension(), position.0 - DVec3::Y * PLAYER_EYE_HEIGHT)
}

/// Runs ticks until a player is in `dimension`, and says where.
fn arrive(server: &mut GameServer, session: u64, dimension: Dimension) -> DVec3 {
    tick_until(server, "the change of dimension", |server| {
        server.travel();
        place(server, session).0 == dimension
    });
    place(server, session).1
}

/// Blocks and actors of a command are those of the dimension it runs in. A
/// selector finds actors everywhere, but with a distance only there.
#[test]
fn a_command_acts_in_the_dimension_it_runs_in() {
    let (mut server, _players) = two_worlds();
    let run = |server: &mut GameServer, line| succeed(server, Overworld, line);
    run(
        &mut server,
        "execute in nether run setblock 4 20 8 diamond_ore",
    );
    let ore = [Overworld, Nether].map(|dimension| {
        let block = |world: &mut World| block_at(world, (4, 20, 8));
        within(server.ecs.world_mut(), dimension, block).flatten() == Some(*blocks::DIAMOND_ORE)
    });
    assert_eq!(ore, [false, true]);

    run(&mut server, "summon cow 4 17 8");
    run(&mut server, "execute in nether run summon cow 4 17 8");
    run(&mut server, "tag @e[type=cow] add everywhere");
    run(
        &mut server,
        "execute in nether run tag @e[type=cow,r=100] add near",
    );
    let tags = |server: &mut GameServer, tag| {
        [Overworld, Nether].map(|dimension| tagged(server, dimension, tag))
    };
    assert_eq!(tags(&mut server, "everywhere"), [1, 1]);
    assert_eq!(tags(&mut server, "near"), [0, 1]);
}

/// The nearest is the nearest by its coordinates, in whatever dimension.
#[test]
fn the_nearest_player_may_be_in_another_dimension() {
    let (mut server, players) = two_worlds();
    succeed(&mut server, Overworld, "tp Player1 10.5 16 8.5");
    let line = format!(
        "execute positioned {} {} {} run tag @p add nearest",
        HOME.x, HOME.y, HOME.z
    );
    succeed(&mut server, Overworld, &line);
    let nearest = players.map(|player| {
        let player = player.actor.get(server.ecs.world()).unwrap();
        player.get::<Tags>().is_some_and(|tags| !tags.0.is_empty())
    });
    assert_eq!(nearest, [false, true]);
}

/// `/tp` to an actor goes to its dimension, to coordinates to the one the
/// command runs in.
#[test]
fn a_teleport_goes_to_its_destinations_dimension() {
    let (mut server, _players) = two_worlds();
    succeed(&mut server, Overworld, "tp Player2 6.5 16 3.5");
    assert!(arrive(&mut server, 2, Overworld).distance(DVec3::new(6.5, 16.0, 3.5)) < 1e-9);
    succeed(
        &mut server,
        Overworld,
        "execute in nether run tp Player1 1.5 17 2.5",
    );
    assert!(arrive(&mut server, 1, Nether).distance(DVec3::new(1.5, 17.0, 2.5)) < 1e-9);
    succeed(&mut server, Overworld, "tp Player2 Player1");
    assert!(arrive(&mut server, 2, Nether).distance(DVec3::new(1.5, 17.0, 2.5)) < 1e-9);
}

/// `in` scales the place, but not its height: (80.5, -60, 160.5) is
/// (10.06, 20.06) in the Nether.
#[test]
fn execute_in_scales_relative_coordinates() {
    let (mut server, _players) = two_worlds();
    succeed(
        &mut server,
        Overworld,
        "execute positioned 80.5 -60 160.5 in nether run tp Player1 ~ ~130 ~",
    );
    let there = arrive(&mut server, 1, Nether);
    assert!(there.distance(DVec3::new(10.0625, 70.0, 20.0625)) < 1e-9);
    succeed(
        &mut server,
        Overworld,
        "execute at Player1 in overworld run tp Player1 ~ ~-130 ~",
    );
    let back = arrive(&mut server, 1, Overworld);
    assert!(back.distance(DVec3::new(80.5, -60.0, 160.5)) < 1e-9);
}

/// The dropped items of `dimension`: how many of what, and where.
fn items(server: &mut GameServer, dimension: Dimension) -> Vec<(String, u8, DVec3)> {
    let items = within(server.ecs.world_mut(), dimension, |world| {
        let mut items = world.query::<(&ItemEntityStack, &Position)>();
        items
            .iter(world)
            .map(|(stack, at)| (stack.0.item_id().to_owned(), stack.0.count, at.0))
            .collect()
    });
    items.expect("the server runs it")
}

/// `/tp` takes a mob and an item to the dimension the command runs in and, by
/// the actor it names, back: each is there once and nowhere else, turned as the
/// command says (Q16: "an actor from elsewhere comes to the player").
#[test]
fn a_mob_and_an_item_are_sent_to_another_dimension() {
    let (mut server, _players) = two_worlds();
    succeed(&mut server, Overworld, "summon cow 4 17 8");
    succeed(&mut server, Overworld, "tag @e[type=cow] add sent");
    within(server.ecs.world_mut(), Overworld, |world| {
        let diamonds = stack("minecraft:diamond", 5);
        spawn_item_drop(world, DVec3::new(12.5, 17.0, 12.5), diamonds, None).unwrap();
    });
    let line = "execute in nether run tp @e[type=!player] 4.5 17 8.5 90 0";
    succeed(&mut server, Overworld, line);
    tick_until(&mut server, "the cow's journey", |server| {
        server.travel();
        tagged(server, Nether, "sent") == 1 && !items(server, Nether).is_empty()
    });
    assert_eq!(tagged(&mut server, Overworld, "sent"), 0);
    assert!(items(&mut server, Overworld).is_empty());
    let there = items(&mut server, Nether);
    assert_eq!(there.len(), 1);
    assert_eq!((there[0].0.as_str(), there[0].1), ("minecraft:diamond", 5));

    // By a portal it would face south.
    succeed(&mut server, Overworld, "tp @e[type=cow] Player1");
    tick_until(&mut server, "the way back", |server| {
        server.travel();
        tagged(server, Overworld, "sent") == 1
    });
    assert_eq!(tagged(&mut server, Nether, "sent"), 0);
}

/// A mount goes without its rider, which stays beside where it was.
#[test]
fn a_mount_is_sent_without_its_rider() {
    let (mut server, _players) = two_worlds();
    succeed(&mut server, Overworld, "summon boat 4 17 8");
    succeed(&mut server, Overworld, "summon pig 4 17 9");
    succeed(&mut server, Overworld, "tag @e[type=pig] add pig");
    succeed(&mut server, Overworld, "tag @e[type=boat] add boat");
    let ride = "ride @e[type=pig] start_riding @e[type=boat] teleport_rider";
    succeed(&mut server, Overworld, ride);
    let line = "execute in nether run tp @e[type=boat] 4 17 8";
    succeed(&mut server, Overworld, line);
    tick_until(&mut server, "the boat's journey", |server| {
        server.travel();
        tagged(server, Nether, "boat") == 1
    });
    assert_eq!(tagged(&mut server, Overworld, "boat"), 0);
    assert_eq!(tagged(&mut server, Overworld, "pig"), 1);
    assert_eq!(tagged(&mut server, Nether, "pig"), 0);
}

/// What is bound to its dimension stays, and the command says so.
#[test]
fn a_bound_actor_stays_and_the_command_says_so() {
    let (mut server, _players) = two_worlds();
    succeed(&mut server, Overworld, "summon cow 4 17 8");
    within(server.ecs.world_mut(), Overworld, |world| {
        let mut cows = world.query_filtered::<Entity, With<MobKind>>();
        let cow = cows.single(world).unwrap();
        world.entity_mut(cow).insert(StaysInDimension);
    });
    let line = "execute in nether run tp @e[type=cow] 4 17 8";
    let output = command(&mut server, Overworld, line);
    assert!(!output.is_success(), "{output:?}");
    for _ in 0..5 {
        server.tick();
        server.travel();
    }
    succeed(&mut server, Overworld, "tag @e[type=cow] add found");
    assert_eq!(tagged(&mut server, Overworld, "found"), 1);
}
