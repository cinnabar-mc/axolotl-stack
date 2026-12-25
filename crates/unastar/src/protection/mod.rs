//! What players may get away with in a world: its protection tier and the one
//! register of glitches and anticheat checks the tier decides
//! (`docs/decisions/0114-choose-rules-and-protection-not-single-switches.md`).
//!
//! - [`register`] is the table: every glitch of BDS and every check on a
//!   modified client is one [`Exploit`] with its name, its evidence and the
//!   lowest [`Tier`] that closes it. `docs/guides/protection.md` is made from it.
//! - [`settings`] is `[gameplay]` in `unastar.toml`.
//! - [`Protection`] is what the settings come to: a few bits in the server's
//!   configuration resource, worked out once. Gameplay code asks it
//!   ([`Protection::allows`]) and never reads the settings.
//! - [`violations`] counts what clients did that only a modified one does, for
//!   `on_violation`.
//!
//! What is not in the register cannot be opened by any setting: permissions,
//! limits on memory and on what a client may send, and malformed data. The code
//! that guards those does not know this module, which a test checks.

pub mod register;
pub mod settings;
pub mod settling;
pub mod violations;

#[cfg(test)]
mod page;
#[cfg(test)]
mod tests;

use bevy_ecs::prelude::World;

pub use register::Exploit;
pub use settings::{Exception, GameplayConfig, OnViolation, Tier};
pub use violations::{Guard, Violations, report};

use crate::server::game::ServerConfigResource;
use register::State;

/// Which exploits are open in a world, and what follows a violation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Protection {
    /// One bit per [`Exploit`].
    open: u64,
    on_violation: OnViolation,
}

impl Default for Protection {
    fn default() -> Self {
        Self::of_tier(Tier::default())
    }
}

impl Protection {
    /// What `tier` opens, without exceptions.
    pub fn of_tier(tier: Tier) -> Self {
        let open = Exploit::ALL
            .into_iter()
            .filter(|exploit| tier < exploit.entry().closed_from)
            .fold(0, |open, exploit| open | exploit.bit());
        Self {
            open,
            on_violation: OnViolation::default(),
        }
    }

    /// With `exceptions` on top. A name that is both allowed and blocked is
    /// blocked (the configuration refuses that), and what has no switch stays
    /// closed.
    pub fn with(mut self, exceptions: impl IntoIterator<Item = Exception>) -> Self {
        let mut blocked = 0;
        for Exception { exploit, allowed } in exceptions {
            if !allowed {
                blocked |= exploit.bit();
            } else if exploit.entry().state != State::AlwaysClosed {
                self.open |= exploit.bit();
            }
        }
        self.open &= !blocked;
        self
    }

    pub fn on_violation(mut self, on_violation: OnViolation) -> Self {
        self.on_violation = on_violation;
        self
    }

    /// The protection of `world`; the default tier's where it has no
    /// configuration.
    pub fn of(world: &World) -> Self {
        world
            .get_resource::<ServerConfigResource>()
            .map(|config| config.0.protection)
            .unwrap_or_default()
    }

    /// Whether players can do `exploit` here.
    pub const fn allows(self, exploit: Exploit) -> bool {
        self.open & exploit.bit() != 0
    }

    /// Whether violations of `exploit` are counted: only where they lead to
    /// something, and what is allowed is none.
    const fn watches(self, exploit: Exploit) -> bool {
        !matches!(self.on_violation, OnViolation::Correct) && !self.allows(exploit)
    }

    /// Everything open that a configuration can open.
    #[cfg(test)]
    pub(crate) fn loosest() -> Self {
        Self::of_tier(Tier::Vanilla).with(Exploit::ALL.map(|exploit| Exception {
            exploit,
            allowed: true,
        }))
    }
}
