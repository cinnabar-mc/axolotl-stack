//! What another player sees and hears of a player: equipment, skins,
//! relayed actions and landings, and what an operator may change.

use super::*;
use crate::command::Operator;
use crate::command::exec::PermissionLevel;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{
    ArmourInventory, ContainerWindows, HeldSlot, Hunger, MainInventory, OffhandSlot, ScreenKind,
};
use crate::item::ItemStack;
use crate::item::test_support::stack;
use crate::server::game::appearance::equipment::MAX_SHOWN_USER_DATA;
use crate::server::game::appearance::skin::{MAX_SKIN_BYTES, NextSkinChange, SKIN_CHANGE_TICKS};
use crate::server::game::client_packets::limits::RELAY_BURST;
use crate::server::game::client_packets::permissions::{Ability, access_of};
use crate::server::game::roster::RosterEntry;
use jolyne::valentine::types::{
    BlockPos, EnumsContainerEnumName, EnumsGameType, EnumsItemUseInventoryTransactionActionType,
    EnumsItemUseOnActorInventoryTransactionActionType, EnumsPlayerActionType,
    EnumsPlayerPermissionLevel, EnumsRequestAbilityPacketPayloadType, FullContainerName,
    InventoryTransactionPacketTransaction, ItemStackRequestCerealPlaceActionData,
    ItemStackRequestCerealSlotInfoData, ItemStackRequestPacketDataRequestData,
    ItemStackRequestPacketDataRequestDataActionsItem, ItemUseInventoryTransaction,
    ItemUseOnActorInventoryTransaction, PlayerBlockActionData, PlayerListPacketEntriesItem,
    SerializedSkinRef, TypedClientNetIdstructItemStackRequestIdTagint32T0,
};
use jolyne::valentine::{
    ActorEventPacket, InventoryTransactionPacket, ItemStackRequestPacket, LevelSoundEventPacket,
    MobEquipmentPacket, PlayerSkinPacket, RequestAbilityPacket, RequestPermissionsPacket,
    SetDifficultyPacket, SetPlayerGameTypePacket,
};

const OFFHAND_WINDOW: u8 = 119;

impl Harness {
    fn insert(&mut self, component: impl Bundle) {
        let player = self.player;
        self.world().entity_mut(player).insert(component);
    }

    fn hold(&mut self, slot: usize, item: ItemStack) {
        let player = self.player;
        let mut main = self.world().get_mut::<MainInventory>(player).unwrap();
        main.0.set_item(slot, item).unwrap();
    }

    fn wear_helmet(&mut self, name: &str) {
        let player = self.player;
        let mut armour = self.world().get_mut::<ArmourInventory>(player).unwrap();
        armour.set_helmet(stack(name, 1)).unwrap();
    }

    /// Ticks until `viewer` sees the chunk the player stands in, as the
    /// sounds in it are sent to its viewers.
    fn hears(&mut self, viewer: Entity) {
        let chunk = {
            let at = HOME.floor().as_ivec3();
            self.world()
                .resource::<ChunkManager>()
                .get_by_coords(at.x >> 4, at.z >> 4)
                .unwrap()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !self
            .world()
            .get::<crate::world::ecs::ChunkViewers>(chunk)
            .is_some_and(|viewers| viewers.iter().any(|seen| seen == viewer))
        {
            assert!(std::time::Instant::now() < deadline, "never saw the chunk");
            self.tick();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

/// `(slot, container, item id)` of the hand packets about the player.
fn hands(packets: &[McpePacketData]) -> Vec<(u8, u8, i16)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::MobEquipmentPacket(hand)
                if hand.target_runtime_id.actor_runtime_id == SESSION =>
            {
                assert_eq!(hand.slot, hand.selected_slot);
                Some((hand.slot, hand.container_id, hand.item.id))
            }
            _ => None,
        })
        .collect()
}

/// The item ids (head to feet) of the armour packets about the player.
fn armour(packets: &[McpePacketData]) -> Vec<[i16; 4]> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::MobArmorEquipmentPacket(worn)
                if worn.target_runtime_id.actor_runtime_id == SESSION =>
            {
                Some([worn.head.id, worn.torso.id, worn.legs.id, worn.feet.id])
            }
            _ => None,
        })
        .collect()
}

