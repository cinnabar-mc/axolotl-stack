//! `CurrentStructureFeature`: the generated structure a player is in.
//!
//! BDS 1.26.51 tells a player in its first tick and then every
//! [`INTERVAL`] ticks, changed or not (the timelines under
//! `crates/bds-extractor/captures/1.26.51/protocol`), and whoever sees the player is
//! sent the same packet: eight players beside each other got 160 packets each where each
//! was due 20, and one 90 blocks away its own alone (`village_players`, `raid_heroes`).
//! A player in none is told an empty name (Mojang's protocol docs).
//!
//! A player in a fortress was told `minecraft:fortress`
//! (`testdata/bds-structure-names.json`). BDS goes by its seed there and not by the record
//! it saves with the chunk: a record put onto a chunk brought no name, one taken away
//! took none. Ours goes by what the chunk knows from its generation
//! (`world::known_structures`), which in a world of BDS is that record.
//!
//! A player over a trial chamber is in none. An outpost counts for as high as one gets, and
//! 30 blocks beside its middle, but not under it (`open-rows`, `open-rows-last`): BDS saves
//! the box around one from y 63 to 319.
//!
//! Provisional: a player is in another structure while its feet are in a piece of it, and
//! in an outpost within the box around it. Nobody was recorded in the box around another
//! structure and beside its pieces.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::CurrentStructureFeaturePacket;

use crate::ecs::TickCounter;
use crate::entity::PLAYER_EYE_HEIGHT;
use crate::entity::components::{ActorViewers, Player, PlayerSession, Position};
use crate::network::outbound::SharedPacket;
use crate::world::chunk::Chunk;
use crate::world::ecs::{ChunkData, ChunkManager, world_to_chunk_coords};
use crate::world::known_structures::{BlockBox, KnownStructure, OUTPOST};

/// Ticks between two of a player's packets.
const INTERVAL: u64 = 80;

/// When a player is told next.
#[derive(Component, Debug, Clone, Copy)]
#[component(storage = "SparseSet")]
pub struct NextTold(u64);

/// A player, where it is and who sees it.
type Told = (
    Entity,
    &'static PlayerSession,
    &'static Position,
    Option<&'static ActorViewers>,
    Option<&'static mut NextTold>,
);

/// System (`NetworkSendSet`): tell the players whose turn it is.
pub fn tell_players(
    mut commands: Commands,
    ticks: Res<TickCounter>,
    loaded: Res<ChunkManager>,
    chunks: Query<&ChunkData>,
    mut players: Query<Told, With<Player>>,
    sessions: Query<&PlayerSession, With<Player>>,
) {
    let next = NextTold(ticks.current + INTERVAL);
    for (player, session, eyes, viewers, told) in &mut players {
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
            .and_then(|chunk| structure_at(&chunk.inner, feet));
        let packet = SharedPacket::new(CurrentStructureFeaturePacket {
            current_structure_feature: structure.map_or("", |known| &known.name).into(),
        });
        let _ = session.share(&packet);
        for viewer in viewers.into_iter().flat_map(|seen_by| &seen_by.viewers) {
            if let Ok(session) = sessions.get(*viewer) {
                let _ = session.share(&packet);
            }
        }
    }
}

/// The structure of `chunk` a player with its feet at `feet` is in.
fn structure_at(chunk: &Chunk, feet: IVec3) -> Option<&KnownStructure> {
    let over = |bounds: &BlockBox| {
        let level = feet.min(IVec3::new(i32::MAX, bounds.max.y, i32::MAX));
        bounds.contains(level)
    };
    chunk.structure_at(feet).or_else(|| {
        let mut known = chunk.known_structures()?.iter();
        known.find(|structure| &*structure.name == OUTPOST && over(&structure.bounds))
    })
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
        let recorded: serde_json::Value =
            serde_json::from_str(include_str!("testdata/bds-structure-names.json")).unwrap();
        let in_a_piece = &recorded["cases"][0];
        assert_eq!(in_a_piece["feet in"], "a piece");
        assert_eq!(in_a_piece["name"], told(&mut h, 0));
        assert_eq!(told(&mut h, 20), "");
    }

    /// The places by the outpost of seed 12345 where BDS named it, and the one under it where
    /// it did not (`open-rows`, `open-rows-last`), in the box BDS saved: its part in the
    /// chunk 33, 6 (`storage/testdata/bds-1.26.51-chunk-structures.json`), drawn out east to
    /// the farthest place that was named.
    #[test]
    fn an_outpost_counts_upwards_like_bds() {
        let place = |x, y, z| IVec3::new(x, y, z);
        let around = BlockBox {
            min: place(528, 63, 97),
            max: place(566, 319, 111),
        };
        let piece = BlockBox {
            min: place(528, 151, 101),
            max: place(532, 156, 107),
        };
        let named = |name: &str, feet: IVec3| {
            let (x, z) = world_to_chunk_coords(feet.x, feet.z);
            let mut chunk = Chunk::new(x, z);
            let pos = crate::world::ChunkPos { x, z };
            let known = KnownStructure::of(pos, name, around, [piece]);
            chunk.set_known_structures(known.into_iter().collect());
            structure_at(&chunk, feet).is_some()
        };
        for (feet, outpost, by_pieces) in [
            (place(536, 70, 100), true, false),
            (place(530, 152, 104), true, true),
            (place(536, 200, 100), true, false),
            (place(536, 300, 100), true, false),
            (place(566, 100, 100), true, false),
            (place(536, -50, 100), false, false),
        ] {
            assert_eq!(named(OUTPOST, feet), outpost, "{feet}");
            // Every other structure counts in its pieces alone.
            assert_eq!(named("minecraft:trial_chambers", feet), by_pieces, "{feet}");
        }
    }
}
