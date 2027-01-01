//! Transport framing is a capture property, independent of the dictionary fingerprint.
use super::*;
use std::ops::Range;
const LIMIT: usize = 65536;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    #[default]
    Auto,
    None,
    Cobs,
    Tcobs,
    None16,
    Cobs16,
    Tcobs16,
}
impl Framing {
    pub const MENU: [Self; 4] = [Self::Auto, Self::None, Self::Cobs, Self::Tcobs];
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动识别",
            Self::None | Self::None16 => "NONE",
            Self::Cobs | Self::Cobs16 => "COBS",
            Self::Tcobs | Self::Tcobs16 => "TCOBS",
        }
    }
    pub fn doubled(self) -> bool {
        matches!(self, Self::None16 | Self::Cobs16 | Self::Tcobs16)
    }
    pub fn with_d16(self, d: bool) -> Self {
        match self {
            Self::Auto => Self::Auto,
            Self::None | Self::None16 => {
                if d {
                    Self::None16
                } else {
                    Self::None
                }
            }
            Self::Cobs | Self::Cobs16 => {
                if d {
                    Self::Cobs16
                } else {
                    Self::Cobs
                }
            }
            Self::Tcobs | Self::Tcobs16 => {
                if d {
                    Self::Tcobs16
                } else {
                    Self::Tcobs
                }
            }
        }
    }
    pub fn unframed(self) -> bool {
        matches!(self, Self::None | Self::None16)
    }
    pub fn code(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::None16 => "NONE-d16",
            Self::Cobs16 => "COBS-d16",
            Self::Tcobs16 => "TCOBSv1-d16",
            Self::Tcobs => "TCOBSv1",
            _ => self.label(),
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        Self::MENU
            .into_iter()
            .chain([Self::None16, Self::Cobs16, Self::Tcobs16])
            .find(|m| m.code() == value)
            .context("未知 XLOG 封帧方式")
    }
}

// TCOBS v1 links sigils from right to left. Expand runs in forward order so that
// a repeat can refer to data from an earlier segment, including across a NOP.
fn tcobs(mut wire: &[u8], out: &mut Vec<u8>, segments: &mut Vec<(usize, usize, u8)>) -> Result<()> {
    let original = wire;
    segments.clear();
    while let Some((&sig, rest)) = wire.split_last() {
        ensure!(sig >= 8, "TCOBS 保留码");
        let count = usize::from(sig & if sig < 32 { 7 } else { 31 });
        let start = rest.len().checked_sub(count).context("TCOBS 偏移越界")?;
        segments.push((start, rest.len(), sig));
        wire = &rest[..start];
    }
    for &(start, end, sig) in segments.iter().rev() {
        let literal = &original[start..end];
        out.extend_from_slice(literal);
        let (value, n) = match sig >> 5 {
            0 => (*out.last().context("TCOBS 缺少重复字节")?, (sig >> 3) + 1),
            k @ 1..=3 => (0, k),
            4 => (255, 4),
            5 => (0, 0),
            k => (255, k - 4),
        };
        ensure!(out.len() + n as usize <= LIMIT, "TCOBS 展开超限");
        out.extend(std::iter::repeat_n(value, n as usize));
    }
    Ok(())
}
fn cobs(mut data: &[u8], out: &mut Vec<u8>) -> Result<()> {
    while let Some((&code, rest)) = data.split_first() {
        ensure!(code != 0, "COBS 零码");
        let (part, tail) = rest
            .split_at_checked(code as usize - 1)
            .context("COBS 长度错误")?;
        out.extend_from_slice(part);
        if code != 255 && !tail.is_empty() {
            out.push(0)
        }
        data = tail;
    }
    Ok(())
}

