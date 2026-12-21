//! Fast non-cryptographic 128-bit hash for local cache keys and headers.
//!
//! The bytecode caches (main chunk and `require`) verify their payloads and
//! derive their file names with this hash. They used to use SHA-256, which is
//! cryptographic strength nobody needs here: the payload check only has to
//! catch truncation and bit rot in a file the same process just wrote, and the
//! key only has to separate different sources on one machine. On a large
//! chunk the source and the cached bytecode are both hashed on every warm
//! run, and SHA-256 was a measurable slice of that time while xxHash64 runs
//! at several GB/s.
//!
//! 128 bits are kept for the key so accidental collisions between different
//! modules stay practically impossible: two xxHash64 passes with different
//! seeds are concatenated.

const PRIME1: u64 = 0x9E37_79B1_85EB_CA87;
const PRIME2: u64 = 0xC2B2_AE3D_27D4_EB4F;
const PRIME3: u64 = 0x1656_67B1_9E37_79F9;
const PRIME4: u64 = 0x85EB_CA77_C2B2_AE63;
const PRIME5: u64 = 0x27D4_EB2F_1656_67C5;

/// Seed of the second 64-bit pass, so both halves are independent.
const SEED2: u64 = 0x9E37_79B9_7F4A_7C15;

#[inline]
fn read_u64(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes([
        data[at],
        data[at + 1],
        data[at + 2],
        data[at + 3],
        data[at + 4],
        data[at + 5],
        data[at + 6],
        data[at + 7],
    ])
}

#[inline]
fn read_u32(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

#[inline]
fn round(acc: u64, input: u64) -> u64 {
    acc.wrapping_add(input.wrapping_mul(PRIME2))
        .rotate_left(31)
        .wrapping_mul(PRIME1)
}

#[inline]
fn merge_round(acc: u64, value: u64) -> u64 {
    (acc ^ round(0, value))
        .wrapping_mul(PRIME1)
        .wrapping_add(PRIME4)
}

fn xxh64(data: &[u8], seed: u64) -> u64 {
    let len = data.len();
    let mut at = 0;
    let mut hash;

    if len >= 32 {
        let mut v1 = seed.wrapping_add(PRIME1).wrapping_add(PRIME2);
        let mut v2 = seed.wrapping_add(PRIME2);
        let mut v3 = seed;
        let mut v4 = seed.wrapping_sub(PRIME1);
        while at + 32 <= len {
            v1 = round(v1, read_u64(data, at));
            v2 = round(v2, read_u64(data, at + 8));
            v3 = round(v3, read_u64(data, at + 16));
            v4 = round(v4, read_u64(data, at + 24));
            at += 32;
        }
        hash = v1
            .rotate_left(1)
            .wrapping_add(v2.rotate_left(7))
            .wrapping_add(v3.rotate_left(12))
            .wrapping_add(v4.rotate_left(18));
        hash = merge_round(hash, v1);
        hash = merge_round(hash, v2);
        hash = merge_round(hash, v3);
        hash = merge_round(hash, v4);
    } else {
        hash = seed.wrapping_add(PRIME5);
    }

    hash = hash.wrapping_add(len as u64);

    while at + 8 <= len {
        hash ^= round(0, read_u64(data, at));
        hash = hash
            .rotate_left(27)
            .wrapping_mul(PRIME1)
            .wrapping_add(PRIME4);
        at += 8;
    }
    if at + 4 <= len {
        hash ^= u64::from(read_u32(data, at)).wrapping_mul(PRIME1);
        hash = hash
            .rotate_left(23)
            .wrapping_mul(PRIME2)
            .wrapping_add(PRIME3);
        at += 4;
    }
    while at < len {
        hash ^= u64::from(data[at]).wrapping_mul(PRIME5);
        hash = hash.rotate_left(11).wrapping_mul(PRIME1);
        at += 1;
    }

    // Final avalanche (xxHash64).
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(PRIME2);
    hash ^= hash >> 29;
    hash = hash.wrapping_mul(PRIME3);
    hash ^= hash >> 32;
    hash
}

/// Returns the 128-bit hash of `data` as 32 lowercase hex characters.
pub fn fast_hash128_hex(data: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut hex = String::with_capacity(32);
    let _ = write!(hex, "{:016x}{:016x}", xxh64(data, 0), xxh64(data, SEED2));
    hex
}

#[cfg(test)]
mod tests {
    use super::xxh64;

    /// Reference vectors for the first half of the 128-bit hash (xxHash64
    /// with seed 0), from the xxHash specification.
    #[test]
    fn xxh64_matches_reference_vectors() {
        assert_eq!(xxh64(b"", 0), 0xEF46_DB37_51D8_E999);
        assert_eq!(xxh64(b"a", 0), 0xD24E_C4F1_A98C_6E5B);
        assert_eq!(xxh64(b"abc", 0), 0x44BC_2CF5_AD77_0999);
        assert_eq!(
            xxh64(b"Nobody inspects the spammish repetition", 0),
            0xFBCE_A83C_8A37_8BF1
        );
    }
}
