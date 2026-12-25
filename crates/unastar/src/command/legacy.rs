//! Names and data values from before the block and item flattening, which
//! commands still take: `/setblock ~ ~ ~ wool ["color"="red"]` places red
//! wool and `/give @s log 1 2` gives a birch log (both measured on BDS
//! 1.26.51).
//!
//! What every old name stands for is data
//! ([`unastar_data::legacy_names`]). A bare old name is its first variant
//! only: `/clear @s wool` leaves red wool alone on BDS.
//! [INFERENCE] States an old block never had answer the block-state errors of
//! a current block, naming the old block.

use super::output::CommandOutput;
use super::parser::StateLiteral;
use unastar_data::item_identity::qualify;
use unastar_data::legacy_names::{self, LegacyValue, LegacyVariant};

/// Block states as a command names them.
pub type States = Vec<(String, StateLiteral)>;

impl From<&LegacyValue> for StateLiteral {
    fn from(value: &LegacyValue) -> Self {
        match value {
            LegacyValue::Bool(value) => Self::Bool(*value),
            LegacyValue::Int(value) => Self::Int(*value),
            LegacyValue::String(value) => Self::String(value.clone()),
        }
    }
}

impl From<&StateLiteral> for LegacyValue {
    fn from(value: &StateLiteral) -> Self {
        match value {
            StateLiteral::Bool(value) => Self::Bool(*value),
            StateLiteral::Int(value) => Self::Int(*value),
            StateLiteral::String(value) => Self::String(value.clone()),
        }
    }
}

fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// The current block an old block name with `states` stands for, and those of
/// its states the command decided. `None`: `name` is no old block name.
pub fn block(
    name: &str,
    states: &[(String, StateLiteral)],
) -> Option<Result<(String, States), CommandOutput>> {
    let table = legacy_names::vanilla();
    let name = short(name);
    if let Some(now) = table.renamed_blocks.get(name) {
        return block(now, states)
            .or_else(|| Some(Ok((qualify(now).into_owned(), states.to_vec()))));
    }
    let variants = table.blocks.get(name)?;
    Some(variant(&qualify(name), variants, states))
}

fn variant(
    identifier: &str,
    variants: &[LegacyVariant],
    states: &[(String, StateLiteral)],
) -> Result<(String, States), CommandOutput> {
    let value_error = |state: &str| {
        CommandOutput::failure(
            "commands.blockstate.valueError",
            vec![state.to_owned(), identifier.to_owned()],
        )
    };
    let mut wanted = variants
        .first()
        .map(|bare| bare.old.clone())
        .unwrap_or_default();
    for (state, value) in states {
        let Some(old) = wanted.get_mut(state) else {
            return Err(CommandOutput::failure(
                "commands.blockstate.stateError",
                vec![state.clone(), identifier.to_owned()],
            ));
        };
        let value = LegacyValue::from(value);
        if std::mem::discriminant(old) != std::mem::discriminant(&value) {
            return Err(CommandOutput::failure(
                "commands.blockstate.typeError",
                vec![state.clone()],
            ));
        }
        if !variants.iter().any(|v| v.old.get(state) == Some(&value)) {
            return Err(value_error(state));
        }
        *old = value;
    }
    let Some(now) = variants.iter().find(|v| v.old == wanted) else {
        return Err(value_error(
            states.last().map_or("", |(state, _)| state.as_str()),
        ));
    };
    // The command decided those states of the current block that another
    // value of a state it named would change. A filter looks at no others.
    let named = |state: &str| states.iter().any(|(name, _)| name == state);
    let decided = |state: &str, value: &LegacyValue| {
        variants
            .iter()
            .filter(|v| {
                v.old
                    .iter()
                    .all(|(old, value)| named(old) || wanted.get(old) == Some(value))
            })
            .any(|v| v.states.get(state) != Some(value))
    };
    let states = now
        .states
        .iter()
        .filter(|(state, value)| decided(state, value))
        .map(|(state, value)| (state.clone(), value.into()))
        .collect();
    Ok((qualify(&now.block).into_owned(), states))
}

/// The current item name and data value an item name and data value of old
/// stand for; `None` when neither changed.
pub fn item(name: &str, data: i32) -> Option<(&'static str, i32)> {
    legacy_names::vanilla().item(short(name), data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> StateLiteral {
        StateLiteral::String(value.into())
    }

    fn of(name: &str, states: &[(&str, StateLiteral)]) -> Result<(String, States), CommandOutput> {
        let states: States = states
            .iter()
            .map(|(state, value)| ((*state).to_owned(), value.clone()))
            .collect();
        block(name, &states).expect("an old name")
    }

    fn block_of(name: &str, states: &[(&str, StateLiteral)]) -> (String, States) {
        of(name, states).expect("a variant")
    }

    #[test]
    fn old_states_choose_the_block() {
        let red = [("color", text("red"))];
        assert_eq!(
            block_of("wool", &red),
            ("minecraft:red_wool".into(), vec![])
        );
        assert_eq!(
            block_of(
                "minecraft:stained_hardened_clay",
                &[("color", text("silver"))]
            ),
            ("minecraft:light_gray_terracotta".into(), vec![])
        );
        assert_eq!(
            block_of("wool", &[]),
            ("minecraft:white_wool".into(), vec![])
        );
        // An old spelling of an old name.
        assert_eq!(
            block_of("concretepowder", &red),
            ("minecraft:red_concrete_powder".into(), vec![])
        );
        assert_eq!(
            block_of("sealantern", &[]),
            ("minecraft:sea_lantern".into(), vec![])
        );
    }

    /// Only states the command names are passed on, renamed ones under
    /// their name of today.
    #[test]
    fn states_the_command_names_carry_over() {
        assert_eq!(
            block_of(
                "log",
                &[("old_log_type", text("birch")), ("pillar_axis", text("x"))]
            ),
            (
                "minecraft:birch_log".into(),
                vec![("pillar_axis".into(), text("x"))]
            )
        );
        assert_eq!(
            block_of("log", &[("old_log_type", text("birch"))]),
            ("minecraft:birch_log".into(), vec![])
        );
        assert_eq!(
            block_of("stone_slab", &[("top_slot_bit", StateLiteral::Bool(true))]),
            (
                "minecraft:smooth_stone_slab".into(),
                vec![("minecraft:vertical_half".into(), text("top"))]
            )
        );
    }

    #[test]
    fn wrong_old_states_are_refused() {
        let error = |name, states: &[(&str, StateLiteral)]| {
            let output = of(name, states).expect_err("refused");
            let message = output.messages[0].clone();
            (message.key, message.params)
        };
        assert_eq!(
            error("wool", &[("wood_type", text("oak"))]),
            (
                "commands.blockstate.stateError".into(),
                vec!["wood_type".into(), "minecraft:wool".into()]
            )
        );
        assert_eq!(
            error("wool", &[("color", StateLiteral::Int(14))]),
            ("commands.blockstate.typeError".into(), vec!["color".into()])
        );
        assert_eq!(
            error("wool", &[("color", text("teal"))]),
            (
                "commands.blockstate.valueError".into(),
                vec!["color".into(), "minecraft:wool".into()]
            )
        );
        assert!(block("stone", &[]).is_none());
    }
}
