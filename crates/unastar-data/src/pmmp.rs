//! Vendored PMMP/BedrockData JSON inputs normalized by Unastar.
//!
//! These raw blobs are kept in `unastar-data` so server runtime crates consume
//! gameplay data through one ownership boundary instead of embedding external
//! source files directly.

/// PMMP/BedrockData required item runtime IDs.
pub const REQUIRED_ITEM_LIST_JSON: &str =
    include_str!("../data/upstream/pmmp/required_item_list.json");
