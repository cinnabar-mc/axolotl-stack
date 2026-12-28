//! Session-only snapshots. Bedrock persistence cannot represent native actor recipes.

use std::io;
use std::ops::Range;

use bleveldb::{DB, Options, ReadOptions, WriteOptions};
use serde::{Deserialize, Serialize};
use unastar_noise::features::BlockPos;
use unastar_noise::features::entities::{BlockEntityData, HiveOccupants};
use unastar_noise::structures::native_actor::TemplateActor;

use super::{Chunk, ChunkPos, NativeChunk, ProtoChunk};
use crate::world::block_entity::BlockEntity;
use crate::world::chunk::BlockStateSpace;
use crate::world::generator::QuartBiomes;
use crate::world::inhabitants::Inhabitant;

/// Drop the database before removing its directory.
struct Files {
    db: DB,
    _dir: tempfile::TempDir,
}

#[derive(Default)]
pub(super) struct Spill {
    files: Option<Files>,
    // Only references from the compiled registries live here. Positions, seeds
    // and other per-instance state go into the record.
    names: Vec<&'static str>,
    templates: Vec<TemplateActor>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    space: BlockStateSpace,
    bounds: Range<i32>,
    layers: Vec<u8>,
    heights: Vec<i16>,
    biomes: Vec<u16>,
    actors: Vec<Actor>,
    inhabitants: Vec<Resident>,
    complete: bool,
}

#[derive(Serialize, Deserialize)]
struct Resident {
    name: usize,
    event: Option<usize>,
    feet: [f64; 3],
    yaw: f32,
}

#[derive(Serialize, Deserialize)]
enum Actor {
    Bedrock(Vec<u8>),
    Java {
        position: [i32; 3],
        block: usize,
        pending: bool,
        loot: Option<(usize, i64)>,
        spawner: Option<usize>,
        template: Option<usize>,
        bees: Option<(u8, [u16; 3])>,
        gateway: Option<([i32; 3], bool)>,
    },
}

/// Reuse a compiled reference without giving a disk record a static lifetime.
fn intern<T: PartialEq>(items: &mut Vec<T>, value: T) -> usize {
    items
        .iter()
        .position(|item| *item == value)
        .unwrap_or_else(|| {
            items.push(value);
            items.len() - 1
        })
}

/// A disk index must refer to a registry entry interned by this session.
fn resolve<T: Copy>(registry: &[T], index: usize) -> io::Result<T> {
    registry
        .get(index)
        .copied()
        .ok_or_else(|| io::Error::other("unknown native registry entry"))
}

/// Signed coordinates are unique within this dimension.
fn key(pos: ChunkPos) -> [u8; 8] {
    (u64::from(pos.x as u32) << 32 | u64::from(pos.z as u32)).to_le_bytes()
}

impl Spill {
    /// Store all dynamic actor fields separately from their compiled templates.
    fn actor(&mut self, actor: &BlockEntity) -> Actor {
        if let Some(bytes) = actor.bedrock_bytes() {
            return Actor::Bedrock(bytes.to_vec());
        }
        let (block, data) = actor.java_recipe();
        Actor::Java {
            position: actor.position(),
            block: intern(&mut self.names, block),
            pending: actor.is_java_pending(),
            loot: data
                .loot
                .map(|(name, seed)| (intern(&mut self.names, name), seed)),
            spawner: data
                .spawner_entity
                .map(|name| intern(&mut self.names, name)),
            template: data.template_nbt.map(|t| intern(&mut self.templates, t)),
            bees: data.bees.map(|h| (h.count, h.ticks)),
            gateway: data.gateway_exit.map(|(p, exact)| ([p.x, p.y, p.z], exact)),
        }
    }

    /// Restore the original recipe before any FULL promotion or edition conversion.
    fn restore_actor(&self, actor: Actor) -> io::Result<BlockEntity> {
        match actor {
            Actor::Bedrock(bytes) => {
                BlockEntity::from_network_nbt(valentine::bedrock::codec::Nbt(bytes.into()))
            }
            Actor::Java {
                position,
                block,
                pending,
                loot,
                spawner,
                template,
                bees,
                gateway,
            } => {
                let block = resolve(&self.names, block)?;
                if pending {
                    return Ok(BlockEntity::pending_java(position, block));
                }
                let data = BlockEntityData {
                    loot: loot
                        .map(|(id, seed)| resolve(&self.names, id).map(|name| (name, seed)))
                        .transpose()?,
                    spawner_entity: spawner.map(|id| resolve(&self.names, id)).transpose()?,
                    template_nbt: template
                        .map(|id| resolve(&self.templates, id))
                        .transpose()?,
                    bees: bees.map(|(count, ticks)| HiveOccupants { count, ticks }),
                    gateway_exit: gateway.map(|([x, y, z], exact)| (BlockPos::new(x, y, z), exact)),
                };
                Ok(BlockEntity::generated_java(position, block, data))
            }
        }
    }

