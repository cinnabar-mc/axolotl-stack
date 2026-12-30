//! The register against the code, the documents and itself. That an entry does
//! what it says is tested where the code is (`server/game/blocks.rs`,
//! `entity/player_life/tests/protection.rs`).

use std::path::{Path, PathBuf};

use super::page::repository;
use super::register::{Exploit, Record, State};
use super::{Exception, GameplayConfig, Protection, Tier};

const fn exception(exploit: Exploit, allowed: bool) -> Exception {
    Exception { exploit, allowed }
}

#[test]
fn names_are_unique_and_read_back() {
    for exploit in Exploit::ALL {
        let entry = exploit.entry();
        let block = format!("block:{}", entry.name);
        assert_eq!(
            block.parse::<Exception>(),
            Ok(exception(exploit, false)),
            "another entry has the name too"
        );
        assert_eq!(exception(exploit, false).to_string(), block);
        assert!(
            entry
                .name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
            "{block}"
        );
        assert!(entry.tolerance.is_none_or(|t| t.forgiven_every > 0));
    }
}

/// A stricter tier closes everything a looser one does, and the default one
/// opens nothing.
#[test]
fn tiers_only_get_stricter() {
    for exploit in Exploit::ALL {
        let [vanilla, standard, competitive] =
            Tier::ALL.map(|tier| Protection::of_tier(tier).allows(exploit));
        assert!(
            vanilla >= standard && standard >= competitive,
            "{exploit:?}"
        );
        // Unless it is what BDS does and nothing closes yet.
        if exploit.entry().state != State::NotBuilt {
            assert!(!Protection::default().allows(exploit), "{exploit:?}");
        }
    }
}

/// An exception changes its entry in every tier and no other one; what has no
/// switch stays closed even if the parser were wrong.
#[test]
fn an_exception_changes_its_entry_only() {
    for tier in Tier::ALL {
        let base = Protection::of_tier(tier);
        for exploit in Exploit::ALL {
            for allowed in [true, false] {
                let changed = base.with([exception(exploit, allowed)]);
                let has_switch = exploit.entry().state != State::AlwaysClosed;
                assert_eq!(changed.allows(exploit), allowed && has_switch);
                for other in Exploit::ALL.into_iter().filter(|other| *other != exploit) {
                    assert_eq!(changed.allows(other), base.allows(other));
                }
            }
        }
    }
}

/// What the tests about rights and limits call the loosest protection is what
/// a file can ask for at most.
#[test]
fn no_file_opens_more_than_the_loosest_protection() {
    let config = GameplayConfig {
        protection: Tier::Vanilla,
        exceptions: Exploit::ALL
            .into_iter()
            .filter_map(|exploit| format!("allow:{}", exploit.entry().name).parse().ok())
            .collect(),
        ..GameplayConfig::default()
    };
    assert_eq!(config.resolve(), Protection::loosest());
    for exploit in Exploit::ALL {
        assert_eq!(
            Protection::loosest().allows(exploit),
            exploit.entry().state != State::AlwaysClosed,
            "{exploit:?}"
        );
    }
}

/// The evidence of every entry is where it says.
#[test]
fn records_exist() {
    let docs = repository().join("docs");
    let read = |path: &str| std::fs::read_to_string(docs.join(path)).unwrap();
    let questions = read("research/technical-behaviours-to-confirm.md");
    for exploit in Exploit::ALL {
        let entry = exploit.entry();
        let found = match entry.record {
            Record::Question(id) => questions
                .lines()
                .any(|line| line.starts_with(&format!("| {id} |"))),
            Record::Parity { domain, row } => read(&format!("parity/{domain}.toml"))
                .lines()
                .any(|line| line.starts_with(&format!("\"{row}\" = "))),
        };
        assert!(found, "{}: no {:?}", entry.name, entry.record);
        // Nothing is built, and no dupe claimed, from a question.
        if matches!(entry.record, Record::Question(_)) {
            assert_eq!(entry.state, State::NotBuilt, "{}", entry.name);
            assert_eq!(entry.measured, None, "{}", entry.name);
        }
    }
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|kind| kind == "rs") {
            found.push(path);
        }
    }
}

