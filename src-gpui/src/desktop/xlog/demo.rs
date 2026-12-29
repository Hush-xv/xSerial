use super::*;
use trice_protocol::trex::announce;
pub(in crate::desktop) fn demo(mode: Framing) -> Result<Vec<u8>> {
    let mut data = announce(&Profile::demo()?.build);
    for (i, (id, value)) in [(1000u16, 7i32), (1001, 92), (1002, 250), (1000, 8)]
        .into_iter()
        .enumerate()
    {
        let mut frame = Vec::from((id | 0x4000).to_le_bytes());
        if mode.doubled() {
            frame = (id | 0x8000).to_le_bytes().repeat(2);
            frame.extend((i as u16).to_le_bytes());
        }
        frame.extend([0xc0 + i as u8, 4]);
        frame.extend(value.to_le_bytes());
        if mode.unframed() {
            data.extend(frame);
            continue;
        }
        if mode.with_d16(false) == Framing::Tcobs {
            // Demo values all fit one nonzero byte followed by exactly three zeroes.
            for part in frame.split(|&b|b==0){data.extend(part);data.push(0x20+part.len() as u8);}
            *data.last_mut().unwrap()+=0x80;
            data.push(0);
            continue;
        }
        for part in frame.split(|&b| b == 0) {
            data.push((part.len() + 1) as u8);
            data.extend(part)
        }
        data.push(0);
    }
    Ok(data)
}
