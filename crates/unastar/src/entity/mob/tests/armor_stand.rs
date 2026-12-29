//! The armor stand: its spawn packet and its fall against BDS 1.26.51, what
//! players, dispensers and redstone do to it, and that no item it holds is
//! lost or doubled.

use bevy_ecs::prelude::*;
use glam::{DVec3, IVec3};
use jolyne::valentine::{McpePacketData, actor_data_i_ds as ids};
use unastar_data::actor_components::body::ActorDamageCause as Cause;
use unastar_data::actor_identifiers::ActorType;
use zuri_nbt::NBTTag;

use super::facets::{Arena, SURFACE, block, floor};
use super::hostile::{assert_add_actor_matches, native};
use super::vehicles::{actors, click, exists, held, hit, shoot, state, tags};
use crate::entity::components::{
    GameMode, Health, HeldSlot, MainInventory, PlayerSession, PlayerState, Position, Rotation,
    RuntimeEntityId, Velocity,
};
use crate::entity::definition::apply_pending_definitions;
use crate::entity::definition::metadata::EntityMetadata;
use crate::entity::mob::armor_stand::{POSES, place, state_of};
use crate::entity::mob::components::variant::appearance_id;
use crate::entity::mob::events::is_family;
use crate::entity::mob::gear::{GearSlot, MobEquipment};
use crate::entity::mob::interaction::interact::player_interact;
use crate::entity::mob::persistence::{Exchanged, encode_for_tests, restore_mob};
use crate::registry::block::StateValue;
use crate::server::game::blocks::set_block;
use crate::server::game::explosion::{Blast, explode};
use crate::server::game::world_stack;
use crate::world::rules::Difficulty;

const STAND: &str = "minecraft:armor_stand";
const HELMET: &str = "minecraft:iron_helmet";
const BOOTS: &str = "minecraft:iron_boots";
const SWORD: &str = "minecraft:iron_sword";
/// Where the stand of each test stands.
const AT: DVec3 = DVec3::new(8.5, SURFACE, 8.5);

/// A stand at [`AT`] and the player two blocks north of it, looking at it.
fn standing(seed: u64) -> (Arena, Entity) {
    let mut a = floor(seed, Difficulty::Easy, GameMode::Survival);
    let stand = a.adult(STAND, AT);
    a.move_player(AT - DVec3::Z * 2.0);
    let player = a.player;
    look_at(&mut a, player, 1.0);
    a.ticks(2);
    (a, stand)
}

/// Turn `player`, which stands north of the stand, to the height `height`
/// above the feet of the stand.
fn look_at(a: &mut Arena, player: Entity, height: f64) {
    let eye = a.world().get::<Position>(player).unwrap().0;
    let near = AT.z - 0.25 - eye.z;
    let pitch = ((eye.y - SURFACE - height) / near).atan().to_degrees();
    *a.world().get_mut::<Rotation>(player).unwrap() = Rotation::new(0.0, pitch as f32);
}

/// The player holds nothing.
fn empty_hand(a: &mut Arena, player: Entity) {
    let mut main = a.world().get_mut::<MainInventory>(player).unwrap();
    main.0.set_item(0, Default::default()).unwrap();
}

/// What the stand holds and wears.
fn worn(a: &mut Arena, stand: Entity) -> Vec<(GearSlot, String, u8)> {
    let Some(equipment) = a.world().get::<MobEquipment>(stand) else {
        return Vec::new();
    };
    GearSlot::ALL
        .into_iter()
        .filter(|slot| !equipment.get(*slot).is_empty())
        .map(|slot| {
            let stack = equipment.get(slot);
            (slot, stack.item_id().to_owned(), stack.count)
        })
        .collect()
}

/// What `player` has in its hand.
fn in_hand(a: &mut Arena, player: Entity) -> (String, u8) {
    let main = a.world().get::<MainInventory>(player).unwrap();
    let stack = main.0.item(0).unwrap();
    if stack.is_empty() {
        (String::new(), 0)
    } else {
        (stack.item_id().to_owned(), stack.count)
    }
}

