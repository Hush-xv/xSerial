use serial_app::transport::{Event, network::Endpoint};
use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

#[test]
fn loopback_wakes_idle_reader_and_preserves_both_streams() {
    let (wake, signals) = mpsc::channel();
    let (link, addr) = Endpoint::Server("127.0.0.1:0".parse().unwrap())
        .open(Some(Arc::new(move || {
            let _ = wake.send(());
        })))
        .unwrap();
    let timeout = Duration::from_secs(3);
    let wait = || signals.recv_timeout(timeout).expect("missing wake");
    wait();
    let mut peer = TcpStream::connect(*addr.local.get().unwrap()).unwrap();
    peer.set_nodelay(true).unwrap();
    peer.set_read_timeout(Some(timeout)).unwrap();
    peer.set_write_timeout(Some(timeout)).unwrap();
    let next = || loop {
        match link.try_event() {
            Ok(event) => break event,
            Err(mpsc::TryRecvError::Empty) => wait(),
            Err(_) => panic!("link closed"),
        }
    };
    assert!(matches!(next(), Event::Open));
    let mut elapsed = Vec::new();
    for round in 0..128u8 {
        let input: Vec<_> = (0..4096).map(|i| (i as u8).wrapping_add(round)).collect();
        let output: Vec<_> = input.iter().map(|b| !b).collect();
        while signals.try_recv().is_ok() {}
        let start = Instant::now();
        peer.write_all(&input).unwrap();
        // Alternate wake-only reads with concurrent reverse traffic.
        if round % 2 == 0 {
            wait();
            elapsed.push(start.elapsed());
        }
        assert!(link.send(output.clone()));
        let mut received = Vec::new();
        let mut written = false;
        while received.len() < input.len() || !written {
            match next() {
                Event::Rx(_, bytes) => received.extend(bytes),
                Event::Written(_, n) => {
                    assert!(!written);
                    assert_eq!(n, output.len());
                    written = true;
                }
                Event::End(e) => panic!("{e}"),
                _ => panic!("unexpected event"),
            }
        }
        assert_eq!(received, input);
        let mut reverse = [0; 4096];
        peer.read_exact(&mut reverse).unwrap();
        assert_eq!(reverse.as_slice(), output);
    }
    elapsed.sort_unstable();
    eprintln!(
        "64 loopback wake samples, p50 {:?}, p95 {:?}",
        elapsed[31], elapsed[60]
    );
}