fn network_id(name: &str) -> i16 {
    stack(name, 1).item().unwrap().network_id() as i16
}

fn sounds(packets: &[McpePacketData]) -> Vec<&LevelSoundEventPacket> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::LevelSoundEventPacket(sound) => Some(sound),
            _ => None,
        })
        .collect()
}

#[test]
fn a_new_viewer_sees_what_a_player_already_wears() {
    let mut h = harness(Difficulty::Normal);
    h.hold(0, stack("minecraft:diamond_sword", 1));
    h.insert(OffhandSlot(stack("minecraft:shield", 1)));
    h.wear_helmet("minecraft:iron_helmet");
    h.tick();
    h.drain();

    let mut viewer = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::X, None);
    h.tick();
    let packets = drain(&mut viewer);
    let added = packets
        .iter()
        .position(|packet| {
            matches!(packet, McpePacketData::AddPlayerPacket(add)
                if add.target_runtime_id.actor_runtime_id == SESSION)
        })
        .expect("Alex sees Steve");
    let McpePacketData::AddPlayerPacket(add) = &packets[added] else {
        unreachable!()
    };
    assert_eq!(add.carried_item.id, network_id("minecraft:diamond_sword"));
    assert_eq!(
        hands(&packets[added..]),
        [(1, OFFHAND_WINDOW, network_id("minecraft:shield"))]
    );
    assert_eq!(
        armour(&packets[added..]),
        [[network_id("minecraft:iron_helmet"), 0, 0, 0]]
    );

    // Alex carries nothing: like BDS, only its AddPlayer is sent.
    let own = h.drain();
    assert!(own.iter().any(
        |packet| matches!(packet, McpePacketData::AddPlayerPacket(add)
        if add.target_runtime_id.actor_runtime_id == VIEWER)
    ));
    assert!(!own.iter().any(|packet| match packet {
        McpePacketData::MobEquipmentPacket(hand) => {
            hand.target_runtime_id.actor_runtime_id == VIEWER
        }
        McpePacketData::MobArmorEquipmentPacket(worn) => {
            worn.target_runtime_id.actor_runtime_id == VIEWER
        }
        _ => false,
    }));
}

/// A selection reaches the viewers once a tick, however often the client
/// scrolled, and shows the server's item, not the one the client names.
#[test]
fn viewers_see_equipment_change_once_a_tick() {
    let mut h = harness(Difficulty::Normal);
    h.hold(4, stack("minecraft:iron_pickaxe", 1));
    let mut viewer = h.viewer();

    for slot in (0..60).map(|step| step % 9).chain([4]) {
        h.route(MobEquipmentPacket {
            target_runtime_id: ActorRuntimeId {
                actor_runtime_id: SESSION,
            },
            item: jolyne::valentine::CerealizerNetworkItemStackDescriptorSerializedData {
                id: network_id("minecraft:diamond_sword"),
                stacksize: 1,
                ..Default::default()
            },
            slot,
            selected_slot: slot,
            container_id: 0,
        });
    }
    h.tick();
    let player = h.player;
    assert_eq!(h.world().get::<HeldSlot>(player).unwrap().0, 4);
    assert_eq!(
        hands(&drain(&mut viewer)),
        [(4, 0, network_id("minecraft:iron_pickaxe"))]
    );
    assert!(
        hands(&h.drain()).is_empty(),
        "not sent to the player itself"
    );

    h.wear_helmet("minecraft:diamond_helmet");
    h.tick();
    assert_eq!(
        armour(&drain(&mut viewer)),
        [[network_id("minecraft:diamond_helmet"), 0, 0, 0]]
    );
    h.ticks(3);
    let packets = drain(&mut viewer);
    assert!(hands(&packets).is_empty() && armour(&packets).is_empty());

    h.hold(4, ItemStack::empty());
    h.tick();
    assert_eq!(hands(&drain(&mut viewer)), [(4, 0, 0)]);
}

