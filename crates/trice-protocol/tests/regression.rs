use serde_json::json;
use trice_protocol::{Decoder, Dictionary, Framing, Options, trex};

fn dict() -> Dictionary {
    Dictionary::parse(
        String::new(),
        br#"{"1000":{"Type":"TRICE8_B","Strg":"%02X "}}"#,
        b"{}",
    )
    .unwrap()
}

#[test]
fn auto_accepts_type_x0_without_counting_it_as_dictionary_evidence() {
    use trice_protocol::Extension;
    let plain = [2, 0, b'A', b'B', 1, 0x40, 0xc0, 0];
    let cobs = [2, 2, 6, b'A', b'B', 1, 0x40, 0xc0, 1, 0];
    let tcobs = [2, 0x21, b'A', b'B', 1, 0x40, 0xc0, 0x25, 0];
    for (extension, message) in [(Extension::Text, "AB"), (Extension::Hex, "41 42")] {
        let dict = Dictionary::configured(
            String::new(),
            br#"{"1":{"Type":"TRICE0","Strg":"ok"}}"#,
            b"{}",
            Options { extension, ..Default::default() },
        )
        .unwrap();
        for (mode, packet) in [
            (Framing::Cobs, &cobs[..]),
            (Framing::Tcobs, &tcobs[..]),
            (Framing::None, &plain[..]),
        ] {
            let wire = packet.repeat(3);
            for cut in 0..=wire.len() {
                let mut decoder = Decoder::new(Framing::Auto);
                let mut rows = Vec::new();
                for chunk in [&wire[..cut], &wire[cut..]] {
                    decoder.feed(chunk, &dict, |event, span| {
                        rows.push((event.is_extension(), event.message, span));
                        Ok(())
                    }).unwrap();
                }
                assert_eq!(decoder.mode, mode, "{mode:?} split at {cut}");
                assert_eq!(rows.len(), 6);
                for (i, pair) in rows.chunks_exact(2).enumerate() {
                    let start = i * packet.len();
                    let end = start + packet.len();
                    let mid = start + 4;
                    assert_eq!(pair[0], (true, message.into(), start..if mode.unframed() { mid } else { end }));
                    assert_eq!(pair[1], (false, "ok".into(), (if mode.unframed() { mid } else { start })..end));
                }
            }
        }
        for packet in [&[2, 2, 3, b'A', b'B', 0][..], &plain[..4]] {
            let mut decoder = Decoder::new(Framing::Auto);
            decoder.feed(&packet.repeat(4), &dict, |_, _| panic!("X0 alone is ambiguous")).unwrap();
            assert_eq!(decoder.mode, Framing::Auto);
        }
    }
}

#[test]
fn byte_array_fast_path_matches_watched_formatter() {
    for fmt in ["%02x", "%02X ", "data:%02X |\\n", "%02x中文"] {
        let til = serde_json::to_vec(&json!({"1000":{"Type":"TRICE8_B","Strg":fmt}})).unwrap();
        let p = Dictionary::parse(String::new(), &til, b"{}").unwrap();
        for n in [0, 1, 256, 32767] {
            let mut raw = vec![232, 67];
            raw.extend((0x8000u16 | n).to_le_bytes());
            raw.extend((0..n).map(|v| v as u8));
            let mut plain = Decoder::new(Framing::None);
            let mut watched = Decoder::new(Framing::None);
            watched.watch.push(1000);
            let render = |dec: &mut Decoder| {
                let mut row = None;
                dec.feed(&raw, &p, |e, _| {
                    row = Some((e.level, e.message));
                    Ok(())
                })
                .unwrap();
                row.unwrap()
            };
            let actual = render(&mut plain);
            assert_eq!(actual.0 == "RAW", n == 32767);
            assert_eq!(actual, render(&mut watched));
        }
    }
}

