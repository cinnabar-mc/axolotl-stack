//! `/gametest`: the command of the GameTest framework of behaviour-pack scripts,
//! which unastar does not run. It answers as BDS does for a world without test
//! scripts.
//!
//! Measured on BDS 1.26.51 (command capture, `gametest` segment): `runthis`
//! finds no structure block within 15 blocks (`gameTest.error.missingStructure
//! [15]`), `run` no test (`gameTest.error.testMissing [name]`), `runset` and
//! `runsetuntilfail` no test of the tag (`gameTest.error.noTestsFound
//! [tag]`, `suite:default` without one), `pos` no looked-at block
//! (`gameTest.error.cannotFindLookedAtBlock`), `stopall` and `clearall`
//! answer nothing.

use crate::command::prelude::*;

/// How far `runthis` looks for a test's structure block.
const STRUCTURE_SEARCH_RADIUS: i32 = 15;
/// The tag `runset` runs without one.
const DEFAULT_TAG: &str = "suite:default";

overloads! {
    pub enum GameTestArgs for "gametest" {
        0 => RunThis { mode: EnumValue },
        1 => Run { mode: EnumValue, test_name: SoftEnumValue = "testName", rotation: Option<i32> = "rotationSteps" },
        2 => RunRepeat {
            mode: EnumValue,
            test_name: SoftEnumValue = "testName",
            stop_on_failure: bool = "stopOnFailure",
            repeat: i32 = "repeatCount",
            rotation: Option<i32> = "rotationSteps",
        },
        3 => RunSet {
            mode: EnumValue,
            tags: Message = "tag list (optional flags 'withoutTags' and 'rotationSteps')",
        },
        4 => RunSetUntilFail { mode: EnumValue, tag: Option<SoftEnumValue>, rotation: Option<i32> = "rotationSteps" },
        5 => ClearAll { mode: EnumValue },
        6 => ShowPosition { mode: EnumValue },
        7 => Create {
            mode: EnumValue,
            test_name: Text = "testName",
            width: Option<i32>,
            height: Option<i32>,
            depth: Option<i32>,
        },
        8 => RunThese { mode: EnumValue },
        9 => StopAll { mode: EnumValue },
    }
}

/// unastar runs no GameTest scripts, so no test or tag is ever registered.
pub fn run_gametest(_ctx: &mut CommandContext<'_>, args: GameTestArgs) -> CommandResult {
    match args {
        GameTestArgs::RunThis { .. } => {
            failure!("gameTest.error.missingStructure", STRUCTURE_SEARCH_RADIUS)
        }
        GameTestArgs::Run { test_name, .. } | GameTestArgs::RunRepeat { test_name, .. } => {
            failure!("gameTest.error.testMissing", &*test_name)
        }
        // [INFERENCE] The list as typed: only one tag was recorded, on 1.26.51.
        GameTestArgs::RunSet { tags, .. } => failure!("gameTest.error.noTestsFound", &*tags),
        GameTestArgs::RunSetUntilFail { tag, .. } => failure!(
            "gameTest.error.noTestsFound",
            tag.as_deref().unwrap_or(DEFAULT_TAG)
        ),
        GameTestArgs::ShowPosition { .. } => failure!("gameTest.error.cannotFindLookedAtBlock"),
        // [INFERENCE] With no tests nearby there is nothing to run.
        GameTestArgs::RunThese { .. } => {
            failure!("gameTest.error.noTestsFound", DEFAULT_TAG)
        }
        // Measured: no answer.
        GameTestArgs::ClearAll { .. } | GameTestArgs::StopAll { .. } => {
            Ok(CommandOutput::default())
        }
        // BDS places a test structure, which needs the framework.
        GameTestArgs::Create { .. } => Err(CommandOutput::not_implemented("gametest")),
    }
}

/// Replays of the committed BDS 1.26.51 command capture
/// (`crates/bds-extractor/captures/1.26.51/operator-commands`).
#[cfg(test)]
mod bds_capture {
    use crate::command::exec::evidence::Replay;

    #[test]
    fn gametest_matches_the_bds_capture() {
        // Since 1.26.71 `runset` has to be given its tags.
        Replay::new().assert_segment("gametest", &["/gametest runset"]);
    }
}