// A short read must leave the complete header available for the next RX block.
fn record_len(data: &[u8], doubled: bool, opt: Options) -> Result<Option<usize>> {
    if data.len() < 2 {
        return Ok(None);
    }
    let prefix = match opt.word(data) >> 14 {
        // NONE has no packet boundary. An RX chunk can include subsequent records.
        0 if opt.extension != Extension::Error => {
            return Ok(Some(2 + usize::from(opt.word(data) & 0x3fff)));
        }
        1 => 2,
        2 if doubled => {
            if data.len() < 4 {
                return Ok(None);
            }
            ensure!(data[..2] == data[2..4], "重复 ID 不一致");
            6
        }
        2 => 4,
        3 => 6,
        _ => bail!("不支持 TypeX0"),
    };
    if data.len() < prefix + 2 {
        return Ok(None);
    }
    let nc = opt.word(&data[prefix..]);
    let len = if nc & 0x8000 != 0 {
        nc & 0x7fff
    } else {
        nc >> 8
    };
    Ok(Some(prefix + 2 + usize::from(len)))
}
#[derive(Default)]
struct Workspace {
    data: Vec<u8>,
    segments: Vec<(usize, usize, u8)>,
}
impl Workspace {
    fn unpack(&mut self, mode: Framing, wire: &[u8], options: Options) -> Result<&[u8]> {
        self.data.clear();
        self.data.reserve(wire.len());
        match mode.with_d16(false) {
            Framing::Cobs => cobs(wire, &mut self.data)?,
            Framing::Tcobs => tcobs(wire, &mut self.data, &mut self.segments)?,
            _ => bail!("封帧未确定"),
        }
        if let Some(key) = options.xtea {
            key.decrypt_in_place(&mut self.data)?;
        }
        Ok(&self.data)
    }
}
// A leading zero can be either alignment or the low byte of a real ID.
// Only compare competing headers at such boundaries. NONE has no packet end:
// never commit to a large length while a second known header is still possible.
fn padding_skip(
    rest: &[u8],
    pad: usize,
    profile: &Dictionary,
    doubled: bool,
    framed: bool,
) -> Result<Option<usize>> {
    if pad == 0 || rest.first() != Some(&0) {
        return Ok(Some(0));
    }
    let opt = profile.options;
    if rest.len() < 2 {
        return Ok(if framed { Some(0) } else { None });
    }
    if rest.iter().take(pad).any(|&b| b != 0) {
        return Ok(Some(0));
    }
    let head = opt.word(rest);
    if head >> 14 == 0 {
        // Consume a run of pad bytes incrementally, including across RX chunks.
        return Ok(Some(pad.min(rest.len() - 1)));
    }
    if rest.len() < pad + 2 {
        return Ok(if framed { Some(0) } else { None });
    }
    let shifted = &rest[pad..];
    let next = opt.word(shifted);
    let compact_known = profile.templates.contains_key(&(head & 0x3fff));
    let aligned_known = next >> 14 != 0 && profile.templates.contains_key(&(next & 0x3fff));
    if !compact_known {
        // Preserve NONE recovery for unknown IDs. A framed unknown can still
        // be walked by length if it fits inside the packet.
        let compact_fits = framed
            && record_len(rest, doubled, opt)
                .ok()
                .flatten()
                .is_some_and(|n| n <= rest.len());
        return Ok(Some(if aligned_known || !compact_fits {
            pad
        } else {
            0
        }));
    }
    if next >> 14 == 0 {
        return Ok(Some(0));
    }
    let viable = |bytes: &[u8]| match record_len(bytes, doubled, opt) {
        Ok(Some(n)) => {
            Some(valid_size(bytes, n, profile, doubled) && (!framed || n <= bytes.len()))
        }
        Ok(None) if !framed => None,
        _ => Some(false),
    };
    if !aligned_known {
        // Even a partial dictionary must not make an impossible known ID
        // consume the following unknown row as a long payload.
        return Ok(viable(rest).map(|fits| if fits { 0 } else { pad }));
    }
    match (viable(rest), viable(shifted)) {
        (Some(false), _) => Ok(Some(pad)),
        (_, Some(false)) => Ok(Some(0)),
        (a, b) => {
            let complete = |s: &[u8]| {
                record_len(s, doubled, opt)
                    .ok()
                    .flatten()
                    .is_some_and(|n| n <= s.len())
            };
            if (a.is_none() || b.is_none()) && !complete(rest) && !complete(shifted) {
                return Ok(None);
            }
            bail!("TREX 记录对齐歧义，保留原始数据")
        }
    }
}

