//! Optional, headerless join payloads from the server's base data directory.
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{LazyLock, Mutex, OnceLock};

use jolyne::valentine::types::{
    SharedTypesv121120CameraAimAssistPresetDefinition, TrimMaterial, TrimPattern,
};
use jolyne::valentine::{
    CameraAimAssistPresetsPacket, CameraPresetsPacket, JigsawStructureDataPacket, TrimDataPacket,
    VoxelShapesPacket, types::SharedTypesv12650CameraPreset,
};
use serde_json::Value;
use unastar_data::recipes::{Ingredient, PackRecipe, RecipeKind};
use unastar_data::runtime;
use unastar_packs::nbt::{Tag, encode_network_fields};
use valentine::bedrock::codec::{BedrockCodec, Nbt};

use super::content::Checked;
use crate::registry::cameras::{DEFAULT_AIM, PRESETS};

const PAYLOAD_LIMIT: u64 = 4 << 20;
static JOIN: OnceLock<JoinData> = OnceLock::new();

struct JoinData {
    jigsaw: JigsawStructureDataPacket,
    shapes: VoxelShapesPacket,
    cameras: CameraPresetsPacket,
    aim: CameraAimAssistPresetsPacket,
    trims: TrimDataPacket,
    checked: Mutex<Option<Checked>>,
}

