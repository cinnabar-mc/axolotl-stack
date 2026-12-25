//! `parity diff <rev>`: which rows a branch moved.
//!
//! Compares the working tree's status files with those at the merge base of
//! `rev` and `HEAD`, so only this branch's own movement shows. The output is
//! Markdown for a pull request body: what moved, then what got weaker (a row
//! removed, a lower status, a test or evidence gone), which is how a bad merge
//! loses work. After a merge, compare with each parent: `HEAD^1` shows what
//! this branch lost, `HEAD^2` what the other side did.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, bail};

use crate::catalog::Domain;
use crate::recording::NoRecording;
use crate::status::{self, Entry, Status, StatusFile};

/// Ids listed per movement before the rest are summarised.
const LIST_IDS_UP_TO: usize = 12;

pub fn run(root: &Path, rev: &str) -> anyhow::Result<()> {
    let base = git(root, &["merge-base", rev, "HEAD"])
        .with_context(|| format!("no merge base of `{rev}` and HEAD; is it fetched?"))?;
    let base = base.trim();
    let mut domains = Vec::new();
    for domain in Domain::ALL {
        let path = format!("docs/parity/{}.toml", domain.name());
        let before = if git(root, &["ls-tree", "--name-only", base, "--", &path])?.is_empty() {
            StatusFile::new()
        } else {
            let spec = format!("{base}:{path}");
            status::parse(&git(root, &["show", &spec])?)
                .with_context(|| format!("parsing {spec}"))?
        };
        domains.push((domain, before, status::load(&status::path(root, domain))?));
    }
    print!("{}", render(&base[..base.len().min(9)], &domains));
    Ok(())
}

