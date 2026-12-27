//! Read optional schema metadata as data. References never open additional files.
use super::*;

pub(super) fn schemas(root: Option<&Path>) -> Result<Documents> {
    let mut schemas = Documents::new();
    let Some(root) = root else { return Ok(schemas) };
    let server = root.join("metadata/json_schemas/server");
    let mut left = TOTAL_LIMIT;
    for family in ["entity", "spawn", "../client_server/common"] {
        let dir = server.join(family);
        if !dir.is_dir() {
            continue;
        }
        for version in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let version = version.map_err(|e| e.to_string())?.path();
            if !version.is_dir() || version.ends_with("beta") {
                continue;
            }
            for file in fs::read_dir(&version).map_err(|e| e.to_string())? {
                let path = file.map_err(|e| e.to_string())?.path();
                if path.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                let name = path
                    .strip_prefix(&server)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let Some(bytes) = read_optional(&path, FILE_LIMIT.min(left))? else {
                    continue;
                };
                left -= bytes.len() as u64;
                let doc = unastar_packs::json::parse(&name, &bytes).map_err(|e| e.to_string())?;
                schemas.insert(name, doc);
            }
        }
    }
    Ok(schemas)
}

/// Register the compiled component vocabulary even on BDS installs without metadata.
pub(super) fn parser(schemas: &Documents) -> Result<ActorParser<'static>> {
    let mut registries = registries(schemas).map(|(_, v)| Ok(v.clone())).peekable();
    let mut parser = if registries.peek().is_none() {
        ActorParser::from_schema(
            FilterRegistry::vanilla(),
            serde_json::json!({
                "x-format-version":"1.26.50","properties":{},
                "entity_fields":["description","components","component_groups","events","upgrades"]
            }),
        )
    } else {
        ActorParser::from_schemas(FilterRegistry::vanilla(), registries)
    }
    .map_err(|e| e.to_string())?;
    for component in ActorComponent::ALL {
        parser.register_component(component.name());
    }
    let [a, b, c] = parser.schema_version();
    if let Some(doc) = schemas.get(&format!("entity/{a}.{b}.{c}/ActorDocument.json")) {
        parser
            .register_document_schema(doc.clone())
            .map_err(|e| e.to_string())?;
    }
    Ok(parser)
}

fn registries(schemas: &Documents) -> impl Iterator<Item = (&String, &Value)> {
    schemas
        .iter()
        .filter(|(name, _)| name.ends_with("/Entity component definitions.json"))
}

/// Follow a relative schema reference within the already bounded in-memory set.
fn resolve<'a>(
    schemas: &'a Documents,
    mut path: &'a str,
    mut value: &'a Value,
) -> Result<(&'a str, &'a Value)> {
    for _ in 0..32 {
        let Some(reference) = value["$ref"].as_str() else {
            return Ok((path, value));
        };
        let (file, ptr) = reference.split_once('#').unwrap_or((reference, ""));
        let mut pieces: Vec<&str> = path.split('/').collect();
        if !file.is_empty() {
            pieces.pop();
            for part in file.split('/') {
                match part {
                    "." => {}
                    ".." => {
                        if pieces.is_empty() {
                            pieces.push("..");
                        } else {
                            pieces.pop();
                        }
                    }
                    _ => pieces.push(part),
                }
            }
        }
        let name = pieces.join("/").replace("%20", " ");
        let Some((key, doc)) = schemas.get_key_value(&name) else {
            return Err(format!("{path}: missing schema {reference}"));
        };
        path = key;
        value = doc
            .pointer(&ptr.replace("%20", " "))
            .ok_or_else(|| format!("{path}: invalid pointer {ptr}"))?;
    }
    Err(format!("{path}: cyclic or deep schema reference"))
}

/// Choose the latest stable declaration of each component.
pub(super) fn defaults(schemas: &Documents) -> Result<BTreeMap<String, Documents>> {
    let mut rows = BTreeMap::new();
    let mut versions: Vec<_> = registries(schemas).collect();
    versions.sort_by_key(|(_, doc)| doc["x-format-version"].as_str().and_then(vanilla_version));
    for (path, doc) in versions {
        for (name, entry) in doc["properties"].as_object().into_iter().flatten() {
            let (path, body) = resolve(schemas, path, entry)?;
            let mut fields = Documents::new();
            for (key, field) in body["properties"].as_object().into_iter().flatten() {
                let source = if field.get("default").is_some() {
                    field
                } else {
                    resolve(schemas, path, field)?.1
                };
                if let Some(value) = source.get("default") {
                    fields.insert(key.clone(), value.clone());
                }
            }
            rows.insert(name.clone(), fields);
        }
    }
    Ok(rows)
}

fn vanilla_version(version: &str) -> Option<Vec<u32>> {
    version.split('.').map(|n| n.parse().ok()).collect()
}