fn sneak(a: &mut Arena, sneaking: bool) {
    let player = a.player;
    a.world().entity_mut(player).insert(PlayerState {
        sneaking,
        ..Default::default()
    });
}

fn pose(a: &mut Arena, stand: Entity) -> u8 {
    let (pose, _) = state_of(a.world(), stand);
    let shown = a.world().get::<EntityMetadata>(stand).unwrap();
    let shown = appearance_id(shown, ids::POSE_INDEX);
    assert_eq!(shown, Some(i32::from(pose)), "clients are shown another");
    pose
}

#[test]
fn an_armor_stand_spawns_as_bds_sends_it() {
    let mut a = floor(1, Difficulty::Easy, GameMode::Survival);
    let bds = native(include_bytes!(
        "../../../../../bds-extractor/captures/1.26.51/operator/summons/armor_stand.bin"
    ));
    let stand = a.adult(STAND, AT + DVec3::Y * 2.0);
    assert_add_actor_matches(a.world(), STAND, stand, &bds);
    let fall = a.world().get::<Velocity>(stand).unwrap().0.y;
    assert!((fall - f64::from(bds.velocity.y)).abs() < 1e-9, "{fall}");
    for (family, is) in [
        ("armor_stand", true),
        ("inanimate", true),
        ("mob", true),
        ("monster", false),
    ] {
        assert_eq!(is_family(a.world(), stand, family), is, "{family}");
    }
    // Nothing is sent about what it holds while it holds nothing.
    a.ticks(3);
    let packets = a.packets();
    let about_gear = packets.iter().any(|packet| {
        matches!(
            packet,
            McpePacketData::MobEquipmentPacket(_) | McpePacketData::MobArmorEquipmentPacket(_)
        )
    });
    assert!(!about_gear);
}

/// The stand that BDS's piston left without a floor a block above the ground
/// (`pistons_entities.json`, `on_top`), tick by tick.
#[test]
fn an_armor_stand_falls_as_on_bds() {
    let table: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../unastar-data/data/measured/pistons/pistons_entities.json"
    ))
    .unwrap();
    let rows = table["rows"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row[0] == serde_json::json!(["on_top", "piston", "armor_stand"]))
        .expect("the stand on a block a piston pulls away");
    // [tick, [[id, type, dx, dy, dz, vx, vy, vz, health]]]
    let records = row[5].as_array().unwrap().iter();
    let heights: Vec<f64> = records
        .filter_map(|record| record[1][0][3].as_f64())
        .collect();
    let start = heights.iter().position(|height| *height < 1.0).unwrap();
    let falling = &heights[start..];
    assert!(falling.len() >= 5, "{falling:?}");

    let mut a = floor(2, Difficulty::Easy, GameMode::Survival);
    let under = AT.floor().as_ivec3();
    a.set_block(under, "minecraft:stone");
    let stand = a.adult(STAND, AT + DVec3::Y);
    a.ticks(5);
    a.packets();
    a.set_block(under, "minecraft:air");
    for (tick, height) in falling.iter().enumerate() {
        a.ticks(1);
        let ours = a.feet(stand).y - SURFACE;
        assert!(
            (ours - height).abs() < 1e-3,
            "tick {tick}: {ours}, {height}"
        );
    }
    // It is seen to come down once, at its feet.
    a.ticks(10);
    let landed: Vec<_> = a
        .packets()
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelEventPacket(event) if event.event_id == 1062 => {
                Some((f64::from(event.position.y), event.data))
            }
            _ => None,
        })
        .collect();
    assert_eq!(landed, [(SURFACE, 0)]);
}

