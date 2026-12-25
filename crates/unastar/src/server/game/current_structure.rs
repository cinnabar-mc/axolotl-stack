//! `CurrentStructureFeature`: the generated structure a player is in.
//!
//! BDS 1.26.51 tells a player in its first tick and then every
//! [`INTERVAL`] ticks, changed or not (the timelines under
//! `crates/bds-extractor/captures/1.26.51/protocol`; in the recordings with
//! two players near each other each also got the packets due to the other).
//! A player in none is told an empty name (Mojang's protocol docs).
//!
//! A player is in a structure while its feet are in a piece of it, as the chunk
//! knows from its generation (`world::known_structures`). \[INFERENCE\] No recording
//! has a player in one: that a piece counts and not the whole box, and the name
//! (the generator's, `minecraft:fortress`), are ours.

use bevy_ecs::prelude::*;
use glam::DVec3;
use jolyne::valentine::{CurrentStructureFeaturePacket, McpePacket};

use crate::ecs::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{Player, PlayerSession, Position};
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};

/// Ticks between two of a player's packets.
const INTERVAL: u64 = 80;

/// When a player is told next.
#[derive(Component, Debug, Clone, Copy)]
#[component(storage = "SparseSet")]
pub struct NextTold(u64);

/// System (`NetworkSendSet`): tell the players whose turn it is.
pub fn tell_players(
    mut commands: Commands,
    ticks: Res<TickCounter>,
    loaded: Res<ChunkManager>,
    chunks: Query<&ChunkData>,
    mut players: Query<(Entity, &PlayerSession, &Position, Option<&mut NextTold>), With<Player>>,
) {
    let next = NextTold(ticks.current + INTERVAL);
    for (player, session, eyes, told) in &mut players {
        match told {
            Some(told) if told.0 > ticks.current => continue,
            Some(mut told) => *told = next,
            None => {
                commands.entity(player).insert(next);
            }
        }
        // The block its feet are in, also when rounding puts them just under it.
        let feet = eyes.0 - DVec3::Y * (PLAYER_EYE_HEIGHT - 1.0e-3);
        let feet = feet.floor().as_ivec3();
        let (x, z) = world_to_chunk_coords(feet.x, feet.z);
        let structure = loaded
            .get_by_coords(x, z)
            .and_then(|chunk| chunks.get(chunk).ok())
            .and_then(|chunk| chunk.inner.structure_at(feet));
        let _ = session.send(McpePacket::from(CurrentStructureFeaturePacket {
            current_structure_feature: structure.map_or("", |known| &known.name).into(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use jolyne::valentine::McpePacketData;

    use super::*;
    use crate::server::game::capture_replay::Replay;
    use crate::server::game::client_packets::tests::PROTOCOL;

    /// The seconds between the packets of a recording with one player.
    fn bds_seconds(run: &str) -> Vec<f64> {
        let path = format!("{PROTOCOL}/{run}/timeline.json");
        let text = std::fs::read_to_string(&path).unwrap();
        let timeline: Vec<(u64, f64, String, String)> = serde_json::from_str(&text).unwrap();
        let at: Vec<f64> = timeline
            .into_iter()
            .filter(|(.., name)| name == "CurrentStructureFeaturePacket")
            .map(|(_, ms, ..)| ms / 1000.0)
            .collect();
        at.windows(2).map(|pair| pair[1] - pair[0]).collect()
    }

    #[test]
    fn players_are_told_in_the_rhythm_of_bds() {
        for run in ["book/book", "book/creative", "book-held/held"] {
            let gaps = bds_seconds(run);
            assert!(gaps.len() >= 8, "{run}: {gaps:?}");
            for gap in gaps {
                let ticks = gap * 20.0;
                assert!((ticks - INTERVAL as f64).abs() <= 1.5, "{run}: {ticks}");
            }
        }

        let mut h = Replay::new();
        let mut told = Vec::new();
        for tick in 0..3 * INTERVAL {
            h.tick();
            for packet in h.drain() {
                if let McpePacketData::CurrentStructureFeaturePacket(packet) = packet {
                    assert!(packet.current_structure_feature.is_empty());
                    told.push(tick);
                }
            }
        }
        assert_eq!(told.len(), 3);
        assert_eq!(told[1] - told[0], INTERVAL);
        assert_eq!(told[2] - told[1], INTERVAL);
    }

    /// A player in a piece of a structure is told its name, and one that left it
    /// none.
    #[test]
    fn a_player_is_told_the_structure_it_is_in() {
        use crate::entity::geometry::feet_position;
        use crate::world::ChunkPos;
        use crate::world::known_structures::{BlockBox, KnownStructure};

        let mut h = Replay::new();
        let player = h.player;
        let feet = feet_position(h.world(), player).unwrap();
        let block = feet.floor().as_ivec3();
        let (x, z) = world_to_chunk_coords(block.x, block.z);
        let world = h.world();
        let chunk = world
            .resource::<ChunkManager>()
            .get_by_coords(x, z)
            .expect("the player's chunk");
        let told = |h: &mut Replay, height: i32| -> String {
            let hall = BlockBox {
                min: block - glam::IVec3::Y * height,
                max: block + glam::IVec3::splat(1) - glam::IVec3::Y * height,
            };
            let pos = ChunkPos::new(x, z);
            let known = KnownStructure::of(pos, "minecraft:fortress", hall, [hall]).unwrap();
            let world = h.world();
            let mut data = world.get_mut::<ChunkData>(chunk).unwrap();
            data.inner.set_known_structures(vec![known].into());
            world.entity_mut(player).remove::<NextTold>();
            h.drain();
            h.tick();
            h.drain()
                .into_iter()
                .find_map(|packet| match packet {
                    McpePacketData::CurrentStructureFeaturePacket(packet) => {
                        Some(packet.current_structure_feature.to_string())
                    }
                    _ => None,
                })
                .expect("told in its first tick")
        };
        assert_eq!(told(&mut h, 0), "minecraft:fortress");
        assert_eq!(told(&mut h, 20), "");
    }
}
