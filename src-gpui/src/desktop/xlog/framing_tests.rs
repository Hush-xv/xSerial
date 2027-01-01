use super::*;
use Framing::{Auto, Cobs, None16, Tcobs};
use framing::Decoder;
use serial_app::transport::{self, Link};
use std::time::{Duration, Instant};

#[path = "simulator_tests.rs"]
mod simulator_tests;

// Reference vectors checked with trice 2.0.0 log -p HEX -pf ... -showID %d.
const PLAIN: &[u8] = &[0xe8, 0x43, 0xc0, 4, 7, 0, 0, 0];
const COBS: &[u8] = &[6, 0xe8, 0x43, 0xc0, 4, 7, 1, 1, 1, 0];
const TCOBS: &[u8] = &[0xe8, 0x43, 0xc0, 4, 7, 0x65, 0];
const D16: &[u8] = &[0xe8, 0x83, 0xe8, 0x83, 0x34, 0x12, 0xc0, 4, 7, 0, 0, 0];
const TWO: &[u8] = &[
    0xe8, 0x43, 0xc0, 4, 7, 0x65, 0xe8, 0x43, 0xc1, 4, 9, 0x65, 0,
];
const CASES: [(Framing, &[u8]); 4] = [
    (Framing::None, PLAIN),
    (Cobs, COBS),
    (Tcobs, TCOBS),
    (None16, D16),
];

