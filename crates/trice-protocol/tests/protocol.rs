use serde_json::{Value, json};
use std::{path::Path, process::Command};
use trice_protocol::{Decoder, Dictionary, Framing, trex};

fn compare(raw: &[u8], til: &[u8], expected: &[u8]) {
    let d = Dictionary::parse(String::new(), til, b"{}").unwrap();
    let expected: Vec<Value> = expected
        .split(|&b| b == 10)
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_slice(l).unwrap())
        .collect();
    assert_eq!(expected.len(), d.templates.len());
    let mut dec = Decoder::new(Framing::None);
    let mut i = 0;
    for chunk in raw.chunks(7) {
        dec.feed(chunk, &d, |e, span| {
            let want = &expected[i];
            assert_eq!(
                e.id,
                want["id"].as_u64().unwrap() as u16,
                "{:?} {}",
                span,
                e.message
            );
            assert_eq!(e.message, want["message"].as_str().unwrap(), "ID {}", e.id);
            assert_eq!(
                json!(e.fields),
                want.get("fields").cloned().unwrap_or(json!({})),
                "ID {}",
                e.id
            );
            assert_eq!(e.tag.as_ref(), want["tag"].as_str().unwrap());
            assert_eq!(e.level, want["level"].as_str().unwrap());
            assert_eq!(e.file, want["file"].as_str().unwrap_or(""));
            assert_eq!(e.line as u64, want["line"].as_u64().unwrap_or_default());
            let json: Value = serde_json::from_str(&e.log_json(&d, true).unwrap()).unwrap();
            assert_eq!(&json, want);
            i += 1;
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(i, expected.len());
    assert_eq!(dec.consumed(), raw.len());
}
#[test]
fn official_vectors() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let legacy = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/trice-lab/fixtures/v722");
    for dir in [
        fixtures,
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v727"),
        legacy,
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v726"),
    ] {
        let raw = std::fs::read(dir.join("capture.bin")).unwrap();
        let til = std::fs::read(dir.join("til.json")).unwrap();
        compare(
            &raw,
            &til,
            &std::fs::read(dir.join("expected.jsonl")).unwrap(),
        );
        // Only invoke an explicitly selected tool. Normal builds and tests work offline.
        if let Some(exe) = std::env::var_os("TRICE_EXE") {
            let output = Command::new(std::fs::canonicalize(exe).unwrap())
                .current_dir(dir)
                .args([
                    "log",
                    "-p",
                    "FILEBUFFER",
                    "-args",
                    "capture.bin",
                    "-pf",
                    "NONE",
                    "-i",
                    "til.json",
                    "-li",
                    "li.json",
                    "-hs",
                    "off",
                    "-showID",
                    "%d",
                    "-logFormat",
                    "json",
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success() && output.stderr.is_empty(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            compare(&raw, &til, &output.stdout);
            println!("official FILEBUFFER comparison passed: {} bytes", raw.len());
        }
    }
}
fn decode(kind: &str, fmt: &str, bytes: &[u8]) -> anyhow::Result<String> {
    let til = json!({"1":{"Type":kind,"Strg":fmt}});
    let d = Dictionary::parse(String::new(), &serde_json::to_vec(&til)?, b"{}")?;
    let mut data = vec![1, 64];
    data.extend((32768 | bytes.len() as u16).to_le_bytes());
    data.extend(bytes);
    trex::record(&data, &d, false).map(|e| e.message)
}
#[test]
fn float_arrays() {
    let bytes = [
        1.25f32,
        -2.5,
        -0.,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ]
    .into_iter()
    .flat_map(f32::to_le_bytes)
    .collect::<Vec<_>>();
    assert_eq!(
        decode("TRICE32_B", "%.2f ", &bytes).unwrap(),
        "1.25 -2.50 -0.00 NaN +Inf -Inf "
    );
    assert_eq!(
        decode("TRICE32_B", "%08X ", &bytes[..4]).unwrap(),
        "3FA00000 "
    );
    let data = [f64::from_bits(1), f64::MAX, 1.25]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(
        decode("trice64B", "%.3e ", &data).unwrap(),
        "4.941e-324 1.798e+308 1.250e+00 "
    );
    assert_eq!(decode("TRICE32_B", "%f", &[]).unwrap(), "");
    assert!(decode("TRICE64_B", "%f", &bytes[..4]).is_err());
    assert!(decode("TRICE16_B", "%g", &[0, 0]).is_err());
    assert!(decode("TRICE32_B", "{v:%f}", &bytes).is_err());
}
#[test]
fn reject_invalid_templates_and_limit_output() {
    for fmt in [
        "%*d",
        "%n",
        "%.*f",
        "%999999u",
        "%.129f",
        "%Ld",
        "{a:%x}{a:%u}",
        "{x.y:%u}{x->y:%x}",
        "%1$u",
        "%",
        "%λ",
        "%+💥",
    ] {
        assert!(decode("TRICE32", fmt, &[0; 4]).is_err(), "{fmt}");
    }
    assert!(decode("trice8B", "%128u", &[1; 500]).is_err());
    assert!(decode("trice8B", "%d %d", &[1, 2]).is_err());
    assert!(decode("trice16F", "call", &[1]).is_err());
    assert!(
        Dictionary::parse(
            String::new(),
            br#"{"1":{"Type":"trice","Strg":"a"},"1":{"Type":"trice","Strg":"b"}}"#,
            b"{}"
        )
        .is_err()
    );
}

#[test]
fn alignment_collisions_do_not_invent_ids_or_swallow_the_next_record() {
    let d = Dictionary::parse(
        String::new(),
        br#"{
        "1000":{"Type":"TRICE8_3","Strg":"%u %u %u"},
        "1024":{"Type":"TRICE0","Strg":"compact"},
        "1092":{"Type":"TRICE0","Strg":"aligned"}
    }"#,
        b"{}",
    )
    .unwrap();
    let first = [0xe8, 0x43, 0xbf, 3, 1, 2, 3];
    for mode in [Framing::None, Framing::Cobs, Framing::Tcobs] {
        for (suffix, expected) in [
            (&[0, 0x44, 0x44, 0xc0, 0][..], "aligned"),
            (&[0, 0x44, 0xc0, 0][..], "compact"),
            (&[0, 0x44, 0x44, 0, 0][..], "RAW"),
        ] {
            let plain = [&first[..], suffix].concat();
            let wire = match mode {
                Framing::None => plain,
                Framing::Cobs => cobs_encode(&plain),
                _ => {
                    let mut bytes = vec![];
                    for s in plain.split(|b| *b == 0) {
                        bytes.extend(s);
                        bytes.push(0x20 + s.len() as u8);
                    }
                    *bytes.last_mut().unwrap() += 0x80;
                    bytes.push(0);
                    bytes
                }
            };
            for width in 1..=wire.len() {
                let mut dec = Decoder::new(mode);
                let mut rows = vec![];
                for chunk in wire.chunks(width) {
                    dec.feed(chunk, &d, |e, r| {
                        if e.level == "RAW" {
                            assert!(e.message.contains("歧义"), "{}", e.message);
                            rows.push(e.level);
                        } else {
                            if mode == Framing::None && e.id == 1092 {
                                assert_eq!(r, 8..12);
                            }
                            rows.push(e.message);
                        }
                        Ok(())
                    })
                    .unwrap();
                }
                assert_eq!(rows, ["1 2 3", expected], "{mode:?} width={width}");
            }
        }
    }
    // Even without the middle template, keep the unknown ID and the following row.
    let unknown = [&first[..], &[0, 0x44, 0x45, 0xc0, 0], &[0, 0x44, 0xc1, 0]].concat();
    for mode in [Framing::None, Framing::Cobs] {
        let wire = if mode == Framing::Cobs {
            cobs_encode(&unknown)
        } else {
            unknown.clone()
        };
        let mut ids = vec![];
        Decoder::new(mode)
            .feed(&wire, &d, |e, _| {
                ids.push(e.id);
                Ok(())
            })
            .unwrap();
        assert_eq!(ids, [1000, 1348, 1024]);
    }
    let bytes = [&first[..], &[0, 0x44, 0x44, 0xc0, 0], &[0, 0x44, 0xc1, 0]].concat();
    let mut auto = Decoder::new(Framing::Auto);
    let mut ids = vec![];
    auto.feed(&bytes, &d, |e, _| {
        ids.push(e.id);
        Ok(())
    })
    .unwrap();
    assert_eq!(auto.mode, Framing::None);
    assert_eq!(ids, [1000, 1092, 1024]);

    let noisy = [&[0x05, 0x00, 0xaa][..], &bytes].concat();
    for width in 1..=noisy.len() {
        let mut decoder = Decoder::new(Framing::None);
        let mut good = vec![];
        for chunk in noisy.chunks(width) {
            decoder
                .feed(chunk, &d, |event, range| {
                    if event.level != "RAW" {
                        good.push((event.id, range));
                    }
                    Ok(())
                })
                .unwrap();
        }
        assert!(!decoder.lost());
        assert_eq!(good, [(1000, 3..10), (1092, 11..15), (1024, 15..19)]);
    }
}

#[test]
fn framed_recovery_and_padding() {
    let d=Dictionary::parse(String::new(),br#"{"0":{"Type":"TRICE0","Strg":"boot"},"1000":{"Type":"TRICE8_1","Strg":"msg:%u"},"1001":{"Type":"TRICE32","Strg":"msg:{x:%d%d}"}}"#,br#"{"20":{"File":"old.c","Line":10}}"#).unwrap();
    let base = [0xe8, 0x43, 0xc0, 1, 7];
    let read = |mode, raw: &[u8]| {
        let mut events = vec![];
        let mut dec = Decoder::new(mode);
        for b in raw {
            dec.feed(&[*b], &d, |e, r| {
                events.push((e, r));
                Ok(())
            })
            .unwrap();
        }
        events
    };
    let plain = [&base[..], &[0, 0, 0], &base].concat();
    let rows = read(Framing::None, &plain);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].1, 8..13);
    let rows = read(Framing::None, &[&[255, 0][..], &base, &base].concat());
    assert_eq!(rows.iter().filter(|r| r.0.message == "7").count(), 2);
    let rows = read(Framing::None, &[0, 64, 192, 0]);
    assert_eq!(rows[0].0.message, "boot");
    assert_eq!(read(Framing::None, &[233, 67, 192, 0])[0].0.id, 1001);
    for mode in [Framing::Cobs, Framing::Tcobs] {
        let pack = |plain: &[u8]| {
            let mut wire = vec![];
            for seg in plain.split(|b| *b == 0) {
                if mode == Framing::Cobs {
                    wire.push(1 + seg.len() as u8)
                }
                wire.extend(seg);
                if mode == Framing::Tcobs {
                    wire.push(0x20 + seg.len() as u8)
                }
            }
            if mode == Framing::Tcobs {
                *wire.last_mut().unwrap() += 0x80
            }
            wire.push(0);
            wire
        };
        assert!(read(mode, &pack(&[])).is_empty());
        let rows = read(mode, &pack(&plain));
        assert_eq!(rows.len(), 2);
        let rows = read(mode, &pack(&[&base[..], &[0x55]].concat()));
        assert_eq!(rows[0].0.message, "7");
        assert_eq!(rows[1].0.level, "RAW");
        let mode = mode.with_d16(true);
        assert_eq!(Framing::parse(mode.code()).unwrap(), mode);
        let rows = read(mode, &pack(&[232, 131, 232, 131, 0x34, 0x12, 192, 1, 7]));
        assert_eq!(rows[0].0.extra["ts16"], 4660);
        assert!(
            rows[0]
                .0
                .log_json(&d, false)
                .unwrap()
                .contains(r#""ts16":"4_660""#)
        );
    }
}

#[test]
fn multi_id_observation_and_strict_packets() {
    let til = br#"{"1":{"Type":"TRICE8_1","Strg":"%d"},"2":{"Type":"TRICE8_1","Strg":"%u"}}"#;
    let mut d = Dictionary::parse(String::new(), til, b"{}").unwrap();
    let wire = [11, 1, 64, 192, 1, 255, 2, 64, 193, 1, 8, 0];
    for cut in 0..=wire.len() {
        let mut dec = Decoder::new(Framing::Cobs);
        dec.watch = vec![1, 2];
        let mut got = vec![];
        for part in [&wire[..cut], &wire[cut..]] {
            dec.feed(part, &d, |e, range| {
                assert_eq!(range, 0..wire.len());
                got.push((e.id, e.samples.unwrap()[0]));
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(got, [(1, -1.), (2, 8.)]);
    }
    let mut hist = vec![];
    trice_protocol::framing::numeric_batch(
        Framing::Cobs,
        &wire,
        &d,
        &[1, 2],
        &mut vec![],
        |id, i, v| hist.push((i, id, v[0])),
    )
    .unwrap();
    assert_eq!(hist, [(0, 1, -1.), (1, 2, 8.)]);
    d.options.single = true;
    let mut n = 0;
    Decoder::new(Framing::Cobs)
        .feed(&wire, &d, |e, _| {
            assert_eq!(e.level, "RAW");
            n += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn counted_extension_big_endian_and_id_zero() {
    use trice_protocol::{Extension, Options, Width};
    for extension in [Extension::Text, Extension::Hex, Extension::Ignore] {
        let d = Dictionary::configured(
            String::new(),
            br#"{"0":{"Type":"trice","Strg":"%u"}}"#,
            b"{}",
            Options {
                extension,
                big: true,
                width: Width::Bits16,
                single: false,
                ..Options::default()
            },
        )
        .unwrap();
        let wire = [0, 2, 65, 66, 128, 0, 0x12, 0x34, 2, 192, 1, 2];
        for cut in 0..=wire.len() {
            let mut dec = Decoder::new(Framing::None);
            dec.watch = vec![0];
            let mut rows = vec![];
            for part in [&wire[..cut], &wire[cut..]] {
                dec.feed(part, &d, |e, r| {
                    rows.push((e, r));
                    Ok(())
                })
                .unwrap();
            }
            let (e, r) = rows.pop().unwrap();
            assert_eq!(r, 4..12);
            assert_eq!(e.message, "258");
            assert_eq!(e.extra["ts16"], 4660);
            assert_eq!(e.samples.unwrap()[0], 258.);
            if extension == Extension::Ignore {
                assert!(rows.is_empty());
            } else {
                assert_eq!(rows[0].0.extra["typeX0"], 2);
                assert_eq!(
                    rows[0].0.message,
                    if extension == Extension::Hex {
                        "41 42"
                    } else {
                        "AB"
                    }
                );
            }
        }
    }
}

#[test]
fn official_big_endian_alias_and_extension() {
    use trice_protocol::{Extension, Options, Width};
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v727");
    let d = Dictionary::configured(
        String::new(),
        include_bytes!("v727/til.json"),
        b"{}",
        Options {
            big: true,
            width: Width::Bits16,
            extension: Extension::Text,
            single: false,
            ..Options::default()
        },
    )
    .unwrap();
    let mut rows = vec![];
    Decoder::new(Framing::None)
        .feed(&[0, 2, 65, 66, 71, 208, 2, 192, 1, 2], &d, |e, _| {
            rows.push(serde_json::from_str::<Value>(&e.log_json(&d, true)?)?);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        rows,
        [
            json!({"tag":"untagged","level":"INFO","message":"AB"}),
            json!({"tag":"ERROR","level":"ERROR","message":"failure=258","id":2000})
        ]
    );
    if let Some(exe) = std::env::var_os("TRICE_EXE") {
        let result = Command::new(std::fs::canonicalize(exe).unwrap())
            .current_dir(dir)
            .args([
                "log",
                "-p",
                "HEX",
                "-args",
                "00 02 41 42 47 D0 02 C0 01 02",
                "-pf",
                "NONE",
                "-i",
                "til.json",
                "-li",
                "li.json",
                "-hs",
                "off",
                "-showID",
                "%d",
                "-logFormat",
                "json",
                "-triceEndianness",
                "bigEndian",
                "-defaultTRICEBitwidth",
                "16",
                "-typeX0",
                "counted:%s",
            ])
            .output()
            .unwrap();
        assert!(result.status.success() && result.stderr.is_empty());
        let reference = serde_json::Deserializer::from_slice(&result.stdout)
            .into_iter::<Value>()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(rows, reference);
    }
}

fn cobs_encode(plain: &[u8]) -> Vec<u8> {
    let mut wire = Vec::new();
    for seg in plain.split(|&b| b == 0) {
        let mut rest = seg;
        while rest.len() >= 254 {
            wire.push(255);
            wire.extend_from_slice(&rest[..254]);
            rest = &rest[254..];
        }
        wire.push(1 + rest.len() as u8);
        wire.extend_from_slice(rest);
    }
    wire.push(0);
    wire
}

fn hex_args(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn xtea_encrypted_cobs_tcobs_and_auto_detection() {
    use trice_protocol::{Options, XteaKey};

    let til = br#"{
        "1":{"Type":"TRICE0","Strg":"boot"},
        "2":{"Type":"TRICE8_1","Strg":"v=%u"},
        "3":{"Type":"TRICE32_2","Strg":"a=%d b=%d"}
    }"#;
    let pw = "MySecret";
    let key = XteaKey::from_password(pw);

    // 1) Little-endian COBS: 4B TRICE0 + 4 zero pad, 4B+8B+4 zero pad, and 12B+4 zero pad.
    let mut blk1 = vec![0x01, 0x40, 0xC0, 0x00, 0, 0, 0, 0];
    let mut blk2 = vec![
        0x01, 0x40, 0xC1, 0x00, 0x02, 0x40, 0xC2, 0x01, 7, 0, 0, 0, 0, 0, 0, 0,
    ];
    let mut blk3 = vec![0x03, 0x40, 0xC3, 0x08];
    blk3.extend_from_slice(&(-5i32).to_le_bytes());
    blk3.extend_from_slice(&99i32.to_le_bytes());
    blk3.extend_from_slice(&[0, 0, 0, 0]);
    for b in [&mut blk1, &mut blk2, &mut blk3] {
        key.encrypt_in_place(b).unwrap();
    }
    let wire_le = [cobs_encode(&blk1), cobs_encode(&blk2), cobs_encode(&blk3)].concat();

    let d_le = Dictionary::configured(
        String::new(),
        til,
        b"{}",
        Options {
            xtea: Some(key),
            ..Options::default()
        },
    )
    .unwrap();
    let mut rows_le = Vec::new();
    let mut dec = Decoder::new(Framing::Auto);
    for chunk in wire_le.chunks(5) {
        dec.feed(chunk, &d_le, |e, _| {
            rows_le.push(serde_json::from_str::<Value>(&e.log_json(&d_le, false)?)?);
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(dec.mode, Framing::Cobs);
    assert_eq!(
        rows_le,
        [
            json!({"tag":"untagged","level":"INFO","message":"boot"}),
            json!({"tag":"untagged","level":"INFO","message":"boot"}),
            json!({"tag":"untagged","level":"INFO","message":"v=7"}),
            json!({"tag":"untagged","level":"INFO","message":"a=-5 b=99"}),
        ]
    );

    // 2) TCOBSv1 encrypted frame (`blk1` has no 0x00 bytes -> single NOP sigil + delimiter).
    assert!(!blk1.contains(&0));
    let mut wire_tcobs = blk1.clone();
    wire_tcobs.push(0xA0 + blk1.len() as u8);
    wire_tcobs.push(0);
    let mut rows_tcobs = Vec::new();
    Decoder::new(Framing::Tcobs)
        .feed(&wire_tcobs, &d_le, |e, _| {
            rows_tcobs.push(serde_json::from_str::<Value>(&e.log_json(&d_le, false)?)?);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        rows_tcobs,
        [json!({"tag":"untagged","level":"INFO","message":"boot"})]
    );

    // 3) Big-endian target + XTEA (block cipher stays LE while TREX header/args are BE).
    let mut blk_be = vec![0x40, 0x03, 0x08, 0xC0];
    blk_be.extend_from_slice(&(-5i32).to_be_bytes());
    blk_be.extend_from_slice(&99i32.to_be_bytes());
    blk_be.extend_from_slice(&[0, 0, 0, 0]);
    key.encrypt_in_place(&mut blk_be).unwrap();
    let wire_be = cobs_encode(&blk_be);
    let d_be = Dictionary::configured(
        String::new(),
        til,
        b"{}",
        Options {
            big: true,
            xtea: Some(key),
            ..Options::default()
        },
    )
    .unwrap();
    let mut rows_be = Vec::new();
    Decoder::new(Framing::Cobs)
        .feed(&wire_be, &d_be, |e, _| {
            rows_be.push(serde_json::from_str::<Value>(&e.log_json(&d_be, false)?)?);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        rows_be,
        [json!({"tag":"untagged","level":"INFO","message":"a=-5 b=99"})]
    );

    // 4) Wrong password or unaligned ciphertext yields diagnostic RAW issues cleanly.
    let d_wrong = Dictionary::configured(
        String::new(),
        til,
        b"{}",
        Options {
            xtea: Some(XteaKey::from_password("WrongPass")),
            ..Options::default()
        },
    )
    .unwrap();
    let mut issues = 0;
    Decoder::new(Framing::Cobs)
        .feed(&cobs_encode(&blk1), &d_wrong, |e, _| {
            if e.level == "RAW" {
                issues += 1;
            }
            Ok(())
        })
        .unwrap();
    assert!(issues >= 1);
    let mut unaligned = 0;
    Decoder::new(Framing::Cobs)
        .feed(&cobs_encode(&[1, 2, 3, 4, 5]), &d_le, |e, _| {
            assert_eq!(e.level, "RAW");
            unaligned += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(unaligned, 1);

    // 5) Direct official `trice.exe` cross-check when `TRICE_EXE` is set.
    if let Some(exe) = std::env::var_os("TRICE_EXE") {
        let exe = std::fs::canonicalize(exe).unwrap();
        let tmp = std::env::current_dir()
            .unwrap()
            .join("target/trice-xtea-test");
        std::fs::create_dir_all(&tmp).unwrap();
        let til_path = tmp.join("til.json");
        std::fs::write(&til_path, til).unwrap();

        for (pf, endian, wire, want) in [
            ("COBS", "littleEndian", &wire_le[..], &rows_le[..]),
            ("TCOBSv1", "littleEndian", &wire_tcobs[..], &rows_tcobs[..]),
            ("COBS", "bigEndian", &wire_be[..], &rows_be[..]),
        ] {
            let out = Command::new(&exe)
                .args([
                    "log",
                    "-p",
                    "HEX",
                    "-args",
                    &hex_args(wire),
                    "-pf",
                    pf,
                    "-i",
                    til_path.to_str().unwrap(),
                    "-li",
                    "off",
                    "-hs",
                    "off",
                    "-pw",
                    pw,
                    "-triceEndianness",
                    endian,
                    "-logFormat",
                    "json",
                ])
                .output()
                .unwrap();
            assert!(
                out.status.success() && out.stderr.is_empty(),
                "{pf}/{endian}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let reference = serde_json::Deserializer::from_slice(&out.stdout)
                .into_iter::<Value>()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(want, reference.as_slice(), "XTEA mismatch on {pf}/{endian}");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[test]
fn signed_radix_all_ignore_and_custom_tag_rules() {
    use trice_protocol::{Extension, Options, TagRules};

    // 1) `-unsigned=false` (`Options.signed_radix = true`)
    let til_radix = br#"{
        "1":{"Type":"TRICE8_3","Strg":"%x %o %b"},
        "2":{"Type":"TRICE32_3","Strg":"%x %o %b"},
        "3":{"Type":"TRICE32_1","Strg":"%#x"},
        "4":{"Type":"TRICE32_1","Strg":"%#o"},
        "5":{"Type":"TRICE32_1","Strg":"%O"},
        "6":{"Type":"TRICE32_1","Strg":"%#06x"},
        "7":{"Type":"TRICE32_1","Strg":"%02x"},
        "8":{"Type":"TRICE32_1","Strg":"%p"},
        "9":{"Type":"TRICE64_1","Strg":"%x"},
        "10":{"Type":"TRICE8_B","Strg":"%x "}
    }"#;
    let rec = |id: u16, payload: &[u8]| -> Vec<u8> {
        let mut raw = Vec::new();
        raw.extend_from_slice(&(0x4000u16 | id).to_le_bytes());
        raw.extend_from_slice(&(((payload.len() as u16) << 8) | 0xC0).to_le_bytes());
        raw.extend_from_slice(payload);
        while raw.len() % 4 != 0 {
            raw.push(0);
        }
        raw
    };
    let mut wire_radix = Vec::new();
    wire_radix.extend(rec(1, &[0xFF, 0xFF, 0xFF]));
    wire_radix.extend(rec(
        2,
        &[
            (-1i32).to_le_bytes(),
            (-8i32).to_le_bytes(),
            (-5i32).to_le_bytes(),
        ]
        .concat(),
    ));
    wire_radix.extend(rec(3, &(-1i32).to_le_bytes()));
    wire_radix.extend(rec(4, &(-8i32).to_le_bytes()));
    wire_radix.extend(rec(5, &(-8i32).to_le_bytes()));
    wire_radix.extend(rec(6, &(-1i32).to_le_bytes()));
    wire_radix.extend(rec(7, &(-1i32).to_le_bytes()));
    wire_radix.extend(rec(8, &(-1i32).to_le_bytes()));
    wire_radix.extend(rec(9, &(-1i64).to_le_bytes()));
    wire_radix.extend(rec(10, &[0xFF, 0x01]));

    let d_radix = Dictionary::configured(
        String::new(),
        til_radix,
        b"{}",
        Options {
            signed_radix: true,
            ..Options::default()
        },
    )
    .unwrap();
    let mut rows_radix = Vec::new();
    Decoder::new(Framing::None)
        .feed(&wire_radix, &d_radix, |e, _| {
            rows_radix.push(serde_json::from_str::<Value>(&e.log_json(&d_radix, false)?)?);
            Ok(())
        })
        .unwrap();
    let msgs: Vec<&str> = rows_radix
        .iter()
        .map(|v| v["message"].as_str().unwrap())
        .collect();
    assert_eq!(
        msgs,
        [
            "-1 -1 -1",
            "-1 -10 -101",
            "-0x1",
            "-010",
            "-0o10",
            "-0x00001",
            "-1",
            "ffffffff",
            "-1",
            "-1 1 ",
        ]
    );

    // 2) `-typeX0 all:ignore` (`Extension::AllIgnore`) in COBS
    let til_x0 = br#"{"1":{"Type":"TRICE0","Strg":"ok"}}"#;
    let d_x0 = Dictionary::configured(
        String::new(),
        til_x0,
        b"{}",
        Options {
            extension: Extension::AllIgnore,
            ..Options::default()
        },
    )
    .unwrap();
    let wire_x0 = [cobs_encode(&[0x05, 0x00, 0xAA, 0xBB]), cobs_encode(&rec(1, &[]))].concat();
    let mut rows_x0 = Vec::new();
    Decoder::new(Framing::Cobs)
        .feed(&wire_x0, &d_x0, |e, _| {
            rows_x0.push(serde_json::from_str::<Value>(&e.log_json(&d_x0, false)?)?);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        rows_x0,
        [json!({"tag":"untagged","level":"INFO","message":"ok"})]
    );

    let unframed = [vec![2, 0, 0xaa, 0xbb], rec(1, &[]).to_vec()].concat();
    for cut in 0..=unframed.len() {
        let mut decoder = Decoder::new(Framing::None);
        let mut ids = Vec::new();
        for part in [&unframed[..cut], &unframed[cut..]] {
            decoder.feed(part, &d_x0, |e, _| {
                ids.push(e.id);
                Ok(())
            }).unwrap();
        }
        assert_eq!(ids, [1], "split at {cut}");
    }

    // 3) `-utag` and `-alias Name:Tag` (`TagRules`)
    let til_tags = br#"{
        "1":{"Type":"TRICE32_1","Strg":"motor:rpm=%d"},
        "2":{"Type":"TRICE32_1","Strg":"MOTOR:rpm=%d"},
        "3":{"Type":"TRICE0","Strg":"msg:hi"},
        "4":{"Type":"myLog","Strg":"err:rpm=%d"}
    }"#;
    let mut rules = TagRules::default();
    rules.register_tag("motor", Some(150)).unwrap();
    rules.register_tag("msg", Some(750)).unwrap();
    rules.register_alias("myLog", "motor").unwrap();
    let d_tags =
        Dictionary::configured_with_rules(String::new(), til_tags, b"{}", Options::default(), Some(&rules))
            .unwrap();
    let mut wire_tags = Vec::new();
    wire_tags.extend(rec(1, &3000i32.to_le_bytes()));
    wire_tags.extend(rec(2, &3000i32.to_le_bytes()));
    wire_tags.extend(rec(3, &[]));
    wire_tags.extend(rec(4, &3000i32.to_le_bytes()));
    let mut rows_tags = Vec::new();
    Decoder::new(Framing::None)
        .feed(&wire_tags, &d_tags, |e, _| {
            rows_tags.push(serde_json::from_str::<Value>(&e.log_json(&d_tags, false)?)?);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        rows_tags,
        [
            json!({"tag":"MOTOR","level":"TRACE","message":"rpm=3000"}),
            json!({"tag":"MOTOR","level":"TRACE","message":"MOTOR:rpm=3000"}),
            json!({"tag":"MESSAGE","level":"ERROR","message":"hi"}),
            json!({"tag":"MOTOR","level":"TRACE","message":"err:rpm=3000"}),
        ]
    );

    // 4) Direct official `trice.exe` cross-check when `TRICE_EXE` is set.
    if let Some(exe) = std::env::var_os("TRICE_EXE") {
        let exe = std::fs::canonicalize(exe).unwrap();
        let tmp = std::env::current_dir()
            .unwrap()
            .join("target/trice-parity-test");
        std::fs::create_dir_all(&tmp).unwrap();

        let check = |name: &str, til: &[u8], pf: &str, wire: &[u8], extra: &[&str], want: &[Value]| {
            let p = tmp.join(format!("{name}.json"));
            std::fs::write(&p, til).unwrap();
            let mut args = vec![
                "log",
                "-p",
                "HEX",
                "-args",
            ];
            let hx = hex_args(wire);
            args.push(&hx);
            args.extend_from_slice(&[
                "-pf",
                pf,
                "-i",
                p.to_str().unwrap(),
                "-li",
                "off",
                "-hs",
                "off",
                "-logFormat",
                "json",
            ]);
            args.extend_from_slice(extra);
            let out = Command::new(&exe).args(&args).output().unwrap();
            assert!(
                out.status.success() && out.stderr.is_empty(),
                "{name}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let reference = serde_json::Deserializer::from_slice(&out.stdout)
                .into_iter::<Value>()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            assert_eq!(want, reference.as_slice(), "official mismatch on {name}");
        };

        check("radix", til_radix, "NONE", &wire_radix, &["-unsigned=false"], &rows_radix);
        check("all_ignore", til_x0, "COBS", &wire_x0, &["-typeX0", "all:ignore"], &rows_x0);
        check(
            "tags",
            til_tags,
            "NONE",
            &wire_tags,
            &["-utag", "motor:150", "-utag", "msg:750", "-alias", "myLog:motor"],
            &rows_tags,
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[test]
fn p0_1_none_four_byte_padding_auto_and_noise_resync() {
    use trice_protocol::Options;
    // ID 1: TRICE8_1 (4+1 = 5 B + 3 zero pad = 8 B)
    // ID 2: TRICE16_1 (4+2 = 6 B + 2 zero pad = 8 B)
    // ID 3: TRICE0 with ts16 (6 B header, 0 B payload -> 0 pad per official trice v2.0.0)
    let til = br#"{
        "1":{"Type":"TRICE8_1","Strg":"v=%u"},
        "2":{"Type":"TRICE16_1","Strg":"w=%u"},
        "3":{"Type":"TRICE0","Strg":"tick"}
    }"#;
    let dict = Dictionary::configured(String::new(), til, b"{}", Options::default()).unwrap();

    // Official 4-byte payload-padded NONE stream:
    let r1: &[u8] = &[0x01, 0x40, 0xC0, 0x01, 0x07, 0x00, 0x00, 0x00]; // 5 B + 3 pad
    let r2: &[u8] = &[0x02, 0x40, 0xC1, 0x02, 0x34, 0x12, 0x00, 0x00]; // 6 B + 2 pad
    let r3: &[u8] = &[0x01, 0x40, 0xC2, 0x01, 0x09, 0x00, 0x00, 0x00]; // 5 B + 3 pad
    let r4: &[u8] = &[0x03, 0x80, 0x78, 0x56, 0xC3, 0x00]; // 6 B ts16 + 0 pad
    let clean = [r1, r2, r3, r4].concat();

    // 1) AUTO mode locks onto Framing::None even with 4-byte zero padding.
    let mut auto = Decoder::new(Framing::Auto);
    let mut got_auto = Vec::new();
    auto.feed(&clean, &dict, |e, _| {
        got_auto.push(e.message);
        Ok(())
    })
    .unwrap();
    assert_eq!(auto.mode, Framing::None);
    assert_eq!(got_auto, ["v=7", "w=4660", "v=9", "tick"]);

    // 2) NONE mode recovers cleanly after noise bytes that trigger desync (selector 0 -> lost)
    // followed by two 4-byte zero-padded records.
    let mut noisy = vec![0x05, 0x00, 0xAA];
    noisy.extend_from_slice(&clean);
    let mut none = Decoder::new(Framing::None);
    let mut got_noisy = Vec::new();
    none.feed(&noisy, &dict, |e, _| {
        if e.level != "RAW" {
            got_noisy.push(e.message);
        }
        Ok(())
    })
    .unwrap();
    assert!(!none.lost(), "NONE must resync after noise on 4-byte padded records");
    assert_eq!(got_noisy, ["v=7", "w=4660", "v=9", "tick"]);

    // 3) Cross-check clean stream against official trice.exe v2.0.0 when TRICE_EXE is set.
    if let Ok(exe) = std::env::var("TRICE_EXE") {
        let tmp = std::env::current_dir()
            .unwrap()
            .join(format!("target/tmp_p0_1_resync_{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let til_p = tmp.join("til.json");
        let bin_p = tmp.join("clean.bin");
        std::fs::write(&til_p, til).unwrap();
        std::fs::write(&bin_p, &clean).unwrap();
        let out = Command::new(&exe)
            .args([
                "log",
                "-p",
                "FILEBUFFER",
                "-args",
                bin_p.to_str().unwrap(),
                "-pf",
                "NONE",
                "-i",
                til_p.to_str().unwrap(),
                "-li",
                "off",
                "-hs",
                "off",
                "-logFormat",
                "json",
            ])
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&tmp);
        assert!(out.status.success());
        let official: Vec<String> = serde_json::Deserializer::from_slice(&out.stdout)
            .into_iter::<Value>()
            .map(|v| v.unwrap()["message"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(got_auto, official);
    }
}

#[test]
fn p2_1_signed_radix_sample_matches_text_and_big_endian_arrays_match_official() {
    use trice_protocol::Options;

    // 1) `-unsigned=false` (`signed_radix = true`): %x sample must be negative (-5.0), matching text "-5".
    let til = br#"{"1":{"Type":"TRICE32_1","Strg":"%x"}}"#;
    let dict = Dictionary::configured(
        String::new(),
        til,
        b"{}",
        Options {
            signed_radix: true,
            ..Options::default()
        },
    )
    .unwrap();
    let mut pkt = vec![0x01, 0x40, 0xC0, 0x04];
    pkt.extend_from_slice(&(-5i32).to_le_bytes());
    let mut dec = Decoder::new(Framing::None);
    dec.watch.push(1);
    let mut seen = Vec::new();
    dec.feed(&pkt, &dict, |e, _| {
        seen.push((e.message, e.samples));
        Ok(())
    })
    .unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, "-5");
    assert_eq!(seen[0].1.as_deref(), Some(&[-5.0f64][..]));

    // 2) Big-endian target arrays/functions & zero-precision match official trice.exe v2.0.0.
    let til_be = br#"{
        "10":{"Type":"TRICE16_B","Strg":"%04X "},
        "11":{"Type":"TRICE32_B","Strg":"%08X "},
        "12":{"Type":"TRICE16_F","Strg":"fn"},
        "13":{"Type":"TRICE32_3","Strg":"%+.0d|%#.0o|%#.0x"}
    }"#;
    let dict_be = Dictionary::configured(
        String::new(),
        til_be,
        b"{}",
        Options {
            big: true,
            ..Options::default()
        },
    )
    .unwrap();
    let wire_be: Vec<u8> = vec![
        0x40, 0x0a, 0x04, 0xc0, 0x01, 0x02, 0x03, 0x04,
        0x40, 0x0b, 0x04, 0xc1, 0x11, 0x22, 0x33, 0x44,
        0x40, 0x0c, 0x04, 0xc2, 0x01, 0x02, 0x03, 0x04,
        0x40, 0x0d, 0x0c, 0xc3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let mut msgs = Vec::new();
    Decoder::new(Framing::None)
        .feed(&wire_be, &dict_be, |e, _| {
            msgs.push(e.message);
            Ok(())
        })
        .unwrap();
    assert_eq!(msgs, ["0201 0403 ", "44332211 ", "fn(0201)(0403)\n", "||"]);
}

#[test]
fn auto_detection_fast_lock_mid_stream_and_nonzero_none() {
    use trice_protocol::{Extension, Options};

    let til = br#"{"1000":{"Type":"TRICE32_1","Strg":"v=%u"}}"#;
    let dict = Dictionary::configured(String::new(), til, b"{}", Options::default()).unwrap();

    // 1) Pure non-zero NONE stream (no 0x00 bytes): locks Framing::None on record 3 instead of stalling.
    let none_rec = |cy: u8, val: u32| -> Vec<u8> {
        let mut r = vec![0xe8, 0x43, cy, 0x04];
        r.extend_from_slice(&val.to_le_bytes());
        r
    };
    let nonzero_none = [
        none_rec(0xc0, 0x0101_0101),
        none_rec(0xc1, 0x0202_0202),
        none_rec(0xc2, 0x0303_0303),
    ]
    .concat();
    assert!(!nonzero_none.contains(&0));
    let mut dec = Decoder::new(Framing::Auto);
    let mut got = Vec::new();
    dec.feed(&nonzero_none, &dict, |e, _| {
        got.push(e.message);
        Ok(())
    })
    .unwrap();
    assert_eq!(dec.mode, Framing::None);
    assert_eq!(got, ["v=16843009", "v=33686018", "v=50529027"]);

    // 2) Clean COBS stream: lock at the first complete, unique packet.
    let c1 = cobs_encode(&none_rec(0xc0, 7));
    let c2 = cobs_encode(&none_rec(0xc1, 9));
    let mut dec = Decoder::new(Framing::Auto);
    let mut got = Vec::new();
    dec.feed(&c1, &dict, |e, _| {
        got.push(e.message);
        Ok(())
    })
    .unwrap();
    assert_eq!(dec.mode, Framing::Cobs);
    assert_eq!(got, ["v=7"]);
    dec.feed(&c2, &dict, |e, _| {
        got.push(e.message);
        Ok(())
    })
    .unwrap();
    assert_eq!(dec.mode, Framing::Cobs);
    assert_eq!(got, ["v=7", "v=9"]);

    // 3) Mid-stream connect: leading partial frame tail + 0x00 + 2 valid COBS frames locks cleanly.
    let mid_stream = [&[0xde, 0xad, 0xbe, 0x00][..], &c1, &c2].concat();
    let mut dec = Decoder::new(Framing::Auto);
    let mut levels_msgs = Vec::new();
    dec.feed(&mid_stream, &dict, |e, _| {
        levels_msgs.push((e.level, e.message));
        Ok(())
    })
    .unwrap();
    assert_eq!(dec.mode, Framing::Cobs);
    assert_eq!(levels_msgs.len(), 3);
    assert_eq!(levels_msgs[0].0, "RAW");
    assert_eq!(levels_msgs[1].1, "v=7");
    assert_eq!(levels_msgs[2].1, "v=9");

    // 4) Bogus TypeX0 NONE length (when extension != Error) must not block COBS locking on packet 2.
    let c_ext1 = cobs_encode(&[0x01, 0x40, 0xc0, 0x04, 1, 0, 0, 0]);
    // First two bytes of c_ext1 are [0x06, 0x01] -> LE word 0x0106 -> top bits 00 (TypeX0, len 264)!
    assert_eq!(u16::from_le_bytes([c_ext1[0], c_ext1[1]]) >> 14, 0);
    let til1 = br#"{"1":{"Type":"TRICE32_1","Strg":"x=%u"}}"#;
    let dict_ext = Dictionary::configured(
        String::new(),
        til1,
        b"{}",
        Options {
            extension: Extension::Hex,
            ..Options::default()
        },
    )
    .unwrap();
    let mut dec = Decoder::new(Framing::Auto);
    let mut got = Vec::new();
    let c_ext2 = cobs_encode(&[0x01, 0x40, 0xc1, 0x04, 2, 0, 0, 0]);
    dec.feed(&[c_ext1, c_ext2].concat(), &dict_ext, |e, _| {
        got.push(e.message);
        Ok(())
    })
    .unwrap();
    assert_eq!(dec.mode, Framing::Cobs);
    assert_eq!(got, ["x=1", "x=2"]);
}

#[test]
fn single_packet_mode_allows_8_byte_xtea_zero_padding() {
    use trice_protocol::{Options, XteaKey};

    let til = br#"{"1":{"Type":"TRICE0","Strg":"boot"}}"#;
    let key = XteaKey::from_password("TestSingleXtea");
    // 4-byte TRICE0 record + 4 trailing zero pad bytes to reach XTEA 8-byte block alignment.
    let mut blk = vec![0x01, 0x40, 0xC0, 0x00, 0, 0, 0, 0];
    key.encrypt_in_place(&mut blk).unwrap();
    let wire = cobs_encode(&blk);

    let dict = Dictionary::configured(
        String::new(),
        til,
        b"{}",
        Options {
            single: true,
            xtea: Some(key),
            ..Options::default()
        },
    )
    .unwrap();
    let mut dec = Decoder::new(Framing::Cobs);
    let mut msgs = Vec::new();
    dec.feed(&wire, &dict, |e, _| {
        msgs.push(e.message);
        Ok(())
    })
    .unwrap();
    assert_eq!(msgs, ["boot"]);
}
