//! What a plugin shows a player (`send-toast` and the calls below it in
//! `types.wit`), read into packets.
//!
//! A plugin is trusted with its server, but a slip of it must not reach every
//! client: numbers are finite and inside bounds, texts and lists have a length,
//! ids are ones the server gave, and an actor's property takes only what its
//! definition allows. Else the call returns what is wrong and nothing is sent.

use bevy_ecs::world::World;
use jolyne::valentine::bedrock::codec::{BedrockCodec, BedrockString, Nbt};
use jolyne::valentine::types::{
    self as wire, EnumsClientboundTextureShiftPacketPayloadAction as TextureAction,
    EnumsGraphicsOverrideParameterType as GraphicsParameter,
    EnumsScriptModuleMinecraftScriptPrimitiveShapeType as ShapeType,
    PlayerUpdateEntityOverridesPacketUpdate as Override,
    PrimitiveShapeDataPayloadExtraShapeData as ShapeData,
};
use jolyne::valentine::{
    AddVolumeEntityPacket, ClientboundTextureShiftPacket, ClientboundUpdateSoundDataPacket,
    GraphicsOverrideParameterPacket, PlaySoundPacket, PlayerUpdateEntityOverridesPacket,
    PrimitiveShapesPacket, ScriptMessagePacket, SendPartyDestinationCookiePacket,
    ServerPresenceInfoPacket, ToastRequestPacket,
};
use serde_json::Value;
use unastar_data::actor_definitions::PropertyKind;
use zuri_nbt::{NBTTag, encoding::NetworkLittleEndian, tag};

use super::wit_types as wit;
use crate::dimension::Dimension;
use crate::entity::components::{Position, RuntimeId};
use crate::entity::definition::properties::ActorProperties;
use crate::entity::mob::MobKind;
use crate::server::game::shown::{ClientMessage, DataChange};

/// The longest name (of a sound, a screen, a store, a fog), in bytes.
const NAME: usize = 256;
/// The longest name of a biome (Mojang's protocol notes).
const BIOME: usize = 255;
/// The longest party cookie and destination (Mojang's protocol notes).
const COOKIE: usize = 2048;
const DESTINATION: usize = 64;
/// The longest text a player reads, in bytes.
const TEXT: usize = 4096;
/// The longest JSON of a property and the longest script message, in bytes.
const LONG: usize = 32 * 1024;
/// How deep lists and maps in the JSON of a property may go.
const DEEPEST: usize = 16;
/// The most entries of any list in one call.
const MOST: usize = 256;
/// The most values by the time of day (Mojang's protocol notes).
const MOST_KEYFRAMES: usize = 255;
/// The farthest coordinate, well past what a world has.
const FARTHEST: f64 = 32_000_000.0;
/// The largest size, radius or time of a shape.
const LARGEST: f32 = 100_000.0;
/// The largest factor of a shape, as in Mojang's script API.
const LARGEST_SCALE: f32 = 1_000.0;
/// The loudest and the highest a sound is played.
const LOUDEST: f32 = 1_000.0;
const HIGHEST: f32 = 256.0;
/// How far actors are looked for, in blocks.
const NEAR: f64 = 64.0;
/// The engine version a volume's definition claims.
const ENGINE_VERSION: &str = "1.26.51";

