//! The AES-256-CBC envelope of `regulation.bin`.
//!
//! Layout: a 16-byte IV, then the CBC ciphertext of the DCX bytes followed by
//! 0 to 15 zero bytes that make the plaintext a whole number of blocks.
//!
//! AES is FIPS-197's, computed with the usual 32-bit lookup tables (as in
//! OpenSSL's `aes_core.c`). The key is public, so the tables' data-dependent
//! lookups leak nothing; they cost a tenth of a constant-time bitsliced AES
//! under the sandbox's instruction count, where a regulation is encrypted or
//! decrypted in every call. The tests check it against FIPS-197's vector and
//! RustCrypto's `aes` and `cbc`.

use super::Error;

/// Elden Ring's regulation key (SoulsFormatsNEXT `RegulationDecryptor`,
/// `RegulationKey.EldenRing`).
pub const ER_REGULATION_KEY: [u8; 32] = [
    0x99, 0xBF, 0xFC, 0x36, 0x6A, 0x6B, 0xC8, 0xC6, 0xF5, 0x82, 0x7D, 0x09, 0x36, 0x02, 0xD6, 0x76,
    0xC4, 0x28, 0x92, 0xA0, 0x1C, 0x20, 0x7F, 0xB0, 0x24, 0xD3, 0xAF, 0x4E, 0x49, 0x3F, 0xEF, 0x99,
];

const BLOCK: usize = 16;
/// AES-256's rounds.
const ROUNDS: usize = 14;
/// Round key words: 4 per round, and the initial key.
const KEY_WORDS: usize = 4 * (ROUNDS + 1);

/// Multiplication by x in GF(2^8), modulo AES's polynomial.
const fn xtime(x: u8) -> u8 {
    (x << 1) ^ if x & 0x80 != 0 { 0x1B } else { 0 }
}

const fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0;
    while b != 0 {
        if b & 1 != 0 {
            product ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    product
}

/// FIPS-197 §5.1.1: the multiplicative inverse, then the affine transform.
const SBOX: [u8; 256] = {
    // Powers and logarithms of the generator 3.
    let mut exp = [0u8; 256];
    let mut log = [0u8; 256];
    let mut x: u8 = 1;
    let mut i = 0;
    while i < 255 {
        exp[i] = x;
        log[x as usize] = i as u8;
        x = gmul(x, 3);
        i += 1;
    }
    let mut sbox = [0u8; 256];
    let mut n = 0;
    while n < 256 {
        let inverse = if n == 0 {
            0
        } else {
            exp[(255 - log[n] as usize) % 255]
        };
        sbox[n] = inverse
            ^ inverse.rotate_left(1)
            ^ inverse.rotate_left(2)
            ^ inverse.rotate_left(3)
            ^ inverse.rotate_left(4)
            ^ 0x63;
        n += 1;
    }
    sbox
};

const INV_SBOX: [u8; 256] = {
    let mut inverse = [0u8; 256];
    let mut n = 0;
    while n < 256 {
        inverse[SBOX[n] as usize] = n as u8;
        n += 1;
    }
    inverse
};

/// SubBytes, ShiftRows' byte and MixColumns of one byte, as a column word
/// (most significant byte first).
const TE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let s = SBOX[n];
        table[n] = u32::from_be_bytes([gmul(s, 2), s, s, gmul(s, 3)]);
        n += 1;
    }
    table
};

/// InvSubBytes and InvMixColumns of one byte, as a column word.
const TD: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let s = INV_SBOX[n];
        table[n] = u32::from_be_bytes([gmul(s, 14), gmul(s, 9), gmul(s, 13), gmul(s, 11)]);
        n += 1;
    }
    table
};

/// Byte `n` of a word, from the most significant.
#[inline(always)]
fn byte(word: u32, n: u32) -> usize {
    (word >> (24 - 8 * n)) as u8 as usize
}

/// A table lookup of byte `n` of `word`, rotated for that byte's row.
#[inline(always)]
fn lookup(table: &[u32; 256], word: u32, n: u32) -> u32 {
    table[byte(word, n)].rotate_right(8 * n)
}

/// One column of a round: rows 0 to 3 from `columns`, in that order.
#[inline(always)]
fn column(table: &[u32; 256], columns: [u32; 4], key: u32) -> u32 {
    lookup(table, columns[0], 0)
        ^ lookup(table, columns[1], 1)
        ^ lookup(table, columns[2], 2)
        ^ lookup(table, columns[3], 3)
        ^ key
}

