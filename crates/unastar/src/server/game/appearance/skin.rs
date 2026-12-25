//! Changing a skin during play (`PlayerSkin`).
//!
//! The skin a client sends is checked by the rules its login skin passed
//! (`jolyne::auth::ClientData::validate`), bounded in size, written the way
//! BDS 1.26.51 forwards a login's skin (`roster::skin`: the geometry parsed
//! and written again, no PlayFab id, never trusted), kept in the player's
//! list entry for later joiners, and sent to every other player, whose
//! player lists hold the old one.
//!
//! A change costs the server one skin per player online, so a player gets
//! one every [`SKIN_CHANGE_TICKS`]. The newest skin sent meanwhile waits for
//! its turn; older ones are forgotten.
//!
//! No capture has a `PlayerSkin`: who gets it, the two names in it (sent
//! empty here) and BDS's limits are not measured.

use bevy_ecs::prelude::*;
use jolyne::valentine::types::{
    EnumsSharedTypespersonaArmSizeType, EnumsSharedTypespersonaPieceType, SerializedSkinRef,
    SkinImage,
};
use jolyne::valentine::{McpePacket, PlayerSkinPacket};
use valentine::bedrock::codec::BedrockSized;

use crate::ecs::resources::TickCounter;
use crate::entity::components::PlayerSession;
use crate::server::game::roster::{
    RosterEntry, geometry_json, is_json_object, is_tint_key, online,
};

/// The largest skin a player may change to, in bytes on the wire: a 256 by
/// 256 persona skin with its cape, geometry and face animations fits twice.
pub const MAX_SKIN_BYTES: usize = 512 * 1024;
/// The longest side of a skin's images.
pub const MAX_IMAGE_SIDE: u32 = 1024;
/// Entries of each of a skin's lists (animations, pieces, tints); the
/// lists' limits at login.
const MAX_ANIMATIONS: usize = 32;
const MAX_PIECES: usize = 128;
/// Frames of an animated image.
const MAX_FRAMES: f32 = 1024.0;
/// Ticks between two skin changes of a player (ten seconds).
pub const SKIN_CHANGE_TICKS: u64 = 200;

