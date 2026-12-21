use std::fmt;
use std::io;

use base64::Engine as _;
use base64::engine::general_purpose;
use bstr::BString;
use mlua::prelude::*;

use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserializer as _, Serialize as _};
use serde_json::Value as JsonValue;
use serde_json::ser::{CharEscape, CompactFormatter, Formatter, PrettyFormatter};
use serde_yaml2::wrapper::YamlNodeWrapper as YamlValue;
use toml::Value as TomlValue;

use crate::xml;

// NOTE: These are options for going from other format -> lua ("serializing" lua values)
const LUA_SERIALIZE_OPTIONS: LuaSerializeOptions = LuaSerializeOptions::new()
    .set_array_metatable(false)
    .serialize_none_to_null(false)
    .serialize_unit_to_null(false);

// NOTE: These are options for going from lua -> other format ("deserializing" lua values)
const LUA_DESERIALIZE_OPTIONS: LuaDeserializeOptions = LuaDeserializeOptions::new()
    .sort_keys(true)
    .deny_recursive_tables(false)
    .deny_unsupported_types(true);

/**
    An encoding and decoding format supported by Sol.

    Encode / decode in this case is synonymous with serialize / deserialize.
*/
#[derive(Debug, Clone, Copy)]
pub enum EncodeDecodeFormat {
    Json,
    JsonC,
    Yaml,
    Toml,
    Xml,
    Base64,
    Base64Url,
    Hex,
}

impl FromLua for EncodeDecodeFormat {
    fn from_lua(value: LuaValue, _: &Lua) -> LuaResult<Self> {
        if let LuaValue::String(s) = &value {
            match s.to_string_lossy().to_ascii_lowercase().trim() {
                "json" => Ok(Self::Json),
                "jsonc" => Ok(Self::JsonC),
                "yaml" => Ok(Self::Yaml),
                "toml" => Ok(Self::Toml),
                "xml" => Ok(Self::Xml),
                "base64" => Ok(Self::Base64),
                "base64url" | "base64-url" | "base64_url" => Ok(Self::Base64Url),
                "hex" => Ok(Self::Hex),
                kind => Err(LuaError::FromLuaConversionError {
                    from: value.type_name(),
                    to: "EncodeDecodeFormat".to_string(),
                    message: Some(format!(
                        "Invalid format '{kind}', valid formats are:  base64, base64url, hex, json, jsonc, toml, xml, yaml"
                    )),
                }),
            }
        } else {
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "EncodeDecodeFormat".to_string(),
                message: None,
            })
        }
    }
}

/**
    Configuration for encoding and decoding values.

    Encoding / decoding in this case is synonymous with serialize / deserialize.
*/
#[derive(Debug, Clone, Copy)]
pub struct EncodeDecodeConfig {
    pub format: EncodeDecodeFormat,
    pub pretty: bool,
}

impl From<EncodeDecodeFormat> for EncodeDecodeConfig {
    fn from(format: EncodeDecodeFormat) -> Self {
        Self {
            format,
            pretty: false,
        }
    }
}

impl From<(EncodeDecodeFormat, bool)> for EncodeDecodeConfig {
    fn from(value: (EncodeDecodeFormat, bool)) -> Self {
        Self {
            format: value.0,
            pretty: value.1,
        }
    }
}

