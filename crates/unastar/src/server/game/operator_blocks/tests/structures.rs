//! Structure blocks: their button, redstone, their bounds, and what a structure
//! with a command block in it does.

use jolyne::valentine::types::{
    EnumsAnimationMode, EnumsMirror, EnumsRotation, EnumsStructureBlockType,
    EnumsStructureRedstoneSaveMode, EnumsStructureTemplateRequestOperation as Operation,
    StructureEditorData, StructureSettings,
};
use jolyne::valentine::{StructureBlockUpdatePacket, StructureTemplateDataRequestPacket};

use super::*;
use crate::command::exec::Structures;
use crate::server::game::client_packets::permissions::{Access, set_access};
use crate::server::game::operator_blocks::runner::CIRCUIT_TICKS;
use crate::server::game::operator_blocks::{Refusal, structure_block_update};

/// An edit of the structure block at [`HERE`] for a box of two blocks along
/// `+z` beside it, with its button pressed.
fn press(mode: EnumsStructureBlockType, name: &str) -> StructureBlockUpdatePacket {
    StructureBlockUpdatePacket {
        block_position: block_pos(HERE),
        structure_data: StructureEditorData {
            structure_name: jolyne::valentine::types::BedrockSafetyRedactableString {
                unredacted: name.into(),
                redacted: None,
            },
            structure_block_type: mode,
            structure_settings: StructureSettings {
                structure_size: block_pos(IVec3::new(1, 1, 2)),
                structure_offset: block_pos(IVec3::new(1, 0, 0)),
                integrity_value: 100.0,
                ..Default::default()
            },
            ..Default::default()
        },
        trigger: true,
        is_waterlogged: false,
    }
}

/// A bench with a structure block at [`HERE`].
fn structure_bench() -> Bench {
    let mut bench = Bench::new();
    let IVec3 { x, y, z } = HERE;
    bench.done(&format!("setblock {x} {y} {z} structure_block"));
    bench
}

fn answer(bench: &mut Bench, packet: &StructureBlockUpdatePacket) -> Result<(), Refusal> {
    let player = bench.0.player;
    bench.world().entity_mut(player).remove::<RelayBudget>();
    structure_block_update(bench.world(), player, packet)
}

fn structures(bench: &mut Bench) -> Vec<(String, bool)> {
    let saved = bench.world().get_resource::<Structures>();
    saved.map_or_else(Vec::new, |saved| {
        let all = saved.templates.iter();
        all.map(|(name, template)| (name.clone(), template.disk))
            .collect()
    })
}

/// The button saves the box with the world; a load turns it.
#[test]
fn the_button_saves_and_loads() {
    let mut bench = structure_bench();
    let beside = HERE + IVec3::X;
    bench.0.set(beside, "minecraft:gold_block");
    bench.0.set(beside + IVec3::Z, "minecraft:stone");
    bench.send(press(EnumsStructureBlockType::Save, "house"));
    assert_eq!(
        structures(&mut bench),
        [("mystructure:house".to_owned(), true)]
    );
    assert_eq!(
        bench.state(HERE, "structure_block_type"),
        Some(StateValue::Str("save"))
    );
    assert_eq!(bench.text(HERE, "structureName"), "house");

    bench.0.set(beside, "minecraft:air");
    bench.0.set(beside + IVec3::Z, "minecraft:air");
    let mut load = press(EnumsStructureBlockType::Load, "house");
    load.structure_data.structure_settings.rotation = EnumsRotation::Rotate90;
    load.structure_data.structure_settings.mirror = EnumsMirror::None;
    bench.send(load);
    // The box now lies along `x`, its far end first.
    assert_eq!(bench.block(beside), "minecraft:stone");
    assert_eq!(bench.block(beside + IVec3::X), "minecraft:gold_block");
}

