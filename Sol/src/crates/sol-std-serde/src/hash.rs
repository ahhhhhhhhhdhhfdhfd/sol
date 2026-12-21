use std::fmt::Write;

use bstr::BString;
use md5::Md5;
use mlua::prelude::*;

use blake3::Hasher as Blake3;
use sha1::Sha1;
use sha2::{Sha224, Sha256, Sha384, Sha512};
use sha3::{Sha3_224, Sha3_256, Sha3_384, Sha3_512};

pub struct HashOptions {
    algorithm: HashAlgorithm,
    message: BString,
    secret: Option<BString>,
    // seed: Option<BString>,
}

#[derive(Debug, Clone, Copy)]
enum HashAlgorithm {
    Md5,
    Sha1,
    // SHA-2 variants
    Sha2_224,
    Sha2_256,
    Sha2_384,
    Sha2_512,
    // SHA-3 variants
    Sha3_224,
    Sha3_256,
    Sha3_384,
    Sha3_512,
    // Blake3
    Blake3,
}

impl HashAlgorithm {
    pub const ALL: [Self; 11] = [
        Self::Md5,
        Self::Sha1,
        Self::Sha2_224,
        Self::Sha2_256,
        Self::Sha2_384,
        Self::Sha2_512,
        Self::Sha3_224,
        Self::Sha3_256,
        Self::Sha3_384,
        Self::Sha3_512,
        Self::Blake3,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Md5 => "md5",
            Self::Sha1 => "sha1",
            Self::Sha2_224 => "sha224",
            Self::Sha2_256 => "sha256",
            Self::Sha2_384 => "sha384",
            Self::Sha2_512 => "sha512",
            Self::Sha3_224 => "sha3-224",
            Self::Sha3_256 => "sha3-256",
            Self::Sha3_384 => "sha3-384",
            Self::Sha3_512 => "sha3-512",
            Self::Blake3 => "blake3",
        }
    }
}

impl HashOptions {
    /**
        Computes the hash for the `message` using whatever `algorithm` is
        contained within this struct and returns it as a string of hex digits.
    */
    #[inline]
    #[must_use = "hashing a message is useless without using the resulting hash"]
    pub fn hash(self) -> String {
        use digest::Digest;

        let message = self.message;
        match self.algorithm {
            HashAlgorithm::Md5 => to_hex(&Md5::digest(message)),
            HashAlgorithm::Sha1 => to_hex(&Sha1::digest(message)),
            HashAlgorithm::Sha2_224 => to_hex(&Sha224::digest(message)),
            HashAlgorithm::Sha2_256 => to_hex(&Sha256::digest(message)),
            HashAlgorithm::Sha2_384 => to_hex(&Sha384::digest(message)),
            HashAlgorithm::Sha2_512 => to_hex(&Sha512::digest(message)),

            HashAlgorithm::Sha3_224 => to_hex(&Sha3_224::digest(message)),
            HashAlgorithm::Sha3_256 => to_hex(&Sha3_256::digest(message)),
            HashAlgorithm::Sha3_384 => to_hex(&Sha3_384::digest(message)),
            HashAlgorithm::Sha3_512 => to_hex(&Sha3_512::digest(message)),

            HashAlgorithm::Blake3 => to_hex(&Blake3::digest(message)),
        }
    }

    /**
        Computes the HMAC for the `message` using whatever `algorithm` and
        `secret` are contained within this struct. The computed value is
        returned as a string of hex digits.

        # Errors

        If the `secret` is not provided or is otherwise invalid.
    */
    #[inline]
    pub fn hmac(self) -> LuaResult<String> {
        use hmac::{Hmac, KeyInit, Mac, SimpleHmac};

        let secret = self
            .secret
            .ok_or_else(|| LuaError::FromLuaConversionError {
                from: "nil",
                to: "string or buffer".to_string(),
                message: Some("Argument #3 missing or nil".to_string()),
            })?;

        /*
            These macros exist to remove what would ultimately be dozens of
            repeating lines. Essentially, there's several step to processing
            HMacs, which expands into the 3 lines you see below. However,
            the Hmac struct is specialized towards eager block-based processes.
            In order to support anything else, like sha3 and blake3, there's a
            second type named `SimpleHmac`. This results in duplicate macros
            like there are below.
        */
        macro_rules! hmac {
            ($Type:ty) => {{
                let mut mac: Hmac<$Type> = Hmac::new_from_slice(&secret).into_lua_err()?;
                mac.update(&self.message);
                to_hex(&mac.finalize().into_bytes())
            }};
        }
        macro_rules! hmac_no_blocks {
            ($Type:ty) => {{
                let mut mac: SimpleHmac<$Type> =
                    SimpleHmac::new_from_slice(&secret).into_lua_err()?;
                mac.update(&self.message);
                to_hex(&mac.finalize().into_bytes())
            }};
        }

        let hex = match self.algorithm {
            HashAlgorithm::Md5 => hmac!(Md5),
            HashAlgorithm::Sha1 => hmac!(Sha1),

            HashAlgorithm::Sha2_224 => hmac!(Sha224),
            HashAlgorithm::Sha2_256 => hmac!(Sha256),
            HashAlgorithm::Sha2_384 => hmac!(Sha384),
            HashAlgorithm::Sha2_512 => hmac!(Sha512),

            HashAlgorithm::Sha3_224 => hmac_no_blocks!(Sha3_224),
            HashAlgorithm::Sha3_256 => hmac_no_blocks!(Sha3_256),
            HashAlgorithm::Sha3_384 => hmac_no_blocks!(Sha3_384),
            HashAlgorithm::Sha3_512 => hmac_no_blocks!(Sha3_512),

            HashAlgorithm::Blake3 => hmac_no_blocks!(Blake3),
        };
        Ok(hex)
    }
}