/**
    Encodes / serializes the given value into a string, using the specified configuration.

    # Errors

    Errors when the encoding fails.
*/
pub fn encode(value: LuaValue, lua: &Lua, config: EncodeDecodeConfig) -> LuaResult<LuaString> {
    // Binary-to-text encodings take raw bytes instead of a serializable value.
    if matches!(
        config.format,
        EncodeDecodeFormat::Base64 | EncodeDecodeFormat::Base64Url | EncodeDecodeFormat::Hex
    ) {
        let input = BString::from_lua(value, lua)?;
        let text = match config.format {
            EncodeDecodeFormat::Base64 => encode_base64(&input, false),
            EncodeDecodeFormat::Base64Url => encode_base64(&input, true),
            EncodeDecodeFormat::Hex => encode_hex(&input).into_bytes(),
            _ => unreachable!(),
        };
        return lua.create_string(text);
    }

    let bytes = match config.format {
        EncodeDecodeFormat::Json => match encode_json_fast(&value, config.pretty) {
            Ok(bytes) => bytes,
            // The fast path only bails on shapes the legacy path defines
            // (byte strings, non-string keys, ...). Re-run it so the exact
            // old error - or, if it succeeds, the exact old bytes - is kept.
            Err(_) => {
                let serialized: JsonValue = lua.from_value_with(value, LUA_DESERIALIZE_OPTIONS)?;
                if config.pretty {
                    serde_json::to_vec_pretty(&serialized).into_lua_err()?
                } else {
                    serde_json::to_vec(&serialized).into_lua_err()?
                }
            }
        },
        EncodeDecodeFormat::JsonC => {
            let serialized: JsonValue = lua.from_value_with(value, LUA_DESERIALIZE_OPTIONS)?;
            if config.pretty {
                serde_json::to_vec_pretty(&serialized).into_lua_err()?
            } else {
                serde_json::to_vec(&serialized).into_lua_err()?
            }
        }
        EncodeDecodeFormat::Yaml => {
            let serialized: YamlValue = lua.from_value_with(value, LUA_DESERIALIZE_OPTIONS)?;
            serde_yaml2::to_string(serialized)
                .into_lua_err()?
                .into_bytes()
        }
        EncodeDecodeFormat::Toml => {
            let serialized: TomlValue = lua.from_value_with(value, LUA_DESERIALIZE_OPTIONS)?;
            let s = if config.pretty {
                toml::to_string_pretty(&serialized).into_lua_err()?
            } else {
                toml::to_string(&serialized).into_lua_err()?
            };
            s.into_bytes()
        }
        EncodeDecodeFormat::Xml => {
            let serialized: JsonValue = lua.from_value_with(value, LUA_DESERIALIZE_OPTIONS)?;
            xml::encode(&serialized)?.into_bytes()
        }
        EncodeDecodeFormat::Base64 | EncodeDecodeFormat::Base64Url | EncodeDecodeFormat::Hex => {
            unreachable!()
        }
    };
    lua.create_string(bytes)
}

/**
    Decodes / deserializes the given string into a value, using the specified configuration.

    # Errors

    Errors when the decoding fails.
*/
pub fn decode(
    bytes: impl AsRef<[u8]>,
    lua: &Lua,
    config: EncodeDecodeConfig,
) -> LuaResult<LuaValue> {
    let bytes = bytes.as_ref();
    match config.format {
        EncodeDecodeFormat::Json => match decode_json_fast(bytes, lua) {
            Ok(value) => Ok(value),
            // Same as encode: the legacy path owns the error surface.
            Err(_) => {
                let value: JsonValue = serde_json::from_slice(bytes).into_lua_err()?;
                lua.to_value_with(&value, LUA_SERIALIZE_OPTIONS)
            }
        },
        EncodeDecodeFormat::JsonC => {
            // Borrow the input as `&str` instead of copying it into a String.
            let string: &str = std::str::from_utf8(bytes).into_lua_err()?;
            let value: JsonValue =
                jsonc_parser::parse_to_serde_value(string, &jsonc_parser::ParseOptions::default())
                    .into_lua_err()?;
            lua.to_value_with(&value, LUA_SERIALIZE_OPTIONS)
        }
        EncodeDecodeFormat::Yaml => {
            let string: &str = std::str::from_utf8(bytes).into_lua_err()?;
            let value: YamlValue = serde_yaml2::from_str(string).into_lua_err()?;
            lua.to_value_with(&value, LUA_SERIALIZE_OPTIONS)
        }
        EncodeDecodeFormat::Toml => {
            if let Ok(s) = std::str::from_utf8(bytes) {
                let value: TomlValue = toml::from_str(s).into_lua_err()?;
                lua.to_value_with(&value, LUA_SERIALIZE_OPTIONS)
            } else {
                Err(LuaError::RuntimeError(
                    "TOML must be valid utf-8".to_string(),
                ))
            }
        }
        EncodeDecodeFormat::Xml => {
            let string: &str = std::str::from_utf8(bytes).into_lua_err()?;
            let value = xml::decode(string)?;
            lua.to_value_with(&value, LUA_SERIALIZE_OPTIONS)
        }
        EncodeDecodeFormat::Base64 => {
            let decoded = decode_base64(bytes, false)?;
            Ok(LuaValue::String(lua.create_string(decoded)?))
        }
        EncodeDecodeFormat::Base64Url => {
            let decoded = decode_base64(bytes, true)?;
            Ok(LuaValue::String(lua.create_string(decoded)?))
        }
        EncodeDecodeFormat::Hex => {
            let decoded = decode_hex(bytes)?;
            Ok(LuaValue::String(lua.create_string(decoded)?))
        }
    }
}

