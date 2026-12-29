//! Typed actor component bodies generated from the pinned stable entity
//! schemas (D2). Component identities and bodies are Rust types, not strings
//! looked up at runtime.
//!
//! Phases:
//! 1. **Select**: the registry names come from the actor parser registry
//!    (stable schemas plus the legacy form); each name's body schema is the one
//!    listed by the highest stable registry version
//!    ([`component_defaults::select`], the same choice as the defaults table).
//! 2. **Lower**: schema nodes become an IR of named types.
//!    - Definitions reached through `$ref` are deduplicated by (file, pointer)
//!      and named after the file stem (`minecraft_` stripped, UpperCamelCase);
//!      a component's own file is named after the component.
//!    - Inline objects, string enums and `oneOf`/`anyOf` unions are named
//!      `<Parent><Field>` (`<Parent><Field>Item` for array items).
//!    - The `Filter Group`/`Filter Test`/`Filter Group Map` definitions lower to
//!      the hand-written `FilterJson` alias: the runtime parses filters with
//!      `unastar_rules`. A filter field is always `Option<FilterJson>`; its
//!      published default is an all-null group, i.e. no filter.
//!    - Primitive types follow `type` + `x-underlying-type`; arrays with equal
//!      `minItems`/`maxItems` become fixed-size arrays. List fields also
//!      accept a single element (`actor_components::de::one_or_many`).
//!    - `FloatRange`/`IntRange` are lowered but implemented by hand
//!      ([`EXTERNAL_FILES`]).
//!    - Fields an older pinned schema published but the selected one dropped,
//!      and the few vanilla fields only the legacy forms document
//!      ([`FORM_ONLY_FIELDS`]), are appended as optional legacy fields.
//! 3. Emit structural bindings. Defaults are looked up in runtime metadata.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use proc_macro2::{Ident, Literal, Span, TokenStream};
use quote::{format_ident, quote};
use serde_json::Value;

use crate::component_defaults::{self, Schemas};

/// Schema files whose nodes are filters, kept as `FilterJson`.
const FILTER_FILES: [&str; 3] = [
    "Filter Group.json",
    "Filter Test.json",
    "Filter Group Map.json",
];

/// Shared definitions whose file stems make poor Rust names.
const RENAMED_FILES: [(&str, &str); 2] = [
    ("Expression Node.json", "MolangValue"),
    (
        "Molang expression (object representation).json",
        "MolangExpressionObject",
    ),
];

/// Range definitions the engine reads leniently: besides the published
/// `{"min", "max"}` object, vanilla writes a bare number, `[min, max]` and
/// `{"range_min", "range_max"}` (`behavior.ranged_attack.attack_interval`
/// 3.5, `behavior.place_block.xz_range` 0, `behavior.celebrate.jump_interval`).
/// They are lowered for default literals but implemented by hand in
/// `actor_components::range` with the same field names.
const EXTERNAL_FILES: [&str; 2] = ["FloatRange.json", "IntRange.json"];

/// Fields vanilla definitions author that no pinned schema version publishes.
/// They are documented only by the legacy Mojang Creator forms
/// (`data/upstream/mojang/entity_forms/<component>.form.json`, whose field
/// description becomes the doc comment); the type follows the form `dataType`
/// and the vanilla values.
const FORM_ONLY_FIELDS: [(&str, &str, &str); 8] = [
    ("minecraft:addrider", "entity_type", "string"),
    ("minecraft:addrider", "spawn_event", "string"),
    ("minecraft:behavior.leap_at_target", "target_dist", "number"),
    (
        "minecraft:behavior.random_fly",
        "avoid_damage_blocks",
        "boolean",
    ),
    ("minecraft:behavior.random_fly", "y_offset", "number"),
    (
        "minecraft:behavior.random_look_around",
        "look_distance",
        "number",
    ),
    (
        "minecraft:behavior.ranged_attack",
        "attack_interval_max",
        "number",
    ),
    (
        "minecraft:behavior.ranged_attack",
        "attack_interval_min",
        "number",
    ),
];

/// Components whose schema Mojang published after their body was written by hand
/// in `actor_components::{dynamic, mounts, taming}` (most in 1.26.60 and 1.26.70).
/// The hand-written body stays: it also reads the forms older documents use, and
/// the server is written against it. Their defaults are the
/// published ones (compared by hand for 1.26.70).
const HAND_WRITTEN: [&str; 30] = [
    "AnnotationBreakDoor",
    "Attack",
    "BehaviorFloatTempt",
    "BehaviorPanic",
    "BehaviorSendEvent",
    "BehaviorTempt",
    "Buoyant",
    "DashAction",
    "EconomyTradeTable",
    "Healable",
    "Inventory",
    "MovementAmphibious",
    "MovementBasic",
    "MovementFly",
    "MovementGeneric",
    "MovementGlide",
    "MovementHover",
    "MovementJump",
    "MovementSkip",
    "MovementSway",
    "PushableByBlock",
    "RailMovement",
    "Rideable",
    "Shareables",
    "SpellEffects",
    "Strength",
    "Teleport",
    "Timer",
    "Trail",
    "Transformation",
];