/// The crate's code outside this module and outside tests, by path with `/`.
fn code() -> Vec<(String, String)> {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut paths = Vec::new();
    sources(&src, &mut paths);
    paths
        .into_iter()
        .filter_map(|path| {
            let name = path
                .strip_prefix(&src)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let test = name.contains("/tests/")
                || name.ends_with("tests.rs")
                || name.starts_with("protection/");
            let text = std::fs::read_to_string(&path).unwrap();
            // A file's test module is its last item.
            let end = text.find("\nmod tests {").unwrap_or(text.len());
            (!test).then(|| (name, text[..end].to_owned()))
        })
        .collect()
}

/// Whether `text` has `word` with no letter after it.
fn names(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(at, _)| {
        !text[at + word.len()..].starts_with(|next: char| next.is_ascii_alphanumeric())
    })
}

/// Every entry that is built is asked or counted by some code, and no other. (That
/// the code names only entries is the compiler's work: there is no name in it,
/// only [`Exploit`].)
#[test]
fn the_code_uses_exactly_the_built_entries() {
    let code = code();
    for exploit in Exploit::ALL {
        let variant = format!("Exploit::{exploit:?}");
        let users: Vec<&str> = code
            .iter()
            .filter(|(_, text)| {
                text.lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .any(|line| names(line, &variant))
            })
            .map(|(name, _)| name.as_str())
            .collect();
        let entry = exploit.entry();
        assert_eq!(
            !users.is_empty(),
            entry.state == State::Switch || entry.tolerance.is_some(),
            "{variant} is {:?}, and used in {users:?}",
            exploit.entry().state
        );
    }
}

/// The distances in the code that players meet: the entry that a check of the
/// client with it belongs to, or `None` where it checks no client.
const DISTANCES: &[(&str, &str, Option<Exploit>)] = &[
    (
        "entity/mob/constants.rs",
        "MELEE_REACH",
        Some(Exploit::DistantHits),
    ),
    (
        "entity/player_life/constants.rs",
        "FALL_ACCIDENT_DISTANCE",
        None,
    ),
    ("entity/player_life/motion.rs", "MOVING_DISTANCE_SQ", None),
    (
        "entity/player_life/pvp.rs",
        "CLAIM_TOLERANCE",
        Some(Exploit::DistantHits),
    ),
    (
        "entity/player_life/pvp.rs",
        "CREATIVE_REACH",
        Some(Exploit::DistantHits),
    ),
    (
        "entity/player_life/pvp.rs",
        "SURVIVAL_REACH",
        Some(Exploit::DistantHits),
    ),
    ("entity/player_life/respawn.rs", "TOLERANCE", None),
    ("entity/player_life/sleep.rs", "MONSTER_REACH", None),
    (
        "entity/player_life/sleep.rs",
        "REACH",
        Some(Exploit::DistantUse),
    ),
    // Where a rider is saved, not what a client may reach.
    ("entity/riding/mod.rs", "SAVED_GROUND_REACH", None),
    (
        "server/game/blocks.rs",
        "BLOCK_REACH",
        Some(Exploit::DistantBlocks),
    ),
    (
        "server/game/blocks.rs",
        "CREATIVE_BLOCK_REACH",
        Some(Exploit::DistantBlocks),
    ),
    ("server/game/boots.rs", "FROST_REACH", None),
    ("server/game/containers/actors.rs", "ITEM_REACH", None),
    (
        "server/game/containers/crafter.rs",
        "SWITCH_REACH",
        Some(Exploit::DistantUse),
    ),
    (
        "server/game/inventory/actor_pick.rs",
        "PICK_REACH",
        Some(Exploit::DistantUse),
    ),
    (
        "server/game/inventory/actor_pick.rs",
        "SURVIVAL_PICK_REACH",
        Some(Exploit::DistantUse),
    ),
    (
        "server/game/inventory/pick.rs",
        "CREATIVE_PICK_DISTANCE",
        Some(Exploit::DistantUse),
    ),
    (
        "server/game/inventory/pick.rs",
        "PICK_DISTANCE",
        Some(Exploit::DistantUse),
    ),
    (
        "server/game/item_use/fishing.rs",
        "MAX_OWNER_DISTANCE",
        None,
    ),
    ("server/game/item_use/fishing.rs", "PLAYER_REACH", None),
    ("server/game/item_use/fishing.rs", "SPLASH_DISTANCE", None),
    ("server/game/items.rs", "PICKUP_REACH", None),
    ("server/game/maps/draw.rs", "REACH", None),
    ("server/game/nature/farmland.rs", "TOLERANCE", None),
    ("server/game/nature/sponge.rs", "REACH", None),
    ("server/game/nature/sulfur.rs", "GAS_REACH", None),
    ("server/game/placing.rs", "FEATURE_REACH", None),
    ("server/game/placing.rs", "JIGSAW_REACH", None),
    ("server/game/power/beacon.rs", "REACH", None),
    ("server/game/power/conduit.rs", "ATTACK_REACH", None),
    ("server/game/power/conduit.rs", "REACH", None),
    // How far a part of a circuit reads, not what a client may reach.
    ("server/game/redstone/parts.rs", "REACH", None),
    ("server/game/sculk/catalyst.rs", "REACH", None),
    ("server/game/utility/beehive.rs", "SMOKE_REACH", None),
    (
        "server/game/utility/mod.rs",
        "READING_REACH",
        Some(Exploit::DistantUse),
    ),
    ("server/game/utility/vault.rs", "PARTICLES_REACH", None),
];

