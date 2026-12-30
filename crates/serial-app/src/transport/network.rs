//! Explicit single-peer network sessions using the serial event and receipt contract.
use super::*;
use std::{
    net::{SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{OnceLock, atomic::AtomicBool},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Endpoint {
    Client(SocketAddr),
    Server(SocketAddr),
    Datagram(SocketAddr, SocketAddr),
}

#[derive(Default)]
pub struct Addresses {
    pub local: OnceLock<SocketAddr>,
    pub peer: OnceLock<SocketAddr>,
    accepted: OnceLock<SocketAddr>,
}
impl Addresses {
    pub fn paired_with(&self, other: &Self) -> bool {
        self.local.get().is_some()
            && self.peer.get().is_some()
            && self.accepted.get().or(self.local.get()) == other.peer.get()
            && self.peer.get() == other.accepted.get().or(other.local.get())
    }
}
enum Socket {
    Tcp(TcpStream),
    Udp(UdpSocket, Box<[u8]>),
}
impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let result = match self {
            Self::Tcp(s) => match s.read(buf) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "TCP 对端已关闭",
                    ));
                }
                result => result,
            },
            // Read one extra byte so datagram truncation cannot masquerade as a valid RX.
            Self::Udp(s, packet) => match s.recv(packet) {
                Ok(0) => return Err(io::Error::other("收到空数据报，已停止")),
                Ok(n) if n > buf.len() => {
                    return Err(io::Error::other("数据报超过 8192 B，已停止"));
                }
                Ok(n) => {
                    buf[..n].copy_from_slice(&packet[..n]);
                    Ok(n)
                }
                Err(e) => Err(e),
            },
        };
        match result {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
            v => v,
        }
    }
}
impl Write for Socket {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(s) => s.write(b),
            Self::Udp(s, _) => s.send(b),
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
impl Endpoint {
    pub fn parse(mode: usize, local: &str, remote: &str) -> Result<Self, String> {
        let parse = |value: &str| {
            value
                .trim()
                .parse::<SocketAddr>()
                .map_err(|_| "请填写 IP 和端口，如 127.0.0.1:9000".to_string())
        };
        if mode == 1 {
            return Ok(Self::Server(parse(local)?));
        }
        let peer = parse(remote)?;
        if peer.port() == 0 || peer.ip().is_unspecified() || peer.ip().is_multicast() {
            return Err("请指定单播对端和非零端口".into());
        }
        match mode {
            0 => Ok(Self::Client(peer)),
            2 => {
                let addr = parse(local)?;
                if addr.is_ipv4() != peer.is_ipv4() || addr == peer {
                    return Err("请使用不同端点和相同 IP 版本".into());
                }
                Ok(Self::Datagram(addr, peer))
            }
            _ => Err("网络模式无效".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Client(_) => "TCP 客户端",
            Self::Server(_) => "TCP 服务端",
            Self::Datagram(..) => "UDP",
        }
    }
    pub fn description(self) -> String {
        match self {
            Self::Client(a) => format!("连接 {a}"),
            Self::Server(a) => format!("监听 {a}，接受首个连接"),
            Self::Datagram(a, b) => format!("UDP {a} ↔ {b}"),
        }
    }
    pub fn open(
        self,
        wake: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> io::Result<(Link, Arc<Addresses>)> {
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let addresses = Arc::new(Addresses::default());
        let state = addresses.clone();
        let signal = wake.clone();
        let link = Link::start_io_mode(
            move || {
                let stream = match self {
                    Self::Client(addr) => {
                        TcpStream::connect_timeout(&addr, Duration::from_secs(3))?
                    }
                    Self::Server(addr) => {
                        let listener = TcpListener::bind(addr)?;
                        listener.set_nonblocking(true)?;
                        let _ = state.local.set(listener.local_addr()?);
                        if let Some(w) = signal {
                            w()
                        }
                        loop {
                            if stop.load(Ordering::Acquire) {
                                return Err(io::Error::other("监听已取消"));
                            }
                            match listener.accept() {
                                Ok((s, _)) => break s,
                                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                                    thread::park_timeout(Duration::from_millis(20))
                                }
                                Err(e) => return Err(e),
                            }
                        }
                    }
                    Self::Datagram(addr, peer) => {
                        let s = UdpSocket::bind(addr)?;
                        s.connect(peer)?;
                        s.set_nonblocking(true)?;
                        let _ = state.local.set(s.local_addr()?);
                        let _ = state.peer.set(s.peer_addr()?);
                        if s.local_addr()? == s.peer_addr()? {
                            return Err(io::Error::other("不能向自身发送数据报"));
                        }
                        return Ok(Socket::Udp(s, vec![0; 8193].into_boxed_slice()));
                    }
                };
                stream.set_nodelay(true)?;
                stream.set_nonblocking(true)?;
                let _ = state.local.set(stream.local_addr()?);
                if matches!(self, Self::Server(_)) {
                    // An unspecified bind becomes a concrete address after accept.
                    let _ = state.accepted.set(stream.local_addr()?);
                }
                let _ = state.peer.set(stream.peer_addr()?);
                Ok(Socket::Tcp(stream))
            },
            |_| Ok((0, true)),
            |s, buf, idle| {
                let count = s.read(buf)?;
                if count == 0 && idle {
                    thread::park_timeout(Duration::from_millis(5));
                }
                Ok(count)
            },
            None,
            Some(Arc::new(move || cancel.store(true, Ordering::Release))),
            if matches!(self, Self::Datagram(..)) {
                IoMode::Udp
            } else {
                IoMode::Tcp
            },
            wake,
        )?;
        Ok((link, addresses))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn loopback() -> SocketAddr {
        "127.0.0.1:0".parse().unwrap()
    }
    fn next(l: &Link) -> Event {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if let Ok(e) = l.try_event() {
                return e;
            }
            assert!(Instant::now() < until, "missing event");
            thread::sleep(Duration::from_millis(1))
        }
    }
    fn opened(l: &Link) {
        match next(l) {
            Event::Open => (),
            Event::End(msg) => panic!("{msg}"),
            _ => panic!("unexpected event"),
        }
    }
    fn listening(a: &Addresses) -> SocketAddr {
        let now = Instant::now();
        loop {
            if let Some(addr) = a.local.get() {
                return *addr;
            }
            assert!(now.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(1))
        }
    }
    #[test]
    fn tcp_pair_duplex_order_eof() {
        let (mut server, local) = Endpoint::Server(loopback()).open(None).unwrap();
        let (mut client, peer) = Endpoint::Client(listening(&local)).open(None).unwrap();
        opened(&client);
        opened(&server);
        assert_eq!(local.peer.get(), peer.local.get());
        assert!(local.paired_with(&peer));
        for (a, b) in [(&client, &server), (&server, &client)] {
            let v = (0..8192).map(|x| x as u8).collect::<Vec<_>>();
            assert!(a.send(v.clone()));
            assert!(matches!(next(a), Event::Written(_, 8192)));
            let mut bytes = vec![];
            while bytes.len() < v.len() {
                let Event::Rx(_, d) = next(b) else {
                    panic!("expected RX")
                };
                bytes.extend(d)
            }
            assert_eq!(bytes, v);
        }
        client.close();
        assert!(matches!(next(&server), Event::End(_)));
        server.close();
    }
    #[test]
    fn stop_listener_and_rebind() {
        let (mut link, local) = Endpoint::Server(loopback()).open(None).unwrap();
        let addr = listening(&local);
        let (dup, _) = Endpoint::Server(addr).open(None).unwrap();
        assert!(matches!(next(&dup), Event::End(_)));
        link.close();
        assert!(matches!(next(&link), Event::End(_)));
        let _released = TcpListener::bind(addr).unwrap();
    }
    #[test]
    fn fixed_udp_peer_and_boundaries() {
        let peer = UdpSocket::bind(loopback()).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let (mut link, addr) = Endpoint::Datagram(loopback(), peer.local_addr().unwrap())
            .open(None)
            .unwrap();
        opened(&link);
        let local = listening(&addr);
        let other = UdpSocket::bind(loopback()).unwrap();
        other.send_to(b"wrong", local).unwrap();
        for v in [b"A".as_slice(), b"B\0\r\n"] {
            peer.send_to(v, local).unwrap();
        }
        for v in [b"A".as_slice(), b"B\0\r\n"] {
            let Event::Rx(_, d) = next(&link) else {
                panic!()
            };
            assert_eq!(v, d)
        }
        assert!(link.send(b"answer".to_vec()));
        assert!(matches!(next(&link), Event::Written(_, 6)));
        let mut buf = [0; 24];
        let (n, from) = peer.recv_from(&mut buf).unwrap();
        assert_eq!(from, local);
        assert_eq!(&buf[..n], b"answer");
        peer.send_to(&[42; 8193], local).unwrap();
        assert!(matches!(next(&link), Event::End(_)));
        link.close()
    }
    #[test]
    fn validate_endpoints() {
        for v in [
            "localhost:1",
            "127.0.0.1:0",
            "0.0.0.0:7",
            "::",
            "127.0.0.1:65536",
        ] {
            assert!(Endpoint::parse(0, "", v).is_err())
        }
        assert!(Endpoint::parse(2, "127.0.0.1:1", "127.0.0.1:1").is_err());
        assert!(Endpoint::parse(2, "[::1]:1", "127.0.0.1:2").is_err());
    }
    #[test]
    fn tcp_backpressure_survives_full_socket_buffer() {
        let listener = TcpListener::bind(loopback()).unwrap();
        let addr = listener.local_addr().unwrap();
        let (mut client, _) = Endpoint::Client(addr).open(None).unwrap();
        let (mut peer, _) = listener.accept().unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        opened(&client);

        // Send >2 MiB in 8 KiB chunks while the peer delays reading so the
        // nonblocking TCP socket hits partial writes and WouldBlock.
        let chunks = 300usize;
        let chunk_len = 8192usize;
        let total = chunks * chunk_len;
        let reader = thread::spawn(move || {
            thread::sleep(Duration::from_millis(80));
            let mut got = Vec::with_capacity(total);
            let mut buf = [0u8; 32768];
            while got.len() < total {
                let n = peer.read(&mut buf).unwrap();
                assert!(n > 0, "unexpected EOF at {}/{}", got.len(), total);
                got.extend_from_slice(&buf[..n]);
            }
            got
        });

        let mut expected = Vec::with_capacity(total);
        for i in 0..chunks {
            let chunk: Vec<u8> = (0..chunk_len).map(|j| ((i + j) & 0xFF) as u8).collect();
            expected.extend_from_slice(&chunk);
            assert!(client.send(chunk));
            match next(&client) {
                Event::Written(_, n) => assert_eq!(n, chunk_len),
                Event::End(msg) => panic!("unexpected disconnect on chunk {i}: {msg}"),
                other => panic!("unexpected event on chunk {i}: {:?}", std::mem::discriminant(&other)),
            }
        }
        let got = reader.join().unwrap();
        assert_eq!(got, expected);
        client.close();
    }
}