fn split(
    mut payload: &[u8],
    profile: &Dictionary,
    doubled: bool,
    mut emit: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let opt = profile.options;
    let max_pad = if opt.xtea.is_some() { 7 } else { 3 };
    while !payload.is_empty() {
        if payload.len() <= max_pad && payload.iter().all(|&b| b == 0) {
            break;
        }
        if payload.len() >= 2
            && opt.word(payload) >> 14 == 0
            && opt.extension == Extension::AllIgnore
        {
            break;
        }
        let n = record_len(payload, doubled, opt)?.context("TREX 头截断")?;
        let (row, rest) = payload.split_at_checked(n).context("TREX 负载截断")?;
        if opt.single {
            let align = if opt.xtea.is_some() { 8 } else { 4 };
            ensure!(
                rest.is_empty()
                    || (rest.len() == (align - n % align) % align
                        && rest.iter().all(|&b| b == 0)),
                "严格单记录包包含额外字节"
            );
        }
        if !matches!(opt.extension, Extension::Ignore | Extension::AllIgnore)
            || opt.word(row) >> 14 != 0
        {
            emit(row)?;
        }
        let pad = (4 - n % 4) % 4;
        if rest.len() <= max_pad && rest.iter().all(|&b| b == 0) {
            break;
        }
        let skip = padding_skip(rest, pad, profile, doubled, true)?.unwrap_or(0);
        payload = &rest[skip..];
    }
    Ok(())
}

// A time stamp can happen to equal the ID. Never switch on that equality alone.
fn repeated_head(bytes: &[u8], profile: &Dictionary) -> bool {
    bytes.len() >= 4 && profile.options.word(bytes) >> 14 == 2 && bytes[..2] == bytes[2..4]
}

fn valid_size(bytes: &[u8], n: usize, profile: &Dictionary, doubled: bool) -> bool {
    let head = profile.options.word(bytes);
    let header = match head >> 14 {
        0 => return true,
        1 => 4,
        2 if !doubled => 6,
        _ => 8,
    };
    profile.templates.get(&(head & 0x3fff))
        .is_some_and(|t| t.compiled.accepts_size(n - header))
}

// NONE has no packet boundary. Only accept a duplicate when the normal
// length contradicts the dictionary and the alternate header fits it.
fn none_header(row: &[u8], profile: &Dictionary) -> Result<Option<(usize, bool)>> {
    let Some(n) = record_len(row, false, profile.options)? else { return Ok(None) };
    if valid_size(row, n, profile, false) { return Ok(Some((n, false))) }
    ensure!(repeated_head(row, profile), "长度与字典不符");
    let Some(n) = record_len(row, true, profile.options)? else { return Ok(None) };
    ensure!(valid_size(row, n, profile, true), "重复 ID 长度与字典不符");
    Ok(Some((n, true)))
}

// Called only for complete records from split/none_header. A fixed scalar
// already validated by the template compiler only needs a payload-length check.
fn probe_row(row: &[u8], profile: &Dictionary, doubled: bool) -> Result<bool> {
    let head = profile.options.word(row);
    // record_len has already checked the extension policy and the caller has
    // the full record. X0 carries no dictionary ID and cannot establish framing.
    if head >> 14 == 0 {
        return Ok(false);
    }
    if let Some(t) = profile.templates.get(&(head & 0x3fff))
        && t.compiled.bounded_scalar()
    {
        let start = match head >> 14 {
            1 => 4,
            2 if !doubled => 6,
            _ => 8,
        };
        ensure!(t.compiled.accepts_size(row.len() - start), "长度与字典不符");
        return Ok(true);
    }
    trex::record(row, profile, doubled).map(|_| true)
}

// Do not emit a standard prefix and then retry it as a doubled packet.
// The direct (one record) common case only inspects the first header.
fn packet_needs_d16(data: &[u8], profile: &Dictionary) -> bool {
    let normal = split(data, profile, false, |row| {
        if repeated_head(row, profile) {
            probe_row(row, profile, false)?;
        }
        Ok(())
    });
    if normal.is_ok() { return false; }
    let mut repeated = false;
    split(data, profile, true, |row| {
        repeated |= repeated_head(row, profile);
        probe_row(row, profile, true)?;
        Ok(())
    }).is_ok() && repeated
}

fn probe_packet(data: &[u8], profile: &Dictionary, doubled: bool) -> Result<usize> {
    let mut hits = 0;
    split(data, profile, doubled, |r| {
        hits += usize::from(probe_row(r, profile, doubled)?);
        Ok(())
    })?;
    Ok(hits)
}

