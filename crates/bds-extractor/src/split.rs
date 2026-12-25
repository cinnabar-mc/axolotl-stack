//! Split screen: more players on the capturing client's own connection.
//!
//! A sub-client logs in with a `SubClientLogin` that carries an identity of its own. Its
//! number is in the header of every packet: in bits 12 and 13 (`to_subclient`) of what it
//! sends, in bits 10 and 11 (`from_subclient`) of what it is sent. BDS 1.26.51 ignored a login
//! with the number in the other two, and all that followed (the first run of
//! `protocol_probe.py split-screen`). Here each answers its own join as jolyne's client does,
//! and stands still with an input stream.

use anyhow::{Context, Result, bail, ensure};
use jolyne::ClientHandshakeConfig;
use jolyne::auth::client::{
    default_client_data, encode_login_request, generate_self_signed_chain, sign_client_data,
};
use jolyne::proto::raw::RawPacket;
use jolyne::valentine::types::{
    ActorRuntimeId, EnumsServerboundLoadingScreenPacketType as Screen,
    ResourcePackClientResponseDownloadingFinishedjson,
    ResourcePackClientResponsePacketResponse as PackAnswer,
    ResourcePackClientResponseResourcePackStackFinishedjson,
};
use jolyne::valentine::{
    ClientCacheStatusPacket, McpePacket, McpePacketData, McpePacketName, PlayStatusPacketStatus,
    RequestChunkRadiusPacket, ResourcePackClientResponsePacket, ServerboundLoadingScreenPacket,
    SetLocalPlayerAsInitializedPacket, SubClientLoginPacket,
};
use std::net::SocketAddr;
use tokio::time::Instant;

use crate::actions::Actors;
use crate::input::InputStream;

/// The greatest number two bits hold.
pub const LAST: u8 = 3;
/// What it asks for, in chunks.
const RADIUS: u8 = 4;

/// Whose account a sub-client logs in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Account {
    New,
    /// The first player's.
    First,
    /// That of the player `NAME`: of another connection, or another sub-client.
    Of(String),
}

/// `!split N NAME [self | of:NAME] [forged]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub id: u8,
    pub name: String,
    pub account: Account,
    /// Its client data are signed with a key that is not the identity's.
    pub forged: bool,
}

/// A sub-client's number, as a script gives it.
pub fn parse_id(word: &str) -> Result<u8> {
    let id = word
        .parse()
        .with_context(|| format!("sub-client `{word}`"))?;
    ensure!(id <= LAST, "a sub-client is 0 to {LAST}, not {id}");
    Ok(id)
}

impl Login {
    pub fn parse(arguments: &str) -> Result<Self> {
        let mut words = arguments.split_whitespace();
        let mut login = Self {
            id: parse_id(words.next().context("a sub-client's number")?)?,
            name: words.next().context("a name")?.to_owned(),
            account: Account::New,
            forged: false,
        };
        for word in words {
            match word.strip_prefix("of:") {
                Some(name) => login.account = Account::Of(name.to_owned()),
                None if word == "self" => login.account = Account::First,
                None if word == "forged" => login.forged = true,
                None => bail!("`{word}` in a split login"),
            }
        }
        Ok(login)
    }

    /// The login packet, with a key of its own.
    pub fn packet(&self, uuid: uuid::Uuid, server: SocketAddr) -> Result<McpePacket> {
        let key = || ClientHandshakeConfig::random(server, &self.name).identity_key;
        let identity = key();
        let (chain, mut token) = generate_self_signed_chain(&identity, &self.name, uuid)?;
        if self.forged {
            token = sign_client_data(&key(), &default_client_data(&self.name, uuid))?;
        }
        let request = encode_login_request(&chain, &token)?;
        Ok(from(
            self.id,
            McpePacket::from(SubClientLoginPacket {
                sub_client_connection_request: request.into(),
            }),
        ))
    }
}

/// `packet`, sent by sub-client `id`.
pub fn from(id: u8, mut packet: McpePacket) -> McpePacket {
    packet.header.to_subclient = u32::from(id);
    packet
}

/// Whom a packet of the server is for.
pub fn target(packet: &RawPacket) -> u8 {
    packet.header().from_subclient
}

/// A player beside the first one.
pub struct SubClient {
    pub id: u8,
    pub uuid: uuid::Uuid,
    pub actors: Actors,
    /// Runs from its spawn until it is disconnected.
    pub input: Option<InputStream>,
    spawn: Option<InputStream>,
}

impl SubClient {
    pub fn new(login: &Login, uuid: uuid::Uuid) -> Self {
        Self {
            id: login.id,
            uuid,
            actors: Actors {
                name: login.name.clone(),
                ..Actors::default()
            },
            input: None,
            spawn: None,
        }
    }

