//! The protocol's actor types.
//!
//! An `ActorType` on the wire is the actor's number (`rid` in the captured
//! `AvailableActorIdentifiers`) in its low byte, below bits that say what kind
//! of actor it is. The generated enum has the types; [`wire_type`] finds an
//! actor's by its number.

use std::collections::HashMap;
use std::sync::LazyLock;

use jolyne::valentine::bedrock::codec::{BedrockCodec, ZigZag32};
use jolyne::valentine::types::EnumsActorType;
use unastar_data::actor_identifiers;

/// The bits above the number that occur in the protocol's actor types.
const KINDS: [i32; 21] = [
    0x0, 0x1, 0x3, 0xb, 0x13, 0x23, 0x53, 0x81, 0x10b, 0x113, 0x123, 0x30b, 0x40b, 0x800, 0x110b,
    0x2053, 0x2153, 0x4000, 0x8000, 0xc000, 0x10003,
];

/// The enum's variant for a wire value, if it has one.
fn known(value: i32) -> Option<EnumsActorType> {
    let mut bytes = Vec::new();
    ZigZag32(value).encode(&mut bytes).ok()?;
    let kind = EnumsActorType::decode(&mut bytes.as_slice(), ()).ok()?;
    (!matches!(kind, EnumsActorType::Unknown(_))).then_some(kind)
}

static BY_IDENTIFIER: LazyLock<HashMap<&'static str, EnumsActorType>> = LazyLock::new(|| {
    actor_identifiers::vanilla()
        .iter()
        .filter_map(|row| {
            let number = i32::try_from(row.rid).ok().filter(|rid| *rid < 0x100)?;
            let kind = KINDS.iter().find_map(|kind| known((kind << 8) | number))?;
            Some((row.id.as_str(), kind))
        })
        .collect()
});

/// The wire type of the actor `identifier`; `None` for one vanilla does not
/// have (an add-on's), and for the player, which has a number of its own.
pub fn wire_type(identifier: &str) -> Option<EnumsActorType> {
    BY_IDENTIFIER.get(identifier).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_vanilla_actor_has_a_wire_type() {
        for row in actor_identifiers::vanilla() {
            assert_eq!(
                wire_type(&row.id).is_some(),
                row.id != "minecraft:player",
                "{}",
                row.id
            );
        }
        // Under the name the protocol gives it, too.
        for (identifier, kind) in [
            ("minecraft:zombie", EnumsActorType::Zombie),
            ("minecraft:cod", EnumsActorType::Fish),
            ("minecraft:arrow", EnumsActorType::Arrow),
            ("minecraft:ravager", EnumsActorType::IllagerBeast),
        ] {
            assert_eq!(wire_type(identifier), Some(kind), "{identifier}");
        }
    }
}
