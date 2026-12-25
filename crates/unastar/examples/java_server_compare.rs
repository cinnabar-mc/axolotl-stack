//! Compares tables of the official Java server with the Java-style generator and writes what
//! each chunk shows, for `tools/java-worldgen` to choose the committed chunks from.
//!
//! `java_server_compare <table.json.gz>... ` writes `<table>.outcomes.json` beside each;
//! a table of structure starts gets `<table>.starts.json`. Needs `java-worldgen`; with
//! `worldgen-coverage` each chunk also names the generator entries that wrote into it.

#[path = "../tests/java_server/mod.rs"]
mod java_server;

use java_server::{Starts, Table, compare, compare_starts, load};

fn main() {
    for path in std::env::args().skip(1) {
        let file = std::path::Path::new(&path);
        let began = std::time::Instant::now();
        if path.contains("starts") {
            let table: Starts = load(file);
            assert_eq!(table.version, unastar_noise::java_blocks::JAVA_VERSION);
            let found: Vec<_> = table.worlds.iter().map(compare_starts).collect();
            let text = serde_json::to_string(&found).unwrap();
            std::fs::write(format!("{path}.starts.json"), text).unwrap();
        } else {
            let table: Table = load(file);
            let found: Vec<_> = table.worlds.iter().map(|w| compare(&table, w)).collect();
            let chunks = found.iter().flatten().count();
            let exact = found.iter().flatten().filter(|o| o.blocks == 0).count();
            println!("{path}: {exact} of {chunks} chunks have Java's blocks");
            let text = serde_json::to_string(&found).unwrap();
            std::fs::write(format!("{path}.outcomes.json"), text).unwrap();
        }
        println!("{path}: {:.1} s", began.elapsed().as_secs_f32());
    }
}
