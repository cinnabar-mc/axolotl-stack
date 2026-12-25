//! Legacy (pre-OpenID) login chains, accepted only for offline logins.
//!
//! Online mode does not accept Mojang-rooted chains: Bedrock Dedicated Server
//! 1.26.51 no longer carries the Mojang root key, so vanilla servers only
//! authenticate the OpenID multiplayer `Token`. See the auth section of the
//! crate README.

use crate::auth::types::{ChainClaims, Trust, ValidatedIdentity};
use crate::auth::util::Jwt;
use crate::error::AuthError;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::de::{DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, de};

const MAX_CHAIN_TOKENS: usize = 8;
const MAX_TOKEN_BYTES: usize = 8 * 1024;
/// Objects and JSON strings a chain may be wrapped in. Clients use two: a string holding
/// an object.
const MAX_CHAIN_WRAPPERS: usize = 4;

/// The JWT chain of a legacy login, wherever the client put it: an array of tokens, an
/// object with it as `chain` or `certificate`, or a string holding either as JSON.
///
/// Holds at most one token more than a chain may have, and nothing else of the JSON: a
/// tree of values takes many times the memory of its text, and nothing about the peer has
/// been verified yet.
#[derive(Debug)]
pub struct LegacyChain(Option<Vec<String>>);

impl LegacyChain {
    /// The tokens, first link first; `None` when the JSON holds no chain.
    pub(crate) fn into_tokens(self) -> Option<Vec<String>> {
        self.0
    }
}

impl<'de> Deserialize<'de> for LegacyChain {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Wrappers(0).deserialize(deserializer).map(Self)
    }
}

/// Reads a chain inside this many wrappers.
struct Wrappers(usize);

impl<'de> DeserializeSeed<'de> for Wrappers {
    type Value = Option<Vec<String>>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        if self.0 > MAX_CHAIN_WRAPPERS {
            return IgnoredAny::deserialize(deserializer).map(|_| None);
        }
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Wrappers {
    type Value = Option<Vec<String>>;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a login chain")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut tokens = Vec::new();
        while let Some(token) = seq.next_element::<String>()? {
            // One too many is enough for the chain to be refused.
            if tokens.len() <= MAX_CHAIN_TOKENS {
                tokens.push(token);
            }
        }
        Ok(Some(tokens))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let (mut chain, mut certificate) = (None, None);
        while let Some(key) = map.next_key::<String>()? {
            let place = match key.as_str() {
                "chain" => &mut chain,
                "certificate" | "Certificate" => &mut certificate,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            let found = map.next_value_seed(Wrappers(self.0 + 1))?;
            *place = place.take().or(found);
        }
        Ok(chain.or(certificate))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Self::Value, E> {
        let mut json = serde_json::Deserializer::from_str(text);
        let chain = Wrappers(self.0 + 1).deserialize(&mut json);
        Ok(chain.ok().filter(|_| json.end().is_ok()).flatten())
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

/// Extracts the unauthenticated identity of an offline legacy chain.
///
/// Signatures are not checked: offline identities are client-chosen anyway,
/// and the caller binds the client data to the returned identity key.
pub(crate) fn offline_chain_identity(chain: &[String]) -> Result<ValidatedIdentity, AuthError> {
    if chain.len() > MAX_CHAIN_TOKENS {
        return Err(AuthError::ChainTooLong(MAX_CHAIN_TOKENS));
    }
    let last = chain.last().ok_or(AuthError::EmptyChain)?;
    if last.len() > MAX_TOKEN_BYTES {
        return Err(AuthError::TokenTooLarge(MAX_TOKEN_BYTES));
    }
    let header_key = Jwt::split(last)
        .and_then(|jwt| jwt.header())
        .ok()
        .and_then(|h| h.x5u.or_else(|| h.x5c.and_then(|v| v.into_iter().next())));
    let payload = last
        .split('.')
        .nth(1)
        .ok_or_else(|| AuthError::BadSignature("Invalid JWT format".into()))?;
    let payload = URL_SAFE_NO_PAD
        .decode(payload)
        .or_else(|_| STANDARD.decode(payload))
        .map_err(|e| AuthError::BadSignature(format!("Invalid offline JWT b64: {e}")))?;
    let claims: ChainClaims =
        serde_json::from_slice(&payload).map_err(|_| AuthError::InvalidJson)?;
    let key = claims
        .identity_public_key
        .filter(|key| !key.is_empty())
        .or(header_key)
        .ok_or(AuthError::MissingIdentityKey)?;
    let extra = claims.extra_data.ok_or(AuthError::MissingExtraData)?;
    ValidatedIdentity::new(extra.into(), key, Trust::Unauthenticated)
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    fn chain(json: &str) -> Option<Vec<String>> {
        serde_json::from_str::<LegacyChain>(json)
            .ok()
            .and_then(LegacyChain::into_tokens)
    }

    #[test]
    fn a_chain_is_found_in_every_form_clients_send() {
        let nested = serde_json::json!({ "chain": ["jwt1", "jwt2"] }).to_string();
        for json in [
            r#"["jwt1","jwt2"]"#.to_owned(),
            nested.clone(),
            serde_json::json!(nested).to_string(),
            serde_json::json!({ "x": [{}], "certificate": { "chain": ["jwt1", "jwt2"] } })
                .to_string(),
            serde_json::json!({ "Certificate": nested }).to_string(),
        ] {
            assert_eq!(
                chain(&json).as_deref(),
                Some(&["jwt1", "jwt2"].map(String::from)[..]),
                "{json}"
            );
        }
        for json in [
            "{}",
            r#""""#,
            r#""not json""#,
            r#"{"chain":null}"#,
            "[1]",
            "7",
        ] {
            assert_eq!(chain(json), None, "{json}");
        }
    }

    #[test]
    fn a_chain_keeps_no_more_than_it_takes_to_refuse_it() {
        let long = serde_json::json!(vec!["jwt"; 5000]).to_string();
        let tokens = chain(&long).unwrap();
        assert_eq!(tokens.len(), MAX_CHAIN_TOKENS + 1);
        assert_eq!(
            offline_chain_identity(&tokens).unwrap_err(),
            AuthError::ChainTooLong(MAX_CHAIN_TOKENS)
        );
        // Wrapped deeper than any client does.
        let deep = (0..100).fold(r#"["jwt"]"#.to_owned(), |inner, _| {
            format!(r#"{{"chain":{inner}}}"#)
        });
        assert_eq!(chain(&deep), None);
    }

    #[test]
    fn offline_chain_accepts_padded_jwt_and_is_never_authenticated() {
        let payload = serde_json::json!({
            "identityPublicKey": "key",
            "extraData": {
                "XUID": "123",
                "displayName": "User",
                "identity": "e401efb1-4838-328e-9d95-f0821e340749"
            }
        });
        // Encode with standard padding.
        let payload_b64 = STANDARD.encode(serde_json::to_vec(&payload).unwrap());
        let jwt = format!("header.{}.sig", payload_b64);

        let identity = offline_chain_identity(&[jwt]).expect("should accept padded offline jwt");
        assert_eq!(identity.display_name(), "User");
        assert!(!identity.is_authenticated());
        assert_eq!(identity.xuid(), None);
    }
}
