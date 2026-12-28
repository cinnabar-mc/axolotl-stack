use super::*;
use crate::structures::KEEP_LAYER;
use serde_json::json;
use std::fs;
use unastar_packs::packs::PackStack;
use unastar_packs::zip::{Builder, Limits};
use zuri_nbt::{NBTTag, encoding::LittleEndian, tag::Compound};

const TEMPLATE: &str = "behavior_packs/vanilla/structures/demo/marker.mcstructure";
const FEATURE: &str = "definitions/features/marker.json";
const RULE: &str = "definitions/feature_rules/marker.json";
const BIOME: &str = "definitions/biomes/probe.json";

/// One block with an untouched second layer.
fn template() -> Vec<u8> {
    template_with_metadata(false)
}

fn template_with_metadata(extended: bool) -> Vec<u8> {
    let ints = |values: &[i32]| {
        NBTTag::List(
            values
                .iter()
                .copied()
                .map(|v| NBTTag::Int(v.into()))
                .collect::<Vec<_>>()
                .into(),
        )
    };
    let block = Compound::builder()
        .with_string("name", "test:marker")
        .build();
    let entries = Compound::builder()
        .with_list("block_palette", vec![NBTTag::Compound(block)])
        .build();
    let palette = Compound::builder()
        .with_compound("default", entries)
        .build();
    let structure = Compound::builder()
        .with_list("block_indices", vec![ints(&[0]), ints(&[-1])])
        .with_compound("palette", palette)
        .build();
    let mut root = Compound::builder();
    if extended {
        root = root.with_int("extra", 1);
    }
    let root = root
        .with_int("format_version", 1)
        .with("size", ints(&[1, 1, 1]))
        .with_compound("structure", structure)
        .build();
    let mut bytes = Vec::new();
    NBTTag::Compound(root)
        .write(&mut bytes, LittleEndian)
        .unwrap();
    bytes
}

/// Synthetic server data, including a template feature and a biome filter.
fn fixture() -> BTreeMap<&'static str, Vec<u8>> {
    let json = |value| serde_json::to_vec(&value).unwrap();
    BTreeMap::from([
        (TEMPLATE, template()),
        (
            FEATURE,
            json(json!({"minecraft:structure_template_feature":{
                "description":{"identifier":"test:place"},"structure_name":"demo:marker"
            }})),
        ),
        (
            RULE,
            json(json!({"minecraft:feature_rules":{
                "description":{"identifier":"test:rule","places_feature":"test:place"},
                "conditions":{"placement_pass":"surface_pass","minecraft:biome_filter":{"test":"has_biome_tag","value":"test"}},
                "distribution":{"iterations":1,"x":3,"z":4,"y":"query.heightmap(v.worldx, v.worldz)"}
            }})),
        ),
        (
            BIOME,
            json(json!({"minecraft:biome":{
                "description":{"identifier":"test:probe"},
                "components":{
                    "minecraft:tags":{"tags":["overworld","test"]},
                    "minecraft:climate":{"temperature":0.25,"downfall":0.4},
                    "minecraft:surface_builder":{"builder":{
                        "type":"minecraft:overworld","top_material":"test:marker","mid_material":"test:marker",
                        "foundation_material":"test:marker","sea_material":"test:air","sea_floor_material":"test:marker","sea_floor_depth":2
                    }}
                }
            }})),
        ),
    ])
}

/// Preserve the same relative names and bytes in both input layouts.
fn write(root: &Path, files: &BTreeMap<&str, Vec<u8>>, zip: bool) {
    let mut archive = Builder::new(Limits::default());
    for (name, bytes) in files {
        if zip {
            archive.add(name, bytes).unwrap();
        } else {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }
    if zip {
        fs::write(root, archive.finish()).unwrap();
    }
}

/// Registry order disambiguates a real state zero from a keep-layer action.
fn read(root: &Path) -> Result<Worldgen> {
    let palette = BlockPalette::from_parts(
        ["test:air", "test:marker"]
            .map(|name| (name.to_owned(), BTreeMap::new()))
            .into(),
        BTreeMap::new(),
    )?;
    load(
        root,
        palette,
        &BTreeMap::from([("test:probe".to_owned(), 12)]),
    )
}

#[test]
fn both_distributions_match_the_build_parsers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("bedrock-server-1.26.51.1");
    let mut files = fixture();
    write(&root, &files, false);
    let stack = PackStack::open(&root).unwrap();
    let reference = read(&root).unwrap();
    let palette = &reference.model.palette;
    let ids = BTreeMap::from([("test:probe".to_owned(), 12)]);
    let biome = Biome::parse(
        &stack.resolve(Family::Biomes).unwrap()["test:probe"],
        palette,
        &ids,
    )
    .unwrap();
    let rule =
        FeatureRule::parse(&stack.resolve(Family::FeatureRules).unwrap()["test:rule"]).unwrap();
    let feature = Feature::parse(&stack.resolve(Family::Features).unwrap()["test:place"]).unwrap();
    let structures = StructureData::load(
        &stack,
        palette,
        &BTreeMap::from([(feature.identifier.clone(), feature.clone())]),
    )
    .unwrap();
    let expected = &structures.templates[0];
    assert_eq!(expected.palette[0].primary, [1; 4]);
    assert_eq!(expected.palette[0].secondary, [KEEP_LAYER; 4]);
    for (version, build) in [("1.26.51.1", 1), ("1.26.70.3", 3)] {
        files.insert(
            "version.json",
            serde_json::to_vec(&json!({"version":version})).unwrap(),
        );
        for zip in [false, true] {
            let input = dir.path().join(if zip { "dist.zip" } else { "dist" });
            write(&input, &files, zip);
            let data = read(&input).unwrap();
            let v = data.version.unwrap();
            assert_eq!(v.build, Some(build));
            assert_eq!(v, Version::parse(version).unwrap());
            let m = data.model;
            assert_eq!(m.biomes[0].surface, biome.surface);
            assert_eq!(m.biomes[0].id, biome.id);
            assert_eq!(m.features["test:place"].body, feature.body);
            let actual = &m.rules["test:rule"];
            assert_eq!(actual.scatter, rule.scatter);
            assert_eq!(actual.pass, rule.pass);
            assert_eq!(m.rules_for(&m.biomes[0], rule.pass).len(), 1);
            let template =
                &m.structures.templates[m.structures.named_template("demo:marker").unwrap()];
            assert_eq!(template.cells, expected.cells);
            assert_eq!(template.palette, expected.palette);
        }
    }
}