/// Pages and container contents a viewer cannot see are not sent to it.
#[test]
fn bulky_item_data_is_not_shown_to_viewers() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let book = stack("minecraft:written_book", 1);
    let plain = book.user_data();
    h.hold(0, book.with_nbt(vec![1_u8; MAX_SHOWN_USER_DATA + 1]));
    h.tick();
    let shown: Vec<_> = drain(&mut viewer)
        .into_iter()
        .filter_map(|packet| match packet {
            McpePacketData::MobEquipmentPacket(hand)
                if hand.target_runtime_id.actor_runtime_id == SESSION =>
            {
                Some(hand.item)
            }
            _ => None,
        })
        .collect();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id, network_id("minecraft:written_book"));
    assert_eq!(shown[0].user_data_buffer, plain);
}

/// Putting a helmet on in the inventory screen is seen and heard.
#[test]
fn armour_put_on_in_the_inventory_sounds_for_viewers() {
    let mut h = harness(Difficulty::Normal);
    h.hold(0, stack("minecraft:iron_helmet", 1));
    let player = h.player;
    let net_id = {
        let main = h.world().get::<MainInventory>(player).unwrap();
        main.0.item(0).unwrap().net_id
    };
    h.world()
        .get_mut::<ContainerWindows>(player)
        .unwrap()
        .open(ScreenKind::Inventory);
    let mut viewer = h.viewer();
    h.hears(viewer.entity);
    drain(&mut viewer);

    let slot = |container_name, net_id_variant| ItemStackRequestCerealSlotInfoData {
        fullcontainername: FullContainerName {
            container_name,
            dynamic_id: None,
        },
        slot: 0,
        net_id_variant,
    };
    h.route(ItemStackRequestPacket {
        requests: vec![ItemStackRequestPacketDataRequestData {
            client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id: -1 },
            actions: vec![
                ItemStackRequestPacketDataRequestDataActionsItem::PlaceActionData(
                    ItemStackRequestCerealPlaceActionData {
                        amount: 1,
                        source: slot(EnumsContainerEnumName::Hotbarcontainer, net_id),
                        destination: slot(EnumsContainerEnumName::Armorcontainer, 0),
                        ..Default::default()
                    },
                ),
            ],
            ..Default::default()
        }],
    });
    h.ticks(3);
    let packets = drain(&mut viewer);
    assert_eq!(
        armour(&packets),
        [[network_id("minecraft:iron_helmet"), 0, 0, 0]]
    );
    let equipped: Vec<_> = sounds(&packets)
        .into_iter()
        .filter(|sound| sound.sound_event.starts_with("armor."))
        .collect();
    assert_eq!(equipped.len(), 1);
    assert_eq!(&*equipped[0].sound_event, "armor.equip_iron");
    assert_eq!(equipped[0].actor_unique_id, SESSION as i64);
}

fn image(side: u32) -> jolyne::valentine::types::SkinImage {
    jolyne::valentine::types::SkinImage {
        width: side,
        height: side,
        image_bytes: vec![7; (side * side * 4) as usize],
    }
}

fn new_skin(id: &str) -> SerializedSkinRef {
    SerializedSkinRef {
        id: id.into(),
        play_fab_id: "claimed".into(),
        resource_patch: r#"{"geometry":{"default":"geometry.humanoid.custom"}}"#.into(),
        image_data: image(64),
        geometry_data: r#"{"b":1, "a":0.5}"#.into(),
        cape_id: "-cape".into(),
        arm_size: jolyne::valentine::types::EnumsSharedTypespersonaArmSizeType::Slim,
        trusted_skin_flag: "true".into(),
        ..Default::default()
    }
}

fn skin_change(session: u64, skin: SerializedSkinRef) -> PlayerSkinPacket {
    PlayerSkinPacket {
        uuid: uuid(session).parse().unwrap(),
        serialized_skin: skin,
        localized_new_skin_name: "§4new".into(),
        localized_old_skin_name: "§4old".into(),
    }
}

