//! JWT helpers shared by server-side login verification: splitting a token into bounded
//! parts, checking its signature before its payload is parsed, unverified claim decoding
//! (offline logins only) and P-384 identity keys from base64 DER.

use crate::auth::openid::jwt_error;
use crate::error::AuthError;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, DecodingKey};
use p384::{PublicKey, elliptic_curve::sec1::ToEncodedPoint, pkcs8::DecodePublicKey};
use serde::{Deserialize, de::DeserializeOwned};

/// Longest encoded JWT header. A Bedrock one holds an algorithm and a key or its ID, about
/// 230 characters.
const MAX_HEADER_CHARS: usize = 4 * 1024;
/// Longest encoded JWT signature. RS256 with a 4096-bit key takes 683 characters.
const MAX_SIGNATURE_CHARS: usize = 1024;

/// A compact JWT split into its parts, none of them decoded. Only the payload may be long.
pub struct Jwt<'a> {
    header: &'a str,
    payload: &'a str,
    /// What the signature covers: `header.payload`.
    signed: &'a str,
    signature: &'a str,
}

/// The JWT header fields a login uses. Others are skipped without being kept, an embedded
/// key (`jwk`) in particular: the header is read before the peer is verified.
#[derive(Deserialize)]
pub struct JwtHeader {
    pub alg: Algorithm,
    pub kid: Option<String>,
    pub x5u: Option<String>,
    pub x5c: Option<Vec<String>>,
}

impl<'a> Jwt<'a> {
    pub fn split(token: &'a str) -> Result<Self, AuthError> {
        let malformed = || AuthError::BadSignature("Invalid JWT format".into());
        let (signed, signature) = token.rsplit_once('.').ok_or_else(malformed)?;
        let (header, payload) = signed.split_once('.').ok_or_else(malformed)?;
        if header.len() > MAX_HEADER_CHARS {
            return Err(AuthError::InvalidHeader(format!(
                "longer than {MAX_HEADER_CHARS} characters"
            )));
        }
        if signature.len() > MAX_SIGNATURE_CHARS {
            return Err(AuthError::BadSignature(format!(
                "Signature longer than {MAX_SIGNATURE_CHARS} characters"
            )));
        }
        Ok(Self {
            header,
            payload,
            signed,
            signature,
        })
    }

    pub fn header(&self) -> Result<JwtHeader, AuthError> {
        let json = URL_SAFE_NO_PAD
            .decode(self.header)
            .map_err(|error| AuthError::InvalidHeader(error.to_string()))?;
        serde_json::from_slice(&json).map_err(|error| AuthError::InvalidHeader(error.to_string()))
    }

    /// The decoded payload, once `key` has signed the text it arrived in.
    pub fn verified_payload(
        &self,
        key: &DecodingKey,
        algorithm: Algorithm,
    ) -> Result<Vec<u8>, AuthError> {
        if self.header()?.alg != algorithm {
            return Err(AuthError::BadSignature(format!("Not a {algorithm:?} JWT")));
        }
        let signed = self.signed.as_bytes();
        if !jsonwebtoken::crypto::verify(self.signature, signed, key, algorithm)
            .map_err(jwt_error)?
        {
            return Err(AuthError::BadSignature("Invalid signature".into()));
        }
        URL_SAFE_NO_PAD
            .decode(self.payload)
            .map_err(|error| AuthError::BadSignature(format!("Invalid payload: {error}")))
    }
}

/// Decodes a JWT payload without verifying it. Only for offline logins, whose
/// claims are untrusted by definition.
pub fn decode_unverified_claims<T: DeserializeOwned>(token: &str) -> Option<T> {
    let mut parts = token.split('.');
    let _header = parts.next()?;
    let payload_b64 = parts.next()?;
    let payload = URL_SAFE_NO_PAD.decode(payload_b64).ok()?;
    serde_json::from_slice(&payload).ok()
}

pub fn key_from_base64(b64: &str) -> Result<DecodingKey, AuthError> {
    let der = STANDARD
        .decode(b64)
        .map_err(|e| AuthError::BadSignature(format!("Invalid base64 key: {e}")))?;
    let public = PublicKey::from_public_key_der(&der)
        .map_err(|e| AuthError::BadSignature(format!("Invalid P-384 identity key: {e}")))?;
    Ok(DecodingKey::from_ec_der(
        public.to_encoded_point(false).as_bytes(),
    ))
}
