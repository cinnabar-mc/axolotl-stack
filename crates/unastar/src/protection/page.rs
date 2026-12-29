//! `docs/guides/protection.md`, made from the register.

use std::fmt::Write;
use std::path::PathBuf;

use super::register::{Entry, Exploit, Kind, Record, State};
use super::settings::{PAGE, Tier};

const INTRODUCTION: &str = "\
# Protection: which glitches and cheats work

<!-- Made from crates/unastar/src/protection/register.rs. Do not edit: change the register and run
`cargo test -p unastar --lib write_the_protection_page -- --ignored`. -->

BDS has glitches that players use, and it takes some things from modified clients. `[gameplay]` in
`unastar.toml` decides which of them work in a world:

```toml
[gameplay]
rules = \"bedrock\"          # BDS 1.26.51; \"java\" is planned
protection = \"standard\"    # \"vanilla\", \"standard\" or \"competitive\"
exceptions = []            # e.g. [\"allow:fast_breaking\", \"block:air_breaking\"]
on_violation = \"correct\"   # \"correct\", \"log\" or \"kick\"
```

| `protection` | What it means |
|---|---|
| `vanilla` | Exactly what BDS does, its confirmed glitches included |
| `standard` (default) | BDS's game without duplications and without what only a modified client can do |
| `competitive` | Also without glitches that give an edge, and judged tighter than BDS does |

`exceptions` treats single entries of the tables below otherwise than the tier does: `allow:<name>` or
`block:<name>`. An unknown name stops the start. The server logs the tier and the exceptions when it
starts, and warns about exceptions that change nothing.

A client that does something closed always gets the right result: its block back, its place corrected, its
hit ignored. `on_violation` is what follows besides that: nothing, a line in the log, or a kick for a client
that goes on. How much is borne before a kick is our choice; honest clients on bad connections were not measured.

**`\"kick\"` is not recommended yet.** It is only as good as the judge, and for `false_position` the judge still
corrects honest players in some movements (65 of 276 measured scenarios). Until those are gone, use `\"log\"` and
look at the lines yourself. A position is not counted for up to 2.5 seconds, by the measured round trip, after
the server pushed or moved the player, it mounted or got off, its effects changed, or a block beside it did. A
cheater can use that time, but is corrected in it like at any other. `fast_breaking` counts against real time, so
a server that falls behind blames nobody.

`block_breaking`, the setting before this one, is still read: `\"bds\"` is
`exceptions = [\"allow:fast_breaking\", \"allow:air_breaking\"]`, and `\"guarded\"` blocks both.

## What no setting opens

These are not in the register. They are closed in every tier, and no exception names them:

- operator rights and every other permission, and running commands as somebody else;
- the commands BDS hides, which tell what a player carries, where it is and which account it has: they are
  the console's, and operators are refused too. BDS 1.26.71 has a way around that, which this server closes:
  a client that calls its request a program's (`automationplayer`) reads the inventory of any player, as a
  visitor and with cheats off, and an operator's commands then run with cheats off and unseen by the others;
- the limits on memory, on packets and on their sizes, which keep one client from stalling or stopping the
  server;
- malformed data: an unreadable packet, a position that is not a number, an unknown item;
- duplications that need the server to crash or to save half of something, and one account playing twice.

A duplication that only this server has and BDS does not is a bug: it is fixed and gets no entry.
";

const HEADER: &str = "
| Name | What a player does | `vanilla` | `standard` | `competitive` | BDS 1.26.51 | Record |
|---|---|---|---|---|---|---|
";

const PARTS: [(&str, &str, Kind, bool); 4] = [
    (
        "Glitches of BDS",
        "Each was recorded on BDS. A server that wants one opens it by its name: `exceptions = \
         [\"allow:bundle_dropper_duplication\"]`. Where it is closed, no item is made and none is lost.",
        Kind::Glitch,
        true,
    ),
    (
        "Checks on modified clients",
        "Only a modified client does these. What is always closed has no switch: its entry is there for \
         `on_violation`.",
        Kind::Check,
        true,
    ),
    (
        "Checks that are not built yet",
        "The columns say what the tiers will do. Until then the server does what BDS does in every tier, and \
         `block:` changes nothing.",
        Kind::Check,
        false,
    ),
    (
        "Glitches that are not built yet",
        "Questions to BDS, not facts: nobody has measured whether BDS has them. The columns say what the \
         tiers will do with one that is confirmed. Until then no setting changes anything.",
        Kind::Glitch,
        false,
    ),
];

fn cell(entry: &Entry, tier: Tier) -> &'static str {
    if entry.state == State::AlwaysClosed {
        "always closed"
    } else if tier < entry.closed_from {
        "open"
    } else {
        "closed"
    }
}

fn record(record: Record) -> String {
    match record {
        Record::Parity { domain, row } => format!("[{row}](../parity/{domain}.toml)"),
        Record::Question(id) => {
            format!("[{id}](../research/technical-behaviours-to-confirm.md)")
        }
    }
}

/// The built checks `on_violation` does nothing about.
fn uncounted() -> String {
    let names: Vec<String> = Exploit::ALL
        .map(Exploit::entry)
        .iter()
        .filter(|entry| entry.kind == Kind::Check && entry.state != State::NotBuilt)
        .filter(|entry| entry.tolerance.is_none())
        .map(|entry| format!("`{}`", entry.name))
        .collect();
    format!(
        "Never logged and never a reason for a kick under their own names, because honest players do the same \
         or another entry counts them (`locked_offers` as `false_item_requests`): {}.",
        names.join(", ")
    )
}

/// The page as the register has it now.
pub(super) fn page() -> String {
    let mut page = INTRODUCTION.to_owned();
    for (title, note, kind, built) in PARTS {
        write!(page, "\n## {title}\n\n{note}\n").unwrap();
        if built && kind == Kind::Check {
            writeln!(page, "\n{}", uncounted()).unwrap();
        }
        page.push_str(HEADER);
        for entry in Exploit::ALL.map(Exploit::entry) {
            if entry.kind != kind || (entry.state != State::NotBuilt) != built {
                continue;
            }
            let [vanilla, standard, competitive] = Tier::ALL.map(|tier| cell(entry, tier));
            writeln!(
                page,
                "| `{}` | {} | {vanilla} | {standard} | {competitive} | {} | {} |",
                entry.name,
                entry.what,
                entry.measured.unwrap_or("not measured"),
                record(entry.record),
            )
            .unwrap();
        }
    }
    page
}

pub(super) fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Whoever changes the register writes the page anew.
#[test]
fn the_page_is_the_register() {
    let written = std::fs::read_to_string(repository().join(PAGE)).unwrap();
    assert!(
        written.replace("\r\n", "\n") == page(),
        "{PAGE} is out of date: cargo test -p unastar --lib write_the_protection_page -- --ignored"
    );
}

#[test]
#[ignore = "writes docs/guides/protection.md"]
fn write_the_protection_page() {
    std::fs::write(repository().join(PAGE), page()).unwrap();
}