/// The editor's animation and its waterlogging hold for what the button loads.
#[test]
fn the_button_loads_animated_and_waterlogged() {
    let mut bench = structure_bench();
    let beside = HERE + IVec3::X;
    bench.0.set(beside, "minecraft:oak_fence");
    bench.0.set(beside + IVec3::Z, "minecraft:stone");
    bench.send(press(EnumsStructureBlockType::Save, "pier"));
    bench.0.set(beside, "minecraft:water");
    bench.0.set(beside + IVec3::Z, "minecraft:air");
    let mut load = press(EnumsStructureBlockType::Load, "pier");
    load.is_waterlogged = true;
    let settings = &mut load.structure_data.structure_settings;
    settings.animation_mode = EnumsAnimationMode::Blocks;
    settings.animation_seconds = 2.0;
    bench.send(load);
    // Half of its 40 ticks for each block; the water does not spread that far.
    assert_ne!(bench.block(beside), "minecraft:oak_fence");
    bench.tick(60);
    assert_eq!(bench.block(beside), "minecraft:oak_fence");
    assert_eq!(bench.block(beside + IVec3::Z), "minecraft:stone");
    let layer = crate::server::game::blocks::layer_at(bench.world(), beside);
    assert_eq!(layer, Some(*crate::world::chunk::blocks::WATER));
}

/// The Detect button of the editor sends the server nothing: the client looks for the
/// corner blocks itself. So it has to be told the mode and the name of each.
#[test]
fn a_corner_block_tells_its_viewers_its_name() {
    let mut bench = structure_bench();
    bench.0.drain();
    bench.send(press(EnumsStructureBlockType::Corner, "house"));
    let told = bench
        .0
        .drain()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::BlockActorDataPacket(packet) => {
                let data = packet.actor_data_tags.0;
                let reader = crate::world::block_entity::NetworkReader;
                match NBTTag::read(&mut data.as_ref(), reader).unwrap() {
                    NBTTag::Compound(actor) => actor.0.get("structureName").cloned(),
                    _ => None,
                }
            }
            _ => None,
        });
    let name = NBTTag::String("house".to_owned().into());
    assert_eq!(told.last(), Some(name));
    let mode = bench.state(HERE, "structure_block_type");
    assert_eq!(mode, Some(StateValue::Str("corner")));
    assert!(structures(&mut bench).is_empty(), "it saves nothing");
}

/// Power saves once each time it comes, in the mode redstone has.
#[test]
fn redstone_presses_the_button() {
    let mut bench = structure_bench();
    let mut save = press(EnumsStructureBlockType::Save, "wired");
    save.trigger = false;
    save.structure_data.redstone_save_mode = EnumsStructureRedstoneSaveMode::SavesToMemory;
    bench.send(save);
    bench.tick(6);
    assert!(structures(&mut bench).is_empty());
    bench.0.set(HERE + IVec3::Y, "minecraft:redstone_block");
    bench.tick(6);
    assert_eq!(
        structures(&mut bench),
        [("mystructure:wired".to_owned(), false)]
    );
    bench.done("structure delete wired");
    bench.tick(6);
    assert!(structures(&mut bench).is_empty(), "the power has not left");
}

/// Each field is held to its bounds, and nothing is saved or loaded for a
/// packet that breaks one, nor for somebody who may not.
#[test]
fn bad_edits_are_refused() {
    type Spoil = fn(&mut StructureBlockUpdatePacket);
    let spoils: [(Spoil, Refusal); 14] = [
        (
            |p| p.structure_data.structure_settings.structure_size.x = 65,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.structure_size.y = 385,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.structure_size.z = -1,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.structure_size.y = i32::MIN,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.structure_offset.x = i32::MAX,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.structure_offset.z = -385,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.integrity_value = f32::NAN,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.integrity_value = 100.5,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.animation_seconds = f32::INFINITY,
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_settings.rotation = EnumsRotation::Unknown(9),
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_block_type = EnumsStructureBlockType::Unknown(-1),
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.structure_name.unredacted = "n".repeat(257).into(),
            Refusal::BadValue,
        ),
        (
            |p| p.structure_data.data_field = "n".repeat(40_000).into(),
            Refusal::BadValue,
        ),
        (|p| p.block_position.y += 1, Refusal::WrongBlock),
    ];
    let mut bench = structure_bench();
    for (index, (spoil, refusal)) in spoils.into_iter().enumerate() {
        let mut packet = press(EnumsStructureBlockType::Save, "bad");
        spoil(&mut packet);
        assert_eq!(answer(&mut bench, &packet), Err(refusal), "case {index}");
    }
    let player = bench.0.player;
    let packet = press(EnumsStructureBlockType::Save, "bad");
    set_access(bench.world(), player, Access::from(false));
    assert_eq!(answer(&mut bench, &packet), Err(Refusal::NotAllowed));
    set_access(bench.world(), player, Access::from(true));
    bench.mode(GameMode::Survival);
    assert_eq!(answer(&mut bench, &packet), Err(Refusal::NotAllowed));
    assert!(structures(&mut bench).is_empty());
    assert_eq!(
        bench.state(HERE, "structure_block_type"),
        Some(StateValue::Str("save")),
        "as BDS makes a new one"
    );
    bench.mode(GameMode::Creative);
    assert_eq!(answer(&mut bench, &packet), Ok(()));
}