/// One column of the last round, which has no MixColumns.
#[inline(always)]
fn last_column(sbox: &[u8; 256], columns: [u32; 4], key: u32) -> u32 {
    u32::from_be_bytes([
        sbox[byte(columns[0], 0)],
        sbox[byte(columns[1], 1)],
        sbox[byte(columns[2], 2)],
        sbox[byte(columns[3], 3)],
    ]) ^ key
}

/// The round keys of the regulation key, for encryption (FIPS-197 §5.2) and
/// for the equivalent inverse cipher (§5.3.5).
struct Keys {
    encrypt: [u32; KEY_WORDS],
    decrypt: [u32; KEY_WORDS],
}

impl Keys {
    fn new(key: &[u8; 32]) -> Self {
        let mut w = [0u32; KEY_WORDS];
        for (i, chunk) in key.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*chunk);
        }
        let sub = |word: u32| u32::from_be_bytes(word.to_be_bytes().map(|b| SBOX[b as usize]));
        let mut rcon: u8 = 1;
        for i in 8..KEY_WORDS {
            let mut temp = w[i - 1];
            if i % 8 == 0 {
                temp = sub(temp.rotate_left(8)) ^ (u32::from(rcon) << 24);
                rcon = xtime(rcon);
            } else if i % 8 == 4 {
                temp = sub(temp);
            }
            w[i] = w[i - 8] ^ temp;
        }
        // The rounds in reverse, InvMixColumns applied to all but the
        // first and last: TD over SBOX is InvMixColumns alone.
        let mut d = [0u32; KEY_WORDS];
        for round in 0..=ROUNDS {
            for c in 0..4 {
                let word = w[4 * (ROUNDS - round) + c];
                d[4 * round + c] = if round == 0 || round == ROUNDS {
                    word
                } else {
                    (0..4).fold(0, |acc, n| {
                        acc ^ TD[SBOX[byte(word, n)] as usize].rotate_right(8 * n)
                    })
                };
            }
        }
        Self {
            encrypt: w,
            decrypt: d,
        }
    }

    fn encrypt(&self, block: [u32; 4]) -> [u32; 4] {
        let k = &self.encrypt;
        let mut s = [
            block[0] ^ k[0],
            block[1] ^ k[1],
            block[2] ^ k[2],
            block[3] ^ k[3],
        ];
        for round in 1..ROUNDS {
            let k: &[u32; 4] = k[4 * round..4 * round + 4].try_into().expect("a round key");
            s = [
                column(&TE, [s[0], s[1], s[2], s[3]], k[0]),
                column(&TE, [s[1], s[2], s[3], s[0]], k[1]),
                column(&TE, [s[2], s[3], s[0], s[1]], k[2]),
                column(&TE, [s[3], s[0], s[1], s[2]], k[3]),
            ];
        }
        let k = &k[4 * ROUNDS..];
        [
            last_column(&SBOX, [s[0], s[1], s[2], s[3]], k[0]),
            last_column(&SBOX, [s[1], s[2], s[3], s[0]], k[1]),
            last_column(&SBOX, [s[2], s[3], s[0], s[1]], k[2]),
            last_column(&SBOX, [s[3], s[0], s[1], s[2]], k[3]),
        ]
    }

    fn decrypt(&self, block: [u32; 4]) -> [u32; 4] {
        let k = &self.decrypt;
        let mut s = [
            block[0] ^ k[0],
            block[1] ^ k[1],
            block[2] ^ k[2],
            block[3] ^ k[3],
        ];
        for round in 1..ROUNDS {
            let k: &[u32; 4] = k[4 * round..4 * round + 4].try_into().expect("a round key");
            s = [
                column(&TD, [s[0], s[3], s[2], s[1]], k[0]),
                column(&TD, [s[1], s[0], s[3], s[2]], k[1]),
                column(&TD, [s[2], s[1], s[0], s[3]], k[2]),
                column(&TD, [s[3], s[2], s[1], s[0]], k[3]),
            ];
        }
        let k = &k[4 * ROUNDS..];
        [
            last_column(&INV_SBOX, [s[0], s[3], s[2], s[1]], k[0]),
            last_column(&INV_SBOX, [s[1], s[0], s[3], s[2]], k[1]),
            last_column(&INV_SBOX, [s[2], s[1], s[0], s[3]], k[2]),
            last_column(&INV_SBOX, [s[3], s[2], s[1], s[0]], k[3]),
        ]
    }
}

