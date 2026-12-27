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
    let Some(name) = component.strip_prefix("minecraft:") else {
        return property_default(component, field);
    };
    Some(match (name, field) {
        ("burns_in_daylight", "protection_slot") => "slot.armor.head".into(),
        ("projectile", "potion_effect") => (-1).into(),
        ("projectile", "gravity") => 0.05.into(),
        ("projectile", "inertia") => 0.99.into(),
        ("projectile", "liquid_inertia") => 0.6.into(),
        ("projectile", "power") => 1.3.into(),
        ("projectile", "on_fire_time") => 5.into(),
        ("projectile", "isolated_physics" | "shoot_target") => true.into(),
        ("projectile", "particle") => "iconcrack".into(),
        ("projectile", "splash_range") => 4.into(),
        ("behavior.avoid_block", "avoid_block_sound")
        | ("behavior.avoid_mob_type", "avoid_mob_sound") => "undefined".into(),
        ("behavior.avoid_block" | "behavior.avoid_mob_type", "sound_interval") => json!([3, 8]),
        ("behavior.avoid_block", "target_selection_method") => "nearest".into(),
        (
            "behavior.avoid_block",
            "tick_interval" | "sprint_speed_modifier" | "walk_speed_modifier",
        ) => 1.into(),
        ("behavior.avoid_mob_type", "avoid_target_xz") => 16.into(),
        ("behavior.avoid_mob_type", "avoid_target_y" | "sprint_distance") => 7.into(),
        ("behavior.avoid_mob_type", "max_dist") => 3.into(),
        ("behavior.avoid_mob_type", "max_flee") => 10.into(),
        ("behavior.avoid_mob_type", "probability_per_strength") => 1.into(),
        ("behavior.avoid_mob_type", "river_speed_multiplier") => 0.75.into(),
        (
            "behavior.float_wander",
            "float_wander_has_move_control" | "use_home_position_restriction",
        ) => true.into(),
        ("behavior.float_wander", "surface_xz_dist" | "surface_y_dist") => 8.into(),
        ("behavior.swim_up_for_breath", "material_type") => "water".into(),
        ("behavior.swim_up_for_breath", "search_height") => 16.into(),
        ("behavior.swim_up_for_breath", "search_radius") => 4.into(),
        ("behavior.swim_up_for_breath", "speed_mod") => 1.4.into(),
        ("behavior.dragonflaming", "smoke_color") => "#DC00EF".into(),
        ("behavior.dragonflaming", "smoke_radius") => 5.into(),
        ("behavior.dragonflaming", "smoke_time" | "cooldown_time") => 10.into(),
        ("behavior.dragonflaming", "ground_flame_count") => 4.into(),
        ("behavior.dragonflaming", "roar_time") => 2.into(),
        ("behavior.dragonflaming", "flame_time") => 0.5.into(),
        ("behavior.lay_egg", "egg_type") => "minecraft:turtle_egg".into(),
        ("behavior.lay_egg", "target_blocks") => json!(["minecraft:sand"]),
        ("behavior.lay_egg", "target_materials_above_block") => json!(["air"]),
        ("behavior.lay_egg", "lay_egg_sound") => "lay_egg".into(),
        ("behavior.lay_egg", "use_default_animation") => true.into(),
        ("behavior.lay_egg", "goal_radius") => 0.5.into(),
        ("behavior.lay_egg", "lay_seconds") => 10.into(),
        ("behavior.lay_egg", "search_height") => 1.into(),
        ("physics", "has_collision" | "has_gravity")
        | ("behavior.follow_owner", "can_teleport")
        | ("behavior.leap_at_target", "must_be_on_ground") => true.into(),
        ("collision_box", "width") => 0.6.into(),
        ("collision_box", "height") => 1.8.into(),
        ("jump.static", "jump_power") => 0.42.into(),
        ("insomnia", "days_until_insomnia") => 3.into(),
        ("behavior.float", "chance_per_tick_to_float") => 0.8.into(),
        ("behavior.random_stroll", "interval") => 120.into(),
        ("behavior.random_stroll" | "behavior.float_wander", "xz_dist") => 10.into(),
        ("behavior.random_stroll" | "behavior.float_wander", "y_dist") => 7.into(),
        ("behavior.look_at_player", "look_distance") => 8.into(),
        ("behavior.look_at_player", "angle_of_view_horizontal" | "angle_of_view_vertical") => {
            360.into()
        }
        ("behavior.look_at_player" | "behavior.random_look_around", "probability") => 0.02.into(),
        ("behavior.look_at_player", "look_time") => json!({"min":2,"max":4}),
        ("behavior.random_look_around", "look_time") => json!({"min":20,"max":40}),
        ("behavior.melee_attack", "reach_multiplier") => 2.into(),
        ("behavior.melee_box_attack", "horizontal_reach") => 0.8.into(),
        ("behavior.ranged_attack", "ranged_fov") => 90.into(),
        ("behavior.nearest_attackable_target", "must_see_forget_duration") => 3.into(),
        ("behavior.nearest_attackable_target", "target_invisible_multiplier") => 0.7.into(),
        ("behavior.nearest_attackable_target", "target_sneak_visibility_multiplier") => 0.8.into(),
        ("behavior.nearest_attackable_target", "scan_interval") => 10.into(),
        ("behavior.nearest_attackable_target", "target_acquisition_probability") => 1.into(),
        ("behavior.nearest_attackable_target", "target_search_height") => (-1).into(),
        ("behavior.avoid_mob_type", "walk_speed_multiplier" | "sprint_speed_multiplier") => {
            1.into()
        }
        ("behavior.ocelotattack", "walk_speed_multiplier") => 0.8.into(),
        ("behavior.ocelotattack", "sprint_speed_multiplier") => 1.33.into(),
        (name, "speed_multiplier") if name.starts_with("behavior.") => match name {
            "behavior.fertilize_farm_block"
            | "behavior.harvest_farm_block"
            | "behavior.move_outdoors"
            | "behavior.take_flower"
            | "behavior.work"
            | "behavior.work_composter" => 0.5.into(),
            "behavior.move_indoors" => 0.8.into(),
            "behavior.slime_float" => 1.2.into(),
            "behavior.swim_with_entity" => 1.5.into(),
            _ => 1.into(),
        },
        ("behavior.slime_attack", "x_max_rotation" | "y_max_rotation") => 10.into(),
        ("behavior.guardian_attack", "x_max_rotation" | "y_max_head_rotation") => 90.into(),
        (
            "behavior.delayed_attack"
            | "behavior.melee_attack"
            | "behavior.melee_box_attack"
            | "behavior.ocelotattack"
            | "behavior.ranged_attack"
            | "behavior.stomp_attack"
            | "behavior.use_kinetic_weapon",
            "x_max_rotation" | "y_max_head_rotation",
        ) => 30.into(),
        ("behavior.melee_attack" | "behavior.melee_box_attack", field) => match field {
            "cooldown_time" => 1.into(),
            "melee_fov" => 90.into(),
            "min_path_time" => 0.2.into(),
            "max_path_time" => 0.55.into(),
            "path_inner_boundary" => 16.into(),
            "path_outer_boundary" => 32.into(),
            "inner_boundary_time_increase" => 0.25.into(),
            "outer_boundary_time_increase" => 0.5.into(),
            "path_fail_time_increase" => 0.75.into(),
            _ => return None,
        },
        _ => return None,
    })
}