#[derive(Default)]
struct Candidate {
    invalid: bool,
    hits: usize,
    packets: usize,
    start: usize,
    padding: usize,
    skipped_prefix: bool,
}
impl Candidate {
    fn check(
        &mut self,
        mode: Framing,
        data: &[u8],
        profile: &Dictionary,
        work: &mut Workspace,
    ) -> Result<()> {
        let mut row = &data[self.start..];
        if mode.unframed() {
            ensure!(profile.options.xtea.is_none(), "XTEA 仅支持 COBS/TCOBS 封帧");
            if self.padding > 0 {
                let Some(skip) = padding_skip(row, self.padding, profile, false, false)? else {
                    return Ok(());
                };
                self.start += skip;
                self.padding = if skip == 0 { 0 } else { self.padding - skip };
                if self.padding != 0 { return Ok(()); }
                row = &row[skip..];
            }
            if row.len() == 2 && profile.options.word(row) >> 14 != 0 {
                let id = profile.options.word(row) & 0x3fff;
                ensure!(profile.templates.contains_key(&id), "未知 ID");
            }
            let Some((n, doubled)) = none_header(row, profile)? else {
                return Ok(());
            };
            if row.len() < n {
                return Ok(());
            }
            self.hits += usize::from(probe_row(&row[..n], profile, doubled)?);
            self.packets += 1;
            self.padding = (4 - n % 4) % 4;
            self.start += n;
            return Ok(());
        } else {
            if row.last() != Some(&0) {
                return Ok(());
            }
            if row.len() > 1 {
                let res = work
                    .unpack(mode, &row[..row.len() - 1], profile.options)
                    .and_then(|decoded| {
                        probe_packet(decoded, profile, false)
                            .or_else(|_| probe_packet(decoded, profile, true))
                    });
                match res {
                    Ok(n) => {
                        self.hits += n;
                        self.packets += 1;
                    }
                    Err(e) => {
                        // Connecting mid-stream often lands on a trailing partial frame
                        // before the first 0x00 delimiter; skip at most one bounded prefix.
                        if self.hits == 0 && !self.skipped_prefix && row.len() <= 4096 {
                            self.skipped_prefix = true;
                        } else {
                            return Err(e);
                        }
                    }
                }
            }
        }
        self.start = data.len();
        Ok(())
    }
}

#[derive(Default)]
struct Probe {
    candidates: [Candidate; 3],
    data: Vec<u8>,
    work: Workspace,
}
impl Probe {
    // Evaluate the same prefix regardless of the OS read boundaries.
    fn push(&mut self, b: u8, profile: &Dictionary) -> Option<Framing> {
        if self.data.len() >= LIMIT {
            return None;
        }
        self.data.push(b);
        let mut possible = 0usize;
        let mut active_with_hits = 0usize;
        let mut leader: Option<(Framing, usize, usize, bool)> = None;
        for (candidate, mode) in
            self.candidates
                .iter_mut()
                .zip([Framing::None, Framing::Cobs, Framing::Tcobs])
        {
            if candidate.invalid {
                continue;
            }
            if candidate
                .check(mode, &self.data, profile, &mut self.work)
                .is_err()
            {
                candidate.invalid = true;
                continue;
            }
            possible += 1;
            if candidate.hits > 0 {
                active_with_hits += 1;
                leader = Some((mode, candidate.hits, candidate.packets, candidate.skipped_prefix));
            }
        }
        let (mode, hits, packets, skipped) = leader?;
        if active_with_hits != 1 {
            return None;
        }
        // A failed first frame is normally retained for mid-stream recovery.
        // At a delimiter it cannot explain a clean, complete prefix in another
        // mode. Never promote a recovered prefix or outrun an incomplete NONE.
        if b == 0 && !skipped && packets == 1
            && self.candidates.iter().all(|c| {
                c.invalid || (c.start == self.data.len() && (c.hits != 0 || c.skipped_prefix))
            })
        {
            return Some(mode);
        }
        // Otherwise keep the multi-record evidence thresholds.
        if possible == 1 && hits >= 2 {
            return Some(mode);
        }
        // 2. Framed mode (COBS/TCOBS) has 2+ valid packets and the competing framed mode
        //    is already eliminated; do not wait for NONE stuck on a bogus header length.
        let other_framed_dead = match mode {
            Framing::Cobs => self.candidates[2].invalid,
            Framing::Tcobs => self.candidates[1].invalid,
            _ => false,
        };
        if !mode.unframed() && other_framed_dead && hits >= 2 && packets >= 2 {
            return Some(mode);
        }
        // 3. Uncontested leader from byte 0 (prevents NONE streams without 0x00 from
        //    stalling indefinitely waiting for COBS/TCOBS delimiters, and locks multi-record
        //    framed bursts immediately when no competitor decoded anything).
        if !skipped && hits >= 3 {
            return Some(mode);
        }
        None
    }
}

