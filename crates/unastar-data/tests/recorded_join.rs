//! What BDS 1.26.71 tells a joining player (`crates/bds-extractor/captures/1.26.71`)
//! against our tables: items, biomes and the definitions of the packs' blocks.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bytes::Buf;
use unastar_data::{biomes, blocks, items};
use valentine::bedrock::codec::{BedrockCodec, BedrockSized, VarUInt};
use valentine::bedrock::version::v1_26_70::{EnumsItemVersion, McpePacketArgs, McpePacketData};

/// The recorded packet `file` of the join.
fn recorded(file: &str) -> McpePacketData {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../bds-extractor/captures/1.26.71/member/join")
        .join(file);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let length = VarUInt(bytes.len() as u32);
    let mut prefix = [0; 5];
    length.encode(&mut &mut prefix[..]).unwrap();
    let mut framed = (&prefix[..length.encoded_size()]).chain(&*bytes);
    let (_, packet) = McpePacketData::decode_inner(&mut framed, McpePacketArgs).unwrap();
    assert!(!framed.has_remaining());
    packet
}

#[test]
fn the_items_are_those_bds_registers() {
    let McpePacketData::ItemRegistryPacket(packet) = recorded("00031-ItemRegistryPacket.bin")
    else {
        panic!("an item registry")
    };
    assert_eq!(packet.item_data.len(), items::vanilla().len());
    let mut wrong = Vec::new();
    for theirs in &packet.item_data {
        let version = match theirs.item_version {
            EnumsItemVersion::Legacy => 0,
            EnumsItemVersion::DataDriven => 1,
            EnumsItemVersion::None => 2,
            other => panic!("{other:?}"),
        };
        let same = items::get(&theirs.item_name).is_some_and(|ours| {
            ours.network_id == i32::from(theirs.item_id)
                && ours.component_based == theirs.is_component_based
                && ours.version == version
                && *ours.component_nbt == *theirs.item_component_data.0
        });
        if !same {
            wrong.push(theirs.item_name.to_string());
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn the_biomes_are_those_bds_lists() {
    // Their tags are in the packs.
    if !common::samples() {
        return;
    }
    let McpePacketData::BiomeDefinitionListPacket(packet) =
        recorded("00041-BiomeDefinitionListPacket.bin")
    else {
        panic!("a biome list")
    };
    let text = |index: u16| packet.stringlist.strings[usize::from(index)].to_string();
    assert_eq!(packet.mapof_biomenamestodata.len(), biomes::iter().count());
    for row in &packet.mapof_biomenamestodata {
        let name = text(row.key);
        let ours = biomes::get(&name).unwrap_or_else(|| panic!("{name}"));
        let climate = ours.climate.unwrap();
        let theirs = &row.value;
        assert_eq!(climate.temperature, theirs.temperature, "{name}");
        assert_eq!(climate.downfall, theirs.downfall, "{name}");
        assert_eq!(climate.rain, theirs.rain, "{name}");
        let tags = theirs.tags.iter().flat_map(|tags| &tags.tags);
        let tags: BTreeSet<String> = tags.map(|tag| text(*tag)).collect();
        let own: BTreeSet<String> = ours.tags.iter().cloned().collect();
        assert_eq!(own, tags, "{name}");
    }
}

#[test]
fn the_packs_blocks_are_defined_as_by_bds() {
    let McpePacketData::StartGamePacket(packet) = recorded("00016-StartGamePacket.bin") else {
        panic!("the start of the game")
    };
    let theirs: BTreeMap<String, &[u8]> = packet
        .block_properties
        .iter()
        .map(|block| (block.block_name.to_string(), &*block.block_definition.0))
        .collect();
    let ours: BTreeMap<String, &[u8]> = blocks::ALL_BLOCKS
        .iter()
        .filter_map(|block| Some((block.identifier.to_owned(), block.server_definition?)))
        .collect();
    assert!(ours.keys().eq(theirs.keys()), "other blocks are defined");
    let differ: Vec<&String> = ours
        .iter()
        .filter(|(name, definition)| theirs[*name] != **definition)
        .map(|(name, _)| name)
        .collect();
    assert!(differ.is_empty(), "{differ:?}");
}
