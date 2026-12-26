//! LAN discovery packet codec.
//!
//! Wire layout (upstream `discovery/packet.go:Marshal/Unmarshal`):
//! `HMAC-SHA256(plain) [32] | AES-256-ECB-PKCS7(plain)` where
//! `plain = u16 LE inclusive length | u16 LE packet ID | u64 LE sender | u64 LE version | body`.
//!
//! Since 1.26.70 the version is 1 (older peers write 0 and do not look at it), and peers of
//! that version send their signals in a packet that is repeated until it is acknowledged.
//!
//! Encoding writes the plaintext once, directly into the output buffer, then
//! checksums and encrypts it in place: one exact-size allocation per packet.
//! Decoding decrypts one copy of the ciphertext in place, verifies the HMAC in
//! constant time before parsing, and reuses that buffer for message text.

use bytes::BufMut;

use super::crypto::{self, CHECKSUM_LEN};

/// Upstream `discovery/packet.go:Unmarshal` (`IDRequestPacket` through `IDAcknowledgementPacket`).
const ID_REQUEST: u16 = 0;
const ID_RESPONSE: u16 = 1;
const ID_MESSAGE: u16 = 2;
const ID_RELIABLE: u16 = 3;
const ID_ACKNOWLEDGEMENT: u16 = 4;

/// The version in the header of all that 1.26.70 sends.
const VERSION: u64 = 1;

/// The UDP payload that gets through any IPv6 network in one piece. Consoles lose a
/// discovery datagram that comes in fragments.
const MAX_DATAGRAM: usize = 1280 - 40 - 8;
/// The longest plaintext of such a datagram: whole AES blocks, one byte of them padding.
const MAX_PLAIN: usize = (MAX_DATAGRAM - CHECKSUM_LEN) / 16 * 16 - 1;
/// The longest server data whose response, in hex, is one such datagram.
pub(crate) const MAX_APPLICATION_DATA: usize = (MAX_PLAIN - BODY_OFFSET - 4) / 2;
/// The longest message whose reliable packet is one such datagram.
pub(crate) const MAX_RELIABLE_TEXT: usize =
    MAX_PLAIN - BODY_OFFSET - DELIVERY_LEN - BODY_OFFSET - MESSAGE_PREFIX_LEN;
/// The most a vanilla sender declares of a message; all of it follows.
const MAX_DECLARED_TEXT: usize = 1140;

/// Inclusive length prefix preceding the header.
const LENGTH_LEN: usize = 2;
/// u16 packet ID, u64 sender and u64 version: upstream `discovery/packet.go:Header.Write`.
const HEADER_LEN: usize = 18;
/// Plaintext offset of the packet body.
const BODY_OFFSET: usize = LENGTH_LEN + HEADER_LEN;
/// LE u64 recipient and u32 declared length preceding message text.
const MESSAGE_PREFIX_LEN: usize = 12;
/// LE u64 recipient, nonce and sequence of a [`Delivery`].
const DELIVERY_LEN: usize = 24;

/// Decoded packet types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Packet {
    Request,
    /// Decoded application data (the wire carries it hex-encoded).
    Response(Vec<u8>),
    Message(MessageData),
    /// A message that is repeated until its [`Packet::Acknowledgement`] comes.
    Reliable(ReliableData),
    Acknowledgement(Delivery),
}

/// Who sent a packet, as its header says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sender {
    pub id: u64,
    /// 0 before 1.26.70. Only a peer of another version knows [`Packet::Reliable`].
    pub version: u64,
}

/// Which reliable packet of a sender: upstream `discovery/packet_acknowledgement.go`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Delivery {
    pub recipient_id: u64,
    /// A random number the sender has for all of its packets.
    pub nonce: u64,
    /// Counts the packets of a sender from 1.
    pub sequence: u64,
}

/// Upstream `discovery/packet_reliable.go:ReliablePacket`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReliableData {
    pub delivery: Delivery,
    /// The sender in the header of the packet inside.
    pub sender_id: u64,
    pub message: MessageData,
}

/// Message packet data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageData {
    /// Network ID, not connection ID: upstream `discovery/packet_message.go:MessagePacket.Read`.
    pub recipient_id: u64,
    pub data: String,
}

/// Transport layer used for NetherNet connections.
///
/// Session-property compatibility only; upstream v7 `discovery/server_data.go:ServerData.MarshalBinary`
/// has no transport-layer field.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransportLayer {
    /// RakNet over UDP.
    RakNet = 0,
    /// NetherNet (WebRTC via LAN discovery or Xbox signaling).
    #[default]
    NetherNet = 2,
}

