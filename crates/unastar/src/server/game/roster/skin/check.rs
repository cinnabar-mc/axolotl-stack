//! The one check every skin passes before others are shown it: a login's
//! ([`super::super::RosterEntry::new`]) and one changed during play
//! (`server::game::appearance::skin`).
//!
//! It holds the rules of the login validator
//! (`jolyne::auth::ClientData::validate`) on the skin as it goes on the
//! wire, what the login path makes of odd values, and limits of ours on what
//! a skin costs: the server to check, the others to receive.
//!
//! The check costs up to a tenth of a second for the largest geometry it
//! accepts. Never run it on the tick thread.

use jolyne::valentine::types::{
    EnumsSharedTypespersonaArmSizeType as ArmSize, EnumspersonaAnimatedTextureType as Texture,
    EnumspersonaAnimationExpression as Expression, SerializedSkinRef, SkinImage,
};
use valentine::bedrock::codec::BedrockSized;

use super::{is_json_object, is_known_piece, is_tint_key, written_geometry};
use crate::network::inbound::{BATCH_BYTES, LARGEST_PACKET_BYTES};

/// The largest skin, in bytes on the wire, as sent and as shown. It admits
/// every skin a login can carry within the 3.5 MiB its batch may have
/// (decision 0078): the skin is base64 twice there, so at most 1.97 MiB, and
/// the rest is room for a geometry that grows when it is written BDS's way.
/// It is also the largest packet a joined client may send.
pub const MAX_SKIN_BYTES: usize = 2 * 1024 * 1024;
const _: () = assert!(BATCH_BYTES / 16 * 9 <= MAX_SKIN_BYTES);
const _: () = assert!(LARGEST_PACKET_BYTES == MAX_SKIN_BYTES);
/// The longest side of a skin's images.
const MAX_IMAGE_SIDE: u32 = 4096;
/// A login's limits on the lists of a skin.
const MAX_ANIMATIONS: usize = 32;
const MAX_PIECES: usize = 128;
/// Frames of an animated image.
const MAX_FRAMES: f32 = 1024.0;

/// Why a skin is not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SkinRefusal {
    #[error("the skin is too large")]
    TooLarge,
    #[error("the {0} is empty, too large or does not match its width and height")]
    Image(&'static str),
    #[error("too many {0}")]
    TooMany(&'static str),
    #[error("the skin has no id")]
    NoId,
    #[error("the {0} is not a JSON object the server can write")]
    NotJson(&'static str),
    #[error("unknown {0}")]
    Unknown(&'static str),
}

fn check_image(image: &SkinImage, what: &'static str) -> Result<(), SkinRefusal> {
    let (width, height) = (image.width, image.height);
    // The sides first: the product of two larger ones could overflow.
    let fits = width <= MAX_IMAGE_SIDE
        && height <= MAX_IMAGE_SIDE
        && (width == 0) == (height == 0)
        && image.image_bytes.len() == (width * height * 4) as usize;
    fits.then_some(()).ok_or(SkinRefusal::Image(what))
}

/// The skin others are shown for `skin`, or why they are not shown it.
/// Checking a skin this returned returns it unchanged.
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
    for animation in &mut skin.animated_image_data {
        check_image(&animation.skin_image, "animated image")?;
        // NaN is in no range.
        if !(0.0..=MAX_FRAMES).contains(&animation.frames) {
            return Err(SkinRefusal::TooMany("animation frames"));
        }
        if !matches!(
            animation.animated_texture_type,
            Texture::None | Texture::Face | Texture::Body32X32 | Texture::Body128X128
        ) {
            return Err(SkinRefusal::Unknown("animated texture type"));
        }
        // A login's expression that is not blinking is linear.
        if animation.animation_expression != Expression::Blinking {
            animation.animation_expression = Expression::Linear;
        }
    }
    if skin.persona_pieces.len() > MAX_PIECES || skin.piece_tint_colors.len() > MAX_PIECES {
        return Err(SkinRefusal::TooMany("persona pieces"));
    }
    let known = skin
        .persona_pieces
        .iter()
        .all(|piece| is_known_piece(piece.piece_type))
        && skin
            .piece_tint_colors
            .iter()
            .all(|tint| is_tint_key(&tint.key));
    if !known {
        return Err(SkinRefusal::Unknown("persona piece type"));
    }
    // A login's arm size that is not slim is wide.
    if skin.arm_size != ArmSize::Slim {
        skin.arm_size = ArmSize::Wide;
    }
    if !is_json_object(&skin.resource_patch) {
        return Err(SkinRefusal::NotJson("resource patch"));
    }
    skin.geometry_data = written_geometry(&skin.geometry_data)
        .ok_or(SkinRefusal::NotJson("geometry"))?
        .into();
    if skin.geometry_data_min_engine_version.is_empty() {
        skin.geometry_data_min_engine_version = "0.0.0".into();
    }
    skin.full_id = format!("{}{}", skin.id, skin.cape_id).into();
    // The server's to say, whatever the client claims.
    skin.trusted_skin_flag = "false".into();
    skin.is_primary_user = false;
    // A geometry can grow when it is written BDS's way.
    if skin.encoded_size() > MAX_SKIN_BYTES {
        return Err(SkinRefusal::TooLarge);
    }
    Ok(skin)
}

/// What others are shown for a player whose login has no skin that can be
/// shown: grey, on the client's own player model. The player still joins.
pub fn plain() -> SerializedSkinRef {
    const SIDE: u32 = 64;
    SerializedSkinRef {
        id: "plain".into(),
        full_id: "plain".into(),
        resource_patch: r#"{"geometry":{"default":"geometry.humanoid.custom"}}"#.into(),
        image_data: SkinImage {
            width: SIDE,
            height: SIDE,
            image_bytes: [0x80, 0x80, 0x80, 0xFF]
                .repeat((SIDE * SIDE) as usize)
                .into(),
        },
        geometry_data: "null\n".into(),
        geometry_data_min_engine_version: "0.0.0".into(),
        arm_size: ArmSize::Wide,
        trusted_skin_flag: "false".into(),
        ..Default::default()
    }
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
