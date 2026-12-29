//! Reproducible offline correctness and isolated search timings.
use regex::Regex;
use serial_core::{Document, corpus, hex_row};
use std::{hint::black_box, sync::atomic::AtomicU64, time::Instant};

fn main() {
    for n in [10_000, 100_000, 1_000_000] {
        let started = Instant::now();
        let doc = corpus(n, false);
        let indexed = started.elapsed().as_millis();
        assert_eq!(doc.lines(), n);
        assert_eq!(doc.byte_len(), n * 80);
        let mut seed = 0x34567890u32;
        for _ in 0..1000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let pos = seed as usize % (80 * n);
            let row = pos / 80;
            assert_eq!(doc.row_at(pos), Some(row));
            assert_eq!(doc.start(row), row * 80);
            assert_eq!(&doc.row(row)[..8], format!("{row:08}").as_bytes());
        }
        println!("S1 rows={n} generated_and_indexed_ms={indexed} offsets=1000 OK");
        if n == 1_000_000 {
            for (query, step) in [
                ("MARK", 1000),
                ("DOES_NOT_EXIST", 0),
                ("stream", 1),
                ("^0000[0-9]{4}  (RX|TX)", 1),
            ] {
                let re = Regex::new(query).unwrap();
                let expected = if step == 0 {
                    vec![]
                } else {
                    (0..if query.starts_with('^') { 10000 } else { n })
                        .step_by(step)
                        .collect::<Vec<_>>()
                };
                let mut times = Vec::new();
                for _ in 0..30 {
                    let now = Instant::now();
                    let rows = doc.search(&re, &AtomicU64::new(1), 1).unwrap();
                    times.push(now.elapsed().as_micros());
                    assert_eq!(rows, expected);
                }
                times.sort();
                println!(
                    "S1 query={query:?} count={} runs=30 P50_us={} P95_us={} max_us={}",
                    expected.len(),
                    times[14],
                    times[28],
                    times[29]
                );
            }
            let before = Instant::now();
            for _ in 0..30 {
                black_box(
                    doc.copy(1..1 + 1024 * 1024, 16 * 1024 * 1024)
                        .unwrap()
                        .into_owned(),
                );
            }
            println!(
                "memory_copy_1MiB_x30_us={} clipboard=untested",
                before.elapsed().as_micros()
            );
            assert!(
                doc.copy(0..16 * 1024 * 1024 + 1, 16 * 1024 * 1024)
                    .is_none()
            );
        }
    }
    let doc = corpus(1_000_000, true);
    assert_eq!(doc.byte_len(), 107_200_000);
    for i in (0..1_000_000).step_by(100) {
        assert_eq!(doc.start(i), i / 100 * 10720);
        assert_eq!(doc.row(i).len(), 47);
        assert_eq!(doc.row(i + 90).len(), 255);
        assert_eq!(doc.row(i + 99).len(), 4095);
    }
    println!("S2 mixed lengths and 10000 block boundaries OK");
    for n in [65536, 1 << 20, 16 << 20] {
        let mut bytes = vec![b'x'; n];
        for i in [0, n / 2, n - 4] {
            bytes[i..i + 4].copy_from_slice(b"MARK");
        }
        for width in [7, 64, 4096, 65536] {
            let mut doc = Document::default();
            for block in bytes.chunks(width) {
                doc.append(block)
            }
            assert_eq!(doc.lines(), 1);
            assert_eq!(doc.row(0), bytes);
        }
    }
    println!("S3 unbroken bytes up to 16 MiB OK");
    let bytes = (0..16_000_000).map(|i| i as u8).collect::<Vec<_>>();
    for i in 0..1_000_000 {
        let h = hex_row(&bytes, i);
        assert_eq!(usize::from_str_radix(&h[..8], 16).unwrap(), i * 16);
        for j in 0..16 {
            let start = 12 + j * 3;
            assert_eq!(
                u8::from_str_radix(&h[start..start + 2], 16).unwrap(),
                (i * 16 + j) as u8
            )
        }
    }
    println!("S4 all 16000000 bytes verified");
}
