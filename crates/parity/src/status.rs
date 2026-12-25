//! Status files: `docs/parity/<domain>.toml`, one entry per generated row.
//!
//! The file is a flat TOML table keyed by row id. `parity generate` rewrites
//! it in canonical form (catalog order, family headers, one inline table per
//! row), keeping every field and adding `{ status = "missing" }` for new rows.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use anyhow::Context as _;
use serde::Deserialize;

use crate::catalog::{DomainRows, Row};
use crate::recording::NoRecording;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Nothing implemented.
    Missing,
    /// Some behaviour exists; `gaps` says what is not.
    Partial,
    /// Implemented and covered by at least one test in the workspace.
    Done,
    /// Done, and the test compares against native evidence (a BDS or Java
    /// capture/fixture committed in the repository).
    Verified,
    /// Vanilla has it but a server never implements it (client-only packets,
    /// Education Edition content, ...); `notes` says why. Excluded from
    /// percentages.
    NotApplicable,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Missing => "missing",
            Status::Partial => "partial",
            Status::Done => "done",
            Status::Verified => "verified",
            Status::NotApplicable => "not_applicable",
        }
    }

    pub fn is_complete(self) -> bool {
        matches!(self, Status::Done | Status::Verified)
    }
}

/// One row's status entry.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub status: Status,
    /// Lane or person responsible.
    #[serde(default)]
    pub owner: String,
    /// `path` or `path::test_fn`, relative to the repository root.
    #[serde(default)]
    pub tests: Vec<String>,
    /// Native evidence: a committed capture/fixture path, or `none`.
    #[serde(default)]
    pub evidence: String,
    /// What is still missing.
    #[serde(default)]
    pub gaps: String,
    /// Values or rules of ours that stand in for a vanilla one nobody has
    /// measured yet, one per item. A `verified` row has none. A limit of our
    /// own server is no such value: it goes in `limits`.
    #[serde(default)]
    pub provisional: Vec<String>,
    #[serde(default)]
    pub notes: String,
    /// Limits and storage rules of our own server, one per item: nothing to
    /// ask BDS about.
    #[serde(default)]
    pub limits: Vec<String>,
    /// Why no recording of BDS has to stand behind a `done` row.
    #[serde(default)]
    pub no_recording: Option<NoRecording>,
}

impl Entry {
    /// Checked against BDS: `verified`, or `done` with an accepted reason why
    /// no recording is needed and no vanilla value left to measure.
    pub fn is_checked(&self) -> bool {
        self.status == Status::Verified || self.needs_no_recording()
    }

    pub fn needs_no_recording(&self) -> bool {
        self.status == Status::Done && self.no_recording.is_some() && self.provisional.is_empty()
    }

    pub fn missing() -> Self {
        Entry {
            status: Status::Missing,
            owner: String::new(),
            tests: Vec::new(),
            evidence: String::new(),
            gaps: String::new(),
            provisional: Vec::new(),
            notes: String::new(),
            limits: Vec::new(),
            no_recording: None,
        }
    }
}

pub type StatusFile = BTreeMap<String, Entry>;

pub fn path(root: &Path, domain: crate::catalog::Domain) -> std::path::PathBuf {
    root.join("docs/parity")
        .join(format!("{}.toml", domain.name()))
}

