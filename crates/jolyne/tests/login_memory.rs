//! What the JSON of a login makes the server hold, measured with a counting allocator:
//! besides the request itself, at most three bytes per character of client data and 1 MiB,
//! whatever the client wrote (see `jolyne::auth::authenticate_login`).
//!
//! One test per binary: the allocator counts the whole process.

#![cfg(feature = "server")]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use futures::executor::block_on;
use jolyne::auth::openid::OpenIdVerifier;
use jolyne::auth::{AuthenticatedLogin, authenticate_login};
use jolyne::config::ConnectionOptions;
use jolyne::error::AuthError;
use jsonwebtoken::{Algorithm, EncodingKey, crypto};
use p384::SecretKey;
use p384::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};
use serde_json::json;

/// Live heap bytes and the most there were, with what an allocator adds to each allocation:
/// a 16-byte header and sizes rounded up to 16. Growing a buffer counts the old and the new
/// one, as when it is moved.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn counted(size: usize) -> usize {
    size.next_multiple_of(16) + 16
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let size = counted(layout.size());
        let live = LIVE.fetch_add(size, Ordering::Relaxed) + size;
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(counted(layout.size()), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MIB: usize = 1024 * 1024;

/// Runs `login` and returns its result and the most memory it held at once.
fn measured<T>(login: impl FnOnce() -> T) -> (T, usize) {
    let before = LIVE.load(Ordering::Relaxed);
    PEAK.store(before, Ordering::Relaxed);
    let result = login();
    (result, PEAK.load(Ordering::Relaxed) - before)
}

struct Client {
    signer: EncodingKey,
    /// The key as logins carry it.
    public: String,
}

impl Client {
    fn new() -> Self {
        let key = SecretKey::from_slice(&[7; 48]).unwrap();
        let pem = key.to_pkcs8_pem(LineEnding::LF).unwrap();
        Self {
            signer: EncodingKey::from_ec_pem(pem.as_bytes()).unwrap(),
            public: STANDARD.encode(key.public_key().to_public_key_der().unwrap().as_bytes()),
        }
    }

    fn jwt(&self, header: &str, payload: &str) -> String {
        let encode = |json: &str| URL_SAFE_NO_PAD.encode(json);
        let signed = format!("{}.{}", encode(header), encode(payload));
        let signature = crypto::sign(signed.as_bytes(), &self.signer, Algorithm::ES384).unwrap();
        format!("{signed}.{signature}")
    }

    /// An offline login's auth JSON, with `extra` claims in its token.
    fn auth(&self, extra: &str) -> String {
        let claims = format!(r#"{{"cpk":"{}","xname":"Player"{extra}}}"#, self.public);
        json!({ "AuthenticationType": 0, "Token": self.jwt(ES384, &claims) }).to_string()
    }
}

const ES384: &str = r#"{"alg":"ES384"}"#;

/// Arrays in arrays, as deep as serde_json reads: the JSON whose values take the most memory
/// for their text.
fn nested_arrays(bytes: usize) -> String {
    let one = format!("{}{}", "[".repeat(100), "]".repeat(100));
    vec![one.as_str(); (bytes / 201).max(1)].join(",")
}

/// Client data an honest client could send, with `fields` in place of its own.
fn client_data(fields: serde_json::Value) -> String {
    let mut data = json!({
        "DeviceOS": 1,
        "GameVersion": "1.26.70",
        "LanguageCode": "en_US",
        "SkinId": "skin",
        "SkinResourcePatch": STANDARD.encode(r#"{"geometry":{"default":"geometry.custom"}}"#),
    });
    let own = data.as_object_mut().unwrap();
    own.extend(fields.as_object().unwrap().clone());
    data.to_string()
}

/// Pixels as base64, varied enough to look like an image.
fn pixels(width: usize, height: usize) -> String {
    let bytes: Vec<u8> = (0..width * height * 4)
        .map(|at| ((at * 31) >> 3) as u8)
        .collect();
    STANDARD.encode(bytes)
}

/// A 512x512 skin with a cape, 100 KB of geometry and eight animation frames.
fn large_honest_skin() -> String {
    let cube = r#"{"origin":[-4.0,0.0,-2.0],"size":[8,12,4],"uv":[16,16]}"#;
    let cubes = vec![cube; 100_000 / (cube.len() + 1)].join(",");
    let geometry = format!(
        r#"{{"format_version":"1.12.0","minecraft:geometry":[{{"bones":[{{"cubes":[{cubes}]}}]}}]}}"#
    );
    client_data(json!({
        "SkinData": pixels(512, 512), "SkinImageWidth": 512, "SkinImageHeight": 512,
        "CapeData": pixels(64, 32), "CapeImageWidth": 64, "CapeImageHeight": 32,
        "SkinGeometryData": STANDARD.encode(geometry),
        "AnimatedImageData": [{
            "Frames": 8.0, "Image": pixels(128, 128 * 8),
            "ImageWidth": 128, "ImageHeight": 128 * 8, "Type": 3,
        }],
    }))
}

fn log_in(auth: &str, client_data: &str) -> Result<AuthenticatedLogin, AuthError> {
    block_on(authenticate_login(auth, client_data, false, true))
}

#[test]
fn a_login_takes_no_more_memory_than_stated() {
    let client = Client::new();
    let limit = ConnectionOptions::default().max_login_decompressed;
    // Leaves room for the base64 of the JWT, its signature and the auth JSON.
    let room = limit / 4 * 3 - 16 * 1024;
    let check = |name: &str, auth: &str, jwt: &str, accepted: bool| {
        assert!(
            auth.len() + jwt.len() < limit,
            "{name}: {} bytes do not reach the server",
            auth.len() + jwt.len()
        );
        let (login, peak) = measured(|| log_in(auth, jwt));
        let allowed = 3 * jwt.len() + MIB;
        println!(
            "{name}: {} characters, {peak} bytes at once, {allowed} allowed",
            jwt.len()
        );
        assert_eq!(login.is_ok(), accepted, "{name}: {:?}", login.err());
        assert!(
            peak <= allowed,
            "{name}: {peak} bytes at once, {allowed} allowed"
        );
    };
    let auth = client.auth("");

    let skin = client.jwt(ES384, &large_honest_skin());
    assert!(skin.len() > 2_900_000, "{} characters", skin.len());
    check("the largest honest skin", &auth, &skin, true);

    // What a JWT library reads for itself: registered claims and an embedded key.
    let arrays = nested_arrays(room / 2 - 64);
    let claims = client_data(json!({}));
    let claims = format!(r#"{{"aud":[{arrays}],"iss":[{arrays}],{}"#, &claims[1..]);
    check("nested claims", &auth, &client.jwt(ES384, &claims), true);
    let header = format!(
        r#"{{"alg":"ES384","jwk":{{"x":[{}]}}}}"#,
        nested_arrays(room - 64)
    );
    check("a nested header", &auth, &client.jwt(&header, "{}"), false);

    // Strings: in the place of a number, and with escapes to the last byte.
    let invisible = "\u{200b}".repeat((room - 1024) / 3);
    let wrong_type = client_data(json!({ "DeviceOS": invisible }));
    check(
        "text for a number",
        &auth,
        &client.jwt(ES384, &wrong_type),
        false,
    );
    // As an array, a struct has no names: the third place of an animation is a number.
    // DEL grows most, and text before it decides when the error's buffer doubles.
    for plain in [0, room / 8, room / 4] {
        let text = "a".repeat(plain) + &"\x7f".repeat(room - 1024 - plain);
        for (name, list) in [
            (
                "an animation as an array",
                format!(r#"[[1,"Image","{text}"]]"#),
            ),
            (
                "a text for an animation",
                format!(r#"[{{"x":{{"Image":1}}}},"{text}"]"#),
            ),
        ] {
            let data = client_data(json!({}));
            let data = format!(r#"{{"AnimatedImageData":{list},{}"#, &data[1..]);
            check(name, &auth, &client.jwt(ES384, &data), false);
        }
    }
    let escaped = format!(
        r#"{{"SkinData":"{}{}"}}"#,
        "a".repeat(room * 3 / 4),
        r"\/".repeat(room / 8 - 64)
    );
    check("escaped text", &auth, &client.jwt(ES384, &escaped), false);

    // The JSON inside the skin.
    let levels = room / 8 * 3 - 1024;
    let geometry = format!(r#"{{"a":{}{}}}"#, "[".repeat(levels), "]".repeat(levels));
    let deep = client_data(json!({ "SkinGeometryData": STANDARD.encode(&geometry[..levels]) }));
    check("a deep geometry", &auth, &client.jwt(ES384, &deep), false);

    // The auth JSON: free-form fields, the offline token's claims, the legacy chain.
    let small = client.jwt(ES384, &client_data(json!({})));
    let arrays = nested_arrays(24 * 1024);
    check(
        "nested token claims",
        &client.auth(&format!(r#","aud":[{arrays}]"#)),
        &small,
        true,
    );
    let objects = vec![r#"{"":0}"#; 6 * 1024].join(",");
    for (name, certificate) in [
        ("nested arrays", format!("[{}]", nested_arrays(60 * 1024))),
        ("small objects", format!("[{objects}]")),
        ("text in text", json!(format!("[{objects}]")).to_string()),
        (
            "empty tokens",
            format!("[{}]", vec![r#""""#; 20 * 1024].join(",")),
        ),
    ] {
        let auth = format!(r#"{{"AuthenticationType":2,"Certificate":{certificate}}}"#);
        assert!(
            auth.len() <= jolyne::auth::MAX_AUTH_INFO_BYTES,
            "{name}: {}",
            auth.len()
        );
        check(name, &auth, &small, false);
    }

    // Texts in the place of a number and of an object.
    for plain in [0, 2 * 1024, 5 * 1024] {
        let text = |bytes: usize| "a".repeat(plain) + &"\x7f".repeat(bytes - plain);
        let auth = format!(r#"{{"AuthenticationType":"{}"}}"#, text(65_000));
        check("text for the type", &auth, &small, false);
        let auth = client.auth(&format!(r#","extraData":"{}""#, text(47_000)));
        check("text for extraData", &auth, &small, false);
    }

    // A provider token is not verified yet when its header is read.
    let verifier = OpenIdVerifier::from_jwks(
        "https://trusted.test/",
        &[Algorithm::RS256],
        include_str!("../src/auth/testdata/rs256-test-jwks.json"),
    )
    .unwrap();
    let header = format!(
        r#"{{"alg":"RS256","jwk":{{"x":[{}]}}}}"#,
        nested_arrays(40 * 1024)
    );
    let token = client.jwt(&header, "{}");
    let (claims, peak) = measured(|| verifier.verify_token(&token));
    assert!(claims.is_err());
    assert!(peak <= MIB, "a provider token's header took {peak} bytes");
}