#[inline(always)]
fn words(bytes: &[u8]) -> [u32; 4] {
    let block: &[u8; 16] = bytes.try_into().expect("a block");
    let word = |n: usize| {
        u32::from_be_bytes([
            block[4 * n],
            block[4 * n + 1],
            block[4 * n + 2],
            block[4 * n + 3],
        ])
    };
    [word(0), word(1), word(2), word(3)]
}

#[inline(always)]
fn store(words: [u32; 4], out: &mut [u8]) {
    let out: &mut [u8; 16] = out.try_into().expect("a block");
    for (n, word) in words.iter().enumerate() {
        out[4 * n..4 * n + 4].copy_from_slice(&word.to_be_bytes());
    }
}

#[inline(always)]
fn xor(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    [a[0] ^ b[0], a[1] ^ b[1], a[2] ^ b[2], a[3] ^ b[3]]
}

/// Splits off the IV and decrypts the rest; the plaintext keeps its trailing
/// block padding (the DCX header gives the real sizes).
pub(crate) fn decrypt(file: &[u8]) -> Result<([u8; 16], Vec<u8>), Error> {
    if file.len() < BLOCK || !(file.len() - BLOCK).is_multiple_of(BLOCK) {
        return Err(Error::format(
            "regulation",
            format!(
                "{} bytes is not a 16-byte IV followed by whole AES blocks",
                file.len()
            ),
        ));
    }
    let mut iv = [0; BLOCK];
    iv.copy_from_slice(&file[..BLOCK]);
    let keys = Keys::new(&ER_REGULATION_KEY);
    let mut plain = vec![0; file.len() - BLOCK];
    let mut previous = words(&iv);
    for (cipher, out) in file[BLOCK..]
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(plain.as_chunks_mut::<BLOCK>().0)
    {
        let cipher = words(cipher);
        store(xor(keys.decrypt(cipher), previous), out);
        previous = cipher;
    }
    Ok((iv, plain))
}

/// Zero-pads `plain` to whole blocks, encrypts it in place and returns the
/// file: IV then ciphertext.
pub(crate) fn encrypt(iv: &[u8; 16], mut plain: Vec<u8>) -> Vec<u8> {
    let len = plain.len().next_multiple_of(BLOCK);
    plain.resize(len, 0);
    let keys = Keys::new(&ER_REGULATION_KEY);
    let mut file = Vec::with_capacity(BLOCK + len);
    file.extend_from_slice(iv);
    file.resize(BLOCK + len, 0);
    let mut previous = words(iv);
    for (block, out) in plain
        .as_chunks::<BLOCK>()
        .0
        .iter()
        .zip(file[BLOCK..].as_chunks_mut::<BLOCK>().0)
    {
        previous = keys.encrypt(xor(words(block), previous));
        store(previous, out);
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::Aes256;
    use cbc::cipher::block_padding::NoPadding;
    use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit};

    #[test]
    fn the_cipher_gives_fips_197s_aes_256_vector() {
        // FIPS-197 Appendix C.3.
        let key: [u8; 32] = std::array::from_fn(|n| n as u8);
        let plain: [u8; 16] = std::array::from_fn(|n| (n as u8) * 0x11);
        let cipher = [
            0x8e, 0xa2, 0xb7, 0xca, 0x51, 0x67, 0x45, 0xbf, 0xea, 0xfc, 0x49, 0x90, 0x4b, 0x49,
            0x60, 0x89,
        ];
        let keys = Keys::new(&key);
        let mut out = [0; 16];
        store(keys.encrypt(words(&plain)), &mut out);
        assert_eq!(out, cipher);
        store(keys.decrypt(words(&cipher)), &mut out);
        assert_eq!(out, plain);
        assert_eq!(SBOX[0x53], 0xED);
    }

    #[test]
    fn cbc_matches_rustcrypto() {
        let iv: [u8; 16] = *b"0123456789abcdef";
        let plain: Vec<u8> = (0..4096u32).map(|n| (n * 31 % 251) as u8).collect();
        let file = encrypt(&iv, plain.clone());
        let mut theirs = plain.clone();
        cbc::Encryptor::<Aes256>::new(&ER_REGULATION_KEY.into(), &iv.into())
            .encrypt_padded_mut::<NoPadding>(&mut theirs, plain.len())
            .unwrap();
        assert_eq!(&file[16..], &theirs[..]);
        cbc::Decryptor::<Aes256>::new(&ER_REGULATION_KEY.into(), &iv.into())
            .decrypt_padded_mut::<NoPadding>(&mut theirs)
            .unwrap();
        assert_eq!(theirs, plain);
        assert_eq!(decrypt(&file).unwrap(), (iv, plain));
    }
}
