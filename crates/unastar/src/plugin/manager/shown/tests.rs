//! What a plugin asks for, from the call of the host to the packet its player
//! gets. No recording of BDS has these packets: they are compared with Mojang's
//! protocol notes, by hand.

use bevy_ecs::prelude::Entity;
use jolyne::valentine::{
    ClientboundDataDrivenUiCloseScreenPacket, ClientboundDataDrivenUiReloadPacket,
    ClientboundDataDrivenUiShowScreenPacket, ClientboundDataStorePacket, McpePacket,
    McpePacketData, PartyDestinationCookieResponsePacket, RemoveVolumeEntityPacket,
    ServerboundDataDrivenScreenClosedPacket, ServerboundDataStorePacket,
};
use wasmtime::Store;
use wasmtime::component::Resource;
use wasmtime_wasi::WasiCtx;

use super::super::wit_bindings::unastar::plugin::types::HostPlayer;
use super::super::{HostContext, create_store, with_world};
use super::*;
use crate::ecs::events::{EventBuffer, ServerEvent};
use crate::entity::mob::{SpawnCause, spawn_mob};
use crate::plugin::manifest::{PluginId, PluginLimits};
use crate::server::game::capture_replay::Replay;
use crate::server::game::queue_actions;

const FEET: glam::DVec3 = glam::DVec3::new(2.0, -60.0, 0.0);
const ORIGIN: wit::Vec3 = wit::Vec3 {
    x: 1.0,
    y: 2.0,
    z: 3.0,
};

/// A plugin and a player it knows.
struct Guest {
    store: Store<HostContext>,
    game: Replay,
}

impl Guest {
    fn new() -> Self {
        let mut config = wasmtime::Config::new();
        config.consume_fuel(true).epoch_interruption(true);
        let engine = wasmtime::Engine::new(&config).unwrap();
        let store = create_store(
            &engine,
            WasiCtx::builder().build(),
            PluginId("test".into()),
            &PluginLimits::default(),
        )
        .unwrap();
        Self {
            store,
            game: Replay::new(),
        }
    }

    /// What `call` returned, once what it asked for was done.
    fn call<R>(
        &mut self,
        call: impl FnOnce(&mut HostContext, Resource<wit::Player>) -> wasmtime::Result<R>,
    ) -> R {
        let player: Entity = self.game.player;
        self.game.drain();
        let answer = with_world(&mut self.store, self.game.world(), |store| {
            let ctx = store.data_mut();
            let handle = ctx.new_player_resource(player);
            call(ctx, handle).unwrap()
        });
        let actions = std::mem::take(&mut self.store.data_mut().pending_actions);
        queue_actions(self.game.world(), actions);
        answer
    }

    fn sent(&mut self) -> Vec<McpePacketData> {
        self.game.drain()
    }

    /// `call` is refused with a text that has `why` in it, and sends nothing.
    fn refuses<R: std::fmt::Debug>(
        &mut self,
        why: &str,
        call: impl FnOnce(
            &mut HostContext,
            Resource<wit::Player>,
        ) -> wasmtime::Result<Result<R, String>>,
    ) {
        let error = self.call(call).unwrap_err();
        assert!(error.contains(why), "{error}");
        let sent = self.sent();
        assert!(sent.is_empty(), "{sent:?}");
    }
}

fn bytes(packet: &impl BedrockCodec) -> Vec<u8> {
    let mut bytes = Vec::new();
    packet.encode(&mut bytes).unwrap();
    bytes
}

#[test]
fn a_toast_reaches_the_player_as_the_plugin_wrote_it() {
    let mut guest = Guest::new();
    guest
        .call(|host, player| host.send_toast(player, "Hi".into(), "there".into()))
        .unwrap();
    let toast = ToastRequestPacket {
        title: "Hi".into(),
        content: "there".into(),
    };
    assert_eq!(bytes(&toast), b"\x02Hi\x05there");
    assert_eq!(guest.sent(), [toast.into()]);
    guest.refuses("longer than 4096", |host, player| {
        host.send_toast(player, "Hi".into(), "x".repeat(4097))
    });
}