/// The ids of the skins in the `PlayerSkin` packets.
fn skins(packets: &[McpePacketData]) -> Vec<String> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::PlayerSkinPacket(change) => {
                assert_eq!(change.uuid.to_string(), uuid(SESSION));
                Some(change.serialized_skin.id.to_string())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_skin_change_reaches_the_others_and_later_joiners() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    h.route(skin_change(SESSION, new_skin("second")));
    h.tick();
    let packets = drain(&mut viewer);
    let changes: Vec<_> = packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::PlayerSkinPacket(change) => Some(change),
            _ => None,
        })
        .collect();
    assert_eq!(changes.len(), 1);
    let shown = &changes[0].serialized_skin;
    assert_eq!(&*shown.id, "second");
    assert_eq!(shown.image_data, image(64));
    // Written as BDS writes a login's skin.
    assert_eq!(&*shown.geometry_data, "{\"a\":0.50,\"b\":1}\n");
    assert_eq!(&*shown.geometry_data_min_engine_version, "0.0.0");
    assert_eq!(&*shown.full_id, "second-cape");
    assert_eq!(&*shown.play_fab_id, "", "not the client's to claim");
    assert_eq!(&*shown.trusted_skin_flag, "false");
    assert_eq!(&*changes[0].localized_new_skin_name, "");
    assert!(skins(&h.drain()).is_empty(), "not echoed");

    let mut late = join(&mut h.server, 9, "Late", HOME - DVec3::X, None);
    h.tick();
    let listed = drain(&mut late).into_iter().any(|packet| {
        matches!(packet, McpePacketData::PlayerListPacket(list)
            if list.entries.iter().any(|entry| matches!(entry,
                PlayerListPacketEntriesItem::AddEntry(entry)
                    if entry.uuid.to_string() == uuid(SESSION)
                        && &*entry.serialized_skin.id == "second")))
    });
    assert!(listed, "a late joiner's player list has the new skin");
}

/// Skins that could break other clients, and another player's, change
/// nothing.
#[test]
fn hostile_skins_are_refused() {
    let broken = |change: fn(&mut SerializedSkinRef)| {
        let mut skin = new_skin("broken");
        change(&mut skin);
        skin
    };
    let cases = [
        broken(|skin| skin.id = "".into()),
        broken(|skin| skin.image_data.width = 128),
        broken(|skin| skin.image_data = image(0)),
        broken(|skin| {
            skin.image_data.width = u32::MAX;
            skin.image_data.height = u32::MAX;
        }),
        broken(|skin| {
            skin.image_data = jolyne::valentine::types::SkinImage {
                width: 1,
                height: 4096,
                image_bytes: vec![0; 4 * 4096],
            }
        }),
        broken(|skin| skin.cape_image_data.height = 32),
        broken(|skin| skin.resource_patch = "geometry".into()),
        broken(|skin| skin.geometry_data = "{\"a\":".into()),
        broken(|skin| {
            skin.geometry_data =
                format!("{{\"a\":{}{}}}", "[".repeat(100_000), "]".repeat(100_000)).into()
        }),
        broken(|skin| {
            skin.animated_image_data = vec![
                jolyne::valentine::types::AnimatedImageData {
                    skin_image: image(1),
                    ..Default::default()
                };
                33
            ]
        }),
        broken(|skin| {
            skin.animated_image_data = vec![jolyne::valentine::types::AnimatedImageData {
                skin_image: image(1),
                frames: f32::NAN,
                ..Default::default()
            }]
        }),
        broken(|skin| skin.animation_data = "x".repeat(MAX_SKIN_BYTES).into()),
    ];
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let player = h.player;
    for (index, skin) in cases.into_iter().enumerate() {
        h.world().entity_mut(player).remove::<NextSkinChange>();
        h.route(skin_change(SESSION, skin));
        h.tick();
        assert!(skins(&drain(&mut viewer)).is_empty(), "case {index}");
    }
    h.route(skin_change(VIEWER, new_skin("theirs")));
    h.ticks(2);
    let packets = drain(&mut viewer);
    assert!(
        !packets
            .iter()
            .any(|packet| matches!(packet, McpePacketData::PlayerSkinPacket(_)))
    );
    for of in [player, viewer.entity] {
        let entry = h.world().get::<RosterEntry>(of).unwrap();
        assert!(!["broken", "theirs"].contains(&&*entry.0.serialized_skin.id));
    }
}