#[derive(Default)]
pub struct Decoder {
    work: Workspace,
    pub watch: Vec<u16>,
    pub changed: bool,
    pub mode: Framing,
    pending: Vec<u8>,
    cycle: Cycle,
    start: usize,
    end: usize,
    probe: Probe,
    auto_layout: bool,
    lost: bool,
    padding: usize,
    recovery: Vec<u8>,
}
impl Decoder {
    pub fn new(mode: Framing) -> Self {
        Self {
            mode,
            ..Default::default()
        }
    }
    pub fn feed(
        &mut self,
        bytes: &[u8],
        profile: &Dictionary,
        mut emit: impl FnMut(Event, Range<usize>) -> Result<()>,
    ) -> Result<()> {
        let mut input = bytes;
        while let Some((&b, rest)) = input.split_first() {
            // Decode complete contiguous NONE records in place. Leave split headers,
            // possible build announcements and ambiguous padding to the byte parser.
            if self.mode.unframed()
                && !self.lost
                && self.pending.is_empty()
                && b != b'X'
                && (self.padding == 0 || b != 0)
                && !(self.auto_layout && !self.mode.doubled() && repeated_head(input, profile))
                && let Ok(Some(n)) = record_len(input, self.mode.doubled(), profile.options)
                && n <= input.len()
            {
                let event =
                    self.cycle
                        .decode(&input[..n], profile, self.mode.doubled(), &self.watch);
                self.padding = (4 - n % 4) % 4;
                self.end += n;
                if !matches!(
                    profile.options.extension,
                    Extension::Ignore | Extension::AllIgnore
                ) || !event.extra.contains_key("typeX0")
                {
                    emit(event, self.start..self.end)?;
                }
                self.start = self.end;
                input = &input[n..];
                continue;
            }
            // A framed record has no internal zero. Skip the per-byte state
            // machine except for build announcements and the final delimiter.
            if !self.mode.unframed()
                && self.mode != Framing::Auto
                && b != 0
                && ((self.pending.is_empty() && b != b'X')
                    || self.pending.first().is_some_and(|x| *x != b'X'))
            {
                let n = input.iter().position(|x| *x == 0).unwrap_or(input.len());
                let keep = n.min(LIMIT - self.pending.len());
                self.pending.extend_from_slice(&input[..keep]);
                self.end += n;
                input = &input[n..];
                continue;
            }
            input = rest;
            if self.lost {
                let n = input.len().min(255);
                self.recover(b, &input[..n], profile, &mut emit)?;
                input = &input[n..];
                continue;
            }
            if self.mode == Framing::Auto {
                // The optional xSerial announcement is outside every framing scheme.
                if self.probe.data.is_empty() && trex::could_announce(&self.pending, b) {
                    self.pending.push(b);
                    if b == 0 {
                        self.end += self.pending.len();
                        self.build(profile, &mut emit)?;
                    }
                    continue;
                }
                if !self.pending.is_empty() {
                    for byte in self.pending.drain(..) {
                        self.probe.push(byte, profile);
                    }
                }
                if self.needs_choice() {
                    break;
                }
                if let Some(mode) = self.probe.push(b, profile) {
                    self.mode = mode;
                    self.auto_layout = true;
                    let probe = std::mem::take(&mut self.probe);
                    for byte in probe.data {
                        self.consume(byte, profile, &mut emit)?;
                    }
                }
            } else {
                self.consume(b, profile, &mut emit)?;
            }
        }
        Ok(())
    }
    // Only resume after two complete records with known IDs and valid payloads.
    // Retain a bounded suffix so candidates can span RX batches.
    #[cold]
    fn recover(
        &mut self,
        first: u8,
        chunk: &[u8],
        profile: &Dictionary,
        emit: &mut impl FnMut(Event, Range<usize>) -> Result<()>,
    ) -> Result<()> {
        self.end += 1 + chunk.len();
        let d = self.mode.doubled();
        let buf = &mut self.recovery;
        buf.push(first);
        buf.extend_from_slice(chunk);
        if buf.len() > 4096 {
            buf.drain(..2048);
        }
        for i in 0..buf.len().saturating_sub(7) {
            let r = &buf[i..];
            if profile.options.word(r) >> 14 == 0
                || !profile
                    .templates
                    .contains_key(&(profile.options.word(r) & 0x3fff))
            {
                continue;
            }
            let Ok(Some(n)) = record_len(r, d, profile.options) else {
                continue;
            };
            let pad = (4 - n % 4) % 4;
            let Some(rest) = r.get(n..) else { continue };
            let Ok(Some(skip)) = padding_skip(rest, pad, profile, d, false) else {
                continue;
            };
            let next = &rest[skip..];
            let Ok(Some(m)) = record_len(next, d, profile.options) else {
                continue;
            };
            if next.len() < m
                || profile.options.word(next) >> 14 == 0
                || trex::record(&r[..n], profile, d).is_err()
                || trex::record(&next[..m], profile, d).is_err()
            {
                continue;
            }
            let tail = buf.split_off(i);
            buf.clear();
            let at = self.end - tail.len();
            if at > self.start {
                emit(Event::issue("NONE 重同步 · 略过异常字节"), self.start..at)?;
            }
            self.start = at;
            self.end = at;
            self.lost = false;
            self.cycle = Cycle::default();
            for byte in tail {
                if self.lost {
                    self.recovery.push(byte);
                    self.end += 1;
                } else {
                    self.consume(byte, profile, emit)?;
                }
            }
            break;
        }
        Ok(())
    }
    fn build(
        &mut self,
        profile: &Dictionary,
        emit: &mut impl FnMut(Event, Range<usize>) -> Result<()>,
    ) -> Result<()> {
        self.changed =
            trex::identity(&self.pending[..self.pending.len() - 1]) != Some(&profile.build);
        ensure!(!self.changed, "构建发生变化，已停止解码");
        self.cycle = Cycle::default();
        emit(Event::build(&profile.build), self.start..self.end)?;
        self.pending.clear();
        self.start = self.end;
        Ok(())
    }
    fn consume(
        &mut self,
        b: u8,
        profile: &Dictionary,
        emit: &mut impl FnMut(Event, Range<usize>) -> Result<()>,
    ) -> Result<()> {
        self.end += 1;
        if self.pending.len() < LIMIT {
            self.pending.push(b)
        }
        let range = self.start..self.end;
        if range.len() <= LIMIT && trex::could_announce(&self.pending[..self.pending.len() - 1], b)
        {
            if b == 0 {
                self.build(profile, emit)?
            }
            return Ok(());
        }
        if self.mode.unframed() {
            if self.padding > 0 {
                match padding_skip(&self.pending, self.padding, profile, self.mode.doubled(), false) {
                    Ok(None) => return Ok(()),
                    Ok(Some(skip)) => {
                        self.pending.drain(..skip);
                        self.start += skip;
                        self.padding = if skip == 0 { 0 } else { self.padding - skip };
                        if self.padding != 0 { return Ok(()); }
                    }
                    Err(e) => {
                        self.padding = 0;
                        self.lost = true;
                        self.pending.clear();
                        self.start = self.end;
                        emit(Event::issue(e.to_string()), range)?;
                        return Ok(());
                    }
                }
            }
            let range = self.start..self.end;
            if self.auto_layout && !self.mode.doubled() && repeated_head(&self.pending, profile) {
                match none_header(&self.pending, profile) {
                    Ok(None) => return Ok(()),
                    Ok(Some((n, true))) if self.pending.len() < n => return Ok(()),
                    Ok(Some((_, true))) => self.mode = self.mode.with_d16(true),
                    _ => {}
                }
            }
            let d16 = self.mode.doubled();
            match record_len(&self.pending, d16, profile.options) {
                Ok(Some(n)) if self.pending.len() == n => {
                    self.padding = (4 - n % 4) % 4;
                    let event = self.cycle.decode(&self.pending, profile, d16, &self.watch);
                    if !matches!(
                        profile.options.extension,
                        Extension::Ignore | Extension::AllIgnore
                    ) || !event.extra.contains_key("typeX0")
                    {
                        emit(event, range)?;
                    }
                }
                Ok(Some(n)) if self.pending.len() > n => {
                    // Retain overlapping suffix for resync just like the Err branch.
                    self.recovery.extend_from_slice(&self.pending[1..]);
                    self.lost = true;
                    emit(Event::issue("NONE 记录边界无效"), range.start..range.start + 1)?;
                    self.start += 1;
                    self.pending.clear();
                    return Ok(());
                }
                Ok(_) => return Ok(()),
                Err(e) => {
                    // Retain overlapping header bytes for a one-byte noise burst.
                    self.recovery.extend_from_slice(&self.pending[1..]);
                    self.lost = true;
                    emit(
                        Event::issue(format!("{e} · NONE 失步，等待连续有效记录")),
                        range.start..range.start + 1,
                    )?;
                    self.start += 1;
                    self.pending.clear();
                    return Ok(());
                }
            }
        } else {
            if b != 0 {
                return Ok(());
            }
            if range.len() > LIMIT {
                self.cycle = Cycle::default();
                emit(Event::issue("封帧超过 64 KiB"), range)?;
            } else if range.len() > 1 {
                let wire = &self.pending[..self.pending.len() - 1];
                match self.work.unpack(self.mode, wire, profile.options) {
                    Ok(data) => {
                        // Direct firmware often sends the first ts16 long after
                        // framing was identified. Validate before emitting any rows.
                        if self.auto_layout && !self.mode.doubled()
                            && (repeated_head(data, profile)
                                || record_len(data, false, profile.options).ok().flatten()
                                    .is_some_and(|n| data.len() > n + 3))
                            && packet_needs_d16(data, profile)
                        {
                            self.mode = self.mode.with_d16(true);
                        }
                        let d = self.mode.doubled();
                        let mut failure = None;
                        let parsed = split(data, profile, d, |r| {
                            if let Err(e) =
                                emit(self.cycle.decode(r, profile, d, &self.watch), range.clone())
                            {
                                failure = Some(e);
                                bail!("输出失败")
                            }
                            Ok(())
                        });
                        if let Some(err) = failure {
                            return Err(err);
                        }
                        if let Err(err) = parsed {
                            self.cycle = Cycle::default();
                            emit(Event::issue(err.to_string()), range)?;
                        }
                    }
                    Err(err) => {
                        self.cycle = Cycle::default();
                        emit(Event::issue(err.to_string()), range)?;
                    }
                }
            }
        }
        self.start = self.end;
        self.pending.clear();
        Ok(())
    }
    /// Drop a disconnected stream's partial frame, preserving the user's choice
    /// and the ability to recognize a first ts16 after reconnect.
    pub fn restart(&mut self) {
        let watch = std::mem::take(&mut self.watch);
        *self = Self { watch, auto_layout: self.auto_layout, ..Self::new(self.mode) };
    }