/// A new check of a distance has to name its entry here. It finds constants by
/// their names, so one written as a bare number is still the reviewer's to see.
#[test]
fn every_distance_has_an_entry_or_checks_no_client() {
    let places = [
        "server/",
        "entity/player_life/",
        "entity/riding/",
        "entity/mob/interaction/",
    ];
    let mut found = Vec::new();
    for (file, text) in code() {
        for line in text.lines() {
            let Some((before, rest)) = line.split_once("const ") else {
                continue;
            };
            let name = rest.split(':').next().unwrap_or_default();
            let distance = ["REACH", "TOLERANCE", "DISTANCE"]
                .iter()
                .any(|word| name.contains(word));
            let declared = before.trim().is_empty() || before.trim_start().starts_with("pub");
            let met = places.iter().any(|place| file.starts_with(place)) || name == "MELEE_REACH";
            if distance && declared && met {
                found.push((file.clone(), name.to_owned()));
            }
        }
    }
    found.sort();
    let known: Vec<_> = DISTANCES
        .iter()
        .map(|(file, name, _)| ((*file).to_owned(), (*name).to_owned()))
        .collect();
    assert_eq!(found, known);
    for exploit in DISTANCES.iter().filter_map(|(_, _, exploit)| *exploit) {
        assert_ne!(exploit.entry().state, State::NotBuilt);
    }
}

/// Decision 0111: no tier gives rights, and none lifts what protects the
/// server. The code that decides those never asks the register, so there is
/// nothing a setting could change.
#[test]
fn rights_and_limits_do_not_know_the_register() {
    let guards = [
        // Decoding, queues, floods, memory and sizes.
        "network/",
        // Logins and accounts.
        "server/connect.rs",
        // Operators, permissions, and what they may run.
        "command/mod.rs",
        "command/context.rs",
        "command/schema.rs",
        "command/exec/op.rs",
        "server/game/client_packets/permissions.rs",
        "server/game/commands.rs",
        // Which packets are read at all.
        "server/game/packets.rs",
    ];
    let code = code();
    for guard in guards {
        let files: Vec<_> = code
            .iter()
            .filter(|(name, _)| name.starts_with(guard))
            .collect();
        assert!(!files.is_empty(), "{guard} moved: name its new place here");
        for (name, text) in files {
            for word in ["protection::", "Protection", "Exploit"] {
                assert!(!text.contains(word), "{name} asks the register ({word})");
            }
        }
    }
    // The relays' budget only reports to it.
    let (_, relays) = code
        .iter()
        .find(|(name, _)| name == "server/game/client_packets/limits.rs")
        .unwrap();
    assert!(!relays.contains("allows("));
}