/// A client that changes its skin all the time costs the others one skin per
/// [`SKIN_CHANGE_TICKS`], and they end up with its newest one.
#[test]
fn skin_changes_are_rate_limited_and_the_newest_wins() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    h.route(skin_change(SESSION, new_skin("first")));
    h.tick();
    assert_eq!(skins(&drain(&mut viewer)), ["first"]);
    for index in 0..10 {
        h.route(skin_change(SESSION, new_skin(&format!("later-{index}"))));
        h.tick();
    }
    assert!(skins(&drain(&mut viewer)).is_empty());
    h.ticks(SKIN_CHANGE_TICKS as usize);
    assert_eq!(skins(&drain(&mut viewer)), ["later-9"]);
}

fn bite(target: u64, data: i32) -> ActorEventPacket {
    ActorEventPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: target,
        },
        event_id: EnumsActorEvent::Feed,
        data,
        fire_at_position: None,
    }
}

/// `(player, data)` of the bites.
fn bites(packets: &[McpePacketData]) -> Vec<(u64, i32)> {
    packets
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::ActorEventPacket(event) if event.event_id == EnumsActorEvent::Feed => {
                Some((event.target_runtime_id.actor_runtime_id, event.data))
            }
            _ => None,
        })
        .collect()
}

/// Bites reach the viewers only while the server has the player eating, and
/// name the item it eats; a client that repeats them runs out of relays.
#[test]
fn bites_are_relayed_only_while_eating_and_bounded() {
    let mut h = harness(Difficulty::Normal);
    h.hold(0, stack("minecraft:bread", 3));
    let player = h.player;
    h.world().get_mut::<Hunger>(player).unwrap().food_level = 5;
    let mut viewer = h.viewer();

    h.route(bite(SESSION, 123));
    h.tick();
    assert!(bites(&drain(&mut viewer)).is_empty(), "not eating");

    h.route(InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            ItemUseInventoryTransaction {
                action_type: EnumsItemUseInventoryTransactionActionType::Use,
                ..Default::default()
            },
        )),
        ..Default::default()
    });
    h.tick();
    h.route(bite(VIEWER, 123));
    h.route(ActorEventPacket {
        event_id: EnumsActorEvent::Death,
        ..bite(SESSION, 0)
    });
    h.route(bite(SESSION, 123));
    h.tick();
    let bread = i32::from(network_id("minecraft:bread")) << 16;
    let packets = drain(&mut viewer);
    assert_eq!(bites(&packets), [(SESSION, bread)]);
    assert_eq!(actor_events(&packets, SESSION), [EnumsActorEvent::Feed]);
    assert!(bites(&h.drain()).is_empty());

    for _ in 0..10 * RELAY_BURST {
        h.route(bite(SESSION, 123));
    }
    let relayed = bites(&drain(&mut viewer)).len();
    assert!(
        (1..=RELAY_BURST as usize).contains(&relayed),
        "{relayed} relayed"
    );
}

/// A client's sound would play at every player around it, whatever it names.
#[test]
fn client_sounds_are_not_relayed() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    h.hears(viewer.entity);
    drain(&mut viewer);
    h.route(LevelSoundEventPacket {
        sound_event: "mob.enderdragon.death".into(),
        is_global: true,
        ..Default::default()
    });
    h.ticks(3);
    assert!(
        !sounds(&drain(&mut viewer))
            .iter()
            .any(|sound| &*sound.sound_event == "mob.enderdragon.death")
    );
}