/// Nested types have schema pointers instead of component identifiers.
fn property_default(path: &str, pointer: &str) -> Option<Value> {
    let ty = path.rsplit_once('/')?.1.strip_suffix(".json")?;
    let field = pointer
        .strip_prefix("/properties/")?
        .strip_suffix("/default")?;
    Some(match (ty, field) {
        ("MobDescriptor", "max_dist") => 16.into(),
        ("MobDescriptor", "max_flee") => 10.into(),
        ("MobDescriptor", "max_height") => (-1).into(),
        ("MobDescriptor", "must_see_forget_duration") => 3.into(),
        ("MobDescriptor", "sprint_speed_multiplier" | "walk_speed_multiplier") => 1.into(),
        (
            "ImpactDamageSubcomponentDefinition",
            "destroy_on_hit_requires_damage" | "set_last_hurt_requires_damage",
        ) => true.into(),
        ("ImpactDamageSubcomponentDefinition", "max_critical_damage") => i32::MAX.into(),
        ("ParticleOnHitSubcomponentDefinition", "num_particles") => 1.into(),
        ("SpawnAoECloudSubcomponentDefinition", "affect_owner") => true.into(),
        ("SpawnAoECloudSubcomponentDefinition", "particle") => "mobspellambient".into(),
        ("SpawnAoECloudSubcomponentDefinition", "potion" | "radius_on_use")
        | ("ThrownPotionEffectSubcomponentDefinition", "effect") => (-1).into(),
        ("Spawn Herd", "min_size" | "max_size") | ("Spawn SpawnAboveBlockFilter", "distance") => {
            1.into()
        }
        ("Spawn BrightnessFilter", "max") => 15.into(),
        ("Spawn DistanceFilter" | "Spawn HeightFilter", "min") => 24.into(),
        ("Spawn DistanceFilter" | "Spawn HeightFilter", "max") => 128.into(),
        ("Spawn DifficultyFilter", "max") => "hard".into(),
        ("Spawn DelayFilter", "spawn_chance") => 100.into(),
        ("Spawn DensityLimit", "surface" | "underground") | ("Spawn WorldAgeFilter", "max") => {
            (-1).into()
        }
        ("Spawn PlayerInVillageFilter", "village_border_tolerance") => 10.into(),
        _ => return None,
    })
}

#[test]
fn behavior_movement_defaults_match_the_installed_schemas() {
    if !test_pack() {
        return;
    }
    for (name, fields) in &data().schema.defaults {
        if !name.starts_with("minecraft:behavior.") {
            continue;
        }
        for (field, value) in fields {
            if !matches!(
                field.as_str(),
                "speed_multiplier"
                    | "walk_speed_multiplier"
                    | "sprint_speed_multiplier"
                    | "x_max_rotation"
                    | "y_max_head_rotation"
            ) {
                continue;
            }
            let fallback = engine_default(name, field).and_then(|v| v.as_f64());
            assert_eq!(
                fallback.map(|v| v as f32),
                value.as_f64().map(|v| v as f32),
                "{name}.{field}"
            );
        }
    }
}
