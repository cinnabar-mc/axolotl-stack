//! `/place` (admin level: the console) and `/locate` (game directors).
//!
//! Measured on BDS 1.26.51 (`tools/bds-sweep/command_probe.py`,
//! `testdata/bds-command-probe.json`), a new flat world:
//!
//! - `place structure` with a name that is not one of the server's jigsaw
//!   structures (the captured `JigsawStructure` soft enum) answers
//!   `commands.place.invalidstructure.error`;
//! - `locate structure village` (also with `useNewChunksOnly` true) answers
//!   `commands.locate.structure.fail.nostructurefound` in a world whose
//!   generator places no structures; the name needs no namespace.
//!
//! - `locate biome` in the flat world, all plains, names the column 32
//!   blocks west and north of the source's block (`-32, -32` from `0.5,
//!   0.5`; `68, 5` from `100, 37`; `8, 8` from `/execute positioned 40 -60
//!   40`), at the flat world's surface whatever the source's height, `45`
//!   blocks away (the horizontal distance, 45.25, cut); any other biome
//!   answers `commands.locate.biome.fail [biome]`.
//!
//! In generated terrain `locate` searches beside the ticks
//! ([`crate::world::search`]) and answers when it is done, one search per
//! player. It names the nearest start of a structure and the first place with
//! the biome in rings of 32 blocks; what BDS does past its first candidate, and
//! which corner of a structure it names, is not measured. Both look in the
//! dimension the command runs in.
//!
//! `place feature` puts the features the Java-style generator has too into the
//! world ([`crate::server::game::growth::place_feature`]), at once and only
//! where every block they look at is loaded. Its answers are the ones BDS's
//! language file has for these cases; no capture has them. Jigsaw structures,
//! feature rules and other features answer the not-implemented failure.

use super::setblock::in_height;
use crate::command::prelude::*;
use crate::command::{Asker, answer_late};
use crate::server::game::growth::{NotBuilt, place_feature};
use crate::world::ecs::ChunkManager;
use crate::world::search::{self, Reach, Survey};

overloads! {
    pub enum PlaceArgs for "place" {
        0 => Structure {
            action: EnumValue,
            structure: SoftEnumValue,
            pos: Option<BlockPosition>,
            ignore_start_height: Option<bool> = "ignoreStartHeight",
            keep_jigsaws: Option<bool> = "keepJigsaws",
            include_entities: Option<bool> = "includeEntities",
            liquid_settings: Option<EnumValue> = "liquidSettings",
        },
        1 => Jigsaw {
            action: EnumValue,
            pool: FilePath,
            jigsaw_target: Text = "jigsawTarget",
            max_depth: i32 = "maxDepth",
            pos: Option<BlockPosition>,
            keep_jigsaws: Option<bool> = "keepJigsaws",
            include_entities: Option<bool> = "includeEntities",
            liquid_settings: Option<EnumValue> = "liquidSettings",
        },
        2 => Feature { action: EnumValue, feature: EnumValue, position: Option<BlockPosition> },
        3 => FeatureRule {
            action: EnumValue,
            featurerule: EnumValue,
            position: Option<BlockPosition>,
        },
    }
}

fn with_namespace(name: &str) -> String {
    unastar_data::item_identity::qualify(name).into_owned()
}

/// Whether `name` is one of the captured soft enum's values, with or
/// without the `minecraft:` namespace.
fn soft_enum_has(soft_enum: &str, name: &str) -> bool {
    let full = with_namespace(name);
    unastar_data::commands::vanilla()
        .soft_enums
        .iter()
        .find(|e| e.name == soft_enum)
        .is_some_and(|e| e.values.contains(&full))
}

pub fn run_place(ctx: &mut CommandContext<'_>, args: PlaceArgs) -> CommandResult {
    match args {
        PlaceArgs::Structure { structure, .. } if !soft_enum_has("JigsawStructure", &structure) => {
            failure!("commands.place.invalidstructure.error")
        }
        PlaceArgs::Feature {
            feature, position, ..
        } => {
            let at = ctx.block_position(position);
            if !in_height(ctx.world, at.y) {
                return failure!("commands.place.invalidposition.error");
            }
            if ctx.block_at(at).is_none() {
                return failure!("commands.place.chunknotloaded.error");
            }
            match place_feature(ctx.world, &feature, at) {
                Some(Ok(())) => success!("commands.place.success"),
                Some(Err(NotBuilt::NoRoom)) => failure!("commands.place.invalidposition.error"),
                Some(Err(NotBuilt::NotLoaded)) => {
                    failure!("commands.place.chunknotloaded.error")
                }
                None => Err(CommandOutput::not_implemented("place")),
            }
        }
        _ => Err(CommandOutput::not_implemented("place")),
    }
}

