#[path = "../../src/runtime/schema.rs"]
mod schema;
pub use schema::*;
use std::collections::HashMap;
use std::path::Path;

/// Parse all density functions from a directory
pub fn parse_all(
    dir: &Path,
) -> Result<HashMap<String, DensityFunctionArg>, Box<dyn std::error::Error>> {
    let mut functions = HashMap::new();

    for entry in walkdir::WalkDir::new(dir) {
        let entry = entry?;
        if entry.path().extension().is_some_and(|e| e == "json") {
            let rel_path = entry.path().strip_prefix(dir)?;
            let name = rel_path
                .with_extension("")
                .to_string_lossy()
                .replace('\\', "/");

            let content = std::fs::read_to_string(entry.path())?;
            let def: DensityFunctionArg = serde_json::from_str(&content)
                .map_err(|error| format!("{}: {error}", entry.path().display()))?;
            functions.insert(format!("minecraft:{name}"), def);
        }
    }

    Ok(functions)
}
