use std::borrow::Cow;

use mlua::prelude::*;
use quick_xml::escape::unescape;
use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
use quick_xml::{Reader, Writer, XmlVersion};
use serde_json::{Map, Value as JsonValue};

/*
    XML <-> table mapping, mirrored in types.d.luau:

    - A document is a table with exactly one key: the root tag name.
    - Attributes are keys prefixed with `@`.
    - Character data lives under `#text`.
    - Child elements are keyed by tag name; repeated tags become arrays.
    - An element that only carries text becomes that string.

    Mixed content (text interleaved with child elements) keeps its text
    under `#text` and loses the original ordering, since table keys have
    no order relative to text.
*/

fn xml_error(message: &str) -> LuaError {
    LuaError::RuntimeError(message.to_string())
}

/**
    Encodes a table-shaped JSON value into an XML document string.

    # Errors

    Errors when the value is not a table with exactly one key, or when
    an attribute or text value is not a scalar.
*/
pub fn encode(value: &JsonValue) -> LuaResult<String> {
    let JsonValue::Object(root) = value else {
        return Err(xml_error(
            "XML must be encoded from a table with exactly one key naming the root element",
        ));
    };
    if root.len() != 1 {
        return Err(xml_error(
            "XML must be encoded from a table with exactly one key naming the root element",
        ));
    }
    let (name, node) = root.iter().next().expect("map has exactly one entry");

    let mut writer = Writer::new(Vec::new());
    write_element(&mut writer, name, node)?;
    String::from_utf8(writer.into_inner()).into_lua_err()
}

fn write_element<'a>(
    writer: &mut Writer<Vec<u8>>,
    name: &'a str,
    value: &'a JsonValue,
) -> LuaResult<()> {
    // An array of values under one key means the tag repeats.
    if let JsonValue::Array(items) = value {
        for item in items {
            write_element(writer, name, item)?;
        }
        return Ok(());
    }

    // Keys and string values are borrowed from the JSON tree; only
    // numbers and booleans need an owned rendering.
    let mut attributes: Vec<(&'a str, Cow<'a, str>)> = Vec::new();
    let mut text: Option<Cow<'a, str>> = None;
    let mut children: Vec<(&'a str, &'a JsonValue)> = Vec::new();

    match value {
        JsonValue::Object(map) => {
            for (key, child) in map {
                if let Some(attribute) = key.strip_prefix('@') {
                    attributes.push((attribute, scalar_to_cow(child)?));
                } else if key == "#text" {
                    text = Some(scalar_to_cow(child)?);
                } else {
                    children.push((key.as_str(), child));
                }
            }
        }
        JsonValue::Null => {}
        scalar => text = Some(scalar_to_cow(scalar)?),
    }

    let mut start = BytesStart::new(name);
    for (key, attribute) in &attributes {
        // Attribute::from escapes the value; passing it raw avoids double escaping.
        start.push_attribute((*key, &**attribute));
    }

    if text.is_none() && children.is_empty() {
        writer.write_event(Event::Empty(start)).into_lua_err()?;
        return Ok(());
    }

    writer.write_event(Event::Start(start)).into_lua_err()?;
    if let Some(text) = text {
        // BytesText::new escapes the content when it is written.
        writer
            .write_event(Event::Text(BytesText::new(&text)))
            .into_lua_err()?;
    }
    for (child_name, child_value) in children {
        write_element(writer, child_name, child_value)?;
    }
    writer
        .write_event(Event::End(BytesEnd::new(name)))
        .into_lua_err()?;
    Ok(())
}

fn scalar_to_cow(value: &JsonValue) -> LuaResult<Cow<'_, str>> {
    match value {
        JsonValue::String(string) => Ok(Cow::Borrowed(string)),
        JsonValue::Number(number) => Ok(Cow::Owned(number.to_string())),
        JsonValue::Bool(boolean) => Ok(Cow::Owned(boolean.to_string())),
        JsonValue::Null => Ok(Cow::Borrowed("")),
        JsonValue::Array(_) | JsonValue::Object(_) => {
            Err(xml_error("XML attributes and text must be scalar values"))
        }
    }
}

struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    text: String,
    children: Vec<Element>,
}

