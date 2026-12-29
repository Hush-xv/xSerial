//! GitHub Releases update checker (manual + opt-in startup auto-check) backed by
//! native Windows WinHTTP. Never downloads or executes binaries automatically;
//! opens verified GitHub release URLs in the system browser only on user click.

use semver::Version;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(in crate::desktop) const REPO_URL: &str = "https://github.com/Hush-xv/xSerial";
pub(in crate::desktop) const RELEASES_PAGE: &str = "https://github.com/Hush-xv/xSerial/releases";
/// Delay after app launch before running an opt-in background update check.
pub(in crate::desktop) const FIRST_CHECK_DELAY: Duration = Duration::from_secs(60);

const API_HOST: &str = "api.github.com";
const API_LATEST_PATH: &str = "/repos/Hush-xv/xSerial/releases/latest";
const API_LIST_PATH: &str = "/repos/Hush-xv/xSerial/releases?per_page=10";
const MAX_BODY_BYTES: usize = 512 * 1024;
const TIMEOUT_MS: i32 = 10_000;
const CHECK_EVERY_MS: i64 = 24 * 60 * 60 * 1000;
const RETRY_AFTER_MS: i64 = 6 * 60 * 60 * 1000;
const RECORD_FILE: &str = "update-check.json";
const MAX_RECORD_BYTES: u64 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) struct ReleaseInfo {
    pub version: String,
    pub title: String,
    pub published_date: String,
    pub notes_preview: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum CheckOutcome {
    UpToDate { latest: String, url: String },
    Available(ReleaseInfo),
    NoRelease { url: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate {
        latest: String,
        url: String,
    },
    Available(ReleaseInfo),
    NoRelease {
        url: String,
    },
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) struct UpdateSnapshot {
    pub status: UpdateStatus,
    pub include_prerelease: bool,
    pub last_checked_ms: Option<i64>,
    pub last_ok: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedRecord {
    last_checked_ms: i64,
    last_ok: bool,
    include_prerelease: bool,
}

#[derive(Debug, Default)]
struct Coordinator {
    status: UpdateStatus,
    include_prerelease: bool,
    generation: u64,
    checking: bool,
    last_checked_ms: Option<i64>,
    last_ok: bool,
}

impl Coordinator {
    fn from_record(record: Option<PersistedRecord>) -> Self {
        match record {
            Some(rec) => Self {
                include_prerelease: rec.include_prerelease,
                last_checked_ms: Some(rec.last_checked_ms),
                last_ok: rec.last_ok,
                ..Self::default()
            },
            None => Self::default(),
        }
    }

    fn snapshot(&self) -> UpdateSnapshot {
        UpdateSnapshot {
            status: self.status.clone(),
            include_prerelease: self.include_prerelease,
            last_checked_ms: self.last_checked_ms,
            last_ok: self.last_ok,
        }
    }

    fn begin_check(&mut self, include_prerelease: bool, manual: bool, now_ms: i64) -> Option<u64> {
        if self.checking {
            return None;
        }
        if !manual
            && !due_for_auto_check(
                true,
                include_prerelease,
                now_ms,
                self.last_checked_ms,
                self.last_ok,
                self.include_prerelease,
            )
        {
            return None;
        }
        self.checking = true;
        self.include_prerelease = include_prerelease;
        self.generation = self.generation.wrapping_add(1);
        self.status = UpdateStatus::Checking;
        Some(self.generation)
    }

    fn finish_check(
        &mut self,
        generation: u64,
        now_ms: i64,
        result: Result<CheckOutcome, String>,
    ) -> Option<PersistedRecord> {
        if self.generation != generation {
            return None;
        }
        self.checking = false;
        self.last_checked_ms = Some(now_ms);
        self.last_ok = result.is_ok();
        self.status = match result {
            Ok(CheckOutcome::UpToDate { latest, url }) => UpdateStatus::UpToDate { latest, url },
            Ok(CheckOutcome::Available(info)) => UpdateStatus::Available(info),
            Ok(CheckOutcome::NoRelease { url }) => UpdateStatus::NoRelease { url },
            Err(err) => UpdateStatus::Failed(err),
        };
        Some(PersistedRecord {
            last_checked_ms: now_ms,
            last_ok: self.last_ok,
            include_prerelease: self.include_prerelease,
        })
    }

    fn on_channel_changed(&mut self, include_prerelease: bool) -> bool {
        if self.include_prerelease == include_prerelease {
            return false;
        }
        self.include_prerelease = include_prerelease;
        self.generation = self.generation.wrapping_add(1);
        self.checking = false;
        self.status = UpdateStatus::Idle;
        true
    }
}

static STATE: OnceLock<Mutex<Coordinator>> = OnceLock::new();

fn coordinator() -> &'static Mutex<Coordinator> {
    STATE.get_or_init(|| {
        let record = record_path().and_then(|p| read_record(&p));
        Mutex::new(Coordinator::from_record(record))
    })
}

fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn record_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
        Some(base.join("xSerial").join(RECORD_FILE))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn read_record(path: &Path) -> Option<PersistedRecord> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_RECORD_BYTES {
        return None;
    }
    let data = std::fs::read(path).ok()?;
    serde_json::from_slice(&data).ok()
}

fn write_record(path: &Path, record: PersistedRecord) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let payload = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &payload)?;
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, &payload)?;
    }
    Ok(())
}