/// It is set down in the middle of the block, turned to the player, where
/// there is room for it.
#[test]
fn an_armor_stand_is_placed_facing_the_player() {
    let mut a = floor(3, Difficulty::Easy, GameMode::Survival);
    a.move_player(DVec3::new(5.5, SURFACE, 5.5));
    let player = a.player;
    // It looks east and a little south: the stand looks west.
    *a.world().get_mut::<Rotation>(player).unwrap() = Rotation::new(-80.0, 40.0);
    click(&mut a, IVec3::new(7, 63, 5), STAND);
    let placed = actors(&mut a);
    assert_eq!(placed.len(), 1);
    assert_eq!(held(&mut a), 1, "one used");
    let marked = a.world().get::<Exchanged>(placed[0]).is_some();
    assert!(marked, "saved with the player that placed it");
    let feet = a.feet(placed[0]);
    assert!(
        feet.distance(DVec3::new(7.5, SURFACE, 5.5)) < 1e-6,
        "{feet}"
    );
    assert_eq!(a.world().get::<Rotation>(placed[0]).unwrap().yaw, 90.0);

    // Not into another, nor under a ceiling two blocks up, nor where the
    // player stands.
    click(&mut a, IVec3::new(7, 63, 5), STAND);
    a.set_block(IVec3::new(7, 65, 8), "minecraft:stone");
    click(&mut a, IVec3::new(7, 63, 8), STAND);
    click(&mut a, IVec3::new(5, 63, 5), STAND);
    assert_eq!(actors(&mut a), placed);
    assert_eq!(held(&mut a), 2, "none used");
    assert!(!place::by_player(a.world(), player, IVec3::new(7, 64, 8)));
}

/// One item goes over, a swap leaves none behind, and an empty hand takes
/// what it points at.
#[test]
fn armour_goes_on_and_comes_off_one_piece_at_a_time() {
    let (mut a, stand) = standing(4);
    let player = a.player;
    for (item, slot) in [
        (HELMET, GearSlot::Head),
        ("minecraft:iron_chestplate", GearSlot::Chest),
        ("minecraft:iron_leggings", GearSlot::Legs),
        (BOOTS, GearSlot::Feet),
        ("minecraft:shield", GearSlot::Offhand),
        (SWORD, GearSlot::Mainhand),
    ] {
        a.hold(item, 1);
        a.interact(stand);
        assert_eq!(in_hand(&mut a, player), (String::new(), 0), "{item}");
        assert!(worn(&mut a, stand).contains(&(slot, item.to_owned(), 1)));
    }
    assert_eq!(worn(&mut a, stand).len(), 6);

    // Another helmet for the one it wears.
    a.hold("minecraft:golden_helmet", 1);
    a.interact(stand);
    assert_eq!(in_hand(&mut a, player), (HELMET.to_owned(), 1));
    // The rest of a stack would be in the way of what comes back.
    a.hold("minecraft:stick", 5);
    a.interact(stand);
    assert_eq!(in_hand(&mut a, player), ("minecraft:stick".to_owned(), 5));

    for (height, item) in [
        (1.8, "minecraft:golden_helmet"),
        (1.3, "minecraft:iron_chestplate"),
        (0.7, "minecraft:iron_leggings"),
        (0.3, BOOTS),
        (1.3, SWORD),
        (1.3, "minecraft:shield"),
    ] {
        empty_hand(&mut a, player);
        look_at(&mut a, player, height);
        a.interact(stand);
        assert_eq!(in_hand(&mut a, player), (item.to_owned(), 1), "at {height}");
    }
    assert!(worn(&mut a, stand).is_empty());
    empty_hand(&mut a, player);
    a.interact(stand);
    assert_eq!(in_hand(&mut a, player), (String::new(), 0));

    // One of a stack goes over, the rest stays.
    a.hold("minecraft:stick", 5);
    a.interact(stand);
    assert_eq!(in_hand(&mut a, player), ("minecraft:stick".to_owned(), 4));
    let sticks = (GearSlot::Mainhand, "minecraft:stick".to_owned(), 1);
    assert_eq!(worn(&mut a, stand), [sticks]);
    a.ticks(1);
    let shown = a
        .packets()
        .into_iter()
        .filter(|packet| matches!(packet, McpePacketData::MobEquipmentPacket(_)))
        .count();
    assert!(shown > 0, "viewers are told");
}