    /// What it sends when it gets `packet`.
    pub fn answer(&mut self, packet: &RawPacket) -> Result<Vec<McpePacket>> {
        use McpePacketName as N;
        let read = [
            N::PlayStatusPacket,
            N::ResourcePacksInfoPacket,
            N::ResourcePackStackPacket,
            N::StartGamePacket,
            N::NetworkStackLatencyPacket,
            N::DisconnectPacket,
            N::MovePlayerPacket,
            N::CorrectPlayerMovePredictionPacket,
            N::InventoryContentPacket,
            N::InventorySlotPacket,
        ];
        if !packet.name().is_some_and(|name| read.contains(&name)) {
            return Ok(Vec::new());
        }
        let data = packet.clone().decode()?.data;
        self.actors.follow(&data);
        for input in [&mut self.input, &mut self.spawn].into_iter().flatten() {
            input.follow(&data);
        }
        let packs = |response| McpePacket::from(ResourcePackClientResponsePacket { response });
        let screen = |loading_screen_packet_type| {
            McpePacket::from(ServerboundLoadingScreenPacket {
                loading_screen_packet_type,
                loading_screen_id: None,
            })
        };
        let answers: Vec<McpePacket> = match data {
            McpePacketData::PlayStatusPacket(status) => match status.status {
                PlayStatusPacketStatus::Loginsuccess => vec![
                    ClientCacheStatusPacket {
                        iscachesupported: false,
                    }
                    .into(),
                ],
                PlayStatusPacketStatus::Playerspawn => {
                    self.input = self.spawn.take();
                    vec![
                        screen(Screen::Endloadingscreen),
                        SetLocalPlayerAsInitializedPacket {
                            player_id: ActorRuntimeId {
                                actor_runtime_id: self.actors.me.0,
                            },
                        }
                        .into(),
                    ]
                }
                _ => Vec::new(),
            },
            McpePacketData::ResourcePacksInfoPacket(_) => {
                vec![packs(PackAnswer::DownloadingFinished(
                    ResourcePackClientResponseDownloadingFinishedjson {
                        response_type: "DownloadingFinished".into(),
                    },
                ))]
            }
            McpePacketData::ResourcePackStackPacket(_) => {
                vec![packs(PackAnswer::ResourcePackStackFinished(
                    ResourcePackClientResponseResourcePackStackFinishedjson {
                        response_type: "ResourcePackStackFinished".into(),
                    },
                ))]
            }
            McpePacketData::StartGamePacket(start) => {
                let runtime_id = start.runtime_id.actor_runtime_id;
                self.actors.me = (runtime_id, start.entity_id.actor_unique_id);
                self.actors.position = start.position.clone();
                self.spawn = Some(InputStream::new(
                    runtime_id,
                    start.position,
                    start.rotation,
                    Instant::now(),
                ));
                vec![
                    screen(Screen::Startloadingscreen),
                    RequestChunkRadiusPacket {
                        chunk_radius: i32::from(RADIUS),
                        max_chunk_radius: RADIUS,
                    }
                    .into(),
                ]
            }
            McpePacketData::NetworkStackLatencyPacket(mut latency) if latency.is_from_server => {
                latency.is_from_server = false;
                vec![latency.into()]
            }
            McpePacketData::DisconnectPacket(_) => {
                (self.input, self.spawn) = (None, None);
                Vec::new()
            }
            _ => Vec::new(),
        };
        let own = |packet| from(self.id, packet);
        Ok(answers.into_iter().map(own).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jolyne::valentine::{PlayStatusPacket, StartGamePacket};

    #[test]
    fn logins_are_read_as_written() {
        let login = Login::parse("2 Second of:Watcher forged").unwrap();
        let watcher = Account::Of("Watcher".into());
        assert_eq!((login.id, login.account, login.forged), (2, watcher, true));
        let login = Login::parse("0 BDSExtractor self").unwrap();
        assert_eq!((login.id, login.account), (0, Account::First));
        for bad in ["", "1", "4 Fifth", "x Second", "1 Second who"] {
            assert!(Login::parse(bad).is_err(), "{bad}");
        }
        let server = "127.0.0.1:1".parse().unwrap();
        let login = Login::parse("3 Fourth").unwrap();
        let packet = login.packet(uuid::Uuid::nil(), server).unwrap();
        let header = packet.header;
        assert_eq!((header.from_subclient, header.to_subclient), (0, 3));
    }

    /// It answers its join under its own number and moves from its spawn to its end.
    #[test]
    fn a_sub_client_joins_by_itself() {
        let mut second = SubClient::new(&Login::parse("1 Second").unwrap(), uuid::Uuid::nil());
        let mut answers = |packet: McpePacket| {
            let answers = second
                .answer(&RawPacket::from_packet(&packet).unwrap())
                .unwrap();
            assert!(answers.iter().all(|sent| sent.header.to_subclient == 1));
            (answers.len(), second.input.is_some())
        };
        let status = |status| McpePacket::from(PlayStatusPacket { status });
        assert_eq!(
            answers(status(PlayStatusPacketStatus::Loginsuccess)),
            (1, false)
        );
        assert_eq!(answers(StartGamePacket::default().into()), (2, false));
        assert_eq!(
            answers(status(PlayStatusPacketStatus::Playerspawn)),
            (2, true)
        );
        let end = jolyne::valentine::DisconnectPacket::default();
        assert_eq!(answers(end.into()), (0, false));
    }
}
