//! Counts and canonical hashes of a loaded sample pack and its Rust bindings.

use crate::runtime::{Documents, data};
use serde_json::{Value, json};
use std::borrow::Cow;

/// File name of the committed manifest under `output/`.
pub const ARTIFACT: &str = "pack-manifest.json";

/// One hashed build output.
pub struct PackFamily {
    /// Key in the manifest.
    pub name: &'static str,
    /// The exact bytes the manifest hashes.
    pub bytes: Cow<'static, [u8]>,
    /// Number of entries the family decodes to.
    pub count: usize,
    /// For generated Rust source: the build-script generator and the crates
    /// that print it. Their versions change the hash as much as pack data
    /// does (a `cargo update` of the formatter is enough).
    pub generated_by: Option<Generator>,
}

/// What produces a generated-source family besides its pack inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generator {
    /// The build-script module that emits the source.
    pub script: &'static str,
    /// Crates whose locked versions shape the printed text.
    pub formatters: &'static [&'static str],
}

/// Every pack-derived family, in manifest (name) order.
pub fn families() -> Vec<PackFamily> {
    let source = |value: Value| serde_json::to_vec(&value).expect("canonical JSON");
    let family = |name, bytes: Vec<u8>, count| PackFamily {
        name,
        bytes: Cow::Owned(bytes),
        count,
        generated_by: None,
    };
    let mut families = vec![
        PackFamily {
            generated_by: Some(Generator {
                script: "crates/unastar-data/build/actor_components.rs",
                formatters: &["prettyplease", "syn", "quote", "proc-macro2"],
            }),
            ..family(
                "actor_component_bodies",
                crate::actor_components::GENERATED_SOURCE.as_bytes().to_vec(),
                crate::actor_components::ActorComponent::ALL.len(),
            )
        },
        family(
            "actor_component_registry",
            source(data().parser.to_schema()),
            crate::actor_definitions::parser().component_count(),
        ),
        family(
            "actor_definitions",
            source(Value::Array(data().actors().iter().map(|actor|actor.to_json()).collect())),
            crate::actor_definitions::vanilla().len(),
        ),
        family(
            "actor_wire",
            crate::actor_wire::CATALOG_JSON.to_vec(),
            crate::actor_wire::vanilla().observations.len(),
        ),
        family(
            "biomes",
            source(Value::Array(data().biomes.iter().map(|b|json!({"identifier":b.identifier,"id":b.id,
            "native_definition":serde_json::from_str::<Value>(&b.native_definition_json).unwrap(),
            "components":b.components,"source_file":b.source_file,"format_version":b.format_version})).collect())),
            crate::biomes::vanilla().len(),
        ),
        family(
            "component_schema_defaults",
            source(json!(data().schema.defaults)),
            crate::actor_definitions::component_defaults_count(),
        ),
        PackFamily {
            name: "item_files",
            bytes: Cow::Owned(bundle(&data().items)),
            count: data().items.len(),
            generated_by: None,
        },
        family(
            "loot_tables",
            source(Value::Array(data().loot.iter().map(|t|json!({"name":t.name,"source":t.source,"table":t.canonical})).collect())),
            crate::loot::vanilla().len(),
        ),
        PackFamily {
            name: "recipe_files",
            bytes: Cow::Owned(bundle(&data().recipes)),
            count: data().recipes.len(),
            generated_by: None,
        },
        family(
            "spawn_rules",
            source(Value::Array(data().spawn.iter().map(|(path,v)|json!({"source":path,"document":v})).collect())),
            crate::spawn_rules::vanilla().len(),
        ),
    ];
    families.sort_by_key(|family| family.name);
    families
}

/// The hashed form of a bundled document family: each `(origin, canonical
/// JSON)` pair as `origin\njson\n`, in bundle order.
fn bundle(files: &Documents) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (origin, doc) in files {
        bytes.extend_from_slice(origin.as_bytes());
        bytes.push(b'\n');
        serde_json::to_writer(&mut bytes, doc).unwrap();
        bytes.push(b'\n');
    }
    bytes
}
