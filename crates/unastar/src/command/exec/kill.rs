//! `/kill [target]`.
//!
//! Measured (BDS 1.26.51): mobs die (death event, drops) and the answer is
//! `commands.kill.successful` with the killed names joined by `, ` and the
//! success count; a creative target is skipped with
//! `commands.kill.attemptKillPlayerCreative` (a successful message) and, when
//! nothing died, `commands.generic.noTargetMatch` follows. Players die
//! through the player life systems; dropped items and orbs are removed. Armour,
//! Resistance and absorption save nobody (ours: BDS was not asked).

use crate::command::prelude::*;
use crate::entity::components::{GameMode, Player};
use crate::entity::mob::MobKind;
use crate::entity::mob::combat::kill_mob;

overloads! {
    pub enum KillArgs for "kill" {
        0 => Kill { target: Option<Target> },
    }
}

pub fn run(ctx: &mut CommandContext<'_>, args: KillArgs) -> CommandResult {
    let KillArgs::Kill { target } = args;
    let targets = ctx.entities(target.as_ref())?;
    let mut output = CommandOutput::default();
    let mut killed = Vec::new();
    for target in targets {
        let name = ctx.name(target);
        if ctx.get::<Player>(target).is_some()
            && ctx.get::<GameMode>(target) == Some(&GameMode::Creative)
        {
            output.add_message("commands.kill.attemptKillPlayerCreative", vec![]);
            continue;
        }
        let died = ctx.at(target, |world, target| {
            if world.get::<Player>(target).is_some() {
                crate::entity::player_life::kill_player(world, target)
            } else if world.get::<MobKind>(target).is_some() {
                kill_mob(world, target)
            } else {
                world.despawn(target)
            }
        });
        if died == Some(true) {
            killed.push(name);
        }
    }
    if killed.is_empty() {
        output.add_failure("commands.generic.noTargetMatch", vec![]);
        return Err(output);
    }
    output.add_message("commands.kill.successful", vec![killed.join(", ")]);
    Ok(output.with_count(killed.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::exec::test_support::Harness;
    use crate::entity::components::ArmourInventory;
    use crate::entity::mob::gear::{GearSlot, MobEquipment};
    use crate::entity::mob::state::Dead;
    use crate::item::ItemStack;
    use crate::item::enchant::with_enchantments;
    use crate::item::test_support::stack;
    use unastar_rules::ids::Enchantment;

    /// Four diamond pieces with Protection IV, by armour slot: level IV takes
    /// 64 % of override damage.
    fn protected() -> [ItemStack; 4] {
        ["helmet", "chestplate", "leggings", "boots"].map(|piece| {
            let piece = stack(&format!("minecraft:diamond_{piece}"), 1);
            with_enchantments(&piece, [(Enchantment::Protection, 4)])
        })
    }

    /// `/kill` kills a player and a mob through Protection, Resistance V, which
    /// takes a whole hit, and absorption.
    #[test]
    fn nothing_worn_and_no_effect_saves_from_kill() {
        for guard in ["armour", "resistance", "absorption"] {
            let mut h = Harness::new();
            let op = h.player("Op", true);
            let bob = h.player("Bob", false);
            h.run(op, "/summon cow ~ ~ ~3 0 0 minecraft:spawn_adult");
            let world = h.world();
            let cow = world
                .query_filtered::<Entity, bevy_ecs::prelude::With<MobKind>>()
                .single(world)
                .expect("one cow");
            if guard == "armour" {
                for (slot, piece) in protected().into_iter().enumerate() {
                    let mut worn = world.get_mut::<ArmourInventory>(bob).unwrap();
                    worn.set_slot(slot, piece.clone()).unwrap();
                    if world.get::<MobEquipment>(cow).is_none() {
                        world.entity_mut(cow).insert(MobEquipment::default());
                    }
                    let mut gear = world.get_mut::<MobEquipment>(cow).unwrap();
                    gear.set(GearSlot::ARMOUR[slot], piece, false);
                }
            } else {
                for target in ["Bob", "@e[type=cow]"] {
                    let line = format!("/effect {target} {guard} 60 4 true");
                    assert!(h.run(op, &line).is_success(), "{line}");
                }
            }
            for (target, actor) in [("Bob", bob), ("@e[type=cow]", cow)] {
                let output = h.run(op, &format!("/kill {target}"));
                assert_eq!(output.success_count, 1, "{guard}: {target}");
                assert!(h.world().get::<Dead>(actor).is_some(), "{guard}: {target}");
            }
        }
    }

    #[test]
    fn mobs_die_and_creative_players_are_spared() {
        let mut h = Harness::new();
        let op = h.player("Op", true);
        h.run(op, "/summon cow ~ ~ ~3");
        h.run(op, "/summon pig ~ ~ ~3 0 0 minecraft:entity_spawned Bob");
        assert_eq!(
            h.run(op, "/kill @e[type=cow]"),
            CommandOutput::success("commands.kill.successful", vec!["Cow".into()])
        );
        assert_eq!(
            h.run(op, "/kill @e[type=pig,c=1]"),
            CommandOutput::success("commands.kill.successful", vec!["Bob".into()])
        );
        assert_eq!(
            h.run(op, "/kill @e[type=zombie]"),
            CommandOutput::no_targets()
        );

        h.run(op, "/gamemode 1");
        let output = h.run(op, "/kill @s");
        assert_eq!(output.success_count, 0);
        assert_eq!(output.messages.len(), 2);
        assert_eq!(
            output.messages[0].key,
            "commands.kill.attemptKillPlayerCreative"
        );
        assert!(output.messages[0].success);
        assert_eq!(output.messages[1].key, "commands.generic.noTargetMatch");
        assert!(!output.messages[1].success);
    }
}
