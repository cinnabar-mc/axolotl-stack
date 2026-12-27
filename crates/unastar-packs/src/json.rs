//! JSON-with-comments decoding for BDS pack documents.
//!
//! BDS pack JSON (loose files and `.brarchive` payloads) may contain `//` line
//! comments and `/* */` block comments, which `serde_json` rejects. Comments
//! are removed outside string literals; byte offsets of the remaining text are
//! not preserved, line numbers are (newlines are kept).

use crate::error::{Error, Result};
use serde::de::{Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess};
use serde::de::{SeqAccess, Visitor};
use serde_json::Value;
use std::borrow::Cow;

/// Remove `//` and `/* */` comments outside string literals.
pub fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut segment_start = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            match b {
                b'\\' => i += 2,
                b'"' => {
                    in_string = false;
                    i += 1;
                }
                _ => i += 1,
            }
            continue;
        }
        match (b, bytes.get(i + 1)) {
            (b'"', _) => {
                in_string = true;
                i += 1;
            }
            (b'/', Some(b'/')) => {
                out.push_str(&text[segment_start..i]);
                i = text[i..].find('\n').map_or(bytes.len(), |n| i + n);
                segment_start = i;
            }
            (b'/', Some(b'*')) => {
                out.push_str(&text[segment_start..i]);
                let end = text[i + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |n| i + 2 + n + 2);
                // Keep line structure so serde_json error positions stay useful.
                out.extend(text[i..end].chars().filter(|&c| c == '\n'));
                i = end;
                segment_start = i;
            }
            _ => i += 1,
        }
    }
    out.push_str(&text[segment_start.min(bytes.len())..]);
    out
}

/// Parse a JSON-with-comments document; `origin` names it in errors.
pub fn parse(origin: &str, bytes: &[u8]) -> Result<Value> {
    read(origin, bytes, |json| Value::deserialize(json))
}

/// The string `path` leads to through objects, if there is one. The syntax of the whole document
/// is checked, but no tree is built: enough to tell which copy of a document overrides which.
pub fn string_at(origin: &str, bytes: &[u8], path: &[&str]) -> Result<Option<String>> {
    read(origin, bytes, |json| At(path).deserialize(json))
}

fn read<T>(
    origin: &str,
    bytes: &[u8],
    value: impl FnOnce(
        &mut serde_json::Deserializer<serde_json::de::StrRead<'_>>,
    ) -> serde_json::Result<T>,
) -> Result<T> {
    let text =
        std::str::from_utf8(bytes).map_err(|e| Error::data(origin, format!("not UTF-8: {e}")))?;
    let mut text = Cow::Borrowed(text.strip_prefix('\u{feff}').unwrap_or(text));
    if text.contains("//") || text.contains("/*") {
        text = strip_comments(&text).into();
    }
    let mut json = serde_json::Deserializer::from_str(&text);
    value(&mut json)
        .and_then(|value| json.end().map(|()| value))
        .map_err(|source| Error::Json {
            origin: origin.to_owned(),
            source,
        })
}

/// Finds the string at a path of keys and skips everything else. Of equal keys the last counts,
/// as in a [`Value`].
struct At<'a>(&'a [&'a str]);

impl<'de> DeserializeSeed<'de> for At<'_> {
    type Value = Option<String>;

    fn deserialize<D: Deserializer<'de>>(self, json: D) -> Result<Self::Value, D::Error> {
        json.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for At<'_> {
    type Value = Option<String>;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut found = None;
        while let Some(key) = map.next_key::<String>()? {
            match self.0 {
                [first, rest @ ..] if key == *first => found = map.next_value_seed(At(rest))?,
                _ => drop(map.next_value::<IgnoredAny>()?),
            }
        }
        Ok(found)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_str<E>(self, text: &str) -> Result<Self::Value, E> {
        Ok(self.0.is_empty().then(|| text.to_owned()))
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_line_and_block_comments_outside_strings() {
        let doc = "{\n // lead\n \"a\": \"x // not a comment\", /* block\n */ \"b\": \"/* kept */\" // tail\n}";
        let v = parse("t", doc.as_bytes()).unwrap();
        assert_eq!(v["a"], "x // not a comment");
        assert_eq!(v["b"], "/* kept */");
    }

    #[test]
    fn escaped_quotes_do_not_end_strings() {
        let v = parse("t", br#"{"a": "q\" // still string", "b": 1} // c"#).unwrap();
        assert_eq!(v["a"], "q\" // still string");
        assert_eq!(v["b"], 1);
    }

    #[test]
    fn a_string_is_found_as_in_the_whole_tree() {
        let path = ["entity", "description", "identifier"];
        for document in [
            r#"{"entity":{"description":{"identifier":"t:cow"}}} // tail"#,
            r#"{"a":[1,{"entity":2}],"entity":{"x":null,"description":{"y":1.5,"identifier":"t:cow"}}}"#,
            r#"{"entity":{"description":{"identifier":"old"},"description":{"identifier":"new"}}}"#,
            r#"{"entity":{"description":{"identifier":"old"},"description":{}}}"#,
            r#"{"\u0065ntity":{"description":{"identifier":"t:\u0063ow"}}}"#,
            r#"{"entity":{"description":{"identifier":{"identifier":"deeper"}}}}"#,
            r#"{"entity":{"description":{"identifier":7}}}"#,
            r#"{"entity":{"description":[-1, true, "identifier"]}}"#,
            r#"{"entity":"description"}"#,
            r#"["entity"]"#,
            r#""entity""#,
            "null",
        ] {
            let bytes = document.as_bytes();
            let tree = parse("t", bytes).unwrap();
            let expected = tree.pointer("/entity/description/identifier");
            assert_eq!(
                string_at("t", bytes, &path).unwrap().as_deref(),
                expected.and_then(Value::as_str),
                "{document}"
            );
        }
        for broken in ["", "{", r#"{"entity":1,}"#, "{} {}", r#"{"a":[1 2]}"#] {
            let error = string_at("pack/x.json", broken.as_bytes(), &path).unwrap_err();
            let whole = parse("pack/x.json", broken.as_bytes()).unwrap_err();
            assert_eq!(error.to_string(), whole.to_string());
        }
    }

    #[test]
    fn errors_name_the_origin() {
        let err = parse("pack/x.json", b"{ nope }").unwrap_err().to_string();
        assert!(err.starts_with("pack/x.json"), "{err}");
    }

    #[test]
    fn tolerates_byte_order_mark() {
        assert_eq!(parse("t", "\u{feff}{\"a\":2}".as_bytes()).unwrap()["a"], 2);
    }
}