/// The knocked-up player of the BDS 1.26.51 race captures lands with `land`
/// at the feet it had before the input that landed, its data the block. One
/// that hurts and a step's height do not sound so.
#[test]
fn a_harmless_landing_sounds_where_the_last_input_was() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    h.hears(viewer.entity);
    h.drain();
    drain(&mut viewer);

    h.put(HOME + DVec3::Y * 1.5);
    let mut before = h.feet();
    while !h.idle() {
        before = h.feet();
        assert!(before.y > GROUND, "still falling");
    }
    h.ticks(2);
    let stone = crate::registry::block::BlockNetworkIds::Hashed.to_wire(*blocks::STONE) as i32;
    for packets in [h.drain(), drain(&mut viewer)] {
        let landings: Vec<_> = sounds(&packets)
            .into_iter()
            .filter(|sound| &*sound.sound_event == "land")
            .collect();
        assert_eq!(landings.len(), 1);
        let land = landings[0];
        assert!((f64::from(land.position.y) - before.y).abs() < 1.0e-3);
        // A 1.5 block fall's last height above the floor in the captures.
        assert!((f64::from(land.position.y) - GROUND - 0.355).abs() < 1.0e-2);
        assert_eq!(land.data, stone);
        assert_eq!(&*land.actor_identifier, "minecraft:player");
        assert_eq!(land.actor_unique_id, SESSION as i64);
    }

    for (height, landing) in [(10, "fall.big"), (1, "")] {
        h.set_health(20.0);
        h.fall(HOME, height);
        h.ticks(2);
        let packets = h.drain();
        let names: Vec<&str> = sounds(&packets)
            .iter()
            .map(|sound| &*sound.sound_event)
            .collect();
        assert!(!names.contains(&"land"), "{height}: {names:?}");
        assert!(landing.is_empty() || names.contains(&landing), "{names:?}");
    }
}

fn give(target: u64, level: i32, abilities: u32) -> RequestPermissionsPacket {
    RequestPermissionsPacket {
        target_player_ids_raw_id: target as i64,
        player_permission_level: level,
        custom_permission_flags: abilities as u16,
    }
}

/// The permission level and base abilities last sent for the player with id
/// `of`.
fn shown_access(packets: &[McpePacketData], of: u64) -> Option<(EnumsPlayerPermissionLevel, u32)> {
    packets.iter().rev().find_map(|packet| match packet {
        McpePacketData::UpdateAbilitiesPacket(update)
            if update.data.target_player_raw_id == of as i64 =>
        {
            Some((
                update.data.player_permissions,
                update.data.layers.last()?.ability_values,
            ))
        }
        _ => None,
    })
}

#[test]
fn an_operator_gives_levels_and_nobody_else_does() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let alex = viewer.entity;

    // A member asks, for itself and for another: shown what stays.
    for (target, level) in [(SESSION, 2), (VIEWER, 2), (VIEWER, 0)] {
        h.route(give(target, level, 0));
        assert_eq!(
            shown_access(&h.drain(), target),
            Some((EnumsPlayerPermissionLevel::Member, 0x3F))
        );
    }
    assert_eq!(shown_access(&drain(&mut viewer), VIEWER), None);
    assert!(h.world().get::<Operator>(alex).is_none());

    h.insert(Operator);
    h.route(give(VIEWER, 0, 0xFFFF));
    let visitor = Some((EnumsPlayerPermissionLevel::Visitor, 0));
    assert_eq!(shown_access(&drain(&mut viewer), VIEWER), visitor);
    assert_eq!(shown_access(&h.drain(), VIEWER), visitor);

    // Custom: the picked abilities, none that cannot be given.
    let picked = Ability::Mine.bit() | Ability::OpenContainers.bit();
    h.route(give(VIEWER, 3, picked | 0xFF00));
    assert_eq!(
        shown_access(&drain(&mut viewer), VIEWER),
        Some((EnumsPlayerPermissionLevel::Custom, picked))
    );
    assert!(h.world().get::<Operator>(alex).is_none());

    // Not a level, not a player, not its own.
    for request in [
        give(VIEWER, 4, 0),
        give(VIEWER, -1, 0),
        give(77, 2, 0),
        give(SESSION, 0, 0),
    ] {
        h.route(request);
    }
    assert_eq!(access_of(h.world(), alex).abilities, picked);
    let player = h.player;
    assert!(h.world().get::<Operator>(player).is_some());

    // A custom player with operator commands runs commands and still gives
    // nobody a level.
    h.route(give(VIEWER, 3, Ability::OperatorCommands.bit()));
    assert!(h.world().get::<Operator>(alex).is_some());
    h.server.route_packet(VIEWER, McpePacketArgs, {
        let mut buf = BytesMut::new();
        McpePacket::from(give(VIEWER, 2, 0))
            .data
            .encode_inner(&mut buf, 0, 0)
            .unwrap();
        BorrowedMcpePacket::decode_inner(&mut buf.freeze()).unwrap()
    });
    assert_eq!(
        access_of(h.world(), alex).level,
        EnumsPlayerPermissionLevel::Custom
    );
}

