//! What the crate's sources say about the lists in `scope.rs`. They are read
//! because no server creates every resource: some exist only after a certain
//! block was used.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::{scope, travel};

/// A Rust source file without its comments, strings and unit tests.
struct Source {
    path: String,
    text: String,
}

/// The crate's sources that are part of the server.
fn sources() -> Vec<Source> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let test_only = |path: &str| {
        // Named for whose players it reads, not for a recording.
        !path.ends_with("/bds_players.rs")
            && path.split('/').any(|part| {
                part == "tests"
                    || part.ends_with("tests.rs")
                    || part.contains("bench")
                    || part.starts_with("bds_")
                    || part.contains("test_support")
                    || part == "evidence.rs"
            })
    };
    let mut folders: Vec<PathBuf> = vec![root.clone()];
    let mut sources = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let name = path.strip_prefix(&root).unwrap().to_string_lossy();
            let name = name.replace('\\', "/");
            if !name.ends_with(".rs") || test_only(&name) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap().replace('\r', "");
            let end = text.find("#[cfg(test)]\nmod tests {");
            sources.push(Source {
                path: name,
                text: code_only(&text[..end.unwrap_or(text.len())]),
            });
        }
    }
    sources
}

/// `text` without comments and the contents of strings.
fn code_only(text: &str) -> String {
    let mut code = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("//") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        } else if rest.starts_with("r#\"") {
            rest = rest[3..].split_once("\"#").map_or("", |(_, after)| after);
        } else if rest.starts_with("'\"'") {
            rest = &rest[3..];
        } else if c == '"' {
            let mut escaped = false;
            let end = rest[1..].find(|c: char| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            });
            rest = &rest[end.map_or(rest.len(), |at| at + 2)..];
        } else {
            code.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    code
}

/// The identifiers of `code`.
fn words(code: &str) -> impl Iterator<Item = &str> {
    code.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
}

/// A type `source` defines.
struct Definition<'a> {
    name: &'a str,
    source: &'a Source,
    /// What the definition says after the name: the types it is made of.
    body: String,
}

/// The structs, enums and type aliases of `source`.
fn definitions(source: &Source) -> Vec<Definition<'_>> {
    let mut found = Vec::new();
    for keyword in ["struct ", "enum ", "type "] {
        for (at, _) in source.text.match_indices(keyword) {
            let line = &source.text[..at];
            let line = &line[line.rfind('\n').map_or(0, |end| end + 1)..];
            // An alias in an `impl` names no type of its own.
            let defines = if keyword == "type " {
                line.is_empty() || line.starts_with("pub")
            } else {
                line.is_empty() || line.ends_with(char::is_whitespace)
            };
            let rest = &source.text[at + keyword.len()..];
            let name = words(rest).next().filter(|name| rest.starts_with(*name));
            let Some(name) = name.filter(|_| defines) else {
                continue;
            };
            let body = body(&rest[name.len()..]);
            found.push(Definition {
                name,
                source,
                body: if keyword == "enum " {
                    without_variant_names(body)
                } else {
                    body.to_owned()
                },
            });
        }
    }
    found
}

/// The definition at the start of `code`: up to its `;` or closing brace.
fn body(code: &str) -> &str {
    let mut depth = 0;
    for (at, c) in code.char_indices() {
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && matches!(c, ';' | '}') {
            return &code[..at];
        }
    }
    code
}

/// The `body` of an enum without the names of its variants, which name no
/// type.
fn without_variant_names(body: &str) -> String {
    let mut kept = String::new();
    let mut depth = 0;
    // Where a variant may begin, and inside its name.
    let (mut begins, mut naming) = (false, false);
    for c in body.chars() {
        let word = c.is_alphanumeric() || c == '_';
        if word && (naming || (begins && depth == 1)) {
            (begins, naming) = (false, true);
            continue;
        }
        naming = false;
        match c {
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ => {}
        }
        begins |= depth == 1 && matches!(c, '{' | ',');
        kept.push(c);
    }
    kept
}

/// The types a definition's `body` names: its words, but for the associated
/// types it binds (`Output` of `Future<Output = u8>`).
fn types(body: &str) -> impl Iterator<Item = &str> {
    words(body).filter(|word| {
        let end = word.as_ptr() as usize - body.as_ptr() as usize + word.len();
        !body[end..].trim_start().starts_with("= ")
    })
}

/// The definition `name` means in `from`: that file's own, else the only one
/// there is, else the one of the module `from` imports the name from. `None`
/// for what this crate does not define.
///
/// # Panics
/// When it could be more than one.
fn meant<'a>(
    defined: &'a HashMap<&str, Vec<Definition<'a>>>,
    name: &str,
    from: &Source,
) -> Option<&'a Definition<'a>> {
    let named = defined.get(name)?;
    let own = named.iter().find(|one| one.source.path == from.path);
    if own.is_some() || named.len() == 1 {
        return own.or(named.first());
    }
    let mut imports = from
        .text
        .split(';')
        .filter_map(|statement| Some(statement.rsplit_once("use ")?.1))
        .filter(|path| words(path).any(|word| word == name));
    let ambiguous = || -> ! {
        let paths: Vec<_> = named.iter().map(|one| &one.source.path).collect();
        panic!("{}: which `{name}` is meant, of {paths:?}?", from.path)
    };
    let Some(import) = imports.next() else {
        ambiguous();
    };
    let path: Vec<&str> = words(import).collect();
    if !matches!(path[0], "crate" | "super" | "self") {
        return None;
    }
    let mut imported = named.iter().filter(|one| {
        let module = one.source.path.trim_end_matches(".rs");
        module.split('/').any(|part| path.contains(&part))
    });
    match (imported.next(), imported.next()) {
        (Some(one), None) => Some(one),
        _ => ambiguous(),
    }
}

