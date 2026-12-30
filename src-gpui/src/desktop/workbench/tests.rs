use super::{
    Chart, Condition, Document, Duration, FileData, Instant, PortConfig, Protocol, Replay, Trigger,
    Workspace, archive, automation, checksum, modbus, partner, watch, workspace_path,
};
use tempfile::tempdir_in;
fn crc(bytes: &[u8]) -> Vec<u8> {
    let mut v = bytes.to_vec();
    v.extend(checksum::checksum(bytes, 1, false));
    v
}
fn frame() -> Vec<u8> {
    crc(&[170, 85, 6, 74, 21, 38, 2, 3, 1])
}
fn workspace() -> FileData {
    FileData {
        version: 1,
        protocol: Protocol::example(0),
        workspace: Some(Workspace {
            port: PortConfig::default(),
            reply: true,
            scripts: [r"PING\r\n => PONG".into(), r"PING => PONG\r\n".into()],
            vars: "".into(),
            params: ["50", "1", "1000", "0"].map(String::from),
            chart: Chart {
                channels: vec![("TEMP".into(), false, Some((-10., 60.)))],
                ..Default::default()
            },
        }),
    }
}
#[test]
fn roundtrip_inert_settings_and_template_only() {
    let dir = tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let path = dir.path().join("settings.json");
    let mut a = workspace();
    a.save(&path, false).unwrap();
    let b = FileData::read(&path).unwrap();
    let w = b.workspace.unwrap();
    assert_eq!(w.port.baud, 115200);
    assert!(w.reply);
    assert_eq!(w.chart.channels[0].2, Some((-10., 60.)));
    a.workspace = None;
    assert!(a.save(&path, false).is_err());
    assert!(FileData::read(&path).unwrap().workspace.is_some());
    a.save(&path, true).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("PING"));
    assert!(FileData::read(&path).unwrap().workspace.is_none());
}
#[test]
fn reject_untrusted_settings() {
    let mut a = workspace();
    a.workspace.as_mut().unwrap().port.rts = 2;
    assert!(a.validate().is_err());
    a.workspace.as_mut().unwrap().port.rts = 0;
    a.workspace.as_mut().unwrap().chart.capacity = usize::MAX;
    assert!(a.validate().is_err());
    for n in ["../evil", "..", "C:\\", "", "user.json"] {
        assert!(workspace_path(n).is_err());
    }
    let mut value = serde_json::to_value(workspace()).unwrap();
    value["workspace"]["auto_start"] = true.into();
    assert!(serde_json::from_value::<FileData>(value).is_err());
}
#[test]
fn inspector_checks_lengths_values_integrity() {
    let (d, _) = Protocol::example(0).parse().unwrap();
    let mut wire = frame();
    for n in 0..wire.len() {
        assert!(d.inspect(&wire[..n]).is_err())
    }
    let detail = d.inspect(&wire).unwrap();
    assert!(detail.valid);
    assert_eq!(detail.values[0], (3..5, 5450.));
    wire[5] ^= 1;
    assert!(!d.inspect(&wire).unwrap().valid);
    for n in 1..=2 {
        let (d, _) = Protocol::example(n).parse().unwrap();
        let r = d.inspect(&crc(&[1, 2 + n as u8, 2, 0x12, 0x34])).unwrap();
        assert!(r.valid);
        assert_eq!(r.values[0].1, 4660.);
    }
    // Verify all built-in protocol presets (including COBS+1kHz and SLIP+hardware counter) parse cleanly.
    for n in 0..=5 {
        let (_, maps) = Protocol::example(n)
            .parse()
            .unwrap_or_else(|e| panic!("example {n} failed to parse: {e}"));
        assert!(!maps.is_empty());
    }
}
#[test]
fn modbus_rejects_wrong_station_length_and_crc() {
    let a = crc(&[1, 3, 0, 0, 0, 1]);
    let mut b = crc(&[1, 3, 2, 0, 22]);
    assert!(modbus(&a, &b));
    b[4] ^= 1;
    assert!(!modbus(&a, &b));
    assert!(!modbus(&a, &crc(&[2, 3, 2, 0, 22])));
    assert!(!modbus(&a, &crc(&[1, 3, 4, 0, 22, 0, 24])));
    assert!(modbus(&a, &crc(&[1, 0x83, 2])));
}
#[test]
fn correlation_respects_deadlines_segments_and_next_write() {
    let mut doc = Document::default();
    for b in ["PING", "unrelated", "PONG", "tx", "other", "tx", "rx"] {
        doc.append_frame(b.as_bytes())
    }
    let stamp = |i: usize| (i as u64 * 20, matches!(i, 0 | 3 | 5));
    let regex = automation::pattern("PONG", 0).unwrap();
    assert_eq!(
        partner(&doc, 0, stamp, |_| false, 60, Some(&regex)).row,
        Some(2)
    );
    assert_eq!(
        partner(&doc, 2, stamp, |_| false, 60, Some(&regex)).row,
        Some(0)
    );
    assert_eq!(
        partner(&doc, 0, stamp, |_| false, 20, Some(&regex)).row,
        None
    );
    assert_eq!(
        partner(&doc, 0, stamp, |j| j == 2, 60, Some(&regex)).row,
        None
    );
    assert_eq!(
        partner(&doc, 3, stamp, |_| false, 200, Some(&regex)).row,
        None
    );
    assert!(
        partner(&doc, 0, stamp, |_| false, 60, None)
            .description
            .contains("推测")
    );
}
#[test]
fn trigger_fires_once_and_marks_exact_offset() {
    let p = Protocol::example(0);
    let mut t = Trigger::start(0, "PONG", 0, &p, true, true).unwrap();
    t.record(0, false, b"PO");
    t.record(2, true, b"NG");
    t.record(4, false, b"NGtwicePONG");
    assert_eq!(
        t.result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap(),
        5
    );
    assert!(t.pause && t.save);
    let mut trigger = Trigger::start(1, "VBUS > 5.2", 0, &p, false, false).unwrap();
    let mut bad = frame();
    bad[4] ^= 1;
    trigger.record(0, false, &bad);
    trigger.record(11, false, &frame()[..5]);
    trigger.record(16, false, &frame()[5..]);
    assert_eq!(
        trigger
            .result
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap(),
        15
    );
    let mut s = watch::Session::default();
    s.trigger = Some(trigger);
    s.interrupt();
    assert!(s.trigger.is_none());
}
#[test]
fn timeout_cancelled_by_reply() {
    let mut c = Condition::Idle(Duration::from_millis(30), None);
    let now = Instant::now();
    assert_eq!(c.check(now, 0, true, b"a"), None);
    assert_eq!(
        c.check(now + Duration::from_millis(10), 1, false, b"b"),
        None
    );
    assert_eq!(
        c.check(now + Duration::from_millis(60), 2, true, b"c"),
        None
    );
    assert_eq!(
        c.check(now + Duration::from_millis(90), 3, false, b"d"),
        Some(2)
    );
}
#[test]
fn offline_bin_gaps_and_csv_rx_time() {
    let dir = tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
    let file = dir.path().join("data.bin");
    let p = Protocol::example(0);
    let mut bad = frame();
    bad[9] ^= 1;
    let bytes = [frame(), bad, frame()].concat();
    std::fs::write(&file, &bytes).unwrap();
    let a = Replay::run(&p, &file).unwrap();
    let h = &a.channels[0].1.points;
    assert_eq!(h.len(), 2);
    assert_eq!(h[1].hit.ms, 22);
    assert!(h[1].gap);
    let file = file.with_extension("csv");
    let mut data = format!("{}\n", archive::CSV_HEADER).into_bytes();
    let mut row = vec![];
    for (ms, tx, bytes) in [
        (100, true, frame()),
        (110, false, frame()),
        (150, false, frame()),
    ] {
        archive::csv_line(&mut row, ms, tx, &bytes).unwrap();
        data.extend_from_slice(&row);
    }
    std::fs::write(&file, data).unwrap();
    let b = Replay::run(&p, &file).unwrap();
    let h = &b.channels[0].1.points;
    assert_eq!(h.len(), 2);
    assert_eq!(h[1].hit.time - h[0].hit.time, Duration::from_millis(40));
}