/// What a custom player lost does not come back when it rejoins.
#[test]
fn a_restricted_player_rejoins_restricted() {
    let mut h = harness(Difficulty::Normal);
    let viewer = h.viewer();
    h.insert(Operator);
    let alex = viewer.entity;
    h.route(give(VIEWER, 2, 0));
    assert!(h.world().get::<Operator>(alex).is_some());
    h.route(give(VIEWER, 3, Ability::Mine.bit()));
    h.server.despawn_player(VIEWER);
    h.tick();
    let back = join(&mut h.server, VIEWER, "Alex", HOME + DVec3::X, None);
    let access = access_of(h.world(), back.entity);
    assert_eq!(access.level, EnumsPlayerPermissionLevel::Visitor);
    assert_eq!(access.abilities, 0);
}

/// The server refuses what a visitor's client would not offer: breaking,
/// opening and hitting.
#[test]
fn a_visitor_changes_nothing() {
    let mut h = harness(Difficulty::Normal);
    let viewer = h.viewer();
    let table = HOME.floor().as_ivec3() + IVec3::new(0, 0, 1);
    let crafting_table = crate::registry::BlockRegistry::vanilla()
        .default_state_id_by_name("minecraft:crafting_table")
        .unwrap();
    h.set_block(table, crafting_table);
    h.set_mode(GameMode::Creative);
    let player = h.player;
    let at = BlockPos {
        x: table.x,
        y: table.y,
        z: table.z,
    };

    for (level, allowed) in [
        (PermissionLevel::Visitor, false),
        (PermissionLevel::Member, true),
    ] {
        crate::command::exec::give_level(h.world(), player, level);
        h.drain();
        h.world().resource_mut::<EventBuffer>().drain();

        h.route(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(ItemUseInventoryTransaction {
                    action_type: EnumsItemUseInventoryTransactionActionType::Place,
                    position: at.clone(),
                    face: 1,
                    ..Default::default()
                }),
            ),
            ..Default::default()
        });
        h.tick();
        let opened = h
            .drain()
            .iter()
            .any(|packet| matches!(packet, McpePacketData::ContainerOpenPacket(_)));
        assert_eq!(opened, allowed, "{level}: opens the table");

        let position = reported(h.feet());
        h.route(PlayerAuthInputPacket {
            position: Vec3 {
                x: position.x as f32,
                y: position.y as f32,
                z: position.z as f32,
            },
            player_block_actions: Some(vec![PlayerBlockActionData {
                player_action_type: EnumsPlayerActionType::Startdestroyblock,
                position: at.clone(),
                facing: 1,
            }]),
            ..Default::default()
        });
        h.tick();
        let broke = h
            .world()
            .resource_mut::<EventBuffer>()
            .drain()
            .iter()
            .any(|event| matches!(event, ServerEvent::BlockBreak { .. }));
        assert_eq!(broke, allowed, "{level}: breaks the table");

        let eye = eyes(h.feet());
        let before = h.world().get::<Health>(viewer.entity).unwrap().current;
        h.route(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseOnActorInventoryTransaction(
                ItemUseOnActorInventoryTransaction {
                    runtime_id: ActorRuntimeId {
                        actor_runtime_id: VIEWER,
                    },
                    action_type: EnumsItemUseOnActorInventoryTransactionActionType::Attack,
                    from_position: Vec3 {
                        x: eye.x as f32,
                        y: eye.y as f32,
                        z: eye.z as f32,
                    },
                    ..Default::default()
                },
            ),
            ..Default::default()
        });
        h.tick();
        let hurt = h.world().get::<Health>(viewer.entity).unwrap().current < before;
        assert_eq!(hurt, allowed, "{level}: hurts Alex");
    }
}