/// The names of the types `source` derives or implements `kind` for, without
/// the ones a macro names.
fn types_of_kind(source: &Source, kind: &str) -> Vec<String> {
    let mut found = Vec::new();
    for (at, _) in source.text.match_indices("#[derive(") {
        let rest = &source.text[at..];
        let (derives, item) = rest.split_once(")]").expect("a derive ends");
        if !words(derives).any(|word| word == kind) {
            continue;
        }
        let mut words = words(item);
        words
            .by_ref()
            .find(|word| matches!(*word, "struct" | "enum"))
            .expect("a derive is on a type");
        let name = words.next();
        let name = name.filter(|name| name.starts_with(char::is_uppercase));
        found.extend(name.map(str::to_owned));
    }
    for after in source.text.split(&format!(" {kind} for ")).skip(1) {
        found.extend(words(after).next().map(str::to_owned));
    }
    found
}

/// A resource is the server's or a dimension's: `scope.rs` says which, for
/// every one the crate has. Forgetting one would give each dimension its own
/// without anybody having decided that.
#[test]
fn every_resource_has_a_scope() {
    let mut defined: BTreeMap<String, String> = BTreeMap::new();
    for source in sources() {
        for name in types_of_kind(&source, "Resource") {
            defined.insert(name, source.path.clone());
        }
    }
    assert!(defined.len() > 100, "the sources are read: {defined:?}");
    let mut listed = BTreeSet::new();
    for name in scope::SERVER_WIDE.iter().chain(scope::PER_DIMENSION) {
        assert!(listed.insert(*name), "`{name}` is listed twice");
        assert!(defined.contains_key(*name), "`{name}` is no resource");
    }
    let unlisted: Vec<_> = defined
        .iter()
        .filter(|(name, _)| !listed.contains(name.as_str()))
        .collect();
    assert!(
        unlisted.is_empty(),
        "say in dimension/scope.rs whether these are the server's or a dimension's: {unlisted:?}"
    );
}

/// A player that changes dimension is taken apart component by component. Each
/// one the crate defines goes along, stays, or is none a player has when it
/// leaves: somebody decided which, before a player meets it.
#[test]
fn every_component_has_a_place_in_a_journey() {
    let mut defined = BTreeMap::new();
    for source in sources() {
        for name in types_of_kind(&source, "Component") {
            defined.insert(name, source.path.clone());
        }
    }
    let never = include_str!("travel/not_a_players.txt")
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let mut listed = BTreeSet::new();
    let lists = travel::CARRIED.iter().chain(travel::LEFT_BEHIND);
    for name in lists.copied().chain(never) {
        assert!(listed.insert(name), "`{name}` is listed twice");
        assert!(defined.contains_key(name), "`{name}` is no component");
    }
    defined.retain(|name, _| !listed.contains(name.as_str()));
    assert!(
        defined.is_empty(),
        "say in dimension/travel/player.rs what becomes of these when a player changes \
         dimension, or in travel/not_a_players.txt that no player has them: {defined:?}"
    );
}

/// An `Entity` names nothing outside its world, so what goes from world to
/// world holds none, however deep: an [`ActorRef`](super::ActorRef) says which
/// world it means.
#[test]
fn server_wide_state_holds_no_bare_entity() {
    let sources = sources();
    let mut defined: HashMap<&str, Vec<Definition<'_>>> = HashMap::new();
    for definition in sources.iter().flat_map(definitions) {
        defined.entry(definition.name).or_default().push(definition);
    }
    for resource in scope::SERVER_WIDE {
        let mut open: Vec<&Definition<'_>> = defined[resource].iter().collect();
        let mut seen = BTreeSet::new();
        while let Some(definition) = open.pop() {
            let path = definition.source.path.as_str();
            if !seen.insert((path, definition.name)) {
                continue;
            }
            for word in types(&definition.body) {
                assert_ne!(
                    word, "Entity",
                    "`{resource}` holds an entity in {path}, `{}`",
                    definition.name
                );
                if word != "ActorRef" {
                    open.extend(meant(&defined, word, definition.source));
                }
            }
        }
    }
}

#[test]
fn the_sources_are_read_as_rust_means_them() {
    let source = Source {
        path: "a.rs".into(),
        text: code_only(
            "// struct No;\npub struct One(Two, [Three; 2]);\n\
             enum Two { #[error(\"a, {\")] Entity(Four), Held, Five { of: Six } }\n\
             type Three = Vec<Entity>;\ntype Four = Box<dyn Eight<Output = Nine>>;\nimpl X { type Err = Seven; }\n",
        ),
    };
    let made_of = |one: &Definition<'_>| {
        let named: Vec<&str> = types(&one.body).collect();
        format!("{}: {}", one.name, named.join(" "))
    };
    let found: Vec<String> = definitions(&source).iter().map(made_of).collect();
    assert_eq!(
        found,
        [
            "One: Two Three 2",
            "Two: error Four of Six",
            "Three: Vec Entity",
            "Four: Box dyn Eight Nine"
        ]
    );
}
