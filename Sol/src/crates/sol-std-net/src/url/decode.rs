use mlua::prelude::*;

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/**
    Decodes `%XX` sequences in bytes.

    This is plain RFC 3986 percent-decoding: `+` stays `+` (it is only a space
    in `application/x-www-form-urlencoded`). Truncated or non-hex sequences are
    an error naming the byte offset, never silently passed through.
*/
pub fn decode_component_bytes(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input[index] == b'%' {
            let high = input.get(index + 1).copied().and_then(hex_value);
            let low = input.get(index + 2).copied().and_then(hex_value);
            match (high, low) {
                (Some(high), Some(low)) => {
                    out.push((high << 4) | low);
                    index += 3;
                }
                _ => return Err(format!("invalid percent-encoding at byte {index}")),
            }
        } else {
            out.push(input[index]);
            index += 1;
        }
    }
    Ok(out)
}

pub fn decode(lua_string: LuaString, as_binary: bool) -> LuaResult<Vec<u8>> {
    if as_binary {
        Ok(urlencoding::decode_binary(&lua_string.as_bytes()).into_owned())
    } else {
        Ok(urlencoding::decode(&lua_string.to_str()?)
            .map_err(|e| LuaError::RuntimeError(format!("Encountered invalid encoding - {e}")))?
            .into_owned()
            .into_bytes())
    }
}

/**
    Decodes an RFC 3986 percent-encoded component.

    In text mode the decoded bytes must be valid UTF-8. In binary mode any
    bytes are accepted.
*/
pub fn decode_component(lua_string: LuaString, as_binary: bool) -> LuaResult<Vec<u8>> {
    let decoded = decode_component_bytes(&lua_string.as_bytes())
        .map_err(|err| LuaError::RuntimeError(format!("Encountered invalid encoding - {err}")))?;

    if as_binary {
        Ok(decoded)
    } else {
        String::from_utf8(decoded)
            .map(String::into_bytes)
            .map_err(|err| LuaError::RuntimeError(format!("Encountered invalid utf-8 - {err}")))
    }
}

#[cfg(test)]
mod tests {
    use crate::url::encode::encode_component_bytes;

    use super::*;

    #[test]
    fn decodes_percent_sequences_case_insensitively() {
        assert_eq!(
            decode_component_bytes(b"%2f%3F%41").unwrap(),
            b"/?A".to_vec()
        );
    }

    #[test]
    fn plus_stays_literal() {
        assert_eq!(decode_component_bytes(b"a+b").unwrap(), b"a+b".to_vec());
    }

    #[test]
    fn rejects_truncated_or_non_hex() {
        for input in [&b"%"[..], b"%2", b"%zz", b"%2G", b"%G0"] {
            let err = decode_component_bytes(input).unwrap_err();
            assert!(err.contains("invalid percent-encoding"), "{err}");
        }
    }

    #[test]
    fn round_trips_with_encoder() {
        let sample = b"a b/c?d=e&f#g+ \xF0\x9F\x9A\x80";
        let encoded = encode_component_bytes(sample);
        assert_eq!(decode_component_bytes(&encoded).unwrap(), sample.to_vec());
    }
}
