//! `identity/secrets.ts`: the three secrets the organisation's front door deals in, and what is
//! kept of each (EO-323). A password is scrypt over a per-row salt (`scrypt$<salt>$<key>`, both
//! halves base64url, Node's default N=16384, r=8, p=1, 64 bytes); an invitation code and a device
//! token are SHA-256, hex.
//!
//! scrypt is RFC 7914 written out here over the HMAC-SHA-256 the core already has (`hmac`,
//! `sha2`), rather than a crate the lock does not hold: PBKDF2 with one iteration, and ROMix over
//! Salsa20/8.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

/// `SECRET_BYTES`: 256 bits.
const SECRET_BYTES: usize = 32;

/// `SCRYPT_OPTIONS` and `SCRYPT_KEY_BYTES`.
const SCRYPT_N: usize = 16_384;
const SCRYPT_R: usize = 8;
const SCRYPT_P: usize = 1;
const SCRYPT_KEY_BYTES: usize = 64;

/// `INVITATION_LIFETIME_MS`: a week.
pub const INVITATION_LIFETIME_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// `randomBytes(n)`.
pub fn random_bytes(n: usize) -> Vec<u8> {
    use rand::RngCore as _;
    let mut bytes = vec![0_u8; n];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes
}

/// `mintSecret()`: 32 random bytes, base64url.
pub fn mint_secret() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes(SECRET_BYTES))
}