pub fn write(files: &[PathBuf], forms: &Path, registry: &BTreeSet<String>, out: &Path) {
    let mut schemas = Schemas::new();
    let selected = component_defaults::select(files, &mut schemas);
    let mut extra = legacy_fields(files, &selected, &mut schemas);
    for (component, field, ty) in FORM_ONLY_FIELDS {
        let form = forms.join(format!("{}.form.json", component.replace([':', '.'], "_")));
        let form = component_defaults::load(&form, &mut schemas);
        assert!(
            form["fields"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == field)
        );
        let mut node = serde_json::json!({ "type": ty });
        if ty == "number" {
            node["x-underlying-type"] = "float".into();
        }
        let fields = extra.entry(component.to_owned()).or_default();
        assert!(
            !fields.iter().any(|known| known.json == field),
            "{component}.{field} is published by a pinned schema; drop it from FORM_ONLY_FIELDS"
        );
        fields.push(ExtraField {
            json: field.to_owned(),
            path: forms.to_owned(),
            node,
        });
    }
    let mut lower = Lower {
        schemas: &mut schemas,
        types: Vec::new(),
        by_key: BTreeMap::new(),
        names: BTreeSet::new(),
        holes: Vec::new(),
        extra: BTreeMap::new(),
    };
    // Declare every component type first so a nested reference to another
    // component's schema file resolves to that component's type.
    let mut components = Vec::new();
    for (name, (registry_path, entry)) in &selected {
        assert!(
            registry.contains(name),
            "{name} has a stable schema but is missing from the actor parser registry"
        );
        let Some(reference) = entry.get("$ref") else {
            continue;
        };
        if HAND_WRITTEN.contains(&component_type_name(name).as_str()) {
            extra.remove(name);
            continue;
        }
        let resolved = component_defaults::resolve(
            registry_path,
            serde_json::json!({ "$ref": reference }),
            lower.schemas,
        );
        let id = lower.declare(component_type_name(name));
        let key = (resolved.path.clone(), resolved.pointer.clone());
        assert!(
            lower.by_key.insert(key, id).is_none(),
            "{name} shares its body schema with another component"
        );
        if let Some(fields) = extra.remove(name) {
            lower.extra.insert(id, fields);
        }
        components.push((name.clone(), id, resolved));
    }
    assert!(
        extra.is_empty(),
        "extra fields for components without a generated body: {:?}",
        extra.keys().collect::<Vec<_>>()
    );
    for (_, id, resolved) in &components {
        lower.define(*id, &resolved.path, &resolved.schema);
    }
    lower.alias_enum_defaults();
    assert!(
        lower.extra.is_empty(),
        "extra fields for non-object component schemas"
    );

    let emit = Emit {
        types: &lower.types,
    };
    let body_items = emit.body_items(&components);
    let component_enum = component_enum(registry);
    let dispatch = components.iter().map(|(_, id, _)| {
        let ty = format_ident!("{}", lower.types[*id].name);
        quote!(ActorComponent::#ty => crate::actor_components::decode::<body::#ty>(body).map(|_| ()),)
    });
    let external = EXTERNAL_FILES.map(|file| format_ident!("{}", shared_type_name(file, "")));
    let tokens = quote! {
        #component_enum

        pub mod body {
            use crate::actor_components::{ActorComponent, ComponentBody, FilterJson};
            pub use crate::actor_components::range::{#(#external),*};
            use serde::Deserialize;

            #body_items
        }

        /// `None` when the component has no generated body.
        pub(super) fn decode_generated(
            component: ActorComponent,
            body: &serde_json::Value,
        ) -> Option<Result<(), String>> {
            let decoded = match component {
                #(#dispatch)*
                _ => return None,
            };
            Some(decoded)
        }
    };
    let file = syn::parse2::<syn::File>(tokens).expect("generated actor components parse");
    let mut source = format!(
        "// @generated by crates/unastar-data/build/actor_components.rs from the pinned\n\
         // stable entity schemas. Do not edit.\n\
         // {} registered components, {} generated component bodies, {} generated types\n\
         // (plus the hand-written ranges {}).\n\
         // Untyped schema nodes lowered to serde_json::Value: {}\n",
        registry.len(),
        components.len(),
        lower
            .types
            .iter()
            .filter(|definition| !definition.external)
            .count(),
        EXTERNAL_FILES
            .map(|file| shared_type_name(file, ""))
            .join(", "),
        lower.holes.len(),
    );
    for hole in &lower.holes {
        source.push_str(&format!("//   - {hole}\n"));
    }
    source.push('\n');
    source.push_str(&prettyplease::unparse(&file));
    std::fs::write(out.join("actor_components.rs"), source).expect("writing actor components");
}

/// A field outside the selected schema: dropped by the selected version but
/// published by an older pinned one (older-format definitions may still use
/// it), or documented only by a legacy form.
struct ExtraField {
    json: String,
    /// Base for resolving `$ref`s inside `node`.
    path: PathBuf,
    node: Value,
}

/// Fields published by an older pinned schema of a component but absent from
/// its selected (highest) schema. The newest version publishing a field wins.
fn legacy_fields(
    files: &[PathBuf],
    selected: &BTreeMap<String, (PathBuf, Value)>,
    schemas: &mut Schemas,
) -> BTreeMap<String, Vec<ExtraField>> {
    let mut registries: Vec<_> = files
        .iter()
        .map(|path| {
            let registry = component_defaults::load(path, schemas);
            let version = component_defaults::version(
                registry["x-format-version"]
                    .as_str()
                    .expect("schema version"),
            );
            (version, path.clone(), registry)
        })
        .collect();
    registries.sort_by_key(|registry| std::cmp::Reverse(registry.0));
    let mut extra = BTreeMap::<String, Vec<ExtraField>>::new();
    for (name, (selected_path, entry)) in selected {
        let Some(reference) = entry.get("$ref") else {
            continue;
        };
        let current = component_defaults::resolve(
            selected_path,
            serde_json::json!({ "$ref": reference }),
            schemas,
        );
        let mut known: BTreeSet<String> = current
            .schema
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(field, _)| field.clone())
            .collect();
        for (_, registry_path, registry) in &registries {
            let Some(reference) = registry["properties"][name].get("$ref") else {
                continue;
            };
            let older = component_defaults::resolve(
                registry_path,
                serde_json::json!({ "$ref": reference }),
                schemas,
            );
            let Some(properties) = older.schema.get("properties").and_then(Value::as_object) else {
                continue;
            };
            for (field, node) in properties {
                if known.insert(field.clone()) {
                    extra.entry(name.clone()).or_default().push(ExtraField {
                        json: field.clone(),
                        path: older.path.clone(),
                        node: node.clone(),
                    });
                }
            }
        }
    }
    extra
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Int {
    I16,
    U8,
    U32,
    I32,
    /// `uint64` fields lower to `i64`: the one published `uint64` default
    /// (`world_age_filter.max`) is `-1`, the engine's all-ones "no bound",
    /// which a `u64` literal cannot spell.
    I64,
}

impl Int {
    fn of(node: &Value) -> Self {
        match node.get("x-underlying-type").and_then(Value::as_str) {
            None | Some("int32") => Self::I32,
            Some("int16") => Self::I16,
            Some("uint8") => Self::U8,
            Some("uint32") => Self::U32,
            Some("uint64") => Self::I64,
            Some(other) => panic!("unsupported integer x-underlying-type {other}"),
        }
    }

    fn tokens(self) -> TokenStream {
        match self {
            Self::I16 => quote!(i16),
            Self::U8 => quote!(u8),
            Self::U32 => quote!(u32),
            Self::I32 => quote!(i32),
            Self::I64 => quote!(i64),
        }
    }
}

#[derive(Clone, PartialEq)]
enum Ty {
    Bool,
    Int(Int),
    F32,
    String,
    Vec(Box<Ty>),
    Array(Box<Ty>, usize),
    Map(Box<Ty>),
    Named(usize),
    Filter,
    /// An untyped schema node (recorded in `Lower::holes`).
    Json,
}

struct TypeDef {
    name: String,
    kind: Kind,
    /// Implemented by hand ([`EXTERNAL_FILES`]); lowered only for literals.
    external: bool,
}

enum Kind {
    Pending,
    Struct(Vec<Field>),
    /// `#[serde(transparent)]` wrapper for a non-object definition.
    Newtype(Ty),
    /// String enum.
    Enum(Vec<EnumVariant>),
    /// `#[serde(untagged)]` union: (variant ident, payload).
    Untagged(Vec<(String, Ty)>),
}

struct EnumVariant {
    ident: String,
    json: String,
    /// Extra accepted spellings (see `Lower::alias_enum_defaults`).
    aliases: Vec<String>,
}

impl EnumVariant {
    fn accepts(&self, value: &str) -> bool {
        self.json == value || self.aliases.iter().any(|alias| alias == value)
    }
}

struct Field {
    json: String,
    ident: Ident,
    ty: Ty,
    presence: Presence,
    location: String,
}

enum Presence {
    Required,
    Optional,
    Default(Value),
}

/// Body items generated from another schema family with the conventions of
/// the actor component bodies (see the module docs): `root` and every
/// definition it references lower to closed serde types, filters stay
/// `FilterJson`, published defaults become checked default functions. The
/// emitted items expect `Deserialize`, `FilterJson` and
/// `crate::actor_components::de` in scope, like the component `body` module.
pub(crate) struct SchemaItems {
    pub tokens: TokenStream,
    /// Generated type count.
    pub types: usize,
    /// Untyped schema nodes lowered to `serde_json::Value`.
    pub holes: Vec<String>,
}

pub(crate) fn schema_items(root: &Path) -> SchemaItems {
    let mut schemas = Schemas::new();
    let mut lower = Lower {
        schemas: &mut schemas,
        types: Vec::new(),
        by_key: BTreeMap::new(),
        names: BTreeSet::new(),
        holes: Vec::new(),
        extra: BTreeMap::new(),
    };
    let reference = file_name(root).replace(' ', "%20");
    lower.lower(root, &serde_json::json!({ "$ref": reference }), "");
    lower.alias_enum_defaults();
    let tokens = Emit {
        types: &lower.types,
    }
    .body_items(&[]);
    SchemaItems {
        tokens,
        types: lower.types.len(),
        holes: lower.holes,
    }
}

struct Lower<'a> {
    schemas: &'a mut Schemas,
    types: Vec<TypeDef>,
    by_key: BTreeMap<(PathBuf, String), usize>,
    names: BTreeSet<String>,
    holes: Vec<String>,
    /// Component type id → fields appended after its selected schema's.
    extra: BTreeMap<usize, Vec<ExtraField>>,
}

impl Lower<'_> {
    fn declare(&mut self, name: String) -> usize {
        assert!(
            self.names.insert(name.clone()),
            "two generated actor component types are named {name}"
        );
        self.types.push(TypeDef {
            name,
            kind: Kind::Pending,
            external: false,
        });
        self.types.len() - 1
    }

    fn lower(&mut self, path: &Path, node: &Value, hint: &str) -> Ty {
        if let Some(reference) = node.get("$ref") {
            let resolved = component_defaults::resolve(
                path,
                serde_json::json!({ "$ref": reference }),
                self.schemas,
            );
            let file = file_name(&resolved.path);
            if FILTER_FILES.contains(&file) {
                return Ty::Filter;
            }
            let key = (resolved.path.clone(), resolved.pointer.clone());
            if let Some(&id) = self.by_key.get(&key) {
                return Ty::Named(id);
            }
            if !needs_name(&resolved.schema) {
                return self.lower(&resolved.path, &resolved.schema, hint);
            }
            let id = self.declare(shared_type_name(file, &resolved.pointer));
            self.types[id].external = EXTERNAL_FILES.contains(&file);
            self.by_key.insert(key, id);
            self.define(id, &resolved.path, &resolved.schema);
            return Ty::Named(id);
        }
        if needs_name(node) {
            let id = self.declare(hint.to_owned());
            self.define(id, path, node);
            return Ty::Named(id);
        }
        match node.get("type").and_then(Value::as_str) {
            Some("boolean") => Ty::Bool,
            Some("integer") => Ty::Int(Int::of(node)),
            Some("number") => Ty::F32,
            Some("string") => Ty::String,
            Some("array") => {
                let Some(items) = node.get("items") else {
                    self.holes.push(format!("{hint} (array without items)"));
                    return Ty::Vec(Box::new(Ty::Json));
                };
                let item = Box::new(self.lower(path, items, &format!("{hint}Item")));
                let min = node.get("minItems").and_then(Value::as_u64);
                let max = node.get("maxItems").and_then(Value::as_u64);
                match (min, max) {
                    (Some(min), Some(max)) if min == max => {
                        Ty::Array(item, usize::try_from(min).expect("array length"))
                    }
                    _ => Ty::Vec(item),
                }
            }
            Some("object") => {
                let values = node
                    .get("additionalProperties")
                    .filter(|values| values.is_object())
                    .expect("needs_name covers objects without additionalProperties");
                Ty::Map(Box::new(self.lower(path, values, &format!("{hint}Value"))))
            }
            _ => {
                self.holes.push(format!("{hint} (untyped)"));
                Ty::Json
            }
        }
    }

    fn define(&mut self, id: usize, path: &Path, node: &Value) {
        let name = self.types[id].name.clone();
        let kind = if let Some(variants) = node
            .get("oneOf")
            .or_else(|| node.get("anyOf"))
            .and_then(Value::as_array)
        {
            let mut lowered = Vec::<Ty>::new();
            for (index, variant) in variants.iter().enumerate() {
                let inline_object = variant.get("$ref").is_none()
                    && variant.get("type").and_then(Value::as_str) == Some("object")
                    && variant.get("properties").is_some();
                let hint = if inline_object {
                    format!("{name}Object")
                } else {
                    format!("{name}Variant{index}")
                };
                let ty = self.lower(path, variant, &hint);
                if !lowered.contains(&ty) {
                    lowered.push(ty);
                }
            }
            if lowered.len() == 1 {
                Kind::Newtype(lowered.pop().expect("one variant"))
            } else {
                let mut used = BTreeSet::new();
                Kind::Untagged(
                    lowered
                        .into_iter()
                        .map(|ty| (unique(&mut used, self.variant_label(&ty)), ty))
                        .collect(),
                )
            }
        } else if let Some(values) = node.get("enum").and_then(Value::as_array) {
            let mut used = BTreeSet::new();
            Kind::Enum(
                values
                    .iter()
                    .map(|value| {
                        let value = value
                            .as_str()
                            .unwrap_or_else(|| panic!("{name}: non-string enum value {value}"));
                        EnumVariant {
                            ident: unique(&mut used, variant_ident(value)),
                            json: value.to_owned(),
                            aliases: Vec::new(),
                        }
                    })
                    .collect(),
            )
        } else if node.get("type").and_then(Value::as_str) == Some("object") {
            let required: BTreeSet<&str> = node
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|field| field.as_str().expect("required field name"))
                .collect();
            let mut fields = Vec::new();
            let mut idents = BTreeSet::new();
            let properties = node.get("properties").and_then(Value::as_object);
            let mut properties: Vec<_> = properties
                .into_iter()
                .flatten()
                .map(|(json, property)| (json.clone(), path.to_owned(), property.clone(), false))
                .collect();
            properties.sort_by(|a, b| a.0.cmp(&b.0));
            let mut extra: Vec<_> = self
                .extra
                .remove(&id)
                .into_iter()
                .flatten()
                .map(|field| (field.json, field.path, field.node, true))
                .collect();
            extra.sort_by(|a, b| a.0.cmp(&b.0));
            properties.extend(extra);
            for (json, path, property, legacy) in properties {
                let stem = json.strip_prefix("minecraft:").unwrap_or(&json);
                let ty = self.lower(&path, &property, &format!("{name}{}", camel(stem)));
                let resolved = component_defaults::resolve(&path, property.clone(), self.schemas);
                let annotations = resolved.schema;
                // Legacy fields stay optional: absence must stay observable.
                let presence = if ty == Ty::Filter || legacy {
                    Presence::Optional
                } else if required.contains(json.as_str()) {
                    Presence::Required
                } else {
                    match annotations.get("default") {
                        Some(value) if !value.is_null() => Presence::Default(value.clone()),
                        _ => Presence::Optional,
                    }
                };
                let ident = field_ident(&json);
                assert!(
                    idents.insert(ident.to_string()),
                    "{name}: two fields map to {ident}"
                );
                let location = if let Presence::Default(_) = presence {
                    let (file, pointer) = if property.get("default").is_some() {
                        let source = component_defaults::load(&path, self.schemas);
                        let pointer = field_pointer(&source, &json, &property)
                            .unwrap_or_else(|| panic!("missing field {name}.{json}"));
                        (&path, pointer)
                    } else {
                        (&resolved.path, resolved.pointer)
                    };
                    let relative = file.components().rev().take(3).collect::<Vec<_>>();
                    let path: PathBuf = relative.into_iter().rev().collect();
                    format!("{}#{pointer}/default", path.display()).replace('\\', "/")
                } else {
                    String::new()
                };
                fields.push(Field {
                    json,
                    ident,
                    ty,
                    location,
                    presence,
                });
            }
            Kind::Struct(fields)
        } else {
            let ty = self.lower(path, node, &format!("{name}Value"));
            Kind::Newtype(ty)
        };
        let definition = &mut self.types[id];
        definition.kind = kind;
    }

    /// Some schemas publish a default whose spelling differs in case from the
    /// enum it belongs to (`liquid_material_type` lists `Any`, the move_to_liquid
    /// default is `any`). The engine accepts its own default, so that spelling
    /// becomes a serde alias of the matching variant.
    fn alias_enum_defaults(&mut self) {
        let mut aliases = Vec::new();
        for definition in &self.types {
            let Kind::Struct(fields) = &definition.kind else {
                continue;
            };
            for field in fields {
                let (Ty::Named(id), Presence::Default(Value::String(value))) =
                    (&field.ty, &field.presence)
                else {
                    continue;
                };
                let Kind::Enum(variants) = &self.types[*id].kind else {
                    continue;
                };
                if variants.iter().any(|variant| variant.accepts(value)) {
                    continue;
                }
                let index = variants
                    .iter()
                    .position(|variant| variant.json.eq_ignore_ascii_case(value))
                    .unwrap_or_else(|| {
                        panic!(
                            "{}.{}: default {value:?} is not a {} value",
                            definition.name, field.json, self.types[*id].name
                        )
                    });
                aliases.push((*id, index, value.clone()));
            }
        }
        for (id, index, alias) in aliases {
            let Kind::Enum(variants) = &mut self.types[id].kind else {
                unreachable!("collected from an enum");
            };
            variants[index].aliases.push(alias);
        }
    }

    fn variant_label(&self, ty: &Ty) -> String {
        match ty {
            Ty::Bool => "Bool".into(),
            Ty::Int(_) => "Int".into(),
            Ty::F32 => "Float".into(),
            Ty::String => "String".into(),
            Ty::Vec(_) => "List".into(),
            Ty::Array(_, _) => "Array".into(),
            Ty::Map(_) => "Map".into(),
            Ty::Named(id) => self.types[*id].name.clone(),
            Ty::Filter => "Filter".into(),
            Ty::Json => "Json".into(),
        }
    }
}