/// Returns whether an automatic startup update check should run now.
/// Enforces opt-in gating, 24 h success throttling, 6 h error retry, and channel change invalidation.
pub(in crate::desktop) fn due_for_auto_check(
    enabled: bool,
    include_prerelease: bool,
    now_ms: i64,
    last_checked_ms: Option<i64>,
    last_ok: bool,
    last_channel_beta: bool,
) -> bool {
    if !enabled {
        return false;
    }
    let Some(last) = last_checked_ms else {
        return true;
    };
    if last_channel_beta != include_prerelease {
        return true;
    }
    let elapsed = now_ms.saturating_sub(last);
    if elapsed < 0 {
        return true;
    }
    let interval = if last_ok {
        CHECK_EVERY_MS
    } else {
        RETRY_AFTER_MS
    };
    elapsed >= interval
}

/// Suppresses automatic startup checks during automated demos or motion benchmarks.
pub(in crate::desktop) fn auto_check_suppressed_by_args() -> bool {
    std::env::args_os().any(|a| a == "--virtual-pair" || a == "--motion-bench")
}

pub(in crate::desktop) fn snapshot() -> UpdateSnapshot {
    coordinator()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .snapshot()
}

pub(in crate::desktop) fn available_release() -> Option<ReleaseInfo> {
    match snapshot().status {
        UpdateStatus::Available(info) => Some(info),
        _ => None,
    }
}

pub(in crate::desktop) fn begin_manual_check(include_prerelease: bool) -> Option<u64> {
    coordinator()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .begin_check(include_prerelease, true, now_unix_ms())
}

pub(in crate::desktop) fn begin_auto_check(include_prerelease: bool) -> Option<u64> {
    coordinator()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .begin_check(include_prerelease, false, now_unix_ms())
}

pub(in crate::desktop) fn finish_check(generation: u64, result: Result<CheckOutcome, String>) {
    let record = coordinator()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .finish_check(generation, now_unix_ms(), result);
    if let (Some(rec), Some(path)) = (record, record_path()) {
        let _ = write_record(&path, rec);
    }
}

pub(in crate::desktop) fn on_channel_changed(include_prerelease: bool) {
    let _ = coordinator()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .on_channel_changed(include_prerelease);
}

pub(in crate::desktop) fn format_last_checked(last_checked_ms: i64, english: bool) -> String {
    format_age_at(now_unix_ms(), last_checked_ms, english)
}

