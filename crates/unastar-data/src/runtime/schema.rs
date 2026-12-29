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

impl Schema {
    fn lookup(&self, name: &str, field: &str) -> Option<&Value> {
        if name.starts_with("minecraft:") {
            self.defaults.get(name)?.get(field)
        } else {
            self.schemas.get(name)?.pointer(field)
        }
    }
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
    schema
        .lookup(name, field)
        .and_then(|v| T::deserialize(v).ok())
        .or_else(|| T::deserialize(engine_default(name, field)?).ok())
        .unwrap_or_default()
}

/// BDS installations lack the authoring schemas. Keep only the defaults used by the bindings.
fn engine_default(component: &str, field: &str) -> Option<Value> {
    use serde_json::json;
    let Some(name) = component.strip_prefix("minecraft:") else {
        return property_default(component, field);
    };
    if let Some(goal) = name.strip_prefix("behavior.") {
        return behavior_default(goal, field);
    }
    Some(match (name, field) {
        ("admire_item", "duration") => 10.into(),
        ("admire_item" | "barter", "cooldown_after_being_attacked") => 10.into(),
        ("anger_level", "anger_decrement_interval") => 1.into(),
        ("anger_level", "angry_boost") => 20.into(),
        ("anger_level", "angry_threshold") => 80.into(),
        ("anger_level", "max_anger") => 100.into(),
        ("anger_level", "remove_targets_below_angry_threshold") => true.into(),
        ("boss", "hud_range") => 55.into(),
        ("burns_in_daylight", "protection_slot") => "slot.armor.head".into(),
        ("collision_box", "height") => 1.8.into(),
        ("collision_box", "width") => 0.6.into(),
        ("damage_over_time", "damage_per_hurt") => 1.into(),
        ("exhaustion_values", "attack" | "damage") => 0.1.into(),
        ("exhaustion_values", "heal") => 6.into(),
        ("exhaustion_values", "jump") => 0.05.into(),
        ("exhaustion_values", "lunge") => 4.into(),
        ("exhaustion_values", "mine") => 0.005.into(),
        ("exhaustion_values", "sprint" | "swim") => 0.01.into(),
        ("exhaustion_values", "sprint_jump") => 0.2.into(),
        ("flocking", "cohesion_threshold" | "cohesion_weight" | "separation_weight") => 1.into(),
        ("flocking", "separation_threshold") => 2.into(),
        ("game_event_movement_tracking", "emit_move" | "emit_swim") => true.into(),
        ("grows_crop", "charges") => 10.into(),
        ("home", "restriction_type") => "none".into(),
        ("insomnia", "days_until_insomnia") => 3.into(),
        ("jump.dynamic", "fast_skip_data" | "regular_skip_data") => {
            json!({"animation_duration":1, "distance_scale":1, "height":0.1_f32, "jump_delay":30})
        }
        ("jump.static", "jump_power") => 0.42.into(),
        (
            "on_death" | "on_friendly_anger" | "on_hurt" | "on_hurt_by_player" | "on_ignite"
            | "on_start_landing" | "on_start_takeoff" | "on_target_acquired" | "on_target_escape"
            | "on_wake_with_owner",
            "target",
        ) => "self".into(),
        ("physics", "has_collision" | "has_gravity") => true.into(),
        ("preferred_path", "max_fall_blocks") => 3.into(),
        ("projectile", "anchor") => "origin".into(),
        ("projectile", "gravity") => 0.05.into(),
        ("projectile", "inertia") => 0.99.into(),
        ("projectile", "isolated_physics" | "shoot_target") => true.into(),
        ("projectile", "liquid_inertia") => 0.6.into(),
        ("projectile", "offset") => json!([0, 0, 0]),
        ("projectile", "on_fire_time") => 5.into(),
        ("projectile", "particle") => "iconcrack".into(),
        ("projectile", "potion_effect") => (-1).into(),
        ("projectile", "power") => 1.3.into(),
        ("projectile", "should_bounce") => "no".into(),
        ("projectile", "splash_range") => 4.into(),
        ("projectile", "spread_fire") => true.into(),
        ("scale_by_age", "end_scale" | "start_scale") => 1.into(),
        ("spawn_on_death", "additional_spawn_range") => json!({"max":0,"min":0}),
        ("spawn_on_death", "entity_to_spawn") => "self".into(),
        ("spawn_on_death", "inherit_parent_name") => true.into(),
        ("spawn_on_death", "spawn_amount") => 1.into(),
        ("spawn_on_death", "spawn_method") => "spawned".into(),
        ("tamemount", "attempt_temper_mod") => 5.into(),
        ("tamemount", "max_temper") => 100.into(),
        ("tick_world", "distance_to_players") => 128.into(),
        ("tick_world", "never_despawn") => true.into(),
        ("tick_world", "radius") => 2.into(),
        _ => return None,
    })
}