/// Whether a (non-reference) node lowers to its own named Rust type.
fn needs_name(node: &Value) -> bool {
    node.get("oneOf").is_some()
        || node.get("anyOf").is_some()
        || node.get("enum").is_some()
        || (node.get("type").and_then(Value::as_str) == Some("object")
            && (node.get("properties").is_some()
                || !node
                    .get("additionalProperties")
                    .is_some_and(Value::is_object)))
}

/// JSON pointer to an inline default in the schema that declares the field.
fn field_pointer(node: &Value, name: &str, field: &Value) -> Option<String> {
    if node.get("properties").and_then(|p| p.get(name)) == Some(field) {
        return Some(format!("/properties/{name}"));
    }
    match node {
        Value::Object(map) => map.iter().find_map(|(key, child)| {
            field_pointer(child, name, field).map(|rest| format!("/{key}{rest}"))
        }),
        Value::Array(list) => list.iter().enumerate().find_map(|(i, child)| {
            field_pointer(child, name, field).map(|rest| format!("/{i}{rest}"))
        }),
        _ => None,
    }
}

struct Emit<'a> {
    types: &'a [TypeDef],
}

impl Emit<'_> {
    fn body_items(
        &self,
        components: &[(String, usize, component_defaults::Resolved)],
    ) -> TokenStream {
        let mut items = TokenStream::new();
        let mut default_fns = TokenStream::new();
        let mut default_names = BTreeSet::new();
        for (id, definition) in self
            .types
            .iter()
            .enumerate()
            .filter(|(_, definition)| !definition.external)
        {
            let component = components.iter().find(|(_, body, _)| *body == id);
            let name = format_ident!("{}", definition.name);
            let item = match &definition.kind {
                Kind::Pending => panic!("{} was declared but never defined", definition.name),
                Kind::Struct(fields) => {
                    let fields = fields.iter().map(|field| {
                        let ident = &field.ident;
                        let ty = self.ty(&field.ty);
                        let unraw = ident.to_string();
                        let unraw = unraw.trim_start_matches("r#");
                        let rename = (unraw != field.json).then(|| {
                            let json = &field.json;
                            quote!(#[serde(rename = #json)])
                        });
                        // Bedrock's loader accepts a single element where a
                        // list is declared (vanilla `interact.interactions`
                        // object, `play_sounds` string).
                        let list = matches!(field.ty, Ty::Vec(_));
                        let (ty, default) = match &field.presence {
                            Presence::Required => {
                                let with = list.then(
                                    || quote!(#[serde(deserialize_with = "crate::actor_components::de::one_or_many")]),
                                );
                                (ty, with)
                            }
                            Presence::Optional => {
                                let with = list.then(
                                    || quote!(#[serde(default, deserialize_with = "crate::actor_components::de::optional_one_or_many")]),
                                );
                                (quote!(Option<#ty>), with)
                            }
                            Presence::Default(value) => {
                                let default = if trivial_default(&field.ty, value) {
                                    quote!(default)
                                } else {
                                    let function = default_fn(&definition.name, field);
                                    assert!(
                                        default_names.insert(function.to_string()),
                                        "duplicate default function {function}"
                                    );
                                    let path = function.to_string();
                                    // Top-level defaults survive schema file renames. Nested and legacy
                                    // fields have no component registry entry of their own.
                                    let location = match component {
                                        Some((name, _, body)) if body.schema["properties"].get(&field.json).is_some() => format!("{name}#{}", field.json),
                                        _ => field.location.clone(),
                                    };
                                    default_fns.extend(quote! {
                                        fn #function() -> #ty { crate::runtime::schema_default(#location) }
                                    });
                                    quote!(default = #path)
                                };
                                let with = list.then(
                                    || quote!(, deserialize_with = "crate::actor_components::de::one_or_many"),
                                );
                                (ty, Some(quote!(#[serde(#default #with)])))
                            }
                        };
                        quote! {
                            #rename
                            #default
                            pub #ident: #ty,
                        }
                    });
                    quote! {
                        #[derive(Debug, Clone, Default, PartialEq, Deserialize)]
                        #[serde(deny_unknown_fields)]
                        pub struct #name { #(#fields)* }
                    }
                }
                Kind::Newtype(ty) => {
                    let ty = self.ty(ty);
                    quote! {
                        #[derive(Debug, Clone, Default, PartialEq, Deserialize)]
                        #[serde(transparent)]
                        pub struct #name(pub #ty);
                    }
                }
                Kind::Enum(variants) => {
                    let variants = variants.iter().enumerate().map(|(index, variant)| {
                        let default = (index == 0).then(|| quote!(#[default]));
                        let ident = format_ident!("{}", variant.ident);
                        let json = &variant.json;
                        let aliases = &variant.aliases;
                        quote!(#default #[serde(rename = #json #(, alias = #aliases)*)] #ident,)
                    });
                    quote! {
                        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Deserialize)]
                        pub enum #name { #(#variants)* }
                    }
                }
                Kind::Untagged(variants) => {
                    let first = format_ident!(
                        "{}",
                        variants
                            .iter()
                            .find(|(_, ty)| matches!(ty, Ty::Vec(_)))
                            .unwrap_or(&variants[0])
                            .0
                    );
                    let variants = variants.iter().map(|(variant, ty)| {
                        let variant = format_ident!("{variant}");
                        let ty = self.ty(ty);
                        quote!(#variant(#ty),)
                    });
                    quote! {
                        #[derive(Debug, Clone, PartialEq, Deserialize)]
                        #[serde(untagged)]
                        pub enum #name { #(#variants)* }
                        impl Default for #name {
                            fn default() -> Self { Self::#first(Default::default()) }
                        }
                    }
                }
            };
            items.extend(item);
        }
        for (_, id, _) in components {
            let name = format_ident!("{}", self.types[*id].name);
            items.extend(quote! {
                impl ComponentBody for #name {
                    const COMPONENT: ActorComponent = ActorComponent::#name;
                }
            });
        }
        items.extend(default_fns);
        items
    }

    fn ty(&self, ty: &Ty) -> TokenStream {
        match ty {
            Ty::Bool => quote!(bool),
            Ty::Int(int) => int.tokens(),
            Ty::F32 => quote!(f32),
            Ty::String => quote!(String),
            Ty::Vec(item) => {
                let item = self.ty(item);
                quote!(Vec<#item>)
            }
            Ty::Array(item, len) => {
                let item = self.ty(item);
                let len = Literal::usize_unsuffixed(*len);
                quote!([#item; #len])
            }
            Ty::Map(value) => {
                let value = self.ty(value);
                quote!(std::collections::BTreeMap<String, #value>)
            }
            Ty::Named(id) => {
                let name = format_ident!("{}", self.types[*id].name);
                quote!(#name)
            }
            Ty::Filter => quote!(FilterJson),
            Ty::Json => quote!(serde_json::Value),
        }
    }
}

/// Whether the published default equals the Rust type's `Default`, so a plain
/// `#[serde(default)]` is exact.
fn trivial_default(ty: &Ty, value: &Value) -> bool {
    match ty {
        Ty::Bool => value == &Value::Bool(false),
        Ty::Int(_) => value.as_f64() == Some(0.0),
        Ty::F32 => value
            .as_f64()
            .is_some_and(|value| value == 0.0 && value.is_sign_positive()),
        Ty::String => value.as_str() == Some(""),
        Ty::Vec(_) => value.as_array().is_some_and(Vec::is_empty),
        Ty::Map(_) => value.as_object().is_some_and(serde_json::Map::is_empty),
        Ty::Array(_, _) | Ty::Named(_) | Ty::Filter | Ty::Json => false,
    }
}

fn component_enum(registry: &BTreeSet<String>) -> TokenStream {
    let variants: Vec<_> = registry
        .iter()
        .map(|name| format_ident!("{}", component_type_name(name)))
        .collect();
    let names = registry.iter();
    let from_names = registry.iter();
    quote! {
        /// Every actor component name in the pinned registry (stable schemas
        /// plus the legacy form), in name order.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum ActorComponent {
            #(#variants,)*
        }

        impl ActorComponent {
            pub const ALL: &'static [ActorComponent] = &[#(Self::#variants),*];

            /// The namespaced component name, e.g. `minecraft:behavior.random_stroll`.
            pub const fn name(self) -> &'static str {
                match self {
                    #(Self::#variants => #names,)*
                }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                Some(match name {
                    #(#from_names => Self::#variants,)*
                    _ => return None,
                })
            }
        }
    }
}

fn file_name(path: &Path) -> &str {
    path.file_name()
        .and_then(|name| name.to_str())
        .expect("UTF-8 schema file name")
}

/// `minecraft:behavior.random_stroll` → `BehaviorRandomStroll`.
fn component_type_name(name: &str) -> String {
    camel(
        name.strip_prefix("minecraft:")
            .unwrap_or_else(|| panic!("component {name} is not in the minecraft namespace")),
    )
}

fn shared_type_name(file: &str, pointer: &str) -> String {
    if let Some((_, name)) = RENAMED_FILES.iter().find(|(renamed, _)| *renamed == file) {
        assert!(
            pointer.is_empty(),
            "renamed schema {file} is referenced by pointer"
        );
        return (*name).to_owned();
    }
    let stem = file.strip_suffix(".json").expect("JSON schema file");
    let stem = stem.strip_prefix("minecraft_").unwrap_or(stem);
    format!("{}{}", camel(stem), camel(pointer))
}

/// UpperCamelCase over every non-alphanumeric boundary; apostrophes vanish
/// (`Goal's control flags` → `GoalsControlFlags`).
pub(crate) fn camel(source: &str) -> String {
    let mut result = String::new();
    for part in source
        .replace('\'', "")
        .split(|c: char| !c.is_ascii_alphanumeric())
    {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            result.push(first.to_ascii_uppercase());
            result.extend(chars);
        }
    }
    if result.starts_with(|c: char| c.is_ascii_digit()) {
        result.insert(0, 'V');
    }
    result
}

fn variant_ident(value: &str) -> String {
    match camel(value).as_str() {
        "" => "Empty".to_owned(),
        "Self" => "SelfValue".to_owned(),
        other => other.to_owned(),
    }
}

fn unique(used: &mut BTreeSet<String>, base: String) -> String {
    let mut candidate = base.clone();
    let mut index = 2;
    while !used.insert(candidate.clone()) {
        candidate = format!("{base}{index}");
        index += 1;
    }
    candidate
}

fn snake(source: &str) -> String {
    let mut result = String::new();
    let mut previous: Option<char> = None;
    for c in source.chars() {
        if c.is_ascii_uppercase() {
            if previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit()) {
                result.push('_');
            }
            result.push(c.to_ascii_lowercase());
        } else if c.is_ascii_alphanumeric() {
            result.push(c);
        } else if !result.ends_with('_') {
            result.push('_');
        }
        previous = Some(c);
    }
    let result = result.trim_matches('_').to_owned();
    if result.starts_with(|c: char| c.is_ascii_digit()) {
        format!("n{result}")
    } else {
        result
    }
}

fn field_ident(json: &str) -> Ident {
    const RAW: [&str; 47] = [
        "as", "break", "const", "continue", "else", "enum", "extern", "false", "fn", "for", "if",
        "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
        "static", "struct", "trait", "true", "type", "unsafe", "use", "where", "while", "async",
        "await", "dyn", "abstract", "become", "box", "do", "final", "macro", "override", "priv",
        "typeof", "unsized", "virtual", "yield", "try",
    ];
    // Spawn-rule conditions key their fields by namespaced component name
    // (`minecraft:herd` → `herd`).
    let ident = snake(json.strip_prefix("minecraft:").unwrap_or(json));
    assert!(
        !ident.is_empty(),
        "field {json:?} has no identifier characters"
    );
    if matches!(ident.as_str(), "self" | "super" | "crate" | "gen") {
        Ident::new(&format!("{ident}_"), Span::call_site())
    } else if RAW.contains(&ident.as_str()) {
        Ident::new_raw(&ident, Span::call_site())
    } else {
        Ident::new(&ident, Span::call_site())
    }
}

fn default_fn(type_name: &str, field: &Field) -> Ident {
    let field = field.ident.to_string();
    format_ident!(
        "default_{}_{}",
        snake(type_name),
        field.trim_start_matches("r#")
    )
}