    pub fn consumed(&self) -> usize {
        if self.padding > 0 && self.pending == [0] {
            self.end
        } else {
            self.start
        }
    }
    pub fn needs_choice(&self) -> bool {
        self.mode == Framing::Auto
            && (self.probe.data.len() >= LIMIT || self.probe.candidates.iter().all(|c| c.invalid))
    }
    pub fn lost(&self) -> bool {
        self.lost
    }
}

// Only infer continuity after observing an increment. Fixed C0 transmitters
// provide no loss information. A stream restart resets the baseline.
#[derive(Default)]
struct Cycle {
    last: Option<u8>,
    counting: bool,
}

impl Cycle {
    fn decode(&mut self, data: &[u8], profile: &Dictionary, doubled: bool, watch: &[u16]) -> Event {
        if profile.options.word(data) >> 14 == 0 {
            let bytes = &data[2..];
            let mut e = Event {
                level: "INFO".into(),
                tag: "untagged".into(),
                ..Default::default()
            };
            e.extra.insert("typeX0".into(), bytes.len().into());
            if profile.options.extension == Extension::Text {
                e.message = match profile.options.counted {
                    Some(format) => format.render(bytes),
                    None => String::from_utf8_lossy(bytes).into_owned(),
                };
            } else if profile.options.extension == Extension::Hex {
                e.message = CountedFormat::SpacedUpper.render(bytes);
            }
            return e;
        }
        let mut event = trex::observed(data, profile, doubled, watch).unwrap_or_else(trex::issue);
        // record_len has already checked the complete header and payload.
        let pos = match profile.options.word(data) >> 14 {
            1 => 2,
            2 if !doubled => 4,
            _ => 6,
        };
        let nc = profile.options.word(&data[pos..]);
        if nc & 0x8000 != 0 {
            // TRICE_LCNT increments the transmitter counter without sending it.
            // Advance an established position only, never infer counting from a long record.
            self.last = self.last.map(|v| v.wrapping_add(1));
            return event;
        }
        let current = nc as u8;
        if let Some(previous) = self.last.replace(current) {
            let step = current.wrapping_sub(previous);
            if step == 1 {
                self.counting = true;
            } else if current == 0xc0 {
                if self.counting {
                    // A restart and missing records are indistinguishable here.
                    event.extra.insert("cycle_boundary".into(), true.into());
                }
                self.counting = false;
            } else if self.counting {
                event.extra.insert(
                    "cycle_jump".into(),
                    format!("{previous:02X} → {current:02X}").into(),
                );
                if (2..=127).contains(&step) {
                    event
                        .extra
                        .insert("suspected_missing".into(), (step - 1).into());
                }
            }
        }
        event
    }
}

