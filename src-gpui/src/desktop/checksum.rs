//! Table-driven CRCs and byte checksums. Only the encoded draft body participates,
//! before its final delimiter.
use super::*;
pub(super) const NAMES: [&str; 7] = [
    "关闭",
    "CRC16/MODBUS",
    "CRC32/ISO-HDLC",
    "SUM8",
    "XOR8",
    "CRC16/CCITT",
    "CRC8/MAXIM",
];
pub(super) const SHORT: [&str; 7] = ["", "CRC16", "CRC32", "SUM8", "XOR8", "CCITT", "CRC8"];

pub(super) fn width(kind: usize) -> usize {
    [0, 2, 4, 1, 1, 2, 1].get(kind).copied().unwrap_or(0)
}

pub(super) fn has_endian(kind: usize) -> bool {
    matches!(kind, 1 | 2 | 5)
}

const fn make_crc16_reflected_lut(poly: u16) -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u16;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ poly
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const fn make_crc16_msb_lut(poly: u16) -> [u16; 256] {
    let mut table = [0u16; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = (i as u16) << 8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ poly
            } else {
                crc << 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const fn make_crc8_reflected_lut(poly: u8) -> [u8; 256] {
    let mut table = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u8;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ poly
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

const CRC16_MODBUS_LUT: [u16; 256] = make_crc16_reflected_lut(0xA001);
const CRC16_CCITT_LUT: [u16; 256] = make_crc16_msb_lut(0x1021);
const CRC8_MAXIM_LUT: [u8; 256] = make_crc8_reflected_lut(0x8C);

fn crc16_modbus(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc = (crc >> 8) ^ CRC16_MODBUS_LUT[((crc as u8) ^ b) as usize];
    }
    crc
}

fn crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc = (crc << 8) ^ CRC16_CCITT_LUT[((crc >> 8) as u8 ^ b) as usize];
    }
    crc
}

fn crc8_maxim(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in data {
        crc = CRC8_MAXIM_LUT[(crc ^ b) as usize];
    }
    crc
}

/// Zero-allocation checksum into a fixed 4-byte stack buffer, returning `(bytes, len)`.
pub(super) fn checksum_buf(data: &[u8], kind: usize, big: bool) -> ([u8; 4], usize) {
    let mut out = [0u8; 4];
    let len = match kind {
        1 => {
            let b = crc16_modbus(data).to_le_bytes();
            out[..2].copy_from_slice(&b);
            2
        }
        2 => {
            out.copy_from_slice(&crc32fast::hash(data).to_le_bytes());
            4
        }
        3 => {
            out[0] = data.iter().fold(0u8, |a, b| a.wrapping_add(*b));
            1
        }
        4 => {
            out[0] = data.iter().fold(0u8, |a, b| a ^ b);
            1
        }
        5 => {
            let b = crc16_ccitt_false(data).to_le_bytes();
            out[..2].copy_from_slice(&b);
            2
        }
        6 => {
            out[0] = crc8_maxim(data);
            1
        }
        _ => 0,
    };
    if big && len > 1 {
        out[..len].reverse();
    }
    (out, len)
}

pub(super) fn checksum(data: &[u8], kind: usize, big: bool) -> Vec<u8> {
    let (buf, len) = checksum_buf(data, kind, big);
    buf[..len].to_vec()
}
impl Tab {
    pub(super) fn draft_bytes(&self, text: &str, hex: bool, end: usize) -> Result<Vec<u8>, String> {
        let mut data = self.encode(text, hex, end)?;
        if self.opts.check != 0 {
            let pos = data
                .len()
                .checked_sub(ENDINGS[end].1.len())
                .ok_or_else(|| "发送数据长度不足".to_owned())?;
            let sum = checksum(&data[..pos], self.opts.check, self.opts.big_endian);
            if data.len() + sum.len() > serial_core::WIDE {
                return Err("含校验和结束符超过 8192 B".into());
            }
            data.truncate(pos);
            data.extend(sum);
            data.extend_from_slice(ENDINGS[end].1);
        }
        Ok(data)
    }
}

#[cfg(test)]
mod lut_tests {
    use super::{checksum, checksum_buf};

    #[test]
    fn standard_crc_check_vectors_match_lut() {
        let v = b"123456789";
        // CRC16/MODBUS: 0x4B37 (LE: 37 4B, BE: 4B 37)
        assert_eq!(checksum(v, 1, false), vec![0x37, 0x4B]);
        assert_eq!(checksum(v, 1, true), vec![0x4B, 0x37]);
        // CRC32/ISO-HDLC: 0xCBF43926
        assert_eq!(checksum(v, 2, true), vec![0xCB, 0xF4, 0x39, 0x26]);
        // CRC16/CCITT-FALSE: 0x29B1 (LE: B1 29, BE: 29 B1)
        assert_eq!(checksum(v, 5, false), vec![0xB1, 0x29]);
        assert_eq!(checksum(v, 5, true), vec![0x29, 0xB1]);
        // CRC8/MAXIM: 0xA1
        assert_eq!(checksum(v, 6, false), vec![0xA1]);
        let (buf, len) = checksum_buf(v, 5, true);
        assert_eq!(&buf[..len], &[0x29, 0xB1]);
    }
}
