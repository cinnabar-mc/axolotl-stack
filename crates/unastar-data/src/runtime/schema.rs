//! Read optional schema metadata as data. References never open additional files.
use super::*;

pub(super) fn schemas(root: Option<&Path>) -> Result<Documents> {
    let mut schemas = Documents::new();
    let Some(root) = root else { return Ok(schemas) };
    let dir = root.join("metadata/json_schemas");
    let mut left = TOTAL_LIMIT;
    let mut remaining = ENTRY_LIMIT;
    for family in ["server/entity", "server/spawn", "client_server/common"] {
        let family_dir = dir.join(family);
        for (version, kind) in
            entries(root, &family_dir, &mut remaining).map_err(|e| e.to_string())?
        {
            if !kind.is_dir() || version.ends_with("beta") {
                continue;
            }
            for (path, kind) in
                entries(root, &version, &mut remaining).map_err(|e| e.to_string())?
            {
                if !kind.is_file() || path.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                let key = family
                    .strip_prefix("server/")
                    .unwrap_or("../client_server/common");
                let name = format!(
                    "{key}/{}",
                    path.strip_prefix(&family_dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                );
                let Some(bytes) = read_optional(root, &path, FILE_LIMIT.min(left))? else {
                    continue;
                };
                left -= bytes.len() as u64;
                let doc = unastar_packs::json::parse(&name, &bytes).map_err(|e| e.to_string())?;
                schemas.insert(name, doc);
            }
        }
    }
    Ok(schemas)
}

/// Register the compiled component vocabulary even on BDS installs without metadata.
pub(super) fn parser(schemas: &Documents) -> Result<ActorParser<'static>> {
    let mut registries = registries(schemas).map(|(_, v)| Ok(v.clone())).peekable();
    let mut parser = if registries.peek().is_none() {
        ActorParser::from_schema(
            FilterRegistry::vanilla(),
            serde_json::json!({
                "x-format-version":"1.26.50","properties":{},
                "entity_fields":["description","components","component_groups","events","upgrades"]
            }),
        )
    } else {
        ActorParser::from_schemas(FilterRegistry::vanilla(), registries)
    }
    .map_err(|e| e.to_string())?;
    for component in ActorComponent::ALL {
        parser.register_component(component.name());
    }
    let [a, b, c] = parser.schema_version();
    if let Some(doc) = schemas.get(&format!("entity/{a}.{b}.{c}/ActorDocument.json")) {
        parser
            .register_document_schema(doc.clone())
            .map_err(|e| e.to_string())?;
    }
    Ok(parser)
}

fn registries(schemas: &Documents) -> impl Iterator<Item = (&String, &Value)> {
    schemas
        .iter()
        .filter(|(name, _)| name.ends_with("/Entity component definitions.json"))
}

/// Follow a relative schema reference within the already bounded in-memory set.
fn resolve<'a>(
    schemas: &'a Documents,
    mut path: &'a str,
    mut value: &'a Value,
) -> Result<(&'a str, &'a Value)> {
    for _ in 0..32 {
        let Some(reference) = value["$ref"].as_str() else {
            return Ok((path, value));
        };
        let (file, ptr) = reference.split_once('#').unwrap_or((reference, ""));
        let mut pieces: Vec<&str> = path.split('/').collect();
        if !file.is_empty() {
            pieces.pop();
            for part in file.split('/') {
                match part {
                    "." => {}
                    ".." => {
                        if pieces.is_empty() {
                            pieces.push("..");
                        } else {
                            pieces.pop();
                        }
                    }
                    _ => pieces.push(part),
                }
            }
        }
        let name = pieces.join("/").replace("%20", " ");
        let Some((key, doc)) = schemas.get_key_value(&name) else {
            return Err(format!("{path}: missing schema {reference}"));
        };
        path = key;
        value = doc
            .pointer(&ptr.replace("%20", " "))
            .ok_or_else(|| format!("{path}: invalid pointer {ptr}"))?;
    }
    Err(format!("{path}: cyclic or deep schema reference"))
}

/// Choose the latest stable declaration of each component.
pub(super) fn defaults(schemas: &Documents) -> Result<BTreeMap<String, Documents>> {
    let mut rows = BTreeMap::new();
    let mut versions: Vec<_> = registries(schemas).collect();
    versions.sort_by_key(|(_, doc)| doc["x-format-version"].as_str().and_then(vanilla_version));
    for (path, doc) in versions {
        for (name, entry) in doc["properties"].as_object().into_iter().flatten() {
            let (path, body) = resolve(schemas, path, entry)?;
            let mut fields = Documents::new();
            for (key, field) in body["properties"].as_object().into_iter().flatten() {
                let source = if field.get("default").is_some() {
                    field
                } else {
                    resolve(schemas, path, field)?.1
                };
                if let Some(value) = source.get("default") {
                    fields.insert(key.clone(), value.clone());
                }
            }
            rows.insert(name.clone(), fields);
        }
    }
    Ok(rows)
}

