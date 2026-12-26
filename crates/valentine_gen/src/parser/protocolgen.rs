//! Frontend for protocolgen's canonical v2 manifest.

use super::ParseResult;
use super::protocolgen_corrections::{
    FIELD_CORRECTIONS, FieldCorrection, correction_for, ensure_all_applied,
};
use crate::ir::{Container, Field, Packet, Primitive, Type, UnionVariant};
use serde::Deserialize;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

#[derive(Debug)]
pub struct ParsedManifest {
    pub minecraft_version: String,
    pub protocol_version: i32,
    pub result: ParseResult,
}

/// Parses the manifest and adds the actor reference symbols at `symbols`,
/// which protocolgen's manifests since 1.26.60 no longer carry.
pub fn parse(path: &Path, symbols: &Path) -> Result<ParsedManifest, Box<dyn std::error::Error>> {
    let mut parsed = parse_manifest(File::open(path)?, FIELD_CORRECTIONS)?;
    add_reference_symbols(&mut parsed.result, File::open(symbols)?)?;
    Ok(parsed)
}

fn add_reference_symbols(
    result: &mut ParseResult,
    reader: impl Read,
) -> Result<(), Box<dyn std::error::Error>> {
    if !result.symbols.is_empty() {
        return Err(
            "the protocolgen manifest carries reference symbols of its own; drop the local copy"
                .into(),
        );
    }
    let reference: ReferenceSymbols = serde_json::from_reader(reader)?;
    let mut tables = reference.symbols;
    for measured in reference.measured {
        add_measured_symbol(&mut tables, measured)?;
    }
    result.symbols = lower_symbols(tables)?;
    Ok(())
}

#[cfg(test)]
fn parse_reader(reader: impl Read) -> Result<ParseResult, Box<dyn std::error::Error>> {
    Ok(parse_manifest(reader, FIELD_CORRECTIONS)?.result)
}

fn parse_manifest(
    reader: impl Read,
    corrections: &'static [FieldCorrection],
) -> Result<ParsedManifest, Box<dyn std::error::Error>> {
    let manifest: CanonicalManifest = serde_json::from_reader(reader)?;
    if manifest.schema_version != 2 {
        return Err(format!(
            "unsupported protocolgen manifest schema {}; expected 2",
            manifest.schema_version
        )
        .into());
    }

    let mut types = HashMap::new();
    let mut packets = Vec::with_capacity(manifest.packets.len());
    let mut applied = HashSet::new();
    for packet in manifest.packets {
        packets.push(lower_packet(packet, corrections, &mut types, &mut applied)?);
    }
    ensure_all_applied(corrections, manifest.target.protocol_version, &applied)?;
    packets.sort_by_key(|packet| packet.id);
    Ok(ParsedManifest {
        minecraft_version: manifest.target.minecraft_version,
        protocol_version: manifest.target.protocol_version,
        result: ParseResult {
            packets,
            types,
            symbols: lower_symbols(manifest.symbols)?,
        },
    })
}

