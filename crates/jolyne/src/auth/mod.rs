//! Login authentication.
//!
//! Server side: [`decode_login_request`] splits `LoginPacket.connection_request`
//! and [`authenticate_login`] verifies it, returning the identity and the
//! typed, validated [`ClientData`].
//!
//! | Mode | Accepted | Identity |
//! |---|---|---|
//! | online | `AuthenticationType` 0 with a provider-signed `Token` | [`Trust::AwaitingKeyProof`]; authenticated (`xuid()`, `playfab_id()`, `title_id()` set) once the connection proves the client holds the token's key |
//! | offline | type 0 with any `Token`; with `allow_legacy`, type 1/2 with a self-signed `Token` or a legacy chain | unauthenticated; `xuid()` is `None` |
//!
//! Client side: see [`client`].

#[cfg(feature = "client")]
pub mod client;

#[cfg(any(feature = "client", feature = "server"))]
pub mod client_data;

#[cfg(feature = "server")]
pub mod legacy;
#[cfg(feature = "server")]
pub mod openid;
#[cfg(feature = "server")]
pub mod types;
#[cfg(feature = "server")]
mod util;

#[cfg(any(feature = "client", feature = "server"))]
pub use client_data::ClientData;
#[cfg(feature = "server")]
pub use types::{AuthenticatedLogin, Trust, ValidatedIdentity};

#[cfg(feature = "server")]
use crate::error::AuthError;
#[cfg(feature = "server")]
use tracing::{instrument, warn};
#[cfg(feature = "server")]
use types::{AuthInfo, AuthenticationType, OpenIdClaims};

/// Longest auth JSON of a login. It holds a few tokens of a kilobyte or two, and
/// is read before anything about the peer is verified.
#[cfg(feature = "server")]
pub const MAX_AUTH_INFO_BYTES: usize = 64 * 1024;

/// Decodes the length-prefixed authentication payload carried by the
/// Bedrock 26.51 (`1.26.51`, protocol 2193) `LoginPacket.connection_request` field.
///
/// Layout: `[i32 LE len][auth JSON][i32 LE len][client data JWT]`. Negative
/// lengths, truncation and trailing bytes are rejected with checked arithmetic,
/// and so is an auth JSON over [`MAX_AUTH_INFO_BYTES`].
#[cfg(feature = "server")]
pub fn decode_login_request(payload: &[u8]) -> Result<(&str, &str), AuthError> {
    fn read_i32(payload: &[u8], offset: &mut usize) -> Result<i32, AuthError> {
        let bytes = payload
            .get(*offset..)
            .and_then(<[u8]>::first_chunk::<4>)
            .ok_or(AuthError::InvalidJson)?;
        *offset += 4;
        Ok(i32::from_le_bytes(*bytes))
    }

    fn read_bytes<'a>(
        payload: &'a [u8],
        offset: &mut usize,
        length: i32,
    ) -> Result<&'a [u8], AuthError> {
        let length = usize::try_from(length).map_err(|_| AuthError::InvalidJson)?;
        let end = offset.checked_add(length).ok_or(AuthError::InvalidJson)?;
        let bytes = payload.get(*offset..end).ok_or(AuthError::InvalidJson)?;
        *offset = end;
        Ok(bytes)
    }

    let mut offset = 0;
    let auth_len = read_i32(payload, &mut offset)?;
    let auth_bytes = read_bytes(payload, &mut offset, auth_len)?;
    if auth_bytes.len() > MAX_AUTH_INFO_BYTES {
        return Err(AuthError::PayloadTooLarge(MAX_AUTH_INFO_BYTES));
    }
    let client_len = read_i32(payload, &mut offset)?;
    let client_bytes = read_bytes(payload, &mut offset, client_len)?;
    if offset != payload.len() {
        return Err(AuthError::InvalidJson);
    }

    let auth_info = std::str::from_utf8(auth_bytes).map_err(|_| AuthError::InvalidUtf8)?;
    let client_data = std::str::from_utf8(client_bytes).map_err(|_| AuthError::InvalidUtf8)?;
    Ok((auth_info, client_data))
}

/// Authenticate the two decoded values from a Bedrock `LoginPacket` request
/// against the process-wide Minecraft OpenID provider
/// ([`openid::OpenIdProvider::minecraft`]).
///
/// `auth_info_json` is the AuthenticationInfo JSON and `client_data_jwt` is
/// the raw ClientData JWT from `connection_request`. `allow_legacy` admits
/// Guest/SelfSigned authentication types in offline mode only.
///
/// Every JSON of a login is parsed into types that bound what it can grow to, so
/// besides its two arguments a login takes at most three bytes of memory per
/// character of client data and 1 MiB (`tests/login_memory.rs`).
#[cfg(feature = "server")]
pub async fn authenticate_login(
    auth_info_json: &str,
    client_data_jwt: &str,
    online_mode: bool,
    allow_legacy: bool,
) -> Result<AuthenticatedLogin, AuthError> {
    authenticate_login_with(
        openid::OpenIdProvider::minecraft(),
        auth_info_json,
        client_data_jwt,
        online_mode,
        allow_legacy,
    )
    .await
}