/// Two players reach for the only helmet in one tick, then both give one.
#[test]
fn two_players_neither_lose_nor_double_a_piece() {
    let (mut a, stand) = standing(5);
    let steve = a.player;
    let (tx, _seen) = crate::network::outbound::channel(1 << 12);
    let eye = a.world().get::<Position>(steve).unwrap().0;
    let alex = a
        .world()
        .spawn((
            crate::entity::components::Player,
            Position(eye),
            Rotation::default(),
            GameMode::Survival,
            MainInventory::default(),
            HeldSlot(0),
            Health::default(),
            RuntimeEntityId(2),
            PlayerSession::new(2, "alex".into(), None, None, tx),
        ))
        .id();
    a.hold(HELMET, 1);
    a.interact(stand);
    for player in [steve, alex] {
        look_at(&mut a, player, 1.8);
        player_interact(a.world(), player, stand, &Default::default());
    }
    let helmet = (HELMET.to_owned(), 1);
    assert_eq!(in_hand(&mut a, steve), helmet);
    assert_eq!(in_hand(&mut a, alex), (String::new(), 0));
    assert!(worn(&mut a, stand).is_empty());

    let golden = world_stack(a.world(), "minecraft:golden_helmet", 1).unwrap();
    let mut main = a.world().get_mut::<MainInventory>(alex).unwrap();
    main.0.set_item(0, golden).unwrap();
    for player in [steve, alex] {
        player_interact(a.world(), player, stand, &Default::default());
    }
    // The second gave its own for the first one's.
    assert_eq!(in_hand(&mut a, steve), (String::new(), 0));
    assert_eq!(in_hand(&mut a, alex), helmet);
    let golden = (GearSlot::Head, "minecraft:golden_helmet".to_owned(), 1);
    assert_eq!(worn(&mut a, stand), [golden]);
}

/// A creative player's hand keeps what it gives; out of reach, and in
/// spectator mode, nothing changes places.
#[test]
fn who_may_dress_a_stand() {
    let (mut a, stand) = standing(6);
    let player = a.player;
    a.hold(HELMET, 1);
    a.move_player(AT - DVec3::Z * 9.0);
    a.interact(stand);
    a.move_player(AT - DVec3::Z * 2.0);
    *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Spectator;
    a.interact(stand);
    assert!(worn(&mut a, stand).is_empty());
    *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
    a.interact(stand);
    assert_eq!(in_hand(&mut a, player), (HELMET.to_owned(), 1));
    assert_eq!(worn(&mut a, stand).len(), 1);
}

#[test]
fn a_sneaking_player_goes_through_the_poses() {
    let (mut a, stand) = standing(7);
    a.hold(HELMET, 1);
    sneak(&mut a, true);
    for expected in (1..POSES).chain([0, 1]) {
        a.interact(stand);
        assert_eq!(pose(&mut a, stand), expected);
    }
    assert_eq!(held(&mut a), 1, "the helmet stays in the hand");
    assert!(worn(&mut a, stand).is_empty());
    // It keeps the pose while the signal, none, stays the same.
    a.ticks(10);
    assert_eq!(pose(&mut a, stand), 1);
}

/// The signal of the dust it stands in or that points at it is its pose; a
/// stronger one than there are poses gives the last. Without it the stand
/// takes the first pose again.
#[test]
fn a_redstone_signal_poses_a_stand() {
    let dust = block("minecraft:redstone_wire");
    let source = block("minecraft:redstone_block");
    let air = block("minecraft:air");
    // The dust next to the source has 15, one less a block on.
    for (from, to, expected) in [(-4, 8, 4), (-4, 7, 5), (7, 6, POSES - 1)] {
        let (mut a, stand) = standing(8);
        let at = |x: i32| IVec3::new(x, 64, 8);
        for x in from + 1..=to {
            set_block(a.world(), at(x), dust, false);
        }
        set_block(a.world(), at(from), source, false);
        a.ticks(20);
        assert_eq!(pose(&mut a, stand), expected, "from {from} to {to}");
        // A pose set by hand stays until the signal changes.
        sneak(&mut a, true);
        a.interact(stand);
        let by_hand = (expected + 1) % POSES;
        a.ticks(6);
        assert_eq!(pose(&mut a, stand), by_hand);
        set_block(a.world(), at(from), air, false);
        a.ticks(20);
        assert_eq!(pose(&mut a, stand), 0);
    }
}

