//! Reflected CRCs. Only the encoded draft body participates, before its final delimiter.
use super::*;
pub(super) const NAMES: [&str; 5] = ["关闭", "CRC16/MODBUS", "CRC32/ISO-HDLC", "SUM8", "XOR8"];
fn reflected(data: &[u8], mut value: u32, poly: u32) -> u32 {
    for &byte in data {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = if value & 1 == 0 {
                value >> 1
            } else {
                (value >> 1) ^ poly
            };
        }
    }
    value
}
pub(super) fn checksum(data: &[u8], kind: usize, big: bool) -> Vec<u8> {
    let mut result = match kind {
        1 => (reflected(data, 0xffff, 0xa001) as u16)
            .to_le_bytes()
            .to_vec(),
        2 => crc32fast::hash(data).to_le_bytes().to_vec(),
        3 => vec![data.iter().fold(0u8, |a, b| a.wrapping_add(*b))],
        4 => vec![data.iter().fold(0u8, |a, b| a ^ b)],
        _ => Vec::new(),
    };
    if big {
        result.reverse();
    }
    result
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
