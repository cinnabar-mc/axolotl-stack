//! `[gameplay]` in `unastar.toml`: whose rules a world has, how much it is
//! protected, and the exceptions from that.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::Protection;
use super::register::{Exploit, State};

/// The page that lists every name.
pub const PAGE: &str = "docs/guides/protection.md";

/// Whose game a world plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", try_from = "String")]
pub enum Rules {
    /// BDS 1.26.51.
    #[default]
    Bedrock,
}

impl TryFrom<String> for Rules {
    type Error = String;

    fn try_from(name: String) -> Result<Self, String> {
        match name.as_str() {
            "bedrock" => Ok(Self::Bedrock),
            "java" => Err(
                "`gameplay.rules = \"java\"` is planned and not built yet: use \"bedrock\"".into(),
            ),
            _ => Err(format!(
                "`gameplay.rules` is \"bedrock\" (\"java\" is planned), not \"{name}\""
            )),
        }
    }
}

impl fmt::Display for Rules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Bedrock => "bedrock",
        })
    }
}

/// How much a world is protected. Every tier closes what the ones before it
/// close.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// Exactly what BDS does, its confirmed glitches included.
    Vanilla,
    /// BDS's game without duplications and without what only a modified
    /// client can do.
    #[default]
    Standard,
    /// Also without glitches that give an edge, and judged tighter than BDS
    /// does.
    Competitive,
}

impl Tier {
    pub const ALL: [Self; 3] = [Self::Vanilla, Self::Standard, Self::Competitive];
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Vanilla => "vanilla",
            Self::Standard => "standard",
            Self::Competitive => "competitive",
        })
    }
}

/// What follows when a client does what only a modified one does, besides the
/// right result, which it always gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnViolation {
    /// Nothing.
    #[default]
    Correct,
    /// A line in the log.
    Log,
    /// The line, and a kick for a client that goes on
    /// ([`super::register::Tolerance`]).
    Kick,
}

impl fmt::Display for OnViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Correct => "correct",
            Self::Log => "log",
            Self::Kick => "kick",
        })
    }
}

/// One of `exceptions`: `allow:<name>` or `block:<name>`, whatever the tier
/// says about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Exception {
    pub exploit: Exploit,
    pub allowed: bool,
}

/// Why an exception is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExceptionError {
    #[error(
        "\"{0}\" in `gameplay.exceptions` needs `allow:` or `block:` in front, as in \"block:fast_breaking\""
    )]
    NoVerb(String),
    #[error(
        "\"{0}\" in `gameplay.exceptions`: borrowing single Java rules is planned and not built yet"
    )]
    JavaRule(String),
    #[error(
        "`gameplay.exceptions` names \"{name}\", which does not exist. The nearest names are {nearest}; docs/guides/protection.md lists all"
    )]
    Unknown { name: String, nearest: String },
    #[error(
        "`gameplay.exceptions` cannot allow \"{0}\": it is closed in every tier and has no switch"
    )]
    AlwaysClosed(&'static str),
}

impl FromStr for Exception {
    type Err = ExceptionError;

    fn from_str(text: &str) -> Result<Self, ExceptionError> {
        let (allowed, name) = match text.split_once(':') {
            Some(("allow", name)) => (true, name),
            Some(("block", name)) => (false, name),
            Some(("java", _)) => return Err(ExceptionError::JavaRule(text.to_owned())),
            _ => return Err(ExceptionError::NoVerb(text.to_owned())),
        };
        let Some(exploit) = Exploit::ALL
            .into_iter()
            .find(|exploit| exploit.entry().name == name)
        else {
            return Err(ExceptionError::Unknown {
                name: name.to_owned(),
                nearest: nearest(name).map(|name| format!("\"{name}\"")).join(", "),
            });
        };
        if allowed && exploit.entry().state == State::AlwaysClosed {
            return Err(ExceptionError::AlwaysClosed(exploit.entry().name));
        }
        Ok(Self { exploit, allowed })
    }
}

impl TryFrom<String> for Exception {
    type Error = ExceptionError;

    fn try_from(text: String) -> Result<Self, ExceptionError> {
        text.parse()
    }
}

impl fmt::Display for Exception {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let verb = if self.allowed { "allow" } else { "block" };
        write!(f, "{verb}:{}", self.exploit.entry().name)
    }
}

impl From<Exception> for String {
    fn from(exception: Exception) -> Self {
        exception.to_string()
    }
}

/// The three names of the register most like `name`, the nearest first.
fn nearest(name: &str) -> [&'static str; 3] {
    let mut names = Exploit::ALL.map(|exploit| exploit.entry().name);
    // By the share of a name that is wrong: a short name is not near
    // everything because it has few letters.
    names.sort_by_key(|known| edits(name, known) * 1000 / name.len().max(known.len()));
    [names[0], names[1], names[2]]
}

/// How many letters to put in, take out or change to get from `a` to `b`.
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    // The edits from the part of `a` read so far to every beginning of `b`.
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (read, letter) in a.chars().enumerate() {
        let mut before = row[0];
        row[0] = read + 1;
        for (at, other) in b.iter().enumerate() {
            let changed = before + usize::from(letter != *other);
            before = row[at + 1];
            row[at + 1] = changed.min(before + 1).min(row[at] + 1);
        }
    }
    row[b.len()]
}

