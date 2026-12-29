//! LevelDB key encoding for Bedrock world format.
//!
//! Based on Dragonfly's mcdb key format.

use crate::world::ChunkPos;

// Per-chunk key suffixes (appended after chunk index).
pub const KEY_VERSION: u8 = b','; // 0x2c
pub const KEY_SUBCHUNK: u8 = b'/'; // 0x2f (followed by Y index)
pub const KEY_3D_DATA: u8 = b'+'; // 0x2b (biomes)
pub const KEY_BLOCK_ENTITIES: u8 = b'1'; // 0x31
pub const KEY_FINALISATION: u8 = b'6'; // 0x36

/// The ticks the blocks of a chunk wait for (`world::chunk::pending_ticks`).
pub const KEY_QUEUED_TICKS: u8 = b'3'; // 0x33
pub const KEY_RANDOM_TICKS: u8 = b':'; // 0x3a

// What older versions of BDS kept elsewhere (minecraft.wiki, "Bedrock Edition level
// format"). BDS moves it when it saves the chunk again, so a world has it where nobody
// was since.
/// The version of a chunk last saved before 1.16.100.
pub const KEY_OLD_VERSION: u8 = b'v'; // 0x76
/// Heights and biomes from before 1.18: one biome a column.
pub const KEY_2D_DATA: u8 = b'-'; // 0x2d
/// The same from before 1.0, with a colour beside each biome.
pub const KEY_OLD_2D_DATA: u8 = b'.'; // 0x2e
/// The blocks of a whole chunk, from before 1.0.
pub const KEY_OLD_TERRAIN: u8 = b'0'; // 0x30
/// The actors of a chunk one after the other, from before 1.18.30.
pub const KEY_OLD_ACTORS: u8 = b'2'; // 0x32

// Entity keys.
pub const KEY_ENTITY_IDS: &[u8] = b"digp";
pub const KEY_ENTITY_DATA: &[u8] = b"actorprefix";

/// The structures of a chunk as BDS saves them (`super::bds_structures`).
pub const KEY_BDS_STRUCTURES: u8 = b'w'; // 0x77

/// The hash of a chunk's metadata, which every chunk saved by BDS 1.26.51 has and
/// none of ours. When BDS began to write it is not known.
pub const KEY_METADATA_HASH: u8 = b'?'; // 0x3f

/// Ours, which BDS ignores: the structures that reach into a chunk
/// (`world::known_structures`).
pub const KEY_STRUCTURES: &[u8] = b"unastar_structures";

/// Ours, which BDS ignores: an old BDS made the chunk, and only the version said so
/// that we wrote over.
pub const KEY_OF_BDS: &[u8] = b"unastar_of_bds";

/// Ours, which BDS ignores: blocks of the chunk are from an older game and do not say yet
/// how they meet their neighbours (`Chunk::unshaped_mark`). BDS does not work it out for a
/// chunk whose names are of today.
pub const KEY_UNSHAPED: &[u8] = b"unastar_unshaped";

/// Chunk version we write, and always wrote; BDS 1.26.51 writes 42.
pub const CHUNK_VERSION: u8 = 41;

/// Encode chunk index prefix bytes (x, z, dim).
///
/// Overworld (dim=0) uses 8-byte keys, other dimensions use 12-byte keys.
pub fn chunk_prefix(pos: ChunkPos, dim: i32) -> Vec<u8> {
    let mut buf = Vec::with_capacity(12);
    buf.extend_from_slice(&(pos.x as u32).to_le_bytes());
    buf.extend_from_slice(&(pos.z as u32).to_le_bytes());
    if dim != 0 {
        buf.extend_from_slice(&(dim as u32).to_le_bytes());
    }
    buf
}

/// Build a chunk key with suffix bytes.
pub fn chunk_key(pos: ChunkPos, dim: i32, suffix: &[u8]) -> Vec<u8> {
    let mut key = chunk_prefix(pos, dim);
    key.extend_from_slice(suffix);
    key
}

/// Build the key of BDS's record of a chunk's structures.
pub fn bds_structures_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    chunk_key(pos, dim, &[KEY_BDS_STRUCTURES])
}

/// Build the version key for a chunk.
pub fn version_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    chunk_key(pos, dim, &[KEY_VERSION])
}