overloads! {
    pub enum LocateArgs for "locate" {
        0 => Structure {
            subcommand: EnumValue,
            structure: SoftEnumValue,
            use_new_chunks_only: Option<bool> = "useNewChunksOnly",
        },
        1 => Biome { subcommand: EnumValue, biome: EnumValue },
    }
}

/// The answer while a player's last search has not ended (literal, not a key).
const BUSY: &str = "Wait for the last search to end";

pub fn run_locate(ctx: &mut CommandContext<'_>, args: LocateArgs) -> CommandResult {
    let source = ctx.source.position.floor().as_ivec3();
    let from = (source.x, source.z);
    match args {
        LocateArgs::Structure {
            structure,
            use_new_chunks_only,
            ..
        } => {
            let name = with_namespace(&structure);
            if !search::makes(ctx.world, &name) {
                return Err(structure_answer(&name, from, None));
            }
            let reach = match use_new_chunks_only {
                Some(true) => Reach::Unexplored,
                _ => Reach::Everywhere,
            };
            answer_after(ctx, reach, move |survey| {
                structure_answer(&name, from, survey.structure(&name, from, reach))
            })
        }
        LocateArgs::Biome { biome, .. } => {
            let name = with_namespace(&biome);
            let Some(id) = unastar_data::biomes::get(&name).map(|biome| biome.id) else {
                return Err(biome_answer(&name, from, None));
            };
            answer_after(ctx, Reach::Everywhere, move |survey| {
                biome_answer(&name, from, survey.biome(id, from))
            })
        }
    }
}

/// Answer with what `work` finds: at once in a world that is searched at once,
/// else when the search is done.
fn answer_after(
    ctx: &mut CommandContext<'_>,
    reach: Reach,
    work: impl FnOnce(&Survey) -> CommandOutput + Send + 'static,
) -> CommandResult {
    let asker = ctx.world.get_resource::<Asker>().cloned();
    let later = ctx
        .world
        .get_resource::<ChunkManager>()
        .is_some_and(ChunkManager::has_generation_pool);
    if later && asker.is_none() {
        // Nobody would hear the answer.
        return Ok(CommandOutput::default());
    }
    let tell = move |world: &mut World, output: CommandOutput| {
        if let Some(asker) = asker {
            answer_late(world, asker, &output);
        }
    };
    match search::run(ctx.world, ctx.source.authority, reach, work, tell) {
        Ok(Some((output, _))) => Ok(output),
        Ok(None) => {
            // Taken: whoever ran the command knows that the answer comes later.
            ctx.world.remove_resource::<Asker>();
            Ok(CommandOutput::default())
        }
        Err(search::Busy) => failure!(BUSY),
    }
}

/// The blocks between two columns, cut.
fn distance(from: (i32, i32), to: (i32, i32)) -> i32 {
    (f64::from(to.0) - f64::from(from.0)).hypot(f64::from(to.1) - f64::from(from.1)) as i32
}

fn structure_answer(name: &str, from: (i32, i32), found: Option<(i32, i32)>) -> CommandOutput {
    let Some((x, z)) = found else {
        return CommandOutput::failure("commands.locate.structure.fail.nostructurefound", vec![]);
    };
    let params = [x, z, distance(from, (x, z))].map(|value| value.to_string());
    CommandOutput::success(
        "commands.locate.structure.success",
        std::iter::once(name.to_owned()).chain(params).collect(),
    )
}

fn biome_answer(
    name: &str,
    from: (i32, i32),
    found: Option<crate::world::generator::locate::Place>,
) -> CommandOutput {
    let Some(place) = found else {
        return CommandOutput::failure("commands.locate.biome.fail", vec![name.to_owned()]);
    };
    let away = distance(from, (place.x, place.z));
    let params = [place.x, place.y, place.z, away].map(|value| value.to_string());
    CommandOutput::success(
        "commands.locate.biome.success",
        std::iter::once(name.to_owned()).chain(params).collect(),
    )
}