/// Reads a status file; an absent file is an empty one.
pub fn load(path: &Path) -> anyhow::Result<StatusFile> {
    if !path.exists() {
        return Ok(StatusFile::new());
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn parse(text: &str) -> anyhow::Result<StatusFile> {
    Ok(toml::from_str(text)?)
}

/// Canonical text of a status file for `rows`; every row must have an entry.
pub fn render(rows: &DomainRows, entries: &StatusFile) -> String {
    let domain = rows.domain;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "# Parity status: {} ({}).",
        domain.title(),
        domain.name()
    );
    for line in wrap(domain.row_meaning(), 78) {
        let _ = writeln!(out, "# {line}");
    }
    out.push_str(
        "#\n\
         # Rows are generated from vanilla data by `cargo run -p parity -- generate`, which\n\
         # also rewrites this file in canonical form. Edit only the values; comments are\n\
         # regenerated. Schema and rules: docs/parity/README.md.\n",
    );
    let mut family = None;
    for row in &rows.rows {
        if family != Some(&row.family) {
            family = Some(&row.family);
            let count = rows.rows.iter().filter(|r| r.family == row.family).count();
            let _ = write!(out, "\n# {} ({count})\n", row.family);
        }
        let entry = &entries[&row.id];
        out.push_str(&render_line(row, entry));
        out.push('\n');
    }
    out
}

fn render_line(row: &Row, entry: &Entry) -> String {
    let mut fields = vec![format!("status = {}", quote(entry.status.as_str()))];
    if !entry.owner.is_empty() {
        fields.push(format!("owner = {}", quote(&entry.owner)));
    }
    if !entry.tests.is_empty() {
        fields.push(format!("tests = {}", quote_list(&entry.tests)));
    }
    if !entry.evidence.is_empty() {
        fields.push(format!("evidence = {}", quote(&entry.evidence)));
    }
    if !entry.gaps.is_empty() {
        fields.push(format!("gaps = {}", quote(&entry.gaps)));
    }
    if !entry.provisional.is_empty() {
        fields.push(format!("provisional = {}", quote_list(&entry.provisional)));
    }
    if !entry.notes.is_empty() {
        fields.push(format!("notes = {}", quote(&entry.notes)));
    }
    if !entry.limits.is_empty() {
        fields.push(format!("limits = {}", quote_list(&entry.limits)));
    }
    if let Some(reason) = entry.no_recording {
        fields.push(format!("no_recording = {}", quote(reason.as_str())));
    }
    let mut line = format!("{} = {{ {} }}", quote(&row.id), fields.join(", "));
    if let Some(label) = &row.label {
        let _ = write!(line, "  # {label}");
    }
    line
}

fn quote(text: &str) -> String {
    toml::Value::String(text.to_owned()).to_string()
}

fn quote_list(items: &[String]) -> String {
    let items: Vec<String> = items.iter().map(|item| quote(item)).collect();
    format!("[{}]", items.join(", "))
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Domain, DomainRows, Row};

    fn rows() -> DomainRows {
        let door = Row::new("minecraft:oak_door", "doors");
        DomainRows::new(
            Domain::Blocks,
            vec![
                Row::new("minecraft:water", "liquids").with_label("still and flowing"),
                Row::child(&door, "redstone"),
                door,
            ],
        )
        .unwrap()
    }

    fn entries() -> StatusFile {
        let mut entries = StatusFile::new();
        entries.insert("minecraft:oak_door".to_owned(), Entry::missing());
        entries.insert(
            "minecraft:oak_door/redstone".to_owned(),
            Entry {
                status: Status::Done,
                owner: "blocks".to_owned(),
                tests: vec!["crates/a/tests/doors.rs::opens".to_owned()],
                evidence: "none".to_owned(),
                limits: vec!["at most 64 a tick".to_owned()],
                no_recording: Some(NoRecording::JavaEdition),
                ..Entry::missing()
            },
        );
        entries.insert(
            "minecraft:water".to_owned(),
            Entry {
                status: Status::Partial,
                gaps: "no \"flow\" yet".to_owned(),
                provisional: vec!["the 4-block search radius is ours".to_owned()],
                notes: "see docs".to_owned(),
                ..Entry::missing()
            },
        );
        entries
    }

    #[test]
    fn render_writes_families_in_catalog_order_with_one_inline_table_per_row() {
        let text = render(&rows(), &entries());
        assert!(text.starts_with("# Parity status: "));
        assert!(text.contains("Schema and rules: docs/parity/README.md.\n"));
        let body = &text[text.find("\n# doors").expect("a family header")..];
        let expected = [
            "",
            "# doors (2)",
            r#""minecraft:oak_door" = { status = "missing" }"#,
            r#""minecraft:oak_door/redstone" = { status = "done", owner = "blocks", tests = ["crates/a/tests/doors.rs::opens"], evidence = "none", limits = ["at most 64 a tick"], no_recording = "java_edition" }"#,
            "",
            "# liquids (1)",
            r#""minecraft:water" = { status = "partial", gaps = 'no "flow" yet', provisional = ["the 4-block search radius is ours"], notes = "see docs" }  # still and flowing"#,
            "",
        ];
        assert_eq!(body, expected.join("\n"));
    }

    #[test]
    fn rendered_files_load_back_to_the_same_entries() {
        let dir = std::env::temp_dir().join(format!("parity-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("blocks.toml");
        std::fs::write(&file, render(&rows(), &entries())).unwrap();
        assert_eq!(load(&file).unwrap(), entries());
        assert!(load(&dir.join("absent.toml")).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_reason_nobody_can_prove_is_rejected() {
        let row = |reason: &str| {
            parse(&format!(
                "a = {{ status = \"done\", no_recording = \"{reason}\" }}"
            ))
        };
        for reason in ["ungiven", "java_edition"] {
            let read = row(reason).unwrap()["a"].no_recording.unwrap();
            assert_eq!(read.as_str(), reason);
        }
        for reason in ["pack_data", "our_limit", "too hard to measure"] {
            assert!(row(reason).is_err(), "{reason}");
        }
    }

    #[test]
    fn done_is_checked_only_with_a_reason_and_no_open_value() {
        let done = Entry {
            status: Status::Done,
            ..Entry::missing()
        };
        assert!(!done.is_checked());
        let shown = Entry {
            no_recording: Some(NoRecording::Ungiven),
            limits: vec!["at most 64 a tick".to_owned()],
            ..done
        };
        assert!(shown.is_checked());
        let open = Entry {
            provisional: vec!["the radius".to_owned()],
            ..shown
        };
        assert!(!open.is_checked());
        let verified = Entry {
            status: Status::Verified,
            ..Entry::missing()
        };
        assert!(verified.is_checked() && !verified.needs_no_recording());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let dir = std::env::temp_dir().join(format!("parity-status-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("blocks.toml");
        std::fs::write(&file, "\"a\" = { status = \"done\", ownr = \"x\" }\n").unwrap();
        assert!(load(&file).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
