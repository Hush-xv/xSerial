use super::super::checksum;
use super::*;
fn ms(t: u64) -> Duration {
    Duration::from_millis(t)
}
fn plan(reply: bool, lines: &str, count: &str) -> Plan {
    Plan::parse(reply, lines, "id=01", ["10", count, "100", "1"], 0).unwrap()
}
#[test]
fn template_round_trip_crc_endian_and_lengths() {
    let p = plan(
        false,
        "hex:AA 55 {len8:3:9} {id} {seq16be} 02 03 04 {crc16:0}",
        "1",
    );
    let b = p.preview().unwrap();
    assert_eq!(b[..9], [0xaa, 0x55, 6, 1, 0, 1, 2, 3, 4]);
    assert_eq!(b[9..], checksum::checksum(&b[..9], 1, false));
    assert_eq!(
        plan(false, "hex:31 32 33 34 35 36 37 38 39 {crc16:0}", "1")
            .preview()
            .unwrap()[9..],
        [0x37, 0x4b]
    );
    assert_eq!(
        plan(false, r"GET {id} {seq}\r\n", "1").preview().unwrap(),
        b"GET 01 1\r\n"
    );
    assert_eq!(
        plan(false, "hex:AA 01 02 {sum8:1:3} {xor8:1:3}", "1")
            .preview()
            .unwrap(),
        [170, 1, 2, 3, 3]
    );
}
#[test]
fn reject_bad_plans_before_writing() {
    for s in [
        "",
        "A => re:.*",
        "A => hex:0",
        "A => re:[",
        "X => Y => 2",
        "hex:{len8:2}",
        "hex:01 {crc16:1:3}",
        "{undefined}",
        "hex:GG",
    ] {
        assert!(
            Plan::parse(false, s, "", ["50", "1", "1000", "0"], 0).is_err(),
            "{s}"
        );
    }
}
#[test]
fn match_only_after_receipt_and_retry_identical_bytes() {
    let now = Instant::now();
    let mut m = Engine::new(
        plan(
            false,
            "hex:{seq} {ms} {rand} => hex:AB ?? 02 => 3 => fail\nSKIP\nPASS",
            "1",
        ),
        now,
    );
    let first = m.advance(Input::Tick(now)).unwrap();
    let ack = vec![171, 1, 2];
    m.advance(Input::Rx(now, ack.clone()));
    m.advance(Input::Written(now));
    m.advance(Input::Rx(now + ms(101), ack.clone()));
    assert_eq!((m.stats.matches, m.stats.timeouts), (0, 1));
    assert!(m.advance(Input::Tick(now + ms(110))).is_none());
    assert_eq!(m.advance(Input::Tick(now + ms(111))).unwrap(), first);
    m.advance(Input::Written(now + ms(112)));
    m.advance(Input::Rx(now + ms(110), ack));
    m.advance(Input::Rx(now + ms(113), vec![171]));
    m.advance(Input::Rx(now + ms(118), vec![5, 2]));
    assert_eq!(m.stats.p, [6.; 3]);
    assert_eq!(m.advance(Input::Tick(now + ms(128))).unwrap(), b"PASS");
    m.advance(Input::Written(now + ms(129)));
    assert!(matches!(m.phase, Phase::End));
}
#[test]
fn default_failure_and_timeout_jump() {
    for (rule, branch) in [("A => B", false), ("A => B => ok => 2\nC", true)] {
        let t = Instant::now();
        let mut m = Engine::new(plan(false, rule, "1"), t);
        for i in [0, 112] {
            assert_eq!(m.advance(Input::Tick(t + ms(i))).unwrap(), b"A");
            m.advance(Input::Written(t + ms(i)));
            m.advance(Input::Tick(t + ms(i + 101)));
        }
        assert_eq!(m.stats.timeouts, 2);
        if branch {
            assert_eq!(m.advance(Input::Tick(t + ms(225))).unwrap(), b"C")
        } else {
            assert!(matches!(m.phase, Phase::End));
            assert!(m.note.contains("超时"))
        }
    }
}
#[test]
fn reply_delay_limit_reentry_and_stream_split() {
    let t = Instant::now();
    let mut m = Engine::new(
        plan(
            true,
            r"glob:REQ? => OK\r\n
re:ERR[0-9]+ => ERR",
            "2",
        ),
        t,
    );
    m.advance(Input::Rx(t, b"RE".to_vec()));
    m.advance(Input::Rx(t, b"Q1".to_vec()));
    m.advance(Input::Rx(t, b"REQ1".to_vec()));
    assert!(m.advance(Input::Tick(t + ms(9))).is_none());
    assert_eq!(m.advance(Input::Tick(t + ms(10))).unwrap(), b"OK\r\n");
    m.advance(Input::Written(t + ms(11)));
    m.advance(Input::Rx(t + ms(12), b"ERR3".to_vec()));
    assert_eq!(m.advance(Input::Tick(t + ms(22))).unwrap(), b"ERR");
    m.advance(Input::Written(t + ms(23)));
    m.advance(Input::Rx(t + ms(24), b"REQ1".to_vec()));
    assert!(m.advance(Input::Tick(t + ms(42))).is_none());
    assert_eq!(m.stats.writes, 2);
    assert_eq!(m.stats.matches, 2);
    assert!(matches!(m.phase, Phase::End))
}
#[test]
fn percentile_nearest_rank() {
    let mut t = Instant::now();
    let mut m = Engine::new(plan(false, "Q => OK", "100"), t);
    for i in (1..=100).rev() {
        m.advance(Input::Tick(t)).unwrap();
        m.advance(Input::Written(t));
        m.advance(Input::Rx(t + ms(i), b"OK".to_vec()));
        t += ms(120);
    }
    assert_eq!(m.stats.matches, 100);
    assert_eq!(m.stats.p, [50., 95., 99.]);
}
#[test]
fn disarming_drops_queued_sends_and_stale_session() {
    let mut session = Session::default();
    session
        .start(plan(true, "Q => A", "1"), WakeSignal::default())
        .unwrap();
    session.receive(Instant::now(), b"Q");
    session.stop("stop");
    assert!(!session.active());
    session
        .start(plan(false, "B", "1"), WakeSignal::default())
        .unwrap();
    session.push(Input::Tick(Instant::now()));
    let u = session
        .worker
        .as_ref()
        .unwrap()
        .rx
        .recv_timeout(ms(1000))
        .unwrap();
    assert_eq!(u.wire.unwrap(), b"B");
    session.written(Instant::now(), false);
    assert!(!session.active());
}