/// The chunk of `dim` whose version `key` holds, an old BDS's version included.
pub fn chunk_of_version_key(key: &[u8], dim: i32) -> Option<ChunkPos> {
    let (&suffix, index) = key.split_last()?;
    if suffix != KEY_VERSION && suffix != KEY_OLD_VERSION {
        return None;
    }
    let number = |at: usize| Some(i32::from_le_bytes(index.get(at..at + 4)?.try_into().ok()?));
    let pos = ChunkPos::new(number(0)?, number(4)?);
    (index == chunk_prefix(pos, dim)).then_some(pos)
}

/// Build the subchunk key for a specific Y index.
pub fn subchunk_key(pos: ChunkPos, dim: i32, y_index: i8) -> Vec<u8> {
    chunk_key(pos, dim, &[KEY_SUBCHUNK, y_index as u8])
}

/// Build the 3D biome data key.
pub fn biome_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    chunk_key(pos, dim, &[KEY_3D_DATA])
}

/// Build the block entities key.
pub fn block_entities_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    chunk_key(pos, dim, &[KEY_BLOCK_ENTITIES])
}

/// Build the keys of the two records of waiting ticks.
pub fn pending_ticks_keys(pos: ChunkPos, dim: i32) -> [Vec<u8>; 2] {
    [KEY_QUEUED_TICKS, KEY_RANDOM_TICKS].map(|key| chunk_key(pos, dim, &[key]))
}

/// Build the key of our record of the waiting ticks those two have no room for
/// ([`crate::world::chunk::pending_ticks::Rest`]). BDS reads no such key.
pub fn more_ticks_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    let mut key = b"unastar:ticks:".to_vec();
    key.extend(chunk_key(pos, dim, &[]));
    key
}

/// Build the finalisation key.
pub fn finalisation_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    chunk_key(pos, dim, &[KEY_FINALISATION])
}

/// Build the key of the structures that reach into a chunk.
pub fn structures_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    let mut key = KEY_STRUCTURES.to_vec();
    key.extend_from_slice(&chunk_prefix(pos, dim));
    key
}

/// Build the key of our note that an old BDS made the chunk.
pub fn of_bds_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    let mut key = KEY_OF_BDS.to_vec();
    key.extend_from_slice(&chunk_prefix(pos, dim));
    key
}

/// Build the key of our note about blocks from an older game.
pub fn unshaped_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    let mut key = KEY_UNSHAPED.to_vec();
    key.extend_from_slice(&chunk_prefix(pos, dim));
    key
}

/// Build the entity IDs key for a chunk (digp prefix).
pub fn entity_ids_key(pos: ChunkPos, dim: i32) -> Vec<u8> {
    let mut key = KEY_ENTITY_IDS.to_vec();
    key.extend_from_slice(&chunk_prefix(pos, dim));
    key
}

/// The eight bytes BDS stores the actor `unique_id` under, behind
/// [`KEY_ENTITY_DATA`] and in the actor list of its chunk: the upper half of the
/// ID with its sign turned, then the lower half, both with the high byte first.
/// BDS counts the starts of a world down in the upper half and its new actors up
/// in the lower one, so these bytes sort by age.
pub fn actor_key(unique_id: i64) -> [u8; 8] {
    let bits = unique_id.cast_unsigned();
    let starts = ((bits >> 32) as u32).wrapping_neg();
    ((u64::from(starts) << 32) | (bits & 0xffff_ffff)).to_be_bytes()
}

/// The unique ID whose [`actor_key`] is `key`.
pub fn actor_of_key(key: [u8; 8]) -> i64 {
    let bits = u64::from_be_bytes(key);
    let upper = ((bits >> 32) as u32).wrapping_neg();
    ((u64::from(upper) << 32) | (bits & 0xffff_ffff)).cast_signed()
}

/// The bytes this server stored the actor `unique_id` under before it did as BDS.
pub fn former_actor_key(unique_id: i64) -> [u8; 8] {
    unique_id.to_le_bytes()
}

/// The unique ID whose [`former_actor_key`] is `key`.
pub fn actor_of_former_key(key: [u8; 8]) -> i64 {
    i64::from_le_bytes(key)
}

