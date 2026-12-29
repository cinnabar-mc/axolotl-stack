//! Versioned pack and archive selection.
use std::fs;
use unastar_data::actor_components::{
    body::{BehaviorMeleeBoxAttack, Physics},
    decode,
};
use unastar_data::{loot, recipes, runtime};
use unastar_packs::brarchive::{Entry, encode};

#[test]
fn archived_pack_and_newer_loose_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let packs = dir.path().join("behavior_packs");
    let archive = packs.join("vanilla/__brarchive");
    fs::create_dir_all(&archive).unwrap();
    let recipe = |out: &str| {
        format!(
            r#"{{"format_version":"1.12","minecraft:recipe_furnace":{{"description":{{"identifier":"fixture:bake"}},"tags":["furnace"],"input":"minecraft:sand","output":"{out}"}}}}"#
        )
    };
    fs::write(
        archive.join("recipes.brarchive"),
        encode(&[Entry {
            name: "old.json".into(),
            data: recipe("minecraft:stone").into_bytes(),
        }]),
    )
    .unwrap();
    fs::write(
        archive.join("loot_tables.brarchive"),
        encode(&[Entry {
            name: "probe.json".into(),
            data: br#"{"pools":[]}"#.to_vec(),
        }]),
    )
    .unwrap();
    let recipes = packs.join("vanilla_1.20.10/recipes");
    fs::create_dir_all(&recipes).unwrap();
    fs::write(recipes.join("new.json"), recipe("minecraft:glass")).unwrap();
    let future = packs.join("vanilla_1.26.71/recipes");
    fs::create_dir_all(&future).unwrap();
    fs::write(future.join("future.json"), recipe("minecraft:dirt")).unwrap();
    runtime::install(Some(dir.path())).unwrap();
    let physics = decode::<Physics>(&serde_json::json!({})).unwrap();
    assert!(physics.has_gravity && physics.has_collision);
    assert!(loot::get("probe").is_some());
    let jump =
        decode::<unastar_data::actor_components::body::JumpStatic>(&serde_json::json!({})).unwrap();
    assert_eq!(jump.jump_power, 0.42);
    let explicit = decode::<Physics>(&serde_json::json!({"has_gravity":false})).unwrap();
    assert!(!explicit.has_gravity && explicit.has_collision);
    let herd: unastar_data::spawn_rules::body::SpawnHerd =
        serde_json::from_value(serde_json::json!({})).unwrap();
    assert_eq!((herd.min_size, herd.max_size), (1, 1));
    let attack = decode::<BehaviorMeleeBoxAttack>(&serde_json::json!({})).unwrap();
    assert_eq!(attack.horizontal_reach, 0.8);
    assert_eq!(attack.cooldown_time, 1.0);
    assert_eq!(attack.melee_fov, 90.0);
    check_movement_defaults();
    check_projectile_defaults();
    let rows = recipes::decode_vanilla().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(
        matches!(&rows[0].kind,recipes::RecipeKind::Furnace{output,..} if output.name=="minecraft:glass")
    );
}

fn check_movement_defaults() {
    use unastar_data::actor_components::body::{
        BehaviorGuardianAttack, BehaviorOcelotattack, BehaviorSlimeAttack, BehaviorSlimeFloat,
        BehaviorWork,
    };
    let empty = serde_json::json!({});
    let work = decode::<BehaviorWork>(&empty).unwrap();
    let jump = decode::<BehaviorSlimeFloat>(&empty).unwrap();
    let slime = decode::<BehaviorSlimeAttack>(&empty).unwrap();
    let guardian = decode::<BehaviorGuardianAttack>(&empty).unwrap();
    let cat = decode::<BehaviorOcelotattack>(&empty).unwrap();
    assert_eq!((work.speed_multiplier, jump.speed_multiplier), (0.5, 1.2));
    assert_eq!((slime.x_max_rotation, slime.y_max_rotation), (10.0, 10.0));
    assert_eq!(guardian.y_max_head_rotation, 90.0);
    assert_eq!(cat.walk_speed_multiplier, 0.8);
    assert_eq!(cat.sprint_speed_multiplier, 1.33);
}

fn check_projectile_defaults() {
    use unastar_data::actor_components::body::{ParticleType, Projectile};
    let shot = decode::<Projectile>(&serde_json::json!({
        "on_hit":{"thrown_potion_effect":{}, "spawn_aoe_cloud":{}, "impact_damage":{}}
    }))
    .unwrap();
    assert_eq!(shot.potion_effect, -1);
    assert_eq!((shot.inertia, shot.liquid_inertia), (0.99, 0.6));
    assert_eq!(
        (shot.gravity, shot.power, shot.on_fire_time),
        (0.05, 1.3, 5.0)
    );
    let hit = shot.on_hit.unwrap();
    assert_eq!(hit.thrown_potion_effect.unwrap().effect, -1);
    let cloud = hit.spawn_aoe_cloud.unwrap();
    assert_eq!(cloud.particle, ParticleType::Mobspellambient);
    assert_eq!(cloud.potion, -1);
    assert!(hit.impact_damage.unwrap().destroy_on_hit_requires_damage);
}
