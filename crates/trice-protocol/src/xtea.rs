//! Pure-Rust XTEA block cipher (64-bit block, 128-bit key, 32 cycles / 64 rounds)
//! and FIPS 180-4 SHA-1 password derivation matching official `rokath/trice` v2.0.0.
//! Zero external crates and `#![forbid(unsafe_code)]`.
use anyhow::{Result, ensure};
use std::fmt;

const DELTA: u32 = 0x9E37_79B9;
const ROUNDS: u32 = 32;

/// 128-bit XTEA key. `Debug` intentionally redacts key material.
///
/// Official `rokath/trice` derives the 16-byte key via `SHA-1(password)[..16]`,
/// unpacks the four 32-bit key words as big-endian (Go `xtea.NewCipher`), and
/// processes each 8-byte cipher block as two little-endian 32-bit words
/// regardless of `-triceEndianness`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct XteaKey {
    words: [u32; 4],
}

impl fmt::Debug for XteaKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("XteaKey(***)")
    }
}

impl XteaKey {
    /// Constructs a key directly from four 32-bit key schedule words.
    pub const fn from_words(words: [u32; 4]) -> Self {
        Self { words }
    }

    /// Constructs a key from 16 raw key bytes (big-endian 32-bit words, matching Go `xtea`).
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        let mut words = [0u32; 4];
        for (slot, chunk) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*chunk);
        }
        Self { words }
    }

    /// Derives a 128-bit key from a password string using `SHA-1(password)[..16]`,
    /// matching `trice log -password <pw>` / `-showKey` byte-for-byte.
    pub fn from_password(password: &str) -> Self {
        let digest = sha1(password.as_bytes());
        let key: [u8; 16] = digest[..16].try_into().expect("first 16 bytes of SHA-1");
        Self::from_bytes(key)
    }

    /// Encrypts a single 8-byte block in place (little-endian 32-bit words).
    pub fn encrypt_block(&self, block: &mut [u8; 8]) {
        let mut v0 = u32::from_le_bytes(block[0..4].try_into().expect("4 bytes"));
        let mut v1 = u32::from_le_bytes(block[4..8].try_into().expect("4 bytes"));
        let mut sum: u32 = 0;
        for _ in 0..ROUNDS {
            let k0 = self.words[(sum & 3) as usize];
            v0 = v0.wrapping_add((((v1 << 4) ^ (v1 >> 5)).wrapping_add(v1)) ^ sum.wrapping_add(k0));
            sum = sum.wrapping_add(DELTA);
            let k1 = self.words[((sum >> 11) & 3) as usize];
            v1 = v1.wrapping_add((((v0 << 4) ^ (v0 >> 5)).wrapping_add(v0)) ^ sum.wrapping_add(k1));
        }
        block[0..4].copy_from_slice(&v0.to_le_bytes());
        block[4..8].copy_from_slice(&v1.to_le_bytes());
    }

    /// Decrypts a single 8-byte block in place (little-endian 32-bit words).
    pub fn decrypt_block(&self, block: &mut [u8; 8]) {
        let mut v0 = u32::from_le_bytes(block[0..4].try_into().expect("4 bytes"));
        let mut v1 = u32::from_le_bytes(block[4..8].try_into().expect("4 bytes"));
        let mut sum: u32 = DELTA.wrapping_mul(ROUNDS);
        for _ in 0..ROUNDS {
            let k1 = self.words[((sum >> 11) & 3) as usize];
            v1 = v1.wrapping_sub((((v0 << 4) ^ (v0 >> 5)).wrapping_add(v0)) ^ sum.wrapping_add(k1));
            sum = sum.wrapping_sub(DELTA);
            let k0 = self.words[(sum & 3) as usize];
            v0 = v0.wrapping_sub((((v1 << 4) ^ (v1 >> 5)).wrapping_add(v1)) ^ sum.wrapping_add(k0));
        }
        block[0..4].copy_from_slice(&v0.to_le_bytes());
        block[4..8].copy_from_slice(&v1.to_le_bytes());
    }

    /// Encrypts an 8-byte-aligned buffer in place.
    pub fn encrypt_in_place(&self, data: &mut [u8]) -> Result<()> {
        ensure!(
            !data.is_empty() && data.len().is_multiple_of(8),
            "XTEA 明文长度未按 8 字节对齐"
        );
        for block in data.as_chunks_mut::<8>().0 {
            self.encrypt_block(block);
        }
        Ok(())
    }

    /// Decrypts an 8-byte-aligned buffer in place.
    pub fn decrypt_in_place(&self, data: &mut [u8]) -> Result<()> {
        ensure!(
            !data.is_empty() && data.len().is_multiple_of(8),
            "XTEA 密文长度未按 8 字节对齐"
        );
        for block in data.as_chunks_mut::<8>().0 {
            self.decrypt_block(block);
        }
        Ok(())
    }
}

/// Minimal FIPS 180-4 SHA-1 implementation to keep `trice-protocol` dependency-free.
fn sha1(input: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (input.len() as u64) * 8;
    let mut msg = Vec::with_capacity((input.len() + 9).div_ceil(64) * 64);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (slot, word) in w[..16].iter_mut().zip(chunk.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{XteaKey, sha1};

    #[test]
    fn sha1_and_key_derivation_match_official_trice_showkey() {
        let abc = sha1(b"abc");
        let hex: String = abc.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "a9993e364706816aba3e25717850c26c9cd0d89d");

        // Verified directly against `trice.exe v2.0.0 log -pw MySecret -showKey`.
        assert_eq!(
            XteaKey::from_password("MySecret"),
            XteaKey::from_bytes([
                0xea, 0xbb, 0xec, 0x6f, 0x31, 0x80, 0x4e, 0xb9, 0x68, 0xe2, 0xfa, 0xea, 0xae, 0xf1,
                0x50, 0x54,
            ])
        );
        // Even 16-byte passwords are hashed via SHA-1 in official Trice.
        assert_eq!(
            XteaKey::from_password("0123456789abcdef"),
            XteaKey::from_bytes([
                0xfe, 0x55, 0x67, 0xe8, 0xd7, 0x69, 0x55, 0x08, 0x52, 0x18, 0x2c, 0xdf, 0x69, 0xd7,
                0x4b, 0xb1,
            ])
        );
    }

    #[test]
    fn xtea_roundtrip_and_redaction() {
        // Official Trice ciphertext for `[0x01, 0x40, 0xC0, 0x00, 0, 0, 0, 0]` with `MySecret`:
        let key = XteaKey::from_password("MySecret");
        let mut block = [0x01, 0x40, 0xC0, 0x00, 0, 0, 0, 0];
        key.encrypt_block(&mut block);
        assert_eq!(block, [0x92, 0x4e, 0x1a, 0xd9, 0x6b, 0x73, 0x03, 0xc1]);
        key.decrypt_block(&mut block);
        assert_eq!(block, [0x01, 0x40, 0xC0, 0x00, 0, 0, 0, 0]);

        let mut buf = b"0123456789abcdef".to_vec();
        key.encrypt_in_place(&mut buf).unwrap();
        assert_ne!(&buf, b"0123456789abcdef");
        key.decrypt_in_place(&mut buf).unwrap();
        assert_eq!(&buf, b"0123456789abcdef");
        assert!(key.decrypt_in_place(&mut [1, 2, 3]).is_err());
        assert_eq!(format!("{key:?}"), "XteaKey(***)");
    }
}