impl From<TransportLayer> for u8 {
    fn from(t: TransportLayer) -> u8 {
        t as u8
    }
}

impl TransportLayer {
    /// Convert from raw u8 value.
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::RakNet),
            2 => Some(Self::NetherNet),
            _ => None,
        }
    }
}

/// Server data for discovery responses.
/// Version 7 layout: upstream `discovery/server_data.go:ServerData.MarshalBinary`.
#[derive(Debug, Clone)]
pub struct ServerData {
    pub server_name: String,
    pub level_name: String,
    pub protocol: i32,
    pub version: String,
    pub game_type: i32,
    pub player_count: i32,
    pub max_player_count: i32,
    pub editor_world: bool,
    pub hardcore: bool,
    /// Retained for callers selecting transports; v7 discovery does not encode this field.
    pub transport_layer: TransportLayer,
    pub accepts_online_auth: bool,
    pub accepts_self_signed_auth: bool,
    pub nonce: String,
    /// LAN value 4: upstream `discovery/listener.go:Listener.PongData`.
    pub connection_type: i32,
}

impl Default for ServerData {
    fn default() -> Self {
        Self {
            server_name: String::new(),
            level_name: String::new(),
            protocol: 0,
            version: String::new(),
            game_type: 0,
            player_count: 1, // Must be >= 1 or world won't show
            max_player_count: 10,
            editor_world: false,
            hardcore: false,
            accepts_online_auth: true,
            accepts_self_signed_auth: true,
            nonce: String::new(),
            transport_layer: TransportLayer::NetherNet,
            connection_type: 4, // LAN signaling
        }
    }
}

impl ServerData {
    /// Create a new builder for ServerData.
    pub fn builder() -> ServerDataBuilder {
        ServerDataBuilder::default()
    }
}

/// Builder for ServerData with fluent API.
#[derive(Default)]
pub struct ServerDataBuilder {
    data: ServerData,
}

impl ServerDataBuilder {
    /// Set the server name displayed in the server list.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.data.server_name = name.into();
        self
    }

    /// Set the level/world name.
    pub fn level(mut self, level: impl Into<String>) -> Self {
        self.data.level_name = level.into();
        self
    }

    /// Set the transport layer.
    pub fn transport(mut self, transport: TransportLayer) -> Self {
        self.data.transport_layer = transport;
        self
    }

    /// Set player counts (current, max).
    pub fn players(mut self, current: i32, max: i32) -> Self {
        self.data.player_count = current;
        self.data.max_player_count = max;
        self
    }

    /// Set game type: 0 Survival, 1 Creative, 2 Adventure.
    /// Upstream `discovery/listener.go:parsePongGameType` and `discovery/server_data.go:GameTypeSurvival`.
    pub fn game_type(mut self, game_type: i32) -> Self {
        self.data.game_type = game_type;
        self
    }

    /// Build the ServerData.
    pub fn build(self) -> ServerData {
        self.data
    }
}

/// Upstream `discovery/server_data.go:ServerData.MarshalBinary` (`version`).
const SERVER_DATA_VERSION: u8 = 7;