/// Why a plugin's value is not sent.
#[derive(Debug, thiserror::Error, PartialEq)]
pub(super) enum Wrong {
    #[error("{0} is empty")]
    Empty(&'static str),
    #[error("{0} is longer than {1} bytes")]
    TooLong(&'static str, usize),
    #[error("{0} has more than {1} entries")]
    TooMany(&'static str, usize),
    #[error("{0} is no number from {1} to {2}")]
    OutOfRange(&'static str, f64, f64),
    #[error("the JSON cannot be read: {0}")]
    Json(String),
    #[error("the JSON goes deeper than {most} levels", most = DEEPEST)]
    TooDeep,
    #[error("the id of a script message needs a namespace: \"example:name\"")]
    NoNamespace,
    #[error("the server gave nothing the id {0}")]
    UnknownId(u64),
    #[error("the plugin has shown this player enough for one tick")]
    TooMuch,
    #[error("a color setting takes three numbers, not one")]
    NotAColor,
    #[error("there is no actor {0} in this dimension")]
    Nobody(i64),
    #[error("there is no actor {0} with properties in this dimension")]
    NoActor(i64),
    #[error("the actor has no property {0} that clients know")]
    NoProperty(String),
    #[error("the property {0} does not take this value")]
    NotItsKind(String),
    #[error("cannot be encoded: {0}")]
    Encoding(String),
}

type Checked<T> = Result<T, Wrong>;

fn text(what: &'static str, value: &str, most: usize) -> Checked<BedrockString> {
    if value.len() > most {
        return Err(Wrong::TooLong(what, most));
    }
    Ok(value.into())
}

fn name(what: &'static str, value: &str) -> Checked<BedrockString> {
    if value.is_empty() {
        return Err(Wrong::Empty(what));
    }
    text(what, value, NAME)
}

/// `value` when it lies in the range; NaN lies in none.
fn within(what: &'static str, value: f32, least: f32, most: f32) -> Checked<f32> {
    if (least..=most).contains(&value) {
        Ok(value)
    } else {
        Err(Wrong::OutOfRange(what, least.into(), most.into()))
    }
}

fn triple(what: &'static str, value: &wit::Vec3, most: f64) -> Checked<wire::Vec3> {
    if [value.x, value.y, value.z]
        .iter()
        .any(|part| !(-most..=most).contains(part))
    {
        return Err(Wrong::OutOfRange(what, -most, most));
    }
    Ok(wire::Vec3 {
        x: value.x as f32,
        y: value.y as f32,
        z: value.z as f32,
    })
}

fn few<T>(what: &'static str, list: &[T], most: usize) -> Checked<()> {
    if list.len() > most {
        return Err(Wrong::TooMany(what, most));
    }
    Ok(())
}

pub(super) fn toast(title: &str, content: &str) -> Checked<ToastRequestPacket> {
    Ok(ToastRequestPacket {
        title: text("the title", title, TEXT)?,
        content: text("the content", content, TEXT)?,
    })
}

pub(super) fn screen(id: &str) -> Checked<BedrockString> {
    name("the screen", id)
}

// ── The data of screens ─────────────────────────────────────────────────────

fn dynamic(value: Value, depth: usize) -> Checked<wire::CerealDynamicValue> {
    use wire::CerealDynamicValue as Dynamic;
    if depth > DEEPEST {
        return Err(Wrong::TooDeep);
    }
    Ok(match value {
        Value::Null => Dynamic::None,
        Value::Bool(truth) => Dynamic::Bool(truth),
        Value::Number(number) => match number.as_i64() {
            Some(whole) => Dynamic::Int64(whole),
            None => Dynamic::Double(number.as_f64().unwrap_or_default()),
        },
        Value::String(text) => Dynamic::String(text.as_str().into()),
        Value::Array(values) => Dynamic::List(
            values
                .into_iter()
                .map(|value| dynamic(value, depth + 1))
                .collect::<Checked<_>>()?,
        ),
        Value::Object(fields) => Dynamic::Map(
            fields
                .into_iter()
                .map(|(key, value)| {
                    Ok(wire::CerealDynamicValueMapItem {
                        key: key.as_str().into(),
                        value: dynamic(value, depth + 1)?,
                    })
                })
                .collect::<Checked<_>>()?,
        ),
    })
}

fn data_change(change: wit::DataChange) -> Checked<DataChange> {
    use wire::BedrockDduiDataStoreUpdateData as Data;
    Ok(match change {
        wit::DataChange::Property(wit::DataProperty {
            store,
            property,
            json,
        }) => {
            name("the store", &store)?;
            name("the property", &property)?;
            text("the JSON", &json, LONG)?;
            let value =
                serde_json::from_str(&json).map_err(|error| Wrong::Json(error.to_string()))?;
            DataChange::Property {
                store,
                property,
                value: dynamic(value, 0)?,
            }
        }
        wit::DataChange::Path(wit::DataPath {
            store,
            property,
            path,
            value,
        }) => {
            name("the store", &store)?;
            name("the property", &property)?;
            name("the path", &path)?;
            let value = match value {
                wit::DataValue::Number(number) if number.is_finite() => Data::Double(number),
                wit::DataValue::Number(_) => {
                    return Err(Wrong::OutOfRange("the value", f64::MIN, f64::MAX));
                }
                wit::DataValue::Truth(truth) => Data::Bool(truth),
                wit::DataValue::Text(value) => Data::String(text("the value", &value, LONG)?),
            };
            DataChange::Path {
                store,
                property,
                path,
                value,
            }
        }
        wit::DataChange::Removed(store) => {
            name("the store", &store)?;
            DataChange::Removed { store }
        }
    })
}

pub(super) fn data(changes: Vec<wit::DataChange>) -> Checked<Vec<DataChange>> {
    few("the list of changes", &changes, MOST)?;
    // Together no longer than one property may be, so that the packet stays small.
    let long: usize = changes
        .iter()
        .map(|change| match change {
            wit::DataChange::Property(change) => change.json.len(),
            wit::DataChange::Path(wit::DataPath {
                value: wit::DataValue::Text(value),
                ..
            }) => value.len(),
            _ => 0,
        })
        .sum();
    if long > LONG {
        return Err(Wrong::TooLong("the list of changes", LONG));
    }
    changes.into_iter().map(data_change).collect()
}

// ── Shapes and volumes ──────────────────────────────────────────────────────

/// How many segments a shape is drawn with; none would be no shape.
fn segments(count: u8) -> Checked<u8> {
    if count == 0 {
        return Err(Wrong::OutOfRange("the number of segments", 1.0, 255.0));
    }
    Ok(count)
}

fn round(shape: &wit::RoundShape) -> Checked<(wire::Vec2, f32, u8)> {
    let radius = wire::Vec2 {
        x: within("the radius", shape.radius.0, 0.0, LARGEST)?,
        y: within("the radius", shape.radius.1, 0.0, LARGEST)?,
    };
    let height = within("the height", shape.height, 0.0, LARGEST)?;
    Ok((radius, height, segments(shape.segments)?))
}

fn shape_kind(kind: wit::ShapeKind) -> Checked<(ShapeType, ShapeData)> {
    use wit::ShapeKind as Kind;
    let large = f64::from(LARGEST);
    let size = |value: f32| within("the size", value, 0.0, LARGEST);
    Ok(match kind {
        Kind::Line(to) => (
            ShapeType::Line,
            ShapeData::LineDataPayload(wire::LineDataPayload {
                line_end_location: triple("the end", &to, FARTHEST)?,
            }),
        ),
        Kind::Box(bound) => (
            ShapeType::Box,
            ShapeData::BoxDataPayload(wire::BoxDataPayload {
                box_bound: triple("the size", &bound, large)?,
            }),
        ),
        // A circle has no data of its own: it takes its segments as a sphere does.
        Kind::Sphere(num_segments) => (
            ShapeType::Sphere,
            ShapeData::SphereDataPayload(wire::SphereDataPayload {
                num_segments: segments(num_segments)?,
            }),
        ),
        Kind::Circle(num_segments) => (
            ShapeType::Circle,
            ShapeData::SphereDataPayload(wire::SphereDataPayload {
                num_segments: segments(num_segments)?,
            }),
        ),
        Kind::Text(says) => (
            ShapeType::Text,
            ShapeData::TextDataPayload(wire::TextDataPayload {
                text: text("the text", &says, TEXT)?,
                use_rotation: false,
                background_color: None,
                line_gap_height: 0.0,
                depth_test: true,
                show_backface: true,
                show_text_backface: true,
            }),
        ),
        Kind::Arrow(arrow) => (
            ShapeType::Arrow,
            ShapeData::ArrowDataPayload(wire::ArrowDataPayload {
                arrow_end_location: Some(triple("the end", &arrow.to, FARTHEST)?),
                arrow_head_length: Some(size(arrow.head_length)?),
                arrow_head_radius: Some(size(arrow.head_radius)?),
                num_segments: Some(segments(arrow.segments)?),
            }),
        ),
        Kind::Cylinder(shape) => {
            // The same at both ends.
            let (radius, height, num_segments) = round(&shape)?;
            let ends = |radius| wire::Vec2 {
                x: radius,
                y: radius,
            };
            (
                ShapeType::Cylinder,
                ShapeData::CylinderDataPayload(wire::CylinderDataPayload {
                    radius_x: ends(radius.x),
                    radius_z: ends(radius.y),
                    height,
                    num_segments,
                }),
            )
        }
        Kind::Pyramid(shape) => (
            ShapeType::Pyramid,
            ShapeData::PyramidDataPayload(wire::PyramidDataPayload {
                width: size(shape.width)?,
                depth: Some(size(shape.depth)?),
                height: size(shape.height)?,
            }),
        ),
        Kind::Ellipsoid(shape) => (
            ShapeType::Ellipsoid,
            ShapeData::EllipsoidDataPayload(wire::EllipsoidDataPayload {
                radii: triple("the radii", &shape.radii, large)?,
                segments_per_axis: segments(shape.segments)?,
            }),
        ),
        Kind::Cone(shape) => {
            let (radii, height, num_segments) = round(&shape)?;
            (
                ShapeType::Cone,
                ShapeData::ConeDataPayload(wire::ConeDataPayload {
                    radii,
                    height,
                    num_segments,
                }),
            )
        }
    })
}

/// `shape` under the id `network_id`, in the dimension of `world`.
pub(super) fn shape(
    world: &mut World,
    network_id: u64,
    shape: wit::Shape,
) -> Checked<PrimitiveShapesPacket> {
    let (shape_type, extra_shape_data) = shape_kind(shape.kind)?;
    if let Some(actor) = shape.attached_to {
        let mut actors = world.query::<&RuntimeId>();
        if !actors.iter(world).any(|id| id.0 == actor) {
            return Err(Wrong::Nobody(actor));
        }
    }
    let color = shape.color;
    // Zero is never (Mojang's protocol notes); a shape that is changed would
    // otherwise keep the time it had.
    let lifetime = match shape.lifetime {
        Some(seconds) => within("the lifetime", seconds, f32::MIN_POSITIVE, LARGEST)?,
        None => 0.0,
    };
    let render_distance = shape
        .render_distance
        .map(|blocks| within("the render distance", blocks, 0.0, LARGEST))
        .transpose()?;
    Ok(shapes(vec![wire::PrimitiveShapeDataPayload {
        network_id,
        shape_type: Some(shape_type),
        location: Some(triple("the position", &shape.position, FARTHEST)?),
        scale: Some(within("the scale", shape.scale, 0.0, LARGEST_SCALE)?),
        rotation: Some(triple("the rotation", &shape.rotation, 1_000.0)?),
        total_time_left: Some(lifetime),
        maximum_render_distance: render_distance,
        color: Some(wire::MceColor {
            color: i32::from_be_bytes([color.alpha, color.red, color.green, color.blue]),
        }),
        dimension_id: Some(wire::DimensionType {
            value: Dimension::of(world).wire(),
        }),
        attached_to_entity_id: shape
            .attached_to
            .map(|actor_unique_id| wire::ActorUniqueId { actor_unique_id }),
        extra_shape_data,
    }]))
}

fn shapes(shapes: Vec<wire::PrimitiveShapeDataPayload>) -> PrimitiveShapesPacket {
    PrimitiveShapesPacket {
        arrayofprimitiveshapescanbeamixofnewupdatedorremoved: shapes,
    }
}

/// The shapes with these ids are gone: they have no type any more.
pub(super) fn no_shapes(ids: &[u64]) -> Checked<PrimitiveShapesPacket> {
    few("the list of ids", ids, MOST)?;
    Ok(shapes(
        ids.iter()
            .map(|&network_id| wire::PrimitiveShapeDataPayload {
                network_id,
                ..Default::default()
            })
            .collect(),
    ))
}

/// The components of `volume` are those its definition in a pack would have.
pub(super) fn volume(
    world: &World,
    id: u32,
    volume: &wit::Volume,
) -> Checked<AddVolumeEntityPacket> {
    let fog = name("the fog", &volume.fog)?;
    let fog = [
        (
            "fog_identifier".to_owned(),
            NBTTag::String(fog.to_string().into()),
        ),
        ("priority".to_owned(), NBTTag::Int(volume.priority.into())),
    ];
    let components = tag::Compound(
        [(
            "minecraft:fog".to_owned(),
            NBTTag::Compound(tag::Compound(fog.into_iter().collect())),
        )]
        .into_iter()
        .collect(),
    );
    let mut bytes = Vec::new();
    NBTTag::Compound(components)
        .write(&mut bytes, NetworkLittleEndian)
        .map_err(|error| Wrong::Encoding(error.to_string()))?;
    let identifier = name("the identifier", &volume.identifier)?;
    let (one, other) = &volume.corners;
    let far = FARTHEST as i32;
    let inside = |corner: &wit::BlockPos| {
        [corner.x, corner.y, corner.z]
            .iter()
            .all(|part| (-far..=far).contains(part))
    };
    if !(inside(one) && inside(other)) {
        return Err(Wrong::OutOfRange("a corner", -FARTHEST, FARTHEST));
    }
    Ok(AddVolumeEntityPacket {
        entity_network_id: wire::EntityNetId { raw_id: id },
        components: Nbt(bytes.into()),
        json_identifier: identifier,
        instance_name: format!("volume_{id}").as_str().into(),
        min_bounds: wire::BlockPos {
            x: one.x.min(other.x),
            y: one.y.min(other.y),
            z: one.z.min(other.z),
        },
        max_bounds: wire::BlockPos {
            x: one.x.max(other.x),
            y: one.y.max(other.y),
            z: one.z.max(other.z),
        },
        dimension_type: wire::DimensionType {
            value: Dimension::of(world).wire(),
        },
        engine_version: ENGINE_VERSION.into(),
    })
}

// ── Sounds ──────────────────────────────────────────────────────────────────

fn volume_of_sound(value: f32) -> Checked<f32> {
    within("the volume", value, 0.0, LOUDEST)
}

fn pitch(value: f32) -> Checked<f32> {
    within("the pitch", value, 0.0, HIGHEST)
}

pub(super) fn sound(id: u64, sound: &wit::Sound) -> Checked<PlaySoundPacket> {
    name("the sound", &sound.name)?;
    triple("the position", &sound.position, FARTHEST)?;
    let at = glam::DVec3::new(sound.position.x, sound.position.y, sound.position.z);
    Ok(PlaySoundPacket {
        server_sound_handle: Some(wire::ServerSoundHandle {
            server_sound_handle: id,
        }),
        ..crate::command::exec::play_sound(
            &sound.name,
            at,
            volume_of_sound(sound.volume)?,
            pitch(sound.pitch)?,
        )
    })
}

/// One change of a sound that plays. The packet has seven places for it, each
/// of which can hold any change; public server software fills all with the same
/// one and reports that clients read the last.
pub(super) fn sound_change(
    id: u64,
    change: wit::SoundChange,
) -> Checked<ClientboundUpdateSoundDataPacket> {
    /// The same change as each of the seven types.
    macro_rules! seven_times {
        ($variant:ident($data:expr)) => {{
            let data = $data;
            ClientboundUpdateSoundDataPacket {
                server_sound_handle: wire::ServerSoundHandle {
                    server_sound_handle: id,
                },
                stop: wire::ClientboundUpdateSoundDataPacketStop::$variant(data.clone()),
                set_volume: wire::ClientboundUpdateSoundDataPacketSetVolume::$variant(data.clone()),
                set_pitch: wire::ClientboundUpdateSoundDataPacketSetPitch::$variant(data.clone()),
                fade: wire::ClientboundUpdateSoundDataPacketFade::$variant(data.clone()),
                seek_to: wire::ClientboundUpdateSoundDataPacketSeekTo::$variant(data.clone()),
                pause: wire::ClientboundUpdateSoundDataPacketPause::$variant(data.clone()),
                resume: wire::ClientboundUpdateSoundDataPacketResume::$variant(data),
            }
        }};
    }
    use wit::SoundChange as Change;
    let seconds = |value: f32| within("the seconds", value, 0.0, LARGEST);
    Ok(match change {
        Change::Stop => seven_times!(Stop(wire::SoundDataEventStop {})),
        Change::SetVolume(volume) => seven_times!(SetVolume(wire::SoundDataEventSetVolume {
            volume: volume_of_sound(volume)?,
        })),
        Change::SetPitch(value) => seven_times!(SetPitch(wire::SoundDataEventSetPitch {
            pitch: pitch(value)?,
        })),
        Change::Fade(fade) => seven_times!(Fade(wire::SoundDataEventFade {
            duration: seconds(fade.seconds)?,
            target_volume: volume_of_sound(fade.volume)?,
        })),
        Change::Seek(to) => seven_times!(SeekTo(wire::SoundDataEventSeekTo {
            seconds: seconds(to)?,
        })),
        Change::Pause => seven_times!(Pause(wire::SoundDataEventPause {})),
        Change::Resume => seven_times!(Resume(wire::SoundDataEventResume {})),
    })
}

// ── Rendering ───────────────────────────────────────────────────────────────

pub(super) fn texture_shift(shift: &wit::TextureShift) -> Checked<ClientboundTextureShiftPacket> {
    few("the list of steps", &shift.all_steps, MOST)?;
    Ok(ClientboundTextureShiftPacket {
        action_id: match shift.action {
            wit::TextureShiftAction::Initialize => TextureAction::Initialize,
            wit::TextureShiftAction::Start => TextureAction::Start,
            wit::TextureShiftAction::SetEnabled => TextureAction::Setenabled,
            wit::TextureShiftAction::Sync => TextureAction::Sync,
        },
        collection_name: name("the collection", &shift.collection)?,
        from_step: text("a step", &shift.from_step, NAME)?,
        to_step: text("a step", &shift.to_step, NAME)?,
        all_steps: shift
            .all_steps
            .iter()
            .map(|step| name("a step", step))
            .collect::<Checked<_>>()?,
        current_length_in_ticks: shift.elapsed_ticks,
        total_length_in_ticks: shift.total_ticks,
        enabled: shift.enabled,
    })
}

/// The settings of the contract are those of the protocol, in its order.
fn graphics_parameter(parameter: wit::GraphicsParameter) -> Checked<GraphicsParameter> {
    GraphicsParameter::decode(&mut [parameter as u8].as_slice(), ())
        .map_err(|error| Wrong::Encoding(error.to_string()))
}

/// Whether a setting is a color, by its name.
fn is_color(parameter: wit::GraphicsParameter) -> bool {
    use wit::GraphicsParameter as Parameter;
    matches!(
        parameter,
        Parameter::SkyZenithColor
            | Parameter::SkyHorizonColor
            | Parameter::SunColor
            | Parameter::MoonColor
            | Parameter::FlashColor
            | Parameter::AmbientColor
    )
}

pub(super) fn graphics(
    parameter: wit::GraphicsParameter,
    value: wit::GraphicsValue,
    biome: Option<&str>,
) -> Checked<GraphicsOverrideParameterPacket> {
    let most = f64::from(f32::MAX);
    let mut packet = GraphicsOverrideParameterPacket {
        parameter_keyframe_values: Vec::new(),
        float_value: None,
        vec_3_value: None,
        biome_identifier: match biome {
            Some("") => return Err(Wrong::Empty("the biome")),
            Some(biome) => text("the biome", biome, BIOME)?,
            None => "".into(),
        },
        // It is sent to one player and is that player's.
        player_identifier: None,
        identifierfor_parameter: graphics_parameter(parameter)?,
        reset_parameter: false,
    };
    match value {
        wit::GraphicsValue::Number(_) if is_color(parameter) => return Err(Wrong::NotAColor),
        wit::GraphicsValue::Number(value) => {
            packet.float_value = Some(within("the value", value, f32::MIN, f32::MAX)?);
        }
        wit::GraphicsValue::Triple(value) => {
            packet.vec_3_value = Some(triple("the value", &value, most)?);
        }
        wit::GraphicsValue::ByTime(values) => {
            few("the list of values", &values, MOST_KEYFRAMES)?;
            if values.is_empty() {
                return Err(Wrong::Empty("the list of values"));
            }
            packet.parameter_keyframe_values = values
                .iter()
                .map(|(time, value)| {
                    Ok(
                        wire::GraphicsOverrideParameterPacketParameterKeyframeValuesItem {
                            key: within("the time of day", *time, 0.0, 1.0)?,
                            value: triple("the value", value, most)?,
                        },
                    )
                })
                .collect::<Checked<_>>()?;
        }
        wit::GraphicsValue::Reset => packet.reset_parameter = true,
    }
    Ok(packet)
}

// ── Actors ──────────────────────────────────────────────────────────────────

/// The mobs within `distance` of `feet`, the nearest first.
pub(super) fn near_actors(world: &mut World, feet: glam::DVec3, distance: f32) -> Vec<wit::Actor> {
    let reach = f64::from(distance.max(0.0)).min(NEAR);
    let mut mobs = world.query::<(&RuntimeId, &MobKind, &Position)>();
    let mut near: Vec<_> = mobs
        .iter(world)
        .map(|(id, kind, at)| (at.0.distance_squared(feet), id.0, kind, at.0))
        .filter(|(away, ..)| *away <= reach * reach)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near.truncate(MOST);
    near.into_iter()
        .map(|(_, id, kind, at)| wit::Actor {
            id,
            kind: kind.0.identifier.to_string(),
            feet: wit::Vec3 {
                x: at.x,
                y: at.y,
                z: at.z,
            },
        })
        .collect()
}

/// The name each change of an override has beside its number, as public server
/// software writes them.
const CLEAR: &str = "clearoverrides";
const REMOVE: &str = "removeoverride";
const INT: &str = "setintoverride";
const FLOAT: &str = "setfloatoverride";

fn overriding(
    actor: i64,
    property_index: u32,
    update: Override,
) -> PlayerUpdateEntityOverridesPacket {
    PlayerUpdateEntityOverridesPacket {
        target_id: wire::ActorUniqueId {
            actor_unique_id: actor,
        },
        property_index,
        update,
    }
}

fn properties(world: &mut World, actor: i64) -> Checked<&ActorProperties> {
    let mut actors = world.query::<(&RuntimeId, &ActorProperties)>();
    actors
        .iter(world)
        .find(|(id, _)| id.0 == actor)
        .map(|(_, properties)| properties)
        .ok_or(Wrong::NoActor(actor))
}

pub(super) fn property_override(
    world: &mut World,
    actor: i64,
    property: &str,
    value: &wit::PropertyValue,
) -> Checked<PlayerUpdateEntityOverridesPacket> {
    use wit::PropertyValue as Value;
    let layout = properties(world, actor)?.layout();
    let (index, kind) = layout
        .synced(property)
        .ok_or_else(|| Wrong::NoProperty(property.chars().take(NAME).collect()))?;
    let int = |value| {
        Override::IntOverride(wire::PlayerUpdateEntityOverridesPacketPayloadIntOverride {
            type_: INT.into(),
            value,
        })
    };
    let update = match (kind, value) {
        (_, Value::Actual) => Some(Override::RemoveOverride(
            wire::PlayerUpdateEntityOverridesPacketPayloadRemoveOverride {
                type_: REMOVE.into(),
            },
        )),
        (PropertyKind::Bool, Value::Truth(truth)) => Some(int(i32::from(*truth))),
        (PropertyKind::Int { min, max }, Value::Whole(whole)) => (*min..=*max)
            .contains(&i64::from(*whole))
            .then(|| int(*whole)),
        (PropertyKind::Enum { values }, Value::Choice(choice)) => values
            .iter()
            .position(|value| value == choice)
            .and_then(|place| i32::try_from(place).ok())
            .map(int),
        (PropertyKind::Float { min, max }, Value::Number(number)) => {
            (*min..=*max).contains(&f64::from(*number)).then(|| {
                Override::FloatOverride(
                    wire::PlayerUpdateEntityOverridesPacketPayloadFloatOverride {
                        type_: FLOAT.into(),
                        value: *number,
                    },
                )
            })
        }
        _ => None,
    };
    update
        .map(|update| overriding(actor, index, update))
        .ok_or_else(|| Wrong::NotItsKind(property.to_owned()))
}

pub(super) fn no_overrides(
    world: &mut World,
    actor: i64,
) -> Checked<PlayerUpdateEntityOverridesPacket> {
    properties(world, actor)?;
    let clear = Override::ClearOverride(
        wire::PlayerUpdateEntityOverridesPacketPayloadClearOverride {
            type_: CLEAR.into(),
        },
    );
    Ok(overriding(actor, 0, clear))
}

pub(super) fn script_message(id: &str, message: &str) -> Checked<ScriptMessagePacket> {
    let message_id = name("the id", id)?;
    if id
        .split_once(':')
        .is_none_or(|(namespace, rest)| namespace.is_empty() || rest.is_empty())
    {
        return Err(Wrong::NoNamespace);
    }
    text("the message", message, LONG)?;
    Ok(ScriptMessagePacket {
        message_id,
        message_value: message.as_bytes().to_vec().into(),
    })
}

pub(super) fn presence(id: Option<&str>) -> Checked<ServerPresenceInfoPacket> {
    let id = id.map(|id| name("the id", id)).transpose()?;
    Ok(ServerPresenceInfoPacket {
        presence_configuration: id.map(|id| wire::ServerConfigurationPresenceConfiguration {
            rich_presence_id: Some(id),
        }),
    })
}

pub(super) fn party_cookie(
    cookie: &str,
    intent: wit::PartyIntent,
    destination: &str,
) -> Checked<SendPartyDestinationCookiePacket> {
    Ok(SendPartyDestinationCookiePacket {
        cookie: text("the cookie", cookie, COOKIE)?,
        intent: match intent {
            wit::PartyIntent::Notify => "Notify",
            wit::PartyIntent::OptIn => "OptIn",
            wit::PartyIntent::OptOut => "OptOut",
        }
        .into(),
        destination_name: text("the destination", destination, DESTINATION)?,
    })
}

/// What a client said, in the words of the contract.
pub(super) fn client_message(message: &ClientMessage) -> wit::ClientMessage {
    use wire::BedrockDduiDataStoreUpdateData as Data;
    match message.clone() {
        ClientMessage::ScreenClosed { id, reason } => {
            wit::ClientMessage::ScreenClosed(wit::ClosedScreen {
                id,
                reason: reason.to_owned(),
            })
        }
        ClientMessage::DataChanged {
            store,
            property,
            path,
            value,
        } => wit::ClientMessage::DataChanged(wit::DataPath {
            store,
            property,
            path,
            value: match value {
                Data::Double(number) => wit::DataValue::Number(number),
                Data::Bool(truth) => wit::DataValue::Truth(truth),
                Data::String(text) => wit::DataValue::Text(text.to_string()),
            },
        }),
        ClientMessage::Script { id, message } => {
            wit::ClientMessage::Script(wit::ScriptMessage { id, message })
        }
        ClientMessage::PartyAnswered { cookie, accepted } => {
            wit::ClientMessage::PartyAnswered(wit::PartyAnswer { cookie, accepted })
        }
    }
}

#[cfg(test)]
mod tests;