/// Two quick hits of a player break it, two slow ones and those of others do
/// not. What it wears falls with it, each piece once.
#[test]
fn two_quick_hits_break_a_stand() {
    let (mut a, stand) = standing(9);
    a.hold(HELMET, 1);
    a.interact(stand);
    hit(&mut a, stand, 1.0, Cause::EntityAttack, true);
    a.ticks(8);
    hit(&mut a, stand, 1.0, Cause::EntityAttack, true);
    for cause in [Cause::EntityAttack, Cause::Fall, Cause::Magic] {
        hit(&mut a, stand, 50.0, cause, false);
    }
    hit(&mut a, stand, 0.0, Cause::Projectile, true);
    assert!(exists(&mut a, stand));
    let rocks = a.world().get::<EntityMetadata>(stand).unwrap();
    assert_eq!(appearance_id(rocks, ids::HURT), Some(10));
    a.ticks(3);
    hit(&mut a, stand, 1.0, Cause::EntityAttack, true);
    assert!(!exists(&mut a, stand));
    hit(&mut a, stand, 1.0, Cause::EntityAttack, true);
    let mut drops = a.take_drops();
    drops.sort();
    assert_eq!(drops, [(STAND.to_owned(), 1), (HELMET.to_owned(), 1)]);
}

/// `doEntityDrops` off: what it wore falls, the stand does not.
#[test]
fn a_stand_leaves_itself_only_while_entities_drop() {
    use unastar_data::game_rules::GameRuleValue;

    use crate::world::rules::GameRules;
    let (mut a, stand) = standing(11);
    a.hold(BOOTS, 1);
    a.interact(stand);
    a.move_player(DVec3::new(1.5, SURFACE, 1.5));
    a.world()
        .resource_mut::<GameRules>()
        .set_value("doentitydrops", GameRuleValue::Bool(false))
        .expect("a BDS rule");
    shoot(&mut a, ActorType::Arrow, None);
    assert!(!exists(&mut a, stand));
    assert_eq!(a.take_drops(), [(BOOTS.to_owned(), 1)]);
}

/// An arrow breaks it into its item. An explosion leaves none, as BDS's TNT
/// did, nor does fire, a creative player or `/kill`: only what it wore.
#[test]
fn what_is_left_of_a_broken_stand() {
    type Break = fn(&mut Arena, Entity);
    let ways: [(&str, bool, Break); 5] = [
        ("an arrow", true, |a, _| shoot(a, ActorType::Arrow, None)),
        ("an explosion", false, |a, _| {
            let centre = AT - DVec3::Z * 3.0;
            let blast = Blast {
                centre,
                damage_centre: centre,
                power: 4.0,
                source: None,
                breaks_blocks: false,
                causes_fire: false,
                max_resistance: f32::MAX,
                damage_scaling: 1.0,
                knockback_scaling: 1.0,
                drop_chance: 1.0,
                sound: "random.explode".into(),
            };
            explode(a.world(), &blast);
        }),
        ("lava", false, |a, stand| {
            for _ in 0..2 {
                assert!(exists(a, stand));
                hit(a, stand, 4.0, Cause::Lava, false);
            }
        }),
        ("a creative player", false, |a, stand| {
            let player = a.player;
            *a.world().get_mut::<GameMode>(player).unwrap() = GameMode::Creative;
            hit(a, stand, 1.0, Cause::EntityAttack, true);
        }),
        ("a command", false, |a, stand| {
            hit(a, stand, 6.0, Cause::Override, false);
        }),
    ];
    for (name, whole, strike) in ways {
        let (mut a, stand) = standing(10);
        a.hold(BOOTS, 1);
        a.interact(stand);
        a.move_player(DVec3::new(1.5, SURFACE, 1.5));
        strike(&mut a, stand);
        assert!(!exists(&mut a, stand), "{name}");
        let mut drops = a.take_drops();
        drops.sort();
        let mut left = vec![(BOOTS.to_owned(), 1)];
        if whole {
            left.insert(0, (STAND.to_owned(), 1));
        }
        assert_eq!(drops, left, "{name}");
    }
}