#[test]
fn raw_named_fields_are_independent_of_radix() {
    for big in [false, true] {
        for signed_radix in [false, true] {
            let d = Dictionary::configured(
                String::new(),
                br#"{"1000":{"Type":"TRICE8_2","Strg":"info:{mask:%x} {ch:%c}"}}"#,
                b"{}",
                Options {
                    big,
                    signed_radix,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut dec = Decoder::new(Framing::None);
            dec.watch.push(1000);
            let packet = if big {
                [0x43, 0xe8, 2, 192, 255, 233]
            } else {
                [0xe8, 0x43, 192, 2, 255, 233]
            };
            let mut rows = 0;
            dec.feed(&packet, &d, |e, _| {
                assert_eq!(e.message, if signed_radix { "-1 �" } else { "ff �" });
                assert_eq!(json!(e.fields), json!({"mask":255,"ch":"é"}));
                assert_eq!(e.samples.unwrap()[0], 255.);
                rows += 1;
                Ok(())
            })
            .unwrap();
            assert_eq!(rows, 1);
        }
    }
}

#[test]
fn long_count_advances_without_inventing_cycle_evidence() {
    let p = dict();
    for (first, last, missing) in [(0xfeu8, 3u8, 0), (0xfe, 5, 2), (192, 192, 0)] {
        let mut data = vec![];
        for (len, c) in [
            (1, first),
            (127, if last == 192 { 192 } else { first + 1 }),
            (128, 0),
            (255, 0),
            (256, 0),
            (1, last),
        ] {
            let nc = if len > 127 {
                0x8000u16 | len
            } else {
                (len << 8) | c as u16
            };
            data.extend([232, 67]);
            data.extend(nc.to_le_bytes());
            data.extend(std::iter::repeat_n(1, len as usize));
        }
        let mut decoder = Decoder::new(Framing::None);
        let mut losses = vec![];
        let mut rows = 0;
        for part in data.chunks(7) {
            decoder
                .feed(part, &p, |event, _| {
                    assert_ne!(event.level, "RAW");
                    if event.extra.contains_key("cycle_jump") {
                        losses.push(event.extra["suspected_missing"].as_u64().unwrap());
                    }
                    rows += 1;
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(rows, 6);
        assert_eq!(losses, if missing > 0 { vec![missing] } else { vec![] });
    }
}

#[test]
fn damaged_packet_does_not_consume_following_frame() {
    let p = dict();
    for (mode, valid) in [
        (Framing::Cobs, &[6, 232, 67, 192, 1, 7, 0][..]),
        (Framing::Tcobs, &[232, 67, 192, 1, 7, 0xa5, 0][..]),
    ] {
        for mut bad in [
            valid[..valid.len() - 2].to_vec(),
            valid[..2].to_vec(),
            vec![1; 65537],
            vec![2],
            vec![0x81, 1, 2],
            vec![2, 0xff, 1],
        ] {
            bad.push(0);
            let mut dec = Decoder::new(mode);
            let mut diagnostics = 0;
            let mut good = vec![];
            for chunk in [bad.as_slice(), valid].concat().chunks(13) {
                dec.feed(chunk, &p, |e, span| {
                    if e.level == "RAW" {
                        diagnostics += 1
                    } else {
                        good.push((e.id, span))
                    }
                    Ok(())
                })
                .unwrap();
            }
            assert!(diagnostics > 0);
            assert_eq!(good, vec![(1000, bad.len()..bad.len() + valid.len())]);
        }
    }
}

#[test]
fn invalid_prefix_unknown_dictionary_and_reconnect() {
    let p = dict();
    let good = [232, 67, 192, 1, 7];
    let mut auto = Decoder::default();
    auto.feed(&[0u8; 70000], &p, |_, _| panic!("ambiguous data accepted"))
        .unwrap();
    assert!(auto.needs_choice());
    assert_eq!(auto.mode, Framing::Auto);
    assert!(trex::record(&[232, 131, 233, 131, 0, 0, 192, 0], &p, true).is_err());
    let mut dec = Decoder::new(Framing::None);
    dec.feed(&good[..3], &p, |_, _| panic!("partial header"))
        .unwrap();
    dec.restart();
    let mut ids = vec![];
    let mut bad = good;
    bad[0] ^= 1;
    dec.feed(&[bad, good].concat(), &p, |e, r| {
        if r.start == 0 {
            assert_eq!(e.level, "RAW");
        }
        ids.push(e.id);
        Ok(())
    })
    .unwrap();
    assert_eq!(ids, [1001, 1000]);
}

#[test]
fn exact_numbers_and_budget() {
    use trice_protocol::{Number, framing};
    let p = Dictionary::parse(
        String::new(),
        br#"{"1000":{"Type":"TRICE64_3","Strg":"%u %u %d"}}"#,
        b"{}",
    )
    .unwrap();
    let mut raw = vec![232, 67, 192, 24];
    for v in [u64::MAX - 1, u64::MAX, i64::MIN as u64] {
        raw.extend(v.to_le_bytes());
    }
    let mut numbers = vec![];
    framing::exact_batch(
        Framing::None,
        &raw,
        &p,
        &[1000],
        &mut numbers,
        |id, ord, _| assert_eq!((id, ord), (1000, 0)),
    )
    .unwrap();
    assert_eq!(
        numbers,
        [
            Number::Unsigned(u64::MAX - 1),
            Number::Unsigned(u64::MAX),
            Number::Signed(i64::MIN)
        ]
    );
    assert_eq!(numbers[1].relative_to(numbers[0]), Some(1.0));
    let mut e = trex::record(&raw, &p, false).unwrap();
    for text in ["", "测量\t重置\r\n", "a\nb\r\nc\t", "\n\n"] {
        e.message = text.into();
        e.file = "目录/a.c".into();
        e.fields.insert("k".into(), json!({"x":["a\tb",null,"é"]}));
        e.extra.insert("stamp".into(), json!(42));
        assert_eq!(e.summary_len(), e.summary().len());
    }
}

#[test]
fn deltas_reset_and_skip_filtered_records() {
    let mut clock = trice_protocol::StampDeltas::default();
    let mut e = trice_protocol::Event::default();
    e.extra.insert("ts16".into(), json!(65533));
    assert_eq!(clock.observe(&e), None);
    e.extra.insert("ts16".into(), json!(1));
    assert_eq!(clock.observe(&e), Some(("ts16Delta", 4)));
    clock.reset();
    assert_eq!(clock.observe(&e), None);
    clock.observe(&trice_protocol::Event::build("new"));
    assert_eq!(clock.observe(&e), None);
}

#[test]
fn deleted_inserted_or_flipped_bytes_recover_at_next_delimiter() {
    let p = dict();
    for (mode, wire) in [
        (Framing::Cobs, &[6, 232, 67, 192, 1, 7, 0][..]),
        (Framing::Tcobs, &[232, 67, 192, 1, 7, 0xa5, 0][..]),
    ] {
        for pos in 0..wire.len() - 1 {
            for damage in 0..3 {
                let mut packet = wire.to_vec();
                match damage {
                    0 => {
                        packet.remove(pos);
                    }
                    1 => packet.insert(pos, 0x91),
                    _ => packet[pos] ^= 1,
                }
                let start = packet.len();
                packet.extend_from_slice(wire);
                let mut ok = 0;
                let mut d = Decoder::new(mode);
                for part in packet.chunks(2) {
                    d.feed(part, &p, |e, span| {
                        if span.start >= start {
                            assert_eq!(span, start..packet.len());
                            assert_eq!(e.message, "07 ");
                            ok += 1;
                        }
                        Ok(())
                    })
                    .unwrap();
                }
                assert_eq!(ok, 1);
            }
        }
    }
}