fn behavior_default(goal: &str, field: &str) -> Option<Value> {
    use serde_json::json;
    Some(match (goal, field) {
        ("admire_item", "sound_interval") => json!({"max":0,"min":0}),
        ("aquatic_charge_attack", "attack_reach") => 0.05.into(),
        ("aquatic_charge_attack", "charge_cooldown_time") => json!({"max":6,"min":2}),
        ("aquatic_charge_attack", "charge_overshoot_distance") => 1.5.into(),
        ("aquatic_charge_attack", "charge_speed") => 0.06.into(),
        ("aquatic_charge_attack", "knockback_force") => 2.into(),
        ("aquatic_charge_attack", "max_charge_distance") => 16.into(),
        ("avoid_block", "avoid_block_sound") => "undefined".into(),
        ("avoid_block", "sprint_speed_modifier" | "tick_interval" | "walk_speed_modifier") => {
            1.into()
        }
        ("avoid_block" | "avoid_mob_type", "sound_interval") => json!({"max":8,"min":3}),
        ("avoid_block" | "move_to_block", "target_selection_method") => "nearest".into(),
        ("avoid_mob_type", "avoid_mob_sound") => "undefined".into(),
        ("avoid_mob_type", "avoid_target_xz") => 16.into(),
        ("avoid_mob_type", "avoid_target_y" | "sprint_distance") => 7.into(),
        ("avoid_mob_type", "max_dist") => 3.into(),
        ("avoid_mob_type", "max_flee") => 10.into(),
        (
            "avoid_mob_type",
            "probability_per_strength" | "sprint_speed_multiplier" | "walk_speed_multiplier",
        ) => 1.into(),
        ("avoid_mob_type", "river_speed_multiplier") => 0.75.into(),
        (
            "beg"
            | "look_at_entity"
            | "look_at_player"
            | "look_at_target"
            | "look_at_trading_player",
            "look_distance",
        ) => 8.into(),
        (
            "beg"
            | "look_at_entity"
            | "look_at_player"
            | "look_at_target"
            | "look_at_trading_player",
            "look_time",
        ) => json!({"max":4,"min":2}),
        ("celebrate", "celebration_sound") => "celebrate".into(),
        ("celebrate", "jump_interval") => json!({"max":3.5,"min":1}),
        ("celebrate", "sound_interval") => json!({"max":7,"min":2}),
        ("celebrate" | "celebrate_survive", "duration") => 30.into(),
        ("celebrate_survive", "fireworks_interval") => json!({"max":20,"min":10}),
        ("charge_attack", "max_distance") => 3.into(),
        ("charge_attack", "min_distance") => 2.into(),
        ("charge_attack", "sound_event") => "charge".into(),
        ("charge_attack", "success_rate") => 0.1428.into(),
        ("circle_around_anchor", "angle_change") => 15.into(),
        ("circle_around_anchor", "height_above_target_range" | "height_offset_range") => {
            json!({"max":0,"min":0})
        }
        ("circle_around_anchor", "height_adjustment_chance") => 0.002857.into(),
        ("circle_around_anchor", "radius_adjustment_chance") => 0.004.into(),
        ("circle_around_anchor", "radius_change") => 1.into(),
        ("circle_around_anchor", "radius_range") => json!({"max":15,"min":5}),
        (
            "circle_around_anchor"
            | "drop_item_for"
            | "go_home"
            | "inspect_bookshelf"
            | "lay_egg"
            | "move_to_block"
            | "move_to_land"
            | "move_to_lava"
            | "move_to_liquid"
            | "move_to_water"
            | "pet_sleep_with_owner"
            | "pickup_items"
            | "raid_garden"
            | "share_items"
            | "stomp_turtle_egg",
            "goal_radius",
        ) => 0.5.into(),
        ("controlled_by_player", "fractional_rotation") => 0.5.into(),
        ("controlled_by_player", "fractional_rotation_limit") => 5.into(),
        ("controlled_by_player", "mount_speed_multiplier") => 1.into(),
        ("croak", "duration") => json!({"max":4.5,"min":4.5}),
        ("croak", "interval") => json!({"max":20,"min":10}),
        ("defend_trusted_target", "aggro_sound") => "undefined".into(),
        (
            "defend_trusted_target"
            | "defend_village_target"
            | "nearest_attackable_target"
            | "nearest_prioritized_attackable_target",
            "must_see_forget_duration",
        ) => 3.into(),
        ("defend_village_target", "attack_chance") => 0.05.into(),
        ("delayed_attack", "attack_duration") => 0.75.into(),
        ("delayed_attack", "hit_delay_pct") => 0.5.into(),
        ("delayed_attack", "reach_multiplier") => 1.5.into(),
        ("delayed_attack", "sound_event") => "attack.strong".into(),
        ("delayed_attack", "track_target") => true.into(),
        (
            "delayed_attack" | "melee_attack" | "melee_box_attack" | "ocelotattack"
            | "ranged_attack" | "stomp_attack" | "use_kinetic_weapon",
            "x_max_rotation" | "y_max_head_rotation",
        ) => 30.into(),
        (
            "delayed_attack" | "melee_attack" | "melee_box_attack" | "use_kinetic_weapon",
            "melee_fov",
        ) => 90.into(),
        ("dragonchargeplayer", "active_speed") => 3.into(),
        ("dragonchargeplayer", "continue_charge_threshold_time") => 0.5.into(),
        ("dragonchargeplayer" | "dragonstrafeplayer", "flight_speed") => 0.6.into(),
        ("dragonchargeplayer" | "dragonstrafeplayer", "target_zone") => json!({"max":150,"min":10}),
        ("dragonchargeplayer" | "dragonstrafeplayer", "turn_speed") => 0.7.into(),
        ("dragonflaming", "cooldown_time" | "smoke_time") => 10.into(),
        ("dragonflaming", "flame_time") => 0.5.into(),
        ("dragonflaming", "ground_flame_count") => 4.into(),
        ("dragonflaming", "roar_time") => 2.into(),
        ("dragonflaming", "smoke_color") => "#DC00EF".into(),
        ("dragonflaming", "smoke_radius") => 5.into(),
        ("dragonstrafeplayer", "active_speed") => 0.6.into(),
        ("dragonstrafeplayer", "fireball_range") => 64.into(),
        ("dragonstrafeplayer", "switch_direction_probability") => 0.125.into(),
        ("dragonstrafeplayer", "target_in_range_and_in_view_time") => 0.25.into(),
        ("dragonstrafeplayer", "view_angle") => 10.into(),
        ("drink_milk", "cooldown_seconds") => 5.into(),
        ("drop_item_for", "cooldown") => 0.25.into(),
        ("drop_item_for", "max_head_look_at_height") => 10.into(),
        ("drop_item_for", "minimum_teleport_distance") => 2.into(),
        ("drop_item_for", "offering_distance") => 1.into(),
        ("drop_item_for", "target_range") => json!([1, 1, 1]),
        ("drop_item_for", "teleport_offset") => json!([0, 1, 0]),
        ("drop_item_for", "time_of_day_range") => json!({"max":1,"min":0}),
        (
            "drop_item_for"
            | "fertilize_farm_block"
            | "harvest_farm_block"
            | "inspect_bookshelf"
            | "lay_egg"
            | "move_to_block"
            | "move_to_land"
            | "move_to_lava"
            | "move_to_liquid"
            | "move_to_water"
            | "pet_sleep_with_owner"
            | "pickup_items"
            | "raid_garden"
            | "stomp_turtle_egg",
            "search_height",
        ) => 1.into(),
        ("drop_item_for" | "sneeze", "drop_item_chance") => 1.into(),
        ("eat_block", "eat_and_replace_block_pairs") => {
            json!([
                {"eat_block":"grass","replace_block":"dirt"},
                {"eat_block":"short_grass","replace_block":"air"},
                {"eat_block":"fern","replace_block":"air"}
            ])
        }
        ("eat_block", "success_chance") => 0.02.into(),
        ("eat_block", "time_until_eat") => 1.8.into(),
        ("eat_mob", "eat_animation_time" | "pull_in_force" | "reach_mob_distance") => 1.into(),
        (
            "eat_mob"
            | "go_and_give_items_to_noteblock"
            | "go_and_give_items_to_owner"
            | "ram_attack",
            "run_speed",
        ) => 1.into(),
        ("emerge", "cooldown_time") => 0.5.into(),
        ("emerge", "duration") => 5.into(),
        ("explore_outskirts", "dist_from_boundary") => json!([5, 0, 5]),
        ("explore_outskirts", "explore_dist" | "next_xz") => 5.into(),
        ("explore_outskirts", "max_travel_time") => 60.into(),
        ("explore_outskirts", "min_dist_from_target") => 2.25.into(),
        ("explore_outskirts", "min_perimeter") => 1.into(),
        ("explore_outskirts", "min_wait_time" | "next_y") => 3.into(),
        ("explore_outskirts", "timer_ratio") => 2.into(),
        ("fertilize_farm_block", "max_fertilizer_usage" | "search_range") => 1.into(),
        ("fertilize_farm_block", "search_count") => 9.into(),
        ("fertilize_farm_block" | "harvest_farm_block", "search_cooldown_max_seconds") => 8.into(),
        (
            "fertilize_farm_block"
            | "harvest_farm_block"
            | "investigate_suspicious_location"
            | "move_to_village"
            | "random_search_and_dig"
            | "stroll_towards_village",
            "goal_radius",
        ) => 1.5.into(),
        (
            "fertilize_farm_block"
            | "harvest_farm_block"
            | "move_outdoors"
            | "take_flower"
            | "work"
            | "work_composter",
            "speed_multiplier",
        ) => 0.5.into(),
        ("find_mount", "max_failed_attempts") => 20.into(),
        ("find_mount", "mount_distance") => (-1).into(),
        (
            "find_underwater_treasure" | "follow_owner" | "stay_near_noteblock" | "swell",
            "stop_distance",
        ) => 2.into(),
        ("fire_at_target", "attack_cooldown") => 0.5.into(),
        ("fire_at_target", "max_head_rotation_x") => 30.into(),
        ("fire_at_target", "owner_anchor" | "target_anchor") => 2.into(),
        ("fire_at_target", "owner_offset") => json!([0, 0, 0]),
        ("fire_at_target", "post_shoot_delay") => 0.2.into(),
        ("fire_at_target", "pre_shoot_delay") => 0.75.into(),
        ("fire_at_target" | "move_to_block", "target_offset") => json!([0, 0, 0]),
        ("fire_at_target" | "offer_flower" | "take_flower", "max_head_rotation_y") => 30.into(),
        ("fire_at_target" | "ranged_attack", "attack_range") => json!({"max":0,"min":0}),
        ("fire_at_target" | "ranged_attack", "ranged_fov") => 90.into(),
        ("float", "chance_per_tick_to_float") => 0.8.into(),
        ("float_wander", "float_duration") => json!({"max":0,"min":0}),
        ("float_wander", "float_wander_has_move_control" | "use_home_position_restriction") => {
            true.into()
        }
        ("float_wander", "surface_xz_dist" | "surface_y_dist") => 8.into(),
        (
            "float_wander" | "random_breach" | "random_fly" | "random_hover" | "random_stroll"
            | "random_swim",
            "xz_dist",
        ) => 10.into(),
        (
            "float_wander" | "random_breach" | "random_fly" | "random_hover" | "random_stroll"
            | "random_swim",
            "y_dist",
        ) => 7.into(),
        ("follow_caravan", "entity_count") => 1.into(),
        ("follow_owner", "can_teleport") => true.into(),
        ("follow_owner", "max_distance") => 60.into(),
        ("follow_owner", "post_teleport_distance") => 3.into(),
        ("follow_owner" | "stay_near_noteblock" | "swell", "start_distance") => 10.into(),
        ("follow_target_leader", "search_cooldown") => 20.into(),
        ("go_and_give_items_to_noteblock", "reach_block_distance") => 3.into(),
        ("go_and_give_items_to_noteblock" | "go_and_give_items_to_owner", "throw_force") => {
            0.2.into()
        }
        ("go_and_give_items_to_noteblock" | "go_and_give_items_to_owner", "throw_sound") => {
            "charge".into()
        }
        ("go_and_give_items_to_noteblock" | "go_and_give_items_to_owner", "vertical_throw_mul") => {
            1.5.into()
        }
        ("go_and_give_items_to_noteblock" | "stay_near_noteblock", "listen_time") => 30.into(),
        ("go_and_give_items_to_owner", "reach_mob_distance") => 3.into(),
        ("go_home", "calculate_new_path_radius") => 2.into(),
        (
            "go_home" | "lay_down" | "random_breach" | "random_hover" | "random_stroll"
            | "random_swim" | "stomp_turtle_egg",
            "interval",
        ) => 120.into(),
        ("guardian_attack", "elder_extra_magic_damage" | "hard_mode_extra_magic_damage") => {
            2.into()
        }
        ("guardian_attack", "magic_damage") => 1.into(),
        ("guardian_attack", "min_distance") => 3.into(),
        ("guardian_attack", "sound_delay_time") => 0.5.into(),
        ("guardian_attack", "x_max_rotation" | "y_max_head_rotation") => 90.into(),
        ("harvest_farm_block", "max_seconds_before_search") => 1.into(),
        ("harvest_farm_block", "search_range") => 16.into(),
        ("harvest_farm_block", "seconds_until_new_task") => 0.5.into(),
        (
            "hide" | "knockback_roar" | "mingle" | "play_dead" | "skeleton_horse_trap" | "sniff",
            "duration",
        ) => 1.into(),
        ("hide" | "move_indoors" | "move_outdoors" | "sleep", "timeout_cooldown") => 8.into(),
        ("hold_ground", "min_radius") => 10.into(),
        (
            "inspect_bookshelf" | "move_outdoors" | "move_to_land" | "move_to_lava"
            | "move_to_liquid" | "move_to_water" | "stomp_turtle_egg",
            "search_count",
        ) => 10.into(),
        ("jump_around_target", "entity_bounding_box_scale") => 0.7.into(),
        ("jump_around_target", "jump_angles") => json!([40, 55, 60, 75, 80]),
        ("jump_around_target", "jump_cooldown_duration" | "prepare_jump_duration") => 0.5.into(),
        ("jump_around_target", "jump_cooldown_when_hurt_duration") => 0.1.into(),
        ("jump_around_target", "landing_distance_from_target") => json!({"max":8,"min":4}),
        ("jump_around_target", "landing_position_spread_degrees") => 90.into(),
        ("jump_around_target", "last_hurt_duration") => 2.into(),
        (
            "jump_around_target",
            "line_of_sight_obstruction_height_ignore" | "required_vertical_space",
        ) => 4.into(),
        ("jump_around_target", "max_jump_velocity") => 1.4.into(),
        ("jump_around_target", "snap_to_surface_block_range") => 10.into(),
        ("jump_around_target", "valid_distance_to_target") => json!({"max":20,"min":4}),
        ("jump_to_block", "max_velocity") => 1.5.into(),
        ("jump_to_block", "minimum_distance") => 2.into(),
        ("jump_to_block", "minimum_path_length") => 5.into(),
        ("jump_to_block", "preferred_blocks_chance") => 1.into(),
        ("jump_to_block", "scale_factor") => 0.7.into(),
        ("jump_to_block", "search_height") => 10.into(),
        ("jump_to_block", "search_width") => 8.into(),
        ("jump_to_block" | "ram_attack", "cooldown_range") => json!({"max":20,"min":10}),
        ("knockback_roar", "attack_time") => 0.5.into(),
        ("knockback_roar", "cooldown_time") => 0.1.into(),
        ("knockback_roar", "knockback_damage") => 6.into(),
        ("knockback_roar", "knockback_height_cap") => 0.4.into(),
        (
            "knockback_roar",
            "knockback_horizontal_strength" | "knockback_range" | "knockback_vertical_strength",
        ) => 4.into(),
        ("lay_down", "random_stop_interval") => 120.into(),
        ("lay_egg", "egg_type") => "minecraft:turtle_egg".into(),
        ("lay_egg", "lay_egg_sound") => "lay_egg".into(),
        ("lay_egg", "lay_seconds") => 10.into(),
        ("lay_egg", "target_blocks") => json!(["minecraft:sand"]),
        ("lay_egg", "target_materials_above_block") => json!(["air"]),
        ("lay_egg", "use_default_animation") => true.into(),
        ("leap_at_target", "must_be_on_ground") => true.into(),
        (
            "look_at_entity" | "look_at_player" | "look_at_target" | "look_at_trading_player",
            "angle_of_view_horizontal" | "angle_of_view_vertical",
        ) => 360.into(),
        (
            "look_at_entity"
            | "look_at_player"
            | "look_at_target"
            | "look_at_trading_player"
            | "random_look_around"
            | "random_look_around_and_sit"
            | "roll"
            | "sneeze",
            "probability",
        ) => 0.02.into(),
        (
            "melee_attack" | "melee_box_attack" | "ocelotattack" | "stomp_attack"
            | "use_kinetic_weapon",
            "cooldown_time",
        ) => 1.into(),
        ("melee_attack" | "ocelotattack" | "stomp_attack", "reach_multiplier") => 2.into(),
        ("melee_box_attack", "horizontal_reach") => 0.8.into(),
        ("mingle", "mingle_distance") => 2.into(),
        ("move_around_target", "destination_pos_spread_degrees") => 90.into(),
        ("move_around_target", "destination_position_range") => json!({"max":8,"min":4}),
        ("move_around_target", "height_difference_limit") => 10.into(),
        ("move_around_target", "horizontal_search_distance" | "vertical_search_distance") => {
            5.into()
        }
        ("move_around_target", "movement_speed") => 0.6.into(),
        ("move_indoors", "speed_multiplier") => 0.8.into(),
        ("move_outdoors", "goal_radius") => 2.into(),
        ("move_outdoors", "search_height") => 5.into(),
        ("move_outdoors", "search_range") => 15.into(),
        ("move_to_block", "tick_interval") => 20.into(),
        ("move_to_block" | "stroll_towards_village", "start_chance") => 1.into(),
        ("move_to_liquid", "material_type") => "any".into(),
        ("move_to_random_block", "block_distance") => 16.into(),
        ("move_to_village" | "stroll_towards_village", "cooldown_time") => 8.into(),
        ("nap", "mob_detect_dist" | "mob_detect_height") => 6.into(),
        ("nearest_attackable_target", "attack_interval") => json!({"max":0,"min":0}),
        ("nearest_attackable_target", "target_acquisition_probability") => 1.into(),
        ("nearest_attackable_target", "target_invisible_multiplier") => 0.7.into(),
        ("nearest_attackable_target", "target_sneak_visibility_multiplier") => 0.8.into(),
        (
            "nearest_attackable_target" | "nearest_prioritized_attackable_target",
            "scan_interval",
        ) => 10.into(),
        (
            "nearest_attackable_target" | "nearest_prioritized_attackable_target",
            "target_search_height",
        ) => (-1).into(),
        ("ocelotattack", "max_distance" | "max_sneak_range") => 15.into(),
        ("ocelotattack", "max_sprint_range") => 4.into(),
        ("ocelotattack", "sneak_speed_multiplier") => 0.6.into(),
        ("ocelotattack", "sprint_speed_multiplier") => 1.33.into(),
        ("ocelotattack", "walk_speed_multiplier") => 0.8.into(),
        ("offer_flower", "chance_to_start") => 0.000125.into(),
        ("offer_flower", "max_offer_flower_duration") => 20.into(),
        ("offer_flower" | "take_flower", "max_rotation_x") => 30.into(),
        ("offer_flower" | "take_flower", "search_area") => json!([6, 2, 6]),
        ("open_door", "close_door_after") => true.into(),
        ("pickup_items", "can_pickup_to_hand_or_equipment") => true.into(),
        ("pickup_items" | "share_items", "max_dist") => 1.into(),
        ("place_block" | "take_block", "affected_by_griefing_rule") => true.into(),
        ("place_block" | "take_block", "chance") => 1.into(),
        ("place_block" | "take_block", "xz_range") => json!({"max":2,"min":-2}),
        ("place_block" | "take_block", "y_range") => json!({"max":3,"min":0}),
        ("play", "chance_to_start") => 0.0025.into(),
        ("play", "follow_distance") => 2.into(),
        ("play", "friend_search_area") => json!([6, 3, 6]),
        ("play", "max_play_duration_seconds") => 50.into(),
        ("play", "random_pos_search_height") => 3.into(),
        ("play", "random_pos_search_range") => 16.into(),
        ("play_dead", "random_damage_range") => json!({"max":0,"min":0}),
        ("play_dead", "random_start_chance") => 1.into(),
        ("raid_garden", "eat_delay") => 2.into(),
        ("raid_garden", "full_delay") => 100.into(),
        ("raid_garden", "max_to_eat") => 6.into(),
        ("ram_attack", "baby_knockback_modifier") => 0.33333334.into(),
        ("ram_attack", "knockback_force") => 5.into(),
        ("ram_attack", "knockback_height") => 0.1.into(),
        ("ram_attack", "min_ram_distance") => 4.into(),
        ("ram_attack", "pre_ram_sound" | "ram_impact_sound") => "undefined".into(),
        ("ram_attack", "ram_distance") => 7.into(),
        ("ram_attack", "ram_speed") => 2.into(),
        ("random_fly", "can_land_on_trees") => true.into(),
        ("random_hover", "hover_height") => json!({"max":0,"min":0}),
        ("random_look_around", "look_time") => json!({"max":40,"min":20}),
        ("random_look_around" | "random_look_around_and_sit", "max_angle_of_view_horizontal") => {
            180.into()
        }
        ("random_look_around" | "random_look_around_and_sit", "min_angle_of_view_horizontal") => {
            (-180).into()
        }
        ("random_look_around_and_sit", "max_look_count") => 2.into(),
        ("random_look_around_and_sit", "max_look_time") => 40.into(),
        ("random_look_around_and_sit", "min_look_count") => 1.into(),
        ("random_look_around_and_sit", "min_look_time") => 20.into(),
        ("random_search_and_dig", "digging_duration_range") => json!({"max":10,"min":8}),
        ("random_search_and_dig", "find_valid_position_retries") => 5.into(),
        ("random_search_and_dig", "search_range_xz") => 10.into(),
        ("random_search_and_dig", "search_range_y") => 7.into(),
        ("random_search_and_dig", "target_dig_position_offset") => 2.25.into(),
        (
            "random_search_and_dig" | "timer_flag_1" | "timer_flag_2" | "timer_flag_3",
            "cooldown_range",
        ) => json!({"max":0,"min":0}),
        ("random_sitting", "cooldown") => 100.into(),
        ("random_sitting", "min_sit_time") => 10.into(),
        ("random_sitting", "start_chance") => 0.1.into(),
        ("random_sitting", "stop_chance") => 0.3.into(),
        ("random_swim", "avoid_surface") => true.into(),
        ("ranged_attack", "attack_interval") => json!({"max":-1,"min":-1}),
        ("ranged_attack", "burst_shots" | "target_in_sight_time") => 1.into(),
        ("ranged_attack", "in_range_movement_mode") => "hold_position".into(),
        ("sleep", "sleep_collider_height" | "sleep_collider_width" | "sleep_y_offset") => 1.into(),
        ("slime_attack", "grow_tired_cooldown_time") => 15.into(),
        ("slime_attack", "x_max_rotation" | "y_max_rotation") => 10.into(),
        ("slime_float", "jump_chance_percentage") => 0.8.into(),
        ("slime_float", "speed_multiplier") => 1.2.into(),
        ("slime_random_direction", "add_random_time_range") => 3.into(),
        ("slime_random_direction", "min_change_direction_time") => 2.into(),
        ("slime_random_direction", "turn_range") => 360.into(),
        ("snacking", "snacking_cooldown") => 7.5.into(),
        ("snacking", "snacking_cooldown_min") => 0.5.into(),
        ("snacking", "snacking_stop_chance") => 0.0016666667.into(),
        ("sneeze", "prepare_time") => 1.into(),
        ("sniff", "cooldown_range") => json!({"max":10,"min":3}),
        ("sniff", "sniffing_radius") => 5.into(),
        ("sniff", "suspicion_radius_horizontal" | "suspicion_radius_vertical") => 3.into(),
        ("sonic_boom", "attack_cooldown") => 5.into(),
        ("sonic_boom", "attack_damage") => 30.into(),
        ("sonic_boom", "attack_range_horizontal") => 15.into(),
        ("sonic_boom", "attack_range_vertical") => 20.into(),
        ("sonic_boom", "duration_until_attack_sound") => 1.7.into(),
        ("stalk_and_pounce_on_target", "interest_time" | "strike_dist" | "stuck_time") => 2.into(),
        ("stalk_and_pounce_on_target", "leap_dist") => 0.8.into(),
        ("stalk_and_pounce_on_target", "leap_height") => 0.9.into(),
        ("stalk_and_pounce_on_target", "max_stalk_dist") => 10.into(),
        ("stalk_and_pounce_on_target", "pounce_max_dist") => 5.into(),
        ("stalk_and_pounce_on_target", "stalk_speed") => 1.2.into(),
        ("stay_near_noteblock", "speed") => 1.into(),
        ("stomp_attack", "no_damage_range_multiplier" | "stomp_range_multiplier") => 2.into(),
        ("swim_idle", "idle_time") => 5.into(),
        ("swim_idle" | "swim_with_entity", "success_rate") => 0.1.into(),
        ("swim_up_for_breath", "material_type") => "water".into(),
        ("swim_up_for_breath", "search_height") => 16.into(),
        ("swim_up_for_breath", "search_radius") => 4.into(),
        ("swim_up_for_breath", "speed_mod") => 1.4.into(),
        ("swim_wander", "interval") => 0.00833.into(),
        ("swim_wander", "look_ahead" | "wander_time") => 5.into(),
        ("swim_with_entity", "catch_up_multiplier") => 2.5.into(),
        ("swim_with_entity", "catch_up_threshold") => 12.into(),
        ("swim_with_entity", "chance_to_stop") => 0.0333.into(),
        ("swim_with_entity", "match_direction_threshold") => 2.into(),
        ("swim_with_entity", "search_range") => 20.into(),
        ("swim_with_entity", "speed_multiplier") => 1.5.into(),
        ("swim_with_entity", "state_check_interval") => 0.5.into(),
        ("swim_with_entity", "stop_distance") => 5.into(),
        ("swoop_attack", "damage_reach") => 0.2.into(),
        ("swoop_attack", "delay_range") => json!({"max":20,"min":10}),
        ("take_block", "requires_line_of_sight") => true.into(),
        ("take_flower", "max_wait_time") => 20.into(),
        ("take_flower", "min_distance_to_target") => 2.into(),
        ("take_flower", "min_wait_time") => 4.into(),
        ("teleport_to_owner", "cooldown") => 1.into(),
        ("timer_flag_1" | "timer_flag_2" | "timer_flag_3", "duration_range") => {
            json!({"max":0,"min":0})
        }
        ("timer_flag_1" | "timer_flag_2" | "timer_flag_3", "trigger_on_end_when_interrupted") => {
            true.into()
        }
        ("trade_interest", "carried_item_switch_time" | "cooldown") => 2.into(),
        ("trade_interest", "interest_time") => 45.into(),
        ("trade_interest", "remove_item_time") => 1.into(),
        ("trade_with_player", "max_distance_from_player") => 8.into(),
        ("transport_items", "idle_cooldown") => 20.into(),
        ("transport_items", "interaction_time") => 3.into(),
        ("transport_items", "max_stack_size") => 64.into(),
        ("transport_items", "max_visited_containers") => 16.into(),
        ("transport_items", "place_strategy") => "any".into(),
        ("transport_items", "search_distance") => json!([64, 32]),
        ("transport_items", "search_strategy") => "random".into(),
        ("use_kinetic_weapon", "approach_distance") => 8.into(),
        ("use_kinetic_weapon", "cooldown_distance") => json!({"max":8,"min":8}),
        (
            "use_kinetic_weapon",
            "cooldown_speed_multiplier"
            | "reposition_speed_multiplier"
            | "weapon_min_speed_multiplier"
            | "weapon_reach_multiplier",
        ) => 1.into(),
        ("use_kinetic_weapon", "reposition_distance") => json!({"max":2,"min":2}),
        ("work" | "work_composter", "work_in_rain_tolerance") => (-1).into(),
        ("work_composter", "block_interaction_max") => 1.into(),
        ("work_composter", "can_empty_composter" | "can_fill_composter") => true.into(),
        ("work_composter", "items_per_use_max") => 20.into(),
        ("work_composter", "min_item_count") => 10.into(),
        ("work_composter", "use_block_max") => 200.into(),
        ("work_composter", "use_block_min") => 100.into(),
        (_, "speed_multiplier") => 1.into(),
        (
            "delayed_attack" | "melee_attack" | "melee_box_attack" | "stomp_attack"
            | "use_kinetic_weapon",
            field,
        ) => match field {
            "inner_boundary_time_increase" => 0.25.into(),
            "max_path_time" => 0.55.into(),
            "min_path_time" => 0.2.into(),
            "outer_boundary_time_increase" => 0.5.into(),
            "path_fail_time_increase" => 0.75.into(),
            "path_inner_boundary" => 16.into(),
            "path_outer_boundary" => 32.into(),
            _ => return None,
        },
        _ => return None,
    })
}

