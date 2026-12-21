use mlua::prelude::*;

const HEX: &[u8; 16] = b"0123456789ABCDEF";

/**
    Returns whether a byte belongs to the RFC 3986 unreserved set.

    Unreserved characters are `ALPHA / DIGIT / "-" / "." / "_" / "~"`.
*/
fn is_unreserved(byte: u8) -> bool {
    matches!(
        byte,
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~'
    )
}

/**
    Percent-encodes bytes as an RFC 3986 URI component.

    Every byte outside the unreserved set becomes `%XX` with uppercase hex
    digits. Space becomes `%20`, never `+`.
*/
pub fn encode_component_bytes(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for &byte in input {
        if is_unreserved(byte) {
            out.push(byte);
        } else {
            out.push(b'%');
            out.push(HEX[usize::from(byte >> 4)]);
            out.push(HEX[usize::from(byte & 0x0F)]);
        }
    }
    out
}

pub fn encode(lua_string: LuaString, as_binary: bool) -> LuaResult<Vec<u8>> {
    if as_binary {
        Ok(urlencoding::encode_binary(&lua_string.as_bytes())
            .into_owned()
            .into_bytes())
    } else {
        Ok(urlencoding::encode(&lua_string.to_str()?)
            .into_owned()
            .into_bytes())
    }
}

/**
    Percent-encodes a string using the exact RFC 3986 component rules.

    Binary mode encodes the raw bytes as given; text mode first requires the
    input to be valid UTF-8 (the encoded bytes are the same either way for
    valid UTF-8, but text mode rejects invalid input instead of encoding it).
*/
pub fn encode_component(lua_string: LuaString, as_binary: bool) -> LuaResult<Vec<u8>> {
    if as_binary {
        Ok(encode_component_bytes(&lua_string.as_bytes()))
    } else {
        Ok(encode_component_bytes(lua_string.to_str()?.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreserved_matrix_is_preserved() {
        let unreserved = (b'A'..=b'Z')
            .chain(b'a'..=b'z')
            .chain(b'0'..=b'9')
            .chain(*b"-_.~");
        for byte in unreserved {
            assert_eq!(
                encode_component_bytes(&[byte]),
                vec![byte],
                "unreserved byte {byte:#04x} was encoded"
            );
        }
    }

    #[test]
    fn reserved_matrix_is_percent_encoded_with_uppercase_hex() {
        let cases: &[(u8, &[u8])] = &[
            (b' ', b"%20"),
            (b'!', b"%21"),
            (b'"', b"%22"),
            (b'#', b"%23"),
            (b'$', b"%24"),
            (b'%', b"%25"),
            (b'&', b"%26"),
            (b'\'', b"%27"),
            (b'(', b"%28"),
            (b')', b"%29"),
            (b'*', b"%2A"),
            (b'+', b"%2B"),
            (b',', b"%2C"),
            (b'/', b"%2F"),
            (b':', b"%3A"),
            (b';', b"%3B"),
            (b'<', b"%3C"),
            (b'=', b"%3D"),
            (b'>', b"%3E"),
            (b'?', b"%3F"),
            (b'@', b"%40"),
            (b'[', b"%5B"),
            (b'\\', b"%5C"),
            (b']', b"%5D"),
            (b'^', b"%5E"),
            (b'`', b"%60"),
            (b'{', b"%7B"),
            (b'|', b"%7C"),
            (b'}', b"%7D"),
        ];
        for (input, expected) in cases {
            assert_eq!(
                encode_component_bytes(&[*input]),
                expected.to_vec(),
                "reserved byte {input:#04x} encoded wrong"
            );
        }
    }

    #[test]
    fn non_ascii_is_encoded_per_utf8_byte() {
        assert_eq!(
            encode_component_bytes("🚀".as_bytes()),
            b"%F0%9F%9A%80".to_vec()
        );
        assert_eq!(encode_component_bytes("é".as_bytes()), b"%C3%A9".to_vec());
    }
}