// JSON fast paths -----------------------------------------------------------
//
// Both directions stream straight between Lua and serde_json instead of
// materializing an intermediate `serde_json::Value` tree. The Lua-side
// options are the same as the legacy paths, so the traversal order, key
// sorting, skipped values and number conversions match exactly. Whenever the
// direct path fails, the caller falls back to the legacy path, which stays
// the single source of truth for error messages.

fn encode_json_fast(value: &LuaValue, pretty: bool) -> Result<Vec<u8>, serde_json::Error> {
    let serializable = value
        .to_serializable()
        .sort_keys(true)
        .deny_recursive_tables(false)
        .deny_unsupported_types(true);
    let mut out = Vec::new();
    if pretty {
        let mut serializer = serde_json::Serializer::with_formatter(
            &mut out,
            JsonGuardFormatter::new(PrettyFormatter::new()),
        );
        serializable.serialize(&mut serializer)?;
    } else {
        let mut serializer = serde_json::Serializer::with_formatter(
            &mut out,
            JsonGuardFormatter::new(CompactFormatter),
        );
        serializable.serialize(&mut serializer)?;
    }
    Ok(out)
}

fn decode_json_fast(bytes: &[u8], lua: &Lua) -> Result<LuaValue, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let value = deserializer.deserialize_any(JsonToLua { lua })?;
    deserializer.end()?;
    Ok(value)
}

/// Builds the Lua value for a JSON document while serde_json streams it.
#[derive(Clone, Copy)]
struct JsonToLua<'a> {
    lua: &'a Lua,
}

impl<'de> DeserializeSeed<'de> for JsonToLua<'_> {
    type Value = LuaValue;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for JsonToLua<'_> {
    type Value = LuaValue;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(LuaValue::Boolean(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        value.into_lua(self.lua).map_err(E::custom)
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        value.into_lua(self.lua).map_err(E::custom)
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        value.into_lua(self.lua).map_err(E::custom)
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.lua
            .create_string(value)
            .map(LuaValue::String)
            .map_err(E::custom)
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.visit_str(&value)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(LuaValue::Nil)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let len = seq.size_hint().unwrap_or(0);
        let table = self
            .lua
            .create_table_with_capacity(len, 0)
            .map_err(serde::de::Error::custom)?;
        let mut index = 0;
        while let Some(value) = seq.next_element_seed(self)? {
            index += 1;
            table
                .raw_seti(index, value)
                .map_err(serde::de::Error::custom)?;
        }
        Ok(LuaValue::Table(table))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        // serde_json never knows an object's key count up front, so the hash
        // part would otherwise grow by repeated rehashes (each one reinserting
        // every existing key). A small default capacity covers the common
        // short object without paying more than one growth step for big ones.
        let len = map.size_hint().unwrap_or(8);
        let table = self
            .lua
            .create_table_with_capacity(0, len)
            .map_err(serde::de::Error::custom)?;
        while let Some(key) = map.next_key_seed(self)? {
            let value = map.next_value_seed(self)?;
            table
                .raw_set(key, value)
                .map_err(serde::de::Error::custom)?;
        }
        Ok(LuaValue::Table(table))
    }
}

/// Wraps a [`Formatter`] and makes serde_json fail on shapes the legacy
/// `serde_json::Value` path could not represent: byte arrays and non-string
/// object keys. The caller then falls back to the legacy path, which keeps
/// the exact old error (or output) for those cases.
struct JsonGuardFormatter<F> {
    inner: F,
    in_key: bool,
}

