//! The committed BDS 1.26.51 capture fixtures (`captures/1.26.51`) are the
//! packets the manifests (or, for probe runs, their file names) describe, and
//! Valentine decodes and re-encodes each of them byte for byte, in the layout protocol
//! 2259 gives the same packet (`bedrock-recordings`).

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use valentine::bedrock::version::v1_26_70::{McpePacketArgs, McpePacketData};

/// The fixtures `bedrock-recordings` has no 2259 layout for, by path. Every other one has to
/// round-trip.
const WITHOUT_A_REWRITE: [&str; 4] = [
    "member/join/00043-CameraPresetsPacket.bin",
    "protocol/open-rows/host/23869-ClientboundUpdateSoundDataPacket.bin",
    "protocol/relay-first/guest/sent/04435-ServerboundDataStorePacket.bin",
    "protocol/relay/guest/sent/01622-ServerboundDataStorePacket.bin",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("captures/1.26.51")
}

fn manifest(session: &str) -> HashMap<String, serde_json::Value> {
    let text = std::fs::read_to_string(root().join(session).join("manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(manifest["protocol_version"], 2193);
    assert_eq!(manifest["server_version"], "1.26.51");
    manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| (entry["path"].as_str().unwrap().to_owned(), entry.clone()))
        .collect()
}

fn framed(bytes: &[u8]) -> bytes::Bytes {
    let mut out = Vec::with_capacity(bytes.len() + 5);
    let mut length = bytes.len() as u32;
    while length >= 0x80 {
        out.push(length as u8 | 0x80);
        length >>= 7;
    }
    out.push(length as u8);
    out.extend_from_slice(bytes);
    out.into()
}

fn bins(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            bins(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "bin") {
            out.push(path);
        }
    }
}

#[test]
fn committed_fixtures_match_manifests_and_round_trip() {
    let manifests: HashMap<&str, _> = ["member", "operator", "spawns"]
        .into_iter()
        .map(|session| (session, manifest(session)))
        .collect();
    let mut files = Vec::new();
    bins(&root(), &mut files);
    assert!(files.len() > 150, "only {} fixtures", files.len());
    let mut without = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(root())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let (session, inner) = relative.split_once('/').unwrap();
        let bytes = std::fs::read(&path).unwrap();
        // The reference sessions have manifests; the probe runs beside them
        // (`roster/`, `protocol/`) name each packet `<seq>-<Packet>.bin`.
        let packet = match manifests.get(session) {
            Some(manifest) => {
                let entry = &manifest[inner];
                assert_eq!(
                    entry["sha256"],
                    hex::encode(Sha256::digest(&bytes)),
                    "{relative} differs from its manifest entry"
                );
                entry["packet"].as_str().unwrap().to_owned()
            }
            None => {
                let stem = path.file_stem().unwrap().to_string_lossy();
                stem.split_once('-').unwrap().1.to_owned()
            }
        };

        // What the same packet is in the version Valentine speaks.
        let current = match bedrock_recordings::upgrade(&bytes) {
            Ok(current) => framed(&current),
            Err(bedrock_recordings::UpgradeError::Unsupported(_)) => {
                without.push(relative);
                continue;
            }
            Err(error) => panic!("{relative}: {error}"),
        };
        let (header, data) =
            McpePacketData::decode_inner_bytes(&mut current.clone(), McpePacketArgs)
                .unwrap_or_else(|error| panic!("{relative}: {error:?}"));
        let debug = format!("{data:?}");
        let name = debug.split('(').next().unwrap();
        assert_eq!(name, packet, "{relative}");
        let mut encoded = bytes::BytesMut::new();
        data.encode_inner_bytes_mut(&mut encoded, header.from_subclient, header.to_subclient)
            .unwrap();
        assert_eq!(
            &encoded[..],
            &current[..],
            "{relative} re-encodes differently"
        );
    }
    without.sort();
    assert_eq!(without, WITHOUT_A_REWRITE);
}

/// What BDS 1.26.71 sends a joining player, as it sent it: the proof of the layouts of
/// protocol 2259, which the recordings of 1.26.51 cannot give.
///
/// The `Wire conformance` workflow runs this in place of protocolgen's comparison with
/// gophertunnel, whose pin (1.26.60, protocol 2225) cannot check 2259. Known gap until it
/// can: only packets that were recorded are proven, no layout beyond them.
#[test]
fn packets_of_1_26_71_round_trip() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("captures/1.26.71");
    let mut files = Vec::new();
    bins(&root, &mut files);
    assert!(files.len() > 150, "only {} fixtures", files.len());
    let mut wrong = Vec::new();
    for path in files {
        let recorded = framed(&std::fs::read(&path).unwrap());
        let decoded = McpePacketData::decode_inner_bytes(&mut recorded.clone(), McpePacketArgs);
        let (header, data) = match decoded {
            Ok(decoded) => decoded,
            Err(error) => {
                wrong.push(format!("{}: {error:?}", path.display()));
                continue;
            }
        };
        let mut encoded = bytes::BytesMut::new();
        data.encode_inner_bytes_mut(&mut encoded, header.from_subclient, header.to_subclient)
            .unwrap();
        if encoded[..] != recorded[..] {
            wrong.push(format!("{}: re-encodes differently", path.display()));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_summonable_identifier_has_an_add_actor_snapshot() {
    let text = std::fs::read_to_string(root().join("operator/manifest.json")).unwrap();
    let manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    let summons = manifest["summons"].as_array().unwrap();
    assert!(summons.len() > 100);
    for summon in summons {
        let identifier = summon["identifier"].as_str().unwrap();
        assert!(!summon["seq"].is_null(), "{identifier} has no AddActor");
        let name = identifier.trim_start_matches("minecraft:");
        assert!(
            root().join(format!("operator/summons/{name}.bin")).exists(),
            "{identifier} snapshot is not committed"
        );
    }
}