fn add_measured_symbol(
    tables: &mut [CanonicalSymbolTable],
    measured: MeasuredSymbol,
) -> Result<(), String> {
    let MeasuredSymbol {
        table,
        value,
        replaces,
        name,
        evidence,
    } = measured;
    if evidence.is_empty() {
        return Err(format!("measured symbol {name:?} names no evidence"));
    }
    let values = &mut tables
        .iter_mut()
        .find(|known| known.name == table)
        .ok_or_else(|| format!("measured symbol {name:?} is for an unknown table {table:?}"))?
        .values;
    let published = values.iter_mut().find(|known| known.value == value);
    match (published, replaces) {
        (Some(published), Some(placeholder)) if published.name == placeholder => {
            published.name = name;
        }
        (None, None) => values.push(CanonicalSymbolValue { name, value }),
        (published, _) => {
            return Err(format!(
                "measured symbol {name:?}: the published name of {value} in {table} is {:?} now",
                published.map(|known| known.name.as_str())
            ));
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct CanonicalManifest {
    schema_version: u32,
    target: CanonicalTarget,
    packets: Vec<CanonicalPacket>,
    #[serde(default)]
    symbols: Vec<CanonicalSymbolTable>,
}

#[derive(Deserialize)]
struct ReferenceSymbols {
    symbols: Vec<CanonicalSymbolTable>,
    #[serde(default)]
    measured: Vec<MeasuredSymbol>,
}

/// A name for a value the published tables leave out or call reserved, from what
/// a recorded server does with it.
#[derive(Deserialize)]
struct MeasuredSymbol {
    table: String,
    value: u32,
    /// The published placeholder it stands for; a value without one is new.
    replaces: Option<String>,
    name: String,
    evidence: String,
}

#[derive(Deserialize)]
struct CanonicalSymbolTable {
    id: String,
    name: String,
    representation: String,
    values: Vec<CanonicalSymbolValue>,
    source: CanonicalSymbolSource,
}

#[derive(Deserialize)]
struct CanonicalSymbolValue {
    name: String,
    value: u32,
}

#[derive(Deserialize)]
struct CanonicalSymbolSource {
    locator: String,
    revision: String,
    minecraft_version: String,
    protocol_version: u32,
}

#[derive(Deserialize)]
struct CanonicalTarget {
    minecraft_version: String,
    protocol_version: i32,
}

#[derive(Deserialize)]
struct CanonicalPacket {
    id: u32,
    name: String,
    fields: Option<Vec<CanonicalField>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct CanonicalField {
    ordinal: usize,
    name: String,
    encode: CanonicalNode,
    #[serde(default)]
    decode: Option<CanonicalNode>,
    symmetry: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct CanonicalVariant {
    value: i64,
    name: String,
    encode: CanonicalNode,
    #[serde(default)]
    decode: Option<CanonicalNode>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct PrimitiveShape {
    code: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
struct CanonicalNode {
    kind: String,
    primitive: Option<PrimitiveShape>,
    prefix: Option<Box<CanonicalNode>>,
    control: Option<Box<CanonicalNode>>,
    element: Option<Box<CanonicalNode>>,
    key: Option<Box<CanonicalNode>>,
    value: Option<Box<CanonicalNode>>,
    length: Option<usize>,
    encoding: Option<String>,
    type_id: Option<String>,
    target: Option<String>,
    reachable: Option<bool>,
    reason: Option<String>,
    fields: Option<Vec<CanonicalField>>,
    variants: Option<Vec<CanonicalVariant>>,
}

fn lower_symbols(
    symbols: Vec<CanonicalSymbolTable>,
) -> Result<Vec<crate::ir::SymbolTable>, String> {
    {
        let mut ids = HashSet::new();
        for table in &symbols {
            if table.id.is_empty() || table.name.is_empty() || table.values.is_empty() {
                return Err("protocolgen symbol table needs an ID, name and values".to_owned());
            }
            if !ids.insert(table.id.as_str()) {
                return Err(format!("duplicate protocolgen symbol table {:?}", table.id));
            }
            if table.representation != "u32" {
                return Err(format!(
                    "protocolgen symbol table {:?} has unsupported representation {:?}",
                    table.id, table.representation
                ));
            }
            if table.source.locator.is_empty()
                || table.source.revision.is_empty()
                || table.source.minecraft_version.is_empty()
                || table.source.protocol_version == 0
            {
                return Err(format!(
                    "protocolgen symbol table {:?} lacks versioned reference provenance",
                    table.id
                ));
            }
            let mut names = HashSet::new();
            for value in &table.values {
                if value.name.is_empty() || !names.insert(value.name.as_str()) {
                    return Err(format!(
                        "protocolgen symbol table {:?} has an empty or duplicate name {:?}",
                        table.id, value.name
                    ));
                }
            }
        }
    }
    Ok(symbols.into_iter().map(|table| crate::ir::SymbolTable {
        id: table.id,
        name: table.name,
        documentation: format!(
            "Reference vocabulary from {} (Minecraft {}, protocol {}), revision {}. \
             No independent wire encoding; this source version is not relabelled as the target protocol.",
            table.source.locator, table.source.minecraft_version,
            table.source.protocol_version, table.source.revision,
        ),
        values: table.values.into_iter().map(|value| (value.name, value.value)).collect(),
    }).collect())
}

fn lower_packet(
    packet: CanonicalPacket,
    corrections: &'static [FieldCorrection],
    types: &mut HashMap<String, Type>,
    applied: &mut HashSet<(&'static str, &'static str)>,
) -> Result<Packet, String> {
    let mut fields = packet.fields.unwrap_or_default();
    fields.sort_by_key(|field| field.ordinal);
    let fields = fields
        .into_iter()
        .map(|field| {
            let corrected = correction_for(
                corrections,
                &packet.name,
                &field.name,
                &field.encode.kind,
                field
                    .encode
                    .primitive
                    .as_ref()
                    .map(|shape| shape.code.as_str()),
                field.encode.encoding.as_deref(),
                applied,
            )?;
            match corrected {
                Some(primitive) => {
                    // Keep the symmetry check of the uncorrected path.
                    lower_field(field, types).map(|field| Field {
                        name: field.name,
                        type_def: Type::Primitive(primitive),
                    })
                }
                None => lower_field(field, types),
            }
        })
        .collect::<Result<_, _>>()?;
    Ok(Packet {
        id: packet.id,
        name: packet.name.clone(),
        body: Container {
            name: packet.name,
            fields,
        },
    })
}

fn lower_field(field: CanonicalField, types: &mut HashMap<String, Type>) -> Result<Field, String> {
    if field.symmetry != "symmetric" || field.decode.is_some() {
        return Err(format!(
            "protocolgen field {:?} has an asymmetric decode layout, which Valentine cannot represent",
            field.name
        ));
    }
    Ok(Field {
        name: field.name,
        type_def: lower_node(field.encode, types)?,
    })
}

fn lower_node(node: CanonicalNode, types: &mut HashMap<String, Type>) -> Result<Type, String> {
    let kind = node.kind.clone();
    let type_id = node
        .type_id
        .as_deref()
        // A name for a scalar adds nothing to its wire type, and the manifest
        // names the same field in one packet and not in another.
        .filter(|type_id| !type_id.is_empty() && kind != "primitive" && kind != "string")
        .map(|type_id| canonical_type_id(type_id, &kind));
    let lowered = match kind.as_str() {
        "primitive" => {
            let shape = node
                .primitive
                .ok_or("protocolgen primitive node has no primitive shape")?;
            Type::Primitive(match (shape.code.as_str(), node.encoding.as_deref()) {
                // The children of a compound and its end tag, without a root header.
                ("nbt_le", Some("network_compound")) => Primitive::NbtCompoundBody,
                ("nbt_le", Some("network")) => Primitive::Nbt,
                ("nbt_le", encoding) => {
                    return Err(format!("unsupported protocolgen NBT encoding {encoding:?}"));
                }
                (code, _) => lower_primitive(code)?,
            })
        }
        "void" => Type::Primitive(Primitive::Void),
        "string" => Type::String {
            count_type: Box::new(lower_node(
                *node.prefix.ok_or("protocolgen string node has no prefix")?,
                types,
            )?),
            encoding: Some(
                node.encoding
                    .filter(|encoding| encoding == "utf8")
                    .ok_or("protocolgen string is not explicitly UTF-8")?,
            ),
        },
        "array" => Type::Array {
            count_type: Box::new(lower_node(
                *node.prefix.ok_or("protocolgen array node has no prefix")?,
                types,
            )?),
            inner_type: Box::new(lower_node(
                *node
                    .element
                    .ok_or("protocolgen array node has no element")?,
                types,
            )?),
        },
        "map" => Type::Array {
            count_type: Box::new(lower_node(
                *node.prefix.ok_or("protocolgen map node has no prefix")?,
                types,
            )?),
            inner_type: Box::new(Type::Container(Container {
                name: String::new(),
                fields: vec![
                    Field {
                        name: "Key".to_string(),
                        type_def: lower_node(
                            *node.key.ok_or("protocolgen map node has no key")?,
                            types,
                        )?,
                    },
                    Field {
                        name: "Value".to_string(),
                        type_def: lower_node(
                            *node.value.ok_or("protocolgen map node has no value")?,
                            types,
                        )?,
                    },
                ],
            })),
        },
        "struct" => {
            let mut fields = node.fields.unwrap_or_default();
            fields.sort_by_key(|field| field.ordinal);
            Type::Container(Container {
                name: type_id.clone().unwrap_or_default(),
                fields: fields
                    .into_iter()
                    .map(|field| lower_field(field, types))
                    .collect::<Result<_, _>>()?,
            })
        }
        "bytes" => Type::Encapsulated {
            length_type: Box::new(lower_node(
                *node.prefix.ok_or("protocolgen bytes node has no prefix")?,
                types,
            )?),
            inner: Box::new(Type::Primitive(Primitive::ByteArray)),
        },
        "fixed_array" => Type::FixedArray {
            size: node
                .length
                .ok_or("protocolgen fixed-array node has no length")?,
            inner_type: Box::new(lower_node(
                *node
                    .element
                    .ok_or("protocolgen fixed-array node has no element")?,
                types,
            )?),
        },
        "bitset" => Type::Bitset {
            bits: node
                .length
                .filter(|bits| *bits > 0)
                .ok_or("protocolgen bitset node has no positive bit length")?,
        },
        "optional" => Type::Option(Box::new(lower_node(
            *node.value.ok_or("protocolgen optional node has no value")?,
            types,
        )?)),
        "recursive" => Type::Reference(
            node.target
                .or(node.type_id)
                .filter(|target| !target.is_empty())
                .map(|target| canonical_type_id(&target, ""))
                .ok_or("protocolgen recursive node has no target")?,
        ),
        "enum" => {
            let underlying = lower_primitive(
                node.primitive
                    .ok_or("protocolgen enum node has no primitive shape")?
                    .code
                    .as_str(),
            )?;
            let mut values = HashSet::new();
            let variants = node
				.variants
				.unwrap_or_default()
				.into_iter()
                // A second name for a value (`WorldDefault` is `Survival`, 0) is the
                // same on the wire; the first one names it.
                .filter(|variant| values.insert(variant.value))
				.map(|variant| {
                    if variant.decode.is_some() || variant.encode.kind != "void" {
                        return Err(format!(
                            "protocolgen enum variant {:?} has a payload or asymmetric decode layout, which Valentine cannot represent",
                            variant.name
						));
					}
					if !primitive_accepts_i64(&underlying, variant.value) {
						return Err(format!(
							"protocolgen enum variant {:?} value {} does not fit {:?}",
							variant.name, variant.value, underlying
						));
					}
					Ok((
                        variant
                            .name
                            .rsplit("::")
                            .next()
                            .unwrap_or(&variant.name)
                            .to_string(),
                        variant.value,
                    ))
                })
				.collect::<Result<_, String>>()?;
            Type::Enum {
                underlying,
                variants,
            }
        }
        "union" => {
            let control = lower_node(
                *node
                    .control
                    .ok_or("protocolgen union node has no control")?,
                types,
            )?;
            let Type::Primitive(control_type) = control else {
                return Err("protocolgen union control is not primitive".to_string());
            };
            let variants = node
					.variants
                    .unwrap_or_default()
                    .into_iter()
					.map(|variant| {
                        if variant.decode.is_some() {
                            return Err(format!(
                                "protocolgen union variant {:?} has an asymmetric decode layout, which Valentine cannot represent",
                                variant.name
							));
						}
						if !primitive_accepts_i64(&control_type, variant.value) {
							return Err(format!(
								"protocolgen union variant {:?} value {} does not fit {:?}",
								variant.name, variant.value, control_type
							));
						}
                        Ok(UnionVariant {
                            control_value: variant.value,
                            name: union_arm_name(&variant),
                            type_def: lower_node(variant.encode, types)?,
                        })
                    })
					.collect::<Result<_, String>>()?;
            Type::Union {
                control_type,
                variants,
            }
        }
        "opaque" | "unresolved" if node.reachable.unwrap_or(true) => {
            return Err(format!(
                "reachable protocolgen {} node cannot be generated: {}",
                node.kind,
                node.reason
                    .unwrap_or_else(|| "no reason supplied".to_string())
            ));
        }
        other => return Err(format!("unsupported protocolgen node kind {other:?}")),
    };

    if kind != "recursive"
        && let Some(type_id) = type_id
    {
        if let Some(existing) = types.get(&type_id) {
            if existing != &lowered {
                check_type_id_reuse(&type_id, existing, &lowered)?;
                // The first shape stays registered under the id; this use
                // keeps its own narrower shape inline.
                return Ok(lowered);
            }
        } else {
            types.insert(type_id.clone(), lowered);
        }
        Ok(Type::Reference(type_id))
    } else {
        Ok(lowered)
    }
}

/// The name of a union arm. An arm the source leaves unnamed (`Variant2` for
/// control value 2) is named after its payload, as the manifest itself names
/// the arms of the same union elsewhere (`GameRule`'s `int32`).
fn union_arm_name(variant: &CanonicalVariant) -> String {
    let name = variant.name.rsplit("::").next().unwrap_or(&variant.name);
    if name != format!("Variant{}", variant.value) {
        return name.to_owned();
    }
    let code = variant.encode.primitive.as_ref().map(|p| p.code.as_str());
    match (variant.encode.kind.as_str(), code) {
        ("void", _) => format!("Empty{}", variant.value),
        ("primitive", Some("bool")) => "bool".to_owned(),
        ("primitive", Some("i32le")) => "int32".to_owned(),
        ("primitive", Some("f32le")) => "float".to_owned(),
        _ => name.to_owned(),
    }
}

/// Other names the 1.26.70 manifest has for a type it also names, or used to
/// name, with its namespace. Two names of one type must have one shape:
/// [`check_type_id_reuse`] fails generation when a pair here differs.
const TYPE_ID_ALIASES: &[(&str, &str)] = &[
    ("Color", "mce::Color"),
    (
        "ExperimentToggle",
        "cerealizer_ExperimentsAnon::ExperimentToggle",
    ),
    ("SerializedSkin", "SerializedSkinRef"),
    ("enums/Difficulty", "enums/SharedTypes::Legacy::Difficulty"),
    ("enums/EditorWorldType", "enums/Editor::WorldType"),
    (
        "enums/GamePublishSetting",
        "enums/Social::GamePublishSetting",
    ),
    (
        "enums/persona::ArmSize::Type",
        "enums/SharedTypes::persona::ArmSizeType",
    ),
    (
        "enums/persona::PieceType",
        "enums/SharedTypes::persona::PieceType",
    ),
];

/// One name for a type the manifest names after either of its sources: the
/// schema file (`GameType.json#`, `persona__PieceType.json#`) or the declared
/// type (`enums/GameType`).
fn canonical_type_id(type_id: &str, kind: &str) -> String {
    let id = match type_id.strip_suffix(".json#") {
        Some(schema) if kind == "enum" => format!("enums/{}", schema.replace("__", "::")),
        Some(schema) => schema.replace("__", "::"),
        None => type_id.to_owned(),
    };
    TYPE_ID_ALIASES
        .iter()
        .find(|(alias, _)| *alias == id)
        .map_or(id, |(_, name)| (*name).to_owned())
}

/// Type ids the 1.26.70 manifest reuses with a different enum value set.
/// Each use is a union arm or field that only admits part of one wire enum, so
/// the shapes differ only in their variant lists; the generator registers the
/// first shape under the id and inlines the later ones (`lower_node`). Any other
/// reuse of a type id with a different shape fails generation
/// ([`check_type_id_reuse`]): an unexplained mismatch would otherwise silently
/// pick one of two wire layouts. Add an entry only after checking that both
/// shapes are the same wire enum.
const ALLOWED_ENUM_NARROWINGS: &[(&str, &str)] = &[
    (
        "enums/TextPacketType",
        "TextPacket's three payload arms each admit only their own message types",
    ),
    (
        "enums/PlayerListPacketType",
        "PlayerList's add and remove arms each admit one action",
    ),
    (
        "enums/PlayerLocationPacketPayload::Type",
        "PlayerLocation's coordinates and hide arms each admit one type",
    ),
    (
        "enums/GameType",
        "one field also admits `undefined` (-1), another does not",
    ),
    (
        "enums/SubChunkPacketPayload::HeightMapDataType",
        "one use also admits `allcopied` (4), another does not",
    ),
];

/// Fails when `type_id` comes back with a shape other than the registered
/// one, unless it is an allowlisted enum narrowing: both shapes enums over the
/// same underlying primitive.
fn check_type_id_reuse(type_id: &str, existing: &Type, lowered: &Type) -> Result<(), String> {
    let allowlisted = ALLOWED_ENUM_NARROWINGS.iter().any(|(id, _)| *id == type_id);
    let same_wire_enum = matches!(
        (existing, lowered),
        (
            Type::Enum { underlying: first, .. },
            Type::Enum { underlying: second, .. },
        ) if first == second
    );
    if allowlisted && same_wire_enum {
        return Ok(());
    }
    Err(format!(
        "protocolgen type id {type_id:?} is reused with a different shape;          a reused id must keep one layout (or, for an enum that only narrows its          variants, be listed in ALLOWED_ENUM_NARROWINGS)"
    ))
}

fn lower_primitive(code: &str) -> Result<Primitive, String> {
    match code {
        "u8" => Ok(Primitive::U8),
        "i8" => Ok(Primitive::I8),
        "bool" => Ok(Primitive::Bool),
        "i16le" => Ok(Primitive::I16LE),
        "u16le" => Ok(Primitive::U16LE),
        "i32le" => Ok(Primitive::I32LE),
        "u32le" => Ok(Primitive::U32LE),
        "i32be" => Ok(Primitive::I32),
        "u32be" => Ok(Primitive::U32),
        "i64le" => Ok(Primitive::I64LE),
        "u64le" => Ok(Primitive::U64LE),
        "f32le" => Ok(Primitive::F32LE),
        "f64le" => Ok(Primitive::F64LE),
        "var_i32" => Ok(Primitive::VarInt),
        "var_u32" => Ok(Primitive::VarUInt),
        "var_i64" => Ok(Primitive::VarLong),
        "var_u64" => Ok(Primitive::VarULong),
        "zigzag_i32" => Ok(Primitive::ZigZag32),
        "zigzag_i64" => Ok(Primitive::ZigZag64),
        "uuid" => Ok(Primitive::Uuid),
        other => Err(format!("unsupported protocolgen primitive {other:?}")),
    }
}

fn primitive_accepts_i64(primitive: &Primitive, value: i64) -> bool {
    match primitive {
        Primitive::Bool => matches!(value, 0 | 1),
        Primitive::U8 => u8::try_from(value).is_ok(),
        Primitive::I8 => i8::try_from(value).is_ok(),
        Primitive::U16 | Primitive::U16LE => u16::try_from(value).is_ok(),
        Primitive::I16 | Primitive::I16LE => i16::try_from(value).is_ok(),
        Primitive::U32 | Primitive::U32LE | Primitive::VarUInt => u32::try_from(value).is_ok(),
        Primitive::I32 | Primitive::I32LE | Primitive::VarInt | Primitive::ZigZag32 => {
            i32::try_from(value).is_ok()
        }
        Primitive::U64 | Primitive::U64LE | Primitive::VarULong => value >= 0,
        Primitive::I64 | Primitive::I64LE | Primitive::VarLong | Primitive::ZigZag64 => true,
        Primitive::F32
        | Primitive::F32LE
        | Primitive::F64
        | Primitive::F64LE
        | Primitive::Uuid
        | Primitive::Void
        | Primitive::ByteArray
        | Primitive::Nbt
        | Primitive::NbtCompoundBody => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Primitive, Type};

    #[test]
    fn lowers_resource_pack_response_union_with_zero_based_tags() {
        let fixture = r#"{
          "schema_version": 2,
          "target": {"minecraft_version": "1.26.40", "protocol_version": 2168},
          "sources": [{"id":"endstone"},{"id":"mojang"}],
          "packets": [{
            "id": 8,
            "name": "ResourcePackClientResponsePacket",
            "direction": "bidirectional",
            "fields": [{
              "ordinal": 0,
              "name": "Response",
              "symmetry": "symmetric",
              "encode": {
                "kind": "union",
                "control": {"kind":"primitive","primitive":{"code":"i8"}},
                "variants": [
                  {"value":0,"name":"ResourcePackClientResponsePacketPayload::Cancel","encode":{"kind":"void"}},
                  {"value":1,"name":"ResourcePackClientResponsePacketPayload::Downloading","encode":{"kind":"struct","fields":[{"ordinal":0,"name":"Pack IDs","symmetry":"symmetric","encode":{"kind":"array","prefix":{"kind":"primitive","primitive":{"code":"u16le"}},"element":{"kind":"string","prefix":{"kind":"primitive","primitive":{"code":"var_u32"}},"encoding":"utf8"}}}] }},
                  {"value":2,"name":"ResourcePackClientResponsePacketPayload::DownloadingFinished","encode":{"kind":"void"}},
                  {"value":3,"name":"ResourcePackClientResponsePacketPayload::ResourcePackStackFinished","encode":{"kind":"void"}}
                ]
              }
            }]
          }]
        }"#;

        let parsed = parse_reader(fixture.as_bytes()).expect("parse protocolgen manifest");
        assert_eq!(parsed.packets.len(), 1);
        let packet = &parsed.packets[0];
        assert_eq!(packet.id, 8);
        assert_eq!(packet.name, "ResourcePackClientResponsePacket");
        assert_eq!(packet.body.fields.len(), 1);

        let Type::Union {
            control_type,
            variants,
        } = &packet.body.fields[0].type_def
        else {
            panic!("response was not lowered as a union");
        };
        assert_eq!(*control_type, Primitive::I8);
        assert_eq!(
            variants
                .iter()
                .map(|variant| variant.control_value)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        assert!(matches!(
            variants[1].type_def,
            Type::Container(ref container)
                if matches!(container.fields[0].type_def, Type::Array { .. })
        ));
    }

    #[test]
    fn rejects_asymmetric_fields() {
        let fixture = r#"{
          "schema_version": 2,
          "target": {"minecraft_version":"1.26.40","protocol_version":2168},
          "packets": [{"id":1,"name":"Packet","fields":[{
            "ordinal":0,"name":"Value","symmetry":"asymmetric",
            "encode":{"kind":"primitive","primitive":{"code":"u8"}},
            "decode":{"kind":"primitive","primitive":{"code":"u16le"}}
          }]}]
        }"#;
        let error = parse_reader(fixture.as_bytes()).expect_err("asymmetry must fail closed");
        assert!(error.to_string().contains("asymmetric decode layout"));
    }

    #[test]
    fn rejects_asymmetric_union_variants() {
        let fixture = r#"{
          "schema_version": 2,
          "target": {"minecraft_version":"1.26.40","protocol_version":2168},
          "packets": [{"id":1,"name":"Packet","fields":[{
            "ordinal":0,"name":"Value","symmetry":"symmetric",
            "encode":{"kind":"union","control":{"kind":"primitive","primitive":{"code":"u8"}},"variants":[{
              "value":0,"name":"Payload::Value",
              "encode":{"kind":"primitive","primitive":{"code":"u8"}},
              "decode":{"kind":"primitive","primitive":{"code":"u16le"}}
            }]}
          }]}]
        }"#;
        let error =
            parse_reader(fixture.as_bytes()).expect_err("nested union asymmetry must fail closed");
        assert!(error.to_string().contains("union variant"));
        assert!(error.to_string().contains("asymmetric decode layout"));
    }

    #[test]
    fn rejects_enum_variants_with_ignored_payloads() {
        let fixture = r#"{
          "schema_version": 2,
          "target": {"minecraft_version":"1.26.40","protocol_version":2168},
          "packets": [{"id":1,"name":"Packet","fields":[{
            "ordinal":0,"name":"Value","symmetry":"symmetric",
            "encode":{"kind":"enum","primitive":{"code":"u8"},"variants":[{
              "value":0,"name":"Mode::Value",
              "encode":{"kind":"primitive","primitive":{"code":"u8"}}
            }]}
          }]}]
        }"#;
        let error = parse_reader(fixture.as_bytes()).expect_err("enum payloads must fail closed");
        assert!(error.to_string().contains("enum variant"));
        assert!(error.to_string().contains("payload"));
    }

    #[test]
    fn rejects_discriminants_outside_the_declared_primitive_range() {
        let invalid_enum = CanonicalNode {
            kind: "enum".to_string(),
            primitive: Some(PrimitiveShape {
                code: "u8".to_string(),
            }),
            variants: Some(vec![CanonicalVariant {
                value: -1,
                name: "Negative".to_string(),
                encode: CanonicalNode {
                    kind: "void".to_string(),
                    ..Default::default()
                },
                decode: None,
            }]),
            ..Default::default()
        };
        let error = lower_node(invalid_enum, &mut HashMap::new()).unwrap_err();
        assert!(error.contains("does not fit U8"), "{error}");
    }

    #[test]
    fn lowers_prefixed_bytes_as_an_encapsulated_raw_buffer() {
        let bytes = CanonicalNode {
            kind: "bytes".to_string(),
            prefix: Some(Box::new(CanonicalNode {
                kind: "primitive".to_string(),
                primitive: Some(PrimitiveShape {
                    code: "var_u32".to_string(),
                }),
                ..Default::default()
            })),
            ..Default::default()
        };

        assert_eq!(
            lower_node(bytes, &mut HashMap::new()).unwrap(),
            Type::Encapsulated {
                length_type: Box::new(Type::Primitive(Primitive::VarUInt)),
                inner: Box::new(Type::Primitive(Primitive::ByteArray)),
            }
        );
    }

    #[test]
    fn preserves_distinct_named_types_with_identical_wire_shapes() {
        let fixture = r#"{
          "schema_version": 2,
          "target": {"minecraft_version":"1.26.40","protocol_version":2168},
          "packets": [{"id":8,"name":"Packet","fields":[{
            "ordinal":0,"name":"Value","symmetry":"symmetric",
            "encode":{"kind":"union","control":{"kind":"primitive","primitive":{"code":"i8"}},"variants":[
              {"value":0,"name":"Payload::First","encode":{"kind":"struct","type_id":"Payload::First","fields":[]}},
              {"value":1,"name":"Payload::Second","encode":{"kind":"struct","type_id":"Payload::Second","fields":[]}}
            ]}
          }]}]
        }"#;
        let parsed = parse_reader(fixture.as_bytes()).expect("parse named payloads");
        assert!(parsed.types.contains_key("Payload::First"));
        assert!(parsed.types.contains_key("Payload::Second"));
        let Type::Union { variants, .. } = &parsed.packets[0].body.fields[0].type_def else {
            panic!("expected union");
        };
        assert!(matches!(&variants[0].type_def, Type::Reference(name) if name == "Payload::First"));
        assert!(
            matches!(&variants[1].type_def, Type::Reference(name) if name == "Payload::Second")
        );
    }

    /// A manifest whose two fields reuse `type_id` with different shapes.
    fn reused_type_id_manifest(type_id: &str, first: &str, second: &str) -> String {
        let node = |body: &str| body.replace("TYPE_ID", type_id);
        format!(
            r#"{{
          "schema_version": 2,
          "target": {{"minecraft_version":"1.26.40","protocol_version":2168}},
          "packets": [{{"id":8,"name":"Packet","fields":[
            {{"ordinal":0,"name":"First","symmetry":"symmetric","encode":{}}},
            {{"ordinal":1,"name":"Second","symmetry":"symmetric","encode":{}}}
          ]}}]
        }}"#,
            node(first),
            node(second)
        )
    }

    const EMPTY_STRUCT: &str = r#"{"kind":"struct","type_id":"TYPE_ID","fields":[]}"#;
    const ONE_FIELD_STRUCT: &str = r#"{"kind":"struct","type_id":"TYPE_ID","fields":[
        {"ordinal":0,"name":"Value","symmetry":"symmetric","encode":{"kind":"primitive","primitive":{"code":"u8"}}}
    ]}"#;

    fn enum_node(code: &str, values: &[(&str, i64)]) -> String {
        let variants: Vec<String> = values
            .iter()
            .map(|(name, value)| {
                format!(r#"{{"value":{value},"name":"{name}","encode":{{"kind":"void"}}}}"#)
            })
            .collect();
        format!(
            r#"{{"kind":"enum","type_id":"TYPE_ID","primitive":{{"code":"{code}"}},"variants":[{}]}}"#,
            variants.join(",")
        )
    }

    /// A type id that comes back with a different shape fails generation
    /// unless it is an allowlisted enum narrowing.
    #[test]
    fn rejects_a_type_id_reused_with_a_different_shape() {
        let fixture = reused_type_id_manifest("Shared", EMPTY_STRUCT, ONE_FIELD_STRUCT);
        let error = parse_reader(fixture.as_bytes()).expect_err("unlisted reuse must fail");
        assert!(error.to_string().contains("Shared"), "{error}");

        // An allowlisted id still fails when the shapes are not enum
        // narrowings of one underlying type.
        let fixture = reused_type_id_manifest("enums/GameType", EMPTY_STRUCT, ONE_FIELD_STRUCT);
        assert!(parse_reader(fixture.as_bytes()).is_err());
        let fixture = reused_type_id_manifest(
            "enums/GameType",
            &enum_node("u8", &[("A", 0)]),
            &enum_node("i16le", &[("A", 0)]),
        );
        assert!(parse_reader(fixture.as_bytes()).is_err());
    }

    /// An allowlisted enum whose later use narrows its variants keeps the
    /// first shape registered and inlines the later one.
    #[test]
    fn allowlisted_enum_narrowing_is_inlined() {
        let fixture = reused_type_id_manifest(
            "enums/GameType",
            &enum_node("u8", &[("A", 0), ("B", 1)]),
            &enum_node("u8", &[("B", 1)]),
        );
        let parsed = parse_reader(fixture.as_bytes()).expect("allowlisted narrowing");
        let fields = &parsed.packets[0].body.fields;
        assert!(matches!(&fields[0].type_def, Type::Reference(id) if id == "enums/GameType"));
        assert!(matches!(&fields[1].type_def, Type::Enum { variants, .. } if variants.len() == 1));
    }

    #[test]
    fn rejects_reachable_unresolved_nodes() {
        let fixture = r#"{
          "schema_version": 2,
          "target": {"minecraft_version":"1.26.40","protocol_version":2168},
          "packets": [{"id":1,"name":"Packet","fields":[{
            "ordinal":0,"name":"Value","symmetry":"symmetric",
            "encode":{"kind":"unresolved","reachable":true,"reason":"source disagreement"}
          }]}]
        }"#;
        let error =
            parse_reader(fixture.as_bytes()).expect_err("unresolved nodes must fail closed");
        assert!(error.to_string().contains("source disagreement"));
    }

    #[test]
    fn rejects_unknown_manifest_schema() {
        let fixture = r#"{"schema_version":3,"target":{"minecraft_version":"1.26.40","protocol_version":2168},"packets":[]}"#;
        let error = parse_reader(fixture.as_bytes()).expect_err("unknown schema must fail closed");
        assert!(error.to_string().contains("expected 2"));
    }

    fn level_event_generic_manifest(data_node: &str) -> String {
        format!(
            r#"{{
          "schema_version": 2,
          "target": {{"minecraft_version":"1.26.70","protocol_version":2259}},
          "packets": [{{"id":124,"name":"LevelEventGenericPacket","fields":[
            {{"ordinal":0,"name":"Event Id","symmetry":"symmetric","encode":{{"kind":"primitive","primitive":{{"code":"zigzag_i32"}}}}}},
            {{"ordinal":1,"name":"__[[CTD]]__","symmetry":"symmetric","encode":{data_node}}}
          ]}}]
        }}"#
        )
    }

    const ROOTED_NBT: &str =
        r#"{"kind":"primitive","primitive":{"code":"nbt_le"},"encoding":"network"}"#;

    /// The one correction 1.26.51 needed, here to test the mechanism.
    const COMPOUND_BODY_CORRECTION: &[FieldCorrection] = &[FieldCorrection {
        packet: "LevelEventGenericPacket",
        field: "__[[CTD]]__",
        expected_code: "nbt_le",
        expected_encoding: "network",
        replacement: Primitive::NbtCompoundBody,
        verified_protocol: 2259,
    }];

    #[test]
    fn nbt_encoding_selects_rooted_value_or_compound_body() {
        let data_type = |node: &str| {
            let parsed = parse_reader(level_event_generic_manifest(node).as_bytes())?;
            Ok::<_, Box<dyn std::error::Error>>(parsed.packets[0].body.fields[1].type_def.clone())
        };
        assert_eq!(
            data_type(ROOTED_NBT).unwrap(),
            Type::Primitive(Primitive::Nbt)
        );
        assert_eq!(
            data_type(&ROOTED_NBT.replace("network", "network_compound")).unwrap(),
            Type::Primitive(Primitive::NbtCompoundBody)
        );
        let error = data_type(&ROOTED_NBT.replace("network", "disk")).expect_err("unknown NBT");
        assert!(error.to_string().contains("disk"), "{error}");
    }

    #[test]
    fn a_correction_replaces_the_pinned_node() {
        let fixture = level_event_generic_manifest(ROOTED_NBT);
        let parsed = parse_manifest(fixture.as_bytes(), COMPOUND_BODY_CORRECTION)
            .expect("parse corrected packet");
        assert_eq!(
            parsed.result.packets[0].body.fields[1].type_def,
            Type::Primitive(Primitive::NbtCompoundBody)
        );
    }

    #[test]
    fn correction_fails_when_the_manifest_node_changes() {
        let fixture = level_event_generic_manifest(
            r#"{"kind":"bytes","prefix":{"kind":"primitive","primitive":{"code":"var_u32"}}}"#,
        );
        let error = parse_manifest(fixture.as_bytes(), COMPOUND_BODY_CORRECTION)
            .expect_err("changed node must fail closed");
        assert!(error.to_string().contains("re-verify against captures"));
    }

    #[test]
    fn correction_fails_when_its_verified_manifest_lacks_the_field() {
        let fixture = r#"{"schema_version":2,"target":{"minecraft_version":"1.26.70","protocol_version":2259},"packets":[]}"#;
        let error = parse_manifest(fixture.as_bytes(), COMPOUND_BODY_CORRECTION)
            .expect_err("stale correction must fail");
        assert!(error.to_string().contains("matched no manifest field"));
    }

    /// A type named after its schema file and after its declared name is one
    /// type, and must have one shape.
    #[test]
    fn schema_file_names_and_declared_names_are_one_type() {
        assert_eq!(canonical_type_id("Vec3.json#", "struct"), "Vec3");
        assert_eq!(
            canonical_type_id("GameType.json#", "enum"),
            "enums/GameType"
        );
        assert_eq!(
            canonical_type_id("persona__PieceType.json#", "enum"),
            "enums/SharedTypes::persona::PieceType"
        );
        assert_eq!(
            canonical_type_id("persona__PieceType.json#", "string"),
            "persona::PieceType"
        );
        let color = |id: &str, code: &str| {
            format!(
                r#"{{"kind":"struct","type_id":"{id}","fields":[
                    {{"ordinal":0,"name":"Color","symmetry":"symmetric","encode":{{"kind":"primitive","primitive":{{"code":"{code}"}}}}}}
                ]}}"#
            )
        };
        let manifest = |second: &str| {
            format!(
                r#"{{"schema_version":2,"target":{{"minecraft_version":"1.26.70","protocol_version":2259}},
                "packets":[{{"id":1,"name":"Packet","fields":[
                    {{"ordinal":0,"name":"A","symmetry":"symmetric","encode":{}}},
                    {{"ordinal":1,"name":"B","symmetry":"symmetric","encode":{second}}}
                ]}}]}}"#,
                color("mce::Color", "i32le")
            )
        };
        let same = manifest(&color("Color.json#", "i32le"));
        assert_eq!(parse_reader(same.as_bytes()).unwrap().types.len(), 1);
        let different = manifest(&color("Color.json#", "u8"));
        assert!(parse_reader(different.as_bytes()).is_err());
    }

    #[test]
    fn the_first_name_of_an_enum_value_stands_for_its_aliases() {
        let fixture = reused_type_id_manifest(
            "enums/Mode",
            &enum_node(
                "u8",
                &[("Survival", 0), ("WorldDefault", 0), ("Creative", 1)],
            ),
            &enum_node("u8", &[("Survival", 0), ("Creative", 1)]),
        );
        let parsed = parse_reader(fixture.as_bytes()).expect("one enum");
        let Type::Enum { variants, .. } = &parsed.types["enums/Mode"] else {
            panic!("an enum");
        };
        assert_eq!(
            variants.as_slice(),
            [("Survival".to_owned(), 0), ("Creative".to_owned(), 1)]
        );
    }

    #[test]
    fn reference_symbols_come_from_one_source() {
        let symbols = r#"{"symbols":[{"id":"symbols/Flags","name":"Flags","representation":"u32",
            "values":[{"name":"ON_FIRE","value":0}],
            "source":{"locator":"docs","revision":"r","minecraft_version":"1.26.40","protocol_version":2168}}]}"#;
        let manifest = r#"{"schema_version":2,"target":{"minecraft_version":"1.26.70","protocol_version":2259},"packets":[]}"#;
        let mut parsed = parse_reader(manifest.as_bytes()).unwrap();
        add_reference_symbols(&mut parsed, symbols.as_bytes()).unwrap();
        assert_eq!(parsed.symbols[0].values, [("ON_FIRE".to_owned(), 0)]);
        assert!(add_reference_symbols(&mut parsed, symbols.as_bytes()).is_err());

        // A measured name takes a placeholder's place or adds a value, never
        // more than that.
        let with = |measured: &str| {
            let symbols = symbols.replacen(
                "{\"symbols\"",
                &format!("{{\"measured\":[{measured}],\"symbols\""),
                1,
            );
            let mut parsed = parse_reader(manifest.as_bytes()).unwrap();
            add_reference_symbols(&mut parsed, symbols.as_bytes())
                .map(|()| parsed.symbols[0].values.clone())
        };
        let renamed =
            r#"{"table":"Flags","value":0,"replaces":"ON_FIRE","name":"BURNS","evidence":"e"}"#;
        assert_eq!(with(renamed).unwrap(), [("BURNS".to_owned(), 0)]);
        let added = r#"{"table":"Flags","value":1,"name":"HIDDEN","evidence":"e"}"#;
        assert_eq!(with(added).unwrap().len(), 2);
        for wrong in [
            renamed.replace("ON_FIRE", "RESERVED"),
            added.replace(":1,", ":0,"),
            added.replace("\"e\"", "\"\""),
            added.replace("Flags", "Others"),
        ] {
            assert!(with(&wrong).is_err(), "{wrong}");
        }
    }
}
