//! TREX records after transport decoding.
//! Unknown layouts are diagnostic rows, never interpreted as another dictionary entry.
use super::*;

const PREFIX: &[u8] = b"XSERIAL-BUILD ";
pub fn announce(build: &str) -> Vec<u8> {
    [PREFIX, build.as_bytes(), &[0]].concat()
}
pub fn identity(data: &[u8]) -> Option<&str> {
    std::str::from_utf8(data.strip_prefix(PREFIX)?)
        .ok()
        .filter(|s| dictionary::valid(s))
}
pub fn could_announce(previous: &[u8], b: u8) -> bool {
    let n = previous.len();
    if n < PREFIX.len() {
        return PREFIX.starts_with(previous) && PREFIX[n] == b;
    }
    previous.starts_with(PREFIX)
        && if n < PREFIX.len() + 64 {
            b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
        } else {
            n == PREFIX.len() + 64 && b == 0
        }
}

pub fn issue(e: anyhow::Error) -> Event {
    let mut event = Event::issue(e.to_string());
    if let Some(id) = e.downcast_ref::<Unknown>() {
        event.id = id.0;
    }
    if let Some(id) = e.downcast_ref::<InvalidTemplate>() {
        event.id = id.0;
    }
    event
}
#[derive(Debug)]
struct InvalidTemplate(u16, String);
impl std::fmt::Display for InvalidTemplate {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "ID {} · {}", self.0, self.1)
    }
}
impl std::error::Error for InvalidTemplate {}

#[derive(Debug)]
struct Unknown(u16);
impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "未知 ID {}", self.0)
    }
}
impl std::error::Error for Unknown {}

pub fn record(payload: &[u8], profile: &Dictionary, doubled: bool) -> Result<Event> {
    observed(payload, profile, doubled, &[])
}
pub(crate) fn observed(
    mut payload: &[u8],
    profile: &Dictionary,
    doubled: bool,
    watch: &[u16],
) -> Result<Event> {
    let word = |b: &mut &[u8]| -> Result<u16> {
        ensure!(b.len() >= 2, "TREX 帧过短");
        Ok(profile.options.word(take(b, 2)?))
    };
    let head = word(&mut payload)?;
    let id = head & 0x3fff;
    let stamp = match head >> 14 {
        1 => None,
        2 => {
            if doubled {
                ensure!(word(&mut payload)? == head, "重复 ID 不一致");
            }
            Some(word(&mut payload)? as u32)
        }
        3 => {
            let raw = take(&mut payload, 4)
                .context("TREX 时间戳截断")?
                .try_into()?;
            Some(if profile.options.big {
                u32::from_be_bytes(raw)
            } else {
                u32::from_le_bytes(raw)
            })
        }
        _ => bail!("不支持 TypeX0"),
    };
    let nc = word(&mut payload)?;
    let n = if nc & 0x8000 != 0 {
        nc & 0x7fff
    } else {
        nc >> 8
    };
    ensure!(payload.len() == n as usize, "ID {id} · 长度不符");
    let t = profile.templates.get(&id).ok_or(Unknown(id))?;
    let mut event = Event {
        id,
        ..Default::default()
    };
    t.compiled
        .render(payload, &mut event, watch.contains(&id))
        .map_err(|e| InvalidTemplate(id, e.to_string()))?;
    if let Some(stamp) = stamp {
        event.extra.insert("stamp".into(), stamp.into());
        event.extra.insert(
            if head >> 14 == 2 { "ts16" } else { "ts32" }.into(),
            stamp.into(),
        );
    }
    if let Some(loc) = profile.locations.get(&id) {
        event.file = loc.file.clone();
        event.line = loc.line;
    }
    Ok(event)
}
