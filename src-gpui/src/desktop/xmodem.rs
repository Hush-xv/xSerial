//! Pure Rust XMODEM-128, XMODEM-1K, and YMODEM (batch 1K) sender state machine.
//! Single-packet-in-flight design matching xSerial's safe serial transport.
use std::time::{Duration, Instant};

pub(in crate::desktop) const SOH: u8 = 0x01;
pub(in crate::desktop) const STX: u8 = 0x02;
pub(in crate::desktop) const EOT: u8 = 0x04;
pub(in crate::desktop) const ACK: u8 = 0x06;
pub(in crate::desktop) const NAK: u8 = 0x15;
pub(in crate::desktop) const CAN: u8 = 0x18;
pub(in crate::desktop) const CRC_REQ: u8 = b'C';
pub(in crate::desktop) const PAD: u8 = 0x1A;

pub(in crate::desktop) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
pub(in crate::desktop) const PACKET_TIMEOUT: Duration = Duration::from_secs(5);
pub(in crate::desktop) const MAX_RETRIES: usize = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) enum Mode {
    #[default]
    Raw,
    Xmodem128,
    Xmodem1K,
    Ymodem,
}

impl Mode {
    pub(in crate::desktop) const ALL: [Self; 4] =
        [Self::Raw, Self::Xmodem128, Self::Xmodem1K, Self::Ymodem];

    pub(in crate::desktop) fn label(self) -> &'static str {
        match self {
            Self::Raw => "原始流",
            Self::Xmodem128 => "XMODEM-128",
            Self::Xmodem1K => "XMODEM-1K",
            Self::Ymodem => "YMODEM",
        }
    }

    pub(in crate::desktop) fn index(self) -> usize {
        Self::ALL.iter().position(|m| *m == self).unwrap_or(0)
    }

    pub(in crate::desktop) fn from_index(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or_default()
    }

    pub(in crate::desktop) fn is_protocol(self) -> bool {
        !matches!(self, Self::Raw)
    }

    pub(in crate::desktop) fn summary(self) -> &'static str {
        match self {
            Self::Raw => "原样发送，最大 32 MiB。写完一包后计时。",
            Self::Xmodem128 => "128 B 块 · 收到 'C' 用 CRC16-CCITT，收到 NAK 自动回退 8 位校验和 · 最多重试 10 次。",
            Self::Xmodem1K => "1024 B 块（末包 ≤ 128 B 自动切 128 B）· CRC16-CCITT · 最多重试 10 次。",
            Self::Ymodem => "批处理 YMODEM（Block 0 含文件名与长度 · 1024 B 块 · CRC16-CCITT · 末包空块结束）。",
        }
    }
}

/// Standard XMODEM / YMODEM CRC-16/XMODEM (poly `0x1021`, init `0x0000`).
pub(in crate::desktop) fn crc16_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

pub(in crate::desktop) fn checksum8(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |acc, &b| acc.wrapping_add(b))
}