#[test]
fn a_screen_opens_after_its_data_and_closes_again() {
    let mut guest = Guest::new();
    let id = guest
        .call(|host, player| host.show_screen(player, "example:shop".into(), Some(7)))
        .unwrap();
    guest
        .call(|host, player| {
            let again = Resource::new_own(player.rep());
            let third = Resource::new_own(player.rep());
            let fourth = Resource::new_own(player.rep());
            host.update_data(
                player,
                vec![wit::DataChange::Property(wit::DataProperty {
                    store: "shop".into(),
                    property: "prices".into(),
                    json: r#"{"cake": 3}"#.into(),
                })],
            )?
            .unwrap();
            host.show_screen(again, "example:shop".into(), None)?
                .unwrap();
            host.reload_screens(third)?.unwrap();
            host.close_screen(fourth, Some(id))
        })
        .unwrap();
    let sent = guest.sent();
    let [data, show, reload, close] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(
        *data,
        ClientboundDataStorePacket {
            updates: vec![
                wire::ClientboundDataStorePacketUpdatesItem::DataStoreChange(Box::new(
                    wire::BedrockDduiDataStoreChange {
                        data_store_name: "shop".into(),
                        property: "prices".into(),
                        update_count: 1,
                        the_new_property_value: wire::CerealDynamicValue::Map(vec![
                            wire::CerealDynamicValueMapItem {
                                key: "cake".into(),
                                value: wire::CerealDynamicValue::Int64(3),
                            }
                        ]),
                    }
                ))
            ],
        }
        .into()
    );
    let shown = ClientboundDataDrivenUiShowScreenPacket {
        screen_id: "example:shop".into(),
        form_id: id + 1,
        data_instance_id: None,
    };
    assert_eq!(*show, shown.into());
    assert_eq!(*reload, ClientboundDataDrivenUiReloadPacket {}.into());
    let closed = ClientboundDataDrivenUiCloseScreenPacket { form_id: Some(id) };
    assert_eq!(*close, closed.into());
    guest.refuses("the screen is empty", |host, player| {
        host.show_screen(player, String::new(), None)
    });
}