impl ServerData {
    /// Encode the v7 layout from `discovery/server_data.go:ServerData.MarshalBinary`.
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.put_u8(SERVER_DATA_VERSION);
        write_string(&mut buf, &self.server_name);
        write_varint(&mut buf, self.protocol);
        write_string(&mut buf, &self.version);
        write_string(&mut buf, &self.level_name);
        write_varint(&mut buf, self.player_count);
        write_varint(&mut buf, self.max_player_count);
        write_varint(&mut buf, self.game_type);
        buf.extend_from_slice(&[
            self.editor_world as u8,
            self.hardcore as u8,
            self.accepts_online_auth as u8,
            self.accepts_self_signed_auth as u8,
        ]);
        write_string(&mut buf, &self.nonce);
        write_varint(&mut buf, self.connection_type);
        buf
    }

    /// Decode v7, rejecting truncated fields and trailing bytes like upstream.
    pub fn decode(mut data: &[u8]) -> Option<Self> {
        if take_byte(&mut data)? != SERVER_DATA_VERSION {
            return None;
        }
        let result = Self {
            server_name: read_string(&mut data)?,
            protocol: read_varint(&mut data)?,
            version: read_string(&mut data)?,
            level_name: read_string(&mut data)?,
            player_count: read_varint(&mut data)?,
            max_player_count: read_varint(&mut data)?,
            game_type: read_varint(&mut data)?,
            editor_world: take_byte(&mut data)? != 0,
            hardcore: take_byte(&mut data)? != 0,
            accepts_online_auth: take_byte(&mut data)? != 0,
            accepts_self_signed_auth: take_byte(&mut data)? != 0,
            nonce: read_string(&mut data)?,
            connection_type: read_varint(&mut data)?,
            transport_layer: TransportLayer::NetherNet,
        };
        data.is_empty().then_some(result)
    }

    /// Cuts the names, the longer first, until the response with this is one datagram. What
    /// else is in it a client compares or sends back, so it stays.
    pub(crate) fn fit(&mut self) {
        let len = self.encode().len();
        let (level, server) = (self.level_name.len(), self.server_name.len());
        let Some(room) = (level + server + MAX_APPLICATION_DATA).checked_sub(len) else {
            return;
        };
        if len > MAX_APPLICATION_DATA {
            let longest = (room / 2).max(room.saturating_sub(level.min(server)));
            cut(&mut self.level_name, longest);
            cut(&mut self.server_name, longest);
        }
    }
}

/// Cuts `name` to at most `len` bytes, not inside a character or a formatting code.
fn cut(name: &mut String, len: usize) {
    if name.len() > len {
        name.truncate(name.floor_char_boundary(len));
        if name.ends_with('§') {
            name.pop();
        }
    }
}

/// Upstream `discovery/binary.go:writeVaruint32` uses 7-bit groups and continuation bit 0x80.
fn write_varuint(buf: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        buf.push(value as u8 | 0x80);
        value >>= 7;
    }
    buf.push(value as u8);
}

fn take_byte(data: &mut &[u8]) -> Option<u8> {
    let (&byte, rest) = data.split_first()?;
    *data = rest;
    Some(byte)
}