fn format_age_at(now_ms: i64, last_checked_ms: i64, english: bool) -> String {
    let secs = now_ms.saturating_sub(last_checked_ms).max(0) / 1000;
    if secs < 60 {
        return if english { "just now" } else { "刚刚" }.to_owned();
    }
    let mins = secs / 60;
    if mins < 60 {
        return if english {
            format!("{mins} min ago")
        } else {
            format!("{mins} 分钟前")
        };
    }
    let hours = mins / 60;
    if hours < 24 {
        return if english {
            format!("{hours} h ago")
        } else {
            format!("{hours} 小时前")
        };
    }
    let days = hours / 24;
    if english {
        format!("{days} d ago")
    } else {
        format!("{days} 天前")
    }
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
}

/// Validates that a release URL belongs strictly to this repository over HTTPS.
/// Any unexpected scheme or host falls back to the canonical releases page.
pub(in crate::desktop) fn safe_release_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed == REPO_URL
        || trimmed == RELEASES_PAGE
        || (trimmed.starts_with("https://github.com/Hush-xv/xSerial/")
            && !trimmed.chars().any(char::is_whitespace))
    {
        trimmed.to_owned()
    } else {
        RELEASES_PAGE.to_owned()
    }
}

/// Grants foreground activation right while the click handler is active on the UI thread,
/// so an already-running browser window can come to the front cleanly.
pub(in crate::desktop) fn allow_browser_foreground() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
        // SAFETY: AllowSetForegroundWindow(ASFW_ANY) is a stateless Win32 permission grant.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
}