impl Default for JoinData {
    fn default() -> Self {
        let mut cameras = CameraPresetsPacket::default();
        cameras.camera_presets.presets = PRESETS
            .into_iter()
            .map(|name| SharedTypesv12650CameraPreset {
                name: name.into(),
                ..Default::default()
            })
            .collect();
        Self {
            jigsaw: jolyne::world::empty_jigsaw_structures(),
            shapes: Default::default(),
            cameras,
            // Camera commands and add-ons reference this preset even on an empty server.
            aim: CameraAimAssistPresetsPacket {
                camera_aim_assist_categories: vec![
                    SharedTypesv121120CameraAimAssistPresetDefinition {
                        identifier: DEFAULT_AIM.into(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            trims: Default::default(),
            checked: Default::default(),
        }
    }
}

impl JoinData {
    fn load(root: &Path, recipes: &[PackRecipe]) -> Result<Self, String> {
        let mut data = Self::default();
        if let Some(jigsaw) =
            packet::<JigsawStructureDataPacket>(root, "jigsaw_structure_data.nbt")?
        {
            use unastar_packs::nbt::{Encoding, read_compound};
            let doc = read_compound(
                "jigsaw_structure_data.nbt",
                &jigsaw.jigsaw_structure_data_tag.0,
                Encoding::NetworkLittleEndian,
            )
            .map_err(|e| e.to_string())?;
            for key in runtime::STRUCTURE_LISTS {
                if doc.get(key).and_then(Tag::as_list).is_none() {
                    return Err(format!("jigsaw_structure_data.nbt: missing list {key}"));
                }
            }
            data.jigsaw = jigsaw;
        } else {
            let structures = runtime::structures(root)?;
            if structures.values().any(|entries| !entries.is_empty()) {
                let fields = structures
                    .into_iter()
                    .map(|(name, rows)| {
                        let tags = rows.iter().map(tag).collect::<Result<Vec<_>, _>>()?;
                        Ok((name, Tag::List(tags)))
                    })
                    .collect::<Result<_, String>>()?;
                let mut bytes = vec![10, 0];
                bytes.extend(encode_network_fields(&fields).map_err(|e| format!("worldgen: {e}"))?);
                bytes.push(0);
                if bytes.len() as u64 > PAYLOAD_LIMIT {
                    return Err("worldgen: jigsaw packet exceeds size limit".into());
                }
                data.jigsaw.jigsaw_structure_data_tag = Nbt(bytes.into());
            }
        }
        if let Some(shapes) = packet(root, "voxel_shapes.bin")? {
            data.shapes = shapes
        }
        if let Some(cameras) = packet::<CameraPresetsPacket>(root, "camera_presets.bin")? {
            let names = cameras
                .camera_presets
                .presets
                .iter()
                .map(|preset| &*preset.name);
            if !names.eq(PRESETS) {
                return Err("camera_presets.bin: unexpected camera order".into());
            }
            data.cameras = cameras;
        }
        if let Some(aim) = packet(root, "camera_aim_assist_presets.bin")? {
            data.aim = aim
        }
        if let Some(trims) = packet::<TrimDataPacket>(root, "trim_data.bin")? {
            for item in trims
                .trim_material_list
                .iter()
                .map(|m| &m.item_name)
                .chain(trims.trim_pattern_list.iter().map(|p| &p.item_name))
            {
                if !unastar_data::items::vanilla()
                    .iter()
                    .any(|known| known.identifier == **item)
                {
                    return Err(format!("trim_data.bin: unknown item {item}"));
                }
            }
            data.trims = trims;
        } else {
            data.trims = recipe_trims(recipes);
        }
        Ok(data)
    }
}

/// Expand the smithing recipes against the native item tags shared with crafting.
fn recipe_trims(recipes: &[PackRecipe]) -> TrimDataPacket {
    fn expand(ingredient: &Ingredient, names: &mut BTreeSet<&'static str>) {
        match ingredient {
            Ingredient::Item { name, .. } => {
                names.extend(
                    unastar_data::items::vanilla()
                        .iter()
                        .filter(|item| item.identifier == *name)
                        .map(|item| item.identifier.as_str()),
                );
            }
            Ingredient::Tag { tag, .. } => {
                names.extend(
                    unastar_data::items::vanilla()
                        .iter()
                        .filter(|item| item.tags.contains(tag))
                        .map(|item| item.identifier.as_str()),
                );
            }
        }
    }
    let mut patterns = BTreeSet::new();
    let mut materials = BTreeSet::new();
    for recipe in recipes {
        if let RecipeKind::SmithingTrim {
            template, addition, ..
        } = &recipe.kind
        {
            expand(template, &mut patterns);
            expand(addition, &mut materials);
        }
    }
    let trim_pattern_list = patterns
        .into_iter()
        .filter_map(|name| {
            let id = name
                .strip_prefix("minecraft:")?
                .strip_suffix("_armor_trim_smithing_template")?;
            Some(TrimPattern {
                item_name: name.into(),
                pattern_id: id.into(),
            })
        })
        .collect();
    let trim_material_list = materials
        .into_iter()
        .filter_map(|name| {
            let item = name.strip_prefix("minecraft:")?;
            let id = item.split('_').next()?;
            // Bedrock material formatting codes for the smithing preview.
            let code = match id {
                "quartz" => 'h',
                "iron" => 'i',
                "netherite" => 'j',
                "redstone" => 'm',
                "copper" => 'n',
                "gold" => 'p',
                "emerald" => 'q',
                "diamond" => 's',
                "lapis" => 't',
                "amethyst" => 'u',
                "resin" => 'v',
                _ => return None,
            };
            Some(TrimMaterial {
                item_name: name.into(),
                material_id: id.into(),
                color: format!("§{code}").into(),
            })
        })
        .collect();
    TrimDataPacket {
        trim_pattern_list,
        trim_material_list,
    }
}

/// Resolve optional overrides and require exactly one complete packet body.
fn packet<T: BedrockCodec<Args = ()>>(root: &Path, name: &str) -> Result<Option<T>, String> {
    for dir in ["join", "", "data/bds-1.26.71", "bds-1.26.71"] {
        let path = root.join(dir).join(name);
        let Some(bytes) = runtime::read_optional(root, &path, PAYLOAD_LIMIT)? else {
            continue;
        };
        let mut body = bytes.as_slice();
        let packet = T::decode(&mut body, ()).map_err(|e| format!("{}: {e:?}", path.display()))?;
        if !body.is_empty() {
            return Err(format!("{}: trailing packet bytes", path.display()));
        }
        return Ok(Some(packet));
    }
    Ok(None)
}

/// Convert the contents of a worldgen document, excluding its format envelope.
fn tag(value: &Value) -> Result<Tag, String> {
    Ok(match value {
        Value::Bool(v) => Tag::Byte(i8::from(*v)),
        Value::String(s) => Tag::String(s.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => Tag::Int(
            n.as_i64()
                .and_then(|n| n.try_into().ok())
                .ok_or("worldgen: integer out of range")?,
        ),
        Value::Number(n) => {
            let number = n.as_f64().ok_or("worldgen: expected number")? as f32;
            if !number.is_finite() {
                return Err("worldgen: float out of range".into());
            }
            Tag::Float(number)
        }
        Value::Array(list) => Tag::List(list.iter().map(tag).collect::<Result<_, _>>()?),
        Value::Object(map) => Tag::Compound(
            map.iter()
                .map(|(key, value)| Ok((key.clone(), tag(value)?)))
                .collect::<Result<_, String>>()?,
        ),
        Value::Null => return Err("worldgen: null is not an NBT value".into()),
    })
}

/// Install the shared content before a world or listener is created.
pub(crate) fn install(root: Option<&Path>) -> Result<(), String> {
    static INSTALL: Mutex<()> = Mutex::new(());
    let _guard = INSTALL
        .lock()
        .map_err(|_| "base data installation interrupted")?;
    if installed() {
        return runtime::install(root);
    }
    let data = runtime::install_checked(root, |base| {
        let Some(root) = root else {
            return Ok(JoinData::default());
        };
        let recipes = base.recipes()?;
        let data = JoinData::load(root, &recipes)?;
        let checked = super::content::validate_base(base, recipes, &data.trims)
            .map_err(|e| format!("base data at {}: {e}", root.display()))?;
        Ok(JoinData {
            checked: Mutex::new(Some(checked)),
            ..data
        })
    })?;
    JOIN.set(data)
        .map_err(|_| "join data already initialized".to_string())
}

pub(crate) fn installed() -> bool {
    JOIN.get().is_some()
}

/// The registries the installed base pack was checked with, once.
pub(super) fn take_checked() -> Option<Checked> {
    let checked = &JOIN.get()?.checked;
    checked.lock().unwrap_or_else(|e| e.into_inner()).take()
}

fn data() -> &'static JoinData {
    static EMPTY: LazyLock<JoinData> = LazyLock::new(JoinData::default);
    JOIN.get().unwrap_or_else(|| &EMPTY)
}
pub(crate) fn jigsaw_structures() -> JigsawStructureDataPacket {
    data().jigsaw.clone()
}
pub(crate) fn voxel_shapes() -> VoxelShapesPacket {
    data().shapes.clone()
}
pub(crate) fn camera_presets() -> CameraPresetsPacket {
    data().cameras.clone()
}
pub(crate) fn camera_aim_assist_presets() -> CameraAimAssistPresetsPacket {
    data().aim.clone()
}
pub(crate) fn trim_data() -> TrimDataPacket {
    static LIBRARY_TRIMS: LazyLock<TrimDataPacket> = LazyLock::new(|| {
        recipe_trims(&unastar_data::recipes::decode_vanilla().expect("validated recipes"))
    });
    JOIN.get()
        .map_or_else(|| LIBRARY_TRIMS.clone(), |data| data.trims.clone())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use unastar_packs::nbt::{Encoding, read_compound};

    fn encode<T: BedrockCodec>(packet: &T) -> Vec<u8> {
        let mut bytes = Vec::new();
        packet.encode(&mut bytes).unwrap();
        bytes
    }

    fn recorded(dir: &Path, source: &str, name: &str) -> Vec<u8> {
        let root =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../bds-extractor/captures/1.26.71/member");
        let bytes = fs::read(root.join(source)).unwrap();
        let start = bytes.iter().position(|byte| byte & 128 == 0).unwrap() + 1;
        fs::write(dir.join(name), &bytes[start..]).unwrap();
        bytes[start..].to_vec()
    }

    #[test]
    fn runtime_payloads_decode_exactly_and_reencode_identically() {
        let dir = tempfile::tempdir().unwrap();
        let jigsaw = recorded(
            dir.path(),
            "definitions/00014-JigsawStructureDataPacket.bin",
            "jigsaw_structure_data.nbt",
        );
        let shapes = recorded(
            dir.path(),
            "join/00015-VoxelShapesPacket.bin",
            "voxel_shapes.bin",
        );
        let data = JoinData::load(dir.path(), &[]).unwrap();
        assert_eq!(encode(&data.jigsaw), jigsaw);
        assert_eq!(encode(&data.shapes), shapes);
        assert!(!data.shapes.shapes.is_empty() && !data.shapes.name_map.is_empty());
    }

    fn record_cameras(root: &Path) -> (Vec<u8>, Vec<u8>) {
        let camera = recorded(
            root,
            "join/00044-CameraPresetsPacket.bin",
            "camera_presets.bin",
        );
        let aim = recorded(
            root,
            "join/00045-CameraAimAssistPresetsPacket.bin",
            "camera_aim_assist_presets.bin",
        );
        (camera, aim)
    }

    pub(crate) fn camera_fixture() -> (CameraPresetsPacket, CameraAimAssistPresetsPacket) {
        let dir = tempfile::tempdir().unwrap();
        record_cameras(dir.path());
        let data = JoinData::load(dir.path(), &[]).unwrap();
        (data.cameras, data.aim)
    }

    #[test]
    fn post_start_game_payloads_match_the_bds_join_capture() {
        let dir = tempfile::tempdir().unwrap();
        let (camera, aim) = record_cameras(dir.path());
        let trims = recorded(dir.path(), "join/00049-TrimDataPacket.bin", "trim_data.bin");
        let data = JoinData::load(dir.path(), &[]).unwrap();
        assert_eq!(encode(&data.cameras), camera);
        assert_eq!(encode(&data.aim), aim);
        assert_eq!(encode(&data.trims), trims);
        assert!(!data.trims.trim_material_list.is_empty());
    }

    #[test]
    fn missing_or_empty_still_sends_all_four_lists() {
        let dir = tempfile::tempdir().unwrap();
        for root in [dir.path().to_path_buf(), dir.path().join("missing")] {
            let data = JoinData::load(&root, &[]).unwrap();
            assert_eq!(data.jigsaw, jolyne::world::empty_jigsaw_structures());
            let packet = encode(&data.jigsaw);
            let root = read_compound("join", &packet, Encoding::NetworkLittleEndian).unwrap();
            assert_eq!(root.as_compound().unwrap().len(), 4);
            assert_eq!(data.shapes, VoxelShapesPacket::default());
            assert_eq!(data.trims, TrimDataPacket::default());
            assert_eq!(data.cameras.camera_presets.presets.len(), PRESETS.len());
            assert_eq!(
                &*data.aim.camera_aim_assist_categories[0].identifier,
                DEFAULT_AIM
            );
        }
    }

    #[test]
    fn runtime_worldgen_and_explicit_packet_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let structures = dir
            .path()
            .join("behavior_packs/vanilla/worldgen/structures");
        fs::create_dir_all(&structures).unwrap();
        fs::write(structures.join("probe.json"),r#"{"format_version":"1.26.0","minecraft:jigsaw":{"description":{"identifier":"fixture:probe"},"depth":5}}"#).unwrap();
        let bytes = encode(&JoinData::load(dir.path(), &[]).unwrap().jigsaw);
        let root = read_compound("join", &bytes, Encoding::NetworkLittleEndian).unwrap();
        assert_eq!(
            root.get("jigsaws").unwrap().as_list().unwrap()[0].get("depth"),
            Some(&Tag::Int(5))
        );
        let join = dir.path().join("join");
        fs::create_dir(&join).unwrap();
        fs::write(join.join("jigsaw_structure_data.nbt"), &bytes).unwrap();
        fs::remove_dir_all(structures).unwrap();
        let shapes = VoxelShapesPacket {
            custom_shape_count: 1,
            ..Default::default()
        };
        fs::write(join.join("voxel_shapes.bin"), encode(&shapes)).unwrap();
        let loaded = JoinData::load(dir.path(), &[]).unwrap();
        assert_eq!(encode(&loaded.jigsaw), bytes);
        assert_eq!(loaded.shapes, shapes);
    }

    #[test]
    fn smithing_tags_supply_trim_data_unless_the_packet_is_explicit() {
        let dir = tempfile::tempdir().unwrap();
        let recipe=unastar_data::recipes::parse_recipe_document("fixture",&serde_json::json!({
            "format_version":"1.20.0","minecraft:recipe_smithing_trim":{
                "description":{"identifier":"fixture:trim"}, "tags":["smithing_table"],
                "base":{"tag":"minecraft:trimmable_armors"},"template":{"tag":"minecraft:trim_templates"},
                "addition":{"tag":"minecraft:trim_materials"}
            }
        })).unwrap();
        let recipes = [recipe];
        let trims = JoinData::load(dir.path(), &recipes).unwrap().trims;
        assert!(!trims.trim_pattern_list.is_empty() && !trims.trim_material_list.is_empty());
        recorded(dir.path(), "join/00049-TrimDataPacket.bin", "trim_data.bin");
        let captured = JoinData::load(dir.path(), &recipes).unwrap().trims;
        assert_eq!(
            trims.trim_pattern_list.len(),
            captured.trim_pattern_list.len()
        );
        assert_eq!(
            trims.trim_material_list.len(),
            captured.trim_material_list.len()
        );
        for pattern in captured.trim_pattern_list {
            assert!(trims.trim_pattern_list.contains(&pattern), "{pattern:?}");
        }
        for material in captured.trim_material_list {
            assert!(trims.trim_material_list.contains(&material), "{material:?}");
        }
        fs::write(
            dir.path().join("trim_data.bin"),
            encode(&TrimDataPacket::default()),
        )
        .unwrap();
        assert_eq!(
            JoinData::load(dir.path(), &recipes).unwrap().trims,
            TrimDataPacket::default()
        );
    }

    #[cfg(unix)]
    #[test]
    fn join_directory_cannot_escape_the_pack() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("join")).unwrap();
        let error = JoinData::load(dir.path(), &[]).err().unwrap();
        assert!(
            error.contains("join") && error.contains("symlink"),
            "{error}"
        );
    }

    #[test]
    fn invalid_payloads_name_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jigsaw_structure_data.nbt");
        for body in [&[10, 0][..], &[10, 0, 0], &[10, 0, 0, 1], &[1, 0, 0]] {
            fs::write(&path, body).unwrap();
            assert!(
                JoinData::load(dir.path(), &[])
                    .err()
                    .unwrap()
                    .contains("jigsaw_structure_data.nbt")
            );
        }
        fs::File::create(path)
            .unwrap()
            .set_len(PAYLOAD_LIMIT + 1)
            .unwrap();
        assert!(
            JoinData::load(dir.path(), &[])
                .err()
                .unwrap()
                .contains("exceeds")
        );
    }
}