fn vanilla_version(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|n| n.parse().ok()).collect()
}

pub(crate) struct Schema {
    pub(super) schemas: Documents,
    pub(crate) defaults: BTreeMap<String, Documents>,
}

thread_local! {
    // Serde default functions receive no decoder context.
    static CHECKING: std::cell::RefCell<Option<Arc<Schema>>> = const { std::cell::RefCell::new(None) };
}

/// Resolve defaults against an unpublished candidate for the duration of validation.
pub(super) fn with_schema<T>(schema: &Arc<Schema>, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Arc<Schema>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            CHECKING.set(self.0.take());
        }
    }
    let _reset = Reset(CHECKING.replace(Some(schema.clone())));
    f()
}

pub(crate) fn schema_default<T: serde::de::DeserializeOwned + Default>(key: &str) -> T {
    let Some((name, field)) = key.split_once('#') else {
        return T::default();
    };
    let checking = CHECKING.with_borrow(Clone::clone);
    let schema = checking.as_deref().unwrap_or_else(|| &data().schema);
    let value = if name.starts_with("minecraft:") {
        schema.defaults.get(name).and_then(|row| row.get(field))
    } else {
        schema.schemas.get(name).and_then(|doc| doc.pointer(field))
    };
    value
        .and_then(|v| T::deserialize(v).ok())
        .or_else(|| T::deserialize(engine_default(name, field)?).ok())
        .unwrap_or_default()
}

/// BDS installs omit the authoring schemas. Preserve physical and AI behaviour there.
fn engine_default(component: &str, field: &str) -> Option<Value> {
    use serde_json::json;
    if component.starts_with("spawn/") {
        let rule = component
            .rsplit_once('/')?
            .1
            .strip_prefix("Spawn ")?
            .strip_suffix(".json")?;
        let property = field
            .strip_prefix("/properties/")?
            .strip_suffix("/default")?;
        return Some(match (rule, property) {
            ("Herd", "min_size" | "max_size") | ("SpawnAboveBlockFilter", "distance") => 1.into(),
            ("BrightnessFilter", "max") => 15.into(),
            ("DistanceFilter" | "HeightFilter", "min") => 24.into(),
            ("DistanceFilter" | "HeightFilter", "max") => 128.into(),
            ("DifficultyFilter", "max") => "hard".into(),
            ("DelayFilter", "spawn_chance") => 100.into(),
            ("DensityLimit", "surface" | "underground") | ("WorldAgeFilter", "max") => (-1).into(),
            ("PlayerInVillageFilter", "village_border_tolerance") => 10.into(),
            _ => return None,
        });
    }
    Some(match (component.strip_prefix("minecraft:")?, field) {
        ("physics", "has_collision" | "has_gravity")
        | ("behavior.follow_owner", "can_teleport")
        | ("behavior.leap_at_target", "must_be_on_ground") => true.into(),
        ("collision_box", "width") => 0.6.into(),
        ("collision_box", "height") => 1.8.into(),
        ("jump.static", "jump_power") => 0.42.into(),
        ("insomnia", "days_until_insomnia") => 3.into(),
        ("behavior.float", "chance_per_tick_to_float") => 0.8.into(),
        ("behavior.random_stroll", "interval") => 120.into(),
        ("behavior.random_stroll", "xz_dist") => 10.into(),
        ("behavior.random_stroll", "y_dist") => 7.into(),
        ("behavior.look_at_player", "look_distance") => 8.into(),
        ("behavior.look_at_player", "angle_of_view_horizontal" | "angle_of_view_vertical") => {
            360.into()
        }
        ("behavior.look_at_player" | "behavior.random_look_around", "probability") => 0.02.into(),
        ("behavior.look_at_player", "look_time") => json!({"min":2,"max":4}),
        ("behavior.random_look_around", "look_time") => json!({"min":20,"max":40}),
        ("behavior.melee_attack", "reach_multiplier") => 2.into(),
        ("behavior.melee_attack", "cooldown_time") => 1.into(),
        ("behavior.melee_attack" | "behavior.ranged_attack", "melee_fov" | "ranged_fov") => {
            90.into()
        }
        ("behavior.nearest_attackable_target", "scan_interval") => 10.into(),
        ("behavior.nearest_attackable_target", "target_acquisition_probability") => 1.into(),
        ("behavior.nearest_attackable_target", "target_search_height") => (-1).into(),
        (name, "speed_multiplier" | "walk_speed_multiplier" | "sprint_speed_multiplier")
            if name.starts_with("behavior.") =>
        {
            1.into()
        }
        (name, "x_max_rotation" | "y_max_head_rotation") if name.starts_with("behavior.") => {
            30.into()
        }
        _ => return None,
    })
}