/// Why a skin was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SkinRefusal {
    #[error("the skin is too large")]
    TooLarge,
    #[error("the {0} does not match its width and height or is too large")]
    Image(&'static str),
    #[error("too many {0}")]
    TooMany(&'static str),
    #[error("the skin has no id")]
    NoId,
    #[error("the {0} is not a JSON object")]
    NotJson(&'static str),
    #[error("unknown {0}")]
    Unknown(&'static str),
}

/// The newest skin a player asked for, not applied yet.
#[derive(Component)]
#[component(storage = "SparseSet")]
pub struct WaitingSkin(Box<SerializedSkinRef>);

/// The tick from which a player may change its skin again.
#[derive(Component, Debug, Clone, Copy)]
pub struct NextSkinChange(u64);

fn check_image(image: &SkinImage, what: &'static str) -> Result<(), SkinRefusal> {
    let (width, height) = (image.width, image.height);
    // The sides first: the product of two larger ones could overflow.
    let fits = width <= MAX_IMAGE_SIDE
        && height <= MAX_IMAGE_SIDE
        && (width == 0) == (height == 0)
        && image.image_bytes.len() == (width * height * 4) as usize;
    fits.then_some(()).ok_or(SkinRefusal::Image(what))
}

/// The skin others are shown for `skin`, or why it is refused.
pub fn checked(mut skin: SerializedSkinRef) -> Result<SerializedSkinRef, SkinRefusal> {
    if skin.encoded_size() > MAX_SKIN_BYTES {
        return Err(SkinRefusal::TooLarge);
    }
    if skin.id.is_empty() {
        return Err(SkinRefusal::NoId);
    }
    check_image(&skin.image_data, "skin image")?;
    if skin.image_data.image_bytes.is_empty() {
        return Err(SkinRefusal::Image("skin image"));
    }
    check_image(&skin.cape_image_data, "cape image")?;
    if skin.animated_image_data.len() > MAX_ANIMATIONS {
        return Err(SkinRefusal::TooMany("animations"));
    }
    for animation in &skin.animated_image_data {
        check_image(&animation.skin_image, "animated image")?;
        // NaN is in no range.
        if !(0.0..=MAX_FRAMES).contains(&animation.frames) {
            return Err(SkinRefusal::TooMany("animation frames"));
        }
    }
    if skin.persona_pieces.len() > MAX_PIECES || skin.piece_tint_colors.len() > MAX_PIECES {
        return Err(SkinRefusal::TooMany("persona pieces"));
    }
    if skin.persona_pieces.iter().any(|piece| {
        matches!(
            piece.piece_type,
            EnumsSharedTypespersonaPieceType::Unknown
                | EnumsSharedTypespersonaPieceType::UnknownValue(_)
        )
    }) || skin
        .piece_tint_colors
        .iter()
        .any(|tint| !is_tint_key(&tint.key))
    {
        return Err(SkinRefusal::Unknown("persona piece type"));
    }
    if !matches!(
        skin.arm_size,
        EnumsSharedTypespersonaArmSizeType::Slim | EnumsSharedTypespersonaArmSizeType::Wide
    ) {
        return Err(SkinRefusal::Unknown("arm size"));
    }
    if !is_json_object(&skin.resource_patch) {
        return Err(SkinRefusal::NotJson("resource patch"));
    }
    let geometry = skin.geometry_data.trim();
    if !geometry.is_empty() && geometry != "null" && !is_json_object(geometry) {
        return Err(SkinRefusal::NotJson("geometry"));
    }
    skin.geometry_data = geometry_json(geometry).into();
    if skin.geometry_data_min_engine_version.is_empty() {
        skin.geometry_data_min_engine_version = "0.0.0".into();
    }
    skin.full_id = format!("{}{}", skin.id, skin.cape_id).into();
    // The server's to say, as for a login's skin.
    skin.play_fab_id = "".into();
    skin.trusted_skin_flag = "false".into();
    skin.is_primary_user = false;
    // Numbers can take more room written BDS's way than the client's.
    if skin.encoded_size() > MAX_SKIN_BYTES {
        return Err(SkinRefusal::TooLarge);
    }
    Ok(skin)
}

/// A client asks for another skin. Only its size is looked at here: a skin
/// is checked when its turn comes ([`apply_waiting_skins`]), so a client
/// cannot make the server parse one per packet.
pub fn change_requested(world: &mut World, player: Entity, packet: PlayerSkinPacket) {
    if world.get::<RosterEntry>(player).map(RosterEntry::uuid) != Some(packet.uuid) {
        tracing::debug!(?player, "Ignoring PlayerSkin for another player");
        return;
    }
    if packet.serialized_skin.encoded_size() > MAX_SKIN_BYTES {
        tracing::debug!(?player, "Ignoring an oversized PlayerSkin");
        return;
    }
    world
        .entity_mut(player)
        .insert(WaitingSkin(Box::new(packet.serialized_skin)));
}

/// System (exclusive, `NetworkSendSet`): apply the waiting skins whose turn
/// has come.
pub fn apply_waiting_skins(
    world: &mut World,
    waiting: &mut QueryState<(Entity, Option<&NextSkinChange>), With<WaitingSkin>>,
) {
    let now = world.resource::<TickCounter>().current;
    let due: Vec<Entity> = waiting
        .iter(world)
        .filter(|(_, next)| next.is_none_or(|next| next.0 <= now))
        .map(|(player, _)| player)
        .collect();
    for player in due {
        let mut entity = world.entity_mut(player);
        // A refused skin takes the turn too: checking it was the cost.
        entity.insert(NextSkinChange(now + SKIN_CHANGE_TICKS));
        let Some(WaitingSkin(skin)) = entity.take::<WaitingSkin>() else {
            continue;
        };
        match checked(*skin) {
            Ok(skin) => show(world, player, skin),
            Err(refusal) => tracing::debug!(?player, %refusal, "Refused a PlayerSkin"),
        }
    }
}

/// Keeps `skin` for later joiners and sends it to everyone else online.
fn show(world: &mut World, player: Entity, skin: SerializedSkinRef) {
    let Some(mut entry) = world.get_mut::<RosterEntry>(player) else {
        return;
    };
    entry.0.serialized_skin = skin.clone();
    let packet = McpePacket::from(PlayerSkinPacket {
        uuid: entry.uuid(),
        serialized_skin: skin,
        localized_new_skin_name: "".into(),
        localized_old_skin_name: "".into(),
    });
    for (other, _) in online(world) {
        if other != player
            && let Some(session) = world.get::<PlayerSession>(other)
        {
            let _ = session.send(packet.clone());
        }
    }
}