/**
    Decodes an XML document string into a table-shaped JSON value.

    # Errors

    Errors when the document is not well-formed XML, is empty, or has
    more than one root element.
*/
pub fn decode(xml: &str) -> LuaResult<JsonValue> {
    let mut reader = Reader::from_str(xml);
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;

    loop {
        match reader.read_event().into_lua_err()? {
            Event::Start(start) => stack.push(start_element(&start)?),
            Event::Empty(start) => {
                let element = start_element(&start)?;
                push_element(element, &mut stack, &mut root)?;
            }
            Event::End(_) => {
                let element = stack
                    .pop()
                    .ok_or_else(|| xml_error("XML document has an unexpected closing tag"))?;
                push_element(element, &mut stack, &mut root)?;
            }
            Event::Text(text) => {
                if let Some(current) = stack.last_mut() {
                    let raw = text.xml10_content();
                    current.text.push_str(&unescape(&raw).into_lua_err()?);
                }
            }
            Event::CData(data) => {
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(&data.xml10_content());
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    if !stack.is_empty() {
        return Err(xml_error("XML document has unclosed elements"));
    }
    let Some(mut root) = root else {
        return Err(xml_error("XML document contains no root element"));
    };

    let name = std::mem::take(&mut root.name);
    let mut document = Map::new();
    document.insert(name, element_to_json(root));
    Ok(JsonValue::Object(document))
}

fn start_element(start: &BytesStart<'_>) -> LuaResult<Element> {
    let mut attributes = Vec::new();
    for attribute in start.attributes() {
        let attribute = attribute.into_lua_err()?;
        attributes.push((
            attribute.key.into_inner().to_string(),
            attribute
                .normalized_value(XmlVersion::Explicit1_0)
                .into_lua_err()?
                .into_owned(),
        ));
    }
    Ok(Element {
        name: start.name().into_inner().to_string(),
        attributes,
        text: String::new(),
        children: Vec::new(),
    })
}

fn push_element(
    element: Element,
    stack: &mut Vec<Element>,
    root: &mut Option<Element>,
) -> LuaResult<()> {
    if let Some(parent) = stack.last_mut() {
        parent.children.push(element);
    } else if root.is_some() {
        return Err(xml_error("XML document has more than one root element"));
    } else {
        *root = Some(element);
    }
    Ok(())
}

fn element_to_json(element: Element) -> JsonValue {
    let Element {
        attributes,
        text,
        children,
        ..
    } = element;
    let text = text.trim();

    let mut grouped: Map<String, JsonValue> = Map::new();
    for child in children {
        let name = child.name.clone();
        let value = element_to_json(child);
        match grouped.entry(name) {
            serde_json::map::Entry::Vacant(entry) => {
                entry.insert(value);
            }
            serde_json::map::Entry::Occupied(mut entry) => {
                let existing = entry.get_mut();
                if let JsonValue::Array(items) = existing {
                    items.push(value);
                } else {
                    let first = std::mem::replace(existing, JsonValue::Null);
                    *existing = JsonValue::Array(vec![first, value]);
                }
            }
        }
    }

    if attributes.is_empty() && grouped.is_empty() {
        return if text.is_empty() {
            JsonValue::Object(Map::new())
        } else {
            JsonValue::String(text.to_string())
        };
    }

    let mut map = Map::new();
    for (key, value) in attributes {
        map.insert(format!("@{key}"), JsonValue::String(value));
    }
    if !text.is_empty() {
        map.insert("#text".to_string(), JsonValue::String(text.to_string()));
    }
    for (key, value) in grouped {
        map.insert(key, value);
    }
    JsonValue::Object(map)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn decodes_attributes_text_and_children() {
        let value = decode(
            r#"<root id="7" kind="demo"><name>Sol</name><item>a</item><item>b</item><empty/></root>"#,
        )
        .unwrap();
        let expected = json!({
            "root": {
                "@id": "7",
                "@kind": "demo",
                "name": "Sol",
                "item": ["a", "b"],
                "empty": {}
            }
        });
        assert_eq!(value, expected);
    }

    #[test]
    fn decodes_text_only_element_as_string() {
        assert_eq!(decode("<a>hello</a>").unwrap(), json!({ "a": "hello" }));
    }

    #[test]
    fn decodes_entities_and_cdata() {
        assert_eq!(
            decode("<a>x &amp; y &lt; z</a>").unwrap(),
            json!({ "a": "x & y < z" })
        );
        assert_eq!(
            decode("<a><![CDATA[<raw> & stuff]]></a>").unwrap(),
            json!({ "a": "<raw> & stuff" })
        );
    }

    #[test]
    fn decodes_attributes_on_empty_elements() {
        assert_eq!(
            decode(r#"<a b="1" c="two"/>"#).unwrap(),
            json!({ "a": { "@b": "1", "@c": "two" } })
        );
    }

    #[test]
    fn encodes_attributes_text_and_children() {
        let xml = encode(&json!({
            "root": { "@id": "7", "#text": "hi", "child": "leaf" }
        }))
        .unwrap();
        assert_eq!(xml, r#"<root id="7">hi<child>leaf</child></root>"#);
    }

    #[test]
    fn encodes_repeated_tags_from_arrays() {
        let xml = encode(&json!({ "root": { "item": ["a", "b"] } })).unwrap();
        assert_eq!(xml, "<root><item>a</item><item>b</item></root>");
    }

    #[test]
    fn escapes_text_and_attributes() {
        let xml = encode(&json!({
            "root": { "@attr": "a & b < c", "#text": "x & y < z" }
        }))
        .unwrap();
        assert!(xml.contains(r#"attr="a &amp; b &lt; c""#));
        assert!(xml.contains("x &amp; y &lt; z"));
    }

    #[test]
    fn roundtrips_document() {
        let original = json!({
            "root": {
                "@id": "7",
                "name": "Sol",
                "item": ["a", "b"],
                "nested": { "#text": "inner", "child": "leaf" }
            }
        });
        let encoded = encode(&original).unwrap();
        assert_eq!(decode(&encoded).unwrap(), original);
    }

    #[test]
    fn rejects_bad_documents() {
        assert!(encode(&json!({})).is_err());
        assert!(encode(&json!({ "a": {}, "b": {} })).is_err());
        assert!(encode(&json!(5)).is_err());
        assert!(decode("<a><b></a>").is_err());
        assert!(decode("not xml").is_err());
        assert!(decode("").is_err());
    }
}