/// The settings screen changes the world for operators; a member is told
/// what stays.
#[test]
fn the_settings_screen_is_for_operators() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let difficulties = |packets: &[McpePacketData]| -> Vec<u32> {
        packets
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::SetDifficultyPacket(set) => Some(set.difficulty),
                _ => None,
            })
            .collect()
    };
    let game_types = |packets: &[McpePacketData]| -> Vec<EnumsGameType> {
        packets
            .iter()
            .filter_map(|packet| match packet {
                McpePacketData::UpdatePlayerGameTypePacket(update) => {
                    assert_eq!(update.targetplayer.actor_unique_id, SESSION as i64);
                    Some(update.player_game_type)
                }
                _ => None,
            })
            .collect()
    };
    let creative = SetPlayerGameTypePacket {
        player_game_type: EnumsGameType::Creative,
    };
    let player = h.player;

    h.route(SetDifficultyPacket { difficulty: 3 });
    h.route(creative.clone());
    let packets = h.drain();
    assert_eq!(difficulties(&packets), [2]);
    assert_eq!(game_types(&packets), [EnumsGameType::Default]);
    let packets = drain(&mut viewer);
    assert!(difficulties(&packets).is_empty() && game_types(&packets).is_empty());
    assert_eq!(*h.world().resource::<Difficulty>(), Difficulty::Normal);
    assert_eq!(h.world().get::<GameMode>(player), Some(&GameMode::Survival));

    h.insert(Operator);
    h.route(SetDifficultyPacket { difficulty: 3 });
    h.route(creative);
    let packets = drain(&mut viewer);
    assert_eq!(difficulties(&packets), [3]);
    assert_eq!(game_types(&packets), [EnumsGameType::Creative]);
    assert_eq!(*h.world().resource::<Difficulty>(), Difficulty::Hard);
    assert_eq!(h.world().get::<GameMode>(player), Some(&GameMode::Creative));

    h.drain();
    h.route(SetDifficultyPacket { difficulty: 4 });
    h.route(SetPlayerGameTypePacket {
        player_game_type: EnumsGameType::Unknown(77),
    });
    assert_eq!(difficulties(&h.drain()), [3]);
    assert!(difficulties(&drain(&mut viewer)).is_empty());
    assert_eq!(h.world().get::<GameMode>(player), Some(&GameMode::Creative));
}

/// Flying is granted in a game mode that flies; any other request is
/// answered with the abilities the player has.
#[test]
fn abilities_are_not_the_clients_to_take() {
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    let ask = |ability: i32| RequestAbilityPacket {
        ability,
        value_type: EnumsRequestAbilityPacketPayloadType::Bool,
        bool: true,
        float: 0.0,
    };
    let flies = |h: &mut Harness| {
        h.world()
            .get::<crate::entity::components::PlayerState>(player)
            .unwrap()
            .flying
    };
    for ability in [Ability::Flying as i32, 17, 11, -1, i32::MAX] {
        h.route(ask(ability));
        assert_eq!(
            shown_access(&h.drain(), SESSION),
            Some((EnumsPlayerPermissionLevel::Member, 0x3F)),
            "{ability}"
        );
    }
    assert!(!flies(&mut h));
    h.set_mode(GameMode::Creative);
    h.route(ask(Ability::Flying as i32));
    assert!(flies(&mut h));
    assert_eq!(shown_access(&h.drain(), SESSION), None);
}
