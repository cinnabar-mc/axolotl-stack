//! Whether a row's tests read the evidence the row names.
//!
//! The evidence counts as read when its name stands in the code of a named
//! test's file, or of a module that file uses. Only string literals count: a
//! comment, a doc comment or an attribute reads nothing. A name may be put
//! together, as in `rows("stairs_blocks")` beside
//! `".../block_updates/{family}.json"`: then the folder and the file's stem, or
//! the part of it before or after a `-`, must both be there.
//!
//! This shows that the file is opened, not what the test compares.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

/// The parts of one Rust file the rule looks at.
#[derive(Default)]
struct Source {
    literals: Vec<String>,
    /// `a::b` paths, split; a `super::*` is `["super"]`.
    paths: BTreeSet<Vec<String>>,
}

impl Source {
    fn parse(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
        let mut source = Source::default();
        let mut code = String::new();
        // Bracket depth inside `#[...]`, whose strings are no code.
        let mut attribute = 0usize;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '/' && at(i + 1) == '/' {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            if c == '/' && at(i + 1) == '*' {
                let mut depth = 0usize;
                while i < chars.len() {
                    match (chars[i], at(i + 1)) {
                        ('/', '*') => {
                            depth += 1;
                            i += 2;
                        }
                        ('*', '/') => {
                            depth -= 1;
                            i += 2;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => i += 1,
                    }
                }
                code.push(' ');
                continue;
            }
            if c == '\'' {
                // A character, or the start of a lifetime.
                i += if at(i + 1) == '\\' {
                    let rest = &chars[(i + 3).min(chars.len())..];
                    let end = rest.iter().position(|&c| c == '\'');
                    end.map_or(1, |end| end + 4)
                } else if at(i + 2) == '\'' {
                    3
                } else {
                    1
                };
                code.push(' ');
                continue;
            }
            let word_before = i > 0 && is_word(chars[i - 1]) && chars[i - 1] != 'b';
            if c == 'r' && !word_before && matches!(at(i + 1), '"' | '#') {
                let hashes = chars[i + 1..].iter().take_while(|&&c| c == '#').count();
                if at(i + 1 + hashes) == '"' {
                    let start = i + 2 + hashes;
                    let mut end = start;
                    while end < chars.len()
                        && !(chars[end] == '"' && (1..=hashes).all(|n| at(end + n) == '#'))
                    {
                        end += 1;
                    }
                    if attribute == 0 {
                        source.literals.push(chars[start..end].iter().collect());
                    }
                    i = end + 1 + hashes;
                    code.push(' ');
                    continue;
                }
            }
            if c == '"' {
                let mut literal = String::new();
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    literal.extend(chars.get(i));
                    i += 1;
                }
                i += 1;
                if attribute == 0 {
                    source.literals.push(literal);
                }
                code.push(' ');
                continue;
            }
            match c {
                '#' if at(i + 1) == '[' || (at(i + 1) == '!' && at(i + 2) == '[') => {
                    attribute += usize::from(attribute == 0);
                    i += if at(i + 1) == '[' { 1 } else { 2 };
                }
                '[' if attribute > 0 => attribute += 1,
                ']' if attribute > 0 => attribute -= 1,
                _ => {}
            }
            code.push(c);
            i += 1;
        }
        source.paths = code
            .split(|c: char| !is_word(c) && c != ':')
            .filter(|token| token.contains("::"))
            .map(|token| {
                let parts = token.split("::").filter(|part| !part.is_empty());
                parts
                    .map(|part| part.trim_matches(':').to_owned())
                    .collect()
            })
            .collect();
        source
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Files read while checking, and what was found.
#[derive(Default)]
pub struct Citations {
    sources: HashMap<String, Source>,
    helpers: HashMap<String, BTreeSet<String>>,
    /// (test file, evidence) -> read.
    found: HashMap<(String, String), bool>,
}

impl Citations {
    /// Whether one of `tests` (`path` or `path::name`) reads `evidence`, both
    /// relative to `root` and written with `/`.
    pub fn read(&mut self, root: &Path, tests: &[String], evidence: &str) -> bool {
        let folder = root.join(evidence).is_dir();
        tests.iter().any(|test| {
            let file = test.split("::").next().unwrap_or(test);
            let key = (file.to_owned(), evidence.to_owned());
            if let Some(&found) = self.found.get(&key) {
                return found;
            }
            let found = self.file_reads(root, file, evidence, folder);
            self.found.insert(key, found);
            found
        })
    }

    fn file_reads(&mut self, root: &Path, file: &str, evidence: &str, folder: bool) -> bool {
        self.load(root, file);
        if names(&[&self.sources[file]], evidence, folder) {
            return true;
        }
        if !self.helpers.contains_key(file) {
            let helpers = helpers(root, file, &self.sources[file]);
            self.helpers.insert(file.to_owned(), helpers);
        }
        let helpers = self.helpers[file].clone();
        helpers.iter().any(|helper| {
            self.load(root, helper);
            // The helper may hold the folder and the test the name.
            let both = [&self.sources[file], &self.sources[helper]];
            names(&both, evidence, folder)
        })
    }

    fn load(&mut self, root: &Path, file: &str) {
        if !self.sources.contains_key(file) {
            let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
            self.sources.insert(file.to_owned(), Source::parse(&text));
        }
    }
}

/// Whether the literals of `sources` name `evidence`, in one piece or in two.
fn names(sources: &[&Source], evidence: &str, folder: bool) -> bool {
    let literals = || sources.iter().flat_map(|source| &source.literals);
    let parts: Vec<&str> = evidence.split('/').collect();
    let Some((&name, parents)) = parts.split_last() else {
        return false;
    };
    if folder {
        // A folder's own name says little (`testdata`), so its parent's goes with it.
        let tail = &parts[parts.len().saturating_sub(2)..];
        return literals().any(|literal| {
            let path: Vec<&str> = literal.split('/').collect();
            path.windows(tail.len()).any(|window| window == tail)
        });
    }
    if literals().any(|literal| literal.split(['/', '{', '}']).any(|part| part == name)) {
        return true;
    }
    let stem = without_extension(name);
    let Some(parent) = parents.last() else {
        return false;
    };
    literals().any(|literal| literal.split('/').any(|part| part == *parent))
        && literals().any(|literal| {
            fixed_parts(literal).any(|part| {
                let part = without_extension(part).trim_matches('-');
                let rest = (stem.strip_prefix(part)).or_else(|| stem.strip_suffix(part));
                part.len() >= 3
                    && rest.is_some_and(|rest| {
                        rest.is_empty()
                            || (stem.starts_with(part) && rest.starts_with('-'))
                            || (stem.ends_with(part) && rest.ends_with('-'))
                    })
            })
        })
}

fn without_extension(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// The path components of a literal without its `{placeholders}`.
fn fixed_parts(literal: &str) -> impl Iterator<Item = &str> {
    literal
        .split('{')
        .enumerate()
        .map(|(n, part)| match part.split_once('}') {
            Some((_, after)) if n > 0 => after,
            _ => part,
        })
        .flat_map(|part| part.split('/'))
}

/// The files of the modules that `file` names in a path: `super::*`,
/// `crate::a::b`, or `b::f` for a module of its own or beside it.
fn helpers(root: &Path, file: &str, source: &Source) -> BTreeSet<String> {
    let Some(module) = file.strip_suffix(".rs") else {
        return BTreeSet::new();
    };
    let module = ["/mod", "/lib", "/main"]
        .iter()
        .find_map(|name| module.strip_suffix(name))
        .unwrap_or(module);
    let top = ["/src/", "/tests/"]
        .iter()
        .filter_map(|folder| file.find(folder).map(|at| at + folder.len() - 1))
        .min()
        .map_or(module, |end| &file[..end]);
    let mut found = BTreeSet::new();
    for path in &source.paths {
        let supers = path.iter().take_while(|part| *part == "super").count();
        match path.first().map(String::as_str) {
            Some("crate") => found.extend(module_file(root, top.to_owned(), &path[1..], false)),
            Some("super") => {
                // Inside the file's own `mod tests`, the first `super` is the file.
                for up in [supers, supers - 1] {
                    let mut at = module;
                    for _ in 0..up {
                        at = at.rsplit_once('/').map_or("", |(parent, _)| parent);
                    }
                    found.extend(module_file(root, at.to_owned(), &path[supers..], true));
                }
            }
            Some("self") => {
                found.extend(module_file(root, module.to_owned(), &path[1..], false));
            }
            _ => found.extend(module_file(root, module.to_owned(), path, false)),
        }
    }
    found.remove(file);
    found
}

/// The file of the deepest module on `path` below the module at `at`, or with
/// `itself` of that one.
fn module_file(root: &Path, mut at: String, path: &[String], itself: bool) -> Option<String> {
    let file = |at: &str| {
        [format!("{at}.rs"), format!("{at}/mod.rs")]
            .into_iter()
            .find(|file| root.join(file).is_file())
    };
    let mut best = if itself { file(&at) } else { None };
    for part in path {
        at = format!("{at}/{part}");
        match file(&at) {
            Some(found) => best = Some(found),
            None if root.join(&at).is_dir() => {}
            None => break,
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(code: &str, evidence: &str) -> bool {
        names(&[&Source::parse(code)], evidence, false)
    }

    #[test]
    fn only_code_names_a_file() {
        let evidence = "data/measured/fire.json";
        assert!(named(r#"open("../measured/fire.json")"#, evidence));
        assert!(named(r##"open(r#"../measured/fire.json"#)"##, evidence));
        assert!(named(r#"let q = '"'; open("fire.json")"#, evidence));
        assert!(named(
            r#"fn f<'a>(x: &'a str) { open("fire.json") }"#,
            evidence
        ));
        for code in [
            r#"// open("fire.json")"#,
            r#"/// Compares with `fire.json`, "fire.json"."#,
            r#"/* a /* b */ "fire.json" */"#,
            r#"#[ignore = "writes [the] fire.json"] fn f() {}"#,
            r#"open("campfire.json")"#,
            r#"open("fire.jsonl")"#,
        ] {
            assert!(!named(code, evidence), "{code}");
        }
    }

    #[test]
    fn a_name_put_together_needs_the_folder_and_the_part() {
        let rows = |family: &str| {
            format!(
                r#"format!("{{}}/data/block_updates/{{family}}.json", root); rows("{family}");"#
            )
        };
        let evidence = "data/block_updates/stairs_blocks.json";
        assert!(named(&rows("stairs_blocks"), evidence));
        assert!(!named(&rows("stairs"), evidence), "a part of a word");
        assert!(!named(r#"rows("stairs_blocks")"#, evidence), "no folder");
        let packet = r#"format!("relay/guest/{guest:05}-UpdateAbilitiesPacket.bin")"#;
        assert!(named(
            packet,
            "protocol/relay/guest/01179-UpdateAbilitiesPacket.bin"
        ));
        assert!(!named(
            packet,
            "protocol/relay/host/01179-UpdateAbilitiesPacket.bin"
        ));
        assert!(!named(
            packet,
            "protocol/relay/guest/01179-SetTimePacket.bin"
        ));
        let listed = r#"read_dir("game/testdata"); name.starts_with("bds-placements")"#;
        assert!(named(listed, "game/testdata/bds-placements-coral.json"));
        assert!(!named(listed, "game/testdata/pvp-race.jsonl"));
    }

    #[test]
    fn a_folder_is_named_with_its_parent() {
        let source = Source::parse(r#"join("../data/measured/block_drops")"#);
        assert!(names(&[&source], "crates/data/measured/block_drops", true));
        assert!(!names(&[&source], "crates/other/block_drops", true));
    }

    #[test]
    fn a_module_the_test_uses_may_read_the_file() {
        let root = std::env::temp_dir().join(format!("parity-citation-{}", std::process::id()));
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        let reads = r#"pub fn load() { open("data/bds.json") }"#;
        write("crates/a/src/lib.rs", "");
        write("crates/a/src/exec/evidence.rs", reads);
        write("crates/a/src/exec/tests/mod.rs", reads);
        write(
            "crates/a/src/exec/give.rs",
            "mod tests { use crate::exec::evidence::load; }",
        );
        write(
            "crates/a/src/exec/clear.rs",
            "mod tests { use super::super::evidence; }",
        );
        write("crates/a/src/exec/tests/wind.rs", "use super::*;");
        write(
            "crates/a/src/exec/kill.rs",
            "// crate::exec::evidence::load\npub(super) fn f() {}",
        );
        let mut citations = Citations::default();
        let mut read = |file: &str, evidence: &str| {
            let tests = [format!("crates/a/src/exec/{file}::name")];
            citations.read(&root, &tests, evidence)
        };
        for file in ["give.rs", "clear.rs", "tests/wind.rs"] {
            assert!(read(file, "data/bds.json"), "{file}");
            assert!(!read(file, "data/other.json"), "{file}");
        }
        assert!(!read("kill.rs", "data/bds.json"), "a comment uses nothing");
        let _ = std::fs::remove_dir_all(root);
    }
}