/// `hashSecret(secret)`: SHA-256, hex.
pub fn hash_secret(secret: &str) -> String {
    Sha256::digest(secret.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// `secretMatches(presented, storedHash)`, in constant time.
pub fn secret_matches(presented: &str, stored_hash: Option<&str>) -> bool {
    let Some(stored) = stored_hash.filter(|stored| !stored.is_empty()) else {
        return false;
    };
    constant_time_eq(hash_secret(presented).as_bytes(), stored.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b)
        .fold(0_u8, |difference, (x, y)| difference | (x ^ y))
        == 0
}

/// `hashPassword(password)` over `salt` (sixteen random bytes where it is not a replay's).
pub fn hash_password(password: &str, salt: &[u8]) -> String {
    let key = scrypt(password.as_bytes(), salt, SCRYPT_KEY_BYTES);
    format!(
        "scrypt${}${}",
        URL_SAFE_NO_PAD.encode(salt),
        URL_SAFE_NO_PAD.encode(key)
    )
}

/// Node's `Buffer.from(text, "base64url")`, which skips what it cannot read rather than failing.
fn from_base64url(text: &str) -> Vec<u8> {
    let kept: String = text
        .chars()
        .map(|c| match c {
            '+' => '-',
            '/' => '_',
            other => other,
        })
        .take_while(|c| *c != '=')
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    // A dangling single character carries no whole byte.
    let usable = if kept.len() % 4 == 1 {
        &kept[..kept.len() - 1]
    } else {
        &kept[..]
    };
    URL_SAFE_NO_PAD.decode(usable).unwrap_or_default()
}

/// `passwordMatches(password, stored)`.
pub fn password_matches(password: &str, stored: Option<&str>) -> bool {
    let Some(stored) = stored else {
        return false;
    };
    let mut parts = stored.split('$');
    let (Some(scheme), Some(salt), Some(key)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    if scheme != "scrypt" {
        return false;
    }
    let expected = from_base64url(key);
    // `scryptSync` answers an empty key for a length of nothing, and two empty buffers are equal.
    if expected.is_empty() {
        return true;
    }
    let derived = scrypt(password.as_bytes(), &from_base64url(salt), expected.len());
    constant_time_eq(&derived, &expected)
}

/// PBKDF2-HMAC-SHA-256 with one iteration.
fn pbkdf2_once(password: &[u8], salt: &[u8], length: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(length);
    let mut block = 1_u32;
    while out.len() < length {
        let mut mac = Hmac::<Sha256>::new_from_slice(password).expect("HMAC takes any key");
        mac.update(salt);
        mac.update(&block.to_be_bytes());
        out.extend_from_slice(&mac.finalize().into_bytes());
        block += 1;
    }
    out.truncate(length);
    out
}

/// Salsa20/8's core over one 64-byte block, in place.
fn salsa20_8(block: &mut [u32; 16]) {
    let input = *block;
    let x = block;
    for _ in 0..4 {
        macro_rules! quarter {
            ($a:expr, $b:expr, $c:expr, $d:expr) => {
                x[$b] ^= x[$a].wrapping_add(x[$d]).rotate_left(7);
                x[$c] ^= x[$b].wrapping_add(x[$a]).rotate_left(9);
                x[$d] ^= x[$c].wrapping_add(x[$b]).rotate_left(13);
                x[$a] ^= x[$d].wrapping_add(x[$c]).rotate_left(18);
            };
        }
        quarter!(0, 4, 8, 12);
        quarter!(5, 9, 13, 1);
        quarter!(10, 14, 2, 6);
        quarter!(15, 3, 7, 11);
        quarter!(0, 1, 2, 3);
        quarter!(5, 6, 7, 4);
        quarter!(10, 11, 8, 9);
        quarter!(15, 12, 13, 14);
    }
    for (word, original) in x.iter_mut().zip(input) {
        *word = word.wrapping_add(original);
    }
}

/// scryptBlockMix over `2r` blocks of sixteen words.
fn block_mix(input: &[u32], output: &mut [u32], r: usize) {
    let mut x = [0_u32; 16];
    x.copy_from_slice(&input[(2 * r - 1) * 16..2 * r * 16]);
    for i in 0..2 * r {
        for (word, from) in x.iter_mut().zip(&input[i * 16..(i + 1) * 16]) {
            *word ^= from;
        }
        salsa20_8(&mut x);
        // Even blocks to the first half, odd ones to the second.
        let at = (i / 2 + (i % 2) * r) * 16;
        output[at..at + 16].copy_from_slice(&x);
    }
}

/// scryptROMix over one `128 r`-byte block.
fn ro_mix(block: &mut [u8], r: usize, n: usize) {
    let words = 32 * r;
    let mut x: Vec<u32> = block
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    let mut v = vec![0_u32; words * n];
    let mut y = vec![0_u32; words];
    for i in 0..n {
        v[i * words..(i + 1) * words].copy_from_slice(&x);
        block_mix(&x, &mut y, r);
        std::mem::swap(&mut x, &mut y);
    }
    for _ in 0..n {
        let last = (2 * r - 1) * 16;
        let j = (u64::from(x[last]) | (u64::from(x[last + 1]) << 32)) as usize % n;
        for (word, from) in x.iter_mut().zip(&v[j * words..(j + 1) * words]) {
            *word ^= from;
        }
        block_mix(&x, &mut y, r);
        std::mem::swap(&mut x, &mut y);
    }
    for (chunk, word) in block.chunks_exact_mut(4).zip(x) {
        chunk.copy_from_slice(&word.to_le_bytes());
    }
}

/// `scryptSync(password, salt, length, SCRYPT_OPTIONS)`.
fn scrypt(password: &[u8], salt: &[u8], length: usize) -> Vec<u8> {
    scrypt_with(password, salt, SCRYPT_N, SCRYPT_R, SCRYPT_P, length)
}

fn scrypt_with(
    password: &[u8],
    salt: &[u8],
    n: usize,
    r: usize,
    p: usize,
    length: usize,
) -> Vec<u8> {
    let mut b = pbkdf2_once(password, salt, p * 128 * r);
    for block in b.chunks_exact_mut(128 * r) {
        ro_mix(block, r, n);
    }
    pbkdf2_once(password, &b, length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn scrypt_is_rfc_7914s() {
        // RFC 7914 §12, the second vector.
        assert_eq!(
            hex(&scrypt_with(b"password", b"NaCl", 1024, 8, 16, 64)),
            "fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b3731622eaf30d92e22a3886ff109279d9830dac727afb94a83ee6d8360cbdfa2cc0640"
        );
    }

    #[test]
    fn a_password_hash_node_wrote_is_matched() {
        // `org.ts`'s PASSWORD_HASH: `hashPassword("scenario-password")` over a fixed salt.
        let stored = "scrypt$c2NlbmFyaW8tc2FsdC0wMQ$UwkCvPjkZZHRWWe6z8iVqAeEKktSsqXtHkWYOPlvS1pTIpLccZsdNT0pHV7O_ayVXQ8EkEp-sSeHJIRXsx5F6g";
        assert!(password_matches("scenario-password", Some(stored)));
        assert!(!password_matches("scenario-passwore", Some(stored)));
        assert_eq!(
            hash_password("scenario-password", b"scenario-salt-01"),
            stored
        );
        assert!(!password_matches("x", Some("bcrypt$a$b")));
        assert!(!password_matches("x", None));
        assert!(password_matches("x", Some("scrypt$c2FsdA$")));
    }

    #[test]
    fn a_secret_is_hashed_as_node_hashes_it() {
        assert_eq!(
            hash_secret("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(secret_matches("abc", Some(&hash_secret("abc"))));
        assert!(!secret_matches("abc", Some("")));
        assert_eq!(mint_secret().len(), 43);
    }
}