/// `block_breaking`, what `exceptions` replaced (decision 0056): still read,
/// as the exceptions it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlockBreaking {
    Guarded,
    Bds,
}

impl BlockBreaking {
    fn exceptions(self) -> [Exception; 2] {
        [Exploit::FastBreaking, Exploit::AirBreaking].map(|exploit| Exception {
            exploit,
            allowed: self == Self::Bds,
        })
    }
}

/// `[gameplay]`: a world's rules and its protection.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GameplayConfig {
    /// Whose game it is: "bedrock" (BDS 1.26.51).
    pub rules: Rules,
    /// How much of what players can get away with is closed: "vanilla",
    /// "standard" or "competitive".
    pub protection: Tier,
    /// Single entries of the register to treat otherwise than the tier does.
    pub exceptions: Vec<Exception>,
    /// What follows a violation: "correct", "log" or "kick".
    pub on_violation: OnViolation,
    /// The old name of two exceptions. Accepted so that older files still
    /// load; [`Self::notices`] says what to write instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_breaking: Option<BlockBreaking>,
}

impl GameplayConfig {
    /// `exceptions`, and those the old key stands for.
    fn all_exceptions(&self) -> impl Iterator<Item = Exception> {
        let old = self.block_breaking.map(BlockBreaking::exceptions);
        self.exceptions
            .iter()
            .copied()
            .chain(old.into_iter().flatten())
    }

    /// What the settings come to.
    pub fn resolve(&self) -> Protection {
        Protection::of_tier(self.protection)
            .with(self.all_exceptions())
            .on_violation(self.on_violation)
    }

    /// Refuses a name that is both allowed and blocked.
    pub fn validate(&self) -> Result<(), String> {
        let exceptions: Vec<Exception> = self.all_exceptions().collect();
        let Some(name) = exceptions
            .iter()
            .filter(|exception| exception.allowed)
            .find(|allowed| {
                exceptions
                    .iter()
                    .any(|other| !other.allowed && other.exploit == allowed.exploit)
            })
            .map(|exception| exception.exploit.entry().name)
        else {
            return Ok(());
        };
        let old = if self.block_breaking.is_some() {
            " (`gameplay.block_breaking` is an old name of two exceptions: remove it)"
        } else {
            ""
        };
        Err(format!(
            "`gameplay.exceptions` both allows and blocks \"{name}\"{old}"
        ))
    }

    /// The settings in one line, for the start of the server.
    pub fn summary(&self) -> String {
        let exceptions: Vec<Exception> = self.all_exceptions().collect();
        let exceptions = if exceptions.is_empty() {
            "none".to_owned()
        } else {
            list(&exceptions)
        };
        format!(
            "Rules: {}. Protection: {}. Exceptions: {exceptions}. On a violation: {}.",
            self.rules, self.protection, self.on_violation
        )
    }

    /// What an operator should know about these settings: an old key, and
    /// exceptions that change nothing.
    pub fn notices(&self) -> Vec<String> {
        let tier = Protection::of_tier(self.protection);
        let mut notices = Vec::new();
        if let Some(old) = self.block_breaking {
            let exceptions = old.exceptions();
            let instead = if exceptions
                .iter()
                .all(|exception| tier.allows(exception.exploit) == exception.allowed)
            {
                format!(
                    "`protection = \"{}\"` does the same without it, so remove the line",
                    self.protection
                )
            } else {
                format!(
                    "it still counts, and is now written `exceptions = [{}]`; without either, \
                     `protection = \"{}\"` decides",
                    list(&exceptions),
                    self.protection
                )
            };
            notices.push(format!(
                "`gameplay.block_breaking` is an old setting: {instead}"
            ));
        }
        let stricter = |exploit: &Exploit| {
            exploit.entry().closed_from == self.protection
                && exploit.entry().state != State::NotBuilt
        };
        if self.protection == Tier::Competitive && !Exploit::ALL.iter().any(stricter) {
            notices.push(format!(
                "`protection = \"competitive\"` closes nothing more than \"standard\" yet: what only it \
                 closes is not built ({PAGE})"
            ));
        }
        if self.on_violation == OnViolation::Kick && !self.resolve().allows(Exploit::FalsePosition)
        {
            notices.push(format!(
                "`on_violation = \"kick\"` can kick honest players: the server still corrects some \
                 movements of unmodified clients. \"log\" is the safe choice for now ({PAGE})"
            ));
        }
        for exception in &self.exceptions {
            let entry = exception.exploit.entry();
            if entry.state == State::NotBuilt {
                notices.push(format!(
                    "\"{exception}\" in `gameplay.exceptions` changes nothing yet: this server has \
                     no code for it ({PAGE})"
                ));
            } else if tier.allows(exception.exploit) == exception.allowed {
                notices.push(format!(
                    "\"{exception}\" in `gameplay.exceptions` changes nothing: \
                     `protection = \"{}\"` does that already",
                    self.protection
                ));
            }
        }
        notices
    }
}

/// `exceptions` as they are written in the file.
fn list(exceptions: &[Exception]) -> String {
    exceptions
        .iter()
        .map(|exception| format!("\"{exception}\""))
        .collect::<Vec<_>>()
        .join(", ")
}
