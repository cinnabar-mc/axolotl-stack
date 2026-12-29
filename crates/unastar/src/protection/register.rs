//! The register: every glitch and every anticheat check, one entry each.
//!
//! To add one, write an entry below and run
//! `cargo test -p unastar --lib write_the_protection_page -- --ignored`, which
//! writes `docs/guides/protection.md`. An entry the code does not ask yet is
//! [`State::NotBuilt`]; `protection/tests.rs` compares that with the sources.
//!
//! A glitch gets an entry when somebody asks whether BDS has it, and code when BDS
//! was seen doing it (`docs/decisions/0111-switch-exploits-off-by-default-never-allow-force-op.md`).
//! A duplication that only we have is a bug and gets neither.

use super::settings::Tier;

/// One thing players could do, as operators and the code see it.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// Its name in `exceptions`.
    pub name: &'static str,
    pub kind: Kind,
    /// What a player does, for operators.
    pub what: &'static str,
    /// The lowest tier that closes it; [`Tier::Vanilla`] closes what BDS
    /// closes itself.
    pub closed_from: Tier,
    pub state: State,
    /// What BDS 1.26.51 was measured doing, if it was.
    pub measured: Option<&'static str>,
    pub record: Record,
    /// How often a client may do it before `on_violation = "kick"` acts; `None`
    /// where the code counts none, because honest clients do it too.
    pub tolerance: Option<Tolerance>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Players do it with an unmodified client.
    Glitch,
    /// Only a modified client does it.
    Check,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Open and closed are both built.
    Switch,
    /// Closed whatever is configured: there is no code for it being open. The
    /// code asks for it only to count it, if it has a [`Entry::tolerance`].
    AlwaysClosed,
    /// No code asks for it yet, so no setting changes anything.
    NotBuilt,
}

/// Where the evidence is, or the question to BDS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Record {
    /// A row of `docs/parity/<domain>.toml`.
    Parity {
        domain: &'static str,
        row: &'static str,
    },
    /// A line of `docs/research/technical-behaviours-to-confirm.md`.
    Question(&'static str),
}

/// A client may have `strikes` violations standing; one is forgiven every
/// `forgiven_every` milliseconds of real time. The numbers are ours: honest clients on bad
/// connections were not measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tolerance {
    pub strikes: u32,
    pub forgiven_every: u32,
}

/// Turns the entries into [`Exploit`] and its table, so that there is no variant
/// without an entry and no entry without a variant.
macro_rules! register {
    ($($exploit:ident { $($entry:tt)* })*) => {
        /// An entry of the register.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Exploit { $($exploit),* }

        const ENTRIES: &[Entry] = &[$(Entry { $($entry)* }),*];

        impl Exploit {
            /// Every entry, in the register's order.
            pub const ALL: [Exploit; ENTRIES.len()] = [$(Exploit::$exploit),*];
        }
    };
}

impl Exploit {
    pub const fn entry(self) -> &'static Entry {
        &ENTRIES[self as usize]
    }

    pub const fn bit(self) -> u64 {
        1 << self as u32
    }
}

const _: () = assert!(ENTRIES.len() <= u64::BITS as usize);

const fn player(row: &'static str) -> Record {
    Record::Parity {
        domain: "systems",
        row,
    }
}

const fn tolerance(strikes: u32, forgiven_every: u32) -> Option<Tolerance> {
    Some(Tolerance {
        strikes,
        forgiven_every,
    })
}