impl<F> JsonGuardFormatter<F> {
    fn new(inner: F) -> Self {
        Self {
            inner,
            in_key: false,
        }
    }
}

fn guarded() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "unsupported JSON shape")
}

macro_rules! delegate_formatter {
    ($($method:ident($($arg:ident: $ty:ty),*);)*) => {
        $(
            #[inline]
            fn $method<W>(&mut self, writer: &mut W $(, $arg: $ty)*) -> io::Result<()>
            where
                W: ?Sized + io::Write,
            {
                self.inner.$method(writer $(, $arg)*)
            }
        )*
    };
}

macro_rules! guard_formatter_scalar {
    ($($method:ident($ty:ty)),* $(,)?) => {
        $(
            #[inline]
            fn $method<W>(&mut self, writer: &mut W, value: $ty) -> io::Result<()>
            where
                W: ?Sized + io::Write,
            {
                if self.in_key {
                    return Err(guarded());
                }
                self.inner.$method(writer, value)
            }
        )*
    };
}

impl<F: Formatter> Formatter for JsonGuardFormatter<F> {
    delegate_formatter! {
        write_null();
        write_number_str(value: &str);
        begin_string();
        end_string();
        write_string_fragment(fragment: &str);
        write_char_escape(char_escape: CharEscape);
        begin_array();
        end_array();
        begin_array_value(first: bool);
        end_array_value();
        begin_object();
        end_object();
        begin_object_value();
        end_object_value();
        write_raw_fragment(fragment: &str);
    }

    guard_formatter_scalar! {
        write_bool(bool),
        write_i8(i8),
        write_i16(i16),
        write_i32(i32),
        write_i64(i64),
        write_i128(i128),
        write_u8(u8),
        write_u16(u16),
        write_u32(u32),
        write_u64(u64),
        write_u128(u128),
        write_f64(f64),
    }

    #[inline]
    fn write_f32<W>(&mut self, writer: &mut W, value: f32) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        if self.in_key {
            return Err(guarded());
        }
        // Lua vectors hold f32 components, but the legacy path widened them
        // to f64 before formatting; widening here keeps the exact digits.
        self.inner.write_f64(writer, f64::from(value))
    }

    #[inline]
    fn begin_object_key<W>(&mut self, writer: &mut W, first: bool) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.in_key = true;
        self.inner.begin_object_key(writer, first)
    }

    #[inline]
    fn end_object_key<W>(&mut self, writer: &mut W) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        self.in_key = false;
        self.inner.end_object_key(writer)
    }

    #[inline]
    fn write_byte_array<W>(&mut self, _writer: &mut W, _value: &[u8]) -> io::Result<()>
    where
        W: ?Sized + io::Write,
    {
        Err(guarded())
    }
}

fn encode_base64(input: &[u8], url_safe: bool) -> Vec<u8> {
    let engine = if url_safe {
        &general_purpose::URL_SAFE
    } else {
        &general_purpose::STANDARD
    };
    // `Engine::encode` builds an intermediate String that the caller then
    // copies into a Lua string; writing into the final buffer removes that
    // allocation and copy.
    let mut out = vec![
        0;
        base64::encoded_len(input.len(), true)
            .expect("encoded length overflows only at usize::MAX bytes")
    ];
    let len = engine
        .encode_slice(input, &mut out)
        .expect("output buffer is sized for the encoded input");
    out.truncate(len);
    out
}

fn decode_base64(input: &[u8], url_safe: bool) -> LuaResult<Vec<u8>> {
    let (padded, no_pad) = if url_safe {
        (
            &general_purpose::URL_SAFE,
            &general_purpose::URL_SAFE_NO_PAD,
        )
    } else {
        (
            &general_purpose::STANDARD,
            &general_purpose::STANDARD_NO_PAD,
        )
    };
    // Fast path: clean input decodes without a whitespace scan of the
    // whole payload. Only a failed first attempt pays for the cleanup.
    if let Ok(decoded) = padded.decode(input) {
        return Ok(decoded);
    }
    // Tolerate line breaks and other ASCII whitespace in encoded input.
    let cleaned: Vec<u8> = input
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    padded
        .decode(&cleaned)
        .or_else(|_| no_pad.decode(&cleaned))
        .into_lua_err()
}