// Same wire traffic with observers off/on. Neither timing nor a real COM port is required.
#[test]
fn virtual_pair_binary_traffic_with_and_without_rules() {
    use serial_app::{
        transport::{Event, Link, virtual_pair},
        watch::{Action, Worker},
    };
    use serial_core::{
        numeric::{Extractor, binary::Decoder},
        watch::Batch,
    };
    fn event(link: &Link) -> Event {
        let deadline = Instant::now() + ms(2000);
        loop {
            if let Ok(e) = link.try_event() {
                return e;
            }
            assert!(Instant::now() < deadline, "virtual event not delivered");
            std::thread::yield_now();
        }
    }
    let mut packet = Vec::new();
    for i in 0u16..500 {
        let mut bytes = vec![170, 85, 7, 1, 2, 3, 4, 5];
        bytes.extend(i.to_le_bytes());
        bytes.extend(checksum::checksum(&bytes, 1, false));
        packet.extend(bytes)
    }
    assert_eq!(packet.len(), 6000);
    for enabled in [false, true] {
        let (mut a, mut b) = virtual_pair().unwrap();
        assert!(matches!(event(&a), Event::Open));
        assert!(matches!(event(&b), Event::Open));
        let mut trigger = enabled.then(|| {
            crate::desktop::workbench::Trigger::start(
                0,
                "hex:FE FE FE FE",
                0,
                &crate::desktop::workbench::Protocol::example(0),
                false,
                false,
            )
            .unwrap()
        });
        let mut rules = Session::default();
        let mut worker = enabled.then(|| Worker::start(Some(1)).unwrap());
        if let Some(w) = &mut worker {
            let (decoder, maps) = Decoder::parse(
                vec![170, 85],
                "2 u8 +5",
                "counter 8 u16le",
                1,
                false,
                0,
                checksum::checksum_buf,
            )
            .unwrap();
            w.send(Action::Observe(Box::new(Extractor::binary(decoder, maps))));
            rules
                .start(
                    plan(true, "hex:FE FE FE FE => STOP", "1"),
                    WakeSignal::default(),
                )
                .unwrap()
        }
        let start = Instant::now();
        for i in 0..20 {
            assert!(a.send(packet.clone()));
            assert!(matches!(event(&a), Event::Written(_, 6000)));
            let Event::Rx((_, at), v) = event(&b) else {
                panic!("missing data")
            };
            assert_eq!(v, packet);
            rules.receive(at, &v);
            if let Some(t) = &mut trigger {
                t.record(i * 6000, false, &v);
            }
            if let Some(w) = &mut worker {
                w.feed_record(
                    Batch {
                        at,
                        ms: i * 10,
                        start: i * 6000,
                        frame: true,
                        tx: false,
                    },
                    &v,
                    i * 6000,
                )
            }
            std::thread::sleep(
                (start + ms((i + 1) * 10)).saturating_duration_since(Instant::now()),
            );
        }
        println!(
            "virtual rules={enabled} 120000 B {:?} peak={} B",
            start.elapsed(),
            b.water().peak_bytes
        );
        if let Some(w) = &mut worker {
            let deadline = Instant::now() + ms(2000);
            while w.poll(true).is_none() {
                assert!(Instant::now() < deadline);
                std::thread::yield_now()
            }
            let stats = &w.binary.as_ref().unwrap().1;
            assert!(trigger.unwrap().poll().is_none());
            assert_eq!((stats.good, stats.bad_sum), (10000, 0));
            assert_eq!(w.numeric[0].1.missed, 0);
            assert_eq!(w.numeric[0].1.points.len(), 10000);
            assert_eq!(w.numeric[0].1.points.back().unwrap().value, 499.);
            assert!(rules.worker.as_ref().unwrap().rx.try_recv().is_err());
        }
        a.close();
        b.close()
    }
}

