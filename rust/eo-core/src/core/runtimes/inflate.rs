//! `gunzipSync`, for the npm tarballs an install unpacks (`runtimes/install.ts`): a gzip member's
//! header, its DEFLATE stream (RFC 1951) and its CRC-32 and length checked, as zlib checks them.
//! The shell carries no compression crate, and decompression needs only this much. Errors are
//! zlib's words, which the TypeScript's problem text carries (`Installing … failed — <message>`).
//!
//! What it holds: stored, fixed and dynamic Huffman blocks; members concatenated one after
//! another, as Node's `gunzip` decodes them; and the trailer of each. What it refuses is what zlib
//! refuses: a wrong magic number or method, a block type 3, a code or distance the tables do not
//! have, a check that does not match, and input that ends early.

/// A zlib error, by its message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InflateError(pub &'static str);

impl std::fmt::Display for InflateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.0)
    }
}

const END: InflateError = InflateError("unexpected end of file");

struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    bit: u32,
    held: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], at: usize) -> Self {
        Self {
            data,
            at,
            bit: 0,
            held: 0,
        }
    }

    fn need(&mut self, count: u32) -> Result<(), InflateError> {
        while self.held < count {
            let byte = *self.data.get(self.at).ok_or(END)?;
            self.at += 1;
            self.bit |= u32::from(byte) << self.held;
            self.held += 8;
        }
        Ok(())
    }

    fn take(&mut self, count: u32) -> Result<u32, InflateError> {
        if count == 0 {
            return Ok(0);
        }
        self.need(count)?;
        let value = self.bit & ((1 << count) - 1);
        self.bit >>= count;
        self.held -= count;
        Ok(value)
    }

    /// Drops what is left of the current byte.
    fn align(&mut self) {
        self.bit = 0;
        self.held = 0;
    }
}

