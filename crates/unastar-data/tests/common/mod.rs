/// The parity comparisons need the full pinned sample pack.
pub fn samples() -> bool {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/vanilla_bp");
    if !path.join("behavior_pack").is_dir() {
        eprintln!("missing fixture: bedrock-samples at {}", path.display());
        return false;
    }
    unastar_data::runtime::install(Some(&path)).expect("pinned sample pack");
    true
}