fn profile() -> Arc<Profile> {
    Arc::new(
        Profile::from_parts(
            br#"{"1000":{"Type":"trice","Strg":"info:Value %d\\n"}}"#.to_vec(),
            br#"{"1000":{"File":"app/main.c","Line":4}}"#.to_vec(),
            &dictionary::hash(b"independent example"),
        )
        .unwrap(),
    )
}
#[test]
fn switch_history_many_small_reads() {
    let mut live = Live::default();
    live.start();
    let p = profile();
    live.select(Some(p.clone())).unwrap();
    for ms in 0..50_000 {
        live.receive(90_000_000 + ms, COBS);
    }
    for mode in [Cobs, Auto, Cobs, Auto, Cobs] {
        let start = Instant::now();
        live.set_framing(mode);
        let lines = live.replay_batch().unwrap();
        let decoded = start.elapsed();
        live.test_scope_batch(lines, p.clone());
        eprintln!("SWITCH {mode:?} decode={decoded:?} total={:?}", start.elapsed());
        assert_eq!(live.lines.last().unwrap().ms, 90_049_999);
        assert_eq!(live.lines.last().unwrap().wire, 499_990..500_000);
        live.test_clear_projection();
    }
}
#[test]
fn split_reads_decode_like_the_official_tool() {
    let p = profile();
    for (mode, packet) in CASES {
        let data = packet.repeat(3);
        for cut in 0..=data.len() {
            for selection in [mode, Auto] {
                let mut decoder = Decoder::new(selection);
                let mut events = vec![];
                for bytes in [&data[..cut], &[], &data[cut..]] {
                    decoder
                        .feed(bytes, &p, |e, r| {
                            events.push((e, r));
                            Ok(())
                        })
                        .unwrap();
                }
                assert_eq!(decoder.mode, mode);
                assert_eq!(events.len(), 3, "{mode:?} {selection:?} {cut}");
                for (i, (e, r)) in events.iter().enumerate() {
                    assert_eq!((e.id, e.line, e.message.as_str()), (1000, 4, "Value 7\n"));
                    assert_eq!(r, &(i * packet.len()..(i + 1) * packet.len()));
                    if mode == None16 {
                        assert_eq!(e.extra["stamp"], 4660);
                    }
                }
            }
        }
    }
}
#[test]
fn unique_first_packet_locks_at_delimiter() {
    let p = profile();
    for (mode, wire, count) in [(Framing::None, PLAIN, 1), (Cobs, COBS, 1),
                                (None16, D16, 1), (Tcobs, TWO, 2)] {
        let mut decoder = Decoder::default();
        let mut rows = 0;
        for byte in wire {
            decoder.feed(std::slice::from_ref(byte), &p, |event, _| {
                assert_ne!(event.level, "RAW");
                rows += 1;
                Ok(())
            }).unwrap();
        }
        assert_eq!(decoder.mode, mode);
        assert_eq!(rows, count);
    }
}
#[test]
fn insufficient_and_invalid_samples_stay_raw() {
    let p = profile();
    // TCOBS is also the first seven bytes of a possible NONE record.
    for wire in [&PLAIN[..7], &COBS[..9], TCOBS, &D16[..11], &[1, 2, 0, 0], &[0; 16]] {
        let mut decoder = Decoder::default();
        decoder
            .feed(wire, &p, |_, _| panic!("false positive"))
            .unwrap();
        assert_eq!(decoder.mode, Auto);
    }
}
#[test]
fn framed_damage_is_bounded_and_next_packet_recovers() {
    for (mode, data) in [(Cobs, COBS), (Tcobs, TCOBS)] {
        let mut d = Decoder::new(mode);
        let mut rows = vec![];
        for wire in [&[0, 0, 7, 0][..], data, &[0][..], &[5; 65537], &[0], data] {
            d.feed(wire, &profile(), |e, _| {
                rows.push(e.level);
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(rows, ["RAW", "INFO", "RAW", "INFO"]);
    }
}
#[test]
fn packets_share_the_wire_range_and_keep_timestamps() {
    let packed_cobs = &[
        6, 0xe8, 0x43, 0xc0, 4, 7, 1, 1, 6, 0xe8, 0x43, 0xc1, 4, 9, 1, 1, 1, 0,
    ];
    for (mode, data) in [(Cobs, &packed_cobs[..]), (Tcobs, TWO)] {
        let c = Capture {
            framing: mode,
            profile: Some(profile()),
            blocks: vec![Block {
                ns: 12,
                data: Arc::from(data),
            }],
            ..Default::default()
        };
        let mut values = Vec::new();
        framing::numeric_packet(mode, data, &profile(), 1000, &mut Vec::new(), |i, v| {
            values.push((i, v[0]))
        })
        .unwrap();
        assert_eq!(values, [(0, 7.), (1, 9.)]);
        let t = c.trace().unwrap();
        assert_eq!(t.rows.len(), 2);
        for (r, text) in t.rows.iter().zip(["Value 7\n", "Value 9\n"]) {
            assert_eq!(r.payload, 0..data.len());
            assert_eq!(r.event.as_ref().unwrap().message, text);
        }
    }
}
#[test]
fn xlog_attachment_limits_apply_to_dictionary_bytes_excluding_mcap_headers() {
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let max = 4 * MIB;
    // til.json has 60 bytes of MCAP header and CRC in addition to the JSON.
    for size in [max - 60, max - 59, max] {
        let mut til = br#"{"1000":{"Type":"trice","Strg":"info:Value %d"}}"#.to_vec();
        let mut li = br#"{"1000":{"File":"demo.c","Line":4}}"#.to_vec();
        til.resize(size, b' ');
        li.resize(size, b' ');
        let profile = Arc::new(Profile::from_parts(til, li, &dictionary::hash(b"limit")).unwrap());
        let mut live = Live::default();
        live.start();
        live.set_framing(Cobs);
        live.select(Some(profile.clone())).unwrap();
        live.receive(1_700_000_000_000, COBS);
        for compact in [false, true] {
            let path = dir.path().join(format!("{size}-{compact}.xlog"));
            live.snapshot().save(path.clone(), compact).unwrap();
            let trace = open(&path).unwrap();
            let capture = trace.capture.as_ref().unwrap();
            assert!(capture.profile.as_ref().unwrap().files == profile.files);
            assert_eq!(&*capture.blocks[0].data, COBS);
            assert_eq!(trace.rows[0].event.as_ref().unwrap().message, "Value 7");
        }
    }

    // A valid envelope must never raise the dictionary payload limit.
    let mut writer = mcap::Writer::new(std::io::Cursor::new(Vec::new())).unwrap();
    writer.attach(&mcap::Attachment {
        log_time: 0,
        create_time: 0,
        name: "til.json".into(),
        media_type: "application/json".into(),
        data: std::borrow::Cow::Owned(vec![b' '; max + 1]),
    }).unwrap();
    writer.finish().unwrap();
    let bytes = writer.into_inner().into_inner();
    let mut reader = Reader::default();
    let content = &bytes[mcap::MAGIC.len()..bytes.len() - mcap::MAGIC.len()];
    assert!(reader.scan(content, false).unwrap_err().to_string().contains("附件过大"));
}

#[test]
fn xlog_reopens_all_framings_and_preserves_raw() {
    let tmp = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    for (mode, data) in CASES {
        for compact in [false, true] {
            let mut live = Live::default();
            live.start();
            live.receive(1, &data[..2]);
            live.select(Some(profile())).unwrap();
            live.set_framing(mode);
            live.receive(2, &data[2..]);
            let path = tmp.path().join(format!("{mode:?}-{compact}.xlog"));
            live.snapshot().save(path.clone(), compact).unwrap();
            let trace = open(&path).unwrap();
            assert_eq!(trace.capture.as_ref().unwrap().framing, mode);
            assert_eq!(trace.rows[0].event.as_ref().unwrap().message, "Value 7\n");
            let mut out = Vec::new();
            export(&trace, &mut out, 2, &[]).unwrap();
            assert_eq!(out, data);
            assert_eq!(live.unsaved(), data.len());
        }
    }
}
#[test]
fn auto_snapshot_waits_and_then_replays_without_losing_block_times() {
    let mut l = Live::default();
    l.start();
    l.select(Some(profile())).unwrap();
    l.receive(90_000_000, TCOBS);
    let mut c = l.snapshot();
    c.resolve();
    assert_eq!(c.framing, Auto);
    assert_eq!(
        c.trace().unwrap().rows[0].event.as_ref().unwrap().level,
        "RAW"
    );
    l.receive(90_000_001, TCOBS);
    l.receive(90_000_002, TCOBS);
    let mut c = l.snapshot();
    c.resolve();
    assert_eq!(c.framing, Tcobs);
    let t = c.trace().unwrap();
    assert_eq!(t.rows[0].millis, 90_000_000);
    assert_eq!(t.rows[2].millis, 90_000_002);
}
fn next(link: &Link) -> transport::Event {
    let limit = Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(e) = link.try_event() {
            return e;
        }
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn virtual_pair_matches_build_and_replays_all_modes() {
    let (mut tx, mut rx) = transport::virtual_pair().unwrap();
    assert!(matches!(next(&tx), transport::Event::Open));
    assert!(matches!(next(&rx), transport::Event::Open));
    for (mode, _) in CASES {
        let wire = demo(mode).unwrap();
        let mut live = Live::default();
        live.start();
        for part in wire.chunks(37) {
            assert!(tx.send(part.to_vec()));
            assert!(matches!(next(&tx),transport::Event::Written(_,n) if n==part.len()));
            let transport::Event::Rx(ms, data) = next(&rx) else {
                panic!("expected virtual RX")
            };
            assert_eq!(data, part);
            live.receive(
                ms.0.duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as u64,
                &data,
            );
        }
        assert!(live.select(Some(profile())).is_err());
        let mut capture = live.snapshot();
        capture.resolve();
        assert_eq!(capture.framing, mode);
        live.set_framing(mode);
        let mut capture = live.snapshot();
        capture.resolve();
        let trace = capture.trace().unwrap();
        assert_eq!(trace.rows.len(), 5);
        assert_eq!(
            trace.rows.last().unwrap().event.as_ref().unwrap().message,
            "Sample 8"
        );
        assert_eq!(live.unsaved(), wire.len());
    }
    tx.close();
    rx.close();
}

#[test]
fn official_tcobs_repeat_full_and_zero_codes() {
    let p = profile();
    for (tail, value) in [
        (&[0x84, 0][..], -1),
        (&[0x11, 0x15, 0], 286331153),
        (&[0x64, 0x20, 0], 0),
    ] {
        let wire = [&PLAIN[..4], tail].concat();
        let mut got = Vec::new();
        Decoder::new(Tcobs)
            .feed(&wire, &p, |e, _| {
                got.push(e.message);
                Ok(())
            })
            .unwrap();
        assert_eq!(got, [format!("Value {value}\n")]);
    }
}

#[test]
fn standalone_dictionary_with_optional_locations_replays_short_nonzero_none() {
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let til = dir.path().join("til.json");
    let li = dir.path().join("li.json");
    let p = profile();
    std::fs::write(&til, &p.files["til.json"]).unwrap();
    let (without_li, manual) = dictionary::load_import(&til).unwrap();
    assert!(manual && without_li.locations.is_empty());
    std::fs::write(&li, &p.files["li.json"]).unwrap();
    let (with_li, manual) = dictionary::load_import(&li).unwrap();
    assert!(manual);
    let mut live = Live::default();
    live.start();
    live.receive(1, &[0xe8, 0x43, 0xc0, 4, 1, 1, 1, 1]);
    live.select(Some(with_li)).unwrap();
    live.set_framing(Framing::None);
    let trace = live.snapshot().trace().unwrap();
    let e = trace.rows[0].event.as_ref().unwrap();
    assert_eq!((e.line, e.message.as_str()), (4, "Value 16843009\n"));
}
#[test]
fn legacy_xlog_without_framing_metadata_uses_cobs() {
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let path = dir.path().join("old.xlog");
    let mut writer = mcap::Writer::new(std::fs::File::create(&path).unwrap()).unwrap();
    let channel = writer
        .add_channel(0, RAW, "application/octet-stream", &BTreeMap::new())
        .unwrap();
    writer
        .write_to_known_channel(
            &mcap::records::MessageHeader {
                channel_id: channel,
                sequence: 0,
                log_time: 0,
                publish_time: 0,
            },
            &demo(Cobs).unwrap(),
        )
        .unwrap();
    writer.finish().unwrap();
    drop(writer);
    let trace = open(&path).unwrap();
    assert_eq!(trace.capture.as_ref().unwrap().framing, Cobs);
    assert_eq!(trace.rows.len(), 5);
}
#[test]
fn stale_or_mismatched_build_must_not_be_decoded() {
    let p = profile();
    for (mode, packet) in CASES {
        let mut d = Decoder::new(mode);
        let mut count = 0;
        let wire = [packet, trex::announce(&"0".repeat(64)).as_slice(), packet].concat();
        assert!(
            d.feed(&wire, &p, |_, _| {
                count += 1;
                Ok(())
            })
            .is_err()
        );
        assert!(d.changed);
        assert_eq!(count, 1);
    }
}

#[test]
fn official_bind_dictionary_decodes_without_build_or_manifest() {
    let til = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/trice-lab/fixtures/v2/til.json");
    let (p, manual) = dictionary::load_import(&til).unwrap();
    assert!(manual);
    for (mode, packet) in CASES {
        let mut live = Live::default();
        live.start();
        for b in packet.repeat(3) {
            live.receive(1, &[b]);
        }
        live.select(Some(p.clone())).unwrap();
        if mode == None16 {
            live.set_framing(mode);
        }
        let mut snapshot = live.snapshot();
        snapshot.resolve();
        assert_eq!(snapshot.framing, mode);
        let trace = snapshot.trace().unwrap();
        assert_eq!(trace.rows.len(), 3);
        for row in trace.rows {
            let e = row.event.unwrap();
            assert_eq!((e.id, e.line, e.message.as_str()), (1000, 5, "Sample 7"));
            assert_eq!(e.fields["seq"], 7);
        }
    }
}

#[test]
fn incomplete_tail_is_preserved_when_another_packet_follows() {
    for (mode, packet) in CASES {
        let mut live = Live::default();
        live.set_framing(mode);
        live.start();
        live.select(Some(profile())).unwrap();
        live.receive(1, packet);
        live.receive(2, &packet[..packet.len() - 1]);
        let before = live.snapshot().trace().unwrap();
        assert_eq!(before.rows[1].payload, packet.len()..2 * packet.len() - 1);
        assert_eq!(before.rows[1].event.as_ref().unwrap().level, "RAW");
        live.receive(3, &packet[packet.len() - 1..]);
        let after = live.snapshot().trace().unwrap();
        assert_eq!(after.rows.len(), 2);
        assert_eq!(after.rows[1].event.as_ref().unwrap().message, "Value 7\n");
    }
}

// trice log -p HEX -args <vector> -pf NONE|COBS|TCOBS -i til.json -hs off -showID %d
#[test]
fn official_padded_hex_vectors() {
    let p = Profile::from_parts(
        br#"{"1000":{"Type":"TRICE32_1","Strg":"msg:Value %08X\n"}}"#.to_vec(),
        b"{}".to_vec(),
        &dictionary::hash(b"independent example"),
    )
    .unwrap();
    for (mode, data) in CASES[..3].iter().copied() {
        let mut out = vec![];
        Decoder::new(mode)
            .feed(data, &p, |e, _| {
                out.push((e.id, e.message));
                Ok(())
            })
            .unwrap();
        assert_eq!(out, vec![(1000, "Value 00000007\n".into())]);
    }
}

#[test]
fn reconnect_preserves_raw_without_joining_partial_frames() {
    let tmp = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    for (mode, packet) in CASES {
        let mut live = Live::default();
        live.start();
        live.select(Some(profile())).unwrap();
        live.set_framing(mode);
        live.receive(1, &packet[..2]);
        live.disconnect();
        live.receive(2, packet);
        for compact in [true, false] {
            let path = tmp.path().join(format!("{mode:?}-{compact}.xlog"));
            live.snapshot().save(path.clone(), compact).unwrap();
            let trace = open(&path).unwrap();
            assert_eq!(trace.rows.len(), 1);
            assert_eq!(trace.rows[0].payload, 2..2 + packet.len());
            assert_eq!(trace.rows[0].event.as_ref().unwrap().message, "Value 7\n");
            let mut raw = Vec::new();
            export(&trace, &mut raw, 2, &[]).unwrap();
            assert_eq!(raw, [&packet[..2], packet].concat());
        }
    }
}

#[test]
fn cycle_fixed_wrap_restart_and_loss() {
    let mut decoder = Decoder::new(Framing::None);
    let mut jumps = vec![];
    let mut boundaries = vec![];
    for seq in [0xc0, 0xc0, 0xc0, 0xc1, 0xc4, 0xc0, 0xbe, 0xbf, 0xc0, 0xc1, 0xc0, 0xc0, 0xfe, 0xff, 0, 1] {
        let mut packet = PLAIN.to_vec();
        packet[2] = seq;
        decoder
            .feed(&packet, &profile(), |e, _| {
                if e.extra.contains_key("cycle_boundary") {
                    boundaries.push(seq);
                }
                if e.extra.contains_key("cycle_jump") {
                    jumps.push(e.extra["suspected_missing"].clone());
                }
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(boundaries, [0xc0, 0xc0]);
    assert_eq!(jumps, [serde_json::json!(2)]);
}

#[test]
fn integer_sign_width_and_dictionary_errors() {
    let make = |kind: &str, fmt: &str| {
        Profile::from_parts(
            serde_json::to_vec(&serde_json::json!({"1000":{"Type":kind,"Strg":fmt}})).unwrap(),
            b"{}".to_vec(),
            &dictionary::hash(b"independent example"),
        )
    };
    let mut data = PLAIN.to_vec();
    data[4..].fill(255);
    for (fmt, expected) in [
        ("%05d", "-0001"),
        ("%4i", "  -1"),
        ("%u", "4294967295"),
        ("%04x", "ffffffff"),
    ] {
        let p = make("TRICE32_1", fmt).unwrap();
        assert_eq!(trex::record(&data, &p, false).unwrap().message, expected);
    }
    assert!(make(" ", "%u").is_err());
    assert!(trex::record(&data, &make("trice", "%999999d").unwrap(), false).is_err());
}

#[test]
fn cycle_long_count_preserves_baseline() {
    let p = profile();
    let mut d = Decoder::new(Framing::None);
    let mut count = 0;
    for nc in [0x0401u16, 0x0402, 0x8004, 0x0410, 0x0411] {
        let mut packet = PLAIN.to_vec();
        packet[2..4].copy_from_slice(&nc.to_le_bytes());
        d.feed(&packet, &p, |e, _| {
            assert_eq!(e.id, 1000);
            if nc == 0x0410 {
                assert_eq!(e.extra["suspected_missing"], 12);
            } else {
                assert!(!e.extra.contains_key("cycle_jump"));
            }
            count += 1;
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(count, 5);
}

#[test]
fn invalid_cut_inside_block_rejected() {
    let tmp = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let path = tmp.path().join("invalid-cut.xlog");
    let c = Capture {
        framing: Framing::None,
        blocks: vec![Block {
            ns: 1,
            data: Arc::from(PLAIN),
        }],
        cuts: vec![1],
        ..Default::default()
    };
    assert!(c.save(path.clone(), true).is_err());
    assert!(!path.exists());
}

// Independent FILEBUFFER samples, expected.jsonl captured with Trice v2.0.0.
#[test]
fn official_dynamic_virtual_and_replay() {
    let p = Arc::new(
        Profile::from_parts(
            include_bytes!("../../../../tools/trice-lab/fixtures/v722/til.json").to_vec(),
            b"{}".to_vec(),
            &dictionary::hash(b"v722"),
        )
        .unwrap(),
    );
    let plain = include_bytes!("../../../../tools/trice-lab/fixtures/v722/capture.bin");
    let expected: Vec<serde_json::Value> =
        include_str!("../../../../tools/trice-lab/fixtures/v722/expected.jsonl")
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
    assert_eq!(expected.len(), 11);
    virtual_replay(p, plain, &expected);
}

#[test]
fn printf_and_float_arrays_virtual_and_replay() {
    let mut til = serde_json::Map::new();
    let mut plain = Vec::new();
    let mut expected = Vec::new();
    let mut add = |kind: &str, fmt: &str, payload: &[u8], message: &str| {
        let id = 1500u16 + til.len() as u16;
        til.insert(id.to_string(), serde_json::json!({"Type":kind,"Strg":fmt}));
        plain.extend((id | 0x4000).to_le_bytes());
        plain.extend([0xc0, payload.len() as u8]);
        plain.extend(payload);
        expected.push(serde_json::json!({"id":id,"message":message}));
    };
    let samples = [1.25f32, -2.5, 0.0, 3.125]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    add(
        "TRICE32_B",
        "data:%+.3f ",
        &samples,
        "data:+1.250 -2.500 +0.000 +3.125 ",
    );
    let samples = [0.001f64, 1000.0]
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    add(
        "TRICE64_B",
        "data:%.2e ",
        &samples,
        "data:1.00e-03 1.00e+03 ",
    );
    add(
        "TRICE32_2",
        "info:flags=%#08X ready=%t\n",
        &[65, 0, 0, 0, 1, 0, 0, 0],
        "flags=0X00000041 ready=true\n",
    );
    add(
        "TRICE32_1",
        "info:offset=%+08d\n",
        &(-42i32).to_le_bytes(),
        "offset=-0000042\n",
    );
    add(
        "TRICE64_1",
        "info:counter=%llu\n",
        &u64::MAX.to_le_bytes(),
        "counter=18446744073709551615\n",
    );
    add(
        "TRICE16_F",
        "debug:Configure",
        &[1, 2, 3, 4],
        "Configure(0201)(0403)\n",
    );
    add(
        "TRICE_S",
        "info:device=%-8s OK\n",
        "设备甲".as_bytes(),
        "device=设备甲      OK\n",
    );
    let p = Profile::from_parts(
        serde_json::to_vec(&til).unwrap(),
        b"{}".to_vec(),
        &dictionary::hash(b"v723"),
    )
    .unwrap();
    virtual_replay(Arc::new(p), &plain, &expected);
    if let Some(file) = std::env::var_os("XSERIAL_WAVE_SAMPLE") {
        let dict = Profile::from_parts(
            serde_json::to_vec(&serde_json::json!({
             "1500":{"Type":"TRICE32_1","Strg":"data:{voltage:%.3f} V\n"},
             "1501":{"Type":"TRICE32_1","Strg":"info:current = %.3f A\n"},
             "1502":{"Type":"TRICE32_B","Strg":"data:%.2f C "}
            }))
            .unwrap(),
            b"{}".to_vec(),
            &dictionary::hash(b"wave-demo"),
        )
        .unwrap();
        let mut cap = Capture {
            framing: Framing::None,
            profile: Some(Arc::new(dict)),
            ..Default::default()
        };
        for i in 0..401 {
            let t = i as f32 * 2.;
            let u = t - 334.;
            let h = if (0.0..196.0).contains(&u) { 1. } else { 0. };
            let r = if u < 0. {
                0.
            } else if u < 196. {
                -(-u / 46.).exp() * (u * 0.22).sin()
            } else {
                0.54 * (-(u - 196.) / 37.).exp() * ((u - 196.) * 0.23).sin()
            };
            let a = (t * 0.45).sin() * 0.006 + (t * 0.86).sin() * 0.004;
            let mut wire = vec![];
            for (j, value) in [
                5.03 - 0.17 * h + 0.18 * r + a,
                0.42 + 1.28 * h - 0.31 * r + 3. * a,
                32. + 0.00054 * t + 0.44 * (1. - (-u / 97.).exp()).max(0.)
                    - 0.34 * (1. - (-(u - 196.) / 160.).exp()).max(0.)
                    + 0.012 * (t * 0.09).sin(),
            ]
            .into_iter()
            .enumerate()
            {
                wire.extend([0xdc + j as u8, 0x45, 0xc0, 4]);
                wire.extend(value.to_le_bytes());
            }
            cap.blocks.push(Block {
                ns: i * 2_000_000,
                data: wire.into(),
            });
        }
        let (tx, rx) = transport::virtual_pair().unwrap();
        assert!(matches!(next(&tx), transport::Event::Open));
        assert!(matches!(next(&rx), transport::Event::Open));
        let mut live = Live::default();
        live.start();
        live.set_framing(Framing::None);
        for block in &cap.blocks {
            assert!(tx.send(block.data.to_vec()));
            assert!(matches!(next(&tx), transport::Event::Written(_, 24)));
            let transport::Event::Rx(_, bytes) = next(&rx) else {
                panic!("missing virtual wave")
            };
            assert_eq!(bytes.as_slice(), &*block.data);
            live.receive(1_700_000_000_000 + block.ns / 1_000_000, &bytes);
        }
        let profile = cap.profile.clone().unwrap();
        live.select(Some(profile.clone())).unwrap();
        let lines = live.replay_batch().unwrap();
        assert_eq!(lines.len(), 1203);
        live.test_scope_batch(lines, profile);
        let start = Instant::now();
        live.observe(1500, 0);
        let mut wave = live.scope.take().unwrap();
        for id in [1501, 1502] {
            live.observe(id, 0);
            wave.merge(live.scope.take().unwrap());
        }
        let elapsed = start.elapsed();
        eprintln!("V725 virtual 1203 records, three projections {elapsed:?}");
        assert_eq!(wave.view.channels.len(), 3);
        for track in wave.tracks() {
            assert_eq!(track.points.len(), 401);
            assert_eq!(track.points[240].row, 720 + usize::from(track.id - 1500));
        }
        assert_eq!(wave.extent(), (0., 800., false));
        assert_eq!(wave.track(1500).nearest(320., false), Some(160));
        assert_eq!(wave.track(1500).nearest(480., false), Some(240));
        let replay = live.snapshot().trace().unwrap();
        for i in 0..401 {
            for j in 0..3 {
                let pt = &wave.track(1500 + j as u16).points[i];
                assert_eq!(pt.ms, replay.rows[pt.row].millis - replay.rows[0].millis);
                let wire = replay.payload(pt.row);
                assert_eq!(
                    pt.data[0],
                    f32::from_le_bytes(wire[4..8].try_into().unwrap()) as f64
                );
            }
        }
        wave.adjust(100., 200.);
        wave.highlight(720..721);
        assert_eq!(wave.cursor, Some((720, 0)));
        cap.save(file.into(), true).unwrap();
    }
    // Standalone mixed-source wave fixture. No system ports or project dictionary.
    let dict = Profile::from_parts(
        serde_json::to_vec(&serde_json::json!({
            "1500":{"Type":"TRICE32_B","Strg":"data:%.2f "},
            "1501":{"Type":"TRICE32_2","Strg":"info:{signal:%+.2f} ref=%.2f\n"}
        }))
        .unwrap(),
        b"{}".to_vec(),
        &dictionary::hash(b"scope-demo"),
    )
    .unwrap();
    let mut cap = Capture {
        framing: Framing::None,
        profile: Some(Arc::new(dict)),
        ..Default::default()
    };
    let mut scope =
        crate::desktop::scope::Scope::new(cap.profile.as_ref().unwrap(), 1501, 0).unwrap();
    for i in 0..512 {
        let t = i as f32 * 0.042;
        let mut wire = vec![0xdc, 0x45, 0xc0, 12];
        for v in [t.sin(), t.cos(), (t * 2.).sin() * 0.5] {
            wire.extend(v.to_le_bytes());
        }
        wire.extend([0xdd, 0x45, 0xc0, 8]);
        wire.extend(t.sin().to_le_bytes());
        wire.extend(t.cos().to_le_bytes());
        scope.packet(
            cap.profile.as_ref().unwrap(),
            cap.framing,
            &wire[16..],
            2 * i + 1,
            i as i64,
            |_| true,
        );
        cap.blocks.push(Block {
            ns: i as u64 * 10_000_000,
            data: wire.into(),
        });
    }
    assert_eq!(scope.labels, ["signal", "arg2"]);
    assert_eq!(scope.points[1].data[0], 0.042f32.sin() as f64);
    assert_eq!(cap.clone().trace().unwrap().rows.len(), 1024);
    if let Some(path) = std::env::var_os("XSERIAL_SCOPE_SAMPLE") {
        cap.save(path.into(), true).unwrap();
    }
}

fn virtual_replay(p: Arc<Profile>, plain: &[u8], expected: &[serde_json::Value]) {
    let check = |trace: &Trace| {
        assert_eq!(trace.rows.len(), expected.len());
        for (row, want) in trace.rows.iter().zip(expected) {
            let event = row.event.as_ref().unwrap();
            assert_eq!(event.id, want["id"].as_u64().unwrap() as u16);
            assert_eq!(event.message, want["message"].as_str().unwrap());
            if let Some(fields) = want.get("fields") {
                assert_eq!(serde_json::json!(event.fields), *fields);
            }
        }
    };
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let (tx, rx) = transport::virtual_pair().unwrap();
    assert!(matches!(next(&tx), transport::Event::Open));
    assert!(matches!(next(&rx), transport::Event::Open));
    for mode in [Framing::None, Cobs, Tcobs] {
        let mut wire = Vec::new();
        let mut rest = plain;
        while !rest.is_empty() {
            let (packet, tail) = rest.split_at(4 + rest[3] as usize);
            rest = tail;
            if mode == Framing::None {
                wire.extend_from_slice(packet);
                continue;
            }
            for segment in packet.split(|&v| v == 0) {
                if mode == Cobs {
                    wire.push(1 + segment.len() as u8);
                }
                wire.extend_from_slice(segment);
                if mode == Tcobs {
                    wire.push(0x20 + segment.len() as u8);
                }
            }
            if mode == Tcobs {
                *wire.last_mut().unwrap() += 0x80;
            }
            wire.push(0);
        }
        let mut live = Live::default();
        live.start();
        live.set_framing(mode);
        for part in wire.chunks(7) {
            assert!(tx.send(part.to_vec()));
            assert!(matches!(next(&tx),transport::Event::Written(_,n) if n==part.len()));
            let transport::Event::Rx(_, buf) = next(&rx) else {
                panic!("missing RX")
            };
            assert_eq!(buf, part);
            live.receive(1, &buf);
        }
        live.select(Some(p.clone())).unwrap();
        let lines = live.replay_batch().unwrap();
        assert_eq!(lines.len(), expected.len());
        for (line, want) in lines.iter().zip(expected) {
            assert_eq!(line.event.message, want["message"].as_str().unwrap());
        }
        if expected[0]["id"] == 1500 {
            live.test_scope_batch(lines, p.clone());
            live.observe(1500, 0);
            let mut multi = live.scope.take().unwrap();
            live.observe(1502, 0);
            multi.merge(live.scope.take().unwrap());
            assert_eq!(multi.view.channels.len(), 6);
            assert_eq!(multi.track(1502).points[0].data[0], 65.);
            multi.remove(1500);
            assert_eq!(multi.id, 1502);
            assert_eq!(multi.view.channels.len(), 2);
            for (id, stride, values) in [
                (1500, 0, &[1.25, -2.5, 0., 3.125][..]),
                (1501, 0, &[0.001, 1000.][..]),
                (1502, 0, &[65., 1.][..]),
                (1503, 0, &[-42.][..]),
                (1500, 2, &[1.25, -2.5][..]),
            ] {
                live.observe(id, stride);
                let scope = live.scope.as_ref().unwrap();
                assert_eq!(scope.errors, 0);
                assert_eq!(&scope.points[0].data[..values.len()], values);
                assert_eq!(scope.points[0].row, usize::from(id - 1500));
                if stride == 2 {
                    assert_eq!(scope.points[1].element, 2);
                    assert_eq!(scope.points[1].data[1], 3.125);
                }
            }
        }
        check(&live.snapshot().trace().unwrap());
        for compact in [true, false] {
            let path = dir.path().join(format!("{mode:?}-{compact}.xlog"));
            live.snapshot().save(path.clone(), compact).unwrap();
            let trace = open(&path).unwrap();
            check(&trace);
            let mut raw = vec![];
            export(&trace, &mut raw, 2, &[]).unwrap();
            assert_eq!(raw, wire);
        }
    }
}

#[test]
fn dynamic_limits_and_special_values() {
    let decode = |kind: &str, fmt: &str, data: &[u8]| {
        let p = Profile::from_parts(
            serde_json::to_vec(&serde_json::json!({"1000":{"Type":kind,"Strg":fmt}})).unwrap(),
            b"{}".to_vec(),
            &dictionary::hash(b"dynamic"),
        )
        .unwrap();
        let mut frame = vec![0xe8, 0x43];
        frame.extend((0x8000 | data.len() as u16).to_le_bytes());
        frame.extend(data);
        trex::record(&frame, &p, false).map(|e| e.message)
    };
    assert_eq!(
        decode("TRICE_N", "%s", &[65, 0, 255]).unwrap(),
        "A\0\u{fffd}"
    );
    assert_eq!(
        decode("triceS", "%.2s", "甲乙丙".as_bytes()).unwrap(),
        "甲乙"
    );
    assert_eq!(decode("triceS", "%s", &[65; 256]).unwrap(), "A".repeat(256));
    assert_eq!(
        decode("trice32", "%g", &1.2f32.to_le_bytes()).unwrap(),
        "1.2"
    );
    assert_eq!(
        decode("trice32", "%g", &1e6f32.to_le_bytes()).unwrap(),
        "1e+06"
    );
    assert_eq!(decode("trice8B", "%d ", &[255, 128]).unwrap(), "-1 -128 ");
    assert!(decode("trice16B", "%x", &[1]).is_err());
    assert!(decode("trice8B", "%128d", &[1; 512]).is_err());
    assert!(decode("triceS", "%s%s", b"A").is_err());
    assert!(decode("trice32", "%.999f", &[0; 4]).is_err());
    assert!(decode("trice16", "%f", &[0; 2]).is_err());
}

#[test]
fn independent_virtual_float_streams_share_dictionary() {
    let p = Arc::new(
        Profile::from_parts(
            br#"{"1000":{"Type":"TRICE32_B","Strg":"%.2f "}}"#.to_vec(),
            b"{}".to_vec(),
            &dictionary::hash(b"four streams"),
        )
        .unwrap(),
    );
    std::thread::scope(|scope| {
        for lane in 0..4 {
            let profile = p.clone();
            scope.spawn(move || {
                let (tx, rx) = transport::virtual_pair().unwrap();
                assert!(matches!(next(&tx), transport::Event::Open));
                assert!(matches!(next(&rx), transport::Event::Open));
                let mut decoder = Decoder::new(Framing::None);
                let mut received = 0;
                let mut wire = Vec::new();
                for seq in 0..512 {
                    wire.extend([0xe8, 0x43, 0xc0, 8]);
                    wire.extend((lane as f32 + 0.25).to_le_bytes());
                    wire.extend((seq as f32).to_le_bytes());
                }
                for part in wire.chunks(511) {
                    assert!(tx.send(part.to_vec()));
                    assert!(
                        matches!(next(&tx), transport::Event::Written(_, n) if n == part.len())
                    );
                    let transport::Event::Rx(_, bytes) = next(&rx) else {
                        panic!("expected RX")
                    };
                    assert_eq!(bytes, part);
                    decoder
                        .feed(&bytes, &profile, |event, span| {
                            assert_eq!(span, received * 12..received * 12 + 12);
                            assert_eq!(event.message, format!("{lane}.25 {received}.00 "));
                            assert!(!event.extra.contains_key("cycle_jump"));
                            received += 1;
                            Ok(())
                        })
                        .unwrap();
                }
                assert_eq!(received, 512);
            });
        }
    });
}

#[test]
fn stale_cache_and_truncated_share_keep_wire_links() {
    let mut bytes = PLAIN.to_vec();
    bytes.extend_from_slice(&PLAIN[..3]);
    let mut cap = Capture {
        profile: Some(profile()),
        framing: Framing::None,
        blocks: vec![Block {
            ns: 1,
            data: bytes.into(),
        }],
        ..Default::default()
    };
    let mut stale = trex::record(PLAIN, &profile(), false).unwrap();
    stale.level = "ERROR".into();
    stale.line = 999;
    stale.fields.insert("wrong".into(), 42.into());
    cap.events.push((1, Arc::new(stale)));
    let trace = cap.clone().trace().unwrap();
    let e = trace.rows[0].event.as_ref().unwrap();
    assert_eq!(e.level, "INFO");
    assert_eq!(e.line, 4);
    assert!(e.fields.is_empty());
    cap.events.clear();
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    for compact in [true, false] {
        let file = dir.path().join(format!("tail-{compact}.xlog"));
        cap.clone().save(file.clone(), compact).unwrap();
        let t = open(&file).unwrap();
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.payload(0).as_ref(), PLAIN);
        assert_eq!(t.payload(1).as_ref(), &PLAIN[..3]);
        assert_eq!(t.rows[1].event.as_ref().unwrap().level, "RAW");
    }
}

#[test]
fn configured_virtual_and_replay() {
    use trice_protocol::{Extension, Options, Width};
    let options = Options {
        big: true,
        width: Width::Bits16,
        extension: Extension::Text,
        single: false,
        ..Options::default()
    };
    let (tx, rx) = transport::virtual_pair().unwrap();
    assert!(matches!(next(&tx), transport::Event::Open));
    assert!(matches!(next(&rx), transport::Event::Open));
    let wire = vec![0, 2, 65, 66, 0x43, 0xe8, 2, 192, 1, 2];
    let mut live = Live::default();
    live.start();
    live.configure(options);
    live.set_framing(Framing::None);
    live.select(Some(profile())).unwrap();
    assert!(tx.send(wire.clone()));
    assert!(matches!(next(&tx), transport::Event::Written(_, 10)));
    let transport::Event::Rx(_, bytes) = next(&rx) else {
        panic!("missing RX")
    };
    assert_eq!(bytes.as_slice(), wire);
    live.receive(123, &bytes);
    let events = live.replay_batch().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].event.message, "Value 258\n");
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    for compact in [true, false] {
        let path = dir.path().join(format!("options-{compact}.xlog"));
        live.snapshot().save(path.clone(), compact).unwrap();
        let trace = open(&path).unwrap();
        assert_eq!(trace.capture.as_ref().unwrap().options, options);
        assert_eq!(trace.rows.len(), 2);
        for (r, e) in trace.rows.iter().zip(&events) {
            assert_eq!(r.event.as_ref().unwrap().message, e.event.message);
            assert_eq!(r.payload, e.wire);
        }
    }
}

#[test]
fn subscribed_virtual_packets_6mbps() {
    let p = Arc::new(
        Profile::from_parts(
            br#"{"1":{"Type":"TRICE8_1","Strg":"%d"},"2":{"Type":"TRICE8_1","Strg":"%u"}}"#
                .to_vec(),
            b"{}".to_vec(),
            &dictionary::hash(b"V727"),
        )
        .unwrap(),
    );
    let (tx, rx) = transport::virtual_pair().unwrap();
    assert!(matches!(next(&tx), transport::Event::Open));
    assert!(matches!(next(&rx), transport::Event::Open));
    let mut live = Live::default();
    live.start();
    live.set_framing(Cobs);
    live.select(Some(p.clone())).unwrap();
    let mut dec = Decoder::new(Cobs);
    dec.watch = vec![1, 2];
    let start = Instant::now();
    let mut records = 0;
    for seq in 1..=20u8 {
        let payload = [11, 1, 64, 192, 1, 255, 2, 64, 192, 1, seq, 0].repeat(500);
        assert!(tx.send(payload.clone()));
        assert!(matches!(next(&tx), transport::Event::Written(_, 6000)));
        let transport::Event::Rx(_, bytes) = next(&rx) else {
            panic!("missing COBS batch")
        };
        assert_eq!(bytes, payload);
        live.receive(1_700_000_000_000 + u64::from(seq) * 10, &bytes);
        dec.feed(&bytes, &p, |e, r| {
            assert_eq!(r, records / 2 * 12..records / 2 * 12 + 12);
            assert_eq!(
                e.samples.unwrap()[0],
                if records % 2 == 0 {
                    -1.
                } else {
                    f64::from(seq)
                }
            );
            records += 1;
            Ok(())
        })
        .unwrap();
        std::thread::sleep(
            (start + Duration::from_millis(u64::from(seq) * 10))
                .saturating_duration_since(Instant::now()),
        );
    }
    eprintln!(
        "V727: 120000 bytes / {records} records in {:?}, peak {} B",
        start.elapsed(),
        rx.water().peak_bytes
    );
    assert_eq!(records, 20000);
    let replay = live.snapshot().trace().unwrap();
    assert_eq!(replay.rows.len(), records);
    assert_eq!(replay.rows.last().unwrap().message, "20");
}

fn write_raw_cached_xlog(path: &std::path::Path, events: &[Event]) {
    let file = std::fs::File::create(path).unwrap();
    let mut writer = mcap::Writer::new(std::io::BufWriter::new(file)).unwrap();
    let meta = BTreeMap::from([("xserial.framing".to_owned(), "AUTO".to_owned())]);
    let raw = writer
        .add_channel(0, RAW, "application/octet-stream", &meta)
        .unwrap();
    let ev = writer
        .add_channel(0, EVENTS, "json", &BTreeMap::new())
        .unwrap();
    let ns = 1_700_000_000_000_000_000u64;
    writer
        .write_to_known_channel(
            &mcap::records::MessageHeader {
                channel_id: raw,
                sequence: 0,
                log_time: ns,
                publish_time: ns,
            },
            &[0x00, 0x01],
        )
        .unwrap();
    for (seq, e) in events.iter().enumerate() {
        let encoded = serde_json::to_vec(e).unwrap();
        writer
            .write_to_known_channel(
                &mcap::records::MessageHeader {
                    channel_id: ev,
                    sequence: seq as u32,
                    log_time: ns + seq as u64,
                    publish_time: ns + seq as u64,
                },
                &encoded,
            )
            .unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn a02_id_boundaries_and_x0_export_roundtrip() {
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();

    // 1. Valid normal IDs (0 and max 14-bit 16383) + real TypeX0 extension event.
    let normal_zero = Event {
        id: 0,
        level: "INFO".into(),
        message: "zero-id".into(),
        ..Default::default()
    };
    let max_valid = Event {
        id: trice_protocol::MAX_ID, // 16383
        level: "INFO".into(),
        message: "max-14bit".into(),
        ..Default::default()
    };
    let mut real_x0 = Event {
        id: 0,
        level: "LOG".into(),
        message: "ext-body".into(),
        ..Default::default()
    };
    real_x0
        .extra
        .insert("typeX0".into(), serde_json::Value::String("4142".into()));

    assert!(normal_zero.has_valid_id() && !normal_zero.is_extension());
    assert!(max_valid.has_valid_id() && !max_valid.is_extension());
    assert!(real_x0.has_valid_id() && real_x0.is_extension());

    let valid_path = dir.path().join("a02-valid.xlog");
    write_raw_cached_xlog(&valid_path, &[normal_zero, max_valid, real_x0]);
    let trace = open(&valid_path).unwrap();
    assert_eq!(trace.rows.len(), 3);
    assert!(!trace.rows[0].is_extension() && trace.rows[0].id == 0);
    assert!(!trace.rows[1].is_extension() && trace.rows[1].id == 16383);
    assert!(trace.rows[2].is_extension() && trace.rows[2].id == EXTENSION_FILTER_ID);
    // Filter IDs keep normal 0, 16383, and TypeX0 strictly distinct.
    assert_eq!(trace.ids, vec![0, 16383, EXTENSION_FILTER_ID]);

    let mut txt = Vec::new();
    export(&trace, &mut txt, 0, &[0, 1, 2]).unwrap();
    let txt = String::from_utf8(txt).unwrap();
    let lines: Vec<_> = txt.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("\tINFO\t0\tzero-id"));
    assert!(lines[1].contains("\tINFO\t16383\tmax-14bit"));
    assert!(lines[2].contains("\tLOG\tX0\text-body"));

    let mut csv = Vec::new();
    export(&trace, &mut csv, 1, &[0, 1, 2]).unwrap();
    let csv = String::from_utf8(csv).unwrap();
    assert!(csv.contains(",INFO,16383,\"max-14bit\""));
    assert!(csv.contains(",LOG,X0,\"ext-body"));

    // 2. Invalid IDs: 16384 (first out-of-range), 65535 (former X0 sentinel), and X0 with non-zero ID.
    let over_14bit = Event {
        id: 16384,
        level: "INFO".into(),
        message: "over-14bit".into(),
        ..Default::default()
    };
    let u16_max_normal = Event {
        id: u16::MAX,
        level: "INFO".into(),
        message: "not-x0".into(),
        ..Default::default()
    };
    let mut bad_x0 = Event {
        id: 7,
        level: "LOG".into(),
        message: "bad-x0".into(),
        ..Default::default()
    };
    bad_x0
        .extra
        .insert("typeX0".into(), serde_json::Value::String("41".into()));

    for (tag, bad) in [
        ("16384", over_14bit),
        ("65535", u16_max_normal.clone()),
        ("bad-x0", bad_x0),
    ] {
        assert!(!bad.has_valid_id(), "{tag} must fail has_valid_id");
        let p = dir.path().join(format!("a02-reject-{tag}.xlog"));
        write_raw_cached_xlog(&p, std::slice::from_ref(&bad));
        assert!(open(&p).is_err(), "{tag} must be rejected when opening XLOG");

        let cap = Capture {
            blocks: vec![Block {
                ns: 1_700_000_000_000_000_000,
                data: Arc::from(&[0u8][..]),
            }],
            events: vec![(1_700_000_000_000_000_000, Arc::new(bad))],
            ..Default::default()
        };
        assert!(cap.trace().is_err(), "{tag} must be rejected by Capture::trace");
    }

    // 3. Even if a synthetic Record carries id = 65535 with a non-extension Event, export must NEVER label it X0.
    let synthetic = Trace {
        text_encoding: None,
        serial_csv: false,
        csv_crc: 0,
        csv_cuts: Vec::new(),
        csv_warning: String::new(),
        colors: Default::default(),
        source_rows: Vec::new(),
        raw: Document::default(),
        rows: vec![Record {
            wave: None,
            time: "2026-01-01 00:00:00.000".into(),
            millis: 0,
            ticks: 0,
            id: u16::MAX,
            event: Some(Box::new(u16_max_normal)),
            message: "not-x0".into(),
            payload: 0..0,
        }],
        ids: vec![u16::MAX],
        capture: Some(Capture::default()),
    };
    let mut out = Vec::new();
    export(&synthetic, &mut out, 0, &[0]).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("\t65535\tnot-x0"), "got: {out}");
    assert!(!out.contains("\tX0\t"), "must not mislabel 65535 as X0: {out}");
}

#[test]
fn filtered_export_preserves_joined_rows_after_display_eviction() {
    let til = serde_json::to_vec(&serde_json::json!({
        "1": {"Type":"TRICE0", "Strg":"info:alpha"},
        "2": {"Type":"TRICE0", "Strg":"error:beta\n"},
        "3": {"Type":"TRICE0", "Strg":"x\n".repeat(50)}
    })).unwrap();
    let li = br#"{"1":{"File":"a.c","Line":1},"2":{"File":"b.c","Line":2}}"#.to_vec();
    let p = Arc::new(Profile::from_parts(til, li, &dictionary::hash(b"join")).unwrap());
    let mut live = Live::default();
    live.start();
    live.select(Some(p.clone())).unwrap();
    live.set_framing(Framing::None);
    live.set_join_lines(true);
    live.receive(1_700_000_000_000, &[1, 0x40, 0xc0, 0, 2, 0x40, 0xc0, 0]);
    let lines = live.replay_batch().unwrap();
    live.test_scope_batch(lines, p.clone());
    live.filter(0, Some("ALPHAbeta".into()));
    assert_eq!(live.export_indices(), [0, 1]);

    // Replay the expanded stream so wire offsets and filtering exercise the real decoder.
    live.receive(1_700_000_000_001, &[3, 0x40, 0xc0, 0].repeat(2001));
    live.select(Some(p.clone())).unwrap();
    live.test_clear_projection();
    let lines = live.replay_batch().unwrap();
    live.test_scope_batch(lines, p);
    assert!(live.dropped_rows > 0 && live.visible.is_empty());
    assert_eq!(live.export_indices(), [0, 1]);
    let error = LEVELS.iter().position(|&l| l == "ERROR").unwrap();
    live.filter(error, Some("beta".into()));
    live.set_file_filter("a.c".into());
    assert_eq!(live.export_indices(), [0, 1]);
    live.set_join_lines(false);
    assert!(live.export_indices().is_empty());
}

#[test]
fn a01_display_row_budget_preserves_raw_and_export() {
    let p = Arc::new(
        Profile::from_parts(
            br#"{"10":{"Type":"trice","Strg":"info:line\\n"}}"#.to_vec(),
            b"{}".to_vec(),
            &dictionary::hash(b"A01"),
        )
        .unwrap(),
    );
    let mut live = Live::default();
    live.set_join_lines(true);
    live.start();
    live.set_framing(Framing::None);
    live.select(Some(p.clone())).unwrap();

    // 2,600 records * 50 newlines each = 130,000 display rows (> MAX_DISPLAY_ROWS = 100,000).
    let record_count = 2_600usize;
    let lines_per_record = 50usize;
    let raw_wire = vec![0xAAu8; record_count * 4];
    live.receive(1_700_000_000_000, &raw_wire);

    let batch: Vec<live::Line> = (0..record_count)
        .map(|i| {
            let mut msg = String::with_capacity(lines_per_record * 8);
            for k in 0..lines_per_record {
                msg.push_str(&format!("r{i}-l{k}\n"));
            }
            live::Line {
                event: Arc::new(Event {
                    id: 10,
                    level: if i % 200 == 0 { "ERROR" } else { "INFO" }.into(),
                    message: msg,
                    ..Default::default()
                }),
                wire: (i * 4)..((i + 1) * 4),
                ms: 0,
            }
        })
        .collect();

    live.test_scope_batch(batch, p);

    // 1. Display rows stay strictly within MAX_DISPLAY_ROWS and track evicted count.
    assert!(
        live.rows.len() <= live::MAX_DISPLAY_ROWS,
        "rows {} exceeded cap {}",
        live.rows.len(),
        live::MAX_DISPLAY_ROWS
    );
    assert!(live.dropped_rows > 0, "expected display eviction to trigger");
    assert_eq!(
        live.rows.len() + live.dropped_rows,
        record_count * lines_per_record
    );
    assert_eq!(live.visible.len(), live.rows.len());

    // 2. Raw RX blocks and raw decoded Trice records remain 100% intact.
    assert_eq!(live.lines.len(), record_count);
    assert_eq!(live.bytes, raw_wire.len());
    let snap_bytes: usize = live.snapshot().blocks.iter().map(|b| b.data.len()).sum();
    assert_eq!(snap_bytes, raw_wire.len());

    // 3. Unfiltered export indices & displayed_capture preserve ALL 2,600 original records.
    let unfiltered = live.export_indices();
    assert_eq!(unfiltered.len(), record_count);
    assert_eq!(unfiltered.first(), Some(&0));
    assert_eq!(unfiltered.last(), Some(&(record_count - 1)));

    let mut cap = live.displayed_capture();
    cap.blocks.push(Block {
        ns: 1_700_000_000_000_000_000,
        data: Arc::from(&raw_wire[..16]),
    });
    let trace = cap.trace().unwrap();
    assert_eq!(trace.rows.len(), record_count);
    let mut exported = Vec::new();
    export(&trace, &mut exported, 0, &unfiltered).unwrap();
    let exported = String::from_utf8(exported).unwrap();
    assert_eq!(exported.lines().count(), record_count);
    assert!(exported.lines().next().unwrap().contains("r0-l0"));
    assert!(exported.lines().last().unwrap().contains("r2599-l49"));

    // 4. Filtered export ALSO includes matching records from evicted display prefix (record 0 is ERROR).
    let error_level = LEVELS.iter().position(|&l| l == "ERROR").unwrap();
    live.filter(error_level, None);
    let filtered = live.export_indices();
    assert!(
        filtered.contains(&0),
        "evicted ERROR record 0 must still be exported"
    );
    assert_eq!(filtered.len(), record_count.div_ceil(200));
}

#[test]
fn a03_continuing_line_linear_scaling_and_incremental_filter() {
    // Explicit newline mode joins fragments across receive batches.
    let p = Arc::new(
        Profile::from_parts(
            br#"{"1":{"Type":"trice","Strg":"info:hdr\\n"},"2":{"Type":"trice","Strg":"info:%s"}}"#
                .to_vec(),
            b"{}".to_vec(),
            &dictionary::hash(b"A03"),
        )
        .unwrap(),
    );
    let mut live = Live::default();
    live.set_join_lines(true);
    live.start();
    live.set_framing(Framing::None);
    live.select(Some(p.clone())).unwrap();

    // Activate a query before streaming to exercise incremental filter on every batch.
    live.filter(0, Some("hello_cross".into()));

    let total = 10_000usize;
    let chunk = 10usize;
    let raw_wire = vec![0x55u8; total * 2];
    live.receive(1_700_000_000_000, &raw_wire);

    let start = Instant::now();
    let mut first_2k_time = Duration::ZERO;
    for batch_start in (0..total).step_by(chunk) {
        let mut batch = Vec::with_capacity(chunk);
        for i in batch_start..(batch_start + chunk) {
            let msg = match i {
                // Span the search needle across two adjacent continuing records inside one row.
                500 => "xx_hel".to_owned(),
                501 => "lo_cross_yy".to_owned(),
                9990 => "tail_HELLO_CROSS".to_owned(),
                _ => format!("seg{i};"),
            };
            batch.push(live::Line {
                event: Arc::new(Event {
                    id: 2,
                    level: "INFO".into(),
                    message: msg,
                    ..Default::default()
                }),
                wire: (i * 2)..((i + 1) * 2),
                ms: 0,
            });
        }
        live.test_scope_batch(batch, p.clone());
        if batch_start + chunk == 2_000 {
            first_2k_time = start.elapsed();
        }
    }
    let total_time = start.elapsed();
    eprintln!(
        "A03: {total} continuing records (1000 incremental batches) in {:?} (first 2k: {:?}), display rows: {}",
        total_time,
        first_2k_time,
        live.rows.len()
    );

    // 1. All 10,000 raw records retain exact boundaries, order, and IDs.
    assert_eq!(live.lines.len(), total);
    assert_eq!(live.lines[500].event.message, "xx_hel");
    assert_eq!(live.lines[501].event.message, "lo_cross_yy");
    assert!(live.lines.iter().all(|l| l.event.id == 2));

    // 2. Display rows respect soft wrap limits and ids() collapses >8 records while ids_full() keeps all.
    assert!(live.rows.len() > 1);
    assert!(
        live.rows
            .iter()
            .all(|r| r.records.len() <= live::MAX_CONT_ROW_RECORDS)
    );
    let multi = live.rows.iter().find(|r| r.records.len() > 8).unwrap();
    assert!(multi.ids(&live.lines).contains("… (+"));
    assert_eq!(
        multi.ids_full(&live.lines).split_whitespace().count(),
        multi.records.len()
    );

    // 3. Incremental visibility matches full re-filter 100% identically, including cross-record match.
    let incremental_visible = live.visible.clone();
    assert_eq!(incremental_visible.len(), 2);
    live.filter(0, Some("hello_cross".into()));
    assert_eq!(incremental_visible, live.visible);

    // 4. Processing time stays well within linear expectations (under 2s even on busy CI).
    assert!(
        total_time < Duration::from_secs(2),
        "A03 continuing-line processing too slow: {total_time:?}"
    );
}

#[test]
fn trice_dual_copy_text_only_and_full_metadata() {
    let p = profile();
    let mut live = Live::default();
    live.start();
    live.set_framing(Framing::None);
    live.select(Some(p.clone())).unwrap();
    live.receive(12 * 3_600_000 + 5 * 60_000 + 48_397, &[0u8; 8]);
    let batch = vec![
        live::Line {
            event: Arc::new(Event {
                id: 1000,
                level: "INFO".into(),
                message: "Value 7\n".into(),
                ..Default::default()
            }),
            wire: 0..4,
            ms: 0,
        },
        live::Line {
            event: Arc::new(Event {
                id: 1000,
                level: "INFO".into(),
                message: "Value 9\n".into(),
                ..Default::default()
            }),
            wire: 4..8,
            ms: 0,
        },
    ];
    live.test_scope_batch(batch, p);
    live.select_row(0, false);
    live.select_row(1, true);

    let (plain, n1) = live.format_copy(false).unwrap();
    assert_eq!(n1, 2);
    assert_eq!(plain, "Value 7\r\nValue 9");

    let (full, n2) = live.format_copy(true).unwrap();
    assert_eq!(n2, 2);
    let rows: Vec<_> = full.split("\r\n").collect();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].starts_with("1\t") && rows[0].contains("\t↓ RX\tINFO\t#1000\tValue 7"));
    assert!(rows[1].starts_with("2\t") && rows[1].contains("\t↓ RX\tINFO\t#1000\tValue 9"));
}

#[test]
fn standard_stamp_matching_header_does_not_force_d16() {
    let p = profile();
    let collision = [0xe8, 0x83, 0xe8, 0x83, 0xc0, 4, 7, 0, 0, 0];
    for cut in 0..=collision.len() {
        let mut decoder = Decoder::default();
        decoder.feed(&PLAIN.repeat(3), &p, |_, _| Ok(())).unwrap();
        assert_eq!(decoder.mode, Framing::None);
        let mut events = vec![];
        for b in [&collision[..cut], &collision[cut..]] {
            decoder
                .feed(b, &p, |e, _| {
                    events.push(e);
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(decoder.mode, Framing::None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].extra["ts16"], 0x83e8);
        assert_eq!(events[0].message, "Value 7\n");
    }
}

#[test]
fn late_d16_after_restart_in_second_record_of_packet() {
    let p = profile();
    let mut decoder = Decoder::default();
    decoder.feed(&COBS.repeat(3), &p, |_, _| Ok(())).unwrap();
    assert_eq!(decoder.mode, Cobs);
    decoder.restart();
    let packet = [
        6, 0xe8, 0x43, 0xc0, 4, 7, 1, 1, 10, 0xe8, 0x83, 0xe8, 0x83, 0x34, 0x12, 0xc0, 4, 7, 1, 1,
        1, 0,
    ];
    let mut events = vec![];
    decoder
        .feed(&packet, &p, |e, _| {
            events.push(e);
            Ok(())
        })
        .unwrap();
    assert_eq!(decoder.mode, Framing::Cobs16);
    assert_eq!(events.len(), 2);
    assert!(events[0].target_stamp().is_none());
    assert_eq!(events[1].extra["ts16"], 0x1234);
    assert_eq!(events[1].detail().matches("stamp=").count(), 0);
}

#[test]
fn demo_auto_virtual_capture() {
    let tmp = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    let p = demo_profile().unwrap();
    let (tx, rx) = transport::virtual_pair().unwrap();
    assert!(matches!(next(&tx), transport::Event::Open));
    assert!(matches!(next(&rx), transport::Event::Open));
    for (expected, data) in [
        (Framing::Tcobs16, &include_bytes!("demo-data/STATIC-TCOBS.bin")[..]),
        (Framing::Cobs16, include_bytes!("demo-data/STATIC-COBS.bin")),
        (None16, include_bytes!("demo-data/STATIC-NONE.bin")),
        (Tcobs, include_bytes!("demo-data/DOUBLE-TCOBS.bin")),
    ] {
        let mut live = Live::default();
        live.start();
        live.start_recording();
        for (i, part) in data.chunks(17).enumerate() {
            assert!(tx.send(part.to_vec()));
            assert!(matches!(next(&tx),transport::Event::Written(_,n) if n==part.len()));
            let transport::Event::Rx(_, buf) = next(&rx) else {
                panic!("missing RX")
            };
            assert_eq!(buf, part);
            live.receive(1_700_000_000_000 + i as u64, &buf);
        }
        live.select(Some(p.clone())).unwrap();
        let lines = live.replay_batch().unwrap();
        live.test_scope_batch(lines, p.clone());
        assert_eq!(live.lines.len(), 252, "{expected:?}");
        assert_eq!(live.rows.len(), 252);
        assert_eq!(live.lines[20].event.id, 1021);
        assert!(live.lines[20].event.extra.contains_key("ts16"));
        assert_eq!(live.lines[2].event.level, "WARNING");
        assert_eq!(live.lines[3].event.level, "ERROR");
        assert_eq!(live.rows[4].text, r#"escapes: "quote" \ tab\tend"#);
        assert!(live.rows.iter().any(|row| row.text == r"line1\nline2"));
        live.select_row(0, false);
        live.select_row(4, true);
        assert_eq!(live.format_copy(false).unwrap().1, 5);
        assert!(
            live.format_copy(true)
                .unwrap()
                .0
                .contains("WARNING\t#1003\tsample warning")
        );
        live.set_join_lines(true);
        assert!(
            live.rows
                .iter()
                .any(|row| row.text.ends_with("fragment A fragment B"))
        );
        live.set_join_lines(false);
        assert_eq!(live.rows.len(), 252);
        assert_eq!(live.protected_bytes(), data.len());
        for compact in [true, false] {
            let path = tmp.path().join(format!("{expected:?}-{compact}.xlog"));
            live.snapshot().save(path.clone(), compact).unwrap();
            let trace = open(&path).unwrap();
            assert_eq!(trace.capture.as_ref().unwrap().framing, expected);
            assert_eq!(trace.rows.len(), live.rows.len());
            for (i, r) in trace.rows.iter().enumerate() {
                assert_eq!(r.message, live.rows[i].text);
                assert_eq!(r.millis, live.lines[i].ms as i64);
                assert_eq!(r.payload, live.lines[i].wire);
                assert_eq!(r.event.as_ref().unwrap().level, live.lines[i].event.level);
            }
            let mut raw = Vec::new();
            export(&trace, &mut raw, 2, &[]).unwrap();
            assert_eq!(raw, data);
            for format in [0, 1] {
                let mut text = Vec::new();
                export(&trace, &mut text, format, &live.export_indices()).unwrap();
                let text = String::from_utf8(text).unwrap();
                assert_eq!(text.lines().count(), 252 + format);
                assert!(text.contains("stamp16") && text.contains("ts16="));
                assert!(!text.contains("负载截断"));
            }
        }
    }
}

#[test]
fn clearing_preview_preserves_recording_and_tracks_new_decode_settings() {
    let mut live = Live::default();
    live.start();
    live.receive(90_000_000, PLAIN);
    live.start_recording();
    live.receive(90_000_001, COBS);
    live.clear_preview();
    live.set_framing(Cobs);
    let p = profile();
    live.select(Some(p.clone())).unwrap();
    let mut options = live.options;
    options.signed_radix = true;
    live.configure(options);
    live.receive(90_000_002, COBS);
    live.stop_recording();
    live.clear_preview();
    live.set_framing(Tcobs);
    live.receive(90_000_003, TCOBS);
    let capture = live.recording_snapshot();
    assert_eq!(capture.framing, Cobs);
    assert!(capture.options.signed_radix);
    assert_eq!(capture.profile.as_ref().unwrap().build, p.build);
    assert_eq!(capture.blocks.len(), 2);
    assert_eq!(capture.blocks[0].ns, 90_000_001_000_000);
    assert_eq!(capture.blocks[1].ns, 90_000_002_000_000);
    let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap();
    for compact in [true, false] {
        let path = dir.path().join(format!("preview-{compact}.xlog"));
        capture.clone().save(path.clone(), compact).unwrap();
        let trace = open(&path).unwrap();
        let saved = trace.capture.as_ref().unwrap();
        assert_eq!(saved.options, capture.options);
        assert_eq!(saved.framing, Cobs);
        assert_eq!(trace.rows.len(), 2);
        assert!(trace.rows.iter().all(|r| r.event.as_ref().unwrap().message == "Value 7\n"));
    }
}