/// Visit one already indexed wire packet, retaining the ordinal of each record.
/// The caller owns scratch space across packets. No text formatting or regex.
pub fn numeric_packet(
    mode: Framing,
    wire: &[u8],
    profile: &Dictionary,
    id: u16,
    values: &mut Vec<f64>,
    mut emit: impl FnMut(usize, &[f64]),
) -> Result<()> {
    numeric_batch(mode, wire, profile, &[id], values, |_, ord, v| emit(ord, v))
}
pub fn numeric_batch(
    mode: Framing,
    wire: &[u8],
    profile: &Dictionary,
    ids: &[u16],
    values: &mut Vec<f64>,
    mut emit: impl FnMut(u16, usize, &[f64]),
) -> Result<()> {
    visit_numeric(mode, wire, profile, ids, |id, ordinal, template, payload| {
        values.clear();
        template.numbers(payload, |n| values.push(n.as_f64()))?;
        emit(id, ordinal, values);
        Ok(())
    })
}

/// Like numeric_batch, retaining exact 64-bit integer values for measurements.
pub fn exact_batch(
    mode: Framing,
    wire: &[u8],
    profile: &Dictionary,
    ids: &[u16],
    values: &mut Vec<Number>,
    mut emit: impl FnMut(u16, usize, &[Number]),
) -> Result<()> {
    visit_numeric(mode, wire, profile, ids, |id, ordinal, template, payload| {
        values.clear();
        template.numbers(payload, |n| values.push(n))?;
        emit(id, ordinal, values);
        Ok(())
    })
}