#[cfg(test)]
mod tests {
    use crate::command::exec::evidence::console_records;
    use crate::command::exec::probe::{Probe, captured_console, captured_player};
    use crate::command::{CommandSource, execute};

    #[test]
    fn place_and_locate_answer_like_bds() {
        let mut probe = Probe::new();
        for command in [
            "place structure minecraft:no_such_structure 0 -60 0",
            "locate structure village",
            "place feature minecraft:no_such_feature",
        ] {
            let output = execute(probe.h.world(), CommandSource::server(), command);
            assert_eq!(
                console_records(&output),
                captured_console(command),
                "{command}"
            );
        }
        let player = probe.player();
        for command in [
            "/locate structure village",
            "/locate structure village true",
            "/place feature minecraft:no_such_feature",
            "/wsserver ws://127.0.0.1:1",
            "/reloadconfig",
            "/locate biome plains",
        ] {
            let output = probe.h.run(player, command);
            assert_eq!(output.messages, captured_player(command), "{command}");
        }
    }

    /// A vein of coal goes into stone, all of it or nothing.
    #[test]
    fn place_feature_builds_in_loaded_chunks_only() {
        use crate::command::exec::test_support::Harness;
        use crate::registry::BlockRegistry;
        use crate::server::game::blocks::block_at;
        let mut h = Harness::new();
        let mut run = |line: &str| {
            let output = execute(h.world(), CommandSource::server(), line);
            let coal = BlockRegistry::vanilla()
                .get_by_name("minecraft:coal_ore")
                .unwrap()
                .default_state_id;
            let cells = (0..16 * 16 * 16).map(|i| (i % 16, 60 + i / 16 % 16, i / 256));
            let vein = cells.filter(|at| block_at(h.world(), *at) == Some(coal));
            (output.messages[0].key.clone(), vein.count())
        };
        assert_eq!(run("fill 0 60 0 15 75 15 stone").1, 0);
        for (line, answer) in [
            (
                "feature minecraft:coal_ore_feature 8 400 8",
                "invalidposition.error",
            ),
            (
                "feature minecraft:coal_ore_feature 8 200 8",
                "invalidposition.error",
            ),
            (
                "feature minecraft:coal_ore_feature 800 68 8",
                "chunknotloaded.error",
            ),
            // The vein would reach into the chunk beside.
            (
                "feature minecraft:coal_ore_feature 0 68 0",
                "chunknotloaded.error",
            ),
        ] {
            let answer = format!("commands.place.{answer}");
            assert_eq!(run(&format!("place {line}")), (answer, 0), "{line}");
        }
        let (answer, blocks) = run("place feature minecraft:coal_ore_feature 8 68 8");
        assert_eq!(answer, "commands.place.success");
        assert!((1..100).contains(&blocks), "{blocks}");
        let (answer, _) = run("place feature minecraft:bush_feature 8 76 8");
        assert_eq!(answer, "/place is not implemented in unastar yet");
    }