/// A saved structure block with values no editor sends does what the nearest
/// allowed ones say, and crashes nothing.
#[test]
fn a_doctored_block_is_held_to_the_bounds() {
    let mut bench = structure_bench();
    bench.send(press(EnumsStructureBlockType::Save, "small"));
    let mut actor = bench.actor(HERE);
    for name in ["xStructureSize", "yStructureOffset", "zStructureOffset"] {
        actor.0.insert(name.into(), block_actors::int(i32::MAX));
    }
    for name in ["rotation", "mirror", "integrity"] {
        actor.0.insert(name.into(), block_actors::byte(200));
    }
    block_actors::write(bench.world(), HERE, actor);
    bench.0.set(HERE + IVec3::Y, "minecraft:redstone_block");
    bench.tick(6);
    let saved = bench.world().resource::<Structures>();
    assert_eq!(saved.templates["mystructure:small"].size.x, 64);
}

/// A structure keeps a command block's command, and one an operator loads
/// runs: from the place it stands at now.
#[test]
fn a_loaded_command_block_runs_where_it_stands() {
    let mut bench = Bench::new();
    let IVec3 { x, y, z } = HERE;
    bench.command_block(HERE, 1);
    bench.send(always(
        edit(HERE, REPEATING, "setblock ~ ~1 ~ gold_block"),
        false,
    ));
    bench.done(&format!("structure save clock {x} {y} {z} {x} {y} {z}"));
    bench.0.set(HERE, "minecraft:air");
    let to = HERE + IVec3::new(0, 0, 2);
    bench.done(&format!("structure load clock {} {} {}", to.x, to.y, to.z));
    // It waits until the circuit has said whether it is powered here.
    bench.tick(CIRCUIT_TICKS as usize);
    assert_eq!(bench.block(to + IVec3::Y), "minecraft:air");
    bench.tick(1);
    assert_eq!(bench.block(to + IVec3::Y), "minecraft:gold_block");
    assert_eq!(bench.block(HERE + IVec3::Y), "minecraft:air");
}

/// Nobody is sent the contents of a structure, an operator neither.
#[test]
fn a_structures_contents_are_not_sent() {
    let mut bench = structure_bench();
    bench.send(press(EnumsStructureBlockType::Save, "house"));
    bench.0.drain();
    for operation in [
        Operation::None,
        Operation::Exportfromsavemode,
        Operation::Exportfromloadmode,
        Operation::Querysavedstructure,
    ] {
        bench.send(StructureTemplateDataRequestPacket {
            structure_name: jolyne::valentine::types::BedrockSafetyRedactableString {
                unredacted: "mystructure:house".into(),
                redacted: None,
            },
            structure_position: block_pos(HERE),
            requested_operation: operation,
            ..Default::default()
        });
    }
    let answered = bench.0.drain().into_iter().any(|packet| {
        matches!(
            packet,
            McpePacketData::StructureTemplateDataResponsePacket(_)
        )
    });
    assert!(!answered);
}