fn encode_hex(input: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    // One table lookup per nibble instead of a `write!` through the fmt
    // machinery for every single byte.
    let mut out = String::with_capacity(input.len() * 2);
    for &byte in input {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0F)]));
    }
    out
}

fn decode_hex(input: &[u8]) -> LuaResult<Vec<u8>> {
    // Tolerate embedded whitespace without copying when there is none.
    let cleaned_storage;
    let cleaned: &[u8] = if input.iter().any(u8::is_ascii_whitespace) {
        cleaned_storage = input
            .iter()
            .copied()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect::<Vec<u8>>();
        &cleaned_storage
    } else {
        input
    };
    if !cleaned.len().is_multiple_of(2) {
        return Err(LuaError::RuntimeError(
            "hex input must contain an even number of digits".to_string(),
        ));
    }
    let mut output = Vec::with_capacity(cleaned.len() / 2);
    for pair in cleaned.chunks_exact(2) {
        let high = hex_value(pair[0])?;
        let low = hex_value(pair[1])?;
        output.push((high << 4) | low);
    }
    Ok(output)
}

fn hex_value(byte: u8) -> LuaResult<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        other => Err(LuaError::RuntimeError(format!(
            "invalid hex digit '{}'",
            char::from(other)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;

    use super::*;

    #[test]
    #[ignore = "perf probe, run explicitly"]
    fn json_decode_perf_probe() {
        let Ok(path) = std::env::var("SOL_JSON_BENCH") else {
            return;
        };
        let data = std::fs::read(&path).unwrap();
        let lua = Lua::new();
        let cfg = EncodeDecodeConfig::from(EncodeDecodeFormat::Json);
        let _ = decode(&data, &lua, cfg).unwrap();
        let mut best = f64::MAX;
        let mut mem = 0;
        for _ in 0..5 {
            let t0 = std::time::Instant::now();
            let v = decode(&data, &lua, cfg).unwrap();
            let dt = t0.elapsed().as_secs_f64();
            if dt < best {
                best = dt;
            }
            mem = lua.used_memory();
            drop(v);
            lua.gc_collect().unwrap();
        }
        println!(
            "PERF decode {} bytes: {:.2} ms (live mem {} KB)",
            data.len(),
            best * 1000.0,
            mem / 1024
        );
    }

    #[test]
    fn base64_roundtrips_binary() {
        let payload: Vec<u8> = (0..=255).collect();
        for url_safe in [false, true] {
            let encoded = encode_base64(&payload, url_safe);
            assert_eq!(decode_base64(&encoded, url_safe).unwrap(), payload);
        }
    }

    #[test]
    fn base64_alphabets_differ() {
        let payload = [0xFB, 0xFF];
        assert_eq!(encode_base64(&payload, false), b"+/8=".to_vec());
        assert_eq!(encode_base64(&payload, true), b"-_8=".to_vec());
    }

    #[test]
    fn base64_tolerates_whitespace_and_missing_padding() {
        assert_eq!(
            decode_base64(b"aGVs\nbG8=", false).unwrap(),
            b"hello".to_vec()
        );
        assert_eq!(decode_base64(b"aGVsbG8", false).unwrap(), b"hello".to_vec());
    }

    #[test]
    fn base64_rejects_garbage() {
        assert!(decode_base64(b"!!!!", false).is_err());
    }

    #[test]
    fn hex_roundtrips_binary() {
        let payload: Vec<u8> = (0..=255).collect();
        let encoded = encode_hex(&payload);
        assert_eq!(encoded.len(), payload.len() * 2);
        assert_eq!(decode_hex(encoded.as_bytes()).unwrap(), payload);
    }

    #[test]
    fn hex_accepts_both_cases() {
        assert_eq!(decode_hex(b"0a0B").unwrap(), vec![0x0A, 0x0B]);
    }

    #[test]
    fn hex_rejects_bad_input() {
        assert!(decode_hex(b"abc").is_err());
        assert!(decode_hex(b"zz").is_err());
    }
}