    /// A geode digs through nearly anything, but not through a barrel.
    #[test]
    fn place_feature_leaves_what_a_block_holds() {
        use crate::command::exec::test_support::Harness;
        use crate::server::game::block_actors;
        use crate::world::chunk::Chunk;
        use crate::world::ecs::{ChunkData, ChunkManager, ChunkPosition};
        let mut h = Harness::new();
        for (x, z) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            if (x, z) != (0, 0) {
                let chunk = h.world().spawn(ChunkData::new(Chunk::new(x, z))).id();
                let mut chunks = h.world().resource_mut::<ChunkManager>();
                chunks.insert(ChunkPosition::new(x, z), chunk);
            }
        }
        // The middle of the geode is five blocks or so from where it is placed.
        let barrel = glam::IVec3::new(13, 85, 13);
        let mut run = |line: &str| {
            let output = execute(h.world(), CommandSource::server(), line);
            let holds = block_actors::read(h.world(), barrel).is_some();
            (output.messages[0].key.clone(), holds)
        };
        run("fill -8 70 -8 23 101 23 stone");
        run("setblock 13 85 13 barrel");
        run("replaceitem block 13 85 13 slot.container 0 diamond 3");
        let geode = "place feature minecraft:amethyst_geode_feature 8 80 8";
        let refused = "commands.place.invalidposition.error".to_owned();
        assert_eq!(run(geode), (refused, true));
        run("setblock 13 85 13 stone");
        assert_eq!(run(geode), ("commands.place.success".to_owned(), false));
    }

    /// Every `locate biome minecraft:plains` of the probe, from where its
    /// `/tp` (or `/execute positioned`) put the source: the same column and
    /// distance, at the surface of the world that is searched (this one is a void
    /// world's platform; the height of a flat world is tested with its layers).
    #[test]
    fn locate_biome_finds_the_flat_worlds_plains_where_bds_does() {
        use crate::command::exec::probe::player_steps;
        use crate::world::generator::VoidGenerator;
        let mut probe = Probe::new();
        let player = probe.player();
        let desert = "/locate biome minecraft:desert";
        assert_eq!(
            probe.h.run(player, desert).messages,
            captured_player(desert)
        );
        let mut compared = 0;
        for (line, mut bds) in player_steps() {
            if line.starts_with("/tp @s ") {
                assert!(probe.h.run(player, &line).is_success(), "{line}");
            } else if line.contains("locate biome minecraft:plains") {
                bds[0].params[2] = VoidGenerator::SURFACE_Y.to_string();
                assert_eq!(probe.h.run(player, &line).messages, bds, "{line}");
                compared += 1;
            }
        }
        assert!(compared >= 10, "{compared}");
    }

    /// In generated terrain the answer comes when the search is done, to the
    /// request that asked, and only one search of a player runs.
    #[test]
    fn locate_answers_later_in_generated_terrain() {
        use crate::command::exec::test_support::Harness;
        use crate::server::game::commands::{PendingCommands, run_player_commands};
        use crate::world::search::{finish, tests::with_java_chunks};
        use jolyne::valentine::types::CommandOriginDatajson;
        use jolyne::valentine::{CommandRequestPacket, McpePacketData};
        with_java_chunks(|chunks| {
            let mut h = Harness::new();
            let player = h.player("Alice", true);
            h.world().insert_resource(chunks);
            let ask = |h: &mut Harness, id: &str, line: &str| {
                let request = CommandRequestPacket {
                    command: line.into(),
                    origin: CommandOriginDatajson {
                        request_id: id.into(),
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut pending = h.world().resource_mut::<PendingCommands>();
                pending.0.push((player, request));
                run_player_commands(h.world());
            };
            // The request id, the key and the parameters of each answer.
            let answers = |h: &mut Harness| -> Vec<(String, String, Vec<String>)> {
                let sent = h.sent(player).into_iter();
                sent.filter_map(|packet| match packet {
                    McpePacketData::CommandOutputPacket(answer) => {
                        let message = &answer.output.output_messages[0];
                        let params = message.parameters.iter().map(|p| p.to_string());
                        let id = answer.origin_data.request_id.to_string();
                        Some((id, message.message_id.to_string(), params.collect()))
                    }
                    _ => None,
                })
                .collect()
            };
            let not_found = "commands.locate.structure.fail.nostructurefound";

            // Java has no camps: known without a search.
            ask(&mut h, "camp", "/locate structure abandoned_camp_taiga");
            assert_eq!(
                answers(&mut h),
                [("camp".to_owned(), not_found.to_owned(), vec![])]
            );
            ask(&mut h, "first", "/locate structure mineshaft");
            ask(&mut h, "second", "/locate biome minecraft:ocean");
            let busy = answers(&mut h);
            assert_eq!(busy.len(), 1, "{busy:?}");
            assert_eq!((&*busy[0].0, &*busy[0].1), ("second", super::BUSY));

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
            let found = loop {
                finish(h.world());
                if let Some(answer) = answers(&mut h).pop() {
                    break answer;
                }
                assert!(std::time::Instant::now() < deadline, "no answer");
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            let (id, key, params) = found;
            assert_eq!(
                (&*id, &*key),
                ("first", "commands.locate.structure.success")
            );
            assert_eq!(params[0], "minecraft:mineshaft");
            let at = |index: usize| params[index].parse::<f64>().unwrap();
            // From the block the harness's player stands on.
            let away = (at(1) - 3.0).hypot(at(2) - 3.0);
            assert_eq!(at(3), away.floor(), "{params:?}");
        });
    }
}