/// Standard output of a git command.
fn git(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .context("cannot run git")?;
    if !output.status.success() {
        bail!(
            "`git {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    String::from_utf8(output.stdout)
        .with_context(|| format!("`git {}` printed something that is not UTF-8", args[0]))
}

fn render(base: &str, domains: &[(Domain, StatusFile, StatusFile)]) -> String {
    let mut moved = String::new();
    let mut weaker = String::new();
    for (domain, before, after) in domains {
        // (from, to) -> ids; `None` is a row that did not exist on that side.
        let mut moves: BTreeMap<(Option<Status>, Option<Status>), Vec<&str>> = BTreeMap::new();
        let mut edited = 0;
        // Rows that claim a reason they did not claim before: a reviewer checks these.
        let mut reasons: BTreeMap<NoRecording, Vec<&str>> = BTreeMap::new();
        let mut limits = 0;
        for (id, new) in after {
            let old = before.get(id);
            if let Some(reason) = new.no_recording
                && old.and_then(|e| e.no_recording) != Some(reason)
            {
                reasons.entry(reason).or_default().push(id);
            }
            limits += usize::from(old.map_or(&[][..], |e| &e.limits) != new.limits);
            match old {
                Some(old) if old == new => {}
                Some(old) if old.status == new.status => edited += 1,
                old => moves
                    .entry((old.map(|e| e.status), Some(new.status)))
                    .or_default()
                    .push(id),
            }
        }
        for (id, old) in before {
            match after.get(id) {
                None => {
                    moves.entry((Some(old.status), None)).or_default().push(id);
                    if old.status != Status::Missing {
                        let _ = writeln!(
                            weaker,
                            "- {domain} `{id}`: {} row removed",
                            old.status.as_str()
                        );
                    }
                }
                Some(new) => {
                    if let Some(loss) = loss(old, new) {
                        let _ = writeln!(weaker, "- {domain} `{id}`: {loss}");
                    }
                }
            }
        }
        if moves.is_empty() && edited == 0 {
            continue;
        }
        let _ = writeln!(moved, "**{}**\n", domain.title());
        for ((from, to), ids) in moves {
            let name = |status: Option<Status>| status.map_or("(no row)", Status::as_str);
            let _ = writeln!(moved, "- {} → {} {}", name(from), name(to), id_list(&ids));
        }
        for (reason, ids) in reasons {
            let _ = writeln!(
                moved,
                "- now said to need no recording, `{reason}` {}",
                id_list(&ids)
            );
        }
        if limits > 0 {
            let _ = writeln!(moved, "- `limits` changed: {limits}");
        }
        if edited > 0 {
            let _ = writeln!(moved, "- same status, entry edited: {edited}");
        }
        moved.push('\n');
    }
    if moved.is_empty() {
        return format!("No parity rows changed since `{base}`.\n");
    }
    let mut out = format!("### Parity rows changed since `{base}`\n\n{moved}");
    if !weaker.is_empty() {
        let _ = writeln!(
            out,
            "### Weaker than before\n\nRestore each one, or say why it is right.\n\n{weaker}"
        );
    }
    out
}

/// `(14): `a`, `b` and 12 more`.
fn id_list(ids: &[&str]) -> String {
    let shown: Vec<String> = ids
        .iter()
        .take(LIST_IDS_UP_TO)
        .map(|id| format!("`{id}`"))
        .collect();
    let mut list = format!("({}): {}", ids.len(), shown.join(", "));
    if ids.len() > LIST_IDS_UP_TO {
        let _ = write!(list, " and {} more", ids.len() - LIST_IDS_UP_TO);
    }
    list
}

/// What `new` lost against `old`, if anything.
fn loss(old: &Entry, new: &Entry) -> Option<String> {
    let evidence = |entry: &Entry| !entry.evidence.is_empty() && entry.evidence != "none";
    let mut losses = Vec::new();
    if rank(new.status) < rank(old.status) {
        losses.push(format!("{} → {}", old.status.as_str(), new.status.as_str()));
    }
    let gone: Vec<String> = old
        .tests
        .iter()
        .filter(|test| !new.tests.contains(test))
        .map(|test| format!("`{}`", test.rsplit("::").next().unwrap_or(test)))
        .collect();
    if !gone.is_empty() {
        losses.push(format!("no longer cites {}", gone.join(", ")));
    }
    if evidence(old) && !evidence(new) {
        losses.push("evidence removed".to_owned());
    }
    // A recording is better than a reason for having none.
    if let Some(reason) = old.no_recording
        && new.no_recording.is_none()
        && new.status != Status::Verified
    {
        losses.push(format!("no longer `{reason}`"));
    }
    let dropped = old.limits.iter().filter(|l| !new.limits.contains(l));
    let dropped = dropped.count();
    if dropped > 0 {
        losses.push(format!("{dropped} of its limits gone or reworded"));
    }
    (!losses.is_empty()).then(|| losses.join(", "))
}

/// How much a status claims. Leaving `not_applicable` is never a loss; a row
/// with work behind it becoming `not_applicable` is one.
fn rank(status: Status) -> u8 {
    match status {
        Status::NotApplicable | Status::Missing => 0,
        Status::Partial => 1,
        Status::Done => 2,
        Status::Verified => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(status: Status, tests: usize, evidence: &str) -> Entry {
        Entry {
            status,
            tests: (0..tests).map(|n| format!("tests/a.rs::t{n}")).collect(),
            evidence: evidence.to_owned(),
            ..Entry::missing()
        }
    }

    fn file(rows: &[(&str, Entry)]) -> StatusFile {
        rows.iter()
            .map(|(id, entry)| ((*id).to_owned(), entry.clone()))
            .collect()
    }

    #[test]
    fn movements_are_grouped_and_losses_are_listed_one_by_one() {
        let before = file(&[
            ("a", entry(Status::Missing, 0, "")),
            ("b", entry(Status::Missing, 0, "")),
            ("lower", entry(Status::Verified, 2, "x.json")),
            ("fewer", entry(Status::Done, 2, "none")),
            ("gone", entry(Status::Partial, 0, "")),
            ("same", entry(Status::Done, 1, "none")),
            ("swapped", entry(Status::Done, 1, "none")),
        ]);
        let after = file(&[
            ("a", entry(Status::Done, 1, "none")),
            ("b", entry(Status::Done, 1, "none")),
            ("lower", entry(Status::Done, 2, "none")),
            ("fewer", entry(Status::Done, 1, "none")),
            ("new", entry(Status::Missing, 0, "")),
            ("same", entry(Status::Done, 1, "none")),
            (
                "swapped",
                Entry {
                    tests: vec!["tests/a.rs::other".to_owned()],
                    ..entry(Status::Done, 0, "none")
                },
            ),
        ]);
        assert_eq!(
            render("abc", &[(Domain::Blocks, before, after)]),
            "### Parity rows changed since `abc`\n\n\
             **Blocks**\n\n\
             - (no row) → missing (1): `new`\n\
             - missing → done (2): `a`, `b`\n\
             - partial → (no row) (1): `gone`\n\
             - verified → done (1): `lower`\n\
             - same status, entry edited: 2\n\n\
             ### Weaker than before\n\nRestore each one, or say why it is right.\n\n\
             - blocks `fewer`: no longer cites `t1`\n\
             - blocks `gone`: partial row removed\n\
             - blocks `lower`: verified → done, evidence removed\n\
             - blocks `swapped`: no longer cites `t0`\n\n"
        );
    }

    #[test]
    fn reasons_and_limits_are_reported_and_their_loss_is_a_loss() {
        let done = |reason: Option<NoRecording>, limits: &[&str]| Entry {
            limits: limits.iter().map(|&l| l.to_owned()).collect(),
            no_recording: reason,
            ..entry(Status::Done, 1, "none")
        };
        let ungiven = Some(NoRecording::Ungiven);
        let before = file(&[
            ("claims", done(None, &[])),
            ("drops", done(ungiven, &["a", "b"])),
            ("proven", done(ungiven, &[])),
        ]);
        let after = file(&[
            ("claims", done(ungiven, &["a"])),
            ("drops", done(None, &["b"])),
            ("proven", entry(Status::Verified, 1, "x.json")),
        ]);
        assert_eq!(
            render("abc", &[(Domain::Items, before, after)]),
            "### Parity rows changed since `abc`\n\n\
             **Items**\n\n\
             - done → verified (1): `proven`\n\
             - now said to need no recording, `ungiven` (1): `claims`\n\
             - `limits` changed: 2\n\
             - same status, entry edited: 2\n\n\
             ### Weaker than before\n\nRestore each one, or say why it is right.\n\n\
             - items `drops`: no longer `ungiven`, 1 of its limits gone or reworded\n\n"
        );
    }

    #[test]
    fn a_git_failure_is_an_error_not_an_empty_file() {
        let dir = std::env::temp_dir().join(format!("parity-diff-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let error = run(&dir, "no-such-revision").unwrap_err();
        assert!(format!("{error:#}").contains("no merge base"), "{error:#}");
        assert!(git(&dir, &["show", "HEAD:docs/parity/blocks.toml"]).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_change_says_so() {
        let rows = file(&[("a", entry(Status::Done, 1, "none"))]);
        assert_eq!(
            render("abc", &[(Domain::Blocks, rows.clone(), rows)]),
            "No parity rows changed since `abc`.\n"
        );
    }
}