/// Build the entity data key for the eight bytes `actor` ([`actor_key`]).
pub fn entity_data_key(actor: [u8; 8]) -> Vec<u8> {
    let mut key = KEY_ENTITY_DATA.to_vec();
    key.extend_from_slice(&actor);
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_key_names_its_chunk_in_its_dimension_only() {
        let pos = ChunkPos::new(-3, 70_000);
        for dim in [0, 1, 2] {
            for other in [0, 1, 2] {
                let found = chunk_of_version_key(&version_key(pos, dim), other);
                assert_eq!(found, (dim == other).then_some(pos));
            }
            assert_eq!(chunk_of_version_key(&biome_key(pos, dim), dim), None);
        }
        for key in [&b""[..], b",", b"scoreboard,", b"AutonomousEntities"] {
            assert_eq!(chunk_of_version_key(key, 0), None);
        }
    }

    #[test]
    fn test_chunk_key_overworld() {
        let pos = ChunkPos::new(1, 2);
        let key = version_key(pos, 0);
        // 4 bytes x + 4 bytes z + 1 byte suffix = 9 bytes
        assert_eq!(key.len(), 9);
        assert_eq!(key[8], KEY_VERSION);
    }

    #[test]
    fn test_chunk_key_nether() {
        let pos = ChunkPos::new(1, 2);
        let key = version_key(pos, 1);
        // 4 bytes x + 4 bytes z + 4 bytes dim + 1 byte suffix = 13 bytes
        assert_eq!(key.len(), 13);
        assert_eq!(key[12], KEY_VERSION);
    }

    #[test]
    fn test_subchunk_key() {
        let pos = ChunkPos::new(0, 0);
        let key = subchunk_key(pos, 0, -4);
        assert_eq!(key[8], KEY_SUBCHUNK);
        assert_eq!(key[9] as i8, -4);
    }

    #[test]
    fn test_negative_coords() {
        let pos = ChunkPos::new(-10, -20);
        let key = version_key(pos, 0);
        // Should still be 9 bytes for overworld
        assert_eq!(key.len(), 9);
        // Verify x is encoded as little-endian u32 (negative becomes large positive)
        let x_bytes: [u8; 4] = key[0..4].try_into().unwrap();
        assert_eq!(u32::from_le_bytes(x_bytes), (-10i32) as u32);
    }

    #[test]
    fn test_biome_key_format() {
        let pos = ChunkPos::new(5, 10);
        let key = biome_key(pos, 0);
        assert_eq!(key.len(), 9);
        assert_eq!(key[8], KEY_3D_DATA);
    }

    #[test]
    fn test_finalisation_key() {
        let pos = ChunkPos::new(0, 0);
        let key = finalisation_key(pos, 0);
        assert_eq!(key[8], KEY_FINALISATION);
    }

    #[test]
    fn test_block_entities_key() {
        let pos = ChunkPos::new(0, 0);
        let key = block_entities_key(pos, 0);
        assert_eq!(key[8], KEY_BLOCK_ENTITIES);
    }

    #[test]
    fn test_entity_ids_key() {
        let pos = ChunkPos::new(1, 2);
        let key = entity_ids_key(pos, 0);
        // "digp" (4) + chunk index (8) = 12 bytes for overworld
        assert_eq!(key.len(), 12);
        assert_eq!(&key[0..4], KEY_ENTITY_IDS);
    }

    #[test]
    fn test_entity_data_key() {
        let key = entity_data_key(actor_key(12345));
        // "actorprefix" (11) + the actor's bytes (8) = 19 bytes
        assert_eq!(key.len(), 19);
        assert_eq!(&key[0..11], KEY_ENTITY_DATA);
    }

    /// Keys BDS 1.26.51 stored actors under: one of its own, and one of an actor
    /// this server had made (`docs/research/differences-found.md`).
    #[test]
    fn actors_are_stored_under_the_keys_of_bds() {
        for (unique_id, key) in [
            (-8_589_934_536, 0x0000_0002_0000_0038_u64),
            (1_721_553_966_012_522_895, 0xe81b_cfcb_fdd7_618f),
        ] {
            assert_eq!(actor_key(unique_id), key.to_be_bytes());
        }
        for unique_id in [
            0,
            1,
            -1,
            i64::MIN,
            i64::MAX,
            1 << 32,
            -(1 << 32),
            0xffff_ffff,
        ] {
            assert_eq!(actor_of_key(actor_key(unique_id)), unique_id);
        }
    }

    #[test]
    fn test_end_dimension() {
        let pos = ChunkPos::new(0, 0);
        let key = version_key(pos, 2);
        // End (dim=2) should use 12-byte index + 1 suffix = 13 bytes
        assert_eq!(key.len(), 13);
        let dim_bytes: [u8; 4] = key[8..12].try_into().unwrap();
        assert_eq!(u32::from_le_bytes(dim_bytes), 2);
    }
}
