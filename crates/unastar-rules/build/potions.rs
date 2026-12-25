//! Generates the potion type ids loot tables name (`set_potion`), from the
//! ids measured on BDS 1.26.51 (`unastar-data/data/measured/potion_types.json`),
//! so that an unknown potion name rejects its table when it is decoded.

use std::path::{Path, PathBuf};

use proc_macro2::Literal;
use quote::quote;
use serde_json::Value;

const NAMESPACE: &str = "minecraft:potion_type:";

pub fn write(out_dir: &Path) {
    let path = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../unastar-data/data/measured/potion_types.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let table: Value =
        serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut rows: Vec<(&str, i16)> = table["types"]
        .as_object()
        .expect("potion_types.json: types")
        .iter()
        .map(|(name, id)| {
            let name = name
                .strip_prefix(NAMESPACE)
                .unwrap_or_else(|| panic!("potion type {name} outside {NAMESPACE}"));
            let id = id
                .as_i64()
                .and_then(|id| i16::try_from(id).ok())
                .unwrap_or_else(|| panic!("potion type {name}: id {id} is not an i16"));
            (name, id)
        })
        .collect();
    // The table was solved from what can be brewed, and the potion of decay cannot. Its value
    // is the one BDS lets a player drink wither II of (`docs/quirks/bds.md`, Items / effects),
    // its name the one the fletcher's trades use.
    assert!(rows.iter().all(|&(_, id)| id != 36));
    rows.push(("wither", 36));
    rows.sort_unstable();
    let rows = rows.iter().map(|(name, id)| {
        let id = Literal::i16_unsuffixed(*id);
        quote!((#name, #id))
    });
    let tokens = quote! {
        /// Bare potion type names and their data values, sorted by name.
        pub(super) const POTION_TYPES: &[(&str, i16)] = &[#(#rows,)*];
    };
    let file: syn::File = syn::parse2(tokens).expect("generated potion Rust");
    std::fs::write(
        out_dir.join("potion_types.rs"),
        prettyplease::unparse(&file),
    )
    .expect("writing the potion types");
}