/// Upstream `discovery/binary.go:readVaruint32` allows at most five bytes.
fn read_varuint(data: &mut &[u8]) -> Option<u32> {
    let mut value = 0;
    for shift in (0..35).step_by(7) {
        let byte = take_byte(data)?;
        value |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Zigzag encoding: upstream `discovery/binary.go:writeVarint32`.
fn write_varint(buf: &mut Vec<u8>, value: i32) {
    write_varuint(buf, ((value as u32) << 1) ^ ((value >> 31) as u32));
}

fn read_varint(data: &mut &[u8]) -> Option<i32> {
    let value = read_varuint(data)?;
    Some((value >> 1) as i32 ^ -((value & 1) as i32))
}

fn write_string(buf: &mut Vec<u8>, value: &str) {
    write_varuint(buf, value.len() as u32);
    buf.extend_from_slice(value.as_bytes());
}

fn read_string(data: &mut &[u8]) -> Option<String> {
    let len = read_varuint(data)? as usize;
    let bytes = data.get(..len)?;
    let value = String::from_utf8(bytes.to_vec()).ok()?;
    *data = &data[len..];
    Some(value)
}

/// The length a vanilla sender declares for a message.
fn declared(text: &str) -> usize {
    text.len().min(MAX_DECLARED_TEXT)
}

/// Upstream `discovery/packet_message.go:MessagePacket.Write`.
fn put_message(out: &mut Vec<u8>, recipient_id: u64, data: &str) {
    out.put_u64_le(recipient_id);
    out.put_u32_le(declared(data) as u32);
    out.extend_from_slice(data.as_bytes());
}

fn put_delivery(out: &mut Vec<u8>, delivery: &Delivery) {
    out.put_u64_le(delivery.recipient_id);
    out.put_u64_le(delivery.nonce);
    out.put_u64_le(delivery.sequence);
}

/// Upstream `discovery/packet.go:Header.Write`.
fn put_header(out: &mut Vec<u8>, packet_id: u16, sender_id: u64) {
    out.put_u16_le(packet_id);
    out.put_u64_le(sender_id);
    out.put_u64_le(VERSION);
}

/// Starts a packet buffer with capacity for the whole sealed packet: a zeroed
/// checksum slot, the length prefix slot and the header
/// (upstream `discovery/packet.go:Header.Write`).
fn begin(packet_id: u16, sender_id: u64, body_len: usize) -> Vec<u8> {
    let plain_len = BODY_OFFSET + body_len;
    let mut out = Vec::with_capacity(CHECKSUM_LEN + crypto::padded_len(plain_len));
    out.extend_from_slice(&[0; CHECKSUM_LEN + LENGTH_LEN]);
    put_header(&mut out, packet_id, sender_id);
    out
}

/// Writes the inclusive length prefix, then checksums and encrypts the
/// plaintext after the checksum slot in place: upstream `discovery/packet.go:Marshal`.
fn seal(out: Vec<u8>) -> Vec<u8> {
    let inclusive_len = out.len() - CHECKSUM_LEN;
    seal_declaring(out, inclusive_len)
}

/// [`seal`] with a length that need not be all there is.
fn seal_declaring(mut out: Vec<u8>, inclusive_len: usize) -> Vec<u8> {
    let plain = CHECKSUM_LEN..out.len();
    // A length of more than 16 bits wraps, as upstream's does.
    let inclusive_len = inclusive_len as u16;
    out[CHECKSUM_LEN..CHECKSUM_LEN + LENGTH_LEN].copy_from_slice(&inclusive_len.to_le_bytes());
    let checksum = crypto::hmac_checksum(&out[plain]);
    crypto::encrypt_in_place(&mut out, CHECKSUM_LEN);
    out[..CHECKSUM_LEN].copy_from_slice(&checksum);
    out
}

/// Encode a request packet.
pub fn encode_request(sender_id: u64) -> Vec<u8> {
    seal(begin(ID_REQUEST, sender_id, 0))
}

/// Encode a response packet.
/// ApplicationData is written hex-encoded with a u32 LE length, per go-nethernet
/// `discovery/packet_response.go:ResponsePacket.Write`.
pub fn encode_response(sender_id: u64, application_data: &[u8]) -> Vec<u8> {
    let hex_len = application_data.len() * 2;
    let mut out = begin(ID_RESPONSE, sender_id, 4 + hex_len);
    out.put_u32_le(hex_len as u32);
    let start = out.len();
    out.resize(start + hex_len, 0);
    hex::encode_to_slice(application_data, &mut out[start..])
        .expect("hex output sized to twice the input");
    seal(out)
}

/// A signal for a peer of before 1.26.70, sent once.
pub fn encode_message(sender_id: u64, recipient_id: u64, data: &str) -> Vec<u8> {
    let mut out = begin(ID_MESSAGE, sender_id, MESSAGE_PREFIX_LEN + data.len());
    put_message(&mut out, recipient_id, data);
    seal_declaring(out, BODY_OFFSET + MESSAGE_PREFIX_LEN + declared(data))
}

/// A signal that is sent again until it is acknowledged. The message packet inside has its
/// own length and header, and is not sealed: upstream `discovery/packet_reliable.go`.
pub fn encode_reliable(sender_id: u64, delivery: &Delivery, data: &str) -> Vec<u8> {
    let inside = BODY_OFFSET + MESSAGE_PREFIX_LEN;
    let mut out = begin(ID_RELIABLE, sender_id, DELIVERY_LEN + inside + data.len());
    put_delivery(&mut out, delivery);
    out.put_u16_le((inside + declared(data)) as u16);
    put_header(&mut out, ID_MESSAGE, sender_id);
    put_message(&mut out, delivery.recipient_id, data);
    seal(out)
}

/// The answer to every copy of a reliable packet; `delivery` names the one who sent it.
pub fn encode_acknowledgement(sender_id: u64, delivery: &Delivery) -> Vec<u8> {
    let mut out = begin(ID_ACKNOWLEDGEMENT, sender_id, DELIVERY_LEN);
    put_delivery(&mut out, delivery);
    seal(out)
}

#[inline]
fn u16_le(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

#[inline]
fn u32_le(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4-byte slice"))
}

#[inline]
fn u64_le(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8-byte slice"))
}

/// Decode upstream `discovery/packet.go:Unmarshal`, including the u16::MAX
/// nested-byte limit from `discovery/packet.go:readBytes`.
///
/// The checksum is verified (constant time) before any field is parsed.
/// Returns the packet and the sender's network ID.
pub fn decode(data: &[u8]) -> Result<(Packet, u64), &'static str> {
    decode_from(data).map(|(packet, sender)| (packet, sender.id))
}

/// [`decode`], with all that the header says of the sender.
pub fn decode_from(data: &[u8]) -> Result<(Packet, Sender), &'static str> {
    let Some((checksum, encrypted)) = data.split_first_chunk::<CHECKSUM_LEN>() else {
        return Err("packet too short for HMAC");
    };

    let mut plain = encrypted.to_vec();
    let plain_len = crypto::decrypt_in_place(&mut plain)?;
    plain.truncate(plain_len);

    if !crypto::verify_hmac(&plain, checksum) {
        return Err("HMAC verification failed");
    }

    let (packet_id, sender) = read_header(&plain)?;
    let body = &plain[BODY_OFFSET..];

    let packet = match packet_id {
        ID_REQUEST if body.is_empty() => Packet::Request,
        ID_RESPONSE => {
            if body.len() < 4 {
                return Err("response too short");
            }
            let app_len = u32_le(body, 0) as usize;
            let app_data = &body[4..];
            if app_len > u16::MAX as usize || app_data.len() < app_len {
                return Err("response application data truncated");
            }
            // The client caps the declared hex length at 0x47c but writes the
            // whole string, and its reader takes every byte to the end of the
            // datagram (PARITY.md L5).
            Packet::Response(hex::decode(app_data).map_err(|_| "invalid response hex")?)
        }
        ID_MESSAGE => Packet::Message(read_message(plain, BODY_OFFSET)?),
        ID_RELIABLE => {
            let delivery = read_delivery(body)?;
            let inside = BODY_OFFSET + DELIVERY_LEN;
            let (packet_id, inner) = read_header(&plain[inside..])?;
            if packet_id != ID_MESSAGE {
                return Err("reliable packet without a message");
            }
            Packet::Reliable(ReliableData {
                delivery,
                sender_id: inner.id,
                message: read_message(plain, inside + BODY_OFFSET)?,
            })
        }
        ID_ACKNOWLEDGEMENT if body.len() == DELIVERY_LEN => {
            Packet::Acknowledgement(read_delivery(body)?)
        }
        _ => return Err("unknown packet ID"),
    };

    Ok((packet, sender))
}

/// The length and the header `payload` begins with. A payload may be longer than it
/// declares, not shorter.
fn read_header(payload: &[u8]) -> Result<(u16, Sender), &'static str> {
    if payload.len() < BODY_OFFSET {
        return Err("invalid header");
    }
    if payload.len() < usize::from(u16_le(payload, 0)) {
        return Err("payload shorter than declared");
    }
    let sender = Sender {
        id: u64_le(payload, LENGTH_LEN + 2),
        version: u64_le(payload, LENGTH_LEN + 10),
    };
    Ok((u16_le(payload, LENGTH_LEN), sender))
}

