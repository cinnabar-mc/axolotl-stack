//! What a mob hits past blocks, replayed against BDS 1.26.51
//! (`testdata/bds-1.26.51-melee-sight.json`): a frozen mob beside the player
//! and blocks put between or around them. Every row is run through the
//! server's tick with the capture's own commands: the mob hits here exactly
//! when BDS's did. One hit in a row's spells counts, because BDS's zombie
//! sometimes did not attack from the cell of a pane or a fence.

use bevy_ecs::prelude::Entity;
use glam::DVec3;
use serde::Deserialize;

use super::facets::{Arena, floor};
use super::raiders::{freeze, tough_player};
use crate::command::CommandSource;
use crate::entity::components::{GameMode, PhysicsBody, Position};
use crate::entity::mob::ai::provoke;
use crate::entity::mob::state::LastAttack;
use crate::entity::player_life::actor_data::PlayerActorData;
use crate::world::rules::{Difficulty, GameRules};

#[derive(Deserialize)]
struct Fixture {
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    mob: String,
    case: String,
    mob_feet: [f64; 3],
    player_feet: [f64; 3],
    /// The commands that put the blocks (and told the client to lie down).
    put: Vec<String>,
    /// Ticks the blocks stayed.
    held: u64,
    /// The ticks of the hits of each spell; none before a trial's first hit.
    hits: Vec<Option<Vec<u32>>>,
}

impl Row {
    fn bds_hits(&self) -> bool {
        self.hits.iter().flatten().any(|spell| !spell.is_empty())
    }
}

fn rows() -> Vec<Row> {
    let fixture: Fixture =
        serde_json::from_str(include_str!("../testdata/bds-1.26.51-melee-sight.json")).unwrap();
    fixture.rows
}

fn run(a: &mut Arena, line: &str) {
    crate::command::execute(a.world(), CommandSource::server(), line);
}

/// The capture's floor (its top at y -60), a frozen mob on it, and a player
/// whose pose follows the blocks around it.
fn stage(identifier: &str) -> (Arena, Entity) {
    let mut a = floor(41, Difficulty::Normal, GameMode::Survival);
    a.world().resource_mut::<GameRules>().do_mob_spawning = false;
    run(&mut a, "fill -8 -61 -8 8 -61 8 grass_block");
    let player = tough_player(&mut a);
    let mut data = PlayerActorData::joined(1);
    data.ticked();
    a.world().entity_mut(player).insert(data);
    let mob = a.adult(identifier, DVec3::new(0.5, -60.0, 0.5));
    freeze(&mut a, mob);
    (a, mob)
}

/// Whether `mob` hits the player within `ticks`, both held where they stand.
fn hits(a: &mut Arena, mob: Entity, feet: DVec3, player_feet: DVec3, ticks: u64) -> bool {
    let player = a.player;
    provoke(a.world(), mob, player);
    a.world().entity_mut(mob).remove::<LastAttack>();
    for _ in 0..ticks {
        a.world().get_mut::<Position>(mob).unwrap().0 = feet;
        a.move_player(player_feet);
        a.ticks(1);
        a.packets();
        if a.world().get::<LastAttack>(mob).is_some() {
            return true;
        }
    }
    false
}

fn replay(mob_name: &str) {
    let (mut a, mob) = stage(&format!("minecraft:{mob_name}"));
    let rows: Vec<Row> = rows()
        .into_iter()
        .filter(|row| row.mob == mob_name)
        .collect();
    assert!(rows.iter().any(Row::bds_hits));
    assert!(rows.iter().any(|row| !row.bds_hits()));
    let mut wrong = Vec::new();
    for row in &rows {
        run(&mut a, "fill -8 -60 -8 8 -57 8 air");
        // The other commands drive the capture's client.
        for line in row.put.iter().filter(|line| line.starts_with("fill ")) {
            run(&mut a, line);
        }
        let hit = hits(
            &mut a,
            mob,
            DVec3::from_array(row.mob_feet),
            DVec3::from_array(row.player_feet),
            row.held,
        );
        if hit != row.bds_hits() {
            wrong.push((row.case.as_str(), hit));
        }
    }
    assert!(wrong.is_empty(), "{mob_name}, (case, ours hit): {wrong:?}");
}

#[test]
fn a_zombie_hits_past_blocks_like_bds() {
    replay("zombie");
}

#[test]
fn a_silverfish_hits_past_blocks_like_bds() {
    replay("silverfish");
}

#[test]
fn a_spider_hits_past_blocks_like_bds() {
    replay("spider");
}

#[test]
fn a_wither_skeleton_hits_past_blocks_like_bds() {
    replay("wither_skeleton");
}

/// The other mobs whose goal tracks a target it cannot see follow the same
/// rule (not measured): an open trapdoor between them and the player stops
/// every hit.
#[test]
fn mobs_that_track_an_unseen_target_do_not_hit_it() {
    for identifier in [
        "minecraft:cave_spider",
        "minecraft:endermite",
        "minecraft:hoglin",
        "minecraft:zoglin",
        "minecraft:piglin_brute",
    ] {
        let (mut a, mob) = stage(identifier);
        // Its box ends just short of the wall at x 1, the player's begins
        // behind it.
        let half = a.world().get::<PhysicsBody>(mob).unwrap().width / 2.0;
        let feet = DVec3::new(0.98 - half, -60.0, 0.5);
        let player = DVec3::new(1.51, -60.0, 0.5);
        assert!(hits(&mut a, mob, feet, player, 200), "{identifier}");
        run(
            &mut a,
            r#"fill 1 -60 0 1 -58 0 trapdoor ["direction"=0,"open_bit"=true,"upside_down_bit"=false]"#,
        );
        assert!(!hits(&mut a, mob, feet, player, 60), "{identifier}");
    }
}