fn visit_numeric(
    mode: Framing,
    wire: &[u8],
    profile: &Dictionary,
    ids: &[u16],
    mut emit: impl FnMut(u16, usize, &Template, &[u8]) -> Result<()>,
) -> Result<()> {
    let doubled = mode.doubled();
    let mut ordinal = 0;
    let mut visit = |r: &[u8]| -> Result<()> {
        if r.len() >= 2
            && profile.options.word(r) >> 14 == 0
            && profile.options.extension != Extension::Error
        {
            if !matches!(
                profile.options.extension,
                Extension::Ignore | Extension::AllIgnore
            ) {
                ordinal += 1;
            }
            return Ok(());
        }
        ensure!(
            r.len() >= 4 && record_len(r, doubled, profile.options)? == Some(r.len()),
            "无效记录"
        );
        let head = profile.options.word(r);
        let id = head & 0x3fff;
        if ids.contains(&id) {
            let template = profile.templates.get(&id).context("未知 ID")?;
            let start = match head >> 14 {
                1 => 4,
                2 if !doubled => 6,
                _ => 8,
            };
            ensure!(
                !doubled || head >> 14 != 2 || r[..2] == r[2..4],
                "重复 ID 不一致"
            );
            emit(id, ordinal, template, r.get(start..).context("参数截断")?)?;
        }
        ordinal += 1;
        Ok(())
    };
    if mode.unframed() {
        visit(wire)
    } else {
        ensure!(mode != Framing::Auto, "封帧未确定");
        let mut work = Workspace::default();
        let packet = work.unpack(
            mode,
            wire.strip_suffix(&[0]).context("缺少结束符")?,
            profile.options,
        )?;
        split(packet, profile, doubled, &mut visit)
    }
}
