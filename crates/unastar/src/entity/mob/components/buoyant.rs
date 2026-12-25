//! `minecraft:buoyant`: the mob floats on its liquids (run by
//! `mob::mounts::buoyancy`). Clients are told the whole component in the
//! `BUOYANCY_DATA` actor data, as the text BDS 1.26.51's horse summon carries.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use jolyne::valentine::actor_data_i_ds as ids;
use unastar_data::actor_components::body;

use super::common::{UnknownBlock, block_entry};
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::definition::{ComponentError, ComponentKindsBuilder, DefinitionError};
use crate::registry::BlockRegistry;
use crate::registry::block::LiquidKind;

impl ComponentError for UnknownBlock {}

/// `minecraft:buoyant`.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct BuoyantConfig {
    pub on_water: bool,
    pub on_lava: bool,
    /// How strongly the liquid lifts the mob.
    pub base_buoyancy: f64,
    /// Gravity pulls while it floats (boats; the mobs author `false`).
    pub gravity: bool,
    /// Blocks a tick it is pulled down by when it loses the component (a boat
    /// over a bubble column).
    pub drag_down: f64,
    /// The `BUOYANCY_DATA` clients get.
    data: Arc<str>,
}

impl BuoyantConfig {
    pub fn floats_on(&self, liquid: LiquidKind) -> bool {
        match liquid {
            LiquidKind::Water => self.on_water,
            LiquidKind::Lava => self.on_lava,
        }
    }
}

/// Register the buoyancy component kind.
pub fn register_component_kinds(
    builder: &mut ComponentKindsBuilder,
) -> Result<(), DefinitionError> {
    builder.register(
        |b: body::Buoyant| Ok(compile_buoyant(&b)?),
        |config: &BuoyantConfig, entity| {
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_byte(ids::IS_BUOYANT, 1);
                metadata.set_string(ids::BUOYANCY_DATA, &*config.data);
            }
            entity.insert(config.clone());
        },
        |entity| {
            if let Some(mut metadata) = entity.get_mut::<EntityMetadata>() {
                metadata.set_byte(ids::IS_BUOYANT, 0);
            }
            entity.remove::<BuoyantConfig>();
        },
    )
}

fn compile_buoyant(b: &body::Buoyant) -> Result<BuoyantConfig, UnknownBlock> {
    let mut config = BuoyantConfig {
        on_water: false,
        on_lava: false,
        base_buoyancy: f64::from(b.base_buoyancy),
        gravity: b.apply_gravity,
        drag_down: f64::from(b.drag_down_on_buoyancy_removed),
        data: Arc::from(buoyancy_data(b)),
    };
    let registry = BlockRegistry::vanilla();
    for name in &b.liquid_blocks {
        let entry = block_entry(name)?;
        match registry
            .liquid_state(entry.default_state_id)
            .map(|l| l.kind)
        {
            Some(LiquidKind::Water) => config.on_water = true,
            Some(LiquidKind::Lava) => config.on_lava = true,
            None => return Err(UnknownBlock(name.clone())),
        }
    }
    Ok(config)
}

/// A float as BDS prints it here: 16 significant digits of the 32-bit value.
fn number(value: f32) -> String {
    let rounded: f64 = format!("{:.15e}", f64::from(value))
        .parse()
        .expect("a formatted float parses");
    format!("{rounded:?}")
}

/// The component as the `BUOYANCY_DATA` text: its fields by name, a line
/// feed at the end.
fn buoyancy_data(b: &body::Buoyant) -> String {
    let blocks: Vec<String> = b
        .liquid_blocks
        .iter()
        .map(|block| format!("\"{block}\""))
        .collect();
    format!(
        "{{\"apply_gravity\":{},\"base_buoyancy\":{},\"big_wave_probability\":{},\
         \"big_wave_speed\":{},\"can_auto_step_from_liquid\":{},\
         \"drag_down_on_buoyancy_removed\":{},\"liquid_blocks\":[{}],\
         \"movement_type\":\"{}\"}}\n",
        b.apply_gravity,
        number(b.base_buoyancy),
        number(b.big_wave_probability),
        number(b.big_wave_speed),
        b.can_auto_step_from_liquid,
        number(b.drag_down_on_buoyancy_removed),
        blocks.join(","),
        b.movement_type.as_deref().unwrap_or("waves"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPONENT: &str = "minecraft:buoyant";

    fn compiled(body: &serde_json::Value) -> BuoyantConfig {
        compile_buoyant(&serde_json::from_value(body.clone()).unwrap()).unwrap()
    }

    /// The horse and the boat carry the text their native summons carry, and
    /// float on what they name.
    #[test]
    fn the_buoyancy_text_is_the_captured_one() {
        let horse: &[u8] = include_bytes!(
            "../../../../../bds-extractor/captures/1.26.51/operator/summons/horse.bin"
        );
        let boat: &[u8] = include_bytes!(
            "../../../../../bds-extractor/captures/1.26.51/operator/summons/boat.bin"
        );
        for (identifier, capture, on_lava, gravity) in [
            ("minecraft:horse", horse, true, false),
            ("minecraft:boat", boat, false, true),
        ] {
            let actor = unastar_data::actor_definitions::get(identifier).unwrap();
            let config = compiled(&actor.components[COMPONENT]);
            let text = config.data.as_bytes();
            let sent = capture.windows(text.len()).any(|part| part == text);
            assert!(sent, "{identifier}: {}", config.data);
            assert!(config.floats_on(LiquidKind::Water));
            assert_eq!(config.floats_on(LiquidKind::Lava), on_lava);
            assert_eq!(config.gravity, gravity);
        }
    }

    /// Every body the packs ship compiles: the mobs', the boats' (also over a
    /// bubble column, which pulls them down), the sulfur cubes' and the
    /// experience orb's.
    #[test]
    fn every_shipped_body_compiles() {
        let mut dragged = 0;
        let mut seen = 0;
        for actor in unastar_data::actor_definitions::vanilla() {
            let groups = actor.component_groups.values();
            let bodies = groups.filter_map(|group| group.get(COMPONENT));
            for body in bodies.chain(actor.components.get(COMPONENT)) {
                seen += 1;
                dragged += usize::from(compiled(body).drag_down > 0.0);
            }
        }
        assert!(seen > 10, "{seen}");
        assert_eq!(
            dragged, 4,
            "two columns each for the boat and the chest boat"
        );
    }
}