fn sanitize_ymodem_filename(name: &str) -> String {
    let base = std::path::Path::new(name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(name);
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_graphic() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .take(96)
        .collect();
    if clean.is_empty() {
        "firmware.bin".into()
    } else {
        clean
    }
}

fn build_block(seq: u8, payload: &[u8], block_size: usize, pad_byte: u8, use_crc: bool) -> Vec<u8> {
    debug_assert!(block_size == 128 || block_size == 1024);
    debug_assert!(payload.len() <= block_size);
    let header = if block_size == 1024 { STX } else { SOH };
    let mut frame = Vec::with_capacity(3 + block_size + if use_crc { 2 } else { 1 });
    frame.push(header);
    frame.push(seq);
    frame.push(!seq);
    frame.extend_from_slice(payload);
    if payload.len() < block_size {
        frame.resize(3 + block_size, pad_byte);
    }
    let body = &frame[3..3 + block_size];
    if use_crc {
        let crc = crc16_ccitt(body);
        frame.push((crc >> 8) as u8);
        frame.push((crc & 0xFF) as u8);
    } else {
        frame.push(checksum8(body));
    }
    frame
}

fn build_ymodem_header(name: &str, file_len: usize) -> Vec<u8> {
    let clean = sanitize_ymodem_filename(name);
    let mut meta = Vec::with_capacity(clean.len() + 32);
    meta.extend_from_slice(clean.as_bytes());
    meta.push(0);
    meta.extend_from_slice(file_len.to_string().as_bytes());
    meta.push(0);
    let block_size = if meta.len() <= 128 { 128 } else { 1024 };
    meta.truncate(block_size);
    build_block(0, &meta, block_size, 0x00, true)
}

fn build_ymodem_empty_block0() -> Vec<u8> {
    build_block(0, &[], 128, 0x00, true)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Outcome {
    Done,
    Stopped,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    WaitHandshake,
    WaitHeaderAck,
    WaitDataStart,
    WaitDataAck,
    WaitEotAck,
    WaitBatchEndC,
    WaitBatchEndAck,
    AbortQueued,
    AbortSending,
    Finished,
}

pub(in crate::desktop) struct Sender {
    mode: Mode,
    filename: String,
    file_len: usize,
    state: State,
    use_crc: bool,
    seq: u8,
    offset: usize,
    current_payload_len: usize,
    confirmed_blocks: usize,
    total_blocks: usize,
    block_retries: usize,
    total_retries: usize,
    eot_step: u8,
    can_count: u8,
    tx_queued: Option<Vec<u8>>,
    last_frame: Vec<u8>,
    write_in_flight: bool,
    deadline: Instant,
    outcome: Option<Outcome>,
}

impl Sender {
    pub(in crate::desktop) fn new(mode: Mode, filename: String, file_len: usize, now: Instant) -> Self {
        let total_blocks = if file_len == 0 {
            0
        } else {
            match mode {
                Mode::Xmodem128 => file_len.div_ceil(128),
                Mode::Xmodem1K | Mode::Ymodem => file_len.div_ceil(1024),
                Mode::Raw => 0,
            }
        };
        Self {
            mode,
            filename,
            file_len,
            state: State::WaitHandshake,
            use_crc: true,
            seq: 1,
            offset: 0,
            current_payload_len: 0,
            confirmed_blocks: 0,
            total_blocks,
            block_retries: 0,
            total_retries: 0,
            eot_step: 0,
            can_count: 0,
            tx_queued: None,
            last_frame: Vec::new(),
            write_in_flight: false,
            deadline: now + HANDSHAKE_TIMEOUT,
            outcome: None,
        }
    }

    pub(in crate::desktop) fn outcome(&self) -> Option<&Outcome> {
        self.outcome.as_ref()
    }

    pub(in crate::desktop) fn confirmed_bytes(&self) -> usize {
        self.offset
    }

    pub(in crate::desktop) fn stats(&self) -> (usize, usize, usize) {
        (self.confirmed_blocks, self.total_blocks, self.total_retries)
    }

    pub(in crate::desktop) fn take_tx(&mut self) -> Option<Vec<u8>> {
        if self.write_in_flight || self.state == State::Finished {
            return None;
        }
        let frame = self.tx_queued.take()?;
        if self.state == State::AbortQueued {
            self.state = State::AbortSending;
        }
        self.write_in_flight = true;
        Some(frame)
    }

    pub(in crate::desktop) fn on_written(&mut self, ok: bool, now: Instant) {
        self.write_in_flight = false;
        if self.state == State::Finished {
            // The receiver already aborted. A late receipt cannot change that outcome.
            return;
        }
        if self.state == State::AbortSending {
            self.finish(Outcome::Stopped);
            return;
        }
        if self.state == State::AbortQueued {
            // Prior data block finished writing; keep queued [CAN, CAN] for the next take_tx().
            return;
        }
        if !ok {
            self.finish(Outcome::Failed("部分写入 · 已中止传输".into()));
            return;
        }
        self.deadline = now + PACKET_TIMEOUT;
    }

    pub(in crate::desktop) fn request_cancel(&mut self) {
        if matches!(
            self.state,
            State::Finished | State::AbortQueued | State::AbortSending
        ) {
            return;
        }
        self.state = State::AbortQueued;
        self.tx_queued = Some(vec![CAN, CAN]);
    }

    pub(in crate::desktop) fn on_rx(&mut self, bytes: &[u8], file: &[u8], now: Instant) {
        for &b in bytes {
            if matches!(
                self.state,
                State::Finished | State::AbortQueued | State::AbortSending
            ) {
                break;
            }
            if b == CAN {
                self.can_count = self.can_count.saturating_add(1);
                if self.can_count >= 2 {
                    self.finish(Outcome::Failed("接收端已取消（收到 CAN）".into()));
                    break;
                }
                continue;
            }
            self.can_count = 0;

            // Ignore duplicate/late control bytes while a frame is queued or still
            // transmitting on the wire so coalesced `[ACK, ACK]` cannot skip blocks.
            if self.write_in_flight || self.tx_queued.is_some() {
                continue;
            }

            match self.state {
                State::WaitHandshake => match self.mode {
                    Mode::Ymodem => {
                        if b == CRC_REQ {
                            self.use_crc = true;
                            let hdr = build_ymodem_header(&self.filename, self.file_len);
                            self.queue_frame(hdr, State::WaitHeaderAck, now);
                        }
                    }
                    Mode::Xmodem1K if b == NAK => {
                        self.finish(Outcome::Failed(
                            "接收端请求校验和，请改用 XMODEM-128".into(),
                        ));
                    }
                    Mode::Xmodem128 | Mode::Xmodem1K => {
                        if b == CRC_REQ || b == NAK {
                            self.use_crc = b == CRC_REQ;
                            self.seq = 1;
                            self.offset = 0;
                            self.queue_next_data_block(file, now);
                        }
                    }
                    Mode::Raw => {}
                },
                State::WaitHeaderAck => match b {
                    ACK => {
                        self.block_retries = 0;
                        self.state = State::WaitDataStart;
                        // Allow slower target bootloaders enough time to erase flash before `'C'`.
                        self.deadline = now + HANDSHAKE_TIMEOUT;
                    }
                    NAK => self.retry_last_frame(now, "文件头 Block 0 重试超限"),
                    _ => {}
                },
                State::WaitDataStart => match b {
                    CRC_REQ => {
                        self.block_retries = 0;
                        self.seq = 1;
                        self.offset = 0;
                        self.queue_next_data_block(file, now);
                    }
                    NAK => self.retry_last_frame(now, "文件头 Block 0 重试超限"),
                    _ => {}
                },
                State::WaitDataAck => match b {
                    ACK => {
                        self.offset = (self.offset + self.current_payload_len).min(self.file_len);
                        self.confirmed_blocks += 1;
                        self.block_retries = 0;
                        if self.offset >= self.file_len {
                            self.eot_step = 0;
                            self.queue_frame(vec![EOT], State::WaitEotAck, now);
                        } else {
                            self.seq = self.seq.wrapping_add(1);
                            self.queue_next_data_block(file, now);
                        }
                    }
                    NAK => {
                        let seq = self.seq;
                        self.retry_last_frame(now, &format!("第 {seq} 包重传超过 {MAX_RETRIES} 次"));
                    }
                    _ => {}
                },
                State::WaitEotAck => match b {
                    ACK => {
                        self.block_retries = 0;
                        if self.mode == Mode::Ymodem {
                            self.state = State::WaitBatchEndC;
                            self.deadline = now + PACKET_TIMEOUT;
                        } else {
                            self.finish(Outcome::Done);
                        }
                    }
                    NAK => {
                        if self.mode == Mode::Ymodem && self.eot_step == 0 {
                            // Classic YMODEM two-step EOT handshake: first EOT gets NAK.
                            self.eot_step = 1;
                            self.queue_frame(vec![EOT], State::WaitEotAck, now);
                        } else {
                            self.retry_last_frame(now, "EOT 结束握手重试超限");
                        }
                    }
                    _ => {}
                },
                State::WaitBatchEndC => {
                    if b == CRC_REQ {
                        self.block_retries = 0;
                        self.queue_frame(build_ymodem_empty_block0(), State::WaitBatchEndAck, now);
                    }
                }
                State::WaitBatchEndAck => match b {
                    ACK => self.finish(Outcome::Done),
                    NAK => self.retry_last_frame(now, "批次结束空块重试超限"),
                    _ => {}
                },
                State::AbortQueued | State::AbortSending | State::Finished => {}
            }
        }
    }

    pub(in crate::desktop) fn tick(&mut self, now: Instant) {
        if matches!(
            self.state,
            State::Finished | State::AbortQueued | State::AbortSending
        ) || self.write_in_flight
        {
            return;
        }
        if now < self.deadline {
            return;
        }
        match self.state {
            State::WaitHandshake => {
                self.finish(Outcome::Failed(
                    if self.mode == Mode::Xmodem128 {
                        "握手超时（30 s 未收到接收端 'C' 或 NAK）"
                    } else {
                        "握手超时（30 s 未收到接收端 'C'）"
                    }.into(),
                ));
            }
            State::WaitHeaderAck => {
                self.retry_last_frame(now, "文件头 Block 0 应答超时");
            }
            State::WaitDataStart => {
                self.finish(Outcome::Failed(
                    "等待接收端数据起始 'C' 超时（请核对目标 Flash 擦除与连接）".into(),
                ));
            }
            State::WaitDataAck => {
                let blk = self.confirmed_blocks + 1;
                self.retry_last_frame(now, &format!("第 {blk} 包应答超时（已重试 {MAX_RETRIES} 次）"));
            }
            State::WaitEotAck => {
                self.retry_last_frame(now, "EOT 结束握手超时");
            }
            State::WaitBatchEndC => {
                self.finish(Outcome::Failed("批次结束超时（未收到末尾 'C'）".into()));
            }
            State::WaitBatchEndAck => {
                self.retry_last_frame(now, "批次结束空块应答超时");
            }
            State::AbortQueued | State::AbortSending | State::Finished => {}
        }
    }

    pub(in crate::desktop) fn phase_note(&self, now: Instant) -> String {
        match self.state {
            State::WaitHandshake => {
                let rem = self.deadline.saturating_duration_since(now);
                let secs = rem.as_secs() + u64::from(rem.subsec_millis() > 0);
                let expect = if self.mode != Mode::Xmodem128 {
                    "'C'"
                } else {
                    "'C' 或 NAK"
                };
                format!("等待接收端握手 {expect}…（剩余 {secs} s）")
            }
            State::WaitHeaderAck => "正在发送 YMODEM 文件头 Block 0…".into(),
            State::WaitDataStart => "文件头已确认 · 等待接收端 'C' 开始传数据…".into(),
            State::WaitDataAck => {
                let pct = (100 * self.offset).checked_div(self.file_len).unwrap_or(100);
                let check = if self.use_crc { "CRC16" } else { "SUM8" };
                format!(
                    "{pct}% · 第 {}/{} 包 · {check} · 重传 {}",
                    (self.confirmed_blocks + 1).min(self.total_blocks),
                    self.total_blocks,
                    self.total_retries
                )
            }
            State::WaitEotAck => "数据已发完 · 正在执行 EOT 结束握手…".into(),
            State::WaitBatchEndC | State::WaitBatchEndAck => "正在结束 YMODEM 传输批次…".into(),
            State::AbortQueued | State::AbortSending => "正在发送 CAN 中止信号…".into(),
            State::Finished => String::new(),
        }
    }

    fn queue_next_data_block(&mut self, file: &[u8], now: Instant) {
        if self.offset >= file.len() {
            self.eot_step = 0;
            self.queue_frame(vec![EOT], State::WaitEotAck, now);
            return;
        }
        let rem = file.len().saturating_sub(self.offset);
        let block_size = match self.mode {
            Mode::Xmodem128 => 128,
            Mode::Xmodem1K | Mode::Ymodem => {
                if rem <= 128 {
                    128
                } else {
                    1024
                }
            }
            Mode::Raw => 128,
        };
        let take = rem.min(block_size);
        self.current_payload_len = take;
        let payload = &file[self.offset..self.offset + take];
        let frame = build_block(self.seq, payload, block_size, PAD, self.use_crc);
        self.queue_frame(frame, State::WaitDataAck, now);
    }

    fn queue_frame(&mut self, frame: Vec<u8>, next_state: State, now: Instant) {
        self.last_frame = frame.clone();
        self.tx_queued = Some(frame);
        self.state = next_state;
        self.deadline = now + PACKET_TIMEOUT;
    }

    fn retry_last_frame(&mut self, now: Instant, err: &str) {
        if self.block_retries >= MAX_RETRIES {
            self.finish(Outcome::Failed(err.to_owned()));
            return;
        }
        self.block_retries += 1;
        self.total_retries += 1;
        self.tx_queued = Some(self.last_frame.clone());
        self.deadline = now + PACKET_TIMEOUT;
    }

    fn finish(&mut self, outcome: Outcome) {
        self.state = State::Finished;
        self.tx_queued = None;
        self.outcome = Some(outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc16_ccitt_matches_standard_xmodem_vector() {
        assert_eq!(crc16_ccitt(b"123456789"), 0x31C3);
        assert_eq!(crc16_ccitt(&[0u8; 128]), 0x0000);
    }

    #[test]
    fn xmodem128_crc_and_seq_wraparound_over_255_blocks() {
        // 33,000 bytes = 258 blocks of 128 B -> wraps seq 255 -> 0 -> 1 -> 2!
        let payload: Vec<u8> = (0..33_000).map(|i| (i % 251) as u8).collect();
        let mut now = Instant::now();
        let mut sender = Sender::new(Mode::Xmodem128, "app.bin".into(), payload.len(), now);

        // Receiver requests CRC mode
        sender.on_rx(&[CRC_REQ], &payload, now);

        let mut received = Vec::new();
        let mut expected_seq: u8 = 1;
        while let Some(frame) = sender.take_tx() {
            sender.on_written(true, now);
            if frame == [EOT] {
                sender.on_rx(&[ACK], &payload, now);
                break;
            }
            assert_eq!(frame.len(), 3 + 128 + 2);
            assert_eq!(frame[0], SOH);
            assert_eq!(frame[1], expected_seq);
            assert_eq!(frame[2], !expected_seq);
            let body = &frame[3..3 + 128];
            let crc = u16::from_be_bytes([frame[131], frame[132]]);
            assert_eq!(crc, crc16_ccitt(body));
            received.extend_from_slice(body);
            expected_seq = expected_seq.wrapping_add(1);
            now += Duration::from_millis(2);
            sender.on_rx(&[ACK], &payload, now);
        }

        assert_eq!(sender.outcome(), Some(&Outcome::Done));
        assert_eq!(sender.confirmed_bytes(), payload.len());
        assert_eq!(&received[..payload.len()], payload.as_slice());
        // Tail padding must be 0x1A
        assert!(received[payload.len()..].iter().all(|&b| b == PAD));
    }

    #[test]
    fn xmodem1k_requires_crc_but_still_retries_on_data_nak() {
        let now = Instant::now();
        for len in [128, 129, 1024] {
            let bytes = vec![7; len];
            let new = || Sender::new(Mode::Xmodem1K, "fw.bin".into(), len, now);
            let mut rejected = new();
            rejected.on_rx(&[NAK, CRC_REQ], &bytes, now);
            assert!(rejected.take_tx().is_none());
            assert!(matches!(rejected.outcome(), Some(Outcome::Failed(s)) if s.contains("128")));
            let mut ok = new();
            ok.on_rx(&[CRC_REQ], &bytes, now);
            let frame = ok.take_tx().unwrap();
            assert_eq!(frame.len(), 3 + if len <= 128 { 128 } else { 1024 } + 2);
            ok.on_written(true, now);
            ok.on_rx(&[NAK], &bytes, now);
            assert_eq!(ok.take_tx().unwrap(), frame);
        }
    }

    #[test]
    fn xmodem128_falls_back_to_checksum8_on_nak_and_recovers_on_retry() {
        let payload = b"hello bootloader xmodem checksum fallback".to_vec();
        let now = Instant::now();
        let mut sender = Sender::new(Mode::Xmodem128, "fw.bin".into(), payload.len(), now);

        // Receiver initiates with NAK -> 8-bit checksum mode
        sender.on_rx(&[NAK], &payload, now);
        let f1 = sender.take_tx().unwrap();
        assert_eq!(f1.len(), 3 + 128 + 1);
        assert_eq!(f1[131], checksum8(&f1[3..131]));
        sender.on_written(true, now);

        // Simulate corrupt packet -> receiver sends NAK -> sender retries identical frame
        sender.on_rx(&[NAK], &payload, now);
        let f1_retry = sender.take_tx().unwrap();
        assert_eq!(f1_retry, f1);
        assert_eq!(sender.stats().2, 1);
        sender.on_written(true, now);

        // Receiver ACKs block 1 -> sender sends EOT -> receiver ACKs EOT
        sender.on_rx(&[ACK], &payload, now);
        assert_eq!(sender.take_tx().unwrap(), vec![EOT]);
        sender.on_written(true, now);
        sender.on_rx(&[ACK], &payload, now);
        assert_eq!(sender.outcome(), Some(&Outcome::Done));
    }

    #[test]
    fn ymodem_full_batch_with_coalesced_ack_c_and_two_step_eot() {
        // 1024 + 50 bytes -> block 1 uses STX (1024 B), block 2 uses SOH (128 B)!
        let payload: Vec<u8> = (0..1074).map(|i| ((i * 7) & 0xFF) as u8).collect();
        let now = Instant::now();
        let mut sender = Sender::new(Mode::Ymodem, "STM32_App.bin".into(), payload.len(), now);

        // 1. Handshake 'C' -> Block 0
        sender.on_rx(&[CRC_REQ], &payload, now);
        let b0 = sender.take_tx().unwrap();
        assert_eq!(b0[0], SOH);
        assert_eq!(b0[1], 0);
        assert_eq!(b0[2], 0xFF);
        assert!(b0[3..].starts_with(b"STM32_App.bin\x001074\0"));
        sender.on_written(true, now);

        // 2. Coalesced [ACK, 'C'] -> immediately sends Block 1 (STX 1024 B)
        sender.on_rx(&[ACK, CRC_REQ], &payload, now);
        let b1 = sender.take_tx().unwrap();
        assert_eq!(b1[0], STX);
        assert_eq!(b1.len(), 3 + 1024 + 2);
        assert_eq!(&b1[3..3 + 1024], &payload[..1024]);
        sender.on_written(true, now);

        // 3. ACK -> Block 2 automatically switches to SOH (128 B) for remaining 50 B
        sender.on_rx(&[ACK], &payload, now);
        let b2 = sender.take_tx().unwrap();
        assert_eq!(b2[0], SOH);
        assert_eq!(b2.len(), 3 + 128 + 2);
        assert_eq!(&b2[3..3 + 50], &payload[1024..]);
        assert!(b2[3 + 50..3 + 128].iter().all(|&x| x == PAD));
        sender.on_written(true, now);

        // 4. ACK -> first EOT; receiver replies NAK (classic two-step) -> second EOT
        sender.on_rx(&[ACK], &payload, now);
        assert_eq!(sender.take_tx().unwrap(), vec![EOT]);
        sender.on_written(true, now);
        sender.on_rx(&[NAK], &payload, now);
        assert_eq!(sender.take_tx().unwrap(), vec![EOT]);
        sender.on_written(true, now);

        // 5. Coalesced [ACK, 'C'] -> empty Block 0
        sender.on_rx(&[ACK, CRC_REQ], &payload, now);
        let end0 = sender.take_tx().unwrap();
        assert_eq!(end0[0], SOH);
        assert_eq!(end0[1], 0);
        assert!(end0[3..131].iter().all(|&x| x == 0));
        assert_eq!(&end0[131..133], &[0, 0]);
        sender.on_written(true, now);

        // 6. Final ACK -> Done
        sender.on_rx(&[ACK], &payload, now);
        assert_eq!(sender.outcome(), Some(&Outcome::Done));
        assert_eq!(sender.confirmed_bytes(), payload.len());
    }

    #[test]
    fn receiver_can_abort_user_cancel_and_timeout_handling() {
        let payload = vec![0xAA; 256];
        let t0 = Instant::now();

        // Handshake timeout
        let mut s_to = Sender::new(Mode::Ymodem, "a.bin".into(), payload.len(), t0);
        s_to.tick(t0 + HANDSHAKE_TIMEOUT);
        assert!(matches!(s_to.outcome(), Some(Outcome::Failed(_))));

        // Receiver CAN x2 abort
        let mut s_can = Sender::new(Mode::Xmodem1K, "a.bin".into(), payload.len(), t0);
        s_can.on_rx(&[CRC_REQ], &payload, t0);
        let _ = s_can.take_tx().unwrap();
        s_can.on_written(true, t0);
        s_can.on_rx(&[CAN, CAN], &payload, t0);
        assert!(matches!(
            s_can.outcome(),
            Some(Outcome::Failed(msg)) if msg.contains("CAN")
        ));

        // User cancel emits [CAN, CAN] and completes as Stopped
        let mut s_usr = Sender::new(Mode::Xmodem128, "a.bin".into(), payload.len(), t0);
        s_usr.on_rx(&[CRC_REQ], &payload, t0);
        let _ = s_usr.take_tx().unwrap();
        s_usr.on_written(true, t0);
        s_usr.request_cancel();
        assert_eq!(s_usr.take_tx().unwrap(), vec![CAN, CAN]);
        s_usr.on_written(true, t0);
        assert_eq!(s_usr.outcome(), Some(&Outcome::Stopped));

        // User cancel while a data packet is STILL in flight must finish the
        // data write first AND still transmit [CAN, CAN] before stopping!
        let mut s_inflight = Sender::new(Mode::Xmodem1K, "a.bin".into(), payload.len(), t0);
        s_inflight.on_rx(&[CRC_REQ], &payload, t0);
        let data_frame = s_inflight.take_tx().unwrap();
        assert_eq!(data_frame[0], STX);
        s_inflight.request_cancel();
        assert!(s_inflight.take_tx().is_none());
        // In-flight data write finishes -> must NOT finish yet; must now emit [CAN, CAN]
        s_inflight.on_written(true, t0);
        assert!(s_inflight.outcome().is_none());
        assert_eq!(s_inflight.take_tx().unwrap(), vec![CAN, CAN]);
        s_inflight.on_written(true, t0);
        assert_eq!(s_inflight.outcome(), Some(&Outcome::Stopped));
    }

    #[test]
    fn ymodem_zero_byte_file_sends_header_then_eot_without_pad_block() {
        let now = Instant::now();
        let empty: &[u8] = &[];
        let mut sender = Sender::new(Mode::Ymodem, "empty.bin".into(), 0, now);
        assert_eq!(sender.stats(), (0, 0, 0));

        sender.on_rx(&[CRC_REQ], empty, now);
        let hdr = sender.take_tx().unwrap();
        assert_eq!(hdr[0], SOH);
        assert_eq!(hdr[1], 0);
        assert!(hdr[3..].starts_with(b"empty.bin\x000\0"));
        sender.on_written(true, now);

        // Coalesced [ACK, 'C'] goes straight to EOT rather than emitting a 128B 0x1A pad frame.
        sender.on_rx(&[ACK, CRC_REQ], empty, now);
        assert_eq!(sender.take_tx().unwrap(), vec![EOT]);
        sender.on_written(true, now);

        sender.on_rx(&[ACK, CRC_REQ], empty, now);
        let end0 = sender.take_tx().unwrap();
        assert_eq!(end0[0], SOH);
        assert_eq!(end0[1], 0);
        assert!(end0[3..131].iter().all(|&x| x == 0));
        sender.on_written(true, now);

        sender.on_rx(&[ACK], empty, now);
        assert_eq!(sender.outcome(), Some(&Outcome::Done));
        assert_eq!(sender.confirmed_bytes(), 0);
    }

    #[test]
    fn rx_bytes_ignored_while_write_in_flight_or_queued_except_can() {
        let now = Instant::now();
        let data = vec![0x5Au8; 64];
        let mut sender = Sender::new(Mode::Xmodem128, "fw.bin".into(), data.len(), now);
        // Trigger block 1 queue; tx_queued is now Some(..) before take_tx.
        sender.on_rx(&[CRC_REQ], &data, now);
        // Premature ACK while packet is still queued must NOT advance or finish.
        sender.on_rx(&[ACK], &data, now);
        assert_eq!(sender.confirmed_bytes(), 0);
        let pkt = sender.take_tx().expect("block 1 queued");
        assert_eq!(pkt[0], SOH);
        // Still write_in_flight == true before on_written: stale ACK must be ignored.
        sender.on_rx(&[ACK], &data, now);
        assert_eq!(sender.confirmed_bytes(), 0);
        // Two CAN bytes must still abort even while write_in_flight.
        sender.on_rx(&[CAN, CAN], &data, now);
        assert!(matches!(sender.outcome(), Some(Outcome::Failed(_))));
    }

    #[test]
    fn ymodem_wait_data_start_uses_handshake_timeout_and_does_not_resend_block0() {
        let t0 = Instant::now();
        let data = vec![0xABu8; 64];
        let mut sender = Sender::new(Mode::Ymodem, "app.bin".into(), data.len(), t0);
        sender.on_rx(&[CRC_REQ], &data, t0);
        let hdr = sender.take_tx().unwrap();
        assert_eq!(hdr[0], SOH);
        assert_eq!(hdr[1], 0);
        sender.on_written(true, t0);

        // Receiver ACKs header (Block 0) and takes >10s (but <30s) to erase flash before sending 'C'.
        sender.on_rx(&[ACK], &data, t0);
        sender.tick(t0 + Duration::from_secs(15));
        assert!(sender.outcome().is_none(), "must allow up to 30s erase wait after header ACK");
        assert!(sender.take_tx().is_none(), "must not resend Block 0 during erase wait");

        // After full 30s handshake timeout, fail cleanly without re-emitting Block 0.
        sender.tick(t0 + HANDSHAKE_TIMEOUT + Duration::from_millis(10));
        assert!(matches!(sender.outcome(), Some(Outcome::Failed(_))));
        assert!(sender.take_tx().is_none());
    }
}