/// [`authenticate_login`] with an explicit provider (custom trust source or
/// deterministic tests). The provider is only consulted in online mode.
#[cfg(feature = "server")]
#[instrument(skip_all, level = "trace")]
pub async fn authenticate_login_with(
    provider: &openid::OpenIdProvider,
    auth_info_json: &str,
    client_data_jwt: &str,
    online_mode: bool,
    allow_legacy: bool,
) -> Result<AuthenticatedLogin, AuthError> {
    let auth_info: AuthInfo =
        serde_json::from_str(auth_info_json).map_err(|_| AuthError::InvalidJson)?;
    let auth_type = AuthenticationType::try_from(
        auth_info
            .authentication_type
            .ok_or(AuthError::MissingAuthType)?,
    )?;
    let token = auth_info.token.as_deref().filter(|token| !token.is_empty());
    match auth_type {
        AuthenticationType::Full => {
            let token = token.ok_or(AuthError::MissingToken)?;
            if online_mode {
                provider.validate(token, client_data_jwt).await
            } else {
                offline_token_login(token, client_data_jwt)
            }
        }
        AuthenticationType::SelfSigned | AuthenticationType::Guest => {
            // Online mode accepts only provider-signed tokens; see `legacy`
            // for why Mojang-rooted chains are not accepted.
            if online_mode || !allow_legacy {
                warn!(
                    online_mode,
                    allow_legacy, "Client attempted legacy/self-signed auth but it is not allowed"
                );
                return Err(AuthError::LegacyAuthDisabled);
            }
            // Current offline clients send a self-signed multiplayer token.
            if let Some(token) = token {
                return offline_token_login(token, client_data_jwt);
            }
            let chain = auth_info
                .certificate
                .and_then(legacy::LegacyChain::into_tokens)
                .or_else(|| auth_info.chain?.into_tokens())
                .ok_or_else(|| {
                    warn!(?auth_type, "failed to extract chain from auth info");
                    AuthError::MissingCertificate
                })?;
            let identity = legacy::offline_chain_identity(&chain)?;
            let client_data =
                openid::verify_client_data(identity.identity_public_key(), client_data_jwt)?;
            Ok(AuthenticatedLogin {
                identity,
                client_data,
            })
        }
    }
}

/// Offline multiplayer token: claims are read without signature or expiry
/// checks and the identity is always [`Trust::Unauthenticated`]. The client
/// data must still be signed by the claimed `cpk`.
#[cfg(feature = "server")]
fn offline_token_login(
    token: &str,
    client_data_jwt: &str,
) -> Result<AuthenticatedLogin, AuthError> {
    let claims: OpenIdClaims =
        util::decode_unverified_claims(token).ok_or(AuthError::InvalidJson)?;
    openid::login_from_claims(claims, client_data_jwt, Trust::Unauthenticated)
}

#[cfg(all(test, feature = "server"))]
pub(crate) mod security_tests;

#[cfg(all(test, feature = "server"))]
mod provider_tests;

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[cfg(feature = "client")]
    #[test]
    fn login_request_round_trip_preserves_length_prefixed_values() {
        let request = client::encode_login_request(r#"{"chain":["identity"]}"#, "client.jwt")
            .expect("small request");
        let (auth_info, client_data) = decode_login_request(&request).expect("valid request");
        assert_eq!(auth_info, r#"{"chain":["identity"]}"#);
        assert_eq!(client_data, "client.jwt");
    }

    /// The auth JSON is bounded, the client data (the skin) is not.
    #[cfg(feature = "client")]
    #[test]
    fn oversized_auth_info_is_refused_before_it_is_parsed() {
        let at_limit = "x".repeat(MAX_AUTH_INFO_BYTES);
        let skin = "y".repeat(2 * 1024 * 1024);
        let request = client::encode_login_request(&at_limit, &skin).unwrap();
        assert!(decode_login_request(&request).is_ok());
        let request = client::encode_login_request(&format!("{at_limit}x"), "jwt").unwrap();
        assert_eq!(
            decode_login_request(&request).unwrap_err(),
            AuthError::PayloadTooLarge(MAX_AUTH_INFO_BYTES)
        );
    }

    #[tokio::test]
    async fn authenticate_login_rejects_legacy_in_online_mode_even_when_legacy_allowed() {
        let auth_info = r#"{"AuthenticationType":2,"Certificate":{"chain":["token"]}}"#;
        let err = authenticate_login(auth_info, "ignored", true, true)
            .await
            .expect_err("online mode must not accept self-signed auth");
        assert_eq!(err, AuthError::LegacyAuthDisabled);
    }

    #[tokio::test]
    async fn authenticate_login_rejects_legacy_when_disabled() {
        let auth_info = r#"{"AuthenticationType":2,"Certificate":{"chain":["token"]}}"#;
        let err = authenticate_login(auth_info, "ignored", false, false)
            .await
            .expect_err("legacy disabled");
        assert_eq!(err, AuthError::LegacyAuthDisabled);
    }

    #[tokio::test]
    async fn authenticate_login_requires_token_for_full() {
        let auth_info = r#"{"AuthenticationType":0}"#;
        let err = authenticate_login(auth_info, "ignored", true, true)
            .await
            .expect_err("should require token");
        assert_eq!(err, AuthError::MissingToken);
    }

    #[tokio::test]
    async fn authenticate_login_requires_certificate_for_self_signed() {
        let auth_info = r#"{"AuthenticationType":2}"#;
        let err = authenticate_login(auth_info, "ignored", false, true)
            .await
            .expect_err("should require cert");
        assert_eq!(err, AuthError::MissingCertificate);
    }

    #[tokio::test]
    async fn authenticate_login_rejects_unknown_auth_type() {
        let auth_info = r#"{"AuthenticationType":99}"#;
        let err = authenticate_login(auth_info, "ignored", true, true)
            .await
            .expect_err("should reject unknown type");
        assert_eq!(err, AuthError::UnsupportedAuthType(99));
    }

    #[tokio::test]
    async fn authenticate_login_requires_auth_type() {
        let auth_info = r#"{"Token":"ignored"}"#;
        let err = authenticate_login(auth_info, "ignored", true, true)
            .await
            .expect_err("should require auth type");
        assert_eq!(err, AuthError::MissingAuthType);
    }
}
