//! How the scripted player answers a `ChangeDimension`, for probes of what
//! BDS waits for and what it does with a client that never answers.
//!
//! The answer has two parts, each switched by an order:
//!
//! * `PlayerAction` `ChangeDimensionAck`, when [`Answer`] says so
//!   (`dimension-ack`);
//! * `ServerboundLoadingScreen` start and end around it, naming the packet's
//!   loading screen (`loading-screen`).
//!
//! A change without a loading screen id (a respawn after a death elsewhere) gets
//! the acknowledgement alone: BDS disconnects a player that reports a screen it
//! did not ask for.
//!
//! No vanilla client was recorded for this: the order start, ack, end is the
//! public description's, and the reason both parts can be left out or moved.

use jolyne::valentine::{
    EnumsServerboundLoadingScreenPacketType as Screen, McpePacket, ServerboundLoadingScreenPacket,
};

/// When the client says it has changed dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Answer {
    /// With the packet's arrival.
    #[default]
    Now,
    /// Once the blocks around the new position have arrived.
    Loaded,
    /// This many inputs later.
    After(u32),
    /// Only on a `dimension-done` order.
    Never,
}

impl Answer {
    /// The word after `dimension-ack`, whatever the chat text has behind it.
    pub fn parse(word: &str) -> Option<Self> {
        let end = word.find(|c: char| !c.is_ascii_alphanumeric());
        Some(match &word[..end.unwrap_or(word.len())] {
            "now" => Self::Now,
            "loaded" => Self::Loaded,
            "never" => Self::Never,
            inputs => Self::After(inputs.parse().ok()?),
        })
    }
}

/// The client's side of a dimension change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Travel {
    pub answer: Answer,
    /// Whether it reports its loading screen.
    pub screens: bool,
    /// Whether it stays where it was, whatever position the server gives.
    pub stay: bool,
    /// The change it has not answered yet: the loading screen id, and the
    /// inputs sent since.
    pending: Option<(Option<u32>, u32)>,
}

impl Default for Travel {
    fn default() -> Self {
        Self {
            answer: Answer::default(),
            screens: true,
            stay: false,
            pending: None,
        }
    }
}

impl Travel {
    /// A `ChangeDimension` arrived: what the client sends at once. `ack` is
    /// its `ChangeDimensionAck`.
    pub fn begin(&mut self, screen: Option<u32>, ack: McpePacket) -> Vec<McpePacket> {
        let mut packets = Vec::new();
        if self.screens && screen.is_some() {
            packets.push(loading_screen(Screen::Startloadingscreen, screen));
        }
        self.pending = Some((screen, 0));
        if self.answer == Answer::Now {
            packets.extend(self.finish(ack));
        }
        packets
    }

    /// One input was sent; `loaded` says whether the blocks around the
    /// player are here.
    pub fn input(&mut self, loaded: bool, ack: impl FnOnce() -> McpePacket) -> Vec<McpePacket> {
        let Some((_, inputs)) = &mut self.pending else {
            return Vec::new();
        };
        *inputs += 1;
        let due = match self.answer {
            Answer::Now => true,
            Answer::Loaded => loaded,
            Answer::After(wait) => *inputs >= wait,
            Answer::Never => false,
        };
        if due { self.finish(ack()) } else { Vec::new() }
    }

    /// The loading screen id of the change not answered yet.
    pub fn pending_screen(&self) -> Option<u32> {
        self.pending.and_then(|(screen, _)| screen)
    }

    /// Answer now (`dimension-done`), a change pending or not.
    pub fn finish(&mut self, ack: McpePacket) -> Vec<McpePacket> {
        let screen = self.pending.take().and_then(|(screen, _)| screen);
        let mut packets = vec![ack];
        if self.screens && screen.is_some() {
            packets.push(loading_screen(Screen::Endloadingscreen, screen));
        }
        packets
    }
}

/// The start or end of a loading screen on its own (`screen-start`,
/// `screen-done`): `id` is `None` for one no server packet asked for.
pub fn screen(start: bool, id: Option<u32>) -> McpePacket {
    loading_screen(
        if start {
            Screen::Startloadingscreen
        } else {
            Screen::Endloadingscreen
        },
        id,
    )
}

fn loading_screen(kind: Screen, id: Option<u32>) -> McpePacket {
    McpePacket::from(ServerboundLoadingScreenPacket {
        loading_screen_packet_type: kind,
        loading_screen_id: id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use jolyne::valentine::{McpePacketData, PlayerActionPacket};

    fn ack() -> McpePacket {
        McpePacket::from(PlayerActionPacket::default())
    }

    /// `S`tart, `A`ck and `E`nd, with the screens' ids.
    fn shape(packets: &[McpePacket]) -> String {
        packets
            .iter()
            .map(|packet| match &packet.data {
                McpePacketData::PlayerActionPacket(_) => "A".to_owned(),
                McpePacketData::ServerboundLoadingScreenPacket(screen) => format!(
                    "{}{}",
                    match screen.loading_screen_packet_type {
                        Screen::Startloadingscreen => "S",
                        _ => "E",
                    },
                    screen.loading_screen_id.map_or(-1, i64::from)
                ),
                other => panic!("{other:?}"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn the_answer_waits_as_ordered_and_names_the_screen() {
        let mut travel = Travel::default();
        assert_eq!(shape(&travel.begin(Some(7), ack())), "S7 A E7");
        assert_eq!(shape(&travel.input(true, ack)), "");

        // As the debug form of a `/tellraw` message ends.
        travel.answer = Answer::parse(r#"loaded\"}]}\n""#).unwrap();
        assert_eq!(shape(&travel.begin(Some(8), ack())), "S8");
        assert_eq!(shape(&travel.input(false, ack)), "");
        assert_eq!(shape(&travel.input(true, ack)), "A E8");

        travel.answer = Answer::parse(r#"2\"}]}\n""#).unwrap();
        travel.screens = false;
        assert_eq!(shape(&travel.begin(None, ack())), "");
        assert_eq!(shape(&travel.input(true, ack)), "");
        assert_eq!(shape(&travel.input(true, ack)), "A");

        travel.answer = Answer::parse("never").unwrap();
        travel.screens = true;
        assert_eq!(shape(&travel.begin(None, ack())), "", "no screen asked for");
        assert_eq!(shape(&travel.input(true, ack)), "");
        assert_eq!(shape(&travel.finish(ack())), "A");
        travel.begin(Some(9), ack());
        assert_eq!(shape(&[screen(false, travel.pending_screen())]), "E9");
        assert_eq!(Answer::parse("sometimes"), None);
    }
}