#[cfg(windows)]
fn default_browser_executable() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{ASSOCF_NONE, ASSOCSTR_EXECUTABLE, AssocQueryStringW};
    use windows::core::{PWSTR, w};

    let mut len: u32 = 0;
    // SAFETY: Querying required UTF-16 buffer length with null output pointer is documented Win32 API usage.
    let _ = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            w!("https"),
            w!("open"),
            None,
            &mut len,
        )
    };
    if len == 0 || len > 32_768 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` has capacity `len` UTF-16 code units matching the size query above.
    let hr = unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            w!("https"),
            w!("open"),
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    };
    if hr.is_err() {
        return None;
    }
    let nul = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let raw = String::from_utf16_lossy(&buf[..nul]);
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    path.is_file().then_some(path)
}

/// Opens a verified GitHub Releases URL in the default browser on Windows.
/// Prefers spawning the registered `https` browser executable directly via `AssocQueryStringW`
/// (avoiding Windows 11 silent drop in background-thread `ShellExecuteExW`), with fallbacks
/// to `explorer.exe` and STA COM `ShellExecuteExW`.
pub(in crate::desktop) fn open_release_url(raw_url: &str) -> Result<(), String> {
    let safe = safe_release_url(raw_url);
    #[cfg(windows)]
    {
        use std::process::Command;
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
        };
        use windows::Win32::UI::Shell::{
            SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL,
        };
        use windows::core::{HSTRING, PCWSTR, w};

        // SAFETY: Best-effort foreground handoff for already-running browsers.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };

        if let Some(browser) = default_browser_executable()
            && Command::new(&browser).arg(&safe).spawn().is_ok()
        {
            return Ok(());
        }

        if Command::new("explorer.exe").arg(&safe).spawn().is_ok() {
            return Ok(());
        }

        // SAFETY: Called on a dedicated thread; COM is balanced via CoUninitialize when S_OK/S_FALSE.
        let com = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
        };
        let file = HSTRING::from(safe);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `file` and `w!("open")` remain live for the synchronous ShellExecuteExW call.
        let opened = unsafe { ShellExecuteExW(&mut info) }.map_err(|e| format!("{e}"));
        if com.is_ok() {
            // SAFETY: Matches the successful CoInitializeEx call above on the same thread.
            unsafe { CoUninitialize() };
        }
        opened
    }
    #[cfg(not(windows))]
    {
        let _ = safe;
        Err("当前平台暂不支持自动打开浏览器".into())
    }
}

fn parse_semver(raw: &str) -> Option<Version> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    Version::parse(cleaned).ok()
}

fn format_date(published_at: Option<&str>) -> String {
    let Some(s) = published_at else {
        return String::new();
    };
    // ISO-8601 "2026-12-29T04:00:00Z" -> "2026-12-29"
    let date = s.split('T').next().unwrap_or(s).trim();
    if date.len() == 10 && date.as_bytes()[4] == b'-' && date.as_bytes()[7] == b'-' {
        date.to_owned()
    } else {
        String::new()
    }
}

fn summarize_notes(body: Option<&str>) -> String {
    let Some(body) = body else {
        return String::new();
    };
    let body = body.trim_start_matches('\u{feff}');
    let mut lines = Vec::new();
    for raw_line in body.lines() {
        let trimmed = raw_line.trim().trim_start_matches('\u{feff}');
        if trimmed.is_empty() || trimmed.starts_with("<!--") {
            continue;
        }
        let clean = trimmed.trim_start_matches(['#', '*', '-', ' ']).trim();
        if clean.is_empty() {
            continue;
        }
        let clipped: String = clean.chars().take(96).collect();
        lines.push(if clean.chars().count() > 96 {
            format!("{clipped}…")
        } else {
            clipped
        });
        if lines.len() >= 4 {
            break;
        }
    }
    lines.join("\n")
}

fn evaluate_release(current: &Version, release: &GithubRelease) -> Result<CheckOutcome, String> {
    if release.draft || release.tag_name.trim().is_empty() {
        return Ok(CheckOutcome::NoRelease {
            url: RELEASES_PAGE.to_owned(),
        });
    }
    let latest = parse_semver(&release.tag_name)
        .ok_or_else(|| format!("远端版本标签无法解析：{}", release.tag_name))?;
    let url = release
        .html_url
        .as_deref()
        .map(safe_release_url)
        .unwrap_or_else(|| RELEASES_PAGE.to_owned());

    if latest > *current {
        let title = release
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(release.tag_name.trim())
            .chars()
            .take(80)
            .collect();
        Ok(CheckOutcome::Available(ReleaseInfo {
            version: format!("v{latest}"),
            title,
            published_date: format_date(release.published_at.as_deref()),
            notes_preview: summarize_notes(release.body.as_deref()),
            url,
        }))
    } else {
        Ok(CheckOutcome::UpToDate {
            latest: format!("v{latest}"),
            url,
        })
    }
}

/// Parses a GitHub Releases API HTTP response against `current_version`.
/// When `include_prerelease` is `false`, expects `/releases/latest` (single JSON object);
/// when `true`, expects `/releases?per_page=10` (JSON array) and selects the highest SemVer.
pub(in crate::desktop) fn parse_github_response(
    current_version: &str,
    status: u32,
    body: &[u8],
    include_prerelease: bool,
) -> Result<CheckOutcome, String> {
    match status {
        404 => {
            return Ok(CheckOutcome::NoRelease {
                url: RELEASES_PAGE.to_owned(),
            });
        }
        403 | 429 => {
            return Err("GitHub API 请求频率受限，请稍后再试或直接打开发布页".into());
        }
        200 => {}
        code => {
            return Err(format!("更新服务返回状态码 HTTP {code}"));
        }
    }

    let current = parse_semver(current_version)
        .ok_or_else(|| format!("本地版本号格式无效：{current_version}"))?;

    if include_prerelease {
        let list: Vec<GithubRelease> =
            serde_json::from_slice(body).map_err(|_| "更新信息格式无效，请稍后重试".to_owned())?;
        let best = list
            .iter()
            .filter(|r| !r.draft && !r.tag_name.trim().is_empty())
            .filter_map(|r| parse_semver(&r.tag_name).map(|v| (v, r)))
            .max_by(|(a, _), (b, _)| a.cmp(b));
        match best {
            Some((_, rel)) => evaluate_release(&current, rel),
            None => Ok(CheckOutcome::NoRelease {
                url: RELEASES_PAGE.to_owned(),
            }),
        }
    } else {
        let release: GithubRelease =
            serde_json::from_slice(body).map_err(|_| "更新信息格式无效，请稍后重试".to_owned())?;
        evaluate_release(&current, &release)
    }
}

/// Queries GitHub Releases for the latest version of xSerial.
/// Blocking I/O: always invoke from a background thread (`cx.background_spawn`).
pub(in crate::desktop) fn check_latest(
    current_version: &str,
    include_prerelease: bool,
) -> Result<CheckOutcome, String> {
    #[cfg(windows)]
    {
        let api_path = if include_prerelease {
            API_LIST_PATH
        } else {
            API_LATEST_PATH
        };
        let (status, body) = winhttp_get(current_version, api_path)?;
        parse_github_response(current_version, status, &body, include_prerelease)
    }
    #[cfg(not(windows))]
    {
        let _ = (current_version, include_prerelease);
        Err("当前平台暂未接入在线更新检查".into())
    }
}

#[cfg(windows)]
fn winhttp_get(current_version: &str, api_path: &str) -> Result<(u32, Vec<u8>), String> {
    use std::ffi::c_void;
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData,
        WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    };
    use windows::core::{PCWSTR, w};

    struct Handle(*mut c_void);
    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Handle owns a live WinHTTP HINTERNET returned by WinHttpOpen/Connect/OpenRequest.
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let agent = to_wide(&format!("xSerial/{}", current_version.trim()));
    let host = to_wide(API_HOST);
    let path = to_wide(api_path);
    let headers: Vec<u16> = "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
        .encode_utf16()
        .collect();

    // SAFETY: All wide strings remain valid for the duration of their respective WinHTTP calls,
    // and every non-null HINTERNET is wrapped in RAII `Handle` before any fallible operation.
    unsafe {
        let session_raw = WinHttpOpen(
            PCWSTR(agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session_raw.is_null() {
            return Err("无法初始化系统网络组件".into());
        }
        let session = Handle(session_raw);
        let _ = WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS);

        let connect_raw = WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0);
        if connect_raw.is_null() {
            return Err("无法连接 GitHub 服务器，请检查网络或代理设置".into());
        }
        let connect = Handle(connect_raw);

        let req_raw = WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req_raw.is_null() {
            return Err("无法创建 HTTPS 更新请求".into());
        }
        let request = Handle(req_raw);

        WinHttpSendRequest(request.0, Some(&headers), None, 0, 0, 0)
            .map_err(|_| "连接 GitHub 超时或被拦截，请检查网络或代理设置".to_owned())?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|_| "等待 GitHub 响应超时，请稍后重试".to_owned())?;

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status as *mut u32).cast()),
            &mut status_len,
            std::ptr::null_mut(),
        )
        .map_err(|_| "无法读取服务器响应状态".to_owned())?;

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|_| "读取更新信息时连接中断".to_owned())?;
            if avail == 0 {
                break;
            }
            let remaining = MAX_BODY_BYTES.saturating_sub(body.len());
            if remaining == 0 {
                break;
            }
            let to_read = (avail as usize).min(remaining).min(16 * 1024);
            let start = body.len();
            body.resize(start + to_read, 0);
            let mut got: u32 = 0;
            WinHttpReadData(
                request.0,
                body[start..].as_mut_ptr().cast(),
                to_read as u32,
                &mut got,
            )
            .map_err(|_| "接收更新信息失败".to_owned())?;
            body.truncate(start + got as usize);
            if got == 0 {
                break;
            }
        }
        Ok((status, body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_detects_newer_stable_and_prerelease_versions() {
        let json = br###"{
            "tag_name": "v0.1.0",
            "name": "xSerial v0.1.0",
            "html_url": "https://github.com/Hush-xv/xSerial/releases/tag/v0.1.0",
            "published_at": "2026-12-30T08:00:00Z",
            "body": "## Highlights\n- Added SecureCRT terminal\n- Perf improvements\n\n- Bug fixes\n- Line 5 clipped"
        }"###;
        let out = parse_github_response("v0.1.0-rc.1", 200, json, false).unwrap();
        match out {
            CheckOutcome::Available(info) => {
                assert_eq!(info.version, "v0.1.0");
                assert_eq!(info.title, "xSerial v0.1.0");
                assert_eq!(info.published_date, "2026-12-30");
                assert_eq!(
                    info.url,
                    "https://github.com/Hush-xv/xSerial/releases/tag/v0.1.0"
                );
                assert_eq!(info.notes_preview.lines().count(), 4);
            }
            other => panic!("expected Available, got {other:?}"),
        }

        let beta_list = br#"[
            {"tag_name": "v0.1.0-rc.2", "draft": false},
            {"tag_name": "v9.0.0", "draft": true},
            {"tag_name": "v0.0.9", "draft": false}
        ]"#;
        match parse_github_response("v0.1.0-rc.1", 200, beta_list, true).unwrap() {
            CheckOutcome::Available(info) => assert_eq!(info.version, "v0.1.0-rc.2"),
            other => panic!("expected Available rc.2, got {other:?}"),
        }
    }

    #[test]
    fn parse_reports_up_to_date_for_same_or_older_versions() {
        let same = br#"{"tag_name": "v0.1.0-rc.1", "html_url": "https://github.com/Hush-xv/xSerial/releases/tag/v0.1.0-rc.1"}"#;
        assert!(matches!(
            parse_github_response("v0.1.0-rc.1", 200, same, false).unwrap(),
            CheckOutcome::UpToDate { latest, .. } if latest == "v0.1.0-rc.1"
        ));

        let older = br#"{"tag_name": "v0.0.9"}"#;
        assert!(matches!(
            parse_github_response("v0.1.0-rc.1", 200, older, false).unwrap(),
            CheckOutcome::UpToDate { .. }
        ));
    }

    #[test]
    fn parse_handles_404_no_release_403_ratelimit_and_sanitizes_untrusted_urls() {
        assert_eq!(
            parse_github_response("v0.1.0-rc.1", 404, b"{}", false).unwrap(),
            CheckOutcome::NoRelease {
                url: RELEASES_PAGE.to_owned()
            }
        );
        assert_eq!(
            parse_github_response("v0.1.0-rc.1", 200, b"[]", true).unwrap(),
            CheckOutcome::NoRelease {
                url: RELEASES_PAGE.to_owned()
            }
        );

        let err = parse_github_response("v0.1.0-rc.1", 403, b"{}", false).unwrap_err();
        assert!(err.contains("频率受限"));

        let evil = br#"{"tag_name": "v9.9.9", "html_url": "https://evil.example/Hush-xv/xSerial"}"#;
        match parse_github_response("v0.1.0-rc.1", 200, evil, false).unwrap() {
            CheckOutcome::Available(info) => assert_eq!(info.url, RELEASES_PAGE),
            other => panic!("expected Available with sanitized url, got {other:?}"),
        }
        assert_eq!(safe_release_url("javascript:alert(1)"), RELEASES_PAGE);
        assert_eq!(
            safe_release_url("https://github.com/Hush-xv/xSerial/releases/tag/v1.0.0"),
            "https://github.com/Hush-xv/xSerial/releases/tag/v1.0.0"
        );
    }

    #[test]
    fn auto_check_throttle_respects_opt_in_intervals_and_channel_switch() {
        let t0 = 1_700_000_000_000i64;
        // Opt-out never triggers even when never checked before.
        assert!(!due_for_auto_check(false, false, t0, None, false, false));
        // Opt-in triggers immediately on first run.
        assert!(due_for_auto_check(true, false, t0, None, false, false));
        // Successful check throttles for 24 h.
        assert!(!due_for_auto_check(
            true,
            false,
            t0 + CHECK_EVERY_MS - 1,
            Some(t0),
            true,
            false
        ));
        assert!(due_for_auto_check(
            true,
            false,
            t0 + CHECK_EVERY_MS,
            Some(t0),
            true,
            false
        ));
        // Failed check retries after 6 h.
        assert!(!due_for_auto_check(
            true,
            false,
            t0 + RETRY_AFTER_MS - 1,
            Some(t0),
            false,
            false
        ));
        assert!(due_for_auto_check(
            true,
            false,
            t0 + RETRY_AFTER_MS,
            Some(t0),
            false,
            false
        ));
        // Switching channel (stable <-> beta) makes check immediately due.
        assert!(due_for_auto_check(
            true,
            true,
            t0 + 1_000,
            Some(t0),
            true,
            false
        ));
    }

    #[test]
    fn coordinator_deduplicates_concurrent_checks_and_drops_stale_channel_results() {
        let t0 = 1_700_000_000_000i64;
        let mut c = Coordinator::default();
        let gen1 = c.begin_check(false, false, t0).expect("first auto check");
        assert!(c.begin_check(false, true, t0).is_none(), "in-flight dedupe");

        // Switch channel while gen1 is in flight -> invalidates gen1.
        assert!(c.on_channel_changed(true));
        assert_eq!(c.snapshot().status, UpdateStatus::Idle);
        assert!(
            c.finish_check(
                gen1,
                t0 + 500,
                Ok(CheckOutcome::NoRelease {
                    url: RELEASES_PAGE.to_owned()
                })
            )
            .is_none(),
            "stale gen1 result must be ignored"
        );

        // Manual check on new channel succeeds and records timestamp.
        let gen2 = c.begin_check(true, true, t0 + 1_000).expect("new channel");
        let rec = c
            .finish_check(
                gen2,
                t0 + 2_000,
                Ok(CheckOutcome::UpToDate {
                    latest: "v0.1.0-rc.1".into(),
                    url: RELEASES_PAGE.to_owned(),
                }),
            )
            .expect("fresh result persists");
        assert!(rec.last_ok && rec.include_prerelease);
        // Auto check immediately after manual check is throttled by the shared 24h record.
        assert!(c.begin_check(true, false, t0 + 3_000).is_none());
        // Manual check always bypasses 24h throttle.
        assert!(c.begin_check(true, true, t0 + 3_000).is_some());
    }

    #[test]
    fn persisted_record_roundtrips_and_formats_age() {
        let dir = tempfile::tempdir_in(std::env::current_dir().unwrap()).expect("tempdir");
        let path = dir.path().join(RECORD_FILE);
        let rec = PersistedRecord {
            last_checked_ms: 1_700_000_123_456,
            last_ok: true,
            include_prerelease: true,
        };
        write_record(&path, rec).expect("write record");
        assert_eq!(read_record(&path), Some(rec));

        assert_eq!(format_age_at(10_000, 10_000, false), "刚刚");
        assert_eq!(format_age_at(10_000 + 300_000, 10_000, false), "5 分钟前");
        assert_eq!(format_age_at(10_000 + 7_200_000, 10_000, false), "2 小时前");
        assert_eq!(format_age_at(10_000 + 172_800_000, 10_000, true), "2 d ago");
    }

    #[test]
    fn summarize_notes_strips_utf8_bom_and_markdown_headings() {
        let bom_notes = "\u{feff}## 本次更新亮点\n- 条目一\n- 条目二";
        let summary = summarize_notes(Some(bom_notes));
        assert_eq!(summary, "本次更新亮点\n条目一\n条目二");
    }

    #[cfg(windows)]
    #[test]
    fn default_browser_executable_resolves_real_file_when_present() {
        if let Some(path) = default_browser_executable() {
            assert!(path.is_file(), "resolved browser path must exist: {path:?}");
        }
    }
}
