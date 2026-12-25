use super::*;
use crate::server::game::roster::probe_tests::probe_login;
use crate::server::game::roster::skin::{from_login, login_skin};
use jolyne::auth::ClientData;
use jolyne::auth::client::default_client_data;
use jolyne::valentine::types::{
    AnimatedImageData, EnumsSharedTypespersonaPieceType as Piece, SerializedPersonaPieceHandle,
};
use uuid::Uuid;

/// The skin of `side` by `side` pixels a login carries.
fn login_with_image(side: u32) -> ClientData {
    use base64::Engine as _;
    let mut login = default_client_data("Skin", Uuid::nil());
    login.skin_image_width = side;
    login.skin_image_height = side;
    login.skin_data =
        base64::engine::general_purpose::STANDARD.encode(vec![9_u8; (side * side * 4) as usize]);
    login
}

/// The two kinds of skin of the BDS 1.26.51 relay capture (classic with a
/// cape and an animated face, persona with every piece): what the others are
/// shown for the login passes as a change during play, unchanged.
#[test]
fn a_logins_skin_passes_again_unchanged() {
    for file in ["relay/client-data.json", "relay/guest-client-data.json"] {
        let login = probe_login(file, "Skin", Uuid::nil());
        login.validate().unwrap();
        let shown = login_skin(&login);
        assert_eq!(&*shown.id, login.skin_id.as_str(), "{file}");
        assert_eq!(checked(shown.clone()), Ok(shown), "{file}");
    }
}

/// Every skin a login can carry is shown: 3.5 MiB of login (decision 0078),
/// base64 twice. A 512 by 512 one is ordinary, 718 by 718 the largest.
#[test]
fn every_skin_a_login_can_carry_is_shown() {
    let largest = BATCH_BYTES / 16 * 9;
    for side in [512, 718] {
        let login = login_with_image(side);
        login.validate().unwrap();
        assert!((side * side * 4) as usize <= largest);
        assert_eq!(login_skin(&login).image_data.width, side);
    }
}

/// A login whose skin cannot be shown still joins, looking plain.
#[test]
fn a_login_without_a_showable_skin_looks_plain() {
    use base64::Engine as _;
    let mut slow = login_with_image(64);
    let numbers = format!("{{\"a\":[{}1]}}", "1e9,".repeat(125_000));
    slow.skin_geometry = base64::engine::general_purpose::STANDARD.encode(numbers);
    for login in [login_with_image(1024), slow, ClientData::default()] {
        let shown = login_skin(&login);
        assert_eq!(shown, plain());
        assert_eq!(checked(shown.clone()), Ok(shown));
    }
}

/// What the login validator refuses is refused, what the login path makes of
/// other values is made of them here too.
#[test]
fn odd_values_are_read_as_a_logins() {
    let skin = login_skin(&login_with_image(64));
    let animated = |texture, expression| SerializedSkinRef {
        animated_image_data: vec![AnimatedImageData {
            skin_image: skin.image_data.clone(),
            animated_texture_type: texture,
            frames: 2.0,
            animation_expression: expression,
        }],
        ..skin.clone()
    };
    for texture in [
        Texture::None,
        Texture::Face,
        Texture::Body32X32,
        Texture::Body128X128,
    ] {
        assert!(checked(animated(texture, Expression::Blinking)).is_ok());
    }
    assert_eq!(
        checked(animated(Texture::Unknown(4), Expression::Linear)),
        Err(SkinRefusal::Unknown("animated texture type"))
    );
    let shown = checked(animated(Texture::Face, Expression::Unknown(9))).unwrap();
    assert_eq!(
        shown.animated_image_data[0].animation_expression,
        Expression::Linear
    );

    for (piece, known) in [
        (Piece::Skeleton, true),
        (Piece::Emote, true),
        (Piece::Hands, false),
        (Piece::Unsupported, false),
        (Piece::Unknown, false),
        (Piece::UnknownValue(99), false),
    ] {
        let wearing = SerializedSkinRef {
            persona_pieces: vec![SerializedPersonaPieceHandle {
                piece_type: piece,
                ..Default::default()
            }],
            ..skin.clone()
        };
        assert_eq!(checked(wearing).is_ok(), known, "{piece:?}");
    }

    let odd_arms = SerializedSkinRef {
        arm_size: ArmSize::Unknown(7),
        ..skin.clone()
    };
    assert_eq!(checked(odd_arms).unwrap().arm_size, ArmSize::Wide);
    let raw = from_login(&login_with_image(64));
    assert_eq!(checked(raw), Ok(skin));
}