register! {
    // Checks the code asks.
    FastBreaking {
        name: "fast_breaking",
        kind: Kind::Check,
        what: "Break blocks faster by sending inputs faster than real time",
        closed_from: Tier::Standard,
        state: State::Switch,
        measured: Some("counts every input as progress, however many arrive in a tick"),
        record: player("player.block_breaking"),
        tolerance: tolerance(200, 250),
    }
    AirBreaking {
        name: "air_breaking",
        kind: Kind::Check,
        what: "Go on breaking the air of a broken block, so that a block put there breaks at once",
        closed_from: Tier::Standard,
        state: State::Switch,
        measured: Some("keeps the progress of a position while its block changes"),
        record: player("player.block_breaking"),
        tolerance: None,
    }
    FalsePosition {
        name: "false_position",
        kind: Kind::Check,
        what: "Report a position the player cannot have reached: too fast, flying, through a wall, or on the ground while it falls",
        closed_from: Tier::Vanilla,
        state: State::Switch,
        measured: Some("simulates every input itself and corrects a client that is too far off"),
        record: player("player.movement"),
        tolerance: tolerance(40, 2000),
    }
    LockedOffers {
        name: "locked_offers",
        kind: Kind::Check,
        what: "Buy an offer of a level the villager has not reached, for its full price",
        closed_from: Tier::Standard,
        state: State::Switch,
        measured: Some("sells every offer to a client that asks; only the client's screen locks them"),
        record: player("crafting.trading"),
        tolerance: None,
    }
    DistantBlocks {
        name: "distant_blocks",
        kind: Kind::Check,
        what: "Break, use or place blocks out of reach (over 5 blocks away, 6 in creative)",
        closed_from: Tier::Vanilla,
        state: State::Switch,
        measured: None,
        record: player("player.block_placing"),
        tolerance: tolerance(40, 1000),
    }
    DistantHits {
        name: "distant_hits",
        kind: Kind::Check,
        what: "Hit players or mobs out of reach, or from a place the attacker is not at",
        closed_from: Tier::Vanilla,
        state: State::Switch,
        measured: Some("refuses hits on a player over 6.7 blocks away (12 in creative), and ones from over 6 blocks beside the attacker"),
        record: player("player.combat"),
        tolerance: tolerance(10, 5000),
    }
    FalseItemRequests {
        name: "false_item_requests",
        kind: Kind::Check,
        what: "Ask to move, craft or take items the player does not have or may not touch",
        closed_from: Tier::Vanilla,
        state: State::AlwaysClosed,
        measured: Some("refuses the whole request and changes nothing"),
        record: player("player.inventory"),
        tolerance: tolerance(40, 1000),
    }
    RelayFlood {
        name: "relay_flood",
        kind: Kind::Check,
        what: "Flood the players nearby with chat, emotes, arm swings and other relayed packets",
        closed_from: Tier::Vanilla,
        state: State::AlwaysClosed,
        measured: None,
        record: Record::Parity { domain: "protocol", row: "EmotePacket" },
        tolerance: tolerance(200, 250),
    }
    DistantUse {
        name: "distant_use",
        kind: Kind::Check,
        what: "Use mobs, mounts, leads, lecterns or crafters out of reach, or pick a block or mob from afar",
        closed_from: Tier::Vanilla,
        state: State::AlwaysClosed,
        measured: None,
        record: player("player.combat"),
        tolerance: tolerance(40, 1000),
    }
    EarlyUse {
        name: "early_use",
        kind: Kind::Check,
        what: "Finish eating, or hit with an item, before its time is over",
        closed_from: Tier::Vanilla,
        state: State::AlwaysClosed,
        measured: None,
        record: player("player.hunger"),
        tolerance: None,
    }

    // Checks that judge tighter than BDS.
    LongHits {
        name: "long_hits",
        kind: Kind::Check,
        what: "Hit a player from farther than an unmodified client can, but near enough for BDS",
        closed_from: Tier::Competitive,
        state: State::NotBuilt,
        measured: Some("takes hits from up to 6.7 blocks, whatever the attacker looks at and through walls"),
        record: player("player.combat"),
        tolerance: None,
    }
    DriftingPosition {
        name: "drifting_position",
        kind: Kind::Check,
        what: "Gain a little ground with every input by reporting positions just within what BDS takes",
        closed_from: Tier::Competitive,
        state: State::NotBuilt,
        measured: Some("takes a reported position within 0.1 blocks of its own on each axis"),
        record: player("player.movement"),
        tolerance: None,
    }

    // Glitches BDS was seen doing.
    BundleDropperDuplication {
        name: "bundle_dropper_duplication",
        kind: Kind::Glitch,
        what: "Take the items out of a bundle a second time, in the window of the dropper that has just passed it into a container",
        closed_from: Tier::Standard,
        state: State::Switch,
        measured: Some("gives each stack of the bundle once more to a player who had the dropper open, minutes later too; not when a hopper took the bundle or it fell to the ground"),
        record: player("player.inventory"),
        tolerance: None,
    }
    BorderShearing {
        name: "border_shearing",
        kind: Kind::Glitch,
        what: "Shear one mob again and again with a dispenser in the last chunk that ticks, the mob in the loaded chunk beside it",
        closed_from: Tier::Standard,
        state: State::Switch,
        measured: Some("gives wool, mushrooms or a pumpkin at every shot and wears the shears by 1; the mob is sheared once, when its chunk ticks again"),
        record: player("world.chunk_ticking"),
        tolerance: None,
    }

    CloneDuplication {
        name: "clone_duplication",
        kind: Kind::Glitch,
        what: "Move a campfire or decorated pot that holds something with `/clone ... move` (operators only)",
        closed_from: Tier::Standard,
        state: State::Switch,
        measured: Some("drops what it holds and keeps it in the copy too; a pot's copy is empty with `replace`"),
        record: Record::Parity { domain: "commands", row: "clone" },
        tolerance: None,
    }

    // Glitches somebody asked about. None was seen on BDS yet.
    PistonDuplication {
        name: "piston_duplication",
        kind: Kind::Glitch,
        what: "Double rails, carpets, sand, TNT or coral fans that a piston pushes in the tick they break or fall",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D1"),
        tolerance: None,
    }
    PortalDuplication {
        name: "portal_duplication",
        kind: Kind::Glitch,
        what: "Double falling blocks in End or Nether portals",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D2"),
        tolerance: None,
    }
    LeavingDuplication {
        name: "leaving_duplication",
        kind: Kind::Glitch,
        what: "Double items by moving them in the tick a player leaves, dies or changes dimension",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D3"),
        tolerance: None,
    }
    ContainerDuplication {
        name: "container_duplication",
        kind: Kind::Glitch,
        what: "Double items in a container that goes while its window is open, or that two players use",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D4"),
        tolerance: None,
    }
    HopperDuplication {
        name: "hopper_duplication",
        kind: Kind::Glitch,
        what: "Double a stack that hoppers, hopper minecarts or droppers move in one tick",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D5"),
        tolerance: None,
    }
    MountDuplication {
        name: "mount_duplication",
        kind: Kind::Glitch,
        what: "Double what donkeys, llamas or chest boats carry when they die or travel with their inventory open",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D6"),
        tolerance: None,
    }
    DoubleUseDuplication {
        name: "double_use_duplication",
        kind: Kind::Glitch,
        what: "Take a saddle, armour, wool, a bowl or a bucket twice with two clicks or two players",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D7"),
        tolerance: None,
    }
    CopyDuplication {
        name: "copy_duplication",
        kind: Kind::Glitch,
        what: "Copy books, maps, bundles or shulker boxes with their contents by crafting, loom or cartography requests",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D9"),
        tolerance: None,
    }
    PotionDuplication {
        name: "potion_duplication",
        kind: Kind::Glitch,
        what: "Keep a potion of harming, or its bottle, by dying of it",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D14"),
        tolerance: None,
    }
    MobPickupDuplication {
        name: "mob_pickup_duplication",
        kind: Kind::Glitch,
        what: "Double a block two endermen take, or an item two mobs pick up, in one tick",
        closed_from: Tier::Standard,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D19"),
        tolerance: None,
    }
    DistantContainers {
        name: "distant_containers",
        kind: Kind::Glitch,
        what: "Go on using the window of a container after walking away from it",
        closed_from: Tier::Competitive,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("D13"),
        tolerance: None,
    }
    ZeroTickFarm {
        name: "zero_tick_farm",
        kind: Kind::Glitch,
        what: "Grow plants at once by moving the block under them away and back",
        closed_from: Tier::Competitive,
        state: State::NotBuilt,
        measured: None,
        record: Record::Question("R9"),
        tolerance: None,
    }
}