/// Nested types have schema pointers instead of component identifiers.
fn property_default(path: &str, pointer: &str) -> Option<Value> {
    use serde_json::json;
    let ty = path.rsplit_once('/')?.1.strip_suffix(".json")?;
    let field = pointer
        .strip_prefix("/properties/")?
        .strip_suffix("/default")?;
    Some(match (ty, field) {
        ("ActorDefinitionTrigger" | "SummonActorGoalDefinition__SpellStage", "target") => {
            "self".into()
        }
        ("ArrowEffectSubcomponentDefinition", "apply_effect_to_blocking_targets") => true.into(),
        ("DrinkPotionGoalDefinition__PotionData", "chance") => 1.into(),
        ("DrinkPotionGoalDefinition__PotionData", "id") => (-1).into(),
        ("FreezeOnHitSubcomponentDefinition", "shape") => "cube".into(),
        ("FreezeOnHitSubcomponentDefinition", "size") => 1.into(),
        ("ImpactDamageSubcomponentDefinition", "damage") => json!({"max":0,"min":0}),
        (
            "ImpactDamageSubcomponentDefinition",
            "destroy_on_hit_requires_damage"
            | "scale_damage_with_difficulty"
            | "set_last_hurt_requires_damage",
        ) => true.into(),
        ("ImpactDamageSubcomponentDefinition", "difficulty_randomization") => "none".into(),
        ("ImpactDamageSubcomponentDefinition", "max_critical_damage") => i32::MAX.into(),
        ("InteractParticleData", "copper_event") => "none".into(),
        ("InteractParticleData" | "ParticleOnHitSubcomponentDefinition", "particle_type") => {
            "none".into()
        }
        ("InteractionData", "add_items") => json!({"table":""}),
        ("InteractionData", "particle_on_start") => {
            json!({
                "copper_event":"none", "particle_offset_towards_interactor":false,
                "particle_type":"none", "particle_y_offset":0
            })
        }
        ("InteractionData", "repair_entity_item") => json!({"amount":1,"slot":null}),
        ("InteractionData", "spawn_items") => json!({"table":"","y_offset":1}),
        ("InteractionData", "swing") => true.into(),
        ("InteractionData", "vibration") => "entity_interact".into(),
        ("JumpDataDefinition", "animation_duration" | "distance_scale") => 1.into(),
        ("JumpDataDefinition", "height") => 0.1.into(),
        ("JumpDataDefinition", "jump_delay") => 30.into(),
        ("MobDescriptor", "max_dist") => 16.into(),
        ("MobDescriptor", "max_flee") => 10.into(),
        ("MobDescriptor", "max_height") => (-1).into(),
        ("MobDescriptor", "must_see_forget_duration") => 3.into(),
        ("MobDescriptor", "sprint_speed_multiplier" | "walk_speed_multiplier") => 1.into(),
        ("MobEffectInstance", "amplifier") => 1.into(),
        ("OnEquipmentChangedSlotEntryDescriptor", "slot") => "slot.weapon.mainhand".into(),
        ("ParticleOnHitSubcomponentDefinition", "num_particles") => 1.into(),
        ("PlaceBlockGoalWeightedBlockDescriptor", "block") => {
            json!({"name":"","states":{},"tags":""})
        }
        ("PlaceBlockGoalWeightedBlockDescriptor", "weight") => 1.into(),
        ("PushableByEntityPreset", "kick_speed_scale") => 2.into(),
        ("PushableByEntityPreset", "max_distance") => f32::MAX.into(),
        ("PushableByEntityPreset", "max_kick_speed") => 0.5.into(),
        ("PushableByEntityPreset", "min_distance") => 0.01.into(),
        (
            "PushableByEntityPreset",
            "play_sound_cooldown_in_seconds" | "play_sound_impulse_threshold",
        ) => 0.2.into(),
        ("PushableByEntityPreset", "push_mode") => "default".into(),
        ("PushableByEntityPreset", "push_scale_other" | "push_scale_self") => 1.into(),
        ("PushableByEntityPreset", "require_collision_overlap") => true.into(),
        ("PushableByEntityPreset", "strength_multiplier") => 0.05.into(),
        ("PushableByEntityPreset", "vertical_kick_multiplier") => 0.3.into(),
        ("RepairEntityItemData", "amount") => 1.into(),
        ("Spawn BiomeConditions", "minecraft:spawns_above_block_filter") => {
            json!({"blocks":[],"distance":1})
        }
        ("Spawn BrightnessFilter", "max") => 15.into(),
        ("Spawn DelayFilter", "spawn_chance") => 100.into(),
        ("Spawn DensityLimit", "surface" | "underground") => (-1).into(),
        ("Spawn DifficultyFilter", "max") => "hard".into(),
        ("Spawn DifficultyFilter", "min") => "peaceful".into(),
        ("Spawn DistanceFilter" | "Spawn HeightFilter", "max") => 128.into(),
        ("Spawn DistanceFilter" | "Spawn HeightFilter", "min") => 24.into(),
        ("Spawn Herd", "max_size" | "min_size") => 1.into(),
        ("Spawn PlayerInVillageFilter", "village_border_tolerance") => 10.into(),
        ("Spawn SpawnAboveBlockFilter", "distance") => 1.into(),
        ("Spawn WorldAgeFilter", "max") => (-1).into(),
        ("SpawnAoECloudSubcomponentDefinition", "affect_owner") => true.into(),
        ("SpawnAoECloudSubcomponentDefinition", "duration") => 0.into(),
        ("SpawnAoECloudSubcomponentDefinition", "particle") => "mobspellambient".into(),
        ("SpawnAoECloudSubcomponentDefinition", "potion" | "radius_on_use") => (-1).into(),
        ("SpawnItemsData", "y_offset") => 1.into(),
        ("SummonActorGoalDefinition__SpellData", "cast_duration") => (-1).into(),
        ("SummonActorGoalDefinition__SpellData", "do_casting") => true.into(),
        ("SummonActorGoalDefinition__SpellData", "max_activation_range") => 32.into(),
        ("SummonActorGoalDefinition__SpellData", "min_activation_range") => 1.into(),
        ("SummonActorGoalDefinition__SpellData", "particle_color") => json!([255, 255, 255, 255]),
        ("SummonActorGoalDefinition__SpellData", "start_sound_event") => "undefined".into(),
        ("SummonActorGoalDefinition__SpellStage", "entity_lifespan") => (-1).into(),
        ("SummonActorGoalDefinition__SpellStage", "num_entities_spawned" | "size") => 1.into(),
        ("SummonActorGoalDefinition__SpellStage", "shape") => "line".into(),
        ("SummonActorGoalDefinition__SpellStage", "sound_event") => "undefined".into(),
        ("ThrownPotionEffectSubcomponentDefinition", "effect") => (-1).into(),
        ("minecraft_apply_knockback_rules_instance", "extra_knockback_approach") => {
            "reapply_default".into()
        }
        ("minecraft_apply_knockback_rules_instance", "horizontal_power") => 1.into(),
        ("minecraft_apply_knockback_rules_instance", "knockback_mode") => {
            "relative_horizontal".into()
        }
        ("minecraft_apply_knockback_rules_instance", "slowdown_scale") => 0.5.into(),
        (
            "minecraft_apply_knockback_rules_instance",
            "vertical_power" | "vertical_velocity_cap",
        ) => 0.4.into(),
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

#[test]
fn binding_defaults_match_the_installed_schemas() {
    if !test_pack() {
        return;
    }
    let schema = &data().schema;
    for bindings in [
        crate::actor_components::GENERATED_SOURCE,
        include_str!("../../bindings/spawn_rules.rs"),
    ] {
        // The generated calls are the inventory, including nested schema pointers.
        let mut keys = bindings
            .split("crate::runtime::schema_default(")
            .skip(1)
            .peekable();
        assert!(keys.peek().is_some());
        for call in keys {
            let key = call.split('"').nth(1).unwrap();
            let (name, field) = key.split_once('#').unwrap();
            let expected = schema
                .lookup(name, field)
                .unwrap_or_else(|| panic!("missing schema default for {key}"));
            // Empty actions, containers and strings already have their Rust defaults.
            match expected {
                Value::Object(o) if o.is_empty() || expected["event"] == "" => continue,
                Value::Array(a) if a.is_empty() => continue,
                Value::String(s) if s.is_empty() => continue,
                _ => {}
            }
            let actual = engine_default(name, field)
                .unwrap_or_else(|| panic!("missing engine default for {key}"));
            if expected.is_f64() {
                assert_eq!(
                    actual.as_f64().unwrap() as f32,
                    expected.as_f64().unwrap() as f32,
                    "{key}"
                );
            } else {
                assert_eq!(&actual, expected, "{key}");
            }
        }
    }
}