/// Lowercase hex rendering of a digest, sized exactly once.
fn to_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut output, b| {
            let _ = write!(output, "{b:02x}");
            output
        })
}

impl FromLua for HashAlgorithm {
    fn from_lua(value: LuaValue, _lua: &Lua) -> LuaResult<Self> {
        if let LuaValue::String(str) = value {
            /*
                Casing tends to vary for algorithms, so rather than force
                people to remember it we'll just accept any casing.
            */
            let str = str.to_str()?.to_ascii_lowercase();
            match str.as_str() {
                "md5" => Ok(Self::Md5),
                "sha1" => Ok(Self::Sha1),

                "sha2-224" | "sha2_224" | "sha224" => Ok(Self::Sha2_224),
                "sha2-256" | "sha2_256" | "sha256" => Ok(Self::Sha2_256),
                "sha2-384" | "sha2_384" | "sha384" => Ok(Self::Sha2_384),
                "sha2-512" | "sha2_512" | "sha512" => Ok(Self::Sha2_512),

                "sha3-224" | "sha3_224" => Ok(Self::Sha3_224),
                "sha3-256" | "sha3_256" => Ok(Self::Sha3_256),
                "sha3-384" | "sha3_384" => Ok(Self::Sha3_384),
                "sha3-512" | "sha3_512" => Ok(Self::Sha3_512),

                "blake3" => Ok(Self::Blake3),

                _ => Err(LuaError::FromLuaConversionError {
                    from: "string",
                    to: "HashAlgorithm".to_string(),
                    message: Some(format!(
                        "Invalid hashing algorithm '{str}', valid kinds are:\n{}",
                        HashAlgorithm::ALL
                            .into_iter()
                            .map(HashAlgorithm::name)
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                }),
            }
        } else {
            Err(LuaError::FromLuaConversionError {
                from: value.type_name(),
                to: "HashAlgorithm".to_string(),
                message: None,
            })
        }
    }
}

impl FromLuaMulti for HashOptions {
    fn from_lua_multi(mut values: LuaMultiValue, lua: &Lua) -> LuaResult<Self> {
        let algorithm = values
            .pop_front()
            .map(|value| HashAlgorithm::from_lua(value, lua))
            .transpose()?
            .ok_or_else(|| LuaError::FromLuaConversionError {
                from: "nil",
                to: "HashOptions".to_string(),
                message: Some("Argument #1 missing or nil".to_string()),
            })?;
        let message = values
            .pop_front()
            .map(|value| BString::from_lua(value, lua))
            .transpose()?
            .ok_or_else(|| LuaError::FromLuaConversionError {
                from: "nil",
                to: "string or buffer".to_string(),
                message: Some("Argument #2 missing or nil".to_string()),
            })?;
        let secret = values
            .pop_front()
            .map(|value| BString::from_lua(value, lua))
            .transpose()?;
        // let seed = values
        //     .pop_front()
        //     .map(|value| BString::from_lua(value, lua))
        //     .transpose()?;

        Ok(HashOptions {
            algorithm,
            message,
            secret,
            // seed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(algorithm: HashAlgorithm, message: &[u8]) -> String {
        HashOptions {
            algorithm,
            message: message.into(),
            secret: None,
        }
        .hash()
    }

    #[test]
    fn known_digests_of_abc() {
        assert_eq!(
            hash(HashAlgorithm::Md5, b"abc"),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            hash(HashAlgorithm::Sha1, b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hash(HashAlgorithm::Sha2_224, b"abc"),
            "23097d223405d8228642a477bda255b32aadbce4bda0b3f7e36c9da7"
        );
        assert_eq!(
            hash(HashAlgorithm::Sha2_256, b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hash(HashAlgorithm::Sha2_384, b"abc"),
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7"
        );
        assert_eq!(
            hash(HashAlgorithm::Sha2_512, b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(
            hash(HashAlgorithm::Sha3_256, b"abc"),
            "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
        );
        assert_eq!(
            hash(HashAlgorithm::Blake3, b"abc"),
            "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85"
        );
    }

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        let options = HashOptions {
            algorithm: HashAlgorithm::Sha2_256,
            message: b"what do ya want for nothing?".as_slice().into(),
            secret: Some(b"Jefe".as_slice().into()),
        };
        assert_eq!(
            options.hmac().unwrap(),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn hmac_requires_a_secret() {
        let options = HashOptions {
            algorithm: HashAlgorithm::Sha1,
            message: b"msg".as_slice().into(),
            secret: None,
        };
        assert!(options.hmac().is_err());
    }
}