/// A canonical Huffman code: how many codes of each length, and the symbols in code order.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, InflateError> {
        let mut counts = [0_u16; 16];
        for length in lengths {
            counts[usize::from(*length)] += 1;
        }
        counts[0] = 0;
        // Over-subscribed is an error; incomplete is allowed (a single code, an empty set).
        let mut left: i32 = 1;
        for count in &counts[1..] {
            left <<= 1;
            left -= i32::from(*count);
            if left < 0 {
                return Err(InflateError("invalid code lengths set"));
            }
        }
        let mut offsets = [0_u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0_u16; lengths.len()];
        for (symbol, length) in lengths.iter().enumerate() {
            if *length != 0 {
                let slot = &mut offsets[usize::from(*length)];
                symbols[usize::from(*slot)] = u16::try_from(symbol).unwrap_or(0);
                *slot += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits<'_>, invalid: &'static str) -> Result<u16, InflateError> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for length in 1..16 {
            code |= i32::try_from(bits.take(1)?).unwrap_or(0);
            let count = i32::from(self.counts[length]);
            if code - count < first {
                let at = usize::try_from(index + (code - first)).unwrap_or(usize::MAX);
                return self.symbols.get(at).copied().ok_or(InflateError(invalid));
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(InflateError(invalid))
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order code-length code lengths are sent in.
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn codes(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    literals: &Huffman,
    distances: &Huffman,
) -> Result<(), InflateError> {
    loop {
        let symbol = literals.decode(bits, "invalid literal/length code")?;
        match symbol {
            0..=255 => out.push(u8::try_from(symbol).unwrap_or(0)),
            256 => return Ok(()),
            _ => {
                let index = usize::from(symbol - 257);
                if index >= 29 {
                    return Err(InflateError("invalid literal/length code"));
                }
                let length = usize::from(LENGTH_BASE[index])
                    + usize::try_from(bits.take(u32::from(LENGTH_EXTRA[index]))?).unwrap_or(0);
                let code = usize::from(distances.decode(bits, "invalid distance code")?);
                if code >= 30 {
                    return Err(InflateError("invalid distance code"));
                }
                let distance = usize::from(DISTANCE_BASE[code])
                    + usize::try_from(bits.take(u32::from(DISTANCE_EXTRA[code]))?).unwrap_or(0);
                if distance > out.len() {
                    return Err(InflateError("invalid distance too far back"));
                }
                let start = out.len() - distance;
                for offset in 0..length {
                    let byte = out[start + offset];
                    out.push(byte);
                }
            }
        }
    }
}

fn fixed() -> Result<(Huffman, Huffman), InflateError> {
    let mut lengths = [0_u8; 288];
    for (symbol, length) in lengths.iter_mut().enumerate() {
        *length = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    Ok((Huffman::new(&lengths)?, Huffman::new(&[5_u8; 30])?))
}

fn dynamic(bits: &mut Bits<'_>) -> Result<(Huffman, Huffman), InflateError> {
    let literal_count = usize::try_from(bits.take(5)?).unwrap_or(0) + 257;
    let distance_count = usize::try_from(bits.take(5)?).unwrap_or(0) + 1;
    let code_count = usize::try_from(bits.take(4)?).unwrap_or(0) + 4;
    if literal_count > 286 || distance_count > 30 {
        return Err(InflateError("too many length or distance symbols"));
    }
    let mut code_lengths = [0_u8; 19];
    for slot in ORDER.iter().take(code_count) {
        code_lengths[*slot] = u8::try_from(bits.take(3)?).unwrap_or(0);
    }
    let code_code = Huffman::new(&code_lengths)?;
    let mut lengths = vec![0_u8; literal_count + distance_count];
    let mut index = 0;
    while index < lengths.len() {
        let symbol = code_code.decode(bits, "invalid code lengths set")?;
        let (value, repeat) = match symbol {
            0..=15 => {
                lengths[index] = u8::try_from(symbol).unwrap_or(0);
                index += 1;
                continue;
            }
            16 => {
                if index == 0 {
                    return Err(InflateError("invalid bit length repeat"));
                }
                (lengths[index - 1], 3 + bits.take(2)?)
            }
            17 => (0, 3 + bits.take(3)?),
            _ => (0, 11 + bits.take(7)?),
        };
        let repeat = usize::try_from(repeat).unwrap_or(0);
        if index + repeat > lengths.len() {
            return Err(InflateError("invalid bit length repeat"));
        }
        lengths[index..index + repeat].fill(value);
        index += repeat;
    }
    if lengths[256] == 0 {
        return Err(InflateError("invalid code -- missing end-of-block"));
    }
    Ok((
        Huffman::new(&lengths[..literal_count])?,
        Huffman::new(&lengths[literal_count..])?,
    ))
}

/// One raw DEFLATE stream from `at`: what it inflates to, and where it ended.
fn inflate_raw(data: &[u8], at: usize) -> Result<(Vec<u8>, usize), InflateError> {
    let mut bits = Bits::new(data, at);
    let mut out = Vec::new();
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => {
                bits.align();
                let header = data.get(bits.at..bits.at + 4).ok_or(END)?;
                let length = u16::from_le_bytes([header[0], header[1]]);
                let complement = u16::from_le_bytes([header[2], header[3]]);
                if length != !complement {
                    return Err(InflateError("invalid stored block lengths"));
                }
                bits.at += 4;
                let body = data
                    .get(bits.at..bits.at + usize::from(length))
                    .ok_or(END)?;
                out.extend_from_slice(body);
                bits.at += usize::from(length);
            }
            1 => {
                let (literals, distances) = fixed()?;
                codes(&mut bits, &mut out, &literals, &distances)?;
            }
            2 => {
                let (literals, distances) = dynamic(&mut bits)?;
                codes(&mut bits, &mut out, &literals, &distances)?;
            }
            _ => return Err(InflateError("invalid block type")),
        }
        if last {
            return Ok((out, bits.at));
        }
    }
}

/// CRC-32 (IEEE), as gzip's trailer holds it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffff_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// One gzip member from `at`: its content, and where the next begins.
fn member(data: &[u8], at: usize) -> Result<(Vec<u8>, usize), InflateError> {
    let header = data.get(at..at + 10).ok_or(END)?;
    if header[0] != 0x1f || header[1] != 0x8b {
        return Err(InflateError("incorrect header check"));
    }
    if header[2] != 8 {
        return Err(InflateError("unknown compression method"));
    }
    let flags = header[3];
    if flags & 0xe0 != 0 {
        return Err(InflateError("unknown header flags set"));
    }
    let mut cursor = at + 10;
    if flags & 0x04 != 0 {
        let extra = data.get(cursor..cursor + 2).ok_or(END)?;
        cursor += 2 + usize::from(u16::from_le_bytes([extra[0], extra[1]]));
    }
    for flag in [0x08, 0x10] {
        if flags & flag != 0 {
            let end = data
                .get(cursor..)
                .ok_or(END)?
                .iter()
                .position(|byte| *byte == 0)
                .ok_or(END)?;
            cursor += end + 1;
        }
    }
    if flags & 0x02 != 0 {
        cursor += 2;
    }
    if cursor > data.len() {
        return Err(END);
    }
    let (out, end) = inflate_raw(data, cursor)?;
    let trailer = data.get(end..end + 8).ok_or(END)?;
    let crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let size = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crc != crc32(&out) {
        return Err(InflateError("incorrect data check"));
    }
    #[allow(clippy::cast_possible_truncation)]
    if size != out.len() as u32 {
        return Err(InflateError("incorrect length check"));
    }
    Ok((out, end + 8))
}

/// `gunzipSync(bytes)`.
pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, InflateError> {
    let (mut out, mut at) = member(data, 0)?;
    // Members concatenated, as Node decodes them; anything after the last that is not a member
    // (padding) ends it.
    while at < data.len() {
        if data.get(at..at + 2) != Some(&[0x1f, 0x8b]) {
            break;
        }
        let (more, next) = member(data, at)?;
        out.extend(more);
        at = next;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    use base64::Engine;

    /// Python's `gzip.compress(b"hello hello hello hello\n", mtime=0)`: a fixed block with a
    /// back-reference.
    const HELLO: [u8; 29] = [
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9, 0xc9,
        0x57, 0xc8, 0x40, 0x27, 0xb9, 0x00, 0x00, 0x88, 0x59, 0x0b, 0x18, 0x00, 0x00, 0x00,
    ];

    /// The same at level 9 of four hundred words drawn from twelve: a dynamic block.
    const WORDS: &str = "H4sIAAAAAAAC/22VXW6EMAyE33sKrha0qLsqtCuVvuT0DUwcfzZIbdYk/h1PnLrsZfos21amQ1rLNj/KVNb3s0zzsfP62btUj+WrvN92fh49lnUPBvZ/fujUHS1DV46g1EP3H8aRrNUdMPDpu1fx/n2tP9+T1+UVdBdd49zv4aQJJa39VKHqEkrZ/qjPTKW+PwHoKP50oiMpSz63LTHZK6UWBRjeFAD7pqsvUwDGsQXyXV3sdgPQnrZbyVVlrJqLoOxBLRntNzv6VrS22f5MMTCgf8S6DmXHtrojgKG6gIDOyB1zl5A2JFBIBklABvPLdk+yIlMnO/gmUWu4CSQ4AU4877/SS7nUTGhA0/JDZ+Pta2eMm0l8ueZBLcOMOy49FH+ZKXOeEPkO31vIvY8IWVlCHSKY1tRgVHFdzX5OydsdAHcHyZE2sfCuxCZgjKVrMKcI2UP18s8jX8g84iPZuT6IDy9xqig7rbHSOLKa6gVeA6nevQlkBYYst8neG06yyDnLoTpyLzsYIO+85TbhRzu58r5x8IUHhclf0wZH8IAR7DQt7d3xIti42J844vBUo0PhdEkZWONC3jIe+kg7i6A1kWcjr6Cy5Yb+4ejjHzNkhFunCAAA";

    #[test]
    fn a_stored_block_and_its_checks() {
        let body = b"stored bytes";
        let mut gz = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
        gz.push(1);
        #[allow(clippy::cast_possible_truncation)]
        let length = body.len() as u16;
        gz.extend(length.to_le_bytes());
        gz.extend((!length).to_le_bytes());
        gz.extend(body);
        gz.extend(crc32(body).to_le_bytes());
        #[allow(clippy::cast_possible_truncation)]
        gz.extend((body.len() as u32).to_le_bytes());
        assert_eq!(gunzip(&gz).as_deref(), Ok(&body[..]));
        let mut broken = gz.clone();
        let last = broken.len() - 5;
        broken[last] ^= 1;
        assert_eq!(gunzip(&broken), Err(InflateError("incorrect data check")));
        assert_eq!(gunzip(&gz[..gz.len() - 3]), Err(END));
        assert_eq!(
            gunzip(b"nope, not gzip"),
            Err(InflateError("incorrect header check"))
        );
    }

    #[test]
    fn crc32_is_ieee() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn a_fixed_block_with_a_back_reference() {
        let gz = &HELLO[..];
        assert_eq!(gunzip(gz).as_deref(), Ok(&b"hello hello hello hello\n"[..]));
        // Two members are one stream.
        let twice = [gz, gz].concat();
        assert_eq!(
            gunzip(&twice).map(|out| out.len()),
            Ok(2 * "hello hello hello hello\n".len())
        );
    }

    #[test]
    fn a_dynamic_block() {
        let gz = base64::engine::general_purpose::STANDARD
            .decode(WORDS)
            .expect("base64");
        let out = gunzip(&gz).expect("it inflates");
        assert_eq!(out.len(), 2215);
        use sha2::Digest;
        let digest: String = sha2::Sha256::digest(&out)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            digest,
            "149f8e374629607fd591e49d298d1f5be99c754e121fbebf092c8e81f1526383"
        );
    }
}