#[test]
fn finite_script_branch_wait_repeat_reports() {
    let script = r"let channel=2
repeat 2
wait 20
send READ {channel}\r\n
if OK => 3 => 2
send ERROR
assert ACK
send END";
    let p = Plan::script(script, "100", 0).unwrap();
    assert_eq!(p.max_sends(), 6);
    let now = Instant::now();
    let mut e = Engine::new(p, now);
    let tick = |t| Input::Tick(now + ms(t));
    let write = |t| Input::Written(now + ms(t));
    assert!(e.advance(tick(19)).is_none());
    assert_eq!(e.advance(tick(20)).unwrap(), b"READ 2\r\n");
    e.advance(write(25));
    e.advance(Input::Rx(now + ms(38), b"OK".to_vec()));
    assert_eq!(e.result.take().unwrap().elapsed_ms, Some(13.));
    assert_eq!(e.advance(tick(88)).unwrap(), b"END");
    e.advance(write(90));
    assert_eq!(e.advance(tick(110)).unwrap(), b"READ 2\r\n");
    e.advance(write(112));
    e.advance(tick(213));
    let r = e.result.take().unwrap();
    assert_eq!((r.round, r.step, r.outcome), (2, 1, "响应超时"));
    assert_eq!(e.advance(tick(263)).unwrap(), b"ERROR");
    e.advance(write(270));
    e.advance(tick(371));
    assert!(matches!(e.phase, Phase::End));
    assert_eq!(e.stats.timeouts, 2);
    assert_eq!(e.stats.writes, 4);
}
#[test]
fn stopping_script_retains_unfinished_step_once() {
    let mut session = Session::default();
    session
        .start(
            Plan::script("send X\nassert ACK", "100", 0).unwrap(),
            WakeSignal::default(),
        )
        .unwrap();
    session.push(Input::Tick(Instant::now()));
    let update = session
        .worker
        .as_ref()
        .unwrap()
        .rx
        .recv_timeout(ms(2000))
        .unwrap();
    assert_eq!(update.wire.as_deref(), Some(b"X".as_slice()));
    session.dispatched = update.dispatched;
    session.stop("取消");
    session.stop("重复取消");
    assert_eq!(session.results.len(), 1);
    assert_eq!(session.results[0].step, 1);
    assert!(session.results[0].outcome.contains("中止"));
    assert_eq!(session.stats.writes, 0);
}
#[test]
fn reject_unbounded_or_invalid_scripts() {
    for script in [
        "repeat 10001\nsend X",
        "wait 1\nsend X",
        "send X\nif OK => 1 => fail",
        "send X\nwait 30",
        "exec ping",
        "send A => bad",
        "assert X",
        "send A\nassert OK\nassert B",
        "send {missing}",
        "send x\nif x => 2 => ok",
    ] {
        assert!(Plan::script(script, "100", 0).is_err(), "{script}")
    }
}

#[test]
fn stopped_worker_keeps_all_completed_steps_without_issuing_new_writes() {
    for done in [true, false] {
        let (tx, input) = mpsc::sync_channel(1);
        let (output, rx) = mpsc::sync_channel(2);
        if done {
            drop(input);
        } else {
            tx.try_send(Input::Tick(Instant::now())).unwrap();
        }
        let mut session = Session::default();
        session.worker = Some(Worker { tx, rx, next: None, wait_rx: false });
        for step in 1..=2 {
            output.send(Update {
                result: Some(StepResult { round: 1, step, bytes: 1, outcome: "匹配", elapsed_ms: None }),
                dispatched: None, wire: None, stats: Stats { matches: step, ..Stats::default() },
                note: "完成".into(), done: step == 2 && done, next: None, wait_rx: false,
            }).unwrap();
        }
        session.push(Input::Tick(Instant::now()));
        assert!(!session.active());
        assert_eq!(session.results.iter().map(|r| r.step).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(session.stats.matches, 2);
        assert_eq!(session.note == "完成", done);
    }
}