fn read_delivery(body: &[u8]) -> Result<Delivery, &'static str> {
    if body.len() < DELIVERY_LEN {
        return Err("delivery too short");
    }
    Ok(Delivery {
        recipient_id: u64_le(body, 0),
        nonce: u64_le(body, 8),
        sequence: u64_le(body, 16),
    })
}

/// The message whose body begins at `at` in the decrypted `plain`.
fn read_message(mut plain: Vec<u8>, at: usize) -> Result<MessageData, &'static str> {
    let body = &plain[at..];
    if body.len() < MESSAGE_PREFIX_LEN {
        return Err("message too short");
    }
    let recipient_id = u64_le(body, 0);
    let declared_len = u32_le(body, 8) as usize;
    if declared_len > u16::MAX as usize || body.len() - MESSAGE_PREFIX_LEN < declared_len {
        return Err("message data truncated");
    }
    // Vanilla appends signal bytes past its declared range.
    // Upstream `discovery/packet_message.go:MessagePacket.Read`.
    // The text is moved to the front of the decrypted buffer, which then
    // becomes the String without another allocation.
    plain.drain(..at + MESSAGE_PREFIX_LEN);
    let data = String::from_utf8(plain).map_err(|_| "invalid message data")?;
    Ok(MessageData { recipient_id, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Raw header writer for hand-built (including malformed) payloads.
    struct Header {
        packet_id: u16,
        sender_id: u64,
    }

    impl Header {
        fn encode(&self) -> Vec<u8> {
            let mut buf = Vec::with_capacity(HEADER_LEN);
            buf.put_u16_le(self.packet_id);
            buf.put_u64_le(self.sender_id);
            buf.put_u64_le(0);
            buf
        }
    }

    /// Seals an arbitrary header+body payload exactly as the encoders do.
    fn wrap_packet(payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0; CHECKSUM_LEN + LENGTH_LEN];
        out.extend_from_slice(payload);
        seal(out)
    }

    /// Byte-exact vectors of go-nethernet's `discovery.Marshal` for 1.26.70 (AES-ECB and
    /// HMAC are deterministic): encoders must reproduce them and the decoder must accept
    /// them, pinning both to the reference wire format.
    #[test]
    fn codec_matches_go_nethernet_marshal() {
        let message = MessageData {
            recipient_id: 2,
            data: "CONNECTERROR 42 2".into(),
        };
        let to = |recipient_id| Delivery {
            recipient_id,
            nonce: 0x1122334455667788,
            sequence: 5,
        };
        let cases = [
            (
                encode_message(1, 2, &message.data),
                "447a3ebb022cbe081b790ea32059fcbe5a0b8c0fb1c5bc3394f587e6a48f3b69307e2920fd065ccec54ea7e66f0f0a14e9441a820351e758c460a8b32124131d26fc5afa9db75f169bed1c7d1635e4ae1aed5fee47207c062512004edb5d55c8",
                Packet::Message(message.clone()),
                1,
            ),
            (
                encode_request(0x0102030405060708),
                "9566e9e4bd763b13a86d37ec063e3ccbfb7b656de06215a8397f51921843d36ea25174d03a7bedeff16acbc2bfdf50feff0f8709e13bf6858e2051c321db615e",
                Packet::Request,
                0x0102030405060708,
            ),
            (
                encode_response(7, b"raw"),
                "513a08def730e6a1e5498e664d2b83011e5af5456def0c6cbb2caf47995cea86e466a8482499f3f316b8f5414e28022968eaaa22ee025aae072489262d6e3c2c",
                Packet::Response(b"raw".to_vec()),
                7,
            ),
            (
                encode_reliable(1, &to(2), &message.data),
                "76cff9fc1f724aa4bf4f371aece0912af9157029adeee7343ef2a01409feb6f6d1834aae080e66303336fc73b547c3054b4c9c1676fc33d49f4953a171f3db98f38bf8077443cc4a056047338197b7a14d9acf90c57648e7dea6b8fe5ddef2d16e48422262057b6d3e2f7e15e54b8758b3b7a73765b4b0bc51cc540cd6ed9da7",
                Packet::Reliable(ReliableData {
                    delivery: to(2),
                    sender_id: 1,
                    message,
                }),
                1,
            ),
            (
                encode_acknowledgement(2, &to(1)),
                "7ec39301b371b3cfba522d378c40205f0f69f634d99c8506ac19411b3c0cc4850f7674262550e2a34d2fc3f0d45fb762c210344774fcf614ce91f8542a33d454dc446ae96fa587d034c2ccce1e30cb65",
                Packet::Acknowledgement(to(1)),
                2,
            ),
        ];
        for (encoded, go, packet, id) in cases {
            assert_eq!(hex::encode(&encoded), go);
            let sender = Sender { id, version: 1 };
            let decoded = decode_from(&hex::decode(go).unwrap()).unwrap();
            assert_eq!(decoded, (packet, sender));
        }
        // What a peer of before 1.26.70 sends.
        let old = "a87c6e38b3ff0ef3514ada5d0d433d56709091080306399a2bd75d4c1fbd06562546e9f4ff4485881fd5cb97a655a701ff0f8709e13bf6858e2051c321db615e";
        let sender = Sender {
            id: 0x0102030405060708,
            version: 0,
        };
        assert_eq!(
            decode_from(&hex::decode(old).unwrap()).unwrap(),
            (Packet::Request, sender)
        );
    }

    /// What is inside a reliable packet is a whole message and nothing else, and a payload
    /// is not shorter than it says.
    #[test]
    fn a_reliable_packet_carries_a_whole_message() {
        let outer = |inside: &[u8]| {
            let mut payload = Header {
                packet_id: ID_RELIABLE,
                sender_id: 1,
            }
            .encode();
            payload.extend_from_slice(&[0; DELIVERY_LEN]);
            payload.extend_from_slice(inside);
            decode(&wrap_packet(&payload))
        };
        let inside = |packet_id, declared: u16| {
            let mut inside = declared.to_le_bytes().to_vec();
            put_header(&mut inside, packet_id, 1);
            put_message(&mut inside, 2, "Ping");
            inside
        };
        let len = (BODY_OFFSET + MESSAGE_PREFIX_LEN + 4) as u16;
        assert!(outer(&inside(ID_MESSAGE, len)).is_ok());
        assert!(outer(&inside(ID_MESSAGE, len + 1)).is_err());
        assert!(outer(&inside(ID_RELIABLE, len)).is_err());
        assert!(outer(&inside(ID_REQUEST, len)).is_err());
        let whole = inside(ID_MESSAGE, 0);
        for cut in 0..whole.len() - 4 {
            assert!(outer(&whole[..cut]).is_err(), "{cut}");
        }
        let mut short = vec![0; CHECKSUM_LEN];
        short.put_u16_le(BODY_OFFSET as u16);
        put_header(&mut short, ID_REQUEST, 1);
        assert!(decode(&seal_declaring(short.clone(), BODY_OFFSET)).is_ok());
        assert!(decode(&seal_declaring(short, BODY_OFFSET + 1)).is_err());
    }

    /// The limits are those of one datagram, and not a byte less.
    #[test]
    fn what_fits_is_one_datagram() {
        let delivery = Delivery {
            recipient_id: 1,
            nonce: 1,
            sequence: 1,
        };
        let response = |len: usize| encode_response(1, &vec![0; len]).len();
        let reliable = |len: usize| encode_reliable(1, &delivery, &"x".repeat(len)).len();
        assert_eq!((MAX_APPLICATION_DATA, MAX_RELIABLE_TEXT), (587, 1123));
        assert!(response(MAX_APPLICATION_DATA) <= MAX_DATAGRAM);
        assert!(response(MAX_APPLICATION_DATA + 1) > MAX_DATAGRAM);
        assert!(reliable(MAX_RELIABLE_TEXT) <= MAX_DATAGRAM);
        assert!(reliable(MAX_RELIABLE_TEXT + 1) > MAX_DATAGRAM);
    }

    #[test]
    fn names_are_cut_the_longer_first() {
        let names = |server: &str, level: &str| {
            let mut data = ServerData::builder().name(server).level(level).build();
            data.version = "1.26.71".into();
            data.fit();
            assert!(data.encode().len() <= MAX_APPLICATION_DATA);
            (data.server_name, data.level_name)
        };
        assert_eq!(names("a", "b"), ("a".into(), "b".into()));
        let (server, level) = names("short", &"l".repeat(5000));
        assert_eq!(server, "short");
        assert!(level.len() > 540, "{}", level.len());
        let (server, level) = names(&"s".repeat(400), &"l".repeat(5000));
        assert!(server.len() == level.len() && level.len() > 270);
        // Neither a character nor the code of a colour is cut in two.
        for before in 0..4 {
            let (_, level) = names("s", &format!("{}{}", "x".repeat(before), "§a".repeat(900)));
            assert!(level.ends_with('a') || level.ends_with('x'), "{level}");
        }
    }

    fn write_string_u32(buf: &mut Vec<u8>, s: &str) {
        buf.put_u32_le(s.len() as u32);
        buf.extend_from_slice(s.as_bytes());
    }

    #[test]
    fn upstream_wire_regressions() {
        let request = encode_request(u64::MAX);
        let mut plain = request[32..].to_vec();
        let plain_len = crypto::decrypt_in_place(&mut plain).unwrap();
        plain.truncate(plain_len);
        assert_eq!(
            u16::from_le_bytes([plain[0], plain[1]]) as usize,
            plain.len()
        );
        let mut payload = Header {
            packet_id: ID_MESSAGE,
            sender_id: u64::MAX,
        }
        .encode();
        payload.put_u64_le(42);
        write_string_u32(&mut payload, "CONNECTREQUEST 18446744073709551615 ");
        payload.extend_from_slice(b"v=0\r\n");
        let (Packet::Message(message), sender) = decode(&wrap_packet(&payload)).unwrap() else {
            panic!("expected message");
        };
        assert_eq!(sender, u64::MAX);
        assert_eq!(message.recipient_id, 42);
        assert!(message.data.ends_with("v=0\r\n"));
        let (Packet::Response(data), _) = decode(&encode_response(1, b"raw")).unwrap() else {
            panic!("expected response");
        };
        assert_eq!(data, b"raw");
    }

    /// A vanilla sender declares at most 0x47c hex characters yet appends the
    /// whole ServerData; the vanilla reader keeps every byte after the length.
    #[test]
    fn response_data_beyond_declared_length_is_kept() {
        let server_data = vec![0xab; 600];
        let hex = hex::encode(&server_data);
        let mut payload = Header {
            packet_id: ID_RESPONSE,
            sender_id: 9,
        }
        .encode();
        payload.put_u32_le(0x47c);
        payload.extend_from_slice(hex.as_bytes());
        assert_eq!(
            decode(&wrap_packet(&payload)).unwrap(),
            (Packet::Response(server_data), 9)
        );
        // Fewer bytes than declared is still a truncation.
        let mut short = Header {
            packet_id: ID_RESPONSE,
            sender_id: 9,
        }
        .encode();
        short.put_u32_le(4);
        short.extend_from_slice(b"ab");
        assert!(decode(&wrap_packet(&short)).is_err());
    }

    #[test]
    fn malformed_packets_are_rejected_without_panics() {
        let valid = encode_message(1, 2, &"x".repeat(4096));
        for len in 0..valid.len() {
            assert!(
                decode(&valid[..len]).is_err(),
                "accepted truncated length {len}"
            );
        }
        let mut corrupted = valid;
        corrupted[0] ^= 1;
        assert!(decode(&corrupted).is_err());
        let mut payload = Header {
            packet_id: ID_REQUEST,
            sender_id: 1,
        }
        .encode();
        payload.push(1);
        assert!(decode(&wrap_packet(&payload)).is_err());
        let mut payload = Header {
            packet_id: ID_RESPONSE,
            sender_id: 1,
        }
        .encode();
        write_string_u32(&mut payload, "zz");
        assert!(decode(&wrap_packet(&payload)).is_err());
        for id in [ID_RESPONSE, ID_MESSAGE] {
            let mut payload = Header {
                packet_id: id,
                sender_id: 1,
            }
            .encode();
            if id == ID_MESSAGE {
                payload.put_u64_le(2);
            }
            payload.put_u32_le(u32::MAX);
            assert!(decode(&wrap_packet(&payload)).is_err());
        }
    }

    #[test]
    fn server_data_v7_fixture_and_all_truncations() {
        // discovery/server_data.go:ServerData.MarshalBinary; binary.go:writeVarint32.
        let data = ServerData::builder()
            .name("s")
            .level("l")
            .players(1, 10)
            .build();
        let expected = [7, 1, b's', 0, 0, 1, b'l', 2, 20, 0, 0, 0, 1, 1, 0, 8];
        assert_eq!(data.encode(), expected);
        for len in 0..expected.len() {
            assert!(ServerData::decode(&expected[..len]).is_none());
        }
        let mut trailing = expected.to_vec();
        trailing.push(0);
        assert!(ServerData::decode(&trailing).is_none());
    }

    #[test]
    fn test_request_roundtrip() {
        let sender_id = 12345u64;
        let encoded = encode_request(sender_id);
        let (packet, decoded_sender) = decode(&encoded).unwrap();
        assert!(matches!(packet, Packet::Request));
        assert_eq!(decoded_sender, sender_id);
    }

    #[test]
    fn test_response_roundtrip() {
        let sender_id = 67890u64;
        let app_data = b"test server data";
        let encoded = encode_response(sender_id, app_data);
        let (packet, decoded_sender) = decode(&encoded).unwrap();
        assert_eq!(decoded_sender, sender_id);
        if let Packet::Response(data) = packet {
            assert_eq!(data, app_data);
        } else {
            panic!("expected Response packet");
        }
    }

    #[test]
    fn test_message_roundtrip() {
        let sender_id = 111u64;
        let recipient_id = 222u64;
        let data = "CONNECTREQUEST 123 sdp-data-here";
        let encoded = encode_message(sender_id, recipient_id, data);
        let (packet, decoded_sender) = decode(&encoded).unwrap();
        assert_eq!(decoded_sender, sender_id);
        if let Packet::Message(msg) = packet {
            assert_eq!(msg.recipient_id, recipient_id);
            assert_eq!(msg.data, data);
        } else {
            panic!("expected Message packet");
        }
    }

    #[test]
    fn test_server_data_roundtrip() {
        let data = ServerData {
            server_name: "Test Server".into(),
            level_name: "Test World".into(),
            game_type: 1,
            player_count: 5,
            max_player_count: 20,
            editor_world: false,
            hardcore: true,
            transport_layer: TransportLayer::NetherNet,
            connection_type: 4,
            ..Default::default()
        };
        let encoded = data.encode();
        let decoded = ServerData::decode(&encoded).unwrap();
        assert_eq!(decoded.server_name, data.server_name);
        assert_eq!(decoded.level_name, data.level_name);
        assert_eq!(decoded.player_count, data.player_count);
        assert_eq!(decoded.transport_layer, TransportLayer::NetherNet);
    }
}