#[test]
fn new_pack_overrides_and_extra_fields_are_tolerated() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = fixture();
    let mut value: serde_json::Value = serde_json::from_slice(&files[BIOME]).unwrap();
    let components = &mut value["minecraft:biome"]["components"];
    components["future:component"] = json!({});
    components["minecraft:climate"]["temperature"] = json!(0.75);
    components["minecraft:surface_builder"]["builder"]["extra"] = json!(1);
    let archive = brarchive::encode(&[brarchive::Entry {
        name: "probe.json".into(),
        data: serde_json::to_vec(&value).unwrap(),
    }]);
    files.insert(
        "behavior_packs/vanilla_1.26.70/__brarchive/biomes.brarchive",
        archive,
    );
    files.insert(
        "behavior_packs/vanilla/structures/standalone.mcstructure",
        template_with_metadata(true),
    );
    let mut value: serde_json::Value = serde_json::from_slice(&files[RULE]).unwrap();
    let rule = &mut value["minecraft:feature_rules"];
    rule["conditions"]["extra"] = json!(true);
    rule["conditions"]["minecraft:biome_filter"]["extra"] = json!(true);
    rule["distribution"]["x"] = json!({"extent":[0,16],"extra":"accepted"});
    rule["distribution"]["scatter_chance"] = json!({"numerator":1,"denominator":2,"extra":3});
    files.insert(RULE, serde_json::to_vec(&value).unwrap());
    write(dir.path(), &files, false);
    let data = read(dir.path()).unwrap();
    assert_eq!(data.version.unwrap().release, [1, 26, 70]);
    assert_eq!(data.model.biomes[0].temperature, 0.75);
    assert!(
        data.model
            .structures
            .template_index
            .contains_key("standalone")
    );
}

#[test]
fn cyclic_features_are_rejected_before_placement() {
    let dir = tempfile::tempdir().unwrap();
    let mut files = fixture();
    files.insert(
        FEATURE,
        serde_json::to_vec(&json!({"minecraft:aggregate_feature":{
            "description":{"identifier":"test:place"},"features":["test:place","test:place"]
        }}))
        .unwrap(),
    );
    write(dir.path(), &files, false);
    assert!(matches!(read(dir.path()),Err(e) if e.to_string().contains("cyclic")));
}

#[test]
fn corrupt_members_never_publish_partial_tables() {
    let dir = tempfile::tempdir().unwrap();
    for name in [BIOME, RULE, FEATURE, TEMPLATE] {
        for zip in [false, true] {
            let root = dir.path().join(if zip { "bad.zip" } else { "bad" });
            let mut files = fixture();
            files.insert(name, vec![1, 2, 3]);
            write(&root, &files, zip);
            assert!(read(&root).is_err(), "{name}");
        }
    }
    let mut files = fixture();
    files.get_mut(TEMPLATE).unwrap().push(0);
    write(dir.path(), &files, false);
    assert!(read(dir.path()).is_err());
}

#[test]
fn rejects_expansion_and_unsafe_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unsafe.zip");
    let mut files = fixture();
    files.insert(FEATURE, vec![0; MAX_ENTRY as usize + 1]);
    write(&path, &files, true);
    assert!(read(&path).is_err());
    write(dir.path(), &files, false);
    assert!(read(dir.path()).is_err());
    for bad in [b"../evil", b"..\\evil", b"/x/evil", b"C:/evil"] {
        let mut files = fixture();
        files.insert("ok/evil", vec![0]);
        write(&path, &files, true);
        let mut bytes = fs::read(&path).unwrap();
        while let Some(index) = bytes.windows(7).position(|s| s == b"ok/evil") {
            bytes[index..index + 7].copy_from_slice(bad);
        }
        fs::write(&path, bytes).unwrap();
        assert!(read(&path).is_err());
        assert!(!dir.path().join("evil").exists());
    }
}

#[cfg(unix)]
#[test]
fn refuses_directory_links() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &fixture(), false);
    std::os::unix::fs::symlink(dir.path(), dir.path().join("definitions/features/loop")).unwrap();
    assert!(read(dir.path()).is_err());
}