    /// Replace an older snapshot only after this write succeeds.
    pub(super) fn save(&mut self, chunk: &NativeChunk) -> io::Result<()> {
        let proto = &chunk.proto;
        let source = &proto.chunk;
        let record = Record {
            space: source.state_space(),
            bounds: source.block_bounds(),
            layers: source.native_layers(),
            heights: chunk.worldgen_heights.as_flattened().to_vec(),
            biomes: proto.biomes.as_slice().to_vec(),
            actors: source
                .block_entities()
                .iter()
                .map(|a| self.actor(a))
                .collect(),
            inhabitants: source
                .inhabitants()
                .iter()
                .map(|p| Resident {
                    name: intern(&mut self.names, p.identifier),
                    event: p.event.map(|name| intern(&mut self.names, name)),
                    feet: p.feet.to_array(),
                    yaw: p.yaw,
                })
                .collect(),
            complete: chunk.features_complete,
        };
        let bytes = bincode::serialize(&record).map_err(io::Error::other)?;
        if self.files.is_none() {
            let dir = tempfile::tempdir()?;
            let options = Options::new();
            options.create_if_missing(true);
            options.paranoid_checks(true);
            let db = DB::open(dir.path(), &options).map_err(io::Error::other)?;
            self.files = Some(Files { db, _dir: dir });
        }
        self.files
            .as_ref()
            .unwrap()
            .db
            .put(&key(proto.pos), &bytes, &WriteOptions::new())
            .map_err(io::Error::other)
    }

    /// A read failure must never be mistaken for an unexplored position.
    pub(super) fn load(&self, pos: ChunkPos) -> io::Result<Option<NativeChunk>> {
        let Some(files) = &self.files else {
            return Ok(None);
        };
        let options = ReadOptions::new();
        options.verify_checksums(true);
        let Some(bytes) = files
            .db
            .get(&key(pos), &options)
            .map_err(io::Error::other)?
        else {
            return Ok(None);
        };
        let record: Record = bincode::deserialize(&bytes).map_err(io::Error::other)?;
        let mut chunk = Chunk::new_with_bounds(pos.x, pos.z, record.space, record.bounds.clone());
        chunk.restore_native_layers(&record.layers)?;
        for actor in record.actors {
            let actor = self.restore_actor(actor)?;
            let inserted = if record.space.is_java() {
                chunk.set_native_block_entity(actor)
            } else {
                chunk.set_block_entity(actor)
            };
            if !inserted {
                return Err(io::Error::other("native block entity outside its chunk"));
            }
        }
        for p in record.inhabitants {
            chunk.add_inhabitants(&[Inhabitant {
                identifier: resolve(&self.names, p.name)?,
                event: p.event.map(|id| resolve(&self.names, id)).transpose()?,
                feet: p.feet.into(),
                yaw: p.yaw,
            }]);
        }
        let biomes = QuartBiomes::from_source(record.biomes, record.bounds)?;
        let mut worldgen_heights = Box::new([[0; 256]; 2]);
        if record.heights.len() != worldgen_heights.as_flattened().len() {
            return Err(io::Error::other("wrong native height count"));
        }
        worldgen_heights
            .as_flattened_mut()
            .copy_from_slice(&record.heights);
        Ok(Some(NativeChunk {
            proto: ProtoChunk { pos, chunk, biomes },
            worldgen_heights,
            features_complete: record.complete,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_keeps_actor_recipes_inhabitants_and_layers() {
        let pos = ChunkPos::new(-3, 5);
        let mut proto = ProtoChunk::empty(pos, 5);
        let chest = crate::world::chunk::blocks::get_block_id("minecraft:chest");
        proto
            .chunk
            .set_block_layers(2, -5, 4, chest, Some(*crate::world::chunk::blocks::WATER));
        proto.biomes.set(0, 0, 0, 7);
        let actors = [
            BlockEntity::generated_java(
                [-46, -5, 84],
                "minecraft:chest",
                BlockEntityData::loot("minecraft:chests/simple_dungeon", -37),
            ),
            BlockEntity::pending_java([-46, 1, 84], "minecraft:chest"),
            BlockEntity::generated([-46, 2, 84], "Chest", &[], None, None),
        ];
        for actor in &actors {
            assert!(proto.chunk.set_block_entity(actor.clone()));
        }
        proto.chunk.add_inhabitants(&[Inhabitant {
            identifier: "minecraft:villager_v2",
            event: Some("minecraft:spawn_from_village"),
            feet: [-45.5, 63.0, 83.0].into(),
            yaw: 27.0,
        }]);
        let original = NativeChunk {
            proto,
            worldgen_heights: Box::new([[18; 256], [-5; 256]]),
            features_complete: true,
        };
        let mut spill = Spill::default();
        spill.save(&original).unwrap();
        let restored = spill.load(pos).unwrap().unwrap();
        assert_eq!(
            restored.proto.chunk.native_layers(),
            original.proto.chunk.native_layers()
        );
        assert_eq!(restored.proto.chunk.block_entities(), actors);
        assert_eq!(
            restored.proto.chunk.inhabitants(),
            original.proto.chunk.inhabitants()
        );
        assert_eq!(restored.proto.biomes, original.proto.biomes);
        assert_eq!(restored.worldgen_heights, original.worldgen_heights);
        assert!(restored.features_complete);
        let path = spill.files.as_ref().unwrap()._dir.path().to_owned();
        drop(spill);
        assert!(!path.exists());
    }
}
