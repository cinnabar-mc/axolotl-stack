//! Bedrock block states as the Java-style features see them.
//!
//! `unastar_noise` maps every Java state to a Bedrock one. Features that run
//! on Bedrock blocks (plants that grow in the live world, the Bedrock-style
//! Nether) also need the way back, which is not unique: several Java states
//! may share a Bedrock state, and Bedrock has blocks Java does not.

use std::collections::HashMap;
use std::sync::LazyLock;

use unastar_noise::features::JavaState;
use unastar_noise::features::java_blocks::states;
use unastar_noise::java_blocks::JAVA_TO_BEDROCK;

use crate::registry::BlockRegistry;

/// The Java state features see for each Bedrock state: the first one that
/// converts to it, or to another state of its block. A block Java does not
/// have reads as bedrock, which no feature replaces; its leaves as oak
/// leaves, which trees grow through.
static AS_JAVA: LazyLock<Vec<JavaState>> = LazyLock::new(|| {
    let registry = BlockRegistry::vanilla();
    let mut exact: HashMap<u32, JavaState> = HashMap::new();
    for (java, &bedrock) in JAVA_TO_BEDROCK.iter().enumerate() {
        let java = u16::try_from(java).expect("Java state ids fit 16 bits");
        exact.entry(bedrock).or_insert(JavaState(java));
    }
    let mut table = Vec::new();
    for entry in registry.iter() {
        let range = entry.min_state_id..=entry.max_state_id;
        let of_block = range.clone().find_map(|state| exact.get(&state).copied());
        let other = if entry.has_tag("minecraft:leaves") {
            states::OAK_LEAVES
        } else {
            states::BEDROCK
        };
        for state in range {
            let index = state as usize;
            if table.len() <= index {
                table.resize(index + 1, states::BEDROCK);
            }
            table[index] = exact.get(&state).copied().or(of_block).unwrap_or(other);
        }
    }
    table
});

/// The Java state features see for the Bedrock state `state`.
pub(crate) fn as_java(state: u32) -> JavaState {
    AS_JAVA
        .get(state as usize)
        .copied()
        .unwrap_or(states::BEDROCK)
}

/// The Bedrock state of a Java state.
pub(crate) fn as_bedrock(state: JavaState) -> u32 {
    JAVA_TO_BEDROCK[usize::from(state.0)]
}