/// The count of a property goes up when all of it changes, and its paths count
/// from there (Mojang's protocol notes).
#[test]
fn changes_of_data_are_counted() {
    use wire::ClientboundDataStorePacketUpdatesItem as Item;
    let whole = |json: &str| {
        wit::DataChange::Property(wit::DataProperty {
            store: "s".into(),
            property: "p".into(),
            json: json.into(),
        })
    };
    let part = || {
        wit::DataChange::Path(wit::DataPath {
            store: "s".into(),
            property: "p".into(),
            path: "a".into(),
            value: wit::DataValue::Number(0.5),
        })
    };
    let changes = vec![
        whole("1"),
        whole("2.5"),
        part(),
        part(),
        whole("[true, null]"),
        part(),
        wit::DataChange::Removed("s".into()),
        part(),
    ];
    let mut guest = Guest::new();
    guest
        .call(|host, player| host.update_data(player, changes))
        .unwrap();
    let sent = guest.sent();
    let [McpePacketData::ClientboundDataStorePacket(data)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    let counts: Vec<_> = data
        .updates
        .iter()
        .map(|update| match update {
            Item::DataStoreChange(change) => (change.update_count, None),
            Item::DataStoreUpdate(update) => {
                (update.property_update_count, Some(update.path_update_count))
            }
            Item::DataStoreRemoval(_) => (0, None),
        })
        .collect();
    assert_eq!(
        counts,
        [
            (1, None),
            (2, None),
            (2, Some(1)),
            (2, Some(2)),
            (3, None),
            (3, Some(1)),
            (0, None),
            (0, Some(1)),
        ]
    );
    let deep = format!("{}{}", "[".repeat(30), "]".repeat(30));
    for (why, json) in [
        ("deeper than 16", deep.as_str()),
        ("cannot be read", "{"),
        ("longer than", &format!("\"{}\"", "x".repeat(LONG))),
    ] {
        guest.refuses(why, |host, player| {
            host.update_data(player, vec![whole(json)])
        });
    }
    let endless = (0..=MOST).map(|_| part()).collect();
    guest.refuses("more than 256", |host, player| {
        host.update_data(player, endless)
    });
}

/// A plugin that makes up a new name each time fills no memory.
#[test]
fn a_player_has_a_bounded_number_of_stores() {
    let mut guest = Guest::new();
    let mut updates = 0;
    for store in 0..100 {
        let change = wit::DataChange::Property(wit::DataProperty {
            store: format!("store {store}"),
            property: "p".into(),
            json: "0".into(),
        });
        let said = guest.call(|host, player| host.update_data(player, vec![change]));
        assert_eq!(said.is_ok(), store < 64, "{store}: {said:?}");
        updates += guest.sent().len();
    }
    assert_eq!(updates, 64);
    // One change too many refuses the others with it, and none is counted.
    let change = |store: &str, property: usize| {
        wit::DataChange::Property(wit::DataProperty {
            store: store.into(),
            property: format!("p{property}"),
            json: "0".into(),
        })
    };
    let half = |from: usize| -> Vec<wit::DataChange> {
        let properties = from..from + 200;
        properties.map(|p| change("store 0", p)).collect()
    };
    let (first, second) = (half(0), half(200));
    guest
        .call(|host, player| host.update_data(player, first))
        .unwrap();
    guest.sent();
    guest.refuses("properties in a store", |host, player| {
        host.update_data(player, second)
    });
    guest
        .call(|host, player| host.update_data(player, vec![change("store 0", 201)]))
        .unwrap();
    let sent = guest.sent();
    let [McpePacketData::ClientboundDataStorePacket(data)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert!(matches!(
        &data.updates[..],
        [wire::ClientboundDataStorePacketUpdatesItem::DataStoreChange(change)]
            if change.update_count == 1
    ));
}

/// A plugin that draws in a loop is told when it is enough, and leaves room for
/// everything else the player is sent; the next tick it may go on.
#[test]
fn a_plugin_shows_a_player_only_so_much_in_a_tick() {
    let mut guest = Guest::new();
    let mut drawn = 0;
    for _ in 0..1_100 {
        let one = shape(wit::ShapeKind::Sphere(8));
        let said = guest.call(|host, player| host.draw_shape(player, one));
        assert_eq!(guest.sent().len(), usize::from(said.is_ok()));
        match said {
            Ok(_) => drawn += 1,
            Err(error) => assert!(error.contains("enough for one tick"), "{error}"),
        }
    }
    assert_eq!(drawn, 128);
    guest.refuses("enough for one tick", |host, player| {
        host.show_form(
            player,
            r#"{"type":"form","title":"a","content":"b","buttons":[]}"#.into(),
        )
    });
    super::super::begin_fuel_budget(&mut guest.store, &PluginLimits::default()).unwrap();
    guest
        .call(|host, player| host.send_toast(player, "Hi".into(), "again".into()))
        .unwrap();
    assert_eq!(guest.sent().len(), 1);
}

fn shape(kind: wit::ShapeKind) -> wit::Shape {
    wit::Shape {
        kind,
        position: ORIGIN,
        rotation: wit::Vec3 {
            x: 0.0,
            y: 0.5,
            z: 0.0,
        },
        scale: 2.0,
        color: wit::Color {
            red: 0x11,
            green: 0x22,
            blue: 0x33,
            alpha: 0xff,
        },
        lifetime: None,
        render_distance: Some(32.0),
        attached_to: None,
    }
}

#[test]
fn a_shape_is_drawn_changed_and_removed() {
    let mut guest = Guest::new();
    let id = guest
        .call(|host, player| host.draw_shape(player, shape(wit::ShapeKind::Box(ORIGIN))))
        .unwrap();
    let at = wire::Vec3 {
        x: 1.0,
        y: 2.0,
        z: 3.0,
    };
    let drawn = wire::PrimitiveShapeDataPayload {
        network_id: id,
        shape_type: Some(ShapeType::Box),
        location: Some(at.clone()),
        scale: Some(2.0),
        rotation: Some(wire::Vec3 {
            x: 0.0,
            y: 0.5,
            z: 0.0,
        }),
        total_time_left: Some(0.0),
        maximum_render_distance: Some(32.0),
        color: Some(wire::MceColor {
            color: 0xff11_2233_u32 as i32,
        }),
        dimension_id: Some(wire::DimensionType { value: 0 }),
        attached_to_entity_id: None,
        extra_shape_data: ShapeData::BoxDataPayload(wire::BoxDataPayload { box_bound: at }),
    };
    assert_eq!(guest.sent(), [shapes(vec![drawn.clone()]).into()]);

    let cow = spawn_mob(
        guest.game.world(),
        "minecraft:cow",
        FEET,
        0.0,
        SpawnCause::Spawned,
    )
    .unwrap();
    let cow = guest.game.world().get::<RuntimeId>(cow).unwrap().0;
    let ball = || wit::Shape {
        lifetime: Some(5.0),
        attached_to: Some(cow),
        ..shape(wit::ShapeKind::Sphere(12))
    };
    guest
        .call(|host, player| host.change_shape(player, id, ball()))
        .unwrap();
    let changed = wire::PrimitiveShapeDataPayload {
        shape_type: Some(ShapeType::Sphere),
        total_time_left: Some(5.0),
        attached_to_entity_id: Some(wire::ActorUniqueId {
            actor_unique_id: cow,
        }),
        extra_shape_data: ShapeData::SphereDataPayload(wire::SphereDataPayload {
            num_segments: 12,
        }),
        ..drawn
    };
    assert_eq!(guest.sent(), [shapes(vec![changed]).into()]);

    guest
        .call(|host, player| host.remove_shapes(player, vec![id]))
        .unwrap();
    let gone = wire::PrimitiveShapeDataPayload {
        network_id: id,
        ..Default::default()
    };
    assert_eq!(guest.sent(), [shapes(vec![gone]).into()]);

    guest.refuses("gave nothing the id 999", |host, player| {
        host.change_shape(player, 999, ball())
    });
    guest.refuses("gave nothing the id 999", |host, player| {
        host.remove_shapes(player, vec![id, 999])
    });
    let lost = wit::Shape {
        attached_to: Some(cow + 1_000),
        ..ball()
    };
    guest.refuses("no actor", |host, player| host.draw_shape(player, lost));
}

/// Every kind of shape goes out under its type and is read back the same.
#[test]
fn every_kind_of_shape_survives_the_wire() {
    use wit::ShapeKind as Kind;
    let round = wit::RoundShape {
        radius: (1.0, 2.0),
        height: 3.0,
        segments: 8,
    };
    let kinds = [
        (Kind::Line(ORIGIN), ShapeType::Line),
        (Kind::Box(ORIGIN), ShapeType::Box),
        (Kind::Sphere(9), ShapeType::Sphere),
        (Kind::Circle(9), ShapeType::Circle),
        (Kind::Text("here".into()), ShapeType::Text),
        (
            Kind::Arrow(wit::ArrowShape {
                to: ORIGIN,
                head_length: 1.0,
                head_radius: 0.5,
                segments: 4,
            }),
            ShapeType::Arrow,
        ),
        (Kind::Cylinder(round), ShapeType::Cylinder),
        (
            Kind::Pyramid(wit::PyramidShape {
                width: 1.0,
                depth: 2.0,
                height: 3.0,
            }),
            ShapeType::Pyramid,
        ),
        (
            Kind::Ellipsoid(wit::EllipsoidShape {
                radii: ORIGIN,
                segments: 5,
            }),
            ShapeType::Ellipsoid,
        ),
        (Kind::Cone(round), ShapeType::Cone),
    ];
    let mut guest = Guest::new();
    for (kind, expected) in kinds {
        guest
            .call(|host, player| host.draw_shape(player, shape(kind)))
            .unwrap();
        let sent = guest.sent();
        let [McpePacketData::PrimitiveShapesPacket(packet)] = sent.as_slice() else {
            panic!("{sent:?}");
        };
        let drawn = &packet.arrayofprimitiveshapescanbeamixofnewupdatedorremoved[0];
        assert_eq!(drawn.shape_type, Some(expected));
        let encoded = bytes(packet);
        let decoded = PrimitiveShapesPacket::decode(&mut encoded.as_slice(), ()).unwrap();
        assert_eq!(decoded, *packet);
    }
}

#[test]
fn a_shape_with_a_wrong_number_is_not_sent() {
    let sphere = || shape(wit::ShapeKind::Sphere(8));
    let nowhere = wit::Vec3 {
        x: f64::NAN,
        ..ORIGIN
    };
    let wrong = [
        (
            "the position",
            wit::Shape {
                position: nowhere,
                ..sphere()
            },
        ),
        (
            "the scale",
            wit::Shape {
                scale: f32::INFINITY,
                ..sphere()
            },
        ),
        (
            "the lifetime",
            wit::Shape {
                lifetime: Some(-1.0),
                ..sphere()
            },
        ),
        (
            "the render distance",
            wit::Shape {
                render_distance: Some(f32::NAN),
                ..sphere()
            },
        ),
        ("the size", shape(wit::ShapeKind::Box(nowhere))),
        (
            "the scale",
            wit::Shape {
                scale: 1_001.0,
                ..sphere()
            },
        ),
        ("segments", shape(wit::ShapeKind::Sphere(0))),
        ("segments", shape(wit::ShapeKind::Circle(0))),
    ];
    let mut guest = Guest::new();
    for (why, shape) in wrong {
        guest.refuses(why, |host, player| host.draw_shape(player, shape));
    }
}

#[test]
fn a_volume_is_added_once_and_removed_from_its_dimension() {
    let corner = |x, y, z| wit::BlockPos { x, y, z };
    let swamp = || wit::Volume {
        identifier: "example:swamp".into(),
        corners: (corner(10, 80, -4), corner(-10, 60, 4)),
        fog: "minecraft:fog_swampland".into(),
        priority: 3,
    };
    let mut guest = Guest::new();
    let id = guest
        .call(|host, player| host.add_volume(player, swamp()))
        .unwrap();
    let sent = guest.sent();
    let [McpePacketData::AddVolumeEntityPacket(added)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(added.entity_network_id.raw_id, id);
    assert_eq!(&*added.json_identifier, "example:swamp");
    assert_eq!(added.dimension_type.value, 0);
    let (low, high) = (&added.min_bounds, &added.max_bounds);
    assert_eq!((low.x, low.y, low.z), (-10, 60, -4));
    assert_eq!((high.x, high.y, high.z), (10, 80, 4));
    let components = NBTTag::read(added.components.0.as_ref(), NetworkLittleEndian).unwrap();
    let NBTTag::Compound(components) = components else {
        panic!("{components:?}");
    };
    let Some(NBTTag::Compound(fog)) = components.0.get("minecraft:fog") else {
        panic!("{components:?}");
    };
    assert_eq!(
        fog.0.get("fog_identifier"),
        Some(&NBTTag::String("minecraft:fog_swampland".to_owned().into()))
    );
    assert_eq!(fog.0.get("priority"), Some(&NBTTag::Int(3.into())));

    guest
        .call(|host, player| host.remove_volume(player, id))
        .unwrap();
    let removed = RemoveVolumeEntityPacket {
        entity_network_id: wire::EntityNetId { raw_id: id },
        dimension_type: wire::DimensionType { value: 0 },
    };
    assert_eq!(guest.sent(), [removed.into()]);
    guest.refuses("no volume", |host, player| host.remove_volume(player, id));

    let far = wit::Volume {
        corners: (corner(i32::MIN, 0, 0), corner(0, 0, 0)),
        ..swamp()
    };
    guest.refuses("a corner", |host, player| host.add_volume(player, far));
}

#[test]
fn a_sound_is_played_and_changed_under_its_id() {
    let harp = wit::Sound {
        name: "note.harp".into(),
        position: ORIGIN,
        volume: 1.0,
        pitch: 0.5,
    };
    let mut guest = Guest::new();
    let id = guest
        .call(|host, player| host.play_sound(player, harp))
        .unwrap();
    let sent = guest.sent();
    let [McpePacketData::PlaySoundPacket(played)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(&*played.name, "note.harp");
    // Eighths of a block.
    let at = &played.position;
    assert_eq!((at.x, at.y, at.z), (8, 16, 24));
    let handle = played.server_sound_handle.as_ref().unwrap();
    assert_eq!(handle.server_sound_handle, id);

    guest
        .call(|host, player| host.change_sound(player, id, wit::SoundChange::SetVolume(0.25)))
        .unwrap();
    let sent = guest.sent();
    let [McpePacketData::ClientboundUpdateSoundDataPacket(changed)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    // The change stands in all seven places: its number, then the volume.
    let mut place = vec![1];
    place.extend(0.25_f32.to_le_bytes());
    let encoded = bytes(changed);
    assert_eq!(encoded[encoded.len() - 35..], place.repeat(7));

    guest.refuses("the volume", |host, player| {
        host.change_sound(player, id, wit::SoundChange::SetVolume(f32::NAN))
    });
    guest.refuses("gave nothing", |host, player| {
        host.change_sound(player, u64::MAX, wit::SoundChange::Stop)
    });
}

#[test]
fn a_texture_shift_is_sent_as_given() {
    let shift = |collection: &str| wit::TextureShift {
        action: wit::TextureShiftAction::Start,
        collection: collection.into(),
        from_step: "green".into(),
        to_step: "red".into(),
        all_steps: vec!["green".into(), "red".into()],
        elapsed_ticks: 5,
        total_ticks: 100,
        enabled: true,
    };
    let mut guest = Guest::new();
    guest
        .call(|host, player| host.shift_texture(player, shift("example:leaves")))
        .unwrap();
    let packet = ClientboundTextureShiftPacket {
        action_id: TextureAction::Start,
        collection_name: "example:leaves".into(),
        from_step: "green".into(),
        to_step: "red".into(),
        all_steps: vec!["green".into(), "red".into()],
        current_length_in_ticks: 5,
        total_length_in_ticks: 100,
        enabled: true,
    };
    assert_eq!(guest.sent(), [packet.into()]);
    guest.refuses("the collection is empty", |host, player| {
        host.shift_texture(player, shift(""))
    });
}

/// The contract names the settings of the protocol in the protocol's order.
#[test]
fn every_graphics_setting_is_the_one_of_its_name() {
    let contract = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../unastar-api/wit/types.wit"
    ));
    let (_, rest) = contract.split_once("enum graphics-parameter {").unwrap();
    let (names, _) = rest.split_once('}').unwrap();
    let names: Vec<String> = names
        .split(',')
        .map(|name| name.trim().replace('-', ""))
        .filter(|name| !name.is_empty())
        .collect();
    let known: Vec<String> = (0..=u8::MAX)
        .map(|number| GraphicsParameter::decode(&mut [number].as_slice(), ()).unwrap())
        .take_while(|parameter| !matches!(parameter, GraphicsParameter::Unknown(_)))
        .map(|parameter| format!("{parameter:?}").to_lowercase())
        .collect();
    assert_eq!(names, known);
}

#[test]
fn a_rendering_setting_is_overridden_and_reset() {
    use wit::{GraphicsParameter as Parameter, GraphicsValue as Value};
    let plain = GraphicsOverrideParameterPacket {
        parameter_keyframe_values: Vec::new(),
        float_value: None,
        vec_3_value: None,
        biome_identifier: "".into(),
        player_identifier: None,
        identifierfor_parameter: GraphicsParameter::Orbitaloffsetdegrees,
        reset_parameter: false,
    };
    let red = wire::Vec3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    let given = wit::Vec3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    let cases = [
        (
            Value::Number(30.0),
            GraphicsOverrideParameterPacket {
                float_value: Some(30.0),
                ..plain.clone()
            },
        ),
        (
            Value::Triple(given),
            GraphicsOverrideParameterPacket {
                vec_3_value: Some(red.clone()),
                ..plain.clone()
            },
        ),
        (
            Value::ByTime(vec![(0.25, given)]),
            GraphicsOverrideParameterPacket {
                parameter_keyframe_values: vec![
                    wire::GraphicsOverrideParameterPacketParameterKeyframeValuesItem {
                        key: 0.25,
                        value: red,
                    },
                ],
                ..plain.clone()
            },
        ),
        (
            Value::Reset,
            GraphicsOverrideParameterPacket {
                reset_parameter: true,
                ..plain.clone()
            },
        ),
    ];
    let mut guest = Guest::new();
    let parameter = Parameter::OrbitalOffsetDegrees;
    for (value, packet) in cases {
        guest
            .call(|host, player| host.override_graphics(player, parameter, value, None))
            .unwrap();
        assert_eq!(guest.sent(), [packet.into()]);
    }
    for (why, value) in [
        ("the value", Value::Number(f32::NAN)),
        ("the time of day", Value::ByTime(vec![(1.5, given)])),
        ("is empty", Value::ByTime(Vec::new())),
        ("more than 255", Value::ByTime(vec![(0.5, given); 256])),
    ] {
        guest.refuses(why, |host, player| {
            host.override_graphics(player, parameter, value, None)
        });
    }
    guest.refuses("three numbers", |host, player| {
        host.override_graphics(player, Parameter::SunColor, Value::Number(1.0), None)
    });
}

#[test]
fn one_player_sees_another_property_of_a_cow() {
    let mut guest = Guest::new();
    let world = guest.game.world();
    let cow = spawn_mob(world, "minecraft:cow", FEET, 0.0, SpawnCause::Spawned).unwrap();
    let id = world.get::<RuntimeId>(cow).unwrap().0;
    let near = guest.call(|host, player| host.get_near_actors(player, 16.0));
    let near: Vec<_> = near
        .iter()
        .map(|actor| (actor.id, actor.kind.as_str()))
        .collect();
    assert_eq!(near, [(id, "minecraft:cow")]);
    let none = guest.call(|host, player| host.get_near_actors(player, f32::NAN));
    assert!(none.is_empty());

    let climate = "minecraft:climate_variant";
    let choice = |value: &str| wit::PropertyValue::Choice(value.into());
    guest
        .call(|host, player| host.override_property(player, id, climate.into(), choice("cold")))
        .unwrap();
    let sent = guest.sent();
    let [McpePacketData::PlayerUpdateEntityOverridesPacket(packet)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    assert_eq!(packet.target_id.actor_unique_id, id);
    let properties = world_property(guest.game.world(), id, climate);
    assert_eq!(packet.property_index, properties.0);
    let cold = properties.1.iter().position(|value| value == "cold");
    let Override::IntOverride(cooled) = &packet.update else {
        panic!("{packet:?}");
    };
    assert_eq!(usize::try_from(cooled.value).ok(), cold);
    assert_eq!(&*cooled.type_, "setintoverride");

    guest
        .call(|host, player| {
            host.override_property(player, id, climate.into(), wit::PropertyValue::Actual)
        })
        .unwrap();
    guest
        .call(|host, player| host.clear_property_overrides(player, id))
        .unwrap();
    assert!(matches!(
        guest.sent().as_slice(),
        [McpePacketData::PlayerUpdateEntityOverridesPacket(packet)]
            if matches!(&packet.update, Override::ClearOverride(clear)
                if &*clear.type_ == "clearoverrides")
    ));

    for (why, actor, property, value) in [
        ("does not take", id, climate, choice("lukewarm")),
        ("does not take", id, climate, wit::PropertyValue::Whole(1)),
        ("no property", id, "example:none", choice("cold")),
        ("no actor", id + 1_000, climate, choice("cold")),
    ] {
        guest.refuses(why, |host, player| {
            host.override_property(player, actor, property.into(), value)
        });
    }
}

/// The place and the values of an enum property.
fn world_property(world: &mut World, actor: i64, property: &str) -> (u32, Vec<String>) {
    let layout = properties(world, actor).unwrap().layout();
    let (index, kind) = layout.synced(property).unwrap();
    let PropertyKind::Enum { values } = kind else {
        panic!("{kind:?}");
    };
    (index, values.clone())
}

#[test]
fn a_script_message_has_a_namespace_and_a_length() {
    let mut guest = Guest::new();
    let send = |id: &str, message: String| {
        let id = id.to_owned();
        move |host: &mut HostContext, player| host.send_script_message(player, id, message)
    };
    guest
        .call(send("example:score", "{\"points\":3}".into()))
        .unwrap();
    let packet = ScriptMessagePacket {
        message_id: "example:score".into(),
        message_value: b"{\"points\":3}".to_vec().into(),
    };
    assert_eq!(guest.sent(), [packet.into()]);
    guest.refuses("namespace", send("score", String::new()));
    guest.refuses("longer than", send("example:score", "x".repeat(LONG + 1)));
}

#[test]
fn presence_and_party_cookies_are_sent_as_given() {
    let mut guest = Guest::new();
    let id = Some("example".to_owned());
    guest
        .call(|host, player| host.set_presence(player, id))
        .unwrap();
    let set = ServerPresenceInfoPacket {
        presence_configuration: Some(wire::ServerConfigurationPresenceConfiguration {
            rich_presence_id: Some("example".into()),
        }),
    };
    assert_eq!(guest.sent(), [set.into()]);
    let intent = wit::PartyIntent::OptIn;
    guest
        .call(|host, player| host.send_party_cookie(player, "c".into(), intent, "Lobby".into()))
        .unwrap();
    let cookie = SendPartyDestinationCookiePacket {
        cookie: "c".into(),
        intent: "OptIn".into(),
        destination_name: "Lobby".into(),
    };
    assert_eq!(guest.sent(), [cookie.into()]);
    guest.refuses("the destination", |host, player| {
        host.send_party_cookie(player, "c".into(), intent, "x".repeat(65))
    });
}

impl Guest {
    /// The client sends `packet`: what plugins hear of it.
    fn hears(&mut self, packet: impl Into<McpePacket>) -> Vec<ClientMessage> {
        let world = self.game.world();
        world.resource_mut::<EventBuffer>().drain();
        self.game.route(packet.into());
        self.game
            .world()
            .resource_mut::<EventBuffer>()
            .drain()
            .into_iter()
            .filter_map(|event| match event {
                ServerEvent::ClientMessage {
                    plugin_id, message, ..
                } => {
                    let script = matches!(message, ClientMessage::Script { .. });
                    let owner = (!script).then(|| PluginId("test".into()));
                    assert_eq!(plugin_id, owner);
                    Some(message)
                }
                _ => None,
            })
            .collect()
    }
}

/// A screen is closed once, and one nobody opened never.
#[test]
fn the_plugin_hears_of_its_screen_once() {
    let mut guest = Guest::new();
    let id = guest
        .call(|host, player| host.show_screen(player, "example:shop".into(), None))
        .unwrap();
    let closed = |form_id| ServerboundDataDrivenScreenClosedPacket {
        form_id,
        close_reason: "ClientCanceled".into(),
    };
    assert!(guest.hears(closed(id + 1)).is_empty());
    let heard = ClientMessage::ScreenClosed {
        id,
        reason: "clientcanceled",
    };
    assert_eq!(guest.hears(closed(id)), [heard]);
    assert!(guest.hears(closed(id)).is_empty());
}

#[test]
fn a_party_cookie_is_answered_once() {
    let mut guest = Guest::new();
    let intent = wit::PartyIntent::Notify;
    guest
        .call(|host, player| host.send_party_cookie(player, "c".into(), intent, "Lobby".into()))
        .unwrap();
    let answer = |cookie: &str| PartyDestinationCookieResponsePacket {
        cookie: cookie.into(),
        accepted: true,
    };
    assert!(guest.hears(answer("another")).is_empty());
    let heard = ClientMessage::PartyAnswered {
        cookie: "c".into(),
        accepted: true,
    };
    assert_eq!(guest.hears(answer("c")), [heard]);
    assert!(guest.hears(answer("c")).is_empty());
}

/// Data counts only for a property the player was given, as it was last given;
/// the next change of the plugin goes on from the client's count.
#[test]
fn a_client_changes_only_data_it_was_given() {
    use wire::BedrockDduiDataStoreUpdateData as Data;
    let given = wit::DataChange::Property(wit::DataProperty {
        store: "s".into(),
        property: "p".into(),
        json: "{}".into(),
    });
    let mut guest = Guest::new();
    guest
        .call(|host, player| host.update_data(player, vec![given]))
        .unwrap();
    let update = |store: &str, property: &str, whole, data| ServerboundDataStorePacket {
        update: wire::BedrockDduiDataStoreUpdate {
            data_store_name: store.into(),
            property: property.into(),
            path: "slider".into(),
            data,
            property_update_count: whole,
            path_update_count: 5,
        },
    };
    for lie in [
        update("t", "p", 1, Data::Bool(true)),
        update("s", "q", 1, Data::Bool(true)),
        update("s", "p", 0, Data::Bool(true)),
        update("s", "p", 1, Data::Double(f64::NAN)),
        update("s", "p", 1, Data::String("x".repeat(5000).into())),
        update("s", &"p".repeat(300), 1, Data::Bool(true)),
    ] {
        assert!(guest.hears(lie).is_empty());
    }
    let heard = ClientMessage::DataChanged {
        store: "s".into(),
        property: "p".into(),
        path: "slider".into(),
        value: Data::Double(0.5),
    };
    assert_eq!(guest.hears(update("s", "p", 1, Data::Double(0.5))), [heard]);
    let ours = wit::DataChange::Path(wit::DataPath {
        store: "s".into(),
        property: "p".into(),
        path: "slider".into(),
        value: wit::DataValue::Number(1.0),
    });
    guest
        .call(|host, player| host.update_data(player, vec![ours]))
        .unwrap();
    let sent = guest.sent();
    let [McpePacketData::ClientboundDataStorePacket(data)] = sent.as_slice() else {
        panic!("{sent:?}");
    };
    let [wire::ClientboundDataStorePacketUpdatesItem::DataStoreUpdate(next)] =
        data.updates.as_slice()
    else {
        panic!("{data:?}");
    };
    assert_eq!((next.property_update_count, next.path_update_count), (1, 6));
}

/// A client cannot fill a plugin's ears: names, sizes and the rate are bounded.
#[test]
fn script_messages_of_a_client_are_bounded() {
    let mut guest = Guest::new();
    let said = |id: &str, message: &[u8]| ScriptMessagePacket {
        message_id: id.into(),
        message_value: message.to_vec().into(),
    };
    let heard = ClientMessage::Script {
        id: "example:score".into(),
        message: "3".into(),
    };
    assert_eq!(guest.hears(said("example:score", b"3")), [heard]);
    for lie in [
        said("score", b"3"),
        said(&format!("a:{}", "x".repeat(300)), b"3"),
        said("example:score", &[0xff, 0xfe]),
        said("example:score", &vec![b'x'; LONG + 1]),
    ] {
        assert!(guest.hears(lie).is_empty());
    }
    let flood: usize = (0..500)
        .map(|_| guest.hears(said("example:score", b"3")).len())
        .sum();
    assert!((1..=40).contains(&flood), "{flood} of 500 in one tick");
}

/// The two places of a player have a name each, and the older call gives the
/// eyes.
#[test]
fn a_player_has_feet_and_eyes() {
    let mut guest = Guest::new();
    let feet = guest.call(|host, player| host.get_feet(player));
    let eyes = guest.call(|host, player| host.get_eyes(player));
    let position = guest.call(|host, player| host.get_position(player));
    assert!((eyes.y - feet.y - 1.62).abs() < 1e-3, "{feet:?} {eyes:?}");
    assert_eq!(
        (eyes.x, eyes.y, eyes.z),
        (position.x, position.y, position.z)
    );
    assert_eq!((eyes.x, eyes.z), (feet.x, feet.z));
}
