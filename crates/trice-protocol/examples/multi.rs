//! Compare identical COBS input, rendered logs and N observed IDs.
use std::{hint::black_box, time::Instant};
use trice_protocol::{Decoder, Dictionary, Framing};
fn main() {
    for n in [1u16, 4, 8] {
        let mut til = serde_json::Map::new();
        let mut wire = vec![1 + 8 * n as u8];
        for id in 1..=n {
            til.insert(
                id.to_string(),
                serde_json::json!({"Type":"TRICE32_1","Strg":"msg:%u"}),
            );
            wire.extend_from_slice(&[id as u8, 64, 192, 4, 1, 2, 3, 4]);
        }
        wire.push(0);
        let d =
            Dictionary::parse(String::new(), &serde_json::to_vec(&til).unwrap(), b"{}").unwrap();
        let mut rates = Vec::new();
        for _ in 0..5 {
            let mut dec = Decoder::new(Framing::Cobs);
            dec.watch = (1..=n).collect();
            let mut samples = 0;
            let start = Instant::now();
            for _ in 0..20000 {
                dec.feed(black_box(&wire), &d, |e, _| {
                    samples += e.samples.as_ref().unwrap().len();
                    black_box(e);
                    Ok(())
                })
                .unwrap();
            }
            assert_eq!(samples, 20000 * n as usize);
            rates.push((samples as f64 / start.elapsed().as_secs_f64()) as usize);
        }
        rates.sort();
        println!("{n} IDs: {} records/s", rates[2]);
    }
}