/// It is saved with BDS's tags and comes back with its pose and its things,
/// and without a second pose for a signal it saw before.
#[test]
fn a_stand_is_saved_with_its_pose_and_its_things() {
    let (mut a, stand) = standing(11);
    let air = block("minecraft:air");
    let source = block("minecraft:redstone_block");
    set_block(a.world(), IVec3::new(9, 64, 8), source, false);
    a.ticks(10);
    assert_eq!(pose(&mut a, stand), POSES - 1);
    sneak(&mut a, true);
    a.interact(stand);
    a.interact(stand);
    sneak(&mut a, false);
    for item in [HELMET, SWORD] {
        a.hold(item, 1);
        a.interact(stand);
    }
    let before = worn(&mut a, stand);
    assert_eq!(before.len(), 2);

    let record = encode_for_tests(a.world(), stand);
    let saved = tags(&record);
    let Some(NBTTag::Compound(pose_tag)) = saved.get("Pose") else {
        panic!("no Pose");
    };
    assert_eq!(pose_tag.0["PoseIndex"], NBTTag::Int(1i32.into()));
    assert_eq!(pose_tag.0["LastSignal"], NBTTag::Int(15i32.into()));
    for (name, len) in [("Armor", 5), ("Mainhand", 1), ("Offhand", 1)] {
        let Some(NBTTag::List(items)) = saved.get(name) else {
            panic!("no {name}");
        };
        assert_eq!(items.0.len(), len, "{name}");
    }

    a.world().despawn(stand);
    let stand = restore_mob(a.world(), &record).unwrap();
    apply_pending_definitions(a.world());
    a.ticks(10);
    assert_eq!(worn(&mut a, stand), before);
    assert_eq!(pose(&mut a, stand), 1, "the signal is the one it knew");
    set_block(a.world(), IVec3::new(9, 64, 8), air, false);
    a.ticks(10);
    assert_eq!(pose(&mut a, stand), 0);
}

/// `minecraft:persistent`: nothing makes a stand despawn, however far its
/// players are; it has no mind, so a boat does not take it in; and it pushes
/// nobody.
#[test]
fn a_stand_stays_where_it_is() {
    let (mut a, stand) = standing(12);
    let boat = a.adult("minecraft:boat", AT + DVec3::X * 0.9);
    a.move_player(DVec3::new(-15.5, SURFACE, 30.5));
    a.ticks(100);
    assert!(exists(&mut a, stand));
    assert_eq!(crate::entity::riding::mount_of(a.world(), stand), None);
    assert!(a.feet(stand).distance(AT) < 1e-6);
    a.world().despawn(boat);
    let cow = a.adult("minecraft:cow", AT - DVec3::X * 0.4);
    a.world()
        .entity_mut(cow)
        .remove::<crate::entity::mob::ai::MobBrain>();
    let place = a.feet(cow);
    a.ticks(10);
    let moved = (a.feet(cow) - place).with_y(0.0).length();
    assert!(moved < 1e-6, "the cow was pushed {moved}");
    let lever = state(
        "minecraft:lever",
        &[
            ("open_bit", StateValue::Byte(1)),
            ("lever_direction", StateValue::Str("up_east_west")),
        ],
    );
    set_block(a.world(), IVec3::new(8, 64, 9), lever, false);
    a.ticks(10);
    assert_eq!(pose(&mut a, stand), POSES - 1, "a lever beside it");
}

/// Its definition's `minecraft:hurt_on_condition`, with a health of 6; and a
/// `minecraft:knockback_resistance` of 1: no hit moves it.
#[test]
fn a_stand_burns_in_lava_and_is_not_knocked_back() {
    let (mut a, stand) = standing(13);
    let player = a.player;
    crate::entity::mob::combat::player_attack(a.world(), player, stand, &Default::default());
    a.ticks(8);
    assert!(a.feet(stand).distance(AT) < 1e-6);
    a.set_block(AT.floor().as_ivec3(), "minecraft:lava");
    a.ticks(5);
    assert!(!exists(&mut a, stand));
}
