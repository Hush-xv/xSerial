//! In-memory fixed-ID microbenchmark, without I/O, serialization or GPUI.
use std::{hint::black_box, time::Instant};
use trice_protocol::{Decoder, Dictionary, Framing};
fn main() {
    for (kind, fmt, data) in [
        ("TRICE32_1", "msg:Seq %u", 42u32.to_le_bytes().to_vec()),
        ("TRICE8_B", "msg:%02X ", (0u8..32).collect()),
        ("TRICE32_1", "msg:V=%.2f", 1.25f32.to_le_bytes().to_vec()),
    ] {
        let dic = Dictionary::parse(
            String::new(),
            &serde_json::to_vec(&serde_json::json!({"1000":{"Type":kind,"Strg":fmt}})).unwrap(),
            b"{}",
        )
        .unwrap();
        let mut frame = vec![0xe8, 0x43, 0xc0, data.len() as u8];
        frame.extend(data);
        let batch = frame.repeat(200);
        let mut dec = Decoder::new(Framing::None);
        let mut rates = Vec::new();
        for i in 0..6 {
            let mut n = 0;
            let start = Instant::now();
            for _ in 0..500 {
                dec.feed(black_box(&batch), &dic, |event, _| {
                    assert_eq!(event.id, 1000);
                    black_box(event);
                    n += 1;
                    Ok(())
                })
                .unwrap();
            }
            let rate = (n as f64 / start.elapsed().as_secs_f64()) as usize;
            assert_eq!(n, 100000);
            if i != 0 {
                rates.push(rate)
            }
        }
        rates.sort_unstable();
        println!("{fmt} {} {rates:?}", rates[2]);
    }
}
