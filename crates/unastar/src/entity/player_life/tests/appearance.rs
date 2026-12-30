//! What another player sees and hears of a player: equipment, skins,
//! relayed actions and landings, and what an operator may change.

use super::*;
use crate::command::Operator;
use crate::command::exec::PermissionLevel;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::components::{
    ArmourInventory, ContainerWindows, HeldSlot, Hunger, MainInventory, OffhandSlot, ScreenKind,
};
use crate::entity::mob::constants::HURT_TICKS;
use crate::item::ItemStack;
use crate::item::test_support::stack;
use crate::server::game::appearance::equipment::MAX_SHOWN_USER_DATA;
use crate::server::game::appearance::skin::{
    NextSkinChange, SKIN_CHANGE_TICKS, SkinChecks, WaitingSkin,
};
use crate::server::game::client_packets::limits::RELAY_BURST;
use crate::server::game::client_packets::permissions::{Ability, Access, access_of, set_access};
use crate::server::game::roster::{MAX_SKIN_BYTES, RosterEntry};
use jolyne::valentine::types::{
    BlockPos, EnumsContainerEnumName, EnumsGameType, EnumsItemUseInventoryTransactionActionType,
    EnumsItemUseOnActorInventoryTransactionActionType, EnumsPlayerActionType,
    EnumsPlayerPermissionLevel, EnumsRequestAbilityPacketPayloadType,
    EnumsSharedTypespersonaPieceType, EnumspersonaAnimatedTextureType, FullContainerName,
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

    /// The client says it holds hotbar slot `slot`, naming an item it does
    /// not have.
    fn report_hand(&mut self, slot: u8) {
        self.route(MobEquipmentPacket {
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

    /// Ticks until no skin of the player waits and none is being checked.
    fn settle_skins(&mut self) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let player = self.player;
        loop {
            self.tick();
            let world = self.world();
            if world.get::<WaitingSkin>(player).is_none()
                && !world.resource::<SkinChecks>().is_busy()
            {
                return;
            }
            assert!(std::time::Instant::now() < deadline, "never checked");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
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

/// What a player has in its hand as others first see it, byte for byte as BDS 1.26.51
/// sent it for the same stacks (the joins of `conservation_1`, `dimensions-answers`,
/// `-beds`, `-end` and `-pearl-chunk`, and `recipes-join2`).
#[test]
fn a_new_viewer_is_told_the_held_item_as_on_bds() {
    let mut h = harness(Difficulty::Normal);
    for (viewer, (item, count, bds)) in (VIEWER..).zip([
        ("oak_log", 2, "110002000000a3fce989030a00000000000000000000"),
        ("sand", 23, "0c0017000000e3f28d420a00000000000000000000"),
        ("chest", 10, "36000a0000008e8695e40b0a00000000000000000000"),
        (
            "glowstone",
            4,
            "590004000000e4f6e7b2080a00000000000000000000",
        ),
        ("beehive", 1, "25ff01000000ff92ded6010a00000000000000000000"),
        (
            "grindstone",
            1,
            "3dff01000000b8a5b4de030a00000000000000000000",
        ),
        ("potato", 64, "180140000000000a00000000000000000000"),
        ("gold_ingot", 48, "340130000000000a00000000000000000000"),
        ("ender_pearl", 15, "a9010f000000000a00000000000000000000"),
        ("ender_eye", 3, "b50103000000000a00000000000000000000"),
        (
            "diamond_sword",
            1,
            "3e0101000000001cffff010a000003060044616d61676500000000000000000000000000",
        ),
    ]) {
        // By `/give`, as BDS's players got theirs: a sword then has its `Damage` 0.
        h.hold(0, ItemStack::empty());
        let line = format!("give Steve {item} {count}");
        super::rules::console(&mut h, &line);
        h.tick();
        let name = format!("Viewer{viewer}");
        let mut joined = join(&mut h.server, viewer, &name, HOME + DVec3::X, None);
        h.tick();
        let held = drain(&mut joined)
            .into_iter()
            .find_map(|packet| match packet {
                McpePacketData::AddPlayerPacket(add)
                    if add.target_runtime_id.actor_runtime_id == SESSION =>
                {
                    Some(add.carried_item)
                }
                _ => None,
            })
            .expect("it sees Steve");
        let bytes = crate::server::game::client_packets::tests::encode(&held);
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, bds, "{item}");
    }
}

/// A selection reaches the viewers as it happens for the first four of a tick
/// (the first of all, of the empty hand they know, not at all) and then once at its
/// end, however often the client scrolled, and shows the server's item, not the one the
/// client names. Armour follows the server's inventory.
#[test]
fn viewers_see_few_equipment_changes_a_tick() {
    let mut h = harness(Difficulty::Normal);
    h.hold(4, stack("minecraft:iron_pickaxe", 1));
    let mut viewer = h.viewer();

    for slot in (0..60).map(|step| step % 9).chain([4]) {
        h.report_hand(slot);
    }
    h.tick();
    let player = h.player;
    assert_eq!(h.world().get::<HeldSlot>(player).unwrap().0, 4);
    assert_eq!(
        hands(&drain(&mut viewer)),
        [
            (1, 0, 0),
            (2, 0, 0),
            (3, 0, 0),
            (4, 0, network_id("minecraft:iron_pickaxe"))
        ]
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

    // The last of a stack placed: reported in the tick that reads the click,
    // taken from the hand when that tick is over.
    h.report_hand(4);
    h.tick();
    h.hold(4, ItemStack::empty());
    h.tick();
    assert_eq!(
        hands(&drain(&mut viewer)),
        [(4, 0, network_id("minecraft:iron_pickaxe")), (4, 0, 0)]
    );

    // An item put in the off hand is reported for that window; it selects
    // no hotbar slot.
    h.route(MobEquipmentPacket {
        target_runtime_id: ActorRuntimeId {
            actor_runtime_id: SESSION,
        },
        slot: 1,
        selected_slot: 1,
        container_id: OFFHAND_WINDOW,
        ..Default::default()
    });
    h.tick();
    assert_eq!(h.world().get::<HeldSlot>(player).unwrap().0, 4);
}

/// BDS 1.26.51, both relay captures: a guest whose client reports no hand
/// gets a book and quill into its held slot by `/replaceitem`, and the host
/// beside it is sent no `MobEquipment` in the ten seconds after. (The next
/// player to see the guest is shown what it holds now: ours.)
#[test]
fn a_held_item_the_client_does_not_report_is_not_shown_like_bds() {
    use crate::server::game::client_packets::tests::PROTOCOL;
    for run in ["relay", "relay-first"] {
        let session = |name: &str| -> (f64, Vec<(u64, f64, String, String)>) {
            let read = |file: &str| {
                std::fs::read_to_string(format!("{PROTOCOL}/{run}/{name}/{file}")).unwrap()
            };
            let about: serde_json::Value = serde_json::from_str(&read("session.json")).unwrap();
            let timeline = serde_json::from_str(&read("timeline.json")).unwrap();
            (about["started_unix"].as_f64().unwrap() * 1000.0, timeline)
        };
        let (guest_start, guest) = session("guest");
        let (host_start, host) = session("host");
        // The guest's script sends it right after its last swing.
        let swung = guest
            .iter()
            .rposition(|(_, _, dir, name)| dir == "c2s" && name == "AnimatePacket")
            .unwrap();
        let replaced = guest[swung..]
            .iter()
            .find(|(_, _, dir, name)| dir == "c2s" && name == "CommandRequestPacket")
            .unwrap();
        let at = replaced.1 + guest_start - host_start;
        assert!(
            !guest
                .iter()
                .any(|(_, _, dir, name)| dir == "c2s" && name == "MobEquipmentPacket")
        );
        // Long enough for ten answers; a mob's equipment comes later.
        assert!(
            !host
                .iter()
                .any(|(_, t, _, name)| name == "MobEquipmentPacket"
                    && (at - 500.0..at + 10_000.0).contains(t)),
            "{run}"
        );
    }

    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    h.insert(Operator);
    let player = h.player;
    let output = crate::command::run_as_player(
        h.world(),
        player,
        "/replaceitem entity @s slot.hotbar 0 writable_book",
    );
    assert!(output.unwrap().is_success());
    h.ticks(3);
    assert!(hands(&drain(&mut viewer)).is_empty());

    let mut late = join(&mut h.server, 9, "Late", HOME - DVec3::X, None);
    h.tick();
    let shown = drain(&mut late)
        .into_iter()
        .find_map(|packet| match packet {
            McpePacketData::AddPlayerPacket(add)
                if add.target_runtime_id.actor_runtime_id == SESSION =>
            {
                Some(add.carried_item.id)
            }
            _ => None,
        });
    let book = network_id("minecraft:writable_book");
    assert_eq!(shown, Some(book));

    // An ordinary client reports the item it got, and then it is shown.
    h.report_hand(0);
    h.tick();
    assert_eq!(hands(&drain(&mut viewer)), [(0, 0, book)]);
}

/// Pages and container contents a viewer cannot see are not sent to it.
#[test]
fn bulky_item_data_is_not_shown_to_viewers() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let book = stack("minecraft:written_book", 1);
    let plain = book.user_data();
    h.hold(0, book.with_nbt(vec![1_u8; MAX_SHOWN_USER_DATA + 1]));
    h.report_hand(0);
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
                        source: slot(EnumsContainerEnumName::HotbarContainer, net_id),
                        destination: slot(EnumsContainerEnumName::ArmorContainer, 0),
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
        image_bytes: vec![7; (side * side * 4) as usize].into(),
    }
}

fn new_skin(id: &str) -> SerializedSkinRef {
    SerializedSkinRef {
        id: id.into(),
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
    h.settle_skins();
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

/// Skins are the whole server's: one changed in a dimension is seen in the
/// others, both ways.
#[test]
fn a_skin_change_reaches_the_other_dimensions() {
    use crate::dimension::Dimension;
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h
        .server
        .in_dimension(Dimension::Nether, |server| {
            join(server, VIEWER, "Alex", HOME, None)
        })
        .expect("the server runs the Nether");
    h.route(skin_change(SESSION, new_skin("here")));
    h.settle_skins();
    h.tick();
    assert_eq!(skins(&drain(&mut viewer)), ["here"]);

    h.drain();
    h.route_as(VIEWER, skin_change(VIEWER, new_skin("there")));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let changed = loop {
        h.tick();
        let change = h.drain().into_iter().find_map(|packet| match packet {
            McpePacketData::PlayerSkinPacket(change) => Some(change),
            _ => None,
        });
        if let Some(change) = change {
            break change;
        }
        assert!(std::time::Instant::now() < deadline, "never shown");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    assert_eq!(&*changed.serialized_skin.id, "there");
    assert_eq!(changed.uuid.to_string(), uuid(VIEWER));
    assert!(skins(&drain(&mut viewer)).is_empty(), "not echoed");
}

fn piece(
    piece_type: EnumsSharedTypespersonaPieceType,
) -> jolyne::valentine::types::SerializedPersonaPieceHandle {
    jolyne::valentine::types::SerializedPersonaPieceHandle {
        piece_type,
        ..Default::default()
    }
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
                height: 8192,
                image_bytes: vec![0; 4 * 8192].into(),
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
        // 125,000 numbers took a quarter of a second to write.
        broken(|skin| {
            skin.geometry_data = format!("{{\"a\":[{}1]}}", "1e9,".repeat(125_000)).into()
        }),
        // Values a login cannot name.
        broken(|skin| {
            skin.animated_image_data = vec![jolyne::valentine::types::AnimatedImageData {
                skin_image: image(1),
                animated_texture_type: EnumspersonaAnimatedTextureType::Unknown(4),
                ..Default::default()
            }]
        }),
        broken(|skin| skin.persona_pieces = vec![piece(EnumsSharedTypespersonaPieceType::Hands)]),
        broken(|skin| {
            skin.persona_pieces = vec![piece(EnumsSharedTypespersonaPieceType::Unsupported)]
        }),
        broken(|skin| {
            skin.persona_pieces = vec![piece(EnumsSharedTypespersonaPieceType::UnknownValue(99))]
        }),
    ];
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let player = h.player;
    for (index, skin) in cases.into_iter().enumerate() {
        h.world().entity_mut(player).remove::<NextSkinChange>();
        h.route(skin_change(SESSION, skin));
        h.settle_skins();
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

/// The game loop hands a skin over and goes on; what the check finds is
/// applied when it is there, and nothing of the skin before.
#[test]
fn skins_are_checked_off_the_game_loop() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let (checks, mut jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    h.route(skin_change(SESSION, new_skin("slow")));
    h.ticks(3);
    let job = jobs.try_recv().expect("handed over");
    assert!(jobs.try_recv().is_err(), "once");
    assert!(skins(&drain(&mut viewer)).is_empty());
    let player = h.player;
    let kept = |h: &mut Harness| {
        let entry = h.world().get::<RosterEntry>(player).unwrap();
        entry.0.serialized_skin.id.to_string()
    };
    assert_ne!(kept(&mut h), "slow");
    assert!(done.send(job.check()).is_ok());
    h.tick();
    assert_eq!(skins(&drain(&mut viewer)), ["slow"]);
    assert_eq!(kept(&mut h), "slow");

    // A player that leaves meanwhile is forgotten.
    h.route_as(VIEWER, skin_change(VIEWER, new_skin("gone")));
    h.tick();
    let job = jobs.try_recv().expect("handed over");
    h.server.despawn_player(VIEWER);
    assert!(done.send(job.check()).is_ok());
    h.ticks(2);
    assert!(
        !h.drain()
            .iter()
            .any(|packet| matches!(packet, McpePacketData::PlayerSkinPacket(_)))
    );
}

/// A client that changes its skin all the time costs one check per
/// [`SKIN_CHANGE_TICKS`], and the others end up with its newest one.
#[test]
fn skin_changes_are_rate_limited_and_the_newest_wins() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let (checks, mut jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    h.route(skin_change(SESSION, new_skin("first")));
    h.tick();
    assert!(done.send(jobs.try_recv().unwrap().check()).is_ok());
    for index in 0..10 {
        h.route(skin_change(SESSION, new_skin(&format!("later-{index}"))));
        h.tick();
    }
    assert_eq!(skins(&drain(&mut viewer)), ["first"]);
    h.ticks(SKIN_CHANGE_TICKS as usize - 11);
    assert!(jobs.try_recv().is_err(), "its turn has not come");
    h.tick();
    assert!(done.send(jobs.try_recv().unwrap().check()).is_ok());
    assert!(jobs.try_recv().is_err(), "only the newest");
    h.tick();
    assert_eq!(skins(&drain(&mut viewer)), ["later-9"]);
}

/// The id of the skin the others are shown for a player.
fn shown_skin(h: &mut Harness, of: Entity) -> String {
    let entry = h.world().get::<RosterEntry>(of).unwrap();
    entry.0.serialized_skin.id.to_string()
}

/// Players join, change their skin and leave, again and again, while the thread
/// is stuck on one. A skin waits on its player and goes with it, so what is held
/// is one for each player online and the one the thread has.
#[test]
fn players_who_left_leave_no_skins_waiting() {
    let mut h = harness(Difficulty::Normal);
    let (checks, mut jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    let waiting = |h: &mut Harness| {
        let world = h.world();
        world.query::<&WaitingSkin>().iter(world).count()
    };
    for round in 0..20 {
        let guests = [VIEWER, VIEWER + 1].map(|session| {
            let at = HOME + DVec3::X * (session - SESSION) as f64;
            let guest = join(&mut h.server, session, &format!("Guest{session}"), at, None);
            for change in 0..3 {
                let skin = new_skin(&format!("{round}-{change}"));
                h.route_as(session, skin_change(session, skin));
            }
            (session, guest)
        });
        h.tick();
        assert!(waiting(&mut h) <= guests.len(), "round {round}");
        for (session, _) in &guests {
            h.server.despawn_player(*session);
        }
        // The runtime gives a leaver's place to another connection only now.
        assert_eq!(waiting(&mut h), 0, "round {round}");
        assert_eq!(
            jobs.len(),
            1,
            "round {round}: the thread gets no second one"
        );
        h.tick();
    }

    // The skin the thread has is of a player long gone. Then it is free again.
    assert!(done.send(jobs.try_recv().unwrap().check()).is_ok());
    h.route(skin_change(SESSION, new_skin("after")));
    h.tick();
    assert!(
        done.send(jobs.try_recv().expect("handed over").check())
            .is_ok()
    );
    h.tick();
    let player = h.player;
    assert_eq!(shown_skin(&mut h, player), "after");
}

/// One skin is checked at a time. Whose player began to wait first is next, also
/// when it has sent a newer one since.
#[test]
fn skins_are_checked_in_the_order_their_players_began_to_wait() {
    let mut h = harness(Difficulty::Normal);
    let viewer = h.viewer();
    let third = join(&mut h.server, VIEWER + 1, "Third", HOME - DVec3::X, None);
    let (checks, mut jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    for (session, id) in [
        (SESSION, "first"),
        (VIEWER + 1, "third-old"),
        (VIEWER, "viewer"),
        (VIEWER + 1, "third-new"),
    ] {
        h.route_as(session, skin_change(session, new_skin(id)));
        h.tick();
    }
    let order = [
        (h.player, "first"),
        (third.entity, "third-new"),
        (viewer.entity, "viewer"),
    ];
    for checked in 1..=order.len() {
        assert_eq!(jobs.len(), 1, "one at a time");
        assert!(done.send(jobs.try_recv().unwrap().check()).is_ok());
        h.tick();
        for (index, (player, id)) in order.into_iter().enumerate() {
            assert_eq!(shown_skin(&mut h, player) == id, index < checked, "{id}");
        }
    }
}

/// A thread that ended over a skin does not keep the others waiting.
#[test]
fn a_checking_thread_that_ended_is_replaced() {
    let mut h = harness(Difficulty::Normal);
    let viewer = h.viewer();
    let (checks, jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    h.route(skin_change(SESSION, new_skin("lost")));
    h.tick();
    assert_eq!(jobs.len(), 1);
    drop((jobs, done));
    h.route_as(VIEWER, skin_change(VIEWER, new_skin("next")));
    h.settle_skins();
    assert_eq!(shown_skin(&mut h, viewer.entity), "next");
}

fn large_skin(id: &str) -> SerializedSkinRef {
    SerializedSkinRef {
        image_data: image(640),
        ..new_skin(id)
    }
}

/// A large skin is copied for one receiver a tick at most, and each gets it
/// once.
#[test]
fn a_large_skin_goes_out_one_receiver_at_a_time() {
    let mut h = harness(Difficulty::Normal);
    let mut others: Vec<Joined> = (VIEWER..VIEWER + 4)
        .map(|session| {
            let at = HOME + DVec3::X * (session - SESSION) as f64;
            join(&mut h.server, session, &format!("Other{session}"), at, None)
        })
        .collect();
    let (checks, mut jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    h.route(skin_change(SESSION, large_skin("large")));
    h.tick();
    let job = jobs.try_recv().expect("handed over");
    assert!(done.send(job.check()).is_ok());
    for other in &mut others {
        assert!(skins(&drain(other)).is_empty());
    }
    let mut got = vec![0; others.len()];
    for tick in 0..10 {
        h.tick();
        let mut sent = 0;
        for (other, got) in others.iter_mut().zip(&mut got) {
            let shown = skins(&drain(other));
            assert!(shown.iter().all(|id| id == "large"));
            sent += shown.len();
            *got += shown.len();
        }
        assert!(sent <= 1, "{sent} copies in tick {tick}");
    }
    assert_eq!(got, [1; 4]);
}

/// Those who get a skin in one tick share its encoding.
#[test]
fn a_skin_is_encoded_once_for_everybody_told_in_a_tick() {
    let mut h = harness(Difficulty::Normal);
    let mut others: Vec<Joined> = (VIEWER..VIEWER + 4)
        .map(|session| {
            let at = HOME + DVec3::X * (session - SESSION) as f64;
            join(&mut h.server, session, &format!("Other{session}"), at, None)
        })
        .collect();
    let (checks, mut jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    h.route(skin_change(SESSION, new_skin("shared")));
    h.tick();
    others.iter_mut().for_each(|other| drop(drain(other)));
    let job = jobs.try_recv().expect("handed over");
    assert!(done.send(job.check()).is_ok());
    h.tick();
    let told: Vec<_> = others
        .iter_mut()
        .flat_map(|other| other.rx.drain())
        .filter(|packet| matches!(packet.data, McpePacketData::PlayerSkinPacket(_)))
        .collect();
    assert_eq!(told.len(), 4);
    assert_eq!(crate::network::outbound::encodings(&told), 1);
}

/// The turn of a skin grows with its size, so that nobody can keep the
/// others' connections busy.
#[test]
fn a_large_skins_turn_is_longer() {
    let mut h = harness(Difficulty::Normal);
    let (checks, mut jobs, done) = SkinChecks::by_hand();
    h.world().insert_resource(checks);
    h.route(skin_change(SESSION, large_skin("large")));
    h.tick();
    assert!(done.send(jobs.try_recv().unwrap().check()).is_ok());
    h.route(skin_change(SESSION, new_skin("next")));
    // 1.6 MB take 26 turns of a small skin.
    h.ticks(3 * SKIN_CHANGE_TICKS as usize);
    assert!(jobs.try_recv().is_err());
    let player = h.player;
    h.world().entity_mut(player).remove::<NextSkinChange>();
    h.tick();
    assert!(jobs.try_recv().is_ok(), "it was only waiting");
}

/// A client whose connection has no room gets the skin once it has.
#[test]
fn a_skin_a_slow_client_missed_is_sent_later() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();
    let filler = McpePacket::from(SetDifficultyPacket { difficulty: 1 });
    {
        let session = h
            .world()
            .get::<crate::entity::components::PlayerSession>(viewer.entity)
            .unwrap();
        while session.outbound_tx.try_send(filler.clone().into()).is_ok() {}
    }
    h.route(skin_change(SESSION, new_skin("missed")));
    h.settle_skins();
    h.ticks(3);
    assert!(skins(&drain(&mut viewer)).is_empty());
    h.tick();
    assert_eq!(skins(&drain(&mut viewer)), ["missed"]);
    h.ticks(3);
    assert!(skins(&drain(&mut viewer)).is_empty());
}

/// The player lists of a join are built in one tick: a large skin is left out
/// of them and follows.
#[test]
fn large_skins_follow_the_player_lists_of_a_join() {
    /// The skin id a player list shows for `session`.
    fn listed(packets: &[McpePacketData], session: u64) -> Option<String> {
        packets.iter().rev().find_map(|packet| match packet {
            McpePacketData::PlayerListPacket(list) => {
                list.entries.iter().find_map(|entry| match entry {
                    PlayerListPacketEntriesItem::AddEntry(entry)
                        if entry.uuid.to_string() == uuid(session) =>
                    {
                        Some(entry.serialized_skin.id.to_string())
                    }
                    _ => None,
                })
            }
            _ => None,
        })
    }
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    let large = |id: &str| crate::server::game::roster::checked(large_skin(id)).unwrap();
    h.world()
        .get_mut::<RosterEntry>(player)
        .unwrap()
        .0
        .serialized_skin = large("steve");

    let mut entry = RosterEntry::new(
        uuid(VIEWER).parse().unwrap(),
        VIEWER as i64,
        "Alex",
        None,
        &jolyne::auth::ClientData::default(),
        0,
    );
    entry.0.serialized_skin = large("alex");
    let (outbound_tx, mut rx) = crate::network::outbound::channel(1 << 16);
    h.server
        .spawn_player_with_entry(
            PlayerSpawnData {
                session_id: VIEWER,
                display_name: "Alex".into(),
                xuid: None,
                uuid: Some(uuid(VIEWER)),
                runtime_id: VIEWER as i64,
                position: eyes(HOME + DVec3::X),
                outbound_tx,
                saved_data: None,
                chunk_radius: 2,
            },
            Some(entry),
        )
        .expect("valid player spawn");
    let mut alex = Vec::new();
    let mut steve = Vec::new();
    for _ in 0..6 {
        h.tick();
        alex.extend(std::iter::from_fn(|| {
            rx.try_recv().ok().map(|packet| packet.data)
        }));
        steve.extend(h.drain());
    }
    assert_eq!(listed(&alex, VIEWER).as_deref(), Some("alex"), "its own");
    assert_eq!(listed(&alex, SESSION).as_deref(), Some("plain"));
    assert_eq!(skins(&alex), ["steve"]);
    assert_eq!(listed(&steve, VIEWER).as_deref(), Some("plain"));
    let followed: Vec<&str> = steve
        .iter()
        .filter_map(|packet| match packet {
            McpePacketData::PlayerSkinPacket(change) => Some(&*change.serialized_skin.id),
            _ => None,
        })
        .collect();
    assert_eq!(followed, ["alex"]);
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

/// Bites reach the viewers and the player itself, as from BDS, whether it eats or not.
/// They name what the server has in its hand, whatever the client says. A client that
/// repeats them runs out of relays.
#[test]
fn bites_name_what_is_in_the_hand_and_are_bounded() {
    let mut h = harness(Difficulty::Normal);
    let mut watcher = h.viewer();
    h.drain();
    h.route(bite(SESSION, 123));
    for event_id in [EnumsActorEvent::Death, EnumsActorEvent::LoveHearts] {
        h.route(ActorEventPacket {
            event_id,
            ..bite(SESSION, 0)
        });
    }
    for packets in [h.drain(), drain(&mut watcher)] {
        assert_eq!(bites(&packets), [(SESSION, 0)]);
        assert_eq!(actor_events(&packets, SESSION), [EnumsActorEvent::Feed]);
    }
    h.hold(0, stack("minecraft:bread", 3));
    let player = h.player;
    h.world().get_mut::<Hunger>(player).unwrap().food_level = 5;
    let mut viewer = watcher;

    let bread = i32::from(network_id("minecraft:bread")) << 16;
    h.route(bite(SESSION, 123));
    h.tick();
    assert_eq!(bites(&drain(&mut viewer)), [(SESSION, bread)], "not eating");
    h.drain();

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
    let packets = drain(&mut viewer);
    assert_eq!(bites(&packets), [(SESSION, bread)]);
    assert_eq!(actor_events(&packets, SESSION), [EnumsActorEvent::Feed]);
    assert_eq!(bites(&h.drain()), [(SESSION, bread)]);

    for _ in 0..10 * RELAY_BURST {
        h.route(bite(SESSION, 123));
    }
    let relayed = bites(&drain(&mut viewer)).len();
    assert!(
        (1..=usize::try_from(RELAY_BURST).unwrap()).contains(&relayed),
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

/// The others hear a player of the BDS 1.26.51 race captures land with `land`
/// at the feet it had before the input that landed, its data the block; the
/// player itself is sent nothing. A landing that hurts and a one-block step
/// do not sound so.
#[test]
fn a_harmless_landing_sounds_where_the_last_input_was() {
    let mut h = harness(Difficulty::Normal);
    let mut viewer = h.viewer();

    h.put(HOME + DVec3::Y * 1.5);
    let mut before = h.feet();
    while !h.idle() {
        before = h.feet();
        assert!(before.y > GROUND, "still falling");
    }
    h.ticks(2);
    let lands = |packets: &[McpePacketData]| -> Vec<LevelSoundEventPacket> {
        sounds(packets)
            .into_iter()
            .filter(|sound| &*sound.sound_event == "land")
            .cloned()
            .collect()
    };
    assert!(lands(&h.drain()).is_empty(), "not to the player itself");
    let heard = lands(&drain(&mut viewer));
    assert_eq!(heard.len(), 1);
    let land = &heard[0];
    assert!((f64::from(land.position.y) - before.y).abs() < 1.0e-3);
    // A 1.5 block fall's last height above the floor in the captures.
    assert!((f64::from(land.position.y) - GROUND - 0.355).abs() < 1.0e-2);
    let stone = crate::registry::block::BlockNetworkIds::Hashed.to_wire(*blocks::STONE) as i32;
    assert_eq!(land.data, stone);
    assert_eq!(&*land.actor_identifier, "minecraft:player");
    assert_eq!(land.actor_unique_id, SESSION as i64);

    for height in [10, 1] {
        h.set_health(20.0);
        h.fall(HOME, height);
        h.ticks(2);
        assert!(lands(&drain(&mut viewer)).is_empty(), "{height} blocks");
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

    // No packet makes an operator or gives what only operators have.
    for request in [
        give(VIEWER, 2, 0),
        give(VIEWER, 3, 0xFF),
        give(VIEWER, 3, Ability::OperatorCommands.bit()),
        give(VIEWER, 3, Ability::Teleport.bit()),
    ] {
        h.drain();
        h.route(request);
        assert_eq!(
            shown_access(&h.drain(), VIEWER),
            Some((EnumsPlayerPermissionLevel::Custom, picked))
        );
        assert!(h.world().get::<Operator>(alex).is_none());
    }

    // A custom player with operator commands runs commands and still gives
    // nobody a level.
    let custom = Access::custom(Ability::OperatorCommands.bit());
    set_access(h.world(), alex, custom);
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
    crate::command::exec::give_level(h.world(), alex, PermissionLevel::Operator);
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
                player_action_type: EnumsPlayerActionType::StartDestroyBlock,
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

fn click(at: IVec3) -> InventoryTransactionPacket {
    InventoryTransactionPacket {
        transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(Box::new(
            ItemUseInventoryTransaction {
                action_type: EnumsItemUseInventoryTransactionActionType::Place,
                position: BlockPos {
                    x: at.x,
                    y: at.y,
                    z: at.z,
                },
                face: 1,
                ..Default::default()
            },
        )),
        ..Default::default()
    }
}

/// A player made a visitor with a chest open takes nothing more out of it;
/// a break stops and a sleeper gets up.
#[test]
fn a_player_that_loses_its_abilities_stops_what_it_was_doing() {
    use crate::entity::components::BreakingState;
    use crate::entity::player_life::sleep::Sleeping;
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    let at = HOME.floor().as_ivec3() + IVec3::Z;
    let placed = crate::command::execute(
        h.world(),
        crate::command::CommandSource::server(),
        &format!("/setblock {} {} {} chest", at.x, at.y, at.z),
    );
    assert!(placed.is_success());
    let diamonds = stack("minecraft:diamond", 5);
    assert!(crate::server::game::command_set_container_slot(
        h.world(),
        at,
        0,
        diamonds
    ));
    let left = |h: &mut Harness| {
        crate::server::game::command_container_slots(h.world(), at).unwrap()[0].clone()
    };
    h.route(click(at));
    h.tick();
    let opened = |packets: &[McpePacketData]| {
        packets
            .iter()
            .any(|packet| matches!(packet, McpePacketData::ContainerOpenPacket(_)))
    };
    assert!(opened(&h.drain()));

    let take = |h: &mut Harness, id: i32| {
        let slot = |container_name, net_id_variant| ItemStackRequestCerealSlotInfoData {
            fullcontainername: FullContainerName {
                container_name,
                dynamic_id: None,
            },
            slot: 0,
            net_id_variant,
        };
        let net_id = left(h).net_id;
        let held = {
            let main = h.world().get::<MainInventory>(player).unwrap();
            let held = main.0.item(0).unwrap();
            if held.is_empty() { 0 } else { held.net_id }
        };
        h.route(ItemStackRequestPacket {
            requests: vec![ItemStackRequestPacketDataRequestData {
                client_request_id: TypedClientNetIdstructItemStackRequestIdTagint32T0 { id },
                actions: vec![
                    ItemStackRequestPacketDataRequestDataActionsItem::PlaceActionData(
                        ItemStackRequestCerealPlaceActionData {
                            amount: 1,
                            source: slot(EnumsContainerEnumName::LevelEntityContainer, net_id),
                            destination: slot(EnumsContainerEnumName::HotbarContainer, held),
                            ..Default::default()
                        },
                    ),
                ],
                ..Default::default()
            }],
        });
    };
    take(&mut h, -1);
    h.tick();
    assert_eq!(left(&mut h).count, 4, "a member takes one");
    h.drain();

    // The request is already queued when the level changes.
    take(&mut h, -3);
    set_access(h.world(), player, PermissionLevel::Visitor.into());
    h.tick();
    assert_eq!(left(&mut h).count, 4);
    assert!(h.drain().iter().any(|packet| matches!(packet,
        McpePacketData::ContainerClosePacket(close) if close.server_initiated_close)));
    take(&mut h, -5);
    h.tick();
    assert_eq!(left(&mut h).count, 4);

    // Its own inventory stays open to a visitor.
    set_access(h.world(), player, PermissionLevel::Member.into());
    h.world()
        .get_mut::<ContainerWindows>(player)
        .unwrap()
        .open(ScreenKind::Inventory);
    set_access(h.world(), player, PermissionLevel::Visitor.into());
    let windows = h.world().get::<ContainerWindows>(player).unwrap();
    assert_eq!(windows.screen(), ScreenKind::Inventory);

    set_access(h.world(), player, PermissionLevel::Member.into());
    let position = reported(h.feet());
    h.route(PlayerAuthInputPacket {
        position: Vec3 {
            x: position.x as f32,
            y: position.y as f32,
            z: position.z as f32,
        },
        player_block_actions: Some(vec![PlayerBlockActionData {
            player_action_type: EnumsPlayerActionType::StartDestroyBlock,
            position: BlockPos {
                x: at.x + 1,
                y: at.y - 1,
                z: at.z,
            },
            facing: 1,
        }]),
        ..Default::default()
    });
    h.tick();
    let breaking = |h: &mut Harness| {
        let state = h.world().get::<BreakingState>(player).unwrap();
        state.position.is_some()
    };
    assert!(breaking(&mut h));
    let no_mining = Access::custom(0x3F & !Ability::Mine.bit());
    set_access(h.world(), player, no_mining);
    assert!(!breaking(&mut h));

    h.insert(Sleeping {
        head: HOME.floor().as_ivec3(),
        since: 0,
    });
    set_access(h.world(), player, PermissionLevel::Visitor.into());
    assert!(h.world().get::<Sleeping>(player).is_none());
}

/// Who becomes a spectator drops what it was doing with blocks and items: the
/// window of a crafting table closes and a drawn bow is let go of.
#[test]
fn a_new_spectator_ends_what_it_was_doing() {
    use crate::server::game::item_use::{ItemUsing, start_using};
    let mut h = harness(Difficulty::Normal);
    let player = h.player;
    for (mode, ends) in [(GameMode::Creative, false), (GameMode::Spectator, true)] {
        h.world()
            .get_mut::<ContainerWindows>(player)
            .unwrap()
            .open(ScreenKind::Workbench);
        start_using(h.world(), player, 0, 1);
        crate::command::exec::set_game_mode(h.world(), player, mode);
        let screen = h.world().get::<ContainerWindows>(player).unwrap().screen();
        assert_eq!(screen == ScreenKind::None, ends, "{mode:?}: {screen:?}");
        let using = h.world().get::<ItemUsing>(player).is_some();
        assert_eq!(using, !ends, "{mode:?}");
    }
}

/// A visitor's splash of water leaves a fire burning, a member's puts it out.
#[test]
fn a_visitors_water_puts_out_no_fire() {
    use crate::registry::block::BlockId;
    use crate::server::game::blocks::set_block;
    for (level, goes_out) in [
        (PermissionLevel::Visitor, false),
        (PermissionLevel::Member, true),
    ] {
        let mut h = harness(Difficulty::Normal);
        let player = h.player;
        set_access(h.world(), player, level.into());
        let fire = h.feet().floor().as_ivec3() + IVec3::X;
        set_block(h.world(), fire, BlockId::FIRE.0, false);
        // Down at its own feet, beside the fire.
        *h.world()
            .get_mut::<crate::entity::components::Rotation>(player)
            .unwrap() = crate::entity::components::Rotation::new(0.0, 90.0);
        let potion = unastar_data::actor_identifiers::ActorType::SplashPotion;
        let potion = crate::entity::projectile::launch(h.world(), player, potion, None).unwrap();
        let water = crate::entity::projectile::ProjectilePotion(0);
        h.world().entity_mut(potion).insert(water);
        for _ in 0..40 {
            h.tick();
            if h.world().get_entity(potion).is_err() {
                break;
            }
        }
        let world = h.world();
        let burns = world
            .block_at(fire)
            .is_some_and(|state| world.registry().is(state, BlockId::FIRE));
        assert_eq!(burns, !goes_out, "{level}");
    }
}

/// An arrow does not do what its shooter may not, whenever the bow was
/// drawn: not its hit, nor what a tip of harming adds.
#[test]
fn a_visitors_arrow_hurts_nobody() {
    let mut h = harness(Difficulty::Normal);
    let cow = h.cow();
    let player = h.player;
    for (level, hurts) in [
        (PermissionLevel::Visitor, false),
        (PermissionLevel::Member, true),
    ] {
        set_access(h.world(), player, level.into());
        // Two blocks west, half a cow high.
        *h.world()
            .get_mut::<crate::entity::components::Rotation>(player)
            .unwrap() = crate::entity::components::Rotation::new(90.0, 25.0);
        let before = h.world().get::<Health>(cow).unwrap().current;
        let arrow = unastar_data::actor_identifiers::ActorType::Arrow;
        let arrow = crate::entity::projectile::launch(h.world(), player, arrow, None).unwrap();
        // The aux value is the potion's data value plus one.
        let harming = crate::entity::projectile::ArrowPotion(24);
        h.world().entity_mut(arrow).insert(harming);
        h.ticks(5);
        let hurt = h.world().get::<Health>(cow).unwrap().current < before;
        assert_eq!(hurt, hurts, "{level}");
    }
}

/// The longest message BDS takes still reaches the others, but a client
/// cannot repeat it: it is paid off before the next is heard.
#[test]
fn long_chat_messages_are_paid_off() {
    use jolyne::valentine::TextPacket;
    use jolyne::valentine::types::{
        TextPacketPayloadAuthorAndMessage, TextPacketPayloadAuthorAndMessageMessageType,
    };
    let mut h = harness(Difficulty::Normal);
    let chat = TextPacket {
        localize: false,
        body: TextPacketBody::AuthorAndMessage(TextPacketPayloadAuthorAndMessage {
            message_type: TextPacketPayloadAuthorAndMessageMessageType::Chat,
            player_name: "Steve".into(),
            message: "x".repeat(60_000).into(),
        }),
        senders_xuid: "".into(),
        platform_id: "".into(),
        filtered_message: None,
    };
    let said = |h: &mut Harness| {
        for _ in 0..20 {
            h.route(chat.clone());
        }
        h.tick();
        let events = h.world().resource_mut::<EventBuffer>().drain();
        events
            .iter()
            .filter(|event| matches!(event, ServerEvent::PlayerChat { .. }))
            .count()
    };
    h.world().resource_mut::<EventBuffer>().drain();
    assert_eq!(said(&mut h), 1);
    assert_eq!(said(&mut h), 0);
    // 118 relays, of which 40 were left, at two a tick.
    h.ticks(60);
    assert_eq!(said(&mut h), 1);
}

/// A visitor's splash potion of harming hurts the visitor alone.
#[test]
fn a_visitors_splash_potion_reaches_nobody_else() {
    let mut h = harness(Difficulty::Normal);
    let viewer = h.viewer();
    let player = h.player;
    for (level, reaches) in [
        (PermissionLevel::Visitor, false),
        (PermissionLevel::Member, true),
    ] {
        set_access(h.world(), player, level.into());
        // At the thrower's own feet, a block from Alex.
        *h.world()
            .get_mut::<crate::entity::components::Rotation>(player)
            .unwrap() = crate::entity::components::Rotation::new(0.0, 90.0);
        // The last potion's hurt no longer shields anyone from this one's.
        h.ticks(HURT_TICKS as usize);
        for of in [player, viewer.entity] {
            h.world().get_mut::<Health>(of).unwrap().current = 20.0;
        }
        let potion = unastar_data::actor_identifiers::ActorType::SplashPotion;
        let potion = crate::entity::projectile::launch(h.world(), player, potion, None).unwrap();
        let harming = crate::entity::projectile::ProjectilePotion(23);
        h.world().entity_mut(potion).insert(harming);
        for _ in 0..40 {
            h.tick();
            if h.world().get_entity(potion).is_err() {
                break;
            }
        }
        let hurt = |h: &mut Harness, of| h.world().get::<Health>(of).unwrap().current < 20.0;
        assert!(hurt(&mut h, player), "{level}: the thrower");
        assert_eq!(hurt(&mut h, viewer.entity), reaches, "{level}: Alex");
    }
}

/// A visitor's wind charge pushes the visitor alone.
#[test]
fn a_visitors_wind_charge_pushes_nobody_else() {
    for (level, pushes) in [
        (PermissionLevel::Visitor, false),
        (PermissionLevel::Member, true),
    ] {
        let mut h = harness(Difficulty::Normal);
        let mut viewer = h.viewer();
        let player = h.player;
        set_access(h.world(), player, level.into());
        h.hold(0, stack("minecraft:wind_charge", 1));
        // At the thrower's own feet, a block from Alex.
        *h.world()
            .get_mut::<crate::entity::components::Rotation>(player)
            .unwrap() = crate::entity::components::Rotation::new(0.0, 90.0);
        h.route(InventoryTransactionPacket {
            transaction: InventoryTransactionPacketTransaction::ItemUseInventoryTransaction(
                Box::new(ItemUseInventoryTransaction {
                    action_type: EnumsItemUseInventoryTransactionActionType::Use,
                    ..Default::default()
                }),
            ),
            ..Default::default()
        });
        h.ticks(10);
        let pushed = |packets: &[McpePacketData], of: u64| {
            packets.iter().any(|packet| {
                matches!(packet, McpePacketData::SetActorMotionPacket(motion)
                    if motion.target_runtime_id.actor_runtime_id == of)
            })
        };
        assert!(pushed(&h.drain(), SESSION), "{level}: the thrower");
        assert_eq!(pushed(&drain(&mut viewer), VIEWER), pushes, "{level}: Alex");
    }
}
